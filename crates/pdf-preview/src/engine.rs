//! PDFium rendering engine with a dedicated worker thread and a bounded
//! thumbnail cache.
//!
//! PDFium is not safe to use from several threads at once, and the bundled
//! `pdfium-render` bindings are process-global. The engine therefore loads the
//! library once, hands it to a single worker thread, and serializes every
//! render request through a channel. Callers can invoke
//! [`PdfiumEngine::render_thumbnail`] from any thread.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::SystemTime;

use image::codecs::jpeg::JpegEncoder;
use pdfium_render::prelude::{PdfRenderConfig, Pdfium, PdfiumError, PdfiumInternalError, Pixels};

use crate::cache::{CacheKey, CacheStats, ThumbnailCache, MAX_CACHE_BYTES, MAX_CACHE_ENTRIES};
use crate::error::PreviewError;

/// JPEG quality used for rendered thumbnails: small files with readable text.
pub const JPEG_QUALITY: u8 = 82;
/// Smallest accepted thumbnail width in pixels.
pub const MIN_THUMBNAIL_WIDTH: u32 = 32;
/// Largest accepted thumbnail width in pixels.
pub const MAX_THUMBNAIL_WIDTH: u32 = 1024;
/// Very tall pages are capped to this height-to-width ratio so a single
/// thumbnail can never allocate an enormous bitmap.
const MAX_ASPECT_RATIO: u32 = 8;

struct RenderJob {
    path: PathBuf,
    page: u32,
    width: u32,
    reply: Sender<Result<Vec<u8>, PreviewError>>,
}

/// Offline renderer for 1-based PDF page thumbnails.
///
/// Loading the engine is the only fallible setup step: once loaded, render
/// failures (missing, password-protected, or damaged files, or out-of-range
/// pages) are reported per request as [`PreviewError`] values and never crash
/// the process.
pub struct PdfiumEngine {
    jobs: Mutex<Sender<RenderJob>>,
    cache: Mutex<ThumbnailCache>,
}

impl PdfiumEngine {
    /// Loads the PDFium dynamic library from `library_dir` and starts the
    /// dedicated render worker.
    ///
    /// The platform library file name (`pdfium.dll` on Windows) is appended to
    /// `library_dir`. Nothing is downloaded or searched for on the network. If
    /// the library is missing or cannot be loaded, or the worker cannot start,
    /// this returns [`PreviewError::EngineUnavailable`] and the rest of the
    /// application keeps working without thumbnails.
    pub fn load(library_dir: impl AsRef<Path>) -> Result<Self, PreviewError> {
        let library_path = Pdfium::pdfium_platform_library_name_at_path(library_dir.as_ref());
        if !library_path.is_file() {
            return Err(PreviewError::EngineUnavailable {
                detail: format!("PDFium library not found at {}", library_path.display()),
            });
        }

        let bindings = Pdfium::bind_to_library(&library_path).map_err(|error| {
            PreviewError::EngineUnavailable {
                detail: format!("could not load {}: {error}", library_path.display()),
            }
        })?;
        let pdfium = Pdfium::new(bindings);

        let (sender, receiver) = mpsc::channel::<RenderJob>();
        thread::Builder::new()
            .name("pdf-preview-worker".to_owned())
            .spawn(move || worker_loop(pdfium, receiver))
            .map_err(|error| PreviewError::EngineUnavailable {
                detail: format!("could not start the thumbnail worker: {error}"),
            })?;

        Ok(Self {
            jobs: Mutex::new(sender),
            cache: Mutex::new(ThumbnailCache::new(MAX_CACHE_ENTRIES, MAX_CACHE_BYTES)),
        })
    }

    /// Renders `page` (1-based) of the PDF at `path` as a JPEG no wider than
    /// `max_width_px` (clamped to 32..=1024 pixels).
    ///
    /// Results are cached in memory by canonical path, file modification time,
    /// page, and width, so repeated requests do not touch PDFium. Editing the
    /// file changes its modification time and invalidates older cached pages.
    pub fn render_thumbnail(
        &self,
        path: impl AsRef<Path>,
        page: u32,
        max_width_px: u32,
    ) -> Result<Vec<u8>, PreviewError> {
        if page == 0 {
            return Err(PreviewError::InvalidPage { page });
        }
        let width = max_width_px.clamp(MIN_THUMBNAIL_WIDTH, MAX_THUMBNAIL_WIDTH);
        let requested = path.as_ref();

        let canonical =
            fs::canonicalize(requested).map_err(|error| map_io_error(error, requested))?;
        let metadata = fs::metadata(&canonical).map_err(|error| map_io_error(error, requested))?;
        if !metadata.is_file() {
            return Err(PreviewError::FileNotFound {
                path: requested.to_path_buf(),
            });
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let key = CacheKey {
            path: canonical.clone(),
            modified,
            page,
            width,
        };

        {
            let mut cache = lock(&self.cache);
            if let Some(bytes) = cache.get(&key) {
                return Ok(bytes);
            }
        }

        let (reply, receiver) = mpsc::channel();
        let job = RenderJob {
            path: canonical,
            page,
            width,
            reply,
        };
        lock(&self.jobs)
            .send(job)
            .map_err(|_| PreviewError::EngineUnavailable {
                detail: "the thumbnail worker has stopped".to_owned(),
            })?;

        let rendered = receiver
            .recv()
            .map_err(|_| PreviewError::EngineUnavailable {
                detail: "the thumbnail worker stopped before replying".to_owned(),
            })??;

        lock(&self.cache).insert(key, rendered.clone());
        Ok(rendered)
    }

    /// Snapshot of cache entries, bytes, hits, and misses (diagnostics/tests).
    pub fn cache_stats(&self) -> CacheStats {
        lock(&self.cache).stats()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding the cache lock must not make the engine unusable;
    // the cache stays consistent because every mutation is a single method.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn worker_loop(pdfium: Pdfium, receiver: Receiver<RenderJob>) {
    for job in receiver {
        let result = render_page(&pdfium, &job.path, job.page, job.width);
        // The caller may have gone away; its result is simply dropped.
        let _ = job.reply.send(result);
    }
    // Dropping `pdfium` here releases the PDFium library when the last sender
    // is dropped.
}

fn render_page(
    pdfium: &Pdfium,
    path: &Path,
    page: u32,
    width: u32,
) -> Result<Vec<u8>, PreviewError> {
    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|error| map_load_error(error, path))?;

    let pages = document.pages();
    let count = pages.len();
    if count <= 0 {
        return Err(PreviewError::Corrupted {
            path: path.to_path_buf(),
            reason: "the document has no pages".to_owned(),
        });
    }
    let page_count = count as u32;
    if page > page_count {
        return Err(PreviewError::PageOutOfBounds { page, page_count });
    }

    // `page` is 1-based and at most `page_count` (a positive c_int), so the
    // 0-based index always fits in PDFium's index type.
    let index = (page - 1) as i32;
    let pdf_page = pages.get(index).map_err(|error| match error {
        PdfiumError::PageIndexOutOfBounds => PreviewError::PageOutOfBounds { page, page_count },
        other => PreviewError::Render {
            page,
            reason: other.to_string(),
        },
    })?;

    // Width is clamped to 32..=1024, so the multiplied height fits in Pixels.
    let max_height = width.saturating_mul(MAX_ASPECT_RATIO) as Pixels;
    let config = PdfRenderConfig::new()
        .set_target_width(width as Pixels)
        .set_maximum_height(max_height);
    let bitmap = pdf_page
        .render_with_config(&config)
        .map_err(|error| map_render_error(error, page))?;

    let image = bitmap.as_image().map_err(|error| PreviewError::Render {
        page,
        reason: error.to_string(),
    })?;
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
    encoder
        .encode_image(&image)
        .map_err(|error| PreviewError::Render {
            page,
            reason: format!("could not encode the thumbnail as JPEG: {error}"),
        })?;
    Ok(bytes)
}

fn map_io_error(error: io::Error, path: &Path) -> PreviewError {
    match error.kind() {
        io::ErrorKind::NotFound => PreviewError::FileNotFound {
            path: path.to_path_buf(),
        },
        _ => PreviewError::Io { source: error },
    }
}

fn map_load_error(error: PdfiumError, path: &Path) -> PreviewError {
    match error {
        PdfiumError::IoError(source) => map_io_error(source, path),
        PdfiumError::PdfiumLibraryInternalError(inner) => match inner {
            // SecurityError means the document uses an encryption scheme we
            // cannot open without credentials; treat it like a locked file.
            PdfiumInternalError::PasswordError | PdfiumInternalError::SecurityError => {
                PreviewError::PasswordProtected {
                    path: path.to_path_buf(),
                }
            }
            PdfiumInternalError::FileError => PreviewError::Corrupted {
                path: path.to_path_buf(),
                reason: "the file could not be read as a PDF".to_owned(),
            },
            PdfiumInternalError::FormatError => PreviewError::Corrupted {
                path: path.to_path_buf(),
                reason: "the PDF structure is invalid or damaged".to_owned(),
            },
            PdfiumInternalError::PageError => PreviewError::Corrupted {
                path: path.to_path_buf(),
                reason: "a page could not be loaded".to_owned(),
            },
            PdfiumInternalError::Unknown => PreviewError::Corrupted {
                path: path.to_path_buf(),
                reason: "PDFium could not load the document".to_owned(),
            },
        },
        PdfiumError::LoadLibraryError(_)
        | PdfiumError::LoadLibraryFunctionNameError(_)
        | PdfiumError::PdfiumLibraryBindingsAlreadyInitialized => PreviewError::EngineUnavailable {
            detail: "the PDFium bindings are unavailable or already initialized".to_owned(),
        },
        other => PreviewError::Corrupted {
            path: path.to_path_buf(),
            reason: other.to_string(),
        },
    }
}

fn map_render_error(error: PdfiumError, page: u32) -> PreviewError {
    match error {
        PdfiumError::PageIndexOutOfBounds => PreviewError::Render {
            page,
            reason: "page index is out of bounds".to_owned(),
        },
        other => PreviewError::Render {
            page,
            reason: other.to_string(),
        },
    }
}

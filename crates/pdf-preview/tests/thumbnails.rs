//! Public-API tests for the thumbnail engine.
//!
//! PDF tests build their input documents programmatically. The live PDFium
//! scenarios run only when the bundled library is present (or when
//! `PDFIUM_LIBRARY_DIR` points at a folder containing it); otherwise the test
//! prints a skip note and succeeds, so `cargo test` works on machines without
//! the binary. All live scenarios share one engine because PDFium's bindings
//! are process-global and can only be initialized once.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use lopdf::{Document, EncryptionState, EncryptionVersion, Permissions};
use pdf_preview::{PdfiumEngine, PreviewError, MAX_CACHE_BYTES, MAX_CACHE_ENTRIES};
use pdfium_render::prelude::Pdfium;

type TestResult = Result<(), Box<dyn Error>>;

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, Box<dyn Error>> {
        for _ in 0..1024 {
            let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("pdf-preview-test-{label}-{}-{id}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(Box::new(error)),
            }
        }
        Err("could not create a unique test directory".into())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Builds a valid PDF with `page_count` A4 pages. Each page has a colored
/// rectangle and a line of text so the rendered thumbnail is not blank.
fn sample_pdf(page_count: usize) -> Vec<u8> {
    let mut pdf: Vec<u8> = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets: Vec<usize> = Vec::new();

    offsets.push(pdf.len());
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    let kids: Vec<String> = (0..page_count)
        .map(|index| format!("{} 0 R", 3 + index * 2))
        .collect();
    offsets.push(pdf.len());
    pdf.extend_from_slice(
        format!(
            "2 0 obj\n<< /Type /Pages /Kids [{}] /Count {page_count} >>\nendobj\n",
            kids.join(" ")
        )
        .as_bytes(),
    );

    for index in 0..page_count {
        let page_object = 3 + index * 2;
        let content_object = page_object + 1;
        let content = format!(
            "q 0.06 0.46 0.43 rg 72 700 450 90 re f Q \
             BT /F1 28 Tf 72 760 Td (PDF Toolkit page {}) Tj ET",
            index + 1
        );

        offsets.push(pdf.len());
        pdf.extend_from_slice(
            format!(
                "{page_object} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
                 /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 \
                 /BaseFont /Helvetica >> >> >> /Contents {content_object} 0 R >>\nendobj\n"
            )
            .as_bytes(),
        );
        offsets.push(pdf.len());
        pdf.extend_from_slice(
            format!(
                "{content_object} 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n",
                content.len()
            )
            .as_bytes(),
        );
    }

    let xref_offset = pdf.len();
    let size = offsets.len() + 1;
    pdf.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {size} /Root 1 0 R \
             /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>] >>\n\
             startxref\n{xref_offset}\n%%EOF\n"
        )
        .as_bytes(),
    );
    pdf
}

/// Encrypts a one-page PDF with a non-empty user password using lopdf
/// (test-only dependency already used by pdf-core).
fn password_protected_pdf() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut document = Document::load_mem(&sample_pdf(1))?;
    let state = {
        let version = EncryptionVersion::V1 {
            document: &document,
            owner_password: "owner-secret",
            user_password: "user-secret",
            permissions: Permissions::PRINTABLE,
        };
        EncryptionState::try_from(version)?
    };
    document.encrypt(&state)?;
    let mut output = Vec::new();
    document.save_to(&mut output)?;
    Ok(output)
}

fn library_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PDFIUM_LIBRARY_DIR").map(PathBuf::from) {
        return Pdfium::pdfium_platform_library_name_at_path(&dir)
            .is_file()
            .then_some(dir);
    }
    let resources = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("resources");
    ["pdfium-linux-x64", "pdfium"]
        .into_iter()
        .map(|name| resources.join(name))
        .find(|dir| Pdfium::pdfium_platform_library_name_at_path(dir).is_file())
}

fn expect_error<T>(
    result: Result<T, PreviewError>,
    context: &str,
) -> Result<PreviewError, Box<dyn Error>> {
    match result {
        Ok(_) => Err(format!("{context}: expected an error but rendering succeeded").into()),
        Err(error) => Ok(error),
    }
}

#[test]
fn missing_library_directory_is_reported_as_engine_unavailable() -> TestResult {
    let temp = TempDir::new("missing-lib")?;
    let empty_dir = temp.path.join("no-library-here");
    let error = expect_error(PdfiumEngine::load(&empty_dir), "empty library dir")?;
    assert!(matches!(error, PreviewError::EngineUnavailable { .. }));
    assert_eq!(error.code(), "PREVIEW_UNAVAILABLE");
    Ok(())
}

#[test]
fn invalid_library_file_is_reported_as_engine_unavailable() -> TestResult {
    let temp = TempDir::new("bad-lib")?;
    let fake_dir = temp.path.join("fake-library");
    fs::create_dir(&fake_dir)?;
    let library_path = Pdfium::pdfium_platform_library_name_at_path(&fake_dir);
    fs::write(&library_path, b"this is not a shared library")?;

    let error = expect_error(PdfiumEngine::load(&fake_dir), "invalid library file")?;
    assert!(matches!(error, PreviewError::EngineUnavailable { .. }));
    assert_eq!(error.code(), "PREVIEW_UNAVAILABLE");
    Ok(())
}

#[test]
fn live_pdfium_renders_pages_caches_and_reports_file_errors() -> TestResult {
    let Some(library_dir) = library_dir() else {
        eprintln!(
            "skipping live PDFium test: library not found; set PDFIUM_LIBRARY_DIR \
             or place the PDFium library in resources/pdfium (Windows) or \
             resources/pdfium-linux-x64 (Linux)"
        );
        return Ok(());
    };

    let engine = PdfiumEngine::load(&library_dir)?;
    let temp = TempDir::new("live")?;

    // 1. A typical Arabic-named A4 file with spaces renders at 160 px wide.
    let input = temp.path.join("تقرير نهائي.pdf");
    let original_bytes = sample_pdf(2);
    fs::write(&input, &original_bytes)?;

    let before = engine.cache_stats();
    let first_started = Instant::now();
    let jpeg = engine.render_thumbnail(&input, 1, 160)?;
    let first_ms = first_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF], "expected a JPEG header");
    let image = image::load_from_memory(&jpeg)?;
    assert_eq!(image.width(), 160);
    assert!(
        (i64::from(image.height()) - 226).abs() <= 2,
        "A4 at 160 px should be about 226 px tall, got {}",
        image.height()
    );
    let after_first = engine.cache_stats();
    assert_eq!(after_first.misses - before.misses, 1);
    assert_eq!(after_first.hits - before.hits, 0);
    assert_eq!(after_first.entries, 1);

    // 2. The same page is served from the in-memory cache.
    let cached_started = Instant::now();
    let cached = engine.render_thumbnail(&input, 1, 160)?;
    let cached_ms = cached_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cached, jpeg);
    let after_hit = engine.cache_stats();
    assert_eq!(after_hit.hits - after_first.hits, 1);
    assert_eq!(after_hit.misses, after_first.misses);
    assert_eq!(after_hit.entries, 1);

    // 3. Page 2 renders; pages outside 1..=2 are typed errors, not panics.
    let page_two = engine.render_thumbnail(&input, 2, 160)?;
    assert_eq!(image::load_from_memory(&page_two)?.width(), 160);

    let error = expect_error(engine.render_thumbnail(&input, 3, 160), "page 3")?;
    assert!(
        matches!(
            error,
            PreviewError::PageOutOfBounds {
                page: 3,
                page_count: 2
            }
        ),
        "unexpected error: {error:?}"
    );
    assert_eq!(error.code(), "PAGE_OUT_OF_BOUNDS");

    let error = expect_error(engine.render_thumbnail(&input, 0, 160), "page 0")?;
    assert!(matches!(error, PreviewError::InvalidPage { page: 0 }));
    assert_eq!(error.code(), "INVALID_INPUT");

    // 4. Small widths are clamped to the minimum (32 px).
    let narrow = engine.render_thumbnail(&input, 1, 1)?;
    assert_eq!(image::load_from_memory(&narrow)?.width(), 32);
    let narrow_repeat = engine.render_thumbnail(&input, 1, 32)?;
    assert_eq!(narrow, narrow_repeat);

    // 5. Large widths are clamped to the maximum (1024 px).
    let wide = engine.render_thumbnail(&input, 2, 50_000)?;
    let wide_image = image::load_from_memory(&wide)?;
    assert_eq!(wide_image.width(), 1024);
    let wide_repeat = engine.render_thumbnail(&input, 2, 1024)?;
    assert_eq!(wide, wide_repeat);

    // 6. Missing and corrupted files are reported with stable codes.
    let missing = temp.path.join("مفقود.pdf");
    let error = expect_error(engine.render_thumbnail(&missing, 1, 160), "missing file")?;
    assert!(matches!(error, PreviewError::FileNotFound { .. }));
    assert_eq!(error.code(), "FILE_NOT_FOUND");

    let corrupted = temp.path.join("ملف تالف.pdf");
    fs::write(&corrupted, b"%PDF-1.7\nthis is not a real pdf\n")?;
    let error = expect_error(
        engine.render_thumbnail(&corrupted, 1, 160),
        "corrupted file",
    )?;
    assert!(
        matches!(error, PreviewError::Corrupted { .. }),
        "unexpected error: {error:?}"
    );
    assert_eq!(error.code(), "CORRUPTED");

    // 7. Password-protected files are reported as locked.
    let protected = temp.path.join("ملف محمي.pdf");
    fs::write(&protected, password_protected_pdf()?)?;
    let error = expect_error(
        engine.render_thumbnail(&protected, 1, 160),
        "password-protected file",
    )?;
    assert!(
        matches!(error, PreviewError::PasswordProtected { .. }),
        "unexpected error: {error:?}"
    );
    assert_eq!(error.code(), "PASSWORD_PROTECTED");

    // 8. Editing a file invalidates its cached pages (mtime is part of the key).
    let mutating = temp.path.join("يتغير.pdf");
    fs::write(&mutating, sample_pdf(2))?;
    let _ = engine.render_thumbnail(&mutating, 2, 160)?;
    let before_modify = engine.cache_stats();

    fs::write(&mutating, sample_pdf(1))?;
    let file = fs::OpenOptions::new().write(true).open(&mutating)?;
    file.set_modified(SystemTime::now() + Duration::from_secs(30))?;
    drop(file);

    let _ = engine.render_thumbnail(&mutating, 1, 160)?;
    let after_modify = engine.cache_stats();
    assert_eq!(
        after_modify.misses - before_modify.misses,
        1,
        "modified file must not reuse the cached page"
    );

    let error = expect_error(
        engine.render_thumbnail(&mutating, 2, 160),
        "removed page 2 after edit",
    )?;
    assert!(
        matches!(
            error,
            PreviewError::PageOutOfBounds {
                page: 2,
                page_count: 1
            }
        ),
        "stale cached page 2 survived the edit: {error:?}"
    );

    // 9. A 500-page document renders only the requested pages, on demand.
    let large = temp.path.join("مستند كبير.pdf");
    let large_bytes = sample_pdf(500);
    fs::write(&large, &large_bytes)?;

    let large_first_started = Instant::now();
    let large_first = engine.render_thumbnail(&large, 1, 160)?;
    let large_first_ms = large_first_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(image::load_from_memory(&large_first)?.width(), 160);

    let large_last_started = Instant::now();
    let large_last = engine.render_thumbnail(&large, 500, 160)?;
    let large_last_ms = large_last_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(image::load_from_memory(&large_last)?.width(), 160);

    let stats = engine.cache_stats();
    assert!(stats.entries <= MAX_CACHE_ENTRIES);
    assert!(stats.bytes <= MAX_CACHE_BYTES);

    // 10. Rendering never modifies the original files.
    assert_eq!(fs::read(&input)?, original_bytes);
    assert_eq!(fs::read(&large)?, large_bytes);

    eprintln!(
        "pdfium live test: first A4 thumbnail 160px = {first_ms:.1} ms, cached = {cached_ms:.3} ms, \
         500-page doc page 1 = {large_first_ms:.1} ms, page 500 = {large_last_ms:.1} ms, \
         cache entries = {} ({} bytes)",
        stats.entries, stats.bytes
    );
    Ok(())
}

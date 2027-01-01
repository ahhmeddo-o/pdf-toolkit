//! Offline document scanning with the `image` crate only: decode an image,
//! detect the paper quadrilateral against the background, correct perspective,
//! and apply a scanner-style filter (enhanced color, soft grayscale, or clean
//! black-and-white). Never touches the original file and never uses the
//! network. Output goes to temporary files owned by the caller.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, GrayImage, ImageDecoder, ImageEncoder, ImageReader, Limits,
    Rgb, RgbImage,
};
use pdf_core::PdfError;

/// Longest side kept while processing; protects memory on phone photos while
/// keeping enough pixels for clean black-and-white text on 12 MP captures.
const MAX_WORK_SIDE: u32 = 4096;
/// Longest side used for edge detection; small enough for a fast scan.
const DETECT_SIDE: u32 = 720;
/// Output JPEG quality for scanned pages.
const SCAN_JPEG_QUALITY: u8 = 90;
const PREVIEW_JPEG_QUALITY: u8 = 86;
/// Interactive modal previews work on a bounded copy of the photo so each edit
/// re-render stays fast; the full-resolution pipeline above is unchanged.
const RESULT_PREVIEW_SIDE: u32 = 960;
const EDITOR_PREVIEW_SIDE: u32 = 1400;
const THUMB_WORK_SIDE: u32 = 640;
const THUMB_PREVIEW_SIDE: u32 = 180;
const EDITOR_JPEG_QUALITY: u8 = 88;
const THUMB_JPEG_QUALITY: u8 = 82;
/// Contrast is neutral inside this range; values outside are clamped.
const CONTRAST_MIN: i16 = -100;
const CONTRAST_MAX: i16 = 100;
/// A4's long side in inches. Scanned pages have no reliable physical size, so
/// the output resolution metadata maps the long side onto A4: `FitImage`
/// pages then come out A4-sized instead of shrinking with the source pixels.
const A4_LONG_SIDE_INCHES: f32 = 11.692_913;
/// Standard print resolutions for A4 scans. Smaller pages are upscaled to the
/// target long side so printed text is smooth and the embedded DPI is
/// predictable; larger captures keep their native pixels and honest DPI.
const TARGET_DPI_COLOR: u16 = 200;
const TARGET_DPI_GRAY: u16 = 300;
const TARGET_DPI_BW: u16 = 300;
const COLOR_VIBRANCE: f32 = 0.35;
/// Tone curve inputs for soft grayscale: solid ink starts near the darkest
/// fraction, while paper sits above the bright fraction. Values at or above
/// the white point are clipped to pure white so paper grain disappears.
const SOFT_GRAY_BLACK_FRACTION: f64 = 0.004;
const SOFT_GRAY_WHITE_FRACTION: f64 = 0.70;
const SOFT_GRAY_WHITE_MARGIN: u8 = 5;
const SOFT_GRAY_MIN_SPAN: u8 = 32;
/// Below this spread between the dark and paper percentiles a flattened page
/// is considered blank: only paper grain and sensor noise are left.
const FLATTENED_BLANK_MIN_SPAN: u8 = 40;

fn scan_dpi(width: u32, height: u32) -> u16 {
    let long_side = width.max(height).max(1) as f32;
    (long_side / A4_LONG_SIDE_INCHES).round().clamp(1.0, 600.0) as u16
}

fn target_long_side(dpi: u16) -> u32 {
    (f32::from(dpi) * A4_LONG_SIDE_INCHES).round().max(1.0) as u32
}

/// Output pixel size and DPI for a scan: upscale small captures to the target
/// A4-long-side resolution, leave larger ones untouched.
fn output_size(width: u32, height: u32, target_dpi: u16) -> (u32, u32, u16) {
    if width == 0 || height == 0 {
        return (width.max(1), height.max(1), target_dpi);
    }
    let long_side = width.max(height);
    let target_long = target_long_side(target_dpi);
    if long_side >= target_long {
        return (width, height, scan_dpi(width, height));
    }
    let scale = target_long as f32 / long_side as f32;
    let scaled_width = ((width as f32 * scale).round() as u32).max(1);
    let scaled_height = ((height as f32 * scale).round() as u32).max(1);
    if width >= height {
        (target_long, scaled_height, target_dpi)
    } else {
        (scaled_width, target_long, target_dpi)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanFilter {
    Off,
    Color,
    /// Soft scanner grayscale: white paper, dark text, faint tones preserved.
    Gray,
    Bw,
}

impl ScanFilter {
    pub const fn is_on(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Bw | Self::Gray => "png",
            _ => "jpg",
        }
    }
}

/// A point normalized to the image frame: `(0, 0)` is the top-left corner and
/// `(1, 1)` the bottom-right, independent of the image's pixel size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NormPoint {
    pub x: f32,
    pub y: f32,
}

/// Four manual crop corners in the rotated image frame, ordered clockwise:
/// top-left, top-right, bottom-right, bottom-left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NormQuad {
    pub corners: [NormPoint; 4],
}

impl NormQuad {
    pub const fn full() -> Self {
        Self {
            corners: [
                NormPoint { x: 0.0, y: 0.0 },
                NormPoint { x: 1.0, y: 0.0 },
                NormPoint { x: 1.0, y: 1.0 },
                NormPoint { x: 0.0, y: 1.0 },
            ],
        }
    }

    fn from_pixels(quad: [Point; 4], width: u32, height: u32) -> Self {
        let max_x = width.saturating_sub(1).max(1) as f32;
        let max_y = height.saturating_sub(1).max(1) as f32;
        let mut corners = [NormPoint { x: 0.0, y: 0.0 }; 4];
        for (slot, point) in corners.iter_mut().zip(quad.iter()) {
            *slot = NormPoint {
                x: (point.x / max_x).clamp(0.0, 1.0),
                y: (point.y / max_y).clamp(0.0, 1.0),
            };
        }
        Self { corners }
    }

    fn to_pixels(self, width: u32, height: u32) -> [Point; 4] {
        let max_x = width.saturating_sub(1).max(1) as f32;
        let max_y = height.saturating_sub(1).max(1) as f32;
        [
            Point {
                x: self.corners[0].x * max_x,
                y: self.corners[0].y * max_y,
            },
            Point {
                x: self.corners[1].x * max_x,
                y: self.corners[1].y * max_y,
            },
            Point {
                x: self.corners[2].x * max_x,
                y: self.corners[2].y * max_y,
            },
            Point {
                x: self.corners[3].x * max_x,
                y: self.corners[3].y * max_y,
            },
        ]
    }

    fn is_full_frame(self) -> bool {
        let eps = 1e-4;
        self.corners[0].x.abs() < eps
            && self.corners[0].y.abs() < eps
            && (self.corners[1].x - 1.0).abs() < eps
            && self.corners[1].y.abs() < eps
            && (self.corners[2].x - 1.0).abs() < eps
            && (self.corners[2].y - 1.0).abs() < eps
            && self.corners[3].x.abs() < eps
            && (self.corners[3].y - 1.0).abs() < eps
    }
}

/// Per-image scan adjustments made in the preview modal. Neutral edits produce
/// exactly the same output as the automatic pipeline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScanEdits {
    /// Quarter turns clockwise, `0..=3`.
    pub rotation: u8,
    /// Manual crop in the rotated frame; `None` keeps automatic page detection.
    pub crop: Option<NormQuad>,
    /// Extra contrast, `-100..=100`; `0` leaves the filter untouched.
    pub contrast: i16,
}

impl Default for ScanEdits {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanEdits {
    pub const fn new() -> Self {
        Self {
            rotation: 0,
            crop: None,
            contrast: 0,
        }
    }

    /// Clamps every field into range and drops a crop that is not a valid
    /// clockwise convex quadrilateral.
    pub fn sanitized(mut self) -> Self {
        self.rotation %= 4;
        self.contrast = self.contrast.clamp(CONTRAST_MIN, CONTRAST_MAX);
        self.crop = self.crop.and_then(|quad| sanitize_quad(&quad));
        self
    }

    pub fn is_neutral(&self) -> bool {
        let clean = self.sanitized();
        clean.rotation == 0 && clean.crop.is_none() && clean.contrast == 0
    }

    /// Rotates the image a quarter turn clockwise and moves a manual crop with
    /// the pixels, so the selected paper area stays selected.
    pub fn rotate_cw(&mut self) {
        self.rotation = (self.rotation + 1) % 4;
        self.crop = self.crop.and_then(|quad| {
            let c = quad.corners;
            let map = |p: NormPoint| NormPoint {
                x: 1.0 - p.y,
                y: p.x,
            };
            sanitize_quad(&NormQuad {
                corners: [map(c[3]), map(c[0]), map(c[1]), map(c[2])],
            })
        });
    }

    /// Rotates the image a quarter turn counterclockwise.
    pub fn rotate_ccw(&mut self) {
        self.rotation = (self.rotation + 3) % 4;
        self.crop = self.crop.and_then(|quad| {
            let c = quad.corners;
            let map = |p: NormPoint| NormPoint {
                x: p.y,
                y: 1.0 - p.x,
            };
            sanitize_quad(&NormQuad {
                corners: [map(c[1]), map(c[2]), map(c[3]), map(c[0])],
            })
        });
    }
}

fn valid_quad_shape(quad: &NormQuad) -> bool {
    let c = quad.corners;
    let mut area = 0.0f32;
    for point in c {
        if !point.x.is_finite()
            || !point.y.is_finite()
            || !(0.0..=1.0).contains(&point.x)
            || !(0.0..=1.0).contains(&point.y)
        {
            return false;
        }
    }
    for i in 0..4 {
        let a = c[i];
        let b = c[(i + 1) % 4];
        let d = c[(i + 2) % 4];
        let cross = (b.x - a.x) * (d.y - b.y) - (b.y - a.y) * (d.x - b.x);
        if cross <= 0.0004 {
            return false;
        }
        let edge = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        if edge < 0.02 {
            return false;
        }
        area += a.x * b.y - b.x * a.y;
    }
    area.abs() * 0.5 >= 0.01
}

fn sanitize_quad(quad: &NormQuad) -> Option<NormQuad> {
    let mut clamped = *quad;
    for point in &mut clamped.corners {
        point.x = if point.x.is_finite() {
            point.x.clamp(0.0, 1.0)
        } else {
            return None;
        };
        point.y = if point.y.is_finite() {
            point.y.clamp(0.0, 1.0)
        } else {
            return None;
        };
    }
    valid_quad_shape(&clamped).then_some(clamped)
}

/// Moves one crop corner to a normalized position. Returns `false` (leaving
/// the quad untouched) when the move would cross edges or collapse the crop.
pub fn move_corner(quad: &mut NormQuad, corner: usize, x: f32, y: f32) -> bool {
    if corner >= 4 || !x.is_finite() || !y.is_finite() {
        return false;
    }
    let mut candidate = *quad;
    candidate.corners[corner] = NormPoint {
        x: x.clamp(0.0, 1.0),
        y: y.clamp(0.0, 1.0),
    };
    if valid_quad_shape(&candidate) {
        let changed = candidate != *quad;
        *quad = candidate;
        changed
    } else {
        false
    }
}

fn contrast_lut(contrast: i16) -> Option<[u8; 256]> {
    let contrast = contrast.clamp(CONTRAST_MIN, CONTRAST_MAX);
    if contrast == 0 {
        return None;
    }
    let strength = f32::from(contrast) / 100.0;
    let mut lut = [0u8; 256];
    for (value, slot) in lut.iter_mut().enumerate() {
        let t = value as f32 / 255.0;
        let shaped = if strength > 0.0 {
            // Smoothstep S-curve: deepens midtones while keeping 0 and 255 fixed.
            let s = t * t * (3.0 - 2.0 * t);
            t + (s - t) * strength
        } else {
            // Compress toward mid-gray for softer tones.
            let amount = -strength * 0.6;
            0.5 + (t - 0.5) * (1.0 - amount)
        };
        *slot = (shaped * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    Some(lut)
}

// ---------------------------------------------------------------------------
// Temporary output folder
// ---------------------------------------------------------------------------

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Owns a unique temp folder for scanned pages and removes it on drop, so
/// cancelled and failed runs leave nothing behind either.
pub struct TempImages {
    dir: PathBuf,
}

impl TempImages {
    pub fn new(run_id: u64) -> Result<Self, PdfError> {
        let pid = std::process::id();
        let base = std::env::temp_dir();
        for _ in 0..32 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("pdf-toolkit-scan-{pid}-{run_id}-{seq}"));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self { dir }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(PdfError::Io(error)),
            }
        }
        Err(PdfError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a scan temp folder",
        )))
    }

    pub fn path_for(&self, index: usize, extension: &str) -> PathBuf {
        self.dir
            .join(format!("page-{:05}.{extension}", index.saturating_add(1)))
    }
}

impl Drop for TempImages {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------------------
// Public processing API
// ---------------------------------------------------------------------------

fn check_cancel(cancel: &Arc<AtomicBool>) -> Result<(), PdfError> {
    if cancel.load(Ordering::SeqCst) {
        Err(PdfError::Cancelled)
    } else {
        Ok(())
    }
}

/// Processes one input image into `output` (JPEG for off/enhanced color, 8-bit
/// grayscale PNG for soft grayscale and black-and-white). Scanned pages are
/// resampled to a standard A4 print resolution; the input file is only read,
/// never modified.
#[cfg(test)]
fn process_image(
    input: &Path,
    output: &Path,
    filter: ScanFilter,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    process_image_with_edits(input, output, filter, ScanEdits::default(), cancel)
}

/// Processes one input image with per-image rotation, manual crop, and extra
/// contrast applied before encoding. Edits are ignored when `filter` is
/// [`ScanFilter::Off`], which always copies the image upright and untouched.
pub fn process_image_with_edits(
    input: &Path,
    output: &Path,
    filter: ScanFilter,
    edits: ScanEdits,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    check_cancel(cancel)?;
    let image = decode_upright(input)?;
    check_cancel(cancel)?;
    let processed = if filter.is_on() {
        let edits = edits.sanitized();
        let geometry = scan_geometry(image, &edits, cancel)?;
        check_cancel(cancel)?;
        apply_filter_with_contrast(geometry, filter, edits.contrast, cancel)?
    } else {
        Processed::Rgb(image)
    };
    check_cancel(cancel)?;
    match (processed, filter) {
        (Processed::Rgb(rgb), ScanFilter::Color) => {
            let (width, height, dpi) = output_size(rgb.width(), rgb.height(), TARGET_DPI_COLOR);
            let sized = resize_rgb_output(rgb, width, height, cancel)?;
            encode_rgb_jpeg(&sized, output, SCAN_JPEG_QUALITY, Some(dpi))
        }
        (Processed::Rgb(rgb), _) => {
            let dpi = scan_dpi(rgb.width(), rgb.height());
            encode_rgb_jpeg(&rgb, output, SCAN_JPEG_QUALITY, Some(dpi))
        }
        (Processed::Gray(gray), ScanFilter::Bw) => {
            let (width, height, dpi) = output_size(gray.width(), gray.height(), TARGET_DPI_BW);
            // Nearest keeps every pixel strictly black or white after upscaling.
            let sized = resize_gray_output(gray, width, height, true, cancel)?;
            encode_gray_png(&sized, output, dpi)
        }
        (Processed::Gray(gray), _) => {
            let (width, height, dpi) = output_size(gray.width(), gray.height(), TARGET_DPI_GRAY);
            let sized = resize_gray_output(gray, width, height, false, cancel)?;
            encode_gray_png(&sized, output, dpi)
        }
    }
}

fn resize_rgb_output(
    image: RgbImage,
    width: u32,
    height: u32,
    cancel: &Arc<AtomicBool>,
) -> Result<RgbImage, PdfError> {
    check_cancel(cancel)?;
    if image.width() == width && image.height() == height {
        return Ok(image);
    }
    let resized = image::imageops::resize(&image, width, height, FilterType::Triangle);
    check_cancel(cancel)?;
    Ok(resized)
}

fn resize_gray_output(
    image: GrayImage,
    width: u32,
    height: u32,
    nearest: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<GrayImage, PdfError> {
    check_cancel(cancel)?;
    if image.width() == width && image.height() == height {
        return Ok(image);
    }
    let filter = if nearest {
        FilterType::Nearest
    } else {
        FilterType::Triangle
    };
    let resized = image::imageops::resize(&image, width, height, filter);
    check_cancel(cancel)?;
    Ok(resized)
}

// ---------------------------------------------------------------------------
// Interactive preview session
// ---------------------------------------------------------------------------

/// JPEG bytes plus the pixel size they decode to.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewJpeg {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Rotated working image for the crop editor plus the detected page quad.
pub struct EditorFrame {
    pub image: PreviewJpeg,
    pub auto_quad: Option<NormQuad>,
}

/// Decoded, reduced copy of one photo kept while the preview modal is open so
/// crop, rotation, filter, and contrast edits can be previewed without
/// re-reading or re-filtering the full-resolution file for every change.
pub struct PreviewSession {
    base: RgbImage,
    detections: Mutex<HashMap<u8, Option<Arc<Detection>>>>,
}

impl PreviewSession {
    pub fn open(input: &Path, cancel: &Arc<AtomicBool>) -> Result<Self, PdfError> {
        check_cancel(cancel)?;
        let image = decode_upright(input)?;
        check_cancel(cancel)?;
        let base = fit_rgb_within(&image, EDITOR_PREVIEW_SIDE);
        Ok(Self {
            base,
            detections: Mutex::new(HashMap::new()),
        })
    }

    fn lock_detections(&self) -> std::sync::MutexGuard<'_, HashMap<u8, Option<Arc<Detection>>>> {
        self.detections
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn detect_cached(
        &self,
        rotated: &RgbImage,
        rotation: u8,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Arc<Detection>>, PdfError> {
        let rotation = rotation % 4;
        if let Some(cached) = self.lock_detections().get(&rotation) {
            return Ok(cached.clone());
        }
        check_cancel(cancel)?;
        let detection = detect_document_detail(rotated).map(Arc::new);
        check_cancel(cancel)?;
        self.lock_detections().insert(rotation, detection.clone());
        Ok(detection)
    }

    /// Rotated source image for the crop editor (with room for the magnifier)
    /// and the automatic page quad in the same frame, normalized to `0..=1`.
    pub fn editor_frame(
        &self,
        rotation: u8,
        cancel: &Arc<AtomicBool>,
    ) -> Result<EditorFrame, PdfError> {
        check_cancel(cancel)?;
        let rotation = rotation % 4;
        let rotated = rotate_rgb_clockwise(self.base.clone(), rotation);
        check_cancel(cancel)?;
        let auto_quad = self
            .detect_cached(&rotated, rotation, cancel)?
            .map(|detection| {
                NormQuad::from_pixels(detection.quad, rotated.width(), rotated.height())
            })
            .filter(valid_quad_shape);
        check_cancel(cancel)?;
        let image = encode_jpeg_bytes(&rotated, EDITOR_JPEG_QUALITY)?;
        Ok(EditorFrame { image, auto_quad })
    }

    /// Filtered result preview at up to [`RESULT_PREVIEW_SIDE`] on the long side.
    pub fn render_result(
        &self,
        filter: ScanFilter,
        edits: ScanEdits,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PreviewJpeg, PdfError> {
        self.render_preview(
            filter,
            edits,
            RESULT_PREVIEW_SIDE,
            RESULT_PREVIEW_SIDE,
            PREVIEW_JPEG_QUALITY,
            cancel,
        )
    }

    /// Small filter thumbnail at up to [`THUMB_PREVIEW_SIDE`] on the long side.
    pub fn render_thumbnail(
        &self,
        filter: ScanFilter,
        edits: ScanEdits,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PreviewJpeg, PdfError> {
        self.render_preview(
            filter,
            edits,
            THUMB_WORK_SIDE,
            THUMB_PREVIEW_SIDE,
            THUMB_JPEG_QUALITY,
            cancel,
        )
    }

    fn render_preview(
        &self,
        filter: ScanFilter,
        edits: ScanEdits,
        work_side: u32,
        output_side: u32,
        quality: u8,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PreviewJpeg, PdfError> {
        check_cancel(cancel)?;
        if !filter.is_on() {
            let upright = fit_rgb_within(&self.base, output_side);
            return encode_jpeg_bytes(&upright, quality);
        }
        let edits = edits.sanitized();
        let rotated = rotate_rgb_clockwise(self.base.clone(), edits.rotation);
        check_cancel(cancel)?;
        let geometry = if let Some(quad) = edits.crop {
            if quad.is_full_frame() {
                rotated
            } else {
                let (width, height) = rotated.dimensions();
                warp_perspective_inner(&rotated, quad.to_pixels(width, height), None, cancel)?
            }
        } else {
            match self.detect_cached(&rotated, edits.rotation, cancel)? {
                Some(detection) => warp_perspective_masked(&rotated, &detection, cancel)?,
                None => rotated,
            }
        };
        check_cancel(cancel)?;
        // Filtering at a moderate size keeps each preview fast while staying
        // representative of the full-resolution output.
        let working = fit_rgb_within(&geometry, work_side);
        check_cancel(cancel)?;
        let processed = apply_filter_with_contrast(working, filter, edits.contrast, cancel)?;
        check_cancel(cancel)?;
        // The filter LUTs already ran at working size; only the result preview
        // needs an additional size bound when the caller asks for a thumbnail.
        let rgb = match processed {
            Processed::Rgb(rgb) => rgb,
            Processed::Gray(gray) => gray_to_rgb(&gray),
        };
        let sized = if rgb.width().max(rgb.height()) > output_side {
            fit_rgb_within(&rgb, output_side)
        } else {
            rgb
        };
        encode_jpeg_bytes(&sized, quality)
    }
}

fn fit_rgb_within(image: &RgbImage, max_side: u32) -> RgbImage {
    let (width, height) = image.dimensions();
    let long_side = width.max(height);
    if width == 0 || height == 0 {
        return RgbImage::new(width.max(1), height.max(1));
    }
    if long_side <= max_side {
        return image.clone();
    }
    let scale = max_side as f32 / long_side as f32;
    let new_width = ((width as f32 * scale).round() as u32).clamp(1, max_side);
    let new_height = ((height as f32 * scale).round() as u32).clamp(1, max_side);
    image::imageops::resize(image, new_width, new_height, FilterType::Triangle)
}

fn gray_to_rgb(gray: &GrayImage) -> RgbImage {
    let (width, height) = gray.dimensions();
    let mut rgb = RgbImage::new(width, height);
    for (dst, &value) in rgb.pixels_mut().zip(gray.as_raw().iter()) {
        *dst = Rgb([value, value, value]);
    }
    rgb
}

fn encode_jpeg_bytes(image: &RgbImage, quality: u8) -> Result<PreviewJpeg, PdfError> {
    let mut bytes = Vec::new();
    {
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
        encoder
            .encode(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgb8,
            )
            .map_err(encode_error)?;
    }
    Ok(PreviewJpeg {
        bytes,
        width: image.width(),
        height: image.height(),
    })
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

fn decode_error(path: &Path, error: image::ImageError) -> PdfError {
    match error {
        image::ImageError::Unsupported(_) => PdfError::UnsupportedImage {
            path: path.to_path_buf(),
            format: "unsupported".to_owned(),
        },
        other => PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: other.to_string(),
        },
    }
}

fn decode_upright(path: &Path) -> Result<RgbImage, PdfError> {
    let mut reader = ImageReader::open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            PdfError::FileNotFound {
                path: path.to_path_buf(),
            }
        } else {
            PdfError::Io(error)
        }
    })?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let reader = reader.with_guessed_format().map_err(PdfError::Io)?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| decode_error(path, error))?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut decoded =
        DynamicImage::from_decoder(decoder).map_err(|error| decode_error(path, error))?;
    decoded.apply_orientation(orientation);
    if decoded.width() == 0 || decoded.height() == 0 {
        return Err(PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: "image has zero width or height".to_owned(),
        });
    }
    if decoded.width() > MAX_WORK_SIDE || decoded.height() > MAX_WORK_SIDE {
        decoded = decoded.resize(MAX_WORK_SIDE, MAX_WORK_SIDE, FilterType::Triangle);
    }

    // Flatten transparency onto white, like the scanner pipeline expects an
    // opaque sheet of paper.
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut rgb = RgbImage::new(width, height);
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let alpha = u16::from(src[3]);
        let inv = 255 - alpha;
        let blend =
            |channel: u8| -> u8 { ((u16::from(channel) * alpha + 255 * inv + 127) / 255) as u8 };
        *dst = Rgb([blend(src[0]), blend(src[1]), blend(src[2])]);
    }
    Ok(rgb)
}

// ---------------------------------------------------------------------------
// Edge detection and perspective correction
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    x: f32,
    y: f32,
}

fn distance(a: Point, b: Point) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

fn luma_u8(pixel: &Rgb<u8>) -> u8 {
    let red = u32::from(pixel[0]);
    let green = u32::from(pixel[1]);
    let blue = u32::from(pixel[2]);
    ((54 * red + 183 * green + 19 * blue + 128) >> 8) as u8
}

/// Chromaticity in the unit-sum plane. Multiplying a colour by an
/// illuminance factor (shading, shadows) leaves it unchanged, which is what
/// lets the detector separate paper from a desk under uneven light.
fn chroma_of(pixel: &Rgb<u8>) -> Option<(f32, f32)> {
    let red = f32::from(pixel[0]);
    let green = f32::from(pixel[1]);
    let blue = f32::from(pixel[2]);
    let sum = red + green + blue;
    if sum < 12.0 {
        return None;
    }
    Some((red / sum, green / sum))
}

fn median_f32(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

fn sorted_percentile(values: &mut [f32], fraction: f64) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    let index = ((values.len() - 1) as f64 * fraction.clamp(0.0, 1.0)).round() as usize;
    values[index.min(values.len() - 1)]
}

struct BorderModel {
    chroma: [f32; 2],
    luma: f32,
    chroma_limit: f32,
    luma_limit: f32,
    /// True when the frame cuts through the page: the border holds both a
    /// dark background cluster and a substantial bright paper cluster.
    clipped_page: bool,
}

/// Median chromaticity and luminance of the outer border band, plus how much
/// that border naturally varies (grain, noise) so thresholds sit above it.
fn border_model(image: &RgbImage) -> Option<BorderModel> {
    let (w, h) = image.dimensions();
    let band = ((w.min(h) as f32 * 0.02).round() as u32).clamp(2, 12);
    let mut us = Vec::new();
    let mut vs = Vec::new();
    let mut lumas = Vec::new();
    let mut sample = |pixel: &Rgb<u8>| {
        if let Some((u, v)) = chroma_of(pixel) {
            us.push(u);
            vs.push(v);
        }
        lumas.push(f32::from(luma_u8(pixel)));
    };
    for y in 0..h {
        let edge_row = y < band || y >= h.saturating_sub(band);
        if edge_row {
            for x in 0..w {
                sample(image.get_pixel(x, y));
            }
        } else {
            for x in 0..band.min(w) {
                sample(image.get_pixel(x, y));
            }
            for x in w.saturating_sub(band)..w {
                sample(image.get_pixel(x, y));
            }
        }
    }
    if lumas.is_empty() {
        return None;
    }
    let luma = median_f32(&mut lumas);
    let mut luma_dev: Vec<f32> = lumas.iter().map(|value| (value - luma).abs()).collect();
    let luma_p95 = sorted_percentile(&mut luma_dev, 0.95);
    let luma_limit = (luma_p95 * 1.7).clamp(20.0, 110.0);
    let bright = lumas.iter().filter(|&&value| value > luma + 32.0).count();
    let dark = lumas.iter().filter(|&&value| value < luma - 24.0).count();
    let total = lumas.len();
    let clipped_page = bright * 100 >= total * 15 && dark * 100 >= total * 12 && luma_limit >= 80.0;
    let (chroma, chroma_limit) = if us.is_empty() {
        ([0.0, 0.0], 10.0)
    } else {
        let center = [median_f32(&mut us), median_f32(&mut vs)];
        let mut deviations: Vec<f32> = us
            .iter()
            .zip(vs.iter())
            .map(|(&u, &v)| (u - center[0]).hypot(v - center[1]))
            .collect();
        let p95 = sorted_percentile(&mut deviations, 0.95);
        (center, (p95 * 1.7).max(0.035))
    };
    Some(BorderModel {
        chroma,
        luma,
        chroma_limit,
        luma_limit,
        clipped_page,
    })
}

const CHROMA_SCORE_SCALE: f32 = 500.0;

/// Otsu split with its separability `eta` in `[0, 1]`; the feature (chroma
/// vs. brightness) with the higher eta is the one that actually separates
/// paper from background for this photo.
fn otsu_with_eta(hist: &[u64; 256], total: u64) -> Option<(u8, f32)> {
    if total < 2 {
        return None;
    }
    let total_f = total as f64;
    let sum_all: f64 = hist
        .iter()
        .enumerate()
        .map(|(value, &count)| value as f64 * count as f64)
        .sum();
    let sum_sq_all: f64 = hist
        .iter()
        .enumerate()
        .map(|(value, &count)| (value * value) as f64 * count as f64)
        .sum();
    let mean_all = sum_all / total_f;
    let total_var = (sum_sq_all / total_f - mean_all * mean_all).max(0.0);
    if total_var <= 1e-9 {
        return Some((0, 0.0));
    }
    let mut sum_b = 0.0f64;
    let mut weight_b = 0u64;
    let mut best_between = -1.0f64;
    let mut best_threshold = 0u8;
    for (value, &count) in hist.iter().enumerate() {
        weight_b += count;
        if weight_b == 0 {
            continue;
        }
        let weight_f = total.saturating_sub(weight_b);
        if weight_f == 0 {
            break;
        }
        sum_b += value as f64 * count as f64;
        let mean_b = sum_b / weight_b as f64;
        let mean_f = (sum_all - sum_b) / weight_f as f64;
        let between =
            (weight_b as f64 / total_f) * (weight_f as f64 / total_f) * (mean_b - mean_f).powi(2);
        if between > best_between {
            best_between = between;
            best_threshold = value as u8;
        }
    }
    let eta = (best_between.max(0.0) / total_var).clamp(0.0, 1.0) as f32;
    Some((best_threshold, eta))
}

fn percentile_value(hist: &[u64; 256], total: u64, fraction: f64) -> u8 {
    if total == 0 {
        return 0;
    }
    let target = (total as f64 * fraction.clamp(0.0, 1.0)).ceil() as u64;
    let mut cumulative = 0u64;
    for (value, &count) in hist.iter().enumerate() {
        cumulative += count;
        if cumulative >= target.max(1) {
            return value as u8;
        }
    }
    255
}

/// Separable binary box dilation (max) or erosion (min) with `radius`.
fn box_morph(src: &[u8], w: usize, h: usize, radius: usize, dilate: bool) -> Vec<u8> {
    let mut tmp = vec![0u8; w.saturating_mul(h)];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        for (x, slot) in out.iter_mut().enumerate() {
            let start = x.saturating_sub(radius);
            let end = (x + radius).min(w - 1);
            let window = &row[start..=end];
            let hit = if dilate {
                window.iter().any(|&value| value != 0)
            } else {
                window.iter().all(|&value| value != 0)
            };
            *slot = u8::from(hit);
        }
    }
    let mut out = vec![0u8; w.saturating_mul(h)];
    for y in 0..h {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius).min(h - 1);
        for x in 0..w {
            let hit = if dilate {
                (top..=bottom).any(|yy| tmp[yy * w + x] != 0)
            } else {
                (top..=bottom).all(|yy| tmp[yy * w + x] != 0)
            };
            out[y * w + x] = u8::from(hit);
        }
    }
    out
}

fn close_mask(mask: Vec<u8>, w: usize, h: usize, radius: usize) -> Vec<u8> {
    let dilated = box_morph(&mask, w, h, radius, true);
    box_morph(&dilated, w, h, radius, false)
}

fn open_mask(mask: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let eroded = box_morph(mask, w, h, radius, false);
    box_morph(&eroded, w, h, radius, true)
}

/// Fills holes enclosed by the foreground (large dark letters in the page),
/// leaving the outer boundary and anything touching the frame untouched.
fn fill_holes(mask: &mut [u8], w: usize, h: usize) -> usize {
    let len = mask.len();
    let mut outside = vec![false; len];
    let mut stack: Vec<usize> = Vec::new();
    let seed = |index: usize, outside: &mut [bool], stack: &mut Vec<usize>| {
        if mask[index] == 0 && !outside[index] {
            outside[index] = true;
            stack.push(index);
        }
    };
    for x in 0..w {
        seed(x, &mut outside, &mut stack);
        if h > 0 {
            seed((h - 1) * w + x, &mut outside, &mut stack);
        }
    }
    for y in 0..h {
        seed(y * w, &mut outside, &mut stack);
        if w > 0 {
            seed(y * w + (w - 1), &mut outside, &mut stack);
        }
    }
    while let Some(index) = stack.pop() {
        let x = index % w;
        let y = index / w;
        let visit = |neighbor: usize, outside: &mut [bool], stack: &mut Vec<usize>| {
            if mask[neighbor] == 0 && !outside[neighbor] {
                outside[neighbor] = true;
                stack.push(neighbor);
            }
        };
        if x > 0 {
            visit(index - 1, &mut outside, &mut stack);
        }
        if x + 1 < w {
            visit(index + 1, &mut outside, &mut stack);
        }
        if y > 0 {
            visit(index - w, &mut outside, &mut stack);
        }
        if y + 1 < h {
            visit(index + w, &mut outside, &mut stack);
        }
    }
    let mut filled = 0usize;
    for (slot, &is_outside) in mask.iter_mut().zip(outside.iter()) {
        if *slot == 0 && !is_outside {
            *slot = 1;
            filled += 1;
        }
    }
    filled
}

fn polygon_area(points: &[Point; 4]) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..4 {
        let a = points[i];
        let b = points[(i + 1) % 4];
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn cross(a: Point, b: Point, c: Point) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn valid_quad(points: &[Point; 4], image_w: u32, image_h: u32, component_pixels: usize) -> bool {
    let area = polygon_area(points).abs();
    let image_area = image_w as f32 * image_h as f32;
    // A page filling almost the whole frame needs no crop; rejecting it also
    // stops a full-frame scan from being resampled through a fake quad.
    if area < image_area * 0.04 || area > image_area * 0.97 {
        return false;
    }
    let signed = polygon_area(points);
    let orientation = signed.signum();
    if orientation == 0.0 {
        return false;
    }
    for i in 0..4 {
        let a = points[i];
        let b = points[(i + 1) % 4];
        let c = points[(i + 2) % 4];
        if cross(a, b, c) * orientation <= 0.0 {
            return false;
        }
        let edge = distance(a, b);
        if edge < 6.0 {
            return false;
        }
    }
    // Reject extreme skew so the homography stays well conditioned.
    for i in 0..4 {
        let prev = points[(i + 3) % 4];
        let cur = points[i];
        let next = points[(i + 1) % 4];
        let v1 = (prev.x - cur.x, prev.y - cur.y);
        let v2 = (next.x - cur.x, next.y - cur.y);
        let len1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
        let len2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
        if len1 <= f32::EPSILON || len2 <= f32::EPSILON {
            return false;
        }
        let cosine = (v1.0 * v2.0 + v1.1 * v2.1) / (len1 * len2);
        if cosine.abs() > 0.78 {
            return false;
        }
    }
    let coverage = component_pixels as f32 / area;
    // A real sheet fills its own quadrilateral; wedges of background gradient
    // or shadow fail this test even when their hull happens to have 4 corners.
    coverage >= 0.75
}

fn cross_points(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f64 {
    let abx = f64::from(b.0) - f64::from(a.0);
    let aby = f64::from(b.1) - f64::from(a.1);
    let acx = f64::from(c.0) - f64::from(a.0);
    let acy = f64::from(c.1) - f64::from(a.1);
    abx * acy - aby * acx
}

/// Andrew's monotone chain. Coordinates are on the small detection grid.
fn convex_hull(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    if points.len() < 3 {
        return points;
    }
    let mut lower: Vec<(f32, f32)> = Vec::new();
    for &point in &points {
        while lower.len() >= 2 {
            let a = lower[lower.len() - 2];
            let b = lower[lower.len() - 1];
            if cross_points(a, b, point) > 0.0 {
                break;
            }
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<(f32, f32)> = Vec::new();
    for &point in points.iter().rev() {
        while upper.len() >= 2 {
            let a = upper[upper.len() - 2];
            let b = upper[upper.len() - 1];
            if cross_points(a, b, point) > 0.0 {
                break;
            }
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Visvalingam-style reduction: repeatedly drop the hull vertex that removes
/// the least triangle area until four corners remain. Unlike picking extreme
/// x+y / x-y points this still finds the real corners of a strongly skewed
/// or rotated sheet of paper.
fn reduce_hull_to_four(hull: &[(f32, f32)]) -> Option<[usize; 4]> {
    if hull.len() < 4 {
        return None;
    }
    let mut indices: Vec<usize> = (0..hull.len()).collect();
    while indices.len() > 4 {
        let count = indices.len();
        let mut worst_pos = 0usize;
        let mut worst_area = f64::INFINITY;
        for pos in 0..count {
            let a = hull[indices[(pos + count - 1) % count]];
            let b = hull[indices[pos]];
            let c = hull[indices[(pos + 1) % count]];
            let area = cross_points(a, b, c).abs();
            if area < worst_area {
                worst_area = area;
                worst_pos = pos;
            }
        }
        indices.remove(worst_pos);
    }
    let mut result = [0usize; 4];
    for (slot, &value) in result.iter_mut().zip(indices.iter()) {
        *slot = value;
    }
    Some(result)
}

#[derive(Clone, Copy)]
struct Line {
    point: (f64, f64),
    dir: (f64, f64),
}

/// Total-least-squares line through the hull vertices of one side.
fn fit_side(hull: &[(f32, f32)], from: usize, to: usize) -> Option<Line> {
    let count_hull = hull.len();
    if count_hull == 0 || from >= count_hull || to >= count_hull {
        return None;
    }
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut count = 0usize;
    let mut k = from;
    loop {
        let point = hull[k];
        sum_x += f64::from(point.0);
        sum_y += f64::from(point.1);
        count += 1;
        if k == to {
            break;
        }
        k = (k + 1) % count_hull;
        if count > count_hull {
            return None;
        }
    }
    if count < 2 {
        return None;
    }
    let center_x = sum_x / count as f64;
    let center_y = sum_y / count as f64;
    let mut sxx = 0.0f64;
    let mut syy = 0.0f64;
    let mut sxy = 0.0f64;
    let mut k = from;
    loop {
        let point = hull[k];
        let dx = f64::from(point.0) - center_x;
        let dy = f64::from(point.1) - center_y;
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
        if k == to {
            break;
        }
        k = (k + 1) % count_hull;
    }
    let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    Some(Line {
        point: (center_x, center_y),
        dir: (theta.cos(), theta.sin()),
    })
}

fn intersect_lines(a: Line, b: Line) -> Option<(f32, f32)> {
    let denom = a.dir.0 * b.dir.1 - a.dir.1 * b.dir.0;
    if denom.abs() < 0.12 {
        return None;
    }
    let offset_x = b.point.0 - a.point.0;
    let offset_y = b.point.1 - a.point.1;
    let t = (offset_x * b.dir.1 - offset_y * b.dir.0) / denom;
    Some((
        (a.point.0 + t * a.dir.0) as f32,
        (a.point.1 + t * a.dir.1) as f32,
    ))
}

/// Intersects fitted side lines to recover sharp corners from the slightly
/// rounded or noisy mask boundary.
fn refine_quad(hull: &[(f32, f32)], indices: [usize; 4], width: f32, height: f32) -> [Point; 4] {
    let mut lines: [Option<Line>; 4] = [None; 4];
    for (index, slot) in lines.iter_mut().enumerate() {
        *slot = fit_side(hull, indices[index], indices[(index + 1) % 4]);
    }
    let limit = (width.hypot(height) * 0.08).max(12.0);
    let mut corners = [Point { x: 0.0, y: 0.0 }; 4];
    for (index, slot) in corners.iter_mut().enumerate() {
        let anchor = hull[indices[index]];
        let anchor_point = Point {
            x: anchor.0,
            y: anchor.1,
        };
        let refined = match (lines[(index + 3) % 4], lines[index]) {
            (Some(before), Some(after)) => intersect_lines(before, after).and_then(|(x, y)| {
                let distance = (x - anchor.0).hypot(y - anchor.1);
                let inside = x >= -8.0 && y >= -8.0 && x <= width + 8.0 && y <= height + 8.0;
                (distance.is_finite() && distance <= limit && inside).then_some(Point { x, y })
            }),
            _ => None,
        };
        *slot = refined.unwrap_or(anchor_point);
    }
    corners
}

/// Orders four corners clockwise around their centroid, starting at the one
/// closest to the top-left for the usual upright phone photo.
fn order_quad(points: [Point; 4]) -> [Point; 4] {
    let mut center_x = 0.0f32;
    let mut center_y = 0.0f32;
    for point in points {
        center_x += point.x;
        center_y += point.y;
    }
    center_x *= 0.25;
    center_y *= 0.25;
    let mut keyed: [(f32, Point); 4] = [(0.0, Point { x: 0.0, y: 0.0 }); 4];
    for (slot, point) in keyed.iter_mut().zip(points.iter()) {
        *slot = ((point.y - center_y).atan2(point.x - center_x), *point);
    }
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut start = 0usize;
    let mut best_sum = f32::INFINITY;
    for (index, &(_, point)) in keyed.iter().enumerate() {
        let sum = point.x + point.y;
        if sum < best_sum {
            best_sum = sum;
            start = index;
        }
    }
    let mut ordered = [Point { x: 0.0, y: 0.0 }; 4];
    for (offset, slot) in ordered.iter_mut().enumerate() {
        *slot = keyed[(start + offset) % 4].1;
    }
    ordered
}

/// Detection result: the page quadrilateral in full-image coordinates plus the
/// solid paper mask on the small detection grid. The mask follows curved or
/// wavy sheet edges that a straight quad cannot, so the warp can whiten any
/// background wedge the quad still includes.
struct Detection {
    quad: [Point; 4],
    mask: Vec<u8>,
    mask_w: u32,
    mask_h: u32,
    image_w: u32,
    image_h: u32,
}

struct QuadFit {
    quad: [Point; 4],
    mask: Vec<u8>,
}

/// Turns a foreground score map into a validated paper quadrilateral and the
/// solid-paper mask on the detection grid (already inset slightly and ordered
/// TL, TR, BR, BL).
fn quad_and_mask_from_scores(
    scores: &[u8],
    threshold: u8,
    sw_usize: usize,
    sh_usize: usize,
) -> Option<QuadFit> {
    let pixel_count = sw_usize.checked_mul(sh_usize)?;
    if scores.len() != pixel_count || sw_usize == 0 || sh_usize == 0 {
        return None;
    }
    let mut mask = vec![0u8; pixel_count];
    let mut foreground = 0usize;
    for (slot, &score) in mask.iter_mut().zip(scores.iter()) {
        if score > threshold {
            *slot = 1;
            foreground += 1;
        }
    }
    if foreground * 25 < pixel_count || foreground * 100 > pixel_count * 98 {
        return None;
    }
    // Closing bridges thin dark text strokes and compression noise so they do
    // not split the paper into pieces; opening then trims bright specks that
    // happened to touch the sheet edge (keyboard reflections, desk grain).
    let closed = close_mask(mask, sw_usize, sh_usize, 2);
    let mask = open_mask(&closed, sw_usize, sh_usize, 2);

    // Largest 4-connected component = the sheet of paper.
    let mut visited = vec![false; pixel_count];
    let mut best: Vec<u32> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for start in 0..pixel_count {
        if visited[start] || mask[start] == 0 {
            continue;
        }
        visited[start] = true;
        stack.clear();
        stack.push(start as u32);
        let mut component: Vec<u32> = Vec::new();
        while let Some(index) = stack.pop() {
            component.push(index);
            let position = index as usize;
            let x = position % sw_usize;
            let y = position / sw_usize;
            let visit = |neighbor: usize, visited: &mut [bool], stack: &mut Vec<u32>| {
                if !visited[neighbor] && mask[neighbor] != 0 {
                    visited[neighbor] = true;
                    stack.push(neighbor as u32);
                }
            };
            if x > 0 {
                visit(position - 1, &mut visited, &mut stack);
            }
            if x + 1 < sw_usize {
                visit(position + 1, &mut visited, &mut stack);
            }
            if y > 0 {
                visit(position - sw_usize, &mut visited, &mut stack);
            }
            if y + 1 < sh_usize {
                visit(position + sw_usize, &mut visited, &mut stack);
            }
        }
        if component.len() > best.len() {
            best = component;
        }
    }
    if best.len() * 100 < pixel_count * 4 || best.len() * 100 > pixel_count * 97 {
        return None;
    }

    let mut component_mask = vec![0u8; pixel_count];
    for &index in &best {
        if let Some(slot) = component_mask.get_mut(index as usize) {
            *slot = 1;
        }
    }
    fill_holes(&mut component_mask, sw_usize, sh_usize);
    let component_pixels = component_mask.iter().filter(|&&value| value != 0).count();
    // Erode two cells (about 0.4% of the page per side) so the warped sheet
    // does not inherit the anti-aliased paper/desk transition as a grey fringe.
    let mut coverage_mask = box_morph(&component_mask, sw_usize, sh_usize, 2, false);
    for value in &mut coverage_mask {
        *value = if *value == 0 { 0 } else { 255 };
    }
    let mut boundary: Vec<(f32, f32)> = Vec::new();
    for (position, &solid) in component_mask.iter().enumerate() {
        if solid == 0 {
            continue;
        }
        let x = position % sw_usize;
        let y = position / sw_usize;
        let on_edge = x == 0
            || y == 0
            || x + 1 == sw_usize
            || y + 1 == sh_usize
            || component_mask[position - 1] == 0
            || component_mask[position + 1] == 0
            || component_mask[position - sw_usize] == 0
            || component_mask[position + sw_usize] == 0;
        if on_edge {
            boundary.push((x as f32, y as f32));
        }
    }
    let hull = convex_hull(boundary);
    let indices = reduce_hull_to_four(&hull)?;

    let refined = order_quad(refine_quad(
        &hull,
        indices,
        sw_usize as f32,
        sh_usize as f32,
    ));
    let raw = {
        let mut points = [Point { x: 0.0, y: 0.0 }; 4];
        for (slot, &index) in points.iter_mut().zip(indices.iter()) {
            let hull_point = hull.get(index).copied().unwrap_or((0.0, 0.0));
            *slot = Point {
                x: hull_point.0,
                y: hull_point.1,
            };
        }
        order_quad(points)
    };
    let quad = if valid_quad(&refined, sw_usize as u32, sh_usize as u32, component_pixels) {
        refined
    } else if valid_quad(&raw, sw_usize as u32, sh_usize as u32, component_pixels) {
        raw
    } else {
        return None;
    };

    // Shave a hair off each side so the last anti-aliased background pixel
    // does not leave a coloured fringe around the page.
    let center_x = (quad[0].x + quad[1].x + quad[2].x + quad[3].x) * 0.25;
    let center_y = (quad[0].y + quad[1].y + quad[2].y + quad[3].y) * 0.25;
    let inset = 0.994f32;
    let mut inset_quad = [Point { x: 0.0, y: 0.0 }; 4];
    for (slot, &corner) in inset_quad.iter_mut().zip(quad.iter()) {
        *slot = Point {
            x: center_x + (corner.x - center_x) * inset,
            y: center_y + (corner.y - center_y) * inset,
        };
    }
    Some(QuadFit {
        quad: inset_quad,
        mask: coverage_mask,
    })
}

// ---------------------------------------------------------------------------
// Paper-region detection for low-contrast bright-on-bright scenes
// ---------------------------------------------------------------------------

const EDGE_MIN_MAGNITUDE: f32 = 9.0;
const REGION_MIN_LUMA: u8 = 52;
const REGION_MAX_EDGE_DENSITY: f32 = 0.085;
const REGION_NEUTRAL_SPREAD_PERCENT: u32 = 24;
const REGION_EDGE_RADIUS_DIVISOR: f32 = 54.0;
const REGION_MIN_AREA_FRACTION: f32 = 0.04;
// Bright-on-bright region fitting is for pages that dominate the frame; a
// small fragment usually means another bright object or a broken mask.
const REGION_MIN_PAGE_FRACTION: f32 = 0.12;
const REGION_MAX_AREA_FRACTION: f32 = 0.97;
const REGION_MAX_LINE_SLOPE: f32 = 0.45;
const REGION_MIN_INLIER_RATIO: f32 = 0.35;
const REGION_LINE_TOLERANCE: f32 = 4.0;
const REGION_MIN_LINE_POINTS: usize = 16;
const REGION_MIN_SIDE_FRACTION: f32 = 0.12;
const REGION_MIN_QUAD_AREA: f32 = 0.10;
const REGION_MAX_QUAD_AREA: f32 = 0.97;
const REGION_BOTTOM_TOLERANCE: f32 = 10.0;
const REGION_CORNER_MARGIN: f32 = 0.08;

struct RegionMask {
    reference: Vec<u8>,
    coverage: Vec<u8>,
    width: usize,
    height: usize,
}

/// Separable 5-tap Gaussian ([1,4,6,4,1]) with edge clamping.
fn gaussian_5(src: &[f32], width: usize, height: usize) -> Vec<f32> {
    const KERNEL: [f32; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    let mut output = vec![0f32; width.saturating_mul(height)];
    if width == 0 || height == 0 || src.len() < output.len() {
        return output;
    }
    let mut temp = vec![0f32; output.len()];
    let max_x = (width - 1) as i32;
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut sum = 0.0f32;
            for (offset, &weight) in KERNEL.iter().enumerate() {
                let sample = (x as i32 + offset as i32 - 2).clamp(0, max_x) as usize;
                sum += src.get(row + sample).copied().unwrap_or(0.0) * weight;
            }
            if let Some(slot) = temp.get_mut(row + x) {
                *slot = sum / 16.0;
            }
        }
    }
    let max_y = (height - 1) as i32;
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0f32;
            for (offset, &weight) in KERNEL.iter().enumerate() {
                let sample = (y as i32 + offset as i32 - 2).clamp(0, max_y) as usize;
                sum += temp.get(sample * width + x).copied().unwrap_or(0.0) * weight;
            }
            if let Some(slot) = output.get_mut(y * width + x) {
                *slot = sum / 16.0;
            }
        }
    }
    output
}

/// Sobel gradients followed by non-maximum suppression: the thin edge pixels
/// whose local density separates printed text/grid lines from blank paper.
fn edge_pixels(image: &RgbImage) -> Vec<(usize, usize)> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let Some(count) = w.checked_mul(h) else {
        return Vec::new();
    };
    if w < 3 || h < 3 {
        return Vec::new();
    }
    let mut luma = vec![0f32; count];
    for (slot, pixel) in luma.iter_mut().zip(image.pixels()) {
        *slot = f32::from(luma_u8(pixel));
    }
    let blurred = gaussian_5(&luma, w, h);
    if blurred.len() < count {
        return Vec::new();
    }
    let mut gx = vec![0f32; count];
    let mut gy = vec![0f32; count];
    let mut interior_mags = Vec::with_capacity(count / 2);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let sample = |dx: isize, dy: isize| -> f32 {
                let xx = (x as isize + dx) as usize;
                let yy = (y as isize + dy) as usize;
                blurred.get(yy * w + xx).copied().unwrap_or(0.0)
            };
            let gxv = (sample(1, -1) + 2.0 * sample(1, 0) + sample(1, 1))
                - (sample(-1, -1) + 2.0 * sample(-1, 0) + sample(-1, 1));
            let gyv = (sample(-1, 1) + 2.0 * sample(0, 1) + sample(1, 1))
                - (sample(-1, -1) + 2.0 * sample(0, -1) + sample(1, -1));
            let index = y * w + x;
            if let Some(slot) = gx.get_mut(index) {
                *slot = gxv;
            }
            if let Some(slot) = gy.get_mut(index) {
                *slot = gyv;
            }
            interior_mags.push(gxv.hypot(gyv));
        }
    }
    if interior_mags.is_empty() {
        return Vec::new();
    }
    interior_mags.sort_by(f32::total_cmp);
    let high = interior_mags
        .get((interior_mags.len() * 90) / 100)
        .copied()
        .unwrap_or(0.0);
    let threshold = EDGE_MIN_MAGNITUDE.max(high * 0.3);
    let magnitude = |x: usize, y: usize| -> f32 {
        let index = y * w + x;
        let gxv = gx.get(index).copied().unwrap_or(0.0);
        let gyv = gy.get(index).copied().unwrap_or(0.0);
        gxv.hypot(gyv)
    };
    let mut edges = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let value = magnitude(x, y);
            if value < threshold {
                continue;
            }
            let index = y * w + x;
            let gxv = gx.get(index).copied().unwrap_or(0.0);
            let gyv = gy.get(index).copied().unwrap_or(0.0);
            let ax = gxv.abs();
            let ay = gyv.abs();
            let ((dx0, dy0), (dx1, dy1)): ((isize, isize), (isize, isize)) = if ax >= ay * 2.414 {
                ((1, 0), (-1, 0))
            } else if ay >= ax * 2.414 {
                ((0, 1), (0, -1))
            } else if gxv * gyv > 0.0 {
                ((1, 1), (-1, -1))
            } else {
                ((1, -1), (-1, 1))
            };
            let neighbor0 = magnitude((x as isize + dx0) as usize, (y as isize + dy0) as usize);
            let neighbor1 = magnitude((x as isize + dx1) as usize, (y as isize + dy1) as usize);
            if value >= neighbor0 && value >= neighbor1 && (value > neighbor0 || value > neighbor1)
            {
                edges.push((x, y));
            }
        }
    }
    edges
}

/// Segment pixels that look like blank paper: bright, near-neutral, and well
/// away from dense edges (text, rulings, notebook grid). On white-on-white
/// scenes this isolates the page even when colour and brightness cannot.
fn paper_region_mask(image: &RgbImage, edges: &[(usize, usize)]) -> Option<RegionMask> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width < 48 || height < 48 {
        return None;
    }
    let count = width.checked_mul(height)?;
    let stride = width + 1;
    let mut integral = vec![0u32; stride.checked_mul(height + 1)?];
    let mut hit = vec![0u8; count];
    for &(x, y) in edges {
        if let Some(slot) = hit.get_mut(y * width + x) {
            *slot = 1;
        }
    }
    for y in 0..height {
        let mut row_sum = 0u32;
        for x in 0..width {
            row_sum += u32::from(hit.get(y * width + x).copied().unwrap_or(0));
            let above = integral.get(y * stride + x + 1).copied().unwrap_or(0);
            if let Some(slot) = integral.get_mut((y + 1) * stride + x + 1) {
                *slot = above + row_sum;
            }
        }
    }
    let radius =
        ((width.min(height) as f32 / REGION_EDGE_RADIUS_DIVISOR).round() as usize).clamp(4, 12);
    let mut raw = vec![0u8; count];
    for y in 0..height {
        for x in 0..width {
            let pixel = image.get_pixel(x as u32, y as u32);
            let luma = luma_u8(pixel);
            if luma < REGION_MIN_LUMA {
                continue;
            }
            let high = pixel[0].max(pixel[1]).max(pixel[2]);
            let low = pixel[0].min(pixel[1]).min(pixel[2]);
            let spread = u32::from(high - low);
            if spread * 100 > u32::from(high) * REGION_NEUTRAL_SPREAD_PERCENT {
                continue;
            }
            let x0 = x.saturating_sub(radius);
            let y0 = y.saturating_sub(radius);
            let x1 = (x + radius).min(width - 1);
            let y1 = (y + radius).min(height - 1);
            let area = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
            let hits = ink_in_rect(&integral, stride, x0, y0, x1, y1) as f32;
            if hits / area <= REGION_MAX_EDGE_DENSITY {
                raw[y * width + x] = 1;
            }
        }
    }
    // Closing only bridges small breaks; a large radius would glue objects
    // that sit close to the frame onto the page once the border clamps.
    let closed = close_mask(raw, width, height, 2);
    let opened = open_mask(&closed, width, height, 2);
    let mut visited = vec![false; count];
    let mut stack: Vec<usize> = Vec::new();
    let mut best: Vec<usize> = Vec::new();
    for start in 0..count {
        if visited[start] || opened[start] == 0 {
            continue;
        }
        visited[start] = true;
        stack.clear();
        stack.push(start);
        let mut members = Vec::new();
        while let Some(index) = stack.pop() {
            members.push(index);
            let x = index % width;
            let y = index / width;
            let mut visit = |neighbor: usize| {
                if !visited[neighbor] && opened[neighbor] != 0 {
                    visited[neighbor] = true;
                    stack.push(neighbor);
                }
            };
            if x > 0 {
                visit(index - 1);
            }
            if x + 1 < width {
                visit(index + 1);
            }
            if y > 0 {
                visit(index - width);
            }
            if y + 1 < height {
                visit(index + width);
            }
        }
        if members.len() > best.len() {
            best = members;
        }
    }
    let region_fraction = best.len() as f32 / count as f32;
    if !(REGION_MIN_AREA_FRACTION..=REGION_MAX_AREA_FRACTION).contains(&region_fraction) {
        return None;
    }
    let mut reference = vec![0u8; count];
    for index in best {
        if let Some(slot) = reference.get_mut(index) {
            *slot = 1;
        }
    }
    // A dark object lying on the sheet and running off the frame (a pen at the
    // bottom edge) is cut off from the exterior only by the frame rim. Sealing
    // the bottom row makes it an enclosed hole so the sheet keeps the object
    // instead of punching a white cut-out into the scan; restore the rim after.
    let mut sealed = Vec::new();
    for x in 0..width {
        let index = (height - 1) * width + x;
        if reference[index] == 0 {
            reference[index] = 1;
            sealed.push(index);
        }
    }
    fill_holes(&mut reference, width, height);
    for index in sealed {
        reference[index] = 0;
    }
    let filled_fraction =
        reference.iter().filter(|&&value| value != 0).count() as f32 / count as f32;
    if !(REGION_MIN_PAGE_FRACTION..=REGION_MAX_AREA_FRACTION).contains(&filled_fraction) {
        return None;
    }
    // Erode a few cells so the warped sheet does not inherit the anti-aliased
    // transition or a sliver of an adjacent white sheet as a grey/dark fringe;
    // warp treats everything outside the mask as white.
    let mut coverage = box_morph(&reference, width, height, 4, false);
    for value in &mut coverage {
        *value = if *value == 0 { 0 } else { 255 };
    }
    if !coverage.iter().any(|&value| value != 0) {
        return None;
    }
    Some(RegionMask {
        reference,
        coverage,
        width,
        height,
    })
}

fn profile_inliers(points: &[(f32, f32)], m: f32, b: f32, tol: f32) -> (usize, f32) {
    let mut count = 0usize;
    let mut err = 0.0f32;
    for &(u, v) in points {
        let d = (v - (m * u + b)).abs();
        if d <= tol {
            count += 1;
            err += d;
        }
    }
    (count, err)
}

/// Deterministic RANSAC line fit `v = m*u + b` tolerant of the ragged region
/// boundary and of short protrusions where two papers touch.
fn fit_profile_line(points: &[(f32, f32)], max_slope: f32) -> Option<(f32, f32, f32)> {
    let n = points.len();
    if n < REGION_MIN_LINE_POINTS {
        return None;
    }
    let samples = n.min(16);
    let mut best = (0.0f32, 0.0f32, 0usize, f32::INFINITY);
    for ia in 0..samples {
        let i = ia * (n - 1) / (samples - 1);
        for ib in (ia + 1)..samples {
            let j = ib * (n - 1) / (samples - 1);
            if j <= i + n / 8 {
                continue;
            }
            let du = points[j].0 - points[i].0;
            if du.abs() < 1e-3 {
                continue;
            }
            let m = (points[j].1 - points[i].1) / du;
            if !m.is_finite() || m.abs() > max_slope {
                continue;
            }
            let b = points[i].1 - m * points[i].0;
            let (count, err) = profile_inliers(points, m, b, REGION_LINE_TOLERANCE);
            if count > best.2 || (count == best.2 && err < best.3) {
                best = (m, b, count, err);
            }
        }
    }
    if best.2 < REGION_MIN_LINE_POINTS {
        return None;
    }
    for _ in 0..4 {
        let (m, b) = (best.0, best.1);
        let mut su = 0.0f64;
        let mut sv = 0.0f64;
        let mut suu = 0.0f64;
        let mut suv = 0.0f64;
        let mut count = 0usize;
        for &(u, v) in points {
            if (v - (m * u + b)).abs() <= REGION_LINE_TOLERANCE {
                let uf = f64::from(u);
                let vf = f64::from(v);
                su += uf;
                sv += vf;
                suu += uf * uf;
                suv += uf * vf;
                count += 1;
            }
        }
        if count < REGION_MIN_LINE_POINTS {
            break;
        }
        let cf = count as f64;
        let denominator = cf * suu - su * su;
        if denominator.abs() < 1e-9 {
            break;
        }
        let nm = ((cf * suv - su * sv) / denominator) as f32;
        let nb = ((sv * suu - su * suv) / denominator) as f32;
        if !nm.is_finite() || !nb.is_finite() || nm.abs() > max_slope {
            break;
        }
        let (nc, ne) = profile_inliers(points, nm, nb, REGION_LINE_TOLERANCE);
        best = (nm, nb, nc, ne);
    }
    let ratio = best.2 as f32 / n as f32;
    if ratio < REGION_MIN_INLIER_RATIO {
        return None;
    }
    Some((best.0, best.1, ratio))
}

fn line_intersection(vertical: (f32, f32), horizontal: (f32, f32)) -> Option<Point> {
    let determinant = 1.0 - vertical.0 * horizontal.0;
    if determinant.abs() < 1e-4 {
        return None;
    }
    let x = (vertical.0 * horizontal.1 + vertical.1) / determinant;
    let y = horizontal.0 * x + horizontal.1;
    if x.is_finite() && y.is_finite() {
        Some(Point { x, y })
    } else {
        None
    }
}

/// Fits the four page sides from the outer boundary of the paper mask. The
/// middle of each side is used so a protrusion where another white paper
/// touches the sheet cannot drag the fitted line away from the real edge.
fn fit_region_quad(region: &RegionMask) -> Option<[Point; 4]> {
    let (width, height) = (region.width, region.height);
    let mut left_pts: Vec<(f32, f32)> = Vec::new();
    let mut right_pts: Vec<(f32, f32)> = Vec::new();
    let mut row_left = vec![usize::MAX; height];
    let mut row_right = vec![usize::MAX; height];
    for y in 0..height {
        let row = &region.reference[y * width..(y + 1) * width];
        if let Some(x) = row.iter().position(|&value| value != 0) {
            row_left[y] = x;
            left_pts.push((y as f32, x as f32));
        }
        if let Some(x) = row.iter().rposition(|&value| value != 0) {
            row_right[y] = x;
            right_pts.push((y as f32, x as f32));
        }
    }
    let mut top_pts: Vec<(f32, f32)> = Vec::new();
    for x in 0..width {
        let top = (0..height).find(|&y| region.reference[y * width + x] != 0);
        if let Some(y) = top {
            top_pts.push((x as f32, y as f32));
        }
    }
    let y_min = left_pts.first()?.0 as usize;
    let y_max = left_pts.last()?.0 as usize;
    let x_min = top_pts.first()?.0 as usize;
    let x_max = top_pts.last()?.0 as usize;
    let span_h = y_max.saturating_sub(y_min) as f32;
    let span_w = x_max.saturating_sub(x_min) as f32;
    if span_h < 24.0 || span_w < 24.0 {
        return None;
    }
    let side_lo = y_min + (span_h * 0.22) as usize;
    let side_hi = y_max.saturating_sub((span_h * 0.10) as usize);
    let top_lo = x_min + (span_w * 0.20) as usize;
    let top_hi = x_max.saturating_sub((span_w * 0.20) as usize);
    if side_hi <= side_lo || top_hi <= top_lo {
        return None;
    }
    let side_filter = |points: &[(f32, f32)]| -> Vec<(f32, f32)> {
        points
            .iter()
            .copied()
            .filter(|&(y, _)| {
                let row = y as usize;
                row >= side_lo && row <= side_hi
            })
            .collect()
    };
    let left_mid = side_filter(&left_pts);
    let right_mid = side_filter(&right_pts);
    let top_mid: Vec<(f32, f32)> = top_pts
        .iter()
        .copied()
        .filter(|&(x, _)| {
            let col = x as usize;
            col >= top_lo && col <= top_hi
        })
        .collect();
    let left = fit_profile_line(&left_mid, REGION_MAX_LINE_SLOPE)?;
    let right = fit_profile_line(&right_mid, REGION_MAX_LINE_SLOPE)?;
    let top = fit_profile_line(&top_mid, REGION_MAX_LINE_SLOPE)?;
    let left_line = (left.0, left.1);
    let right_line = (right.0, right.1);
    let top_line = (top.0, top.1);
    let mut corner_bottom_left = None;
    let mut corner_bottom_right = None;
    let scan_start = y_min + (span_h * 0.25) as usize;
    for y in scan_start..height {
        if row_left[y] != usize::MAX {
            let expected = left_line.0 * y as f32 + left_line.1;
            if (row_left[y] as f32 - expected).abs() <= REGION_BOTTOM_TOLERANCE {
                corner_bottom_left = Some(y);
            }
        }
        if row_right[y] != usize::MAX {
            let expected = right_line.0 * y as f32 + right_line.1;
            if (row_right[y] as f32 - expected).abs() <= REGION_BOTTOM_TOLERANCE {
                corner_bottom_right = Some(y);
            }
        }
    }
    let y_bl = corner_bottom_left?;
    let y_br = corner_bottom_right?;
    if (y_bl as f32) < y_min as f32 + span_h * 0.5 || (y_br as f32) < y_min as f32 + span_h * 0.5 {
        return None;
    }
    let top_left = line_intersection(left_line, top_line)?;
    let top_right = line_intersection(right_line, top_line)?;
    let bottom_right = Point {
        x: right_line.0 * y_br as f32 + right_line.1,
        y: y_br as f32,
    };
    let bottom_left = Point {
        x: left_line.0 * y_bl as f32 + left_line.1,
        y: y_bl as f32,
    };
    let corners = [top_left, top_right, bottom_right, bottom_left];
    let wf = width as f32;
    let hf = height as f32;
    let margin_x = wf * REGION_CORNER_MARGIN;
    let margin_y = hf * REGION_CORNER_MARGIN;
    let min_side = wf.min(hf) * REGION_MIN_SIDE_FRACTION;
    for (index, corner) in corners.iter().enumerate() {
        if !corner.x.is_finite()
            || !corner.y.is_finite()
            || corner.x < -margin_x
            || corner.x > (width - 1) as f32 + margin_x
            || corner.y < -margin_y
            || corner.y > (height - 1) as f32 + margin_y
        {
            return None;
        }
        let next = corners[(index + 1) % 4];
        if distance(*corner, next) < min_side {
            return None;
        }
    }
    let mut positive = 0usize;
    let mut negative = 0usize;
    for index in 0..4 {
        let a = corners[index];
        let b = corners[(index + 1) % 4];
        let c = corners[(index + 2) % 4];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross > 0.0 {
            positive += 1;
        } else if cross < 0.0 {
            negative += 1;
        } else {
            return None;
        }
        let ax = a.x - b.x;
        let ay = a.y - b.y;
        let bx = c.x - b.x;
        let by = c.y - b.y;
        let denominator = (ax.hypot(ay) * bx.hypot(by)).max(1e-6);
        let angle = ((ax * bx + ay * by) / denominator)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        if !(35.0..=145.0).contains(&angle) {
            return None;
        }
    }
    if positive != 4 && negative != 4 {
        return None;
    }
    let quad = order_quad(corners);
    let area_fraction = polygon_area(&quad).abs() / (wf * hf).max(1.0);
    if !(REGION_MIN_QUAD_AREA..=REGION_MAX_QUAD_AREA).contains(&area_fraction) {
        return None;
    }
    Some(quad)
}

fn paper_region_fit(image: &RgbImage) -> Option<QuadFit> {
    let edges = edge_pixels(image);
    if edges.len() < 30 {
        return None;
    }
    let region = paper_region_mask(image, &edges)?;
    let quad = fit_region_quad(&region)?;
    // The contour sits a few pixels inside the real sheet and bows along a
    // curved edge, so the straight quad can overhang it. Shave a bit more than
    // the border fit to keep desk/shadow slivers out of the crop.
    let inset = 0.97f32;
    let center_x = (quad[0].x + quad[1].x + quad[2].x + quad[3].x) * 0.25;
    let center_y = (quad[0].y + quad[1].y + quad[2].y + quad[3].y) * 0.25;
    let mut inset_quad = [Point { x: 0.0, y: 0.0 }; 4];
    for (slot, &corner) in inset_quad.iter_mut().zip(quad.iter()) {
        *slot = Point {
            x: center_x + (corner.x - center_x) * inset,
            y: center_y + (corner.y - center_y) * inset,
        };
    }
    Some(QuadFit {
        quad: inset_quad,
        mask: region.coverage,
    })
}

/// Agreement between a candidate quad and the segmented paper region. Used to
/// prefer the region fit when a brightness/chroma fit swallowed nearby white
/// papers or the desk.
fn quad_mask_iou(quad: &[Point; 4], reference: &[u8], width: usize, height: usize) -> f32 {
    let mut intersection = 0u32;
    let mut union = 0u32;
    let mut y = 0usize;
    while y < height {
        let mut x = 0usize;
        while x < width {
            let inside = inside_convex_quad(x as f32, y as f32, quad);
            let paper = reference.get(y * width + x).copied().unwrap_or(0) >= 128;
            if inside && paper {
                intersection += 1;
            }
            if inside || paper {
                union += 1;
            }
            x += 2;
        }
        y += 2;
    }
    if union == 0 {
        0.0
    } else {
        intersection as f32 / union as f32
    }
}

fn inside_convex_quad(px: f32, py: f32, quad: &[Point; 4]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let cross = (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x);
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if sign != cross.signum() {
            return false;
        }
    }
    true
}

#[cfg(test)]
fn detect_document(image: &RgbImage) -> Option<[Point; 4]> {
    detect_document_detail(image).map(|detection| detection.quad)
}

fn detect_document_detail(image: &RgbImage) -> Option<Detection> {
    let (w, h) = image.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let scale = (DETECT_SIDE as f32 / (w.max(h) as f32).max(1.0)).min(1.0);
    let dw = ((w as f32 * scale).round() as u32).max(2);
    let dh = ((h as f32 * scale).round() as u32).max(2);
    let small = if dw == w && dh == h {
        image.clone()
    } else {
        image::imageops::resize(image, dw, dh, FilterType::Triangle)
    };
    let (sw, sh) = small.dimensions();
    let (sw_usize, sh_usize) = (sw as usize, sh as usize);
    let pixel_count = sw_usize.checked_mul(sh_usize)?;
    let border_fit = (|| -> Option<QuadFit> {
        let model = border_model(&small)?;

        // When the frame cuts through the sheet the outer border contains both
        // paper and desk, so its median is neither. Otsu over the whole frame
        // separates the bright paper from the dark surroundings instead.
        let otsu_quad = if model.clipped_page {
            let mut hist = [0u64; 256];
            let mut scores = vec![0u8; pixel_count];
            for (y, row) in small.rows().enumerate() {
                let row_start = y * sw_usize;
                for (x, pixel) in row.enumerate() {
                    let level = luma_u8(pixel);
                    hist[usize::from(level)] += 1;
                    scores[row_start + x] = level;
                }
            }
            otsu_with_eta(&hist, pixel_count as u64).and_then(|(threshold, eta)| {
                if eta < 0.45 || threshold < 24 {
                    return None;
                }
                let mut bright = 0usize;
                let mut neutral = 0usize;
                for pixel in small.pixels() {
                    if luma_u8(pixel) > threshold {
                        bright += 1;
                        let low = pixel[0].min(pixel[1]).min(pixel[2]);
                        let high = pixel[0].max(pixel[1]).max(pixel[2]);
                        if high - low <= 48 {
                            neutral += 1;
                        }
                    }
                }
                // A gradient or colourful photo can also split brightly in Otsu;
                // real paper is overwhelmingly near-neutral.
                if bright == 0 || neutral * 100 < bright * 60 {
                    return None;
                }
                quad_and_mask_from_scores(&scores, threshold, sw_usize, sh_usize)
            })
        } else {
            None
        };

        // Chromaticity survives shadows completely, so try it first. Anything on
        // the border's noise band is background; anything whose colour direction
        // differs (paper, ink, coloured headers) is foreground. Brightness is only
        // the fallback for neutral desks where every colour has the same cast.
        let mut chroma_scores = vec![0u8; pixel_count];
        for (y, row) in small.rows().enumerate() {
            let row_start = y * sw_usize;
            for (x, pixel) in row.enumerate() {
                let score = match chroma_of(pixel) {
                    Some((u, v)) => {
                        let du = u - model.chroma[0];
                        let dv = v - model.chroma[1];
                        (du.hypot(dv) * CHROMA_SCORE_SCALE)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    }
                    None => 255,
                };
                chroma_scores[row_start + x] = score;
            }
        }
        let chroma_threshold = (model.chroma_limit * CHROMA_SCORE_SCALE)
            .round()
            .clamp(1.0, 255.0) as u8;
        otsu_quad.or_else(|| {
            quad_and_mask_from_scores(&chroma_scores, chroma_threshold, sw_usize, sh_usize).or_else(
                || {
                    let mut luma_scores = vec![0u8; pixel_count];
                    for (y, row) in small.rows().enumerate() {
                        let row_start = y * sw_usize;
                        for (x, pixel) in row.enumerate() {
                            let score = (f32::from(luma_u8(pixel)) - model.luma)
                                .abs()
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            luma_scores[row_start + x] = score;
                        }
                    }
                    let luma_threshold = model.luma_limit.round().clamp(1.0, 255.0) as u8;
                    quad_and_mask_from_scores(&luma_scores, luma_threshold, sw_usize, sh_usize)
                },
            )
        })
    })();

    let region_fit = paper_region_fit(&small);
    let (fit, region_chosen) = match (border_fit, region_fit) {
        (Some(border), Some(region)) => {
            let border_iou = quad_mask_iou(&border.quad, &region.mask, sw_usize, sh_usize);
            let region_iou = quad_mask_iou(&region.quad, &region.mask, sw_usize, sh_usize);
            if region_iou > border_iou + 0.04 {
                (region, true)
            } else {
                (border, false)
            }
        }
        (Some(border), None) => (border, false),
        (None, Some(region)) => (region, true),
        (None, None) => return None,
    };

    let sx = w as f32 / sw as f32;
    let sy = h as f32 / sh as f32;
    let max_x = w.saturating_sub(1) as f32;
    let max_y = h.saturating_sub(1) as f32;
    let map_corner = |p: Point| Point {
        x: ((p.x + 0.5) * sx - 0.5).clamp(0.0, max_x),
        y: ((p.y + 0.5) * sy - 0.5).clamp(0.0, max_y),
    };
    let mut mapped = [Point { x: 0.0, y: 0.0 }; 4];
    for (slot, &corner) in mapped.iter_mut().zip(fit.quad.iter()) {
        *slot = map_corner(corner);
    }
    // The region quad is already inset inside the sheet. Its contour mask would
    // punch holes where dark objects lie on the paper (a pen running off the
    // edge), so the region fit trusts the quad and only the border fit uses the
    // mask to clean stray slivers outside the page.
    let warp_mask = if region_chosen {
        vec![255u8; pixel_count]
    } else {
        fit.mask
    };
    Some(Detection {
        quad: mapped,
        mask: warp_mask,
        mask_w: sw,
        mask_h: sh,
        image_w: w,
        image_h: h,
    })
}

/// Solves the 8x8 linear system mapping destination points to source points.
fn solve_homography(dst: &[Point; 4], src: &[Point; 4]) -> Option<[f64; 8]> {
    let mut matrix = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let u = f64::from(dst[i].x);
        let v = f64::from(dst[i].y);
        let x = f64::from(src[i].x);
        let y = f64::from(src[i].y);
        let row_x = i * 2;
        let row_y = row_x + 1;
        matrix[row_x] = [u, v, 1.0, 0.0, 0.0, 0.0, -u * x, -v * x, x];
        matrix[row_y] = [0.0, 0.0, 0.0, u, v, 1.0, -u * y, -v * y, y];
    }
    for col in 0..8 {
        let mut pivot = col;
        for row in (col + 1)..8 {
            if matrix[row][col].abs() > matrix[pivot][col].abs() {
                pivot = row;
            }
        }
        if matrix[pivot][col].abs() < 1e-10 {
            return None;
        }
        matrix.swap(col, pivot);
        let divisor = matrix[col][col];
        for value in matrix[col].iter_mut().skip(col) {
            *value /= divisor;
        }
        for row in 0..8 {
            if row == col {
                continue;
            }
            let factor = matrix[row][col];
            if factor.abs() < 1e-12 {
                continue;
            }
            for c in col..9 {
                matrix[row][c] -= factor * matrix[col][c];
            }
        }
    }
    let mut solution = [0.0f64; 8];
    for (index, slot) in solution.iter_mut().enumerate() {
        *slot = matrix[index][8];
    }
    Some(solution)
}

fn sample_bilinear(image: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Rgb([255, 255, 255]);
    }
    let max_x = w.saturating_sub(1) as f32;
    let max_y = h.saturating_sub(1) as f32;
    let x = x.clamp(0.0, max_x);
    let y = y.clamp(0.0, max_y);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let p00 = image.get_pixel(x0, y0);
    let p10 = image.get_pixel(x1, y0);
    let p01 = image.get_pixel(x0, y1);
    let p11 = image.get_pixel(x1, y1);
    let mut out = [0u8; 3];
    for channel in 0..3 {
        let top = f32::from(p00[channel]) * (1.0 - fx) + f32::from(p10[channel]) * fx;
        let bottom = f32::from(p01[channel]) * (1.0 - fx) + f32::from(p11[channel]) * fx;
        let value = top * (1.0 - fy) + bottom * fy;
        out[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
    Rgb(out)
}

fn mask_allows(detection: &Detection, sx: f32, sy: f32) -> bool {
    let mw = detection.mask_w as usize;
    let mh = detection.mask_h as usize;
    if mw == 0 || mh == 0 || detection.mask.len() != mw.saturating_mul(mh) {
        return false;
    }
    if detection.image_w == 0 || detection.image_h == 0 || !sx.is_finite() || !sy.is_finite() {
        return false;
    }
    let max_x = detection.image_w as f32 - 0.5;
    let max_y = detection.image_h as f32 - 0.5;
    if sx < -0.5 || sy < -0.5 || sx > max_x || sy > max_y {
        return false;
    }
    let mx = ((sx + 0.5) * mw as f32 / detection.image_w as f32 - 0.5).clamp(0.0, (mw - 1) as f32);
    let my = ((sy + 0.5) * mh as f32 / detection.image_h as f32 - 0.5).clamp(0.0, (mh - 1) as f32);
    let x0 = mx.floor() as usize;
    let y0 = my.floor() as usize;
    let x1 = (x0 + 1).min(mw - 1);
    let y1 = (y0 + 1).min(mh - 1);
    let fx = mx - x0 as f32;
    let fy = my - y0 as f32;
    let top = f32::from(detection.mask[y0 * mw + x0]) * (1.0 - fx)
        + f32::from(detection.mask[y0 * mw + x1]) * fx;
    let bottom = f32::from(detection.mask[y1 * mw + x0]) * (1.0 - fx)
        + f32::from(detection.mask[y1 * mw + x1]) * fx;
    top * (1.0 - fy) + bottom * fy >= 128.0
}

#[cfg(test)]
fn warp_perspective(
    source: &RgbImage,
    quad: [Point; 4],
    cancel: &Arc<AtomicBool>,
) -> Result<RgbImage, PdfError> {
    warp_perspective_inner(source, quad, None, cancel)
}

fn warp_perspective_masked(
    source: &RgbImage,
    detection: &Detection,
    cancel: &Arc<AtomicBool>,
) -> Result<RgbImage, PdfError> {
    warp_perspective_inner(source, detection.quad, Some(detection), cancel)
}

fn warp_perspective_inner(
    source: &RgbImage,
    quad: [Point; 4],
    detection: Option<&Detection>,
    cancel: &Arc<AtomicBool>,
) -> Result<RgbImage, PdfError> {
    let width = ((distance(quad[0], quad[1]) + distance(quad[3], quad[2])) * 0.5)
        .round()
        .clamp(1.0, 4200.0) as u32;
    let height = ((distance(quad[0], quad[3]) + distance(quad[1], quad[2])) * 0.5)
        .round()
        .clamp(1.0, 4200.0) as u32;
    let dst = [
        Point { x: 0.0, y: 0.0 },
        Point {
            x: (width.saturating_sub(1)) as f32,
            y: 0.0,
        },
        Point {
            x: (width.saturating_sub(1)) as f32,
            y: (height.saturating_sub(1)) as f32,
        },
        Point {
            x: 0.0,
            y: (height.saturating_sub(1)) as f32,
        },
    ];
    let Some(h) = solve_homography(&dst, &quad) else {
        return Ok(source.clone());
    };
    let mut buffer = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for y in 0..height {
        if y % 64 == 0 {
            check_cancel(cancel)?;
        }
        let v = f64::from(y);
        for x in 0..width {
            let u = f64::from(x);
            let denominator = h[6] * u + h[7] * v + 1.0;
            if denominator.abs() < 1e-9 {
                buffer.extend_from_slice(&[255, 255, 255]);
                continue;
            }
            let sx = ((h[0] * u + h[1] * v + h[2]) / denominator) as f32;
            let sy = ((h[3] * u + h[4] * v + h[5]) / denominator) as f32;
            if let Some(mask) = detection {
                if !mask_allows(mask, sx, sy) {
                    buffer.extend_from_slice(&[255, 255, 255]);
                    continue;
                }
            }
            let pixel = sample_bilinear(source, sx, sy);
            buffer.extend_from_slice(&pixel.0);
        }
    }
    Ok(RgbImage::from_raw(width, height, buffer)
        .unwrap_or_else(|| RgbImage::new(width.max(1), height.max(1))))
}

/// Rotates by quarter turns clockwise (`0..=3`), consuming the input.
fn rotate_rgb_clockwise(image: RgbImage, rotation: u8) -> RgbImage {
    match rotation % 4 {
        1 => image::imageops::rotate90(&image),
        2 => image::imageops::rotate180(&image),
        3 => image::imageops::rotate270(&image),
        _ => image,
    }
}

/// Applies rotation and either the manual crop quad or automatic detection.
fn scan_geometry(
    image: RgbImage,
    edits: &ScanEdits,
    cancel: &Arc<AtomicBool>,
) -> Result<RgbImage, PdfError> {
    check_cancel(cancel)?;
    let rotated = rotate_rgb_clockwise(image, edits.rotation);
    check_cancel(cancel)?;
    if let Some(quad) = edits.crop {
        if quad.is_full_frame() {
            return Ok(rotated);
        }
        let (width, height) = rotated.dimensions();
        return warp_perspective_inner(&rotated, quad.to_pixels(width, height), None, cancel);
    }
    scan_image(rotated, cancel)
}

fn scan_image(image: RgbImage, cancel: &Arc<AtomicBool>) -> Result<RgbImage, PdfError> {
    check_cancel(cancel)?;
    match detect_document_detail(&image) {
        Some(detection) => warp_perspective_masked(&image, &detection, cancel),
        None => Ok(image),
    }
}

// ---------------------------------------------------------------------------
// Filters
// ---------------------------------------------------------------------------

enum Processed {
    Rgb(RgbImage),
    Gray(GrayImage),
}

fn apply_filter_with_contrast(
    image: RgbImage,
    filter: ScanFilter,
    contrast: i16,
    cancel: &Arc<AtomicBool>,
) -> Result<Processed, PdfError> {
    let lut = contrast_lut(contrast);
    match filter {
        ScanFilter::Off => Ok(Processed::Rgb(image)),
        ScanFilter::Color => {
            let mut rgb = enhance_color(image, cancel)?;
            if let Some(lut) = lut.as_ref() {
                apply_lut_rgb(&mut rgb, lut, cancel)?;
            }
            Ok(Processed::Rgb(rgb))
        }
        ScanFilter::Gray => {
            let mut gray = enhance_gray(image, cancel)?;
            if let Some(lut) = lut.as_ref() {
                apply_lut_gray(&mut gray, lut, cancel)?;
            }
            Ok(Processed::Gray(gray))
        }
        // Contrast shapes the leveled gray before binarization so B&W output
        // stays strictly black and white.
        ScanFilter::Bw => Ok(Processed::Gray(enhance_bw_with_lut(
            image,
            lut.as_ref(),
            cancel,
        )?)),
    }
}

fn apply_lut_rgb(
    image: &mut RgbImage,
    lut: &[u8; 256],
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    for (index, pixel) in image.pixels_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        for channel in 0..3 {
            pixel[channel] = lut[usize::from(pixel[channel])];
        }
    }
    Ok(())
}

fn apply_lut_gray(
    image: &mut GrayImage,
    lut: &[u8; 256],
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    for (index, value) in image.as_mut().iter_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        *value = lut[usize::from(*value)];
    }
    Ok(())
}

fn grid_axis(len: u32, cell: u32, grid: usize) -> (Vec<usize>, Vec<usize>, Vec<f32>) {
    let len = len as usize;
    let mut low = vec![0usize; len];
    let mut high = vec![0usize; len];
    let mut frac = vec![0f32; len];
    if grid == 0 {
        return (low, high, frac);
    }
    for (position, slot) in low.iter_mut().enumerate() {
        let coordinate = (position as f32 + 0.5) / cell as f32 - 0.5;
        let clamped = coordinate.clamp(0.0, (grid - 1) as f32);
        let base = clamped.floor() as usize;
        *slot = base.min(grid - 1);
        high[position] = (base + 1).min(grid - 1);
        frac[position] = clamped - base as f32;
    }
    (low, high, frac)
}

/// Estimates the paper colour across the image from the brightest pixels of
/// each grid cell, ignores cells that are not paper (coloured blocks, photos),
/// interpolates the rest and divides the photo by that smooth field. Shadows
/// and warm indoor lighting disappear; the paper becomes neutral white while
/// coloured ink keeps (and gains) its saturation. Returns `None` when the
/// image has no clear paper majority, so ordinary photos are left alone.
fn fill_cell_gaps(
    field: &mut [[f32; 3]],
    anchors: &[bool],
    gw: usize,
    gh: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<bool, PdfError> {
    let Some(count) = gw.checked_mul(gh) else {
        return Ok(false);
    };
    if count == 0 || field.len() != count || anchors.len() != count {
        return Ok(false);
    }
    let anchor_count = anchors.iter().filter(|&&anchor| anchor).count();
    if anchor_count == 0 {
        return Ok(false);
    }
    let mut filled = anchors.to_vec();
    let mut remaining = count - anchor_count;
    let max_passes = gw.max(gh).saturating_add(4);
    let mut passes = 0usize;
    while remaining > 0 && passes <= max_passes {
        let mut updates: Vec<(usize, [f32; 3])> = Vec::new();
        for index in 0..count {
            if filled[index] {
                continue;
            }
            let gx = index % gw;
            let gy = index / gw;
            let mut weight_sum = 0.0f32;
            let mut accum = [0.0f32; 3];
            for dy in -1i32..=1 {
                let ny = gy as i32 + dy;
                if ny < 0 || ny >= gh as i32 {
                    continue;
                }
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = gx as i32 + dx;
                    if nx < 0 || nx >= gw as i32 {
                        continue;
                    }
                    let neighbor = ny as usize * gw + nx as usize;
                    if !filled[neighbor] {
                        continue;
                    }
                    let weight = if dx == 0 || dy == 0 { 1.0 } else { 0.5 };
                    weight_sum += weight;
                    let sample = field[neighbor];
                    for (channel, slot) in accum.iter_mut().enumerate() {
                        *slot += sample[channel] * weight;
                    }
                }
            }
            if weight_sum > 0.0 {
                let mut rgb = [0.0f32; 3];
                for (channel, slot) in rgb.iter_mut().enumerate() {
                    *slot = accum[channel] / weight_sum;
                }
                updates.push((index, rgb));
            }
        }
        if updates.is_empty() {
            return Ok(false);
        }
        for (index, rgb) in updates {
            field[index] = rgb;
            filled[index] = true;
            remaining -= 1;
        }
        passes += 1;
        if passes.is_multiple_of(8) {
            check_cancel(cancel)?;
        }
    }
    if remaining > 0 {
        return Ok(false);
    }
    // Relax the filled cells so their illumination is a smooth gradient
    // instead of a wavefront seam at the anchors.
    if anchor_count < count {
        for pass in 0..64 {
            if pass % 16 == 0 {
                check_cancel(cancel)?;
            }
            let previous = field.to_vec();
            for index in 0..count {
                if anchors[index] {
                    continue;
                }
                let gx = index % gw;
                let gy = index / gw;
                let mut sum = [0.0f32; 3];
                let mut weight_total = 0.0f32;
                for dy in -1i32..=1 {
                    let ny = gy as i32 + dy;
                    if ny < 0 || ny >= gh as i32 {
                        continue;
                    }
                    for dx in -1i32..=1 {
                        let nx = gx as i32 + dx;
                        if nx < 0 || nx >= gw as i32 {
                            continue;
                        }
                        let neighbor = ny as usize * gw + nx as usize;
                        let weight = if dx == 0 && dy == 0 {
                            2.0
                        } else if dx == 0 || dy == 0 {
                            1.0
                        } else {
                            0.5
                        };
                        let sample = previous[neighbor];
                        for (channel, slot) in sum.iter_mut().enumerate() {
                            *slot += sample[channel] * weight;
                        }
                        weight_total += weight;
                    }
                }
                if weight_total > 0.0 {
                    for (channel, slot) in field[index].iter_mut().enumerate() {
                        *slot = sum[channel] / weight_total;
                    }
                }
            }
        }
    }
    Ok(true)
}

/// Light 3x3 binomial smoothing of the illumination grid. Neighbours whose
/// brightness jumps (a shadow boundary) are skipped so the shadow edge is not
/// smeared back into the flattened page.
fn smooth_cell_field(field: &[[f32; 3]], gw: usize, gh: usize) -> Vec<[f32; 3]> {
    let mut smoothed = vec![[0f32; 3]; gw.saturating_mul(gh)];
    for gy in 0..gh {
        for gx in 0..gw {
            let center = field[gy * gw + gx];
            let center_level = (center[0] + center[1] + center[2]).max(1.0);
            let mut accum = [0.0f32; 3];
            let mut weight_total = 0.0f32;
            for dy in -1i32..=1 {
                let yy = (gy as i32 + dy).clamp(0, gh as i32 - 1) as usize;
                let wy = if dy == 0 { 2.0 } else { 1.0 };
                for dx in -1i32..=1 {
                    let xx = (gx as i32 + dx).clamp(0, gw as i32 - 1) as usize;
                    let sample = field[yy * gw + xx];
                    let sample_level = sample[0] + sample[1] + sample[2];
                    let ratio = sample_level / center_level;
                    if !(0.955..=1.047).contains(&ratio) {
                        continue;
                    }
                    let weight = wy * if dx == 0 { 2.0 } else { 1.0 };
                    for (channel, slot) in accum.iter_mut().enumerate() {
                        *slot += sample[channel] * weight;
                    }
                    weight_total += weight;
                }
            }
            if weight_total > 0.0 {
                for (channel, slot) in smoothed[gy * gw + gx].iter_mut().enumerate() {
                    *slot = accum[channel] / weight_total;
                }
            } else {
                smoothed[gy * gw + gx] = center;
            }
        }
    }
    smoothed
}

fn flatten_illumination(
    image: &RgbImage,
    cancel: &Arc<AtomicBool>,
) -> Result<Option<RgbImage>, PdfError> {
    let (w, h) = image.dimensions();
    if w < 32 || h < 32 {
        return Ok(None);
    }
    // Small cells keep the illumination estimate locked to the paper right up
    // to the edges of shadows, headers and photos instead of bleeding a cell's
    // worth of halo around them.
    let cell = ((w.max(h) as f32) / 128.0).round().clamp(6.0, 48.0) as u32;
    let gw = (w / cell) as usize + usize::from(w % cell != 0);
    let gh = (h / cell) as usize + usize::from(h % cell != 0);
    let Some(count) = gw.checked_mul(gh).filter(|&n| n > 0) else {
        return Ok(None);
    };

    // Pass 1: luminance histogram per cell.
    let mut histograms = vec![[0u32; 256]; count];
    for (y, row) in image.rows().enumerate() {
        if y % 128 == 0 {
            check_cancel(cancel)?;
        }
        let gy = (y as u32 / cell) as usize;
        for (x, pixel) in row.enumerate() {
            let gx = (x as u32 / cell) as usize;
            let level = usize::from(luma_u8(pixel));
            if let Some(slot) = histograms.get_mut(gy * gw + gx) {
                slot[level] = slot[level].saturating_add(1);
            }
        }
    }
    // The brightest ~12% of a cell approximates the bare paper in it.
    let mut cutoffs = vec![0u8; count];
    for (slot, hist) in cutoffs.iter_mut().zip(histograms.iter()) {
        let total: u32 = hist.iter().sum();
        if total == 0 {
            continue;
        }
        let target = (u64::from(total) * 88).div_ceil(100).max(1);
        let mut cumulative = 0u32;
        let mut cutoff = 255u8;
        for (value, &cell_count) in hist.iter().enumerate() {
            cumulative = cumulative.saturating_add(cell_count);
            if u64::from(cumulative) >= target {
                cutoff = value as u8;
                break;
            }
        }
        *slot = cutoff;
    }

    // Pass 2: mean colour of those bright pixels.
    let mut sums = vec![[0u64; 4]; count];
    let mut counts = vec![0u64; count];
    for (y, row) in image.rows().enumerate() {
        if y % 128 == 0 {
            check_cancel(cancel)?;
        }
        let gy = (y as u32 / cell) as usize;
        for (x, pixel) in row.enumerate() {
            let index = gy * gw + (x as u32 / cell) as usize;
            let Some(&cutoff) = cutoffs.get(index) else {
                continue;
            };
            let level = luma_u8(pixel);
            if level < cutoff {
                continue;
            }
            if let Some(slot) = sums.get_mut(index) {
                slot[0] += u64::from(pixel[0]);
                slot[1] += u64::from(pixel[1]);
                slot[2] += u64::from(pixel[2]);
                slot[3] += u64::from(level);
            }
            if let Some(slot) = counts.get_mut(index) {
                *slot += 1;
            }
        }
    }

    struct PaperCell {
        level: f32,
        rgb: [f32; 3],
        u: f32,
        v: f32,
    }
    let mut cells: Vec<Option<PaperCell>> = (0..count).map(|_| None).collect();
    let mut levels: Vec<f32> = Vec::with_capacity(count);
    for (index, slot) in cells.iter_mut().enumerate() {
        let n = counts[index];
        if n == 0 {
            continue;
        }
        let nf = n as f32;
        let rgb = [
            sums[index][0] as f32 / nf,
            sums[index][1] as f32 / nf,
            sums[index][2] as f32 / nf,
        ];
        let level = sums[index][3] as f32 / nf;
        let sum = rgb[0] + rgb[1] + rgb[2];
        if sum < 12.0 || !level.is_finite() {
            continue;
        }
        levels.push(level);
        *slot = Some(PaperCell {
            level,
            rgb,
            u: rgb[0] / sum,
            v: rgb[1] / sum,
        });
    }
    if levels.is_empty() {
        return Ok(None);
    }
    levels.sort_by(f32::total_cmp);
    let reference_level = levels[(levels.len() * 3) / 4];
    if reference_level < 16.0 {
        return Ok(None);
    }

    // Chromaticity of the well-lit paper cells is the white reference.
    let mut ref_us: Vec<f32> = Vec::new();
    let mut ref_vs: Vec<f32> = Vec::new();
    for cell in cells.iter().flatten() {
        if cell.level >= reference_level * 0.55 {
            ref_us.push(cell.u);
            ref_vs.push(cell.v);
        }
    }
    if ref_us.is_empty() {
        return Ok(None);
    }
    let ref_u = median_f32(&mut ref_us);
    let ref_v = median_f32(&mut ref_vs);

    let mut valid = vec![false; count];
    let mut field = vec![[0f32; 3]; count];
    let mut valid_count = 0usize;
    for (index, cell) in cells.iter().enumerate() {
        let Some(cell) = cell else {
            continue;
        };
        let chroma_distance = (cell.u - ref_u).hypot(cell.v - ref_v);
        if cell.level >= reference_level * 0.30 && chroma_distance <= 0.06 {
            valid[index] = true;
            field[index] = cell.rgb;
            valid_count += 1;
        }
    }
    // The page should be mostly paper; otherwise this is not a document and
    // flattening would just wash out a normal photo.
    if valid_count * 2 < count {
        return Ok(None);
    }

    // Non-paper cells (header, photos, ...) borrow the illumination of the
    // nearest paper cells instead of using their own colour.
    let mut bright_anchors = vec![false; count];
    for index in 0..count {
        if !valid[index] {
            continue;
        }
        if let Some(cell) = &cells[index] {
            if cell.level >= reference_level * 0.80 {
                bright_anchors[index] = true;
            }
        }
    }
    if !fill_cell_gaps(&mut field, &valid, gw, gh, cancel)? {
        return Ok(None);
    }
    // Coloured blocks and photos are filled from the well-lit paper only, so
    // a shadow crossing a banner is left as a natural darkening of the banner
    // instead of a bright wedge where the shadow edge was guessed.
    let mut bright_field = vec![[0f32; 3]; count];
    for index in 0..count {
        if bright_anchors[index] {
            bright_field[index] = field[index];
        }
    }
    if !fill_cell_gaps(&mut bright_field, &bright_anchors, gw, gh, cancel)? {
        bright_field = field.clone();
    }
    let smoothed = smooth_cell_field(&field, gw, gh);
    let smoothed_bright = smooth_cell_field(&bright_field, gw, gh);
    let smoothed_levels: Vec<f32> = smoothed
        .iter()
        .map(|cell| (cell[0] + cell[1] + cell[2]).max(1.0))
        .collect();
    let bright_levels: Vec<f32> = smoothed_bright
        .iter()
        .map(|cell| (cell[0] + cell[1] + cell[2]).max(1.0))
        .collect();
    let (w_usize, h_usize) = (w as usize, h as usize);
    // The window must swallow the thickest text strokes and bold titles, or
    // mid-gray faded print estimates itself as paper and gets whitened away.
    let radius = ((w.max(h) as f32) * 0.014).round().clamp(3.0, 48.0) as usize;
    let plane = luma_plane(image, cancel)?;
    let closed = close_plane(&plane, w_usize, h_usize, radius, cancel)?;
    let (x_low, x_high, x_frac) = grid_axis(w, cell, gw);
    let (y_low, y_high, y_frac) = grid_axis(h, cell, gh);
    let source = image.as_raw();
    let mut output = vec![0u8; source.len()];
    let mut offset = 0usize;
    for y in 0..h_usize {
        if y % 64 == 0 {
            check_cancel(cancel)?;
        }
        let row_low = y_low[y] * gw;
        let row_high = y_high[y] * gw;
        let ty = y_frac[y];
        let closed_row = y * w_usize;
        for x in 0..w_usize {
            let left = x_low[x];
            let right = x_high[x];
            let tx = x_frac[x];
            let cell_index = (y as u32 / cell) as usize * gw + (x as u32 / cell) as usize;
            let paper_cell = valid.get(cell_index).copied().unwrap_or(false);
            let (grid, levels, snap): (&[[f32; 3]], &[f32], bool) = if paper_cell {
                (&smoothed, &smoothed_levels, true)
            } else {
                (&smoothed_bright, &bright_levels, false)
            };
            let top = edge_blend(
                grid[row_low + left],
                grid[row_low + right],
                levels[row_low + left],
                levels[row_low + right],
                tx,
                snap,
            );
            let bottom = edge_blend(
                grid[row_high + left],
                grid[row_high + right],
                levels[row_high + left],
                levels[row_high + right],
                tx,
                snap,
            );
            let top_level = (top[0] + top[1] + top[2]).max(1.0);
            let bottom_level = (bottom[0] + bottom[1] + bottom[2]).max(1.0);
            let mut paper = edge_blend(top, bottom, top_level, bottom_level, ty, snap);
            let pixel = Rgb([source[offset], source[offset + 1], source[offset + 2]]);
            let coarse_luma = luma_f32(paper);
            let pixel_luma = f32::from(luma_u8(&pixel));
            // Paper pixels take the closing's per-pixel paper brightness so
            // shadow edges stay sharp. Solid ink and coloured blocks keep the
            // smooth cell field; brightening ink or a blue header would wreck
            // them.
            if pixel_luma >= coarse_luma * 0.45 {
                let closed_value = f32::from(closed[closed_row + x]);
                // A closed level far below the smooth paper field is a solid
                // gray object wider than the window, not a shadow on paper;
                // brightening its own paper estimate would erase it.
                if closed_value >= coarse_luma * 0.55 {
                    if let Some((u, v)) = chroma_of(&pixel) {
                        if (u - ref_u).hypot(v - ref_v) <= 0.05 {
                            let factor = (closed_value / coarse_luma.max(1.0)).clamp(0.55, 4.0);
                            for channel in paper.iter_mut() {
                                *channel *= factor;
                            }
                        }
                    }
                }
            }
            for channel in 0..3 {
                let value = f32::from(source[offset + channel]) * 255.0 / paper[channel].max(8.0);
                output[offset + channel] = value.round().clamp(0.0, 255.0) as u8;
            }
            offset += 3;
        }
    }
    Ok(Some(
        RgbImage::from_raw(w, h, output).unwrap_or_else(|| RgbImage::new(w, h)),
    ))
}

/// Bilinear step between two grid cells, but across a sharp illumination jump
/// (shadow edge) on paper it snaps to the nearer cell instead of blending the
/// lit and shadowed paper colours into a grey halo. Under coloured blocks and
/// photos (`snap == false`) the relaxed field is interpolated smoothly.
fn edge_blend(
    a: [f32; 3],
    b: [f32; 3],
    a_level: f32,
    b_level: f32,
    t: f32,
    snap: bool,
) -> [f32; 3] {
    let ratio = a_level.max(b_level) / a_level.min(b_level);
    if snap && ratio > 1.065 {
        return if t < 0.5 { a } else { b };
    }
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        *slot = a[channel] + (b[channel] - a[channel]) * t;
    }
    out
}

fn enhance_color(image: RgbImage, cancel: &Arc<AtomicBool>) -> Result<RgbImage, PdfError> {
    let mut rgb = match flatten_illumination(&image, cancel)? {
        Some(normalized) => normalized,
        None => image,
    };
    deepen_tones(&mut rgb, cancel)?;
    boost_vibrance(&mut rgb, COLOR_VIBRANCE, cancel)?;
    Ok(rgb)
}

/// Soft scanner grayscale: flattened, neutral paper, then an S-curve tone map
/// that clips residual paper grain to white while keeping smooth anti-aliased
/// strokes and faint print as gray tones. Ordinary photos (no paper majority)
/// only get a contrast stretch so they are not turned into high-contrast art.
fn enhance_gray(image: RgbImage, cancel: &Arc<AtomicBool>) -> Result<GrayImage, PdfError> {
    match flatten_illumination(&image, cancel)? {
        Some(normalized) => {
            let gray = rgb_to_gray(&normalized, cancel)?;
            if flattened_blank(&gray, cancel)? {
                return Ok(white_gray(gray.width(), gray.height()));
            }
            soft_gray_tone(gray, cancel)
        }
        None => {
            let gray = rgb_to_gray(&image, cancel)?;
            stretch_gray(gray, cancel)
        }
    }
}

fn white_gray(width: u32, height: u32) -> GrayImage {
    GrayImage::from_pixel(width, height, image::Luma([255]))
}

/// True when a flattened page has no tones dark enough to be print: the gap
/// between its dark and paper percentiles is barely wider than grain. Any
/// tone curve would stretch that noise into visible speckle or ink.
fn flattened_blank(gray: &GrayImage, cancel: &Arc<AtomicBool>) -> Result<bool, PdfError> {
    let mut hist = [0u64; 256];
    for (index, &value) in gray.as_raw().iter().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        hist[usize::from(value)] = hist[usize::from(value)].saturating_add(1);
    }
    let total = u64::from(gray.width()) * u64::from(gray.height());
    if total == 0 {
        return Ok(false);
    }
    let dark = percentile_value(&hist, total, 0.004);
    let paper = percentile_value(&hist, total, 0.70);
    Ok(paper.saturating_sub(dark) < FLATTENED_BLANK_MIN_SPAN)
}

fn enhance_bw_with_lut(
    image: RgbImage,
    contrast: Option<&[u8; 256]>,
    cancel: &Arc<AtomicBool>,
) -> Result<GrayImage, PdfError> {
    let (base, flattened) = match flatten_illumination(&image, cancel)? {
        Some(normalized) => (normalized, true),
        None => (image, false),
    };
    let gray = rgb_to_gray(&base, cancel)?;
    if flattened && flattened_blank(&gray, cancel)? {
        return Ok(white_gray(gray.width(), gray.height()));
    }
    let mut leveled = stretch_gray(gray, cancel)?;
    if let Some(lut) = contrast {
        apply_lut_gray(&mut leveled, lut, cancel)?;
    }
    binarize(&leveled, cancel)
}

fn percentile_lut(hist: &[u64; 256], total: u64) -> Option<[u8; 256]> {
    if total == 0 {
        return None;
    }
    let low_target = ((total as f64) * 0.004).floor() as u64;
    let high_target = ((total as f64) * 0.996).ceil() as u64;
    let mut cumulative = 0u64;
    let mut low = 0u8;
    for (value, &count) in hist.iter().enumerate() {
        cumulative += count;
        if cumulative > low_target {
            low = value as u8;
            break;
        }
    }
    cumulative = 0;
    let mut high = 255u8;
    for (value, &count) in hist.iter().enumerate() {
        cumulative += count;
        if cumulative >= high_target {
            high = value as u8;
            break;
        }
    }
    if high <= low.saturating_add(16) {
        return None;
    }
    let mut lut = [0u8; 256];
    let low_f = f32::from(low);
    let span = f32::from(high - low);
    for (value, slot) in lut.iter_mut().enumerate() {
        let mapped = (value as f32 - low_f) * 255.0 / span;
        *slot = mapped.round().clamp(0.0, 255.0) as u8;
    }
    Some(lut)
}

fn luma_plane(image: &RgbImage, cancel: &Arc<AtomicBool>) -> Result<Vec<u8>, PdfError> {
    let mut out = Vec::with_capacity(image.as_raw().len() / 3);
    for (index, pixel) in image.pixels().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        out.push(luma_u8(pixel));
    }
    Ok(out)
}

/// One-dimensional sliding max (dilation) or min (erosion) over a window of
/// radius `radius`, clamped at the image edges.
fn rank_window(
    src: &[u8],
    w: usize,
    h: usize,
    radius: usize,
    horizontal: bool,
    max_mode: bool,
) -> Vec<u8> {
    let mut out = vec![0u8; src.len()];
    let len = w.saturating_mul(h);
    if w == 0 || h == 0 || src.len() < len || out.len() < len {
        return out;
    }
    // Monotonic deque of indices per line: amortised O(1) per pixel, so even a
    // wide closing window stays fast on full-resolution scans.
    let (lines, line_len, stride, line_step) = if horizontal {
        (h, w, 1usize, w)
    } else {
        (w, h, w, 1usize)
    };
    let mut deque: Vec<usize> = Vec::with_capacity(line_len);
    for line in 0..lines {
        deque.clear();
        let mut head = 0usize;
        let base = line * line_step;
        let mut next_add = 0usize;
        for center in 0..line_len {
            let right = (center + radius).min(line_len - 1);
            while next_add <= right {
                let position = next_add;
                let value = src[base + position * stride];
                while deque.len() > head {
                    let back = deque[deque.len() - 1];
                    let back_value = src[base + back * stride];
                    let drop = if max_mode {
                        back_value <= value
                    } else {
                        back_value >= value
                    };
                    if !drop {
                        break;
                    }
                    deque.pop();
                }
                deque.push(position);
                next_add += 1;
            }
            let left = center.saturating_sub(radius);
            while head < deque.len() && deque[head] < left {
                head += 1;
            }
            if let Some(&best) = deque.get(head) {
                out[base + center * stride] = src[base + best * stride];
            }
        }
    }
    out
}

/// Grayscale morphological closing: removes dark features narrower than the
/// structuring element (text strokes, noise) and leaves bare paper behind.
/// Unlike a box blur it keeps shadow boundaries at pixel sharpness, which is
/// what the per-pixel paper estimate needs.
fn close_plane(
    luma: &[u8],
    w: usize,
    h: usize,
    radius: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<u8>, PdfError> {
    let dilated = rank_window(luma, w, h, radius, true, true);
    check_cancel(cancel)?;
    let dilated = rank_window(&dilated, w, h, radius, false, true);
    check_cancel(cancel)?;
    let closed = rank_window(&dilated, w, h, radius, true, false);
    check_cancel(cancel)?;
    Ok(rank_window(&closed, w, h, radius, false, false))
}

fn luma_f32(pixel: [f32; 3]) -> f32 {
    (54.0 * pixel[0] + 183.0 * pixel[1] + 19.0 * pixel[2]) / 256.0
}

/// Pulls the darkest tones down to near-black after flattening. Subtracting
/// the same value from all channels keeps paper white and preserves hue while
/// giving text and line art scanner-like contrast instead of a washed look.
fn deepen_tones(image: &mut RgbImage, cancel: &Arc<AtomicBool>) -> Result<(), PdfError> {
    let mut hist = [0u64; 256];
    for (index, pixel) in image.pixels().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        hist[usize::from(luma_u8(pixel))] += 1;
    }
    let total = u64::from(image.width()) * u64::from(image.height());
    let low = percentile_value(&hist, total, 0.006);
    if low <= 4 {
        return Ok(());
    }
    let subtract = (f32::from(low) * 0.8).min(64.0);
    let scale = 255.0 / (255.0 - subtract);
    let mut lut = [0u8; 256];
    for (value, slot) in lut.iter_mut().enumerate() {
        let mapped = (value as f32 - subtract) * scale;
        *slot = mapped.round().clamp(0.0, 255.0) as u8;
    }
    for (index, pixel) in image.pixels_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        for channel in 0..3 {
            pixel[channel] = lut[usize::from(pixel[channel])];
        }
    }
    Ok(())
}

/// Gentle vibrance: boosts muted colors while leaving neutral paper, deep ink,
/// and already saturated colors almost untouched.
fn boost_vibrance(
    image: &mut RgbImage,
    amount: f32,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    if amount <= 0.0 {
        return Ok(());
    }
    for (index, pixel) in image.pixels_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        let r = f32::from(pixel[0]);
        let g = f32::from(pixel[1]);
        let b = f32::from(pixel[2]);
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        let chroma = high - low;
        if chroma <= 0.5 {
            continue;
        }
        let luma = luma_f32([r, g, b]);
        // Fade out near pure white and near black so paper stays neutral and
        // ink does not pick up colour casts.
        let white_fade = ((248.0 - luma) / 24.0).clamp(0.0, 1.0);
        let black_fade = ((luma - 12.0) / 24.0).clamp(0.0, 1.0);
        let weight = white_fade * black_fade;
        if weight <= 0.0 {
            continue;
        }
        let saturation = (chroma / high.max(1.0)).clamp(0.0, 1.0);
        let factor = 1.0 + amount * (1.0 - saturation) * weight;
        for channel in 0..3 {
            let value = f32::from(pixel[channel]);
            let boosted = luma + (value - luma) * factor;
            pixel[channel] = boosted.round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

fn rgb_to_gray(image: &RgbImage, cancel: &Arc<AtomicBool>) -> Result<GrayImage, PdfError> {
    let (width, height) = image.dimensions();
    let mut gray = GrayImage::new(width, height);
    for (index, (chunk, out)) in image
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .zip(gray.as_mut().iter_mut())
        .enumerate()
    {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        let red = u32::from(chunk[0]);
        let green = u32::from(chunk[1]);
        let blue = u32::from(chunk[2]);
        *out = ((54 * red + 183 * green + 19 * blue + 128) >> 8) as u8;
    }
    Ok(gray)
}

fn stretch_gray(gray: GrayImage, cancel: &Arc<AtomicBool>) -> Result<GrayImage, PdfError> {
    let mut hist = [0u64; 256];
    for (index, &value) in gray.as_raw().iter().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        hist[usize::from(value)] = hist[usize::from(value)].saturating_add(1);
    }
    let total = u64::from(gray.width()) * u64::from(gray.height());
    let Some(lut) = percentile_lut(&hist, total) else {
        return Ok(gray);
    };
    let mut out = gray;
    for (index, value) in out.as_mut().iter_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        *value = lut[usize::from(*value)];
    }
    Ok(out)
}

/// Levels and a smoothstep S-curve for soft grayscale scans. Black is anchored
/// at the darkest ink and white slightly below the typical paper tone, so
/// paper grain clips to pure white while anti-aliased edges and faint print
/// keep their smooth gray values.
fn soft_gray_tone(gray: GrayImage, cancel: &Arc<AtomicBool>) -> Result<GrayImage, PdfError> {
    let mut hist = [0u64; 256];
    for (index, &value) in gray.as_raw().iter().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        hist[usize::from(value)] = hist[usize::from(value)].saturating_add(1);
    }
    let total = u64::from(gray.width()) * u64::from(gray.height());
    if total == 0 {
        return Ok(gray);
    }
    let black = percentile_value(&hist, total, SOFT_GRAY_BLACK_FRACTION);
    let paper = percentile_value(&hist, total, SOFT_GRAY_WHITE_FRACTION);
    if paper <= black.saturating_add(SOFT_GRAY_MIN_SPAN) {
        return stretch_gray(gray, cancel);
    }
    let white = paper
        .saturating_sub(SOFT_GRAY_WHITE_MARGIN)
        .max(black.saturating_add(SOFT_GRAY_MIN_SPAN));
    let span = f32::from(white - black).max(1.0);
    let black_f = f32::from(black);
    let mut lut = [0u8; 256];
    // Smoothstep alone lifted mid-gray faded print back toward the paper; a
    // slight gamma before it deepens midtones while paper grain still clips.
    for (value, slot) in lut.iter_mut().enumerate() {
        let t = ((value as f32 - black_f) / span).clamp(0.0, 1.0);
        let s = t.powf(1.2);
        let smooth = s * s * (3.0 - 2.0 * s);
        *slot = (smooth * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    let mut out = gray;
    for (index, value) in out.as_mut().iter_mut().enumerate() {
        if index % 131_072 == 0 {
            check_cancel(cancel)?;
        }
        *value = lut[usize::from(*value)];
    }
    Ok(out)
}

// Adaptive hysteresis binarization. Thresholds are fractions of a locally
// estimated paper level (grid of per-cell 96th percentiles, bilinearly
// interpolated) so residual shading after flattening cannot swallow strokes or
// turn grain into ink. Strong ink seeds grow through connected mid-level ink,
// and detached weak-only components (faint thin print) survive on their own;
// the artifact cleanup below still trims specks and faded rule remnants.
const BINARIZE_WEAK_RATIO: f32 = 0.90;
const BINARIZE_GROW_RATIO: f32 = 0.81;
const BINARIZE_STRONG_RATIO: f32 = 0.52;
const BINARIZE_WEAK_MIN: u8 = 140;
const BINARIZE_WEAK_MAX: u8 = 240;
const BINARIZE_BACKGROUND_PERCENT: u64 = 96;
const BINARIZE_CELL_TARGET: usize = 28;
const BINARIZE_CELL_MIN: usize = 8;
const BINARIZE_CELL_MAX: usize = 40;
const BINARIZE_BILATERAL_SIGMA: f32 = 22.0;
const BINARIZE_FLAT_RANGE: u8 = 40;
const BINARIZE_WEAK_COMPONENT_MIN_PIXELS: usize = 6;

// Cleanup thresholds are tuned for phone-photo scans and grow with the pixel
// area so they still cover 4 MP and 12 MP outputs alike. Components larger
// than the scaled cap are never removal candidates, so their pixel lists stay
// bounded.
const CLEAN_CAP_MIN_PIXELS: usize = 420;
const BORDER_TRASH_MIN_PIXELS: usize = 300;
const BORDER_TRASH_AREA_DIVISOR: usize = 7_000;
const RULE_DASH_MIN_PIXELS: usize = 200;
const RULE_DASH_AREA_DIVISOR: usize = 6_500;
const SPECK_ALWAYS_MAX_PIXELS: usize = 2;
const SPECK_ISOLATED_MIN_PIXELS: usize = 40;
const SPECK_ISOLATED_AREA_DIVISOR: usize = 120_000;
const SPECK_ISOLATION_MIN_RADIUS: usize = 12;
const SPECK_ISOLATION_RADIUS_FRACTION: f64 = 0.006;
const BORDER_ZONE_FRACTION: f64 = 0.022;
const FAINT_DOT_MAX_PIXELS: usize = 100;
const FAINT_DOT_MAX_THICKNESS: usize = 12;
const FAINT_DOT_MIN_GRAY: f64 = 190.0;
const FAINT_INLINE_GAP: usize = 16;
const FAINT_INLINE_SLOP: usize = 4;
const RULE_DASH_MAX_THICKNESS: usize = 24;
const RULE_DASH_MIN_WIDTH: usize = 6;
const RULE_DASH_MIN_GRAY: f64 = 185.0;
const RULE_INLINE_MAX_GRAY: f64 = 186.0;
const RULE_INLINE_MIN_HEIGHT: usize = 12;
const RULE_INLINE_GAP: usize = 24;
const RULE_INLINE_SLOP: usize = 2;
const RULE_PAIR_MIN_GAP: usize = 2;
const RULE_PAIR_MAX_GAP: usize = 80;
const RULE_PAIR_MAX_DY: usize = 10;

/// 3x3 conditional bilateral filter: settles paper grain and JPEG noise in
/// flat areas while leaving pixels on edges and thin strokes untouched, so
/// faint hairlines are not washed into the paper and thresholding does not
/// have to blur text into a bolder blob.
fn bilateral_denoise(src: &[u8], width: usize, height: usize, sigma: f32) -> Vec<u8> {
    let Some(len) = width.checked_mul(height) else {
        return src.to_vec();
    };
    if width == 0 || height == 0 || src.len() < len {
        return src.to_vec();
    }
    let inv = 1.0 / (2.0 * sigma * sigma);
    let mut range = [0f32; 256];
    for (difference, slot) in range.iter_mut().enumerate() {
        let value = difference as f32;
        *slot = (-value * value * inv).exp();
    }
    let mut out = vec![0u8; len];
    for y in 0..height {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(height - 1);
        let row = y * width;
        for x in 0..width {
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let center = src[row + x];
            let mut low = center;
            let mut high = center;
            for ny in y0..=y1 {
                let neighbor_row = ny * width;
                for nx in x0..=x1 {
                    let value = src[neighbor_row + nx];
                    low = low.min(value);
                    high = high.max(value);
                }
            }
            if high - low > BINARIZE_FLAT_RANGE {
                out[row + x] = center;
                continue;
            }
            let mut sum = 0f32;
            let mut weight_sum = 0f32;
            for ny in y0..=y1 {
                let wy = if ny == y { 2.0 } else { 1.0 };
                let neighbor_row = ny * width;
                for nx in x0..=x1 {
                    let wx = if nx == x { 2.0 } else { 1.0 };
                    let value = src[neighbor_row + nx];
                    let difference = i32::from(value).abs_diff(i32::from(center)) as usize;
                    let weight = wx * wy * range[difference.min(255)];
                    sum += weight * f32::from(value);
                    weight_sum += weight;
                }
            }
            out[row + x] = (sum / weight_sum.max(1e-6)).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

struct PaperLevelMap {
    cells: Vec<f32>,
    grid_w: usize,
    grid_h: usize,
    cell: usize,
}

impl PaperLevelMap {
    fn estimate(src: &[u8], width: usize, height: usize) -> Option<Self> {
        let cell =
            (width.max(height) / BINARIZE_CELL_TARGET).clamp(BINARIZE_CELL_MIN, BINARIZE_CELL_MAX);
        let grid_w = width.div_ceil(cell);
        let grid_h = height.div_ceil(cell);
        let count = grid_w.checked_mul(grid_h)?;
        if count == 0 {
            return None;
        }
        let mut histograms = vec![[0u32; 256]; count];
        for y in 0..height {
            let gy = y / cell;
            let row = y * width;
            for x in 0..width {
                let level = usize::from(src[row + x]);
                if let Some(hist) = histograms.get_mut(gy * grid_w + x / cell) {
                    hist[level] = hist[level].saturating_add(1);
                }
            }
        }
        let mut cells = vec![0f32; count];
        for (slot, hist) in cells.iter_mut().zip(histograms.iter()) {
            let total: u32 = hist.iter().sum();
            if total == 0 {
                *slot = 255.0;
                continue;
            }
            let target = u64::from(total) * BINARIZE_BACKGROUND_PERCENT / 100;
            let mut cumulative = 0u64;
            let mut level = 255u8;
            for (value, &count) in hist.iter().enumerate() {
                cumulative += u64::from(count);
                if cumulative > target {
                    level = value as u8;
                    break;
                }
            }
            *slot = f32::from(level);
        }
        // Light 3x3 average so cell-level noise does not print a grid pattern
        // into the threshold field.
        let mut smoothed = cells.clone();
        for gy in 0..grid_h {
            for gx in 0..grid_w {
                let mut sum = 0f32;
                let mut weight = 0f32;
                for dy in -1i32..=1 {
                    let ny = (gy as i32 + dy).clamp(0, grid_h as i32 - 1) as usize;
                    let wy = if dy == 0 { 2.0 } else { 1.0 };
                    for dx in -1i32..=1 {
                        let nx = (gx as i32 + dx).clamp(0, grid_w as i32 - 1) as usize;
                        let wx = if dx == 0 { 2.0 } else { 1.0 };
                        sum += cells[ny * grid_w + nx] * wx * wy;
                        weight += wx * wy;
                    }
                }
                smoothed[gy * grid_w + gx] = sum / weight.max(1.0);
            }
        }
        Some(Self {
            cells: smoothed,
            grid_w,
            grid_h,
            cell,
        })
    }

    fn axis(&self, position: usize, grid: usize) -> (usize, usize, f32) {
        let coordinate =
            ((position as f32 + 0.5) / self.cell as f32 - 0.5).clamp(0.0, (grid.max(1) - 1) as f32);
        let base = coordinate.floor() as usize;
        let low = base.min(grid.saturating_sub(1));
        let high = (base + 1).min(grid.saturating_sub(1));
        (low, high, coordinate - base as f32)
    }

    fn level_at(&self, x: usize, y: usize) -> f32 {
        let (x0, x1, tx) = self.axis(x, self.grid_w);
        let (y0, y1, ty) = self.axis(y, self.grid_h);
        let top_left = self.cells[y0 * self.grid_w + x0];
        let top_right = self.cells[y0 * self.grid_w + x1];
        let bottom_left = self.cells[y1 * self.grid_w + x0];
        let bottom_right = self.cells[y1 * self.grid_w + x1];
        let top = top_left + (top_right - top_left) * tx;
        let bottom = bottom_left + (bottom_right - bottom_left) * tx;
        top + (bottom - top) * ty
    }
}

/// Marks ink where the denoised gray falls below the adaptive weak level and
/// is either strongly dark or connected to a strong seed through mid-level
/// pixels. Growing only through mid-level pixels (tighter than the weak level)
/// keeps anti-aliased halos from inflating glyphs, and weak-only components
/// survive only when they are large enough and detached from existing ink, so
/// faint standalone thin print is kept without thickening nearby strokes.
/// Single grain pixels are dropped before cleanup.
fn threshold_hysteresis(
    denoised: &[u8],
    background: &PaperLevelMap,
    width: usize,
    height: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<u8>, PdfError> {
    let Some(len) = width.checked_mul(height) else {
        return Ok(Vec::new());
    };
    if width == 0 || height == 0 || denoised.len() < len {
        return Ok(vec![255; len]);
    }
    let mut grow = vec![false; len];
    let mut weak = vec![false; len];
    let mut out = vec![255u8; len];
    let mut stack: Vec<usize> = Vec::new();
    for y in 0..height {
        if y % 64 == 0 {
            check_cancel(cancel)?;
        }
        let row = y * width;
        for x in 0..width {
            let index = row + x;
            let paper = background.level_at(x, y);
            let weak_level = (paper * BINARIZE_WEAK_RATIO)
                .round()
                .clamp(f32::from(BINARIZE_WEAK_MIN), f32::from(BINARIZE_WEAK_MAX));
            let grow_level = weak_level * BINARIZE_GROW_RATIO;
            let strong_level = weak_level * BINARIZE_STRONG_RATIO;
            let value = f32::from(denoised[index]);
            if value < weak_level {
                weak[index] = true;
            }
            if value < grow_level {
                grow[index] = true;
            }
            if value < strong_level {
                out[index] = 0;
                stack.push(index);
            }
        }
    }
    while let Some(index) = stack.pop() {
        let x = index % width;
        let y = index / width;
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(height - 1);
        let x0 = x.saturating_sub(1);
        let x1 = (x + 1).min(width - 1);
        for ny in y0..=y1 {
            let row = ny * width;
            for nx in x0..=x1 {
                let neighbor = row + nx;
                if grow[neighbor] && out[neighbor] != 0 {
                    out[neighbor] = 0;
                    stack.push(neighbor);
                }
            }
        }
    }
    let mut visited = vec![false; len];
    let mut component: Vec<usize> = Vec::new();
    for start in 0..len {
        if !weak[start] || out[start] == 0 || visited[start] {
            continue;
        }
        visited[start] = true;
        component.clear();
        component.push(start);
        let mut cursor = 0usize;
        let mut touches_ink = false;
        while cursor < component.len() {
            let index = component[cursor];
            cursor += 1;
            let x = index % width;
            let y = index / width;
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let neighbor = row + nx;
                    if out[neighbor] == 0 {
                        touches_ink = true;
                    } else if weak[neighbor] && !visited[neighbor] {
                        visited[neighbor] = true;
                        component.push(neighbor);
                    }
                }
            }
        }
        if !touches_ink && component.len() >= BINARIZE_WEAK_COMPONENT_MIN_PIXELS {
            for &pixel in &component {
                out[pixel] = 0;
            }
        }
    }
    Ok(out)
}

fn binarize(gray: &GrayImage, cancel: &Arc<AtomicBool>) -> Result<GrayImage, PdfError> {
    check_cancel(cancel)?;
    let (width_u32, height_u32) = gray.dimensions();
    let width = width_u32 as usize;
    let height = height_u32 as usize;
    let data = gray.as_raw();
    let Some(len) = width.checked_mul(height) else {
        return Ok(gray.clone());
    };
    if width == 0 || height == 0 || data.len() < len {
        return Ok(gray.clone());
    }
    let denoised = bilateral_denoise(data, width, height, BINARIZE_BILATERAL_SIGMA);
    let background = PaperLevelMap::estimate(&denoised, width, height);
    let mut out = match background {
        Some(background) => threshold_hysteresis(&denoised, &background, width, height, cancel)?,
        None => data
            .iter()
            .map(|&value| if value < BINARIZE_WEAK_MAX { 0 } else { 255 })
            .collect(),
    };
    if out.len() < len {
        return Ok(gray.clone());
    }
    despeckle_bilevel(&mut out, data, width, height, cancel)?;
    Ok(GrayImage::from_raw(width_u32, height_u32, out)
        .unwrap_or_else(|| GrayImage::new(width_u32, height_u32)))
}
struct InkComponent {
    pixels: Vec<usize>,
    size: usize,
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
    mean_gray: f64,
    thin_horizontal: bool,
    tiny_faint: bool,
}

/// Number of ink pixels inside the inclusive rectangle, from a summed-area
/// table whose row and column 0 are empty.
fn ink_in_rect(integral: &[u32], stride: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> u32 {
    let top = y0 * stride;
    let bottom = (y1 + 1) * stride;
    let bottom_right = u64::from(integral.get(bottom + x1 + 1).copied().unwrap_or(0));
    let top_right = u64::from(integral.get(top + x1 + 1).copied().unwrap_or(0));
    let bottom_left = u64::from(integral.get(bottom + x0).copied().unwrap_or(0));
    let top_left = u64::from(integral.get(top + x0).copied().unwrap_or(0));
    let total = (bottom_right + top_left).saturating_sub(top_right + bottom_left);
    u32::try_from(total).unwrap_or(u32::MAX)
}

fn component_gap(a: &InkComponent, b: &InkComponent) -> usize {
    a.min_x
        .saturating_sub(b.max_x)
        .max(b.min_x.saturating_sub(a.max_x))
}

/// True when the vertical middle of `comp` lies within `other`'s vertical
/// span (plus a small slop). Used to tell inline punctuation like an equals
/// sign inside a text line from a rule hanging below the text baseline.
fn vertical_center_inside(comp: &InkComponent, other: &InkComponent, slop: usize) -> bool {
    let center = (comp.min_y + comp.max_y) / 2;
    center.saturating_add(slop) >= other.min_y && center <= other.max_y.saturating_add(slop)
}

/// Removes artefacts from the bilevel page while keeping real print and pen:
/// tiny specks, small isolated marks, edge slivers inside the paper border,
/// faint stray dots far from any dark ink, and chains of faded thin dashes
/// (remnants of a very light ruled underline). Faint dashes sitting in a text
/// line, like an equals sign, are kept because dark glyphs overlap them.
fn despeckle_bilevel(
    out: &mut [u8],
    gray: &[u8],
    width: usize,
    height: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    let Some(len) = width.checked_mul(height) else {
        return Ok(());
    };
    let stride = width + 1;
    let Some(cells) = stride.checked_mul(height + 1) else {
        return Ok(());
    };
    if width == 0 || height == 0 || out.len() < len || gray.len() < len || len > u32::MAX as usize {
        return Ok(());
    }
    let area = width.saturating_mul(height);
    let border_trash_max = BORDER_TRASH_MIN_PIXELS.max(area / BORDER_TRASH_AREA_DIVISOR);
    let dash_max_pixels = RULE_DASH_MIN_PIXELS.max(area / RULE_DASH_AREA_DIVISOR);
    let isolated_max_pixels = SPECK_ISOLATED_MIN_PIXELS.max(area / SPECK_ISOLATED_AREA_DIVISOR);
    let isolation_radius = SPECK_ISOLATION_MIN_RADIUS
        .max(((width.max(height) as f64) * SPECK_ISOLATION_RADIUS_FRACTION).round() as usize);
    let clean_cap = CLEAN_CAP_MIN_PIXELS
        .max(border_trash_max)
        .max(dash_max_pixels);
    let border_zone = ((width.max(height) as f64) * BORDER_ZONE_FRACTION).round() as usize;
    let mut integral = vec![0u32; cells];
    for y in 0..height {
        let Some(row) = out.get(y * width..(y + 1) * width) else {
            continue;
        };
        let above_row = y * stride;
        let below_row = (y + 1) * stride;
        let mut row_ink = 0u32;
        for x in 0..width {
            if row.get(x).copied() == Some(0) {
                row_ink += 1;
            }
            let above = integral.get(above_row + x + 1).copied().unwrap_or(0);
            if let Some(slot) = integral.get_mut(below_row + x + 1) {
                *slot = above.saturating_add(row_ink);
            }
        }
    }
    let mut visited = vec![false; len];
    let mut stack: Vec<usize> = Vec::new();
    let mut components: Vec<InkComponent> = Vec::new();
    for start in 0..len {
        if out.get(start).copied() != Some(0) || visited.get(start).copied().unwrap_or(true) {
            continue;
        }
        if components.len().is_multiple_of(4096) {
            check_cancel(cancel)?;
        }
        if let Some(seen) = visited.get_mut(start) {
            *seen = true;
        }
        stack.clear();
        stack.push(start);
        let mut pixels = Vec::new();
        let mut size = 0usize;
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        let mut gray_sum = 0u64;
        while let Some(index) = stack.pop() {
            size += 1;
            if size.is_multiple_of(262_144) {
                check_cancel(cancel)?;
            }
            if pixels.len() < clean_cap {
                pixels.push(index);
            }
            let x = index % width;
            let y = index / width;
            gray_sum += u64::from(gray.get(index).copied().unwrap_or(255));
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            for ny in y0..=y1 {
                let row = ny * width;
                for nx in x0..=x1 {
                    let neighbor = row + nx;
                    if out.get(neighbor).copied() != Some(0) {
                        continue;
                    }
                    if let Some(seen) = visited.get_mut(neighbor) {
                        if !*seen {
                            *seen = true;
                            stack.push(neighbor);
                        }
                    }
                }
            }
        }
        let mean_gray = gray_sum as f64 / size as f64;
        let comp_width = max_x - min_x + 1;
        let comp_height = max_y - min_y + 1;
        components.push(InkComponent {
            pixels,
            size,
            min_x,
            max_x,
            min_y,
            max_y,
            mean_gray,
            thin_horizontal: comp_height <= RULE_DASH_MAX_THICKNESS
                && comp_width >= RULE_DASH_MIN_WIDTH
                && comp_width >= comp_height * 2,
            tiny_faint: size <= FAINT_DOT_MAX_PIXELS
                && comp_height <= FAINT_DOT_MAX_THICKNESS
                && mean_gray >= FAINT_DOT_MIN_GRAY,
        });
    }
    let max_x_limit = width.saturating_sub(1);
    let max_y_limit = height.saturating_sub(1);
    let mut kill = vec![false; components.len()];
    let mut rule_candidate = vec![false; components.len()];
    for (index, comp) in components.iter().enumerate() {
        let mut remove = false;
        if comp.size <= SPECK_ALWAYS_MAX_PIXELS {
            remove = true;
        }
        if !remove && comp.size <= isolated_max_pixels {
            let x0 = comp.min_x.saturating_sub(isolation_radius);
            let y0 = comp.min_y.saturating_sub(isolation_radius);
            let x1 = comp.max_x.saturating_add(isolation_radius).min(max_x_limit);
            let y1 = comp.max_y.saturating_add(isolation_radius).min(max_y_limit);
            let nearby = ink_in_rect(&integral, stride, x0, y0, x1, y1);
            if nearby as usize <= comp.size {
                remove = true;
            }
        }
        if !remove
            && comp.size <= border_trash_max
            && (comp.max_x < border_zone
                || comp.min_x > max_x_limit.saturating_sub(border_zone)
                || comp.max_y < border_zone
                || comp.min_y > max_y_limit.saturating_sub(border_zone))
        {
            remove = true;
        }
        if !remove && comp.tiny_faint {
            let inline = components.iter().enumerate().any(|(other_index, other)| {
                if other_index == index || other.tiny_faint || other.mean_gray >= FAINT_DOT_MIN_GRAY
                {
                    return false;
                }
                if !vertical_center_inside(comp, other, FAINT_INLINE_SLOP) {
                    return false;
                }
                component_gap(comp, other) <= FAINT_INLINE_GAP
            });
            if !inline {
                remove = true;
            }
        }
        if !remove
            && comp.size <= dash_max_pixels
            && comp.thin_horizontal
            && comp.mean_gray >= RULE_DASH_MIN_GRAY
        {
            rule_candidate[index] = true;
        }
        kill[index] = remove;
    }
    let mut free_dashes: Vec<usize> = Vec::new();
    for (index, comp) in components.iter().enumerate() {
        if !rule_candidate[index] || kill[index] {
            continue;
        }
        let inline = components.iter().enumerate().any(|(other_index, other)| {
            if other_index == index {
                return false;
            }
            let other_height = other.max_y - other.min_y + 1;
            if other.mean_gray > RULE_INLINE_MAX_GRAY || other_height < RULE_INLINE_MIN_HEIGHT {
                return false;
            }
            if !vertical_center_inside(comp, other, RULE_INLINE_SLOP) {
                return false;
            }
            component_gap(comp, other) <= RULE_INLINE_GAP
        });
        if !inline {
            free_dashes.push(index);
        }
    }
    for (position, &first) in free_dashes.iter().enumerate() {
        for &second in free_dashes.iter().skip(position + 1) {
            let (Some(a), Some(b)) = (components.get(first), components.get(second)) else {
                continue;
            };
            let gap = component_gap(a, b);
            let center_a = (a.min_y + a.max_y) / 2;
            let center_b = (b.min_y + b.max_y) / 2;
            if (RULE_PAIR_MIN_GAP..=RULE_PAIR_MAX_GAP).contains(&gap)
                && center_a.abs_diff(center_b) <= RULE_PAIR_MAX_DY
            {
                kill[first] = true;
                kill[second] = true;
            }
        }
    }
    for (index, comp) in components.iter().enumerate() {
        if !kill[index] || comp.pixels.len() < comp.size {
            continue;
        }
        for &pixel in &comp.pixels {
            if let Some(slot) = out.get_mut(pixel) {
                *slot = 255;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

fn encode_error(error: impl std::fmt::Display) -> PdfError {
    PdfError::Io(io::Error::other(error.to_string()))
}

fn encode_rgb_jpeg(
    image: &RgbImage,
    output: &Path,
    quality: u8,
    dpi: Option<u16>,
) -> Result<(), PdfError> {
    let file = fs::File::create(output).map_err(PdfError::Io)?;
    let mut writer = io::BufWriter::new(file);
    let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality);
    if let Some(dpi) = dpi {
        encoder.set_pixel_density(PixelDensity::dpi(dpi));
    }
    encoder
        .encode(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(encode_error)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Inserts a PNG `pHYs` chunk right after `IHDR` so the PDF stage sees the
/// scan's A4-mapped resolution for `FitImage` pages.
fn insert_phys_chunk(png: &[u8], dpi: u16) -> Result<Vec<u8>, PdfError> {
    const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    const IHDR_END: usize = 8 + 4 + 4 + 13 + 4;
    if png.len() < IHDR_END || !png.starts_with(&SIGNATURE) || &png[12..16] != b"IHDR" {
        return Err(PdfError::InvalidInput {
            reason: "could not write PNG resolution metadata",
        });
    }
    let ppm = ((f64::from(dpi) / 0.0254).round() as u32).to_be_bytes();
    let mut chunk = Vec::with_capacity(25);
    chunk.extend_from_slice(&9u32.to_be_bytes());
    chunk.extend_from_slice(b"pHYs");
    chunk.extend_from_slice(&ppm);
    chunk.extend_from_slice(&ppm);
    chunk.push(1);
    let crc = crc32(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let mut out = Vec::with_capacity(png.len() + chunk.len());
    out.extend_from_slice(&png[..IHDR_END]);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[IHDR_END..]);
    Ok(out)
}

fn encode_gray_png(image: &GrayImage, output: &Path, dpi: u16) -> Result<(), PdfError> {
    let mut png = Vec::new();
    {
        let mut cursor = io::Cursor::new(&mut png);
        let encoder = PngEncoder::new(&mut cursor);
        encoder
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::L8,
            )
            .map_err(encode_error)?;
    }
    let with_resolution = insert_phys_chunk(&png, dpi)?;
    fs::write(output, with_resolution).map_err(PdfError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn file_hash(path: &Path) -> std::io::Result<u64> {
        let bytes = fs::read(path)?;
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Ok(hasher.finish())
    }

    fn temp_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "freya-scan-test-{}-{}-{}",
            name,
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create test temp dir");
        root
    }

    fn save_test_png(image: &RgbImage, path: &Path) {
        image
            .save_with_format(path, image::ImageFormat::Png)
            .expect("save test png");
    }

    fn point_in_quad(p: (f32, f32), quad: &[Point; 4]) -> bool {
        let mut sign = 0.0f32;
        for i in 0..4 {
            let a = quad[i];
            let b = quad[(i + 1) % 4];
            let cross = (b.x - a.x) * (p.1 - a.y) - (b.y - a.y) * (p.0 - a.x);
            if cross.abs() < 1e-4 {
                continue;
            }
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
        true
    }

    fn synthetic_document_page(
        width: u32,
        height: u32,
        quad: [Point; 4],
        mark: Option<(f32, f32)>,
    ) -> RgbImage {
        let mut image = RgbImage::from_pixel(width, height, Rgb([38, 33, 30]));
        let mark_src = mark.and_then(|(u, v)| {
            let page_dst = [
                Point { x: 0.0, y: 0.0 },
                Point { x: 100.0, y: 0.0 },
                Point { x: 100.0, y: 141.0 },
                Point { x: 0.0, y: 141.0 },
            ];
            let h = solve_homography(&page_dst, &quad)?;
            let denom = h[6] * f64::from(u) + h[7] * f64::from(v) + 1.0;
            if denom.abs() < 1e-9 {
                return None;
            }
            Some((
                ((h[0] * f64::from(u) + h[1] * f64::from(v) + h[2]) / denom) as f32,
                ((h[3] * f64::from(u) + h[4] * f64::from(v) + h[5]) / denom) as f32,
            ))
        });
        for y in 0..height {
            for x in 0..width {
                let p = (x as f32, y as f32);
                if point_in_quad(p, &quad) {
                    let paper = Rgb([242, 236, 222]);
                    image.put_pixel(x, y, paper);
                    if let Some((mx, my)) = mark_src {
                        let dx = x as f32 - mx;
                        let dy = y as f32 - my;
                        if dx * dx + dy * dy <= 64.0 {
                            image.put_pixel(x, y, Rgb([20, 20, 20]));
                        }
                    }
                }
            }
        }
        image
    }

    fn tilted_quad() -> [Point; 4] {
        [
            Point { x: 110.0, y: 90.0 },
            Point { x: 505.0, y: 125.0 },
            Point { x: 520.0, y: 705.0 },
            Point { x: 78.0, y: 675.0 },
        ]
    }

    #[test]
    fn detects_document_crops_background_and_keeps_orientation() {
        let quad = tilted_quad();
        let source = synthetic_document_page(600, 800, quad, Some((25.0, 35.0)));
        let expected = detect_document(&source).expect("document quad detected");
        // Output corners must come from the paper, not the dark background.
        let cancel = Arc::new(AtomicBool::new(false));
        let warped = warp_perspective(&source, expected, &cancel).expect("warp succeeds");
        let (w, h) = warped.dimensions();
        assert!(w > 330 && w < 470, "unexpected width {w}");
        assert!(h > 500 && h < 690, "unexpected height {h}");
        for (x, y) in [(2, 2), (w - 3, 2), (2, h - 3), (w - 3, h - 3)] {
            let pixel = warped.get_pixel(x, y);
            assert!(
                u16::from(pixel[0]) + u16::from(pixel[1]) + u16::from(pixel[2]) > 500,
                "corner ({x},{y}) kept background: {pixel:?}"
            );
        }
        // The mark was placed at 25%, 25% of the page and must stay there.
        let marked = warped
            .get_pixel((w as f32 * 0.25) as u32, (h as f32 * 0.25) as u32)
            .0;
        let mirrored = warped
            .get_pixel((w as f32 * 0.75) as u32, (h as f32 * 0.75) as u32)
            .0;
        assert!(marked.iter().map(|&v| u16::from(v)).sum::<u16>() < 250);
        assert!(mirrored.iter().map(|&v| u16::from(v)).sum::<u16>() > 500);
    }

    #[test]
    fn no_document_falls_back_to_plain_frame() {
        let flat = RgbImage::from_pixel(240, 160, Rgb([200, 210, 220]));
        assert!(detect_document(&flat).is_none());
        let gradient = RgbImage::from_fn(240, 160, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        assert!(detect_document(&gradient).is_none());

        let root = temp_dir("fallback");
        let input = root.join("flat.png");
        save_test_png(&flat, &input);
        let output = root.join("out.jpg");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image(&input, &output, ScanFilter::Color, &cancel).expect("process flat");
        let decoded = image::open(&output).expect("decode output");
        let (expected_w, expected_h, _) = output_size(240, 160, TARGET_DPI_COLOR);
        assert_eq!(
            (decoded.width(), decoded.height()),
            (expected_w, expected_h)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn color_filter_flattens_shadows_and_enhances() {
        let (w, h) = (180u32, 140u32);
        let mut image = RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                // Warm paper, half of it sitting in a soft shadow.
                let gain: f32 = if x >= w / 2 { 0.55 } else { 1.0 };
                let paper: [f32; 3] = [225.0 * gain, 210.0 * gain, 170.0 * gain];
                let color: [f32; 3] =
                    if (30..60).contains(&y) && ((20..70).contains(&x) || (90..140).contains(&x)) {
                        [28.0 * gain, 108.0 * gain, 168.0 * gain]
                    } else if (90..100).contains(&y) && (95..150).contains(&x) {
                        [40.0 * gain, 36.0 * gain, 32.0 * gain]
                    } else {
                        paper
                    };
                image.put_pixel(
                    x,
                    y,
                    Rgb([
                        color[0].round().clamp(0.0, 255.0) as u8,
                        color[1].round().clamp(0.0, 255.0) as u8,
                        color[2].round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let enhanced = enhance_color(image, &cancel).expect("enhance");
        for (x, y) in [(10, 10), (w - 20, 10), (10, h - 15), (w - 20, h - 15)] {
            let paper = enhanced.get_pixel(x, y).0;
            let spread = paper.iter().max().unwrap_or(&0) - paper.iter().min().unwrap_or(&0);
            assert!(
                paper.iter().all(|&v| v >= 240) && spread <= 8,
                "paper at ({x},{y}) not neutral white: {paper:?}"
            );
        }
        for (x, y) in [(25, 40), (w - 45, 40)] {
            let block = enhanced.get_pixel(x, y).0;
            assert!(
                block[2] > block[0].saturating_add(60) && block[2] > block[1],
                "blue block lost colour at ({x},{y}): {block:?}"
            );
        }
        for (x, y) in [(100, 95), (w - 40, 95)] {
            let ink = enhanced.get_pixel(x, y).0;
            assert!(
                ink.iter().all(|&v| v <= 45),
                "ink not deep at ({x},{y}): {ink:?}"
            );
        }
    }

    #[test]
    fn grayscale_filter_outputs_neutral_pixels() {
        let root = temp_dir("gray");
        let input = root.join("color.png");
        let image = RgbImage::from_fn(180, 140, |x, y| {
            Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 120])
        });
        save_test_png(&image, &input);
        let output = root.join("gray.png");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image(&input, &output, ScanFilter::Gray, &cancel).expect("gray scan");
        let bytes = fs::read(&output).expect("read gray png");
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(bytes[24], 8, "PNG must be 8-bit");
        assert_eq!(bytes[25], 0, "PNG must be grayscale, not RGB");
        assert_eq!(&bytes[37..41], b"pHYs");
        let expected = output_size(180, 140, TARGET_DPI_GRAY);
        let expected_ppm = ((f64::from(expected.2) / 0.0254).round() as u32).to_be_bytes();
        assert_eq!(&bytes[41..45], &expected_ppm, "pHYs X density");
        let decoded = image::load_from_memory(&bytes)
            .expect("decode gray")
            .to_rgb8();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (expected.0, expected.1)
        );
        for pixel in decoded.pixels() {
            assert_eq!(pixel[0], pixel[1]);
            assert_eq!(pixel[1], pixel[2]);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bw_filter_outputs_clean_black_and_white_with_resolution() {
        let root = temp_dir("bw");
        let input = root.join("text.png");
        let mut page = RgbImage::from_pixel(420, 560, Rgb([225, 220, 205]));
        // Dark "text" stripes.
        for row in 0..12 {
            let y0 = 90 + row * 32;
            for x in 60..360 {
                for y in y0..y0 + 6 {
                    page.put_pixel(x, y, Rgb([35, 30, 25]));
                }
            }
        }
        save_test_png(&page, &input);
        let output = root.join("bw.png");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image(&input, &output, ScanFilter::Bw, &cancel).expect("bw scan");
        let bytes = fs::read(&output).expect("read bw png");
        assert_eq!(&bytes[24..26], &[8, 0], "PNG must be 8-bit grayscale");
        assert_eq!(&bytes[33..37], &[0, 0, 0, 9]);
        assert_eq!(&bytes[37..41], b"pHYs");
        let expected = output_size(420, 560, TARGET_DPI_BW);
        let (expected_w, expected_h, expected_dpi) = expected;
        let expected_ppm = ((f64::from(expected_dpi) / 0.0254).round() as u32).to_be_bytes();
        assert_eq!(&bytes[41..45], &expected_ppm, "pHYs X density");
        assert_eq!(&bytes[45..49], &expected_ppm, "pHYs Y density");
        assert_eq!(bytes[49], 1, "pHYs unit must be metres");
        let decoded = image::load_from_memory(&bytes)
            .expect("decode bw")
            .to_luma8();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (expected_w, expected_h)
        );
        let mut black = 0usize;
        for &value in decoded.as_raw() {
            assert!(value == 0 || value == 255, "not bilevel: {value}");
            if value == 0 {
                black += 1;
            }
        }
        assert!(
            black > 100 && black < (expected_w as usize * expected_h as usize) / 2,
            "unexpected black count {black}"
        );
        let scale_x = f64::from(expected_w) / 420.0;
        let scale_y = f64::from(expected_h) / 560.0;
        let mapped = |x: u32, y: u32| -> (u32, u32) {
            let px = (((f64::from(x) + 0.5) * scale_x) as u32).min(expected_w - 1);
            let py = (((f64::from(y) + 0.5) * scale_y) as u32).min(expected_h - 1);
            (px, py)
        };
        let (text_x, text_y) = mapped(100, 92);
        let (paper_x, paper_y) = mapped(20, 20);
        let text_pixel = decoded.get_pixel(text_x, text_y).0[0];
        let paper_pixel = decoded.get_pixel(paper_x, paper_y).0[0];
        assert_eq!(text_pixel, 0);
        assert_eq!(paper_pixel, 255);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn output_size_upscales_small_captures_and_keeps_large_ones() {
        let target_200 = target_long_side(TARGET_DPI_COLOR);
        let target_300 = target_long_side(TARGET_DPI_GRAY);
        assert_eq!(target_200, 2339);
        assert_eq!(target_300, 3508);
        assert_eq!(
            output_size(600, 800, TARGET_DPI_COLOR),
            (1754, target_200, TARGET_DPI_COLOR)
        );
        assert_eq!(
            output_size(240, 160, TARGET_DPI_COLOR),
            (target_200, 1559, TARGET_DPI_COLOR)
        );
        assert_eq!(
            output_size(420, 560, TARGET_DPI_GRAY),
            (2631, target_300, TARGET_DPI_GRAY)
        );
        assert_eq!(output_size(2844, 3970, TARGET_DPI_GRAY), (2844, 3970, 340));
        assert_eq!(
            output_size(2480, target_300, TARGET_DPI_BW),
            (2480, target_300, TARGET_DPI_BW)
        );
        assert_eq!(output_size(0, 0, 300), (1, 1, 300));
    }

    #[test]
    fn scan_resolution_maps_long_side_to_a4_and_embeds_it() {
        assert_eq!(scan_dpi(1240, 1754), 150);
        assert_eq!(scan_dpi(2480, 3508), 300);
        assert_eq!(scan_dpi(620, 602), 53);
        assert_eq!(scan_dpi(1, 1), 1);
        assert_eq!(scan_dpi(9000, 12000), 600);

        let root = temp_dir("dpi");
        let page = synthetic_document_page(600, 800, tilted_quad(), None);
        let input = root.join("page.png");
        save_test_png(&page, &input);
        let output = root.join("color.jpg");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image(&input, &output, ScanFilter::Color, &cancel).expect("color scan");
        let bytes = fs::read(&output).expect("read color jpg");
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "missing JPEG SOI");
        assert_eq!(&bytes[6..11], b"JFIF\0", "missing JFIF header");
        assert_eq!(bytes[13], 1, "JFIF density unit must be DPI");
        let x_density = u16::from_be_bytes([bytes[14], bytes[15]]);
        let y_density = u16::from_be_bytes([bytes[16], bytes[17]]);
        assert_eq!(x_density, y_density, "non-square pixel density");
        let decoded = image::load_from_memory(&bytes).expect("decode color jpg");
        assert_eq!(
            decoded.width().max(decoded.height()),
            target_long_side(TARGET_DPI_COLOR),
            "small capture was not resampled to the A4 target long side",
        );
        assert_eq!(x_density, TARGET_DPI_COLOR);
        let _ = fs::remove_dir_all(&root);
    }

    fn shadowed_test_page(width: u32, height: u32) -> RgbImage {
        let mut image = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                // Warm paper with the right half sitting in a neutral shadow.
                let gain: f32 = if x * 100 >= width * 55 { 0.55 } else { 1.0 };
                let color: [f32; 3] = if y * 100 < height * 14 {
                    [28.0, 108.0, 168.0]
                } else if y * 100 > height * 25
                    && y * 100 < height * 75
                    && ((y / 10) % 3 == 0)
                    && x > width / 6
                    && x < width * 5 / 6
                {
                    [38.0, 34.0, 30.0]
                } else {
                    [236.0, 230.0, 218.0]
                };
                image.put_pixel(
                    x,
                    y,
                    Rgb([
                        (color[0] * gain).round().clamp(0.0, 255.0) as u8,
                        (color[1] * gain).round().clamp(0.0, 255.0) as u8,
                        (color[2] * gain).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        image
    }

    /// Renders a phone-photo scene: woody desk, warm-lit skewed paper with a
    /// coloured header and text-like lines, gradient light and a diagonal
    /// shadow. This is the case that used to lose the right side of the page.
    fn render_shadowed_photo(width: u32, height: u32, quad: [Point; 4]) -> RgbImage {
        let page_w = 500.0f32;
        let page_h = 707.0f32;
        let page_rect = [
            Point { x: 0.0, y: 0.0 },
            Point { x: page_w, y: 0.0 },
            Point {
                x: page_w,
                y: page_h,
            },
            Point { x: 0.0, y: page_h },
        ];
        let to_page = solve_homography(&quad, &page_rect).expect("photo homography");
        let mut photo = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let grain = (((x / 3) * 7 + y * 11) % 23) as i32 - 11;
                let mut rgb = [
                    128.0 + grain as f32,
                    88.0 + grain as f32,
                    58.0 + grain as f32,
                ];
                if point_in_quad((x as f32, y as f32), &quad) {
                    let px = f64::from(x);
                    let py = f64::from(y);
                    let denom = to_page[6] * px + to_page[7] * py + 1.0;
                    if denom.abs() > 1e-9 {
                        let u = ((to_page[0] * px + to_page[1] * py + to_page[2]) / denom) as f32;
                        let v = ((to_page[3] * px + to_page[4] * py + to_page[5]) / denom) as f32;
                        if (0.0..page_w).contains(&u) && (0.0..page_h).contains(&v) {
                            rgb = if v < page_h * 0.12 {
                                [28.0, 108.0, 168.0]
                            } else if v > page_h * 0.20
                                && v < page_h * 0.80
                                && ((v / 18.0) as i32 % 3 == 0)
                                && (u / 9.0) % 13.0 < 8.0
                                && u > 60.0
                                && u < 440.0
                            {
                                [38.0, 34.0, 30.0]
                            } else {
                                [236.0, 230.0, 218.0]
                            };
                        }
                    }
                }
                let nx = x as f32 / width as f32;
                let ny = y as f32 / height as f32;
                let light = (0.72 + 0.4 * (1.0 - nx) + 0.08 * (1.0 - ny)).min(1.08);
                let diagonal = nx * 0.8 + ny * 0.35;
                let shadow = if (0.68..0.88).contains(&diagonal) && ny > 0.12 {
                    0.72
                } else {
                    1.0
                };
                let gain = light * shadow;
                photo.put_pixel(
                    x,
                    y,
                    Rgb([
                        (rgb[0] * gain * 1.06).round().clamp(0.0, 255.0) as u8,
                        (rgb[1] * gain).round().clamp(0.0, 255.0) as u8,
                        (rgb[2] * gain * 0.86).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        photo
    }

    /// Renders a page larger than the camera frame (phone held too close):
    /// the frame cuts through the sheet, the neutral desk behind it has both
    /// lit and dark patches (keyboard keys), and the paper is much darker at
    /// the bottom than at the top. This is the shape that broke the old
    /// border-median luminance threshold.
    fn render_clipped_photo(width: u32, height: u32, quad: [Point; 4]) -> RgbImage {
        let page_w = 500.0f32;
        let page_h = 707.0f32;
        let page_rect = [
            Point { x: 0.0, y: 0.0 },
            Point { x: page_w, y: 0.0 },
            Point {
                x: page_w,
                y: page_h,
            },
            Point { x: 0.0, y: page_h },
        ];
        let to_page = solve_homography(&quad, &page_rect).expect("clipped homography");
        let mut photo = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let grain = (((x / 3) * 7 + y * 11) % 19) as i32 - 9;
                let key = ((x / 13) + (y / 9)) % 4 == 0;
                let desk_level = if key { 32.0 } else { 82.0 };
                let mut rgb = [
                    desk_level + grain as f32,
                    desk_level + grain as f32,
                    desk_level - 2.0 + grain as f32,
                ];
                if point_in_quad((x as f32, y as f32), &quad) {
                    let px = f64::from(x);
                    let py = f64::from(y);
                    let denom = to_page[6] * px + to_page[7] * py + 1.0;
                    if denom.abs() > 1e-9 {
                        let u = ((to_page[0] * px + to_page[1] * py + to_page[2]) / denom) as f32;
                        let v = ((to_page[3] * px + to_page[4] * py + to_page[5]) / denom) as f32;
                        if (0.0..page_w).contains(&u) && (0.0..page_h).contains(&v) {
                            let bottom_line = (page_h * 0.85..page_h * 0.87).contains(&v)
                                && (page_w * 0.15..page_w * 0.85).contains(&u);
                            let body_line = v > page_h * 0.16
                                && v < page_h * 0.80
                                && (v / 24.0) as i32 % 3 == 0
                                && (u / 9.0) % 15.0 < 9.0
                                && u > 50.0
                                && u < 450.0;
                            rgb = if (page_h * 0.10..page_h * 0.16).contains(&v)
                                && (page_w * 0.18..page_w * 0.82).contains(&u)
                            {
                                [30.0, 110.0, 175.0]
                            } else if bottom_line || body_line {
                                [42.0, 38.0, 34.0]
                            } else {
                                [238.0, 234.0, 222.0]
                            };
                        }
                    }
                }
                // Lighting falls off from the top to the bottom of the frame.
                let gain = 1.02 * (1.0 - 0.34 * (y as f32 / height as f32));
                photo.put_pixel(
                    x,
                    y,
                    Rgb([
                        (rgb[0] * gain).round().clamp(0.0, 255.0) as u8,
                        (rgb[1] * gain).round().clamp(0.0, 255.0) as u8,
                        (rgb[2] * gain).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        photo
    }

    #[test]
    fn detects_page_clipped_by_camera_frame() {
        // Sheet cut by the frame on every side except its top-right corner,
        // like a phone photo taken too close to the page.
        let quad = [
            Point { x: 32.0, y: -3.0 },
            Point { x: 453.0, y: 36.0 },
            Point { x: 498.0, y: 676.0 },
            Point { x: 7.0, y: 639.0 },
        ];
        let photo = render_clipped_photo(480, 640, quad);
        let small = image::imageops::resize(&photo, 405, 540, FilterType::Triangle);
        let model = border_model(&small).expect("border model");
        assert!(
            model.clipped_page,
            "fixture must exercise the clipped-page branch"
        );

        let cancel = Arc::new(AtomicBool::new(false));
        let detail = detect_document_detail(&photo).expect("clipped page detected");
        let warped = warp_perspective_masked(&photo, &detail, &cancel).expect("warp clipped");
        let (w, h) = warped.dimensions();
        assert!(w > 400 && w < 490, "unexpected width {w}");
        assert!(h > 590 && h < 675, "unexpected height {h}");

        // No desk may survive along the page border, and the white-painted
        // mask must not leave dark wedges inside it either.
        let band_x = (w / 20).max(2);
        let band_y = (h / 40).max(2);
        let check = |x: u32, y: u32| {
            let pixel = warped.get_pixel(x, y).0;
            let sum = u16::from(pixel[0]) + u16::from(pixel[1]) + u16::from(pixel[2]);
            assert!(
                sum > 270,
                "background left inside warped page at ({x},{y}): {pixel:?}"
            );
        };
        for y in 0..h {
            for x in (0..band_x).chain((w - band_x)..w) {
                check(x, y);
            }
        }
        for x in 0..w {
            for y in (0..band_y).chain((h - band_y)..h) {
                check(x, y);
            }
        }
        // Orientation and the bottom of the sheet survived the crop.
        let top = warped.get_pixel(w / 2, (h as f32 * 0.12) as u32).0;
        assert!(
            top[2] > top[0].saturating_add(40),
            "blue header missing near top: {top:?}"
        );
        let mut bottom_ink = false;
        for y in (h * 78 / 100)..(h * 92 / 100) {
            let bottom = warped.get_pixel(w / 2, y).0;
            let bottom_luma = (54 * u32::from(bottom[0])
                + 183 * u32::from(bottom[1])
                + 19 * u32::from(bottom[2]))
                >> 8;
            if bottom_luma < 120 {
                bottom_ink = true;
                break;
            }
        }
        assert!(bottom_ink, "bottom text line missing from warped page");
    }

    #[test]
    fn bw_filter_keeps_faint_strokes_and_removes_specks() {
        let root = temp_dir("bw-faint");
        let input = root.join("faint.png");
        let (w, h) = (420u32, 560u32);
        let mut page = RgbImage::from_pixel(w, h, Rgb([235, 232, 224]));
        // Bold dark text so Otsu locks onto solid ink.
        for row in 0..4 {
            let y0 = 70 + row * 40;
            for x in 60..360 {
                for y in y0..y0 + 8 {
                    page.put_pixel(x, y, Rgb([35, 30, 25]));
                }
            }
        }
        // Faint, thin strokes like faded or low-contrast print.
        for x in 60..360 {
            for y in 300..303 {
                page.put_pixel(x, y, Rgb([192, 188, 178]));
            }
        }
        // Sensor dust: tiny isolated groups on otherwise blank paper.
        page.put_pixel(30, 30, Rgb([40, 40, 40]));
        page.put_pixel(31, 30, Rgb([40, 40, 40]));
        page.put_pixel(32, 30, Rgb([40, 40, 40]));
        page.put_pixel(380, 520, Rgb([40, 40, 40]));
        save_test_png(&page, &input);
        let cancel = Arc::new(AtomicBool::new(false));
        let native = enhance_bw_with_lut(page.clone(), None, &cancel).expect("enhance faint page");
        assert_eq!(
            native.get_pixel(210, 301).0[0],
            0,
            "faint thin stroke was dropped"
        );
        assert_eq!(native.get_pixel(210, 74).0[0], 0, "bold stroke was dropped");
        for (x, y) in [(30, 30), (31, 30), (32, 30), (380, 520), (20, 20)] {
            assert_eq!(
                native.get_pixel(x, y).0[0],
                255,
                "paper/speck at ({x},{y}) not cleaned"
            );
        }
        let output = root.join("faint-bw.png");
        process_image(&input, &output, ScanFilter::Bw, &cancel).expect("bw scan");
        let bytes = fs::read(&output).expect("read bw");
        let decoded = image::load_from_memory(&bytes)
            .expect("decode bw")
            .to_luma8();
        let (expected_w, expected_h, _) = output_size(w, h, TARGET_DPI_BW);
        assert_eq!(decoded.dimensions(), (expected_w, expected_h));
        assert!(
            decoded.as_raw().iter().all(|&v| v == 0 || v == 255),
            "upscaled B&W output is not strictly bilevel"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn gray_page(width: u32, height: u32, paper: u8) -> GrayImage {
        GrayImage::from_raw(width, height, vec![paper; (width * height) as usize])
            .expect("gray page")
    }

    fn paint_gray_rect(image: &mut GrayImage, x0: u32, y0: u32, x1: u32, y1: u32, value: u8) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                image.put_pixel(x, y, image::Luma([value]));
            }
        }
    }

    #[test]
    fn binarize_cleans_faint_margin_marks_and_keeps_inline_ones() {
        let (w, h) = (520u32, 420u32);
        let mut page = gray_page(w, h, 250);
        // A dark narrow glyph with a faint equals sign right beside it.
        paint_gray_rect(&mut page, 90, 120, 99, 139, 20);
        paint_gray_rect(&mut page, 106, 126, 128, 128, 188);
        paint_gray_rect(&mut page, 106, 132, 128, 134, 188);
        // Two faded dashes of a ruled underline in an empty margin, plus a
        // lone faint dash far from them that must not be paired away.
        paint_gray_rect(&mut page, 40, 300, 79, 301, 188);
        paint_gray_rect(&mut page, 95, 300, 134, 301, 188);
        paint_gray_rect(&mut page, 220, 300, 259, 301, 188);
        // A faint stray dot in the margin, far from any dark ink.
        paint_gray_rect(&mut page, 399, 199, 401, 201, 200);
        // Sensor dust: small dark speck.
        paint_gray_rect(&mut page, 470, 40, 471, 41, 20);
        // Paper-edge sliver inside the border clean-up zone.
        paint_gray_rect(&mut page, 4, 200, 5, 229, 40);

        let cancel = Arc::new(AtomicBool::new(false));
        let bw = binarize(&page, &cancel).expect("binarize synthetic page");

        assert_eq!(bw.get_pixel(95, 130).0[0], 0, "solid glyph lost");
        // Faint equals bars beside the glyph stay.
        for (x, y) in [(117, 127), (110, 127), (117, 133), (126, 133)] {
            assert_eq!(
                bw.get_pixel(x, y).0[0],
                0,
                "inline faint bar lost at ({x},{y})"
            );
        }
        // Faded dashed rule removed; lone faint dash stays.
        for (x, y) in [(60, 300), (60, 301), (110, 300), (110, 301)] {
            assert_eq!(bw.get_pixel(x, y).0[0], 255, "faded dash kept at ({x},{y})");
        }
        for (x, y) in [(240, 300), (240, 301)] {
            assert_eq!(
                bw.get_pixel(x, y).0[0],
                0,
                "lone faint dash lost at ({x},{y})"
            );
        }
        // Faint stray dot, dust speck and border sliver removed.
        for (x, y) in [(400, 200), (470, 40), (471, 41), (4, 215), (5, 215)] {
            assert_eq!(bw.get_pixel(x, y).0[0], 255, "artefact kept at ({x},{y})");
        }
        for (x, y) in [(10, 10), (500, 400), (300, 100)] {
            assert_eq!(
                bw.get_pixel(x, y).0[0],
                255,
                "paper at ({x},{y}) turned black"
            );
        }
    }

    #[test]
    fn binarize_respects_cancellation() {
        let page = gray_page(64, 64, 250);
        let cancel = Arc::new(AtomicBool::new(true));
        let error = binarize(&page, &cancel).expect_err("cancelled binarize must fail");
        assert_eq!(error.code().as_str(), "CANCELLED");
    }

    #[test]
    fn detects_shadowed_skewed_photo_corners() {
        let quad = [
            Point { x: 60.0, y: 38.0 },
            Point { x: 326.0, y: 76.0 },
            Point { x: 300.0, y: 344.0 },
            Point { x: 32.0, y: 300.0 },
        ];
        let photo = render_shadowed_photo(360, 370, quad);
        let detected = detect_document(&photo).expect("shadowed page detected");
        for (index, (&actual, &expected)) in detected.iter().zip(quad.iter()).enumerate() {
            let error = distance(actual, expected);
            assert!(
                error < 9.0,
                "corner {index} off by {error}: got {actual:?}, expected {expected:?}"
            );
        }
        // The full corner quad must also validate on its own.
        assert!(point_in_quad(
            (
                (quad[0].x + quad[1].x + quad[2].x + quad[3].x) * 0.25,
                (quad[0].y + quad[1].y + quad[2].y + quad[3].y) * 0.25
            ),
            &detected
        ));
    }

    #[test]
    fn detects_diamond_rotated_page_and_keeps_page_orientation() {
        let quad = [
            Point { x: 182.0, y: 28.0 },
            Point { x: 348.0, y: 186.0 },
            Point { x: 174.0, y: 354.0 },
            Point { x: 24.0, y: 194.0 },
        ];
        let photo = render_shadowed_photo(372, 372, quad);
        let detected = detect_document(&photo).expect("rotated page detected");
        for (index, (&actual, &expected)) in detected.iter().zip(quad.iter()).enumerate() {
            let error = distance(actual, expected);
            assert!(
                error < 10.0,
                "corner {index} off by {error}: got {actual:?}, expected {expected:?}"
            );
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let warped = warp_perspective(&photo, detected, &cancel).expect("warp rotated");
        let (w, h) = warped.dimensions();
        assert!(w > 150 && w < 320, "unexpected width {w}");
        assert!(h > 170 && h < 350, "unexpected height {h}");
        // The blue header must end up at the top of the upright page, not on
        // a rotated side: corner order survived the diamond rotation.
        let top = warped.get_pixel(w / 2, h / 30).0;
        assert!(
            top[2] > top[0].saturating_add(40),
            "header not at top of upright page: {top:?}"
        );
        let mut bright = 0u32;
        let mut sampled = 0u32;
        for gy in 2..9 {
            for gx in 2..9 {
                let pixel = warped.get_pixel(w * gx / 10, h * gy / 10).0;
                sampled += 1;
                if pixel[0] > 150 && pixel[1] > 140 {
                    bright += 1;
                }
            }
        }
        assert!(
            bright * 2 > sampled,
            "upright page body is not mostly light paper: {bright}/{sampled}"
        );
    }

    #[test]
    fn gray_and_bw_filters_remove_shadow_bands() {
        let image = shadowed_test_page(240, 200);
        let cancel = Arc::new(AtomicBool::new(false));
        let gray = enhance_gray(image.clone(), &cancel).expect("gray enhancement");
        for (x, y) in [(60, 40), (180, 40), (60, 110), (180, 110)] {
            let value = gray.get_pixel(x, y).0[0];
            assert!(value >= 235, "paper at ({x},{y}) kept shadow: {value}");
        }
        for (x, y) in [(60, 62), (180, 62), (60, 122), (180, 122)] {
            let value = gray.get_pixel(x, y).0[0];
            assert!(value <= 85, "ink at ({x},{y}) washed out: {value}");
        }
        let bw = enhance_bw_with_lut(image, None, &cancel).expect("bw enhancement");
        for (x, y) in [(60, 40), (180, 40), (60, 110), (180, 110)] {
            assert_eq!(bw.get_pixel(x, y).0[0], 255, "paper at ({x},{y}) not white");
        }
        for (x, y) in [(60, 62), (180, 62), (60, 122), (180, 122)] {
            assert_eq!(bw.get_pixel(x, y).0[0], 0, "ink at ({x},{y}) not black");
        }
        for &value in bw.as_raw() {
            assert!(value == 0 || value == 255, "not bilevel: {value}");
        }
    }

    #[test]
    fn soft_gray_filter_whitens_paper_and_keeps_faint_strokes() {
        let (w, h) = (420u32, 560u32);
        let mut page = RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                // Warm paper with the right half sitting in a soft shadow.
                let gain: f32 = if x >= w / 2 { 0.72 } else { 1.0 };
                let paper = [236.0 * gain, 230.0 * gain, 218.0 * gain];
                let color = if (70..100).contains(&y) && (60..360).contains(&x) && (y / 10) % 2 == 0
                {
                    [36.0 * gain, 32.0 * gain, 28.0 * gain]
                } else if (300..303).contains(&y) && (60..360).contains(&x) {
                    [188.0 * gain, 184.0 * gain, 174.0 * gain]
                } else {
                    paper
                };
                page.put_pixel(
                    x,
                    y,
                    Rgb([
                        color[0].round().clamp(0.0, 255.0) as u8,
                        color[1].round().clamp(0.0, 255.0) as u8,
                        color[2].round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let gray = enhance_gray(page, &cancel).expect("soft gray");
        for (x, y) in [(10, 10), (w - 20, 10), (10, h - 15), (w - 20, h - 15)] {
            let value = gray.get_pixel(x, y).0[0];
            assert!(value >= 250, "paper at ({x},{y}) not clean white: {value}");
        }
        let ink = gray.get_pixel(210, 82).0[0];
        assert!(ink <= 60, "ink too light: {ink}");
        for x in [80, 210, 340] {
            let faint = gray.get_pixel(x, 301).0[0];
            assert!(
                (40..230).contains(&faint),
                "faint stroke at x={x} not kept as a soft gray tone: {faint}"
            );
        }
        let mids = gray
            .as_raw()
            .iter()
            .filter(|&&value| value > 0 && value < 255)
            .count();
        assert!(mids > 500, "soft gray output collapsed to bilevel: {mids}");
    }

    #[test]
    fn soft_gray_tone_respects_cancellation() {
        let page = gray_page(64, 64, 250);
        let cancel = Arc::new(AtomicBool::new(true));
        let error = soft_gray_tone(page, &cancel).expect_err("cancelled soft gray must fail");
        assert_eq!(error.code().as_str(), "CANCELLED");
    }

    #[test]
    fn vibrance_boosts_muted_colors_and_protects_paper_and_ink() {
        let mut image = RgbImage::from_pixel(60, 20, Rgb([250, 250, 250]));
        for y in 4..15 {
            for x in 4..24 {
                image.put_pixel(x, y, Rgb([140, 120, 170]));
            }
            for x in 30..56 {
                image.put_pixel(x, y, Rgb([40, 60, 240]));
            }
        }
        for y in 4..15 {
            for x in 25..29 {
                image.put_pixel(x, y, Rgb([24, 24, 24]));
            }
        }
        let muted_before = 170u8 - 120u8;
        let saturated_before = 240u8 - 40u8;
        let cancel = Arc::new(AtomicBool::new(false));
        boost_vibrance(&mut image, COLOR_VIBRANCE, &cancel).expect("vibrance");
        assert_eq!(image.get_pixel(1, 1).0, [250, 250, 250]);
        assert_eq!(image.get_pixel(26, 8).0, [24, 24, 24]);
        let muted = image.get_pixel(10, 8).0;
        let saturated = image.get_pixel(40, 8).0;
        let muted_after = u16::from(muted[2].max(muted[1]).max(muted[0]))
            - u16::from(muted[2].min(muted[1]).min(muted[0]));
        let saturated_after = u16::from(saturated[2].max(saturated[1]).max(saturated[0]))
            - u16::from(saturated[2].min(saturated[1]).min(saturated[0]));
        assert!(
            muted_after > u16::from(muted_before),
            "muted color was not lifted: {muted:?}"
        );
        assert!(
            saturated_after > u16::from(saturated_before),
            "saturated color lost vibrance: {saturated:?}"
        );
        let muted_gain = muted_after as f32 / f32::from(muted_before);
        let saturated_gain = saturated_after as f32 / f32::from(saturated_before);
        assert!(
            muted_gain > saturated_gain,
            "vibrance should favour muted colors: muted={muted_gain}, saturated={saturated_gain}"
        );
    }

    #[test]
    fn scan_filters_report_matching_file_extensions() {
        assert!(!ScanFilter::Off.is_on());
        assert!(ScanFilter::Color.is_on());
        assert!(ScanFilter::Gray.is_on());
        assert!(ScanFilter::Bw.is_on());
        assert_eq!(ScanFilter::Off.extension(), "jpg");
        assert_eq!(ScanFilter::Color.extension(), "jpg");
        assert_eq!(ScanFilter::Gray.extension(), "png");
        assert_eq!(ScanFilter::Bw.extension(), "png");
    }

    #[test]
    fn bad_and_missing_inputs_return_translatable_errors() {
        let root = temp_dir("errors");
        let missing = root.join("missing.png");
        let cancel = Arc::new(AtomicBool::new(false));
        let error = process_image(&missing, &root.join("o.jpg"), ScanFilter::Color, &cancel)
            .expect_err("missing must fail");
        assert_eq!(error.code().as_str(), "FILE_NOT_FOUND");

        let corrupt = root.join("corrupt.jpg");
        fs::write(&corrupt, b"not an image at all").expect("write corrupt");
        let error = process_image(&corrupt, &root.join("o.jpg"), ScanFilter::Color, &cancel)
            .expect_err("corrupt must fail");
        assert_eq!(error.code().as_str(), "INVALID_IMAGE");

        let output = root.join("o.jpg");
        let cancel = Arc::new(AtomicBool::new(true));
        let input = root.join("cancel.png");
        save_test_png(&RgbImage::from_pixel(64, 64, Rgb([255, 255, 255])), &input);
        let error = process_image(&input, &output, ScanFilter::Color, &cancel)
            .expect_err("cancelled must fail");
        assert_eq!(error.code().as_str(), "CANCELLED");
        assert!(!output.exists(), "cancelled run wrote output");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn arabic_paths_with_spaces_work_and_input_stays_unchanged() {
        let root = temp_dir("arabic");
        let folder = root.join("مجلد صور ممسوحة");
        fs::create_dir_all(&folder).expect("create arabic folder");
        let input = folder.join("صفحة ممسوحة ١.png");
        let quad = tilted_quad();
        let source = synthetic_document_page(600, 800, quad, None);
        save_test_png(&source, &input);
        let before = file_hash(&input).expect("hash input");
        let output = folder.join("نتيجة المسح.jpg");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image(&input, &output, ScanFilter::Color, &cancel).expect("process arabic path");
        let after = file_hash(&input).expect("hash input again");
        assert_eq!(before, after, "original image was modified");
        assert!(output.is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_is_small_decodable_jpeg_and_temp_folder_cleans_up() {
        let root = temp_dir("preview");
        let input = root.join("page.png");
        let source = synthetic_document_page(600, 800, tilted_quad(), None);
        save_test_png(&source, &input);
        let cancel = Arc::new(AtomicBool::new(false));
        let session = PreviewSession::open(&input, &cancel).expect("open preview session");
        let preview = session
            .render_result(ScanFilter::Bw, ScanEdits::default(), &cancel)
            .expect("preview");
        let decoded = image::load_from_memory(&preview.bytes).expect("decode preview");
        assert!(decoded.width() <= RESULT_PREVIEW_SIDE);
        assert!(decoded.height() <= RESULT_PREVIEW_SIDE);
        assert!(preview.bytes.len() > 500);

        let temp = TempImages::new(999).expect("temp images");
        let page = temp.path_for(0, "jpg");
        assert!(!page.is_file());
        fs::write(&page, b"x").expect("write temp page");
        let parent = page.parent().expect("temp parent").to_path_buf();
        assert!(parent.is_dir());
        drop(temp);
        assert!(!parent.exists(), "temp folder was not removed");
        let _ = fs::remove_dir_all(&root);
    }

    fn assert_close(actual: NormPoint, expected: NormPoint) {
        assert!(
            (actual.x - expected.x).abs() < 1e-4 && (actual.y - expected.y).abs() < 1e-4,
            "got {actual:?}, expected {expected:?}"
        );
    }

    fn assert_quad_close(actual: NormQuad, expected: [NormPoint; 4]) {
        for (a, e) in actual.corners.iter().zip(expected.iter()) {
            assert_close(*a, *e);
        }
    }

    #[test]
    fn scan_edits_sanitize_clamp_and_rotate_crop_with_pixels() {
        let quad = NormQuad {
            corners: [
                NormPoint { x: 0.1, y: 0.2 },
                NormPoint { x: 0.8, y: 0.15 },
                NormPoint { x: 0.9, y: 0.85 },
                NormPoint { x: 0.05, y: 0.9 },
            ],
        };
        let sanitized = ScanEdits {
            rotation: 7,
            crop: Some(quad),
            contrast: 250,
        }
        .sanitized();
        assert_eq!(sanitized.rotation, 3);
        assert_eq!(sanitized.contrast, 100);
        assert_eq!(sanitized.crop, Some(quad));
        assert!(!sanitized.is_neutral());
        assert_eq!(
            ScanEdits {
                rotation: 4,
                crop: None,
                contrast: -140
            }
            .sanitized(),
            ScanEdits {
                rotation: 0,
                crop: None,
                contrast: -100
            }
        );
        assert!(ScanEdits::new().is_neutral());

        let crossed = NormQuad {
            corners: [
                quad.corners[1],
                quad.corners[0],
                quad.corners[2],
                quad.corners[3],
            ],
        };
        assert_eq!(
            ScanEdits {
                rotation: 0,
                crop: Some(crossed),
                contrast: 0
            }
            .sanitized()
            .crop,
            None,
            "non-convex quad must be rejected"
        );

        let mut edits = ScanEdits {
            rotation: 0,
            crop: Some(quad),
            contrast: 0,
        };
        edits.rotate_cw();
        assert_eq!(edits.rotation, 1);
        let after_cw = edits.crop.expect("crop survives clockwise rotation");
        assert_quad_close(
            after_cw,
            [
                NormPoint { x: 0.1, y: 0.05 },
                NormPoint { x: 0.8, y: 0.1 },
                NormPoint { x: 0.85, y: 0.8 },
                NormPoint { x: 0.15, y: 0.9 },
            ],
        );
        edits.rotate_ccw();
        assert_eq!(edits.rotation, 0);
        assert_quad_close(edits.crop.expect("crop restored"), quad.corners);

        let mut full_turn = ScanEdits {
            rotation: 0,
            crop: Some(quad),
            contrast: 0,
        };
        for _ in 0..4 {
            full_turn.rotate_cw();
        }
        assert_eq!(full_turn.rotation, 0);
        assert_quad_close(full_turn.crop.expect("crop after full turn"), quad.corners);
    }

    #[test]
    fn move_corner_clamps_and_rejects_self_crossing_moves() {
        let mut quad = NormQuad {
            corners: [
                NormPoint { x: 0.2, y: 0.2 },
                NormPoint { x: 0.8, y: 0.2 },
                NormPoint { x: 0.8, y: 0.8 },
                NormPoint { x: 0.2, y: 0.8 },
            ],
        };
        assert!(move_corner(&mut quad, 0, 0.1, 0.15));
        assert_close(quad.corners[0], NormPoint { x: 0.1, y: 0.15 });

        let before = quad;
        assert!(!move_corner(&mut quad, 0, 0.9, 0.3));
        assert_eq!(quad, before, "invalid move must not change the quad");
        assert!(!move_corner(&mut quad, 4, 0.5, 0.5));
        assert!(!move_corner(&mut quad, 1, f32::NAN, 0.5));
        assert_eq!(quad, before);

        assert!(move_corner(&mut quad, 2, 1.4, 1.2));
        assert_close(quad.corners[2], NormPoint { x: 1.0, y: 1.0 });
    }

    #[test]
    fn contrast_lut_is_neutral_at_zero_and_monotonic_around_mid_gray() {
        assert!(contrast_lut(0).is_none());
        let up = contrast_lut(80).expect("positive contrast");
        let down = contrast_lut(-80).expect("negative contrast");
        assert_eq!(up[0], 0);
        assert_eq!(up[255], 255);
        assert!(up[60] < 60, "positive contrast must deepen shadows");
        assert!(up[195] > 195, "positive contrast must brighten lights");
        assert!(down[0] > 0);
        assert!(down[255] < 255);
        assert!(down[60] > 60);
        assert!(down[195] < 195);
        for lut in [up, down] {
            for i in 1..256 {
                assert!(lut[i] >= lut[i - 1], "LUT must stay monotonic");
            }
        }
        assert_eq!(contrast_lut(500), contrast_lut(100));
        assert_eq!(contrast_lut(-500), contrast_lut(-100));
    }

    fn soft_tones_page() -> RgbImage {
        let mut image = RgbImage::from_pixel(360, 480, Rgb([238, 234, 224]));
        for band in 0..6u32 {
            let level = 70 + band * 28;
            let value = level.min(235) as u8;
            let y0 = 50 + band * 60;
            for y in y0..(y0 + 24) {
                for x in 40..320 {
                    image.put_pixel(x, y, Rgb([value, value, value]));
                }
            }
        }
        image
    }

    #[test]
    fn process_with_edits_rotates_crops_and_ignores_edits_when_off() {
        let root = temp_dir("edits");
        let input = root.join("صفحة بشعة.png");
        let mut page = RgbImage::from_pixel(360, 480, Rgb([245, 245, 245]));
        for y in 40..440 {
            for x in 20..150 {
                page.put_pixel(x, y, Rgb([220, 30, 20]));
            }
            for x in 180..340 {
                page.put_pixel(x, y, Rgb([20, 40, 220]));
            }
        }
        save_test_png(&page, &input);
        let before = file_hash(&input).expect("hash input");
        let cancel = Arc::new(AtomicBool::new(false));

        let default_out = root.join("default.jpg");
        process_image(&input, &default_out, ScanFilter::Color, &cancel).expect("default scan");
        let default_decoded =
            image::load_from_memory(&fs::read(&default_out).expect("read default"))
                .expect("decode default");
        assert!(
            default_decoded.width() < default_decoded.height(),
            "portrait source must stay portrait"
        );

        let rotated_out = root.join("rotated.jpg");
        process_image_with_edits(
            &input,
            &rotated_out,
            ScanFilter::Color,
            ScanEdits {
                rotation: 1,
                crop: None,
                contrast: 0,
            },
            &cancel,
        )
        .expect("rotated scan");
        let rotated_decoded =
            image::load_from_memory(&fs::read(&rotated_out).expect("read rotated"))
                .expect("decode rotated");
        assert!(
            rotated_decoded.width() > rotated_decoded.height(),
            "one clockwise turn must swap width and height"
        );

        let right_half = NormQuad {
            corners: [
                NormPoint { x: 0.5, y: 0.0 },
                NormPoint { x: 1.0, y: 0.0 },
                NormPoint { x: 1.0, y: 1.0 },
                NormPoint { x: 0.5, y: 1.0 },
            ],
        };
        let cropped_out = root.join("cropped.jpg");
        process_image_with_edits(
            &input,
            &cropped_out,
            ScanFilter::Color,
            ScanEdits {
                rotation: 0,
                crop: Some(right_half),
                contrast: 0,
            },
            &cancel,
        )
        .expect("cropped scan");
        let cropped = image::load_from_memory(&fs::read(&cropped_out).expect("read cropped"))
            .expect("decode cropped")
            .to_rgb8();
        let ratio = cropped.width() as f32 / cropped.height() as f32;
        assert!(
            (ratio - 0.375).abs() < 0.05,
            "half-width crop of a 360x480 page should keep aspect 0.375, got {ratio}"
        );
        let mut red_sum = 0u64;
        let mut blue_sum = 0u64;
        for pixel in cropped.pixels().step_by(37) {
            red_sum += u64::from(pixel[0]);
            blue_sum += u64::from(pixel[2]);
        }
        assert!(
            blue_sum > red_sum * 2,
            "right half is blue; crop kept the wrong side ({blue_sum} vs {red_sum})"
        );

        let off_default = root.join("off-default.jpg");
        let off_edited = root.join("off-edited.jpg");
        process_image(&input, &off_default, ScanFilter::Off, &cancel).expect("off default");
        process_image_with_edits(
            &input,
            &off_edited,
            ScanFilter::Off,
            ScanEdits {
                rotation: 1,
                crop: Some(right_half),
                contrast: 90,
            },
            &cancel,
        )
        .expect("off edited");
        assert_eq!(
            fs::read(&off_default).expect("off default bytes"),
            fs::read(&off_edited).expect("off edited bytes"),
            "Off scan mode must ignore rotation, crop, and contrast"
        );

        assert_eq!(
            before,
            file_hash(&input).expect("hash input again"),
            "original file was modified"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn contrast_changes_color_and_gray_and_keeps_bw_bilevel() {
        let root = temp_dir("contrast");
        let input = root.join("tones.png");
        save_test_png(&soft_tones_page(), &input);
        let cancel = Arc::new(AtomicBool::new(false));
        let edits = |contrast: i16| ScanEdits {
            rotation: 0,
            crop: Some(NormQuad::full()),
            contrast,
        };

        for persistent in [ScanFilter::Color, ScanFilter::Gray] {
            let plain_out = root.join(format!("{persistent:?}-0.img"));
            let high_out = root.join(format!("{persistent:?}-80.img"));
            process_image_with_edits(&input, &plain_out, persistent, edits(0), &cancel)
                .expect("plain scan");
            process_image_with_edits(&input, &high_out, persistent, edits(80), &cancel)
                .expect("high contrast scan");
            assert_ne!(
                fs::read(&plain_out).expect("plain bytes"),
                fs::read(&high_out).expect("contrast bytes"),
                "{persistent:?} contrast must change the result"
            );
        }

        for contrast in [-70, 0, 90] {
            let bw_out = root.join(format!("bw-{contrast}.png"));
            process_image_with_edits(&input, &bw_out, ScanFilter::Bw, edits(contrast), &cancel)
                .expect("bw scan");
            let decoded = image::load_from_memory(&fs::read(&bw_out).expect("bw bytes"))
                .expect("decode bw")
                .to_luma8();
            assert!(
                decoded
                    .pixels()
                    .all(|pixel| pixel[0] == 0 || pixel[0] == 255),
                "B&W output must stay strictly bilevel at contrast {contrast}"
            );
        }

        let cancelled = Arc::new(AtomicBool::new(true));
        let err = process_image_with_edits(
            &input,
            &root.join("cancelled.png"),
            ScanFilter::Bw,
            edits(20),
            &cancelled,
        )
        .expect_err("cancelled scan must fail");
        assert_eq!(err.code().as_str(), "CANCELLED");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_session_serves_editor_result_and_thumbnail_fast() {
        let root = temp_dir("preview-session");
        let input = root.join("صورة مائلة.png");
        let quad = [
            Point { x: 40.0, y: 36.0 },
            Point { x: 330.0, y: 30.0 },
            Point { x: 345.0, y: 336.0 },
            Point { x: 28.0, y: 342.0 },
        ];
        let photo = render_shadowed_photo(372, 372, quad);
        save_test_png(&photo, &input);
        let cancel = Arc::new(AtomicBool::new(false));
        let session = PreviewSession::open(&input, &cancel).expect("open preview session");

        let frame = session.editor_frame(0, &cancel).expect("editor frame");
        assert!(frame.image.width.max(frame.image.height) <= EDITOR_PREVIEW_SIDE);
        assert!(
            frame.auto_quad.is_some(),
            "editor frame should expose the detected paper quad"
        );
        let rotated = session.editor_frame(1, &cancel).expect("rotated frame");
        assert_eq!(rotated.image.width, frame.image.height);
        assert_eq!(rotated.image.height, frame.image.width);

        let result = session
            .render_result(ScanFilter::Color, ScanEdits::new(), &cancel)
            .expect("result preview");
        let decoded = image::load_from_memory(&result.bytes).expect("decode result");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (result.width, result.height)
        );
        assert!(result.width.max(result.height) <= RESULT_PREVIEW_SIDE);

        let half = NormQuad {
            corners: [
                NormPoint { x: 0.0, y: 0.0 },
                NormPoint { x: 0.5, y: 0.0 },
                NormPoint { x: 0.5, y: 1.0 },
                NormPoint { x: 0.0, y: 1.0 },
            ],
        };
        let cropped = session
            .render_result(
                ScanFilter::Gray,
                ScanEdits {
                    rotation: 0,
                    crop: Some(half),
                    contrast: 30,
                },
                &cancel,
            )
            .expect("cropped preview");
        assert!(
            cropped.width * 10 < cropped.height * 7,
            "manual half crop should narrow the preview: {}x{}",
            cropped.width,
            cropped.height
        );

        let off_rotated = session
            .render_result(
                ScanFilter::Off,
                ScanEdits {
                    rotation: 1,
                    crop: Some(half),
                    contrast: 80,
                },
                &cancel,
            )
            .expect("off preview");
        let off_plain = session
            .render_result(ScanFilter::Off, ScanEdits::new(), &cancel)
            .expect("off plain preview");
        assert_eq!(off_rotated, off_plain, "Off preview must ignore edits");

        for filter in [
            ScanFilter::Off,
            ScanFilter::Color,
            ScanFilter::Gray,
            ScanFilter::Bw,
        ] {
            let thumb = session
                .render_thumbnail(filter, ScanEdits::new(), &cancel)
                .expect("thumbnail");
            assert!(thumb.width.max(thumb.height) <= THUMB_PREVIEW_SIDE);
            let decoded = image::load_from_memory(&thumb.bytes).expect("decode thumbnail");
            assert_eq!(
                (decoded.width(), decoded.height()),
                (thumb.width, thumb.height)
            );
        }

        let cancelled = Arc::new(AtomicBool::new(true));
        assert_eq!(
            session
                .render_result(ScanFilter::Color, ScanEdits::new(), &cancelled)
                .expect_err("cancelled preview")
                .code()
                .as_str(),
            "CANCELLED"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // -----------------------------------------------------------------------
    // Synthetic degraded phone-photo regressions
    // -----------------------------------------------------------------------

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum PageClass {
        Paper,
        Ink,
        Blue,
        Red,
    }

    /// Ground-truth page layout in normalized page coordinates: paper with a
    /// blue header band, a red stamp, a bold title and 14 lines of word-like
    /// ink blocks. Shared by the renderer and the metrics below.
    fn degraded_page_class(u: f32, v: f32) -> PageClass {
        if (0.075..=0.115).contains(&v) && (0.12..=0.88).contains(&u) {
            return PageClass::Blue;
        }
        if (0.20..=0.255).contains(&v) && (0.66..=0.80).contains(&u) {
            return PageClass::Red;
        }
        if (0.148..=0.164).contains(&v) && (0.30..=0.70).contains(&u) {
            return PageClass::Ink;
        }
        if (0.23..=0.86).contains(&v) {
            let row = ((v - 0.23) / 0.046).floor();
            let local = (v - 0.23) - row * 0.046;
            let row = row as i32;
            if (0..=13).contains(&row) && local <= 0.011 {
                let max_u = if row == 13 {
                    0.58
                } else if row % 4 == 3 {
                    0.78
                } else {
                    0.88
                };
                if (0.10..=max_u).contains(&u) {
                    let t = (u - 0.10) * 14.0 + row as f32 * 0.37;
                    if t - t.floor() < 0.82 {
                        return PageClass::Ink;
                    }
                }
            }
        }
        PageClass::Paper
    }

    /// Eroded interior masks of each page class on a fine page grid. A margin
    /// wide enough to skip blur and JPEG halos, applied to the whole grid so
    /// thin features like the 1.1%-tall text strokes cannot be jumped over.
    struct PageInterior {
        w: usize,
        h: usize,
        masks: [Vec<u8>; 4],
    }

    impl PageInterior {
        const W: usize = 720;
        const H: usize = 1000;

        fn shared() -> &'static Self {
            static CELL: std::sync::OnceLock<PageInterior> = std::sync::OnceLock::new();
            CELL.get_or_init(Self::build)
        }

        fn class_slot(class: PageClass) -> usize {
            match class {
                PageClass::Paper => 0,
                PageClass::Ink => 1,
                PageClass::Blue => 2,
                PageClass::Red => 3,
            }
        }

        fn build() -> Self {
            let (w, h) = (Self::W, Self::H);
            let mut grid = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    let u = (x as f32 + 0.5) / w as f32;
                    let v = (y as f32 + 0.5) / h as f32;
                    grid[y * w + x] = Self::class_slot(degraded_page_class(u, v)) as u8;
                }
            }
            // Erosion margins per class as (u cells, v cells): paper 0.020 x
            // 0.014, ink 0.007 x 0.003, blue/red 0.015 x 0.010.
            let margins = [(15usize, 14usize), (5, 3), (11, 10), (11, 10)];
            let masks = [0usize, 1, 2, 3].map(|slot| {
                let (mx, my) = margins[slot];
                let target = slot as u8;
                let mut horizontal = vec![0u8; w * h];
                for y in 0..h {
                    for x in mx..w.saturating_sub(mx) {
                        if (x - mx..=x + mx).all(|xx| grid[y * w + xx] == target) {
                            horizontal[y * w + x] = 1;
                        }
                    }
                }
                let mut mask = vec![0u8; w * h];
                for y in my..h.saturating_sub(my) {
                    for x in 0..w {
                        if horizontal[y * w + x] == 1
                            && (y - my..=y + my).all(|yy| horizontal[yy * w + x] == 1)
                        {
                            mask[y * w + x] = 1;
                        }
                    }
                }
                mask
            });
            Self { w, h, masks }
        }

        fn contains(&self, class: PageClass, u: f32, v: f32) -> bool {
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                return false;
            }
            let x = ((u * self.w as f32) as usize).min(self.w - 1);
            let y = ((v * self.h as f32) as usize).min(self.h - 1);
            self.masks[Self::class_slot(class)][y * self.w + x] != 0
        }
    }

    const DEGRADED_PAGE_W: f32 = 360.0;
    const DEGRADED_PAGE_H: f32 = 500.0;

    fn compose_homography(outer: &[f64; 8], inner: &[f64; 8]) -> [f64; 8] {
        let (a1, b1, c1, d1, e1, f1, g1, h1) = (
            inner[0], inner[1], inner[2], inner[3], inner[4], inner[5], inner[6], inner[7],
        );
        let (a2, b2, c2, d2, e2, f2, g2, h2) = (
            outer[0], outer[1], outer[2], outer[3], outer[4], outer[5], outer[6], outer[7],
        );
        [
            a2 * a1 + b2 * d1 + c2 * g1,
            a2 * b1 + b2 * e1 + c2 * h1,
            a2 * c1 + b2 * f1 + c2,
            d2 * a1 + e2 * d1 + f2 * g1,
            d2 * b1 + e2 * e1 + f2 * h1,
            d2 * c1 + e2 * f1 + f2,
            g2 * a1 + h2 * d1 + g1,
            g2 * b1 + h2 * e1 + h1,
        ]
    }

    /// Maps output pixels back to normalized page coordinates through the
    /// detection quad and the ground-truth photo→page homography. Detection
    /// insets its crop a few percent, so fixed normalized output positions
    /// would drift off the printed lines; following the geometry keeps the
    /// ground-truth metrics aligned with whatever crop the pipeline chose.
    struct PageSampler {
        to_page: [f64; 8],
        width: u32,
        height: u32,
    }

    impl PageSampler {
        fn new(detection: &Detection, width: u32, height: u32) -> Self {
            let w = width.saturating_sub(1) as f32;
            let h = height.saturating_sub(1) as f32;
            let output_rect = [
                Point { x: 0.0, y: 0.0 },
                Point { x: w, y: 0.0 },
                Point { x: w, y: h },
                Point { x: 0.0, y: h },
            ];
            let page_rect = [
                Point { x: 0.0, y: 0.0 },
                Point {
                    x: DEGRADED_PAGE_W,
                    y: 0.0,
                },
                Point {
                    x: DEGRADED_PAGE_W,
                    y: DEGRADED_PAGE_H,
                },
                Point {
                    x: 0.0,
                    y: DEGRADED_PAGE_H,
                },
            ];
            let to_photo =
                solve_homography(&output_rect, &detection.quad).expect("output to photo");
            let photo_to_page =
                solve_homography(&degraded_quad(), &page_rect).expect("photo to page");
            Self {
                to_page: compose_homography(&photo_to_page, &to_photo),
                width,
                height,
            }
        }

        fn page_coords(&self, x: u32, y: u32) -> Option<(f32, f32)> {
            let px = f64::from(x);
            let py = f64::from(y);
            let h = &self.to_page;
            let denom = h[6] * px + h[7] * py + 1.0;
            if denom.abs() < 1e-9 {
                return None;
            }
            let u = ((h[0] * px + h[1] * py + h[2]) / denom / f64::from(DEGRADED_PAGE_W)) as f32;
            let v = ((h[3] * px + h[4] * py + h[5]) / denom / f64::from(DEGRADED_PAGE_H)) as f32;
            Some((u, v))
        }

        /// Visits every `stride`-th output pixel whose footprint lies well
        /// inside `class` on the page, returning how many were visited.
        fn for_each_interior(
            &self,
            class: PageClass,
            stride: u32,
            mut visit: impl FnMut(u32, u32),
        ) -> usize {
            let interior = PageInterior::shared();
            let stride = stride.max(1);
            let mut count = 0usize;
            let mut y = 0;
            while y < self.height {
                let mut x = 0;
                while x < self.width {
                    if let Some((u, v)) = self.page_coords(x, y) {
                        if interior.contains(class, u, v) {
                            visit(x, y);
                            count += 1;
                        }
                    }
                    x += stride;
                }
                y += stride;
            }
            count
        }

        /// Visits every `stride`-th output pixel inside text line `row`'s cell
        /// (the full cell, so a clean line covers about 0.82 of its 1.1%
        /// stroke band, i.e. ~0.196 of the 4.6%-tall cell).
        fn for_each_line_cell(
            &self,
            row: u32,
            stride: u32,
            mut visit: impl FnMut(u32, u32),
        ) -> usize {
            let stride = stride.max(1);
            let top = 0.23 + row as f32 * 0.046;
            let max_u = if row == 13 {
                0.58
            } else if row % 4 == 3 {
                0.78
            } else {
                0.88
            };
            let v0 = top + 0.0055 - 0.023;
            let v1 = top + 0.0055 + 0.023;
            let mut count = 0usize;
            let mut y = 0;
            while y < self.height {
                let mut x = 0;
                while x < self.width {
                    if let Some((u, v)) = self.page_coords(x, y) {
                        if (0.10..=max_u).contains(&u) && (v0..=v1).contains(&v) {
                            visit(x, y);
                            count += 1;
                        }
                    }
                    x += stride;
                }
                y += stride;
            }
            count
        }
    }

    #[derive(Clone, Copy)]
    struct DegradeOptions {
        /// Per-channel light multiplier (a warm indoor cast raises red and lowers blue).
        cast: [f32; 3],
        /// Lighting lost across the frame from the bright corner to the dark one.
        light_drop: f32,
        /// Gain inside the diagonal cast-shadow band.
        shadow: f32,
        /// Additive sensor noise amplitude in 8-bit levels.
        noise: f32,
        /// Lens-defocus box blur radius in pixels (0 = sharp).
        blur_radius: u32,
        /// JPEG quality the photo is round-tripped through (None = lossless).
        jpeg_quality: Option<u8>,
        /// Override for paper colour (faded paper).
        paper: Option<[f32; 3]>,
        /// Override for ink colour (faded print).
        ink: Option<[f32; 3]>,
        /// Render an empty sheet (no header, stamp, or text).
        blank: bool,
        seed: u32,
    }

    impl Default for DegradeOptions {
        fn default() -> Self {
            Self {
                cast: [1.06, 1.0, 0.87],
                light_drop: 0.42,
                shadow: 0.74,
                noise: 6.0,
                blur_radius: 1,
                jpeg_quality: Some(72),
                paper: None,
                ink: None,
                blank: false,
                seed: 7,
            }
        }
    }

    fn degrade_noise(x: u32, y: u32, seed: u32) -> f32 {
        let mut h = x.wrapping_mul(0x2f35_6a1d)
            ^ y.wrapping_mul(0x9e37_79b1)
            ^ seed.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        (h & 0xFFFF) as f32 / 32767.5 - 1.0
    }

    fn box_blur_rgb(image: &RgbImage, radius: u32) -> RgbImage {
        let (width, height) = image.dimensions();
        let radius = radius as i64;
        let mut out = RgbImage::new(width, height);
        let span = 2 * radius + 1;
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 3];
                for dy in -radius..=radius {
                    let yy = (i64::from(y) + dy).clamp(0, i64::from(height) - 1) as u32;
                    for dx in -radius..=radius {
                        let xx = (i64::from(x) + dx).clamp(0, i64::from(width) - 1) as u32;
                        let pixel = image.get_pixel(xx, yy);
                        for channel in 0..3 {
                            sum[channel] += u32::from(pixel[channel]);
                        }
                    }
                }
                let count = (span * span) as u32;
                out.put_pixel(
                    x,
                    y,
                    Rgb([
                        (sum[0] / count) as u8,
                        (sum[1] / count) as u8,
                        (sum[2] / count) as u8,
                    ]),
                );
            }
        }
        out
    }

    fn jpeg_roundtrip(image: &RgbImage, quality: u8) -> RgbImage {
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
        encoder
            .encode(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgb8,
            )
            .expect("encode degraded jpeg");
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
            .expect("decode degraded jpeg")
            .to_rgb8()
    }

    /// Renders a phone photo of the ground-truth page: perspective quad on a
    /// wooden desk, falling light, a diagonal shadow band, optional defocus,
    /// warm cast, sensor noise, and a JPEG round trip.
    fn render_degraded_photo(
        width: u32,
        height: u32,
        quad: [Point; 4],
        options: DegradeOptions,
    ) -> RgbImage {
        let page_w = DEGRADED_PAGE_W;
        let page_h = DEGRADED_PAGE_H;
        let page_rect = [
            Point { x: 0.0, y: 0.0 },
            Point { x: page_w, y: 0.0 },
            Point {
                x: page_w,
                y: page_h,
            },
            Point { x: 0.0, y: page_h },
        ];
        let to_page = solve_homography(&quad, &page_rect).expect("degraded homography");
        let mut photo = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let nx = x as f32 / width as f32;
                let ny = y as f32 / height as f32;
                let grain = degrade_noise(x / 2, y / 2, options.seed ^ 0x51) * 10.0;
                let mut rgb = [128.0 + grain, 90.0 + grain * 0.8, 60.0 + grain * 0.6];
                if point_in_quad((x as f32, y as f32), &quad) {
                    let px = f64::from(x);
                    let py = f64::from(y);
                    let denom = to_page[6] * px + to_page[7] * py + 1.0;
                    if denom.abs() > 1e-9 {
                        let pu = (to_page[0] * px + to_page[1] * py + to_page[2]) / denom;
                        let pv = (to_page[3] * px + to_page[4] * py + to_page[5]) / denom;
                        if (0.0..f64::from(page_w)).contains(&pu)
                            && (0.0..f64::from(page_h)).contains(&pv)
                        {
                            let class = if options.blank {
                                PageClass::Paper
                            } else {
                                degraded_page_class(
                                    (pu / f64::from(page_w)) as f32,
                                    (pv / f64::from(page_h)) as f32,
                                )
                            };
                            rgb = match class {
                                PageClass::Paper => options.paper.unwrap_or([239.0, 233.0, 219.0]),
                                PageClass::Ink => options.ink.unwrap_or([44.0, 40.0, 36.0]),
                                PageClass::Blue => [26.0, 96.0, 172.0],
                                PageClass::Red => [188.0, 44.0, 38.0],
                            };
                        }
                    }
                }
                let light = 1.02 - options.light_drop * (0.7 * nx + 0.3 * ny);
                let diagonal = nx * 0.78 + ny * 0.42;
                let shadow = if (0.66..=0.84).contains(&diagonal) {
                    options.shadow
                } else {
                    1.0
                };
                let gain = light * shadow;
                photo.put_pixel(
                    x,
                    y,
                    Rgb([
                        (rgb[0] * gain * options.cast[0]).round().clamp(0.0, 255.0) as u8,
                        (rgb[1] * gain * options.cast[1]).round().clamp(0.0, 255.0) as u8,
                        (rgb[2] * gain * options.cast[2]).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        if options.blur_radius > 0 {
            photo = box_blur_rgb(&photo, options.blur_radius);
        }
        if options.noise > 0.0 {
            let noise = options.noise;
            for (x, y, pixel) in photo.enumerate_pixels_mut() {
                let luma = degrade_noise(x, y, options.seed) * noise;
                let tint = degrade_noise(x, y, options.seed ^ 0x9e37) * noise * 0.5;
                for channel in 0..3 {
                    let delta = if channel == 1 {
                        luma - tint
                    } else {
                        luma + tint
                    };
                    pixel[channel] = (f32::from(pixel[channel]) + delta)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
        match options.jpeg_quality {
            Some(quality) => jpeg_roundtrip(&photo, quality),
            None => photo,
        }
    }

    fn degraded_quad() -> [Point; 4] {
        [
            Point { x: 88.0, y: 58.0 },
            Point { x: 486.0, y: 88.0 },
            Point { x: 514.0, y: 690.0 },
            Point { x: 54.0, y: 716.0 },
        ]
    }

    const DEGRADED_PHOTO_W: u32 = 560;
    const DEGRADED_PHOTO_H: u32 = 760;

    fn assert_degraded_detection(photo: &RgbImage, quad: [Point; 4]) -> Detection {
        let detection = detect_document_detail(photo).expect("degraded photo must detect its page");
        let max_side = photo.width().max(photo.height()) as f32;
        for (index, (&actual, &expected)) in detection.quad.iter().zip(quad.iter()).enumerate() {
            let error = distance(actual, expected);
            assert!(
                error < 0.014 * max_side,
                "corner {index} off by {error:.1}px (limit {:.1}px): got {actual:?}, expected {expected:?}",
                0.014 * max_side
            );
        }
        detection
    }

    /// Dark-pixel fraction inside each text line's cell (14 rows). A clean
    /// line of word blocks fills about 0.82 * 0.011 / 0.046 ~= 0.196 of its
    /// cell; wiped text drops near zero and solid fill approaches 1.
    fn degraded_line_fractions(sampler: &PageSampler, dark: impl Fn(u32, u32) -> bool) -> Vec<f32> {
        let mut fractions = Vec::with_capacity(14);
        for row in 0..14u32 {
            let mut dark_count = 0u64;
            let total = sampler.for_each_line_cell(row, 2, |x, y| {
                if dark(x, y) {
                    dark_count += 1;
                }
            });
            fractions.push(dark_count as f32 / total.max(1) as f32);
        }
        fractions
    }

    /// Ground-truth dark fraction inside each text line's cell: printed ink
    /// plus the red stamp, which overlaps the first line's cell.
    fn degraded_expected_line_fractions() -> Vec<f32> {
        let mut out = Vec::with_capacity(14);
        for row in 0..14u32 {
            let top = 0.23 + row as f32 * 0.046;
            let max_u = if row == 13 {
                0.58
            } else if row % 4 == 3 {
                0.78
            } else {
                0.88
            };
            let v0 = top + 0.0055 - 0.023;
            let v1 = top + 0.0055 + 0.023;
            let (mut dark, mut total) = (0u32, 0u32);
            for vi in 0..200u32 {
                let v = v0 + (v1 - v0) * (vi as f32 + 0.5) / 200.0;
                for ui in 0..300u32 {
                    let u = 0.10 + (max_u - 0.10) * (ui as f32 + 0.5) / 300.0;
                    total += 1;
                    if matches!(degraded_page_class(u, v), PageClass::Ink | PageClass::Red) {
                        dark += 1;
                    }
                }
            }
            out.push(dark as f32 / total.max(1) as f32);
        }
        out
    }

    fn build_degraded_photo(options: DegradeOptions) -> (PathBuf, PathBuf, [Point; 4]) {
        let root = temp_dir("degraded");
        let input = root.join("صورة هاتف مائلة.jpg");
        let quad = degraded_quad();
        let photo = render_degraded_photo(DEGRADED_PHOTO_W, DEGRADED_PHOTO_H, quad, options);
        save_test_png(&photo, &input);
        (root, input, quad)
    }

    #[test]
    fn degraded_phone_photo_bw_keeps_every_line_and_clean_paper() {
        let (root, input, quad) = build_degraded_photo(DegradeOptions::default());
        let before = file_hash(&input).expect("hash degraded input");
        let photo = decode_upright(&input).expect("decode degraded photo");
        let detection = assert_degraded_detection(&photo, quad);

        let output = root.join("scan-bw.png");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image_with_edits(&input, &output, ScanFilter::Bw, ScanEdits::new(), &cancel)
            .expect("bw scan of degraded photo");
        let bytes = fs::read(&output).expect("read degraded bw");
        let decoded = image::load_from_memory(&bytes)
            .expect("decode degraded bw")
            .to_luma8();
        let (width, height) = decoded.dimensions();
        let (expected_w, expected_h, _) = output_size(700, 985, TARGET_DPI_BW);
        assert!(
            width.abs_diff(expected_w) < 140 && height == expected_h,
            "unexpected bw size {width}x{height} (expected about {expected_w}x{expected_h})"
        );
        assert!(
            decoded
                .pixels()
                .all(|pixel| pixel[0] == 0 || pixel[0] == 255),
            "degraded B&W output must stay strictly bilevel"
        );
        let sampler = PageSampler::new(&detection, width, height);

        let mut clean = 0usize;
        let paper_total = {
            let mut count = 0usize;
            sampler.for_each_interior(PageClass::Paper, 1, |x, y| {
                count += 1;
                if decoded.get_pixel(x, y).0[0] == 255 {
                    clean += 1;
                }
            });
            count
        };
        let purity = clean as f32 / paper_total.max(1) as f32;
        assert!(
            purity >= 0.99,
            "degraded paper not clean white: {clean}/{paper_total} pixels white ({:.2}%)",
            purity * 100.0
        );

        let fractions = degraded_line_fractions(&sampler, |x, y| decoded.get_pixel(x, y).0[0] == 0);
        let expected = degraded_expected_line_fractions();
        for (row, (&fraction, &want)) in fractions.iter().zip(expected.iter()).enumerate() {
            assert!(
                (fraction - want).abs() <= 0.09,
                "text line {row} dark fraction {fraction:.3}, expected {want:.3}; all: {fractions:?}"
            );
        }

        // The blue header band must still be a solid dark band.
        let mut header_dark = 0usize;
        let header_total = {
            let mut count = 0usize;
            sampler.for_each_interior(PageClass::Blue, 1, |x, y| {
                count += 1;
                if decoded.get_pixel(x, y).0[0] == 0 {
                    header_dark += 1;
                }
            });
            count
        };
        assert!(
            header_dark as f32 / header_total.max(1) as f32 >= 0.94,
            "header band lost in degraded B&W: {header_dark}/{header_total}"
        );

        assert_eq!(
            before,
            file_hash(&input).expect("hash again"),
            "original changed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn degraded_phone_photo_gray_whitens_paper_and_keeps_soft_tones() {
        let (root, input, quad) = build_degraded_photo(DegradeOptions::default());
        let before = file_hash(&input).expect("hash degraded input");
        let photo = decode_upright(&input).expect("decode degraded photo");
        let detection = assert_degraded_detection(&photo, quad);

        let output = root.join("scan-gray.png");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image_with_edits(&input, &output, ScanFilter::Gray, ScanEdits::new(), &cancel)
            .expect("gray scan of degraded photo");
        let decoded = image::load_from_memory(&fs::read(&output).expect("read degraded gray"))
            .expect("decode degraded gray")
            .to_luma8();
        let (width, height) = decoded.dimensions();
        let sampler = PageSampler::new(&detection, width, height);

        let mut paper_sum = 0u64;
        let mut paper_hist = [0u64; 256];
        let paper_total = sampler.for_each_interior(PageClass::Paper, 1, |x, y| {
            let value = decoded.get_pixel(x, y).0[0];
            paper_sum += u64::from(value);
            paper_hist[usize::from(value)] += 1;
        });
        let paper_mean = paper_sum as f64 / paper_total.max(1) as f64;
        let paper_low = hist_percentile(&paper_hist, 0.005);
        assert!(
            paper_mean >= 252.0 && paper_low >= 230,
            "degraded gray paper not white: mean={paper_mean:.1} p0.5={paper_low}"
        );

        let mut ink_sum = 0u64;
        let mut ink_hist = [0u64; 256];
        let ink_total = sampler.for_each_interior(PageClass::Ink, 1, |x, y| {
            let value = decoded.get_pixel(x, y).0[0];
            ink_sum += u64::from(value);
            ink_hist[usize::from(value)] += 1;
        });
        let ink_mean = ink_sum as f64 / ink_total.max(1) as f64;
        let ink_high = hist_percentile(&ink_hist, 0.995);
        assert!(
            ink_mean <= 90.0 && ink_high <= 170,
            "degraded gray ink washed out: mean={ink_mean:.1} p99.5={ink_high}"
        );

        let fractions =
            degraded_line_fractions(&sampler, |x, y| decoded.get_pixel(x, y).0[0] <= 150);
        let expected = degraded_expected_line_fractions();
        for (row, (&fraction, &want)) in fractions.iter().zip(expected.iter()).enumerate() {
            assert!(
                (fraction - want).abs() <= 0.10,
                "gray text line {row} dark fraction {fraction:.3}, expected {want:.3}; all: {fractions:?}"
            );
        }

        // Soft gray must keep antialiased intermediates, not collapse to bilevel.
        let mids = decoded
            .as_raw()
            .iter()
            .filter(|&&value| value > 0 && value < 255)
            .count();
        let total = decoded.as_raw().len();
        assert!(
            mids * 1000 >= total,
            "degraded soft gray lost its midtones: {mids}/{total}"
        );
        assert_eq!(
            before,
            file_hash(&input).expect("hash again"),
            "original changed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn degraded_phone_photo_color_removes_cast_and_keeps_colored_marks() {
        let (root, input, quad) = build_degraded_photo(DegradeOptions::default());
        let before = file_hash(&input).expect("hash degraded input");
        let photo = decode_upright(&input).expect("decode degraded photo");
        let detection = assert_degraded_detection(&photo, quad);

        let output = root.join("scan-color.jpg");
        let cancel = Arc::new(AtomicBool::new(false));
        process_image_with_edits(
            &input,
            &output,
            ScanFilter::Color,
            ScanEdits::new(),
            &cancel,
        )
        .expect("color scan of degraded photo");
        let decoded = image::load_from_memory(&fs::read(&output).expect("read degraded color"))
            .expect("decode degraded color")
            .to_rgb8();
        let (width, height) = decoded.dimensions();
        let sampler = PageSampler::new(&detection, width, height);

        let mut luma_sum = 0u64;
        let mut luma_sq = 0u64;
        let mut spread_sum = 0u64;
        let mut luma_hist = [0u64; 256];
        let paper_total = sampler.for_each_interior(PageClass::Paper, 1, |x, y| {
            let pixel = decoded.get_pixel(x, y);
            let luma = luma_u8(pixel);
            luma_sum += u64::from(luma);
            luma_sq += u64::from(luma) * u64::from(luma);
            luma_hist[usize::from(luma)] += 1;
            spread_sum += u64::from(
                pixel[0].max(pixel[1]).max(pixel[2]) - pixel[0].min(pixel[1]).min(pixel[2]),
            );
        });
        let count = paper_total.max(1) as f64;
        let paper_mean = luma_sum as f64 / count;
        let paper_var = (luma_sq as f64 / count - paper_mean * paper_mean).max(0.0);
        let paper_std = paper_var.sqrt();
        let paper_spread = spread_sum as f64 / count;
        let paper_low = hist_percentile(&luma_hist, 0.01);
        assert!(
            paper_mean >= 235.0 && paper_low >= 205,
            "degraded color paper too dark/unflat: mean={paper_mean:.1} p1={paper_low} std={paper_std:.1}"
        );
        assert!(
            paper_std <= 9.0,
            "shadow band survived color flattening: paper std={paper_std:.1}"
        );
        assert!(
            paper_spread <= 14.0,
            "warm cast survived white balance: paper channel spread={paper_spread:.1}"
        );

        let channel_means = |class: PageClass| -> [f64; 3] {
            let mut sums = [0u64; 3];
            let total = sampler.for_each_interior(class, 1, |x, y| {
                let pixel = decoded.get_pixel(x, y);
                for channel in 0..3 {
                    sums[channel] += u64::from(pixel[channel]);
                }
            });
            let n = total.max(1) as f64;
            [sums[0] as f64 / n, sums[1] as f64 / n, sums[2] as f64 / n]
        };
        let blue = channel_means(PageClass::Blue);
        assert!(
            blue[2] - blue[0] >= 50.0 && blue[2] > blue[1],
            "blue header lost its colour: {blue:?}"
        );
        let red = channel_means(PageClass::Red);
        assert!(
            red[0] - red[2] >= 55.0 && red[0] > red[1],
            "red stamp lost its colour: {red:?}"
        );
        let ink = channel_means(PageClass::Ink);
        let ink_luma = 0.2126 * ink[0] + 0.7152 * ink[1] + 0.0722 * ink[2];
        assert!(
            ink_luma <= 120.0,
            "degraded color ink too light: {ink:?} luma={ink_luma:.1}"
        );
        assert_eq!(
            before,
            file_hash(&input).expect("hash again"),
            "original changed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn faded_low_contrast_print_is_recovered_in_gray_and_bw() {
        let options = DegradeOptions {
            cast: [1.03, 1.0, 0.93],
            light_drop: 0.16,
            shadow: 0.86,
            noise: 3.0,
            blur_radius: 0,
            jpeg_quality: Some(80),
            paper: Some([206.0, 201.0, 190.0]),
            ink: Some([150.0, 146.0, 138.0]),
            ..DegradeOptions::default()
        };
        let (root, input, quad) = build_degraded_photo(options);
        let before = file_hash(&input).expect("hash degraded input");
        let photo = decode_upright(&input).expect("decode faded photo");
        let detection = assert_degraded_detection(&photo, quad);
        let cancel = Arc::new(AtomicBool::new(false));

        let gray_out = root.join("faded-gray.png");
        process_image_with_edits(
            &input,
            &gray_out,
            ScanFilter::Gray,
            ScanEdits::new(),
            &cancel,
        )
        .expect("gray scan of faded page");
        let gray = image::load_from_memory(&fs::read(&gray_out).expect("read faded gray"))
            .expect("decode faded gray")
            .to_luma8();
        let (gw, gh) = gray.dimensions();
        let gray_sampler = PageSampler::new(&detection, gw, gh);
        let gray_mean = |class: PageClass| -> f64 {
            let mut sum = 0u64;
            let total = gray_sampler.for_each_interior(class, 1, |x, y| {
                sum += u64::from(gray.get_pixel(x, y).0[0]);
            });
            sum as f64 / total.max(1) as f64
        };
        let paper_mean = gray_mean(PageClass::Paper);
        let ink_mean = gray_mean(PageClass::Ink);
        // Raw paper/ink differ by ~55 levels; scanner tone must widen that.
        assert!(
            paper_mean >= 235.0 && ink_mean <= 165.0 && paper_mean - ink_mean >= 95.0,
            "faded gray contrast not recovered: paper={paper_mean:.1} ink={ink_mean:.1}"
        );
        let gray_lines =
            degraded_line_fractions(&gray_sampler, |x, y| gray.get_pixel(x, y).0[0] <= 185);
        let expected = degraded_expected_line_fractions();
        for (row, (&fraction, &want)) in gray_lines.iter().zip(expected.iter()).enumerate() {
            assert!(
                (fraction - want).abs() <= 0.10,
                "faded gray line {row} dark fraction {fraction:.3}, expected {want:.3}; all: {gray_lines:?}"
            );
        }

        let bw_out = root.join("faded-bw.png");
        process_image_with_edits(&input, &bw_out, ScanFilter::Bw, ScanEdits::new(), &cancel)
            .expect("bw scan of faded page");
        let bw = image::load_from_memory(&fs::read(&bw_out).expect("read faded bw"))
            .expect("decode faded bw")
            .to_luma8();
        let (bw_w, bw_h) = bw.dimensions();
        assert!(
            bw.pixels().all(|pixel| pixel[0] == 0 || pixel[0] == 255),
            "faded B&W must stay bilevel"
        );
        let bw_sampler = PageSampler::new(&detection, bw_w, bw_h);
        let mut white = 0usize;
        let mut bw_paper_total = 0usize;
        bw_sampler.for_each_interior(PageClass::Paper, 1, |x, y| {
            bw_paper_total += 1;
            if bw.get_pixel(x, y).0[0] == 255 {
                white += 1;
            }
        });
        assert!(
            white as f32 / bw_paper_total.max(1) as f32 >= 0.99,
            "faded page background not white: {white}/{bw_paper_total}"
        );
        let bw_lines = degraded_line_fractions(&bw_sampler, |x, y| bw.get_pixel(x, y).0[0] == 0);
        for (row, (&fraction, &want)) in bw_lines.iter().zip(expected.iter()).enumerate() {
            assert!(
                (fraction - want).abs() <= 0.09,
                "faded bw line {row} dark fraction {fraction:.3}, expected {want:.3}; all: {bw_lines:?}"
            );
        }
        assert_eq!(
            before,
            file_hash(&input).expect("hash again"),
            "original changed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn blank_noisy_low_quality_page_stays_white_in_bw_and_gray() {
        let options = DegradeOptions {
            noise: 9.0,
            jpeg_quality: Some(52),
            light_drop: 0.45,
            shadow: 0.70,
            blank: true,
            ..DegradeOptions::default()
        };
        let (root, input, quad) = build_degraded_photo(options);
        let before = file_hash(&input).expect("hash degraded input");
        let photo = decode_upright(&input).expect("decode blank photo");
        let detection = assert_degraded_detection(&photo, quad);
        let cancel = Arc::new(AtomicBool::new(false));
        let output = root.join("blank-bw.png");
        process_image_with_edits(&input, &output, ScanFilter::Bw, ScanEdits::new(), &cancel)
            .expect("bw scan of blank noisy page");
        let decoded = image::load_from_memory(&fs::read(&output).expect("read blank bw"))
            .expect("decode blank bw")
            .to_luma8();
        let (width, height) = decoded.dimensions();
        let total = u64::from(width) * u64::from(height);
        let black = decoded.as_raw().iter().filter(|&&value| value == 0).count() as u64;
        assert!(
            black * 1000 <= total,
            "noise on a blank page turned into ink: {black}/{total} black"
        );
        let sampler = PageSampler::new(&detection, width, height);
        let mut white = 0usize;
        let mut paper_total = 0usize;
        sampler.for_each_interior(PageClass::Paper, 1, |x, y| {
            paper_total += 1;
            if decoded.get_pixel(x, y).0[0] == 255 {
                white += 1;
            }
        });
        assert_eq!(
            white, paper_total,
            "blank page paper must be pure white: {white}/{paper_total}"
        );

        let gray_out = root.join("blank-gray.png");
        process_image_with_edits(
            &input,
            &gray_out,
            ScanFilter::Gray,
            ScanEdits::new(),
            &cancel,
        )
        .expect("gray scan of blank noisy page");
        let gray = image::load_from_memory(&fs::read(&gray_out).expect("read blank gray"))
            .expect("decode blank gray")
            .to_luma8();
        let gray_noise = gray.as_raw().iter().filter(|&&value| value < 250).count();
        assert_eq!(gray_noise, 0, "noise on a blank page survived gray cleanup");
        assert_eq!(
            before,
            file_hash(&input).expect("hash again"),
            "original changed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // -----------------------------------------------------------------------
    // Local corpus evaluation (manual; not part of the default test run)
    // -----------------------------------------------------------------------

    fn hist_percentile(hist: &[u64; 256], fraction: f64) -> u8 {
        let total: u64 = hist.iter().sum();
        if total == 0 {
            return 0;
        }
        let target = ((total as f64) * fraction.clamp(0.0, 1.0)).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (level, &count) in hist.iter().enumerate() {
            seen += count;
            if seen >= target {
                return level as u8;
            }
        }
        255
    }

    fn rgb_luma_hist(image: &RgbImage) -> [u64; 256] {
        let mut hist = [0u64; 256];
        for pixel in image.pixels() {
            hist[usize::from(luma_u8(pixel))] += 1;
        }
        hist
    }

    fn pct(part: u64, total: u64) -> f64 {
        if total == 0 {
            0.0
        } else {
            100.0 * part as f64 / total as f64
        }
    }

    /// Manual evaluation over real local photos. Point `SCAN_CORPUS_DIR` at a
    /// folder of images and run:
    /// `cargo test corpus_eval_local -- --ignored --nocapture`.
    /// Outputs and `report.txt` go to `SCAN_CORPUS_OUT` (default:
    /// `<temp>/freya-scan-corpus-out`). Real photos stay out of the repo, so
    /// the default test run skips this.
    #[test]
    #[ignore = "manual corpus evaluation; set SCAN_CORPUS_DIR to a folder of local photos"]
    fn corpus_eval_local() {
        let Ok(dir) = std::env::var("SCAN_CORPUS_DIR") else {
            println!("SCAN_CORPUS_DIR is not set; nothing to evaluate");
            return;
        };
        let out_root = std::env::var("SCAN_CORPUS_OUT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("freya-scan-corpus-out"));
        fs::create_dir_all(&out_root).expect("create corpus output folder");
        let mut inputs: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("read corpus folder")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| {
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff"
                            )
                        })
            })
            .collect();
        inputs.sort();
        assert!(!inputs.is_empty(), "no supported images in {dir}");
        let cancel = Arc::new(AtomicBool::new(false));
        let mut report = String::new();
        let mut push = |text: String| {
            println!("{text}");
            report.push_str(&text);
            report.push('\n');
        };

        for input in &inputs {
            let name = input
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("image");
            let stem = input
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("image");
            let work = decode_upright(input).expect("decode corpus image");
            push(format!("== {name} ({}x{})", work.width(), work.height()));
            match detect_document_detail(&work) {
                Some(detection) => {
                    let width = detection.image_w.max(1) as f32;
                    let height = detection.image_h.max(1) as f32;
                    let corners: Vec<String> = detection
                        .quad
                        .iter()
                        .map(|point| format!("({:.3},{:.3})", point.x / width, point.y / height))
                        .collect();
                    push(format!("   detected: {}", corners.join(" ")));
                }
                None => push("   detected: none (full-frame fallback)".to_owned()),
            }
            let before = file_hash(input).expect("hash corpus original");
            for filter in [ScanFilter::Color, ScanFilter::Gray, ScanFilter::Bw] {
                let label = match filter {
                    ScanFilter::Color => "color",
                    ScanFilter::Gray => "gray",
                    _ => "bw",
                };
                let output = out_root.join(format!("{stem}-{label}.{}", filter.extension()));
                let started = std::time::Instant::now();
                process_image_with_edits(input, &output, filter, ScanEdits::new(), &cancel)
                    .expect("scan corpus image");
                let elapsed = started.elapsed().as_secs_f32();
                let bytes = fs::read(&output).expect("read corpus output");
                match filter {
                    ScanFilter::Bw => {
                        let decoded = image::load_from_memory(&bytes)
                            .expect("decode bw corpus output")
                            .to_luma8();
                        let (width, height) = decoded.dimensions();
                        let total = u64::from(width) * u64::from(height);
                        let mut black = 0u64;
                        let mut non_bilevel = 0u64;
                        for &value in decoded.as_raw() {
                            if value == 0 {
                                black += 1;
                            } else if value != 255 {
                                non_bilevel += 1;
                            }
                        }
                        let block = 16u32;
                        let mut blocks = 0u64;
                        let mut white_blocks = 0u64;
                        let mut y = 0u32;
                        while y < height {
                            let mut x = 0u32;
                            while x < width {
                                blocks += 1;
                                let mut ink = 0u64;
                                for by in y..(y + block).min(height) {
                                    for bx in x..(x + block).min(width) {
                                        if decoded.get_pixel(bx, by).0[0] == 0 {
                                            ink += 1;
                                        }
                                    }
                                }
                                if ink == 0 {
                                    white_blocks += 1;
                                }
                                x += block;
                            }
                            y += block;
                        }
                        push(format!(
                            "   bw    {width}x{height} {elapsed:.1}s ink={:.2}% white_blocks={:.1}% non_bilevel={non_bilevel}",
                            pct(black, total),
                            pct(white_blocks, blocks),
                        ));
                        assert_eq!(non_bilevel, 0, "{name}: B&W output must stay bilevel");
                    }
                    ScanFilter::Gray => {
                        let decoded = image::load_from_memory(&bytes)
                            .expect("decode gray corpus output")
                            .to_luma8();
                        let (width, height) = decoded.dimensions();
                        let total = u64::from(width) * u64::from(height);
                        let mut hist = [0u64; 256];
                        for &value in decoded.as_raw() {
                            hist[usize::from(value)] += 1;
                        }
                        let paper: u64 = hist[245..].iter().sum();
                        let ink: u64 = hist[..60].iter().sum();
                        let mids: u64 = hist[60..245].iter().sum();
                        push(format!(
                            "   gray  {width}x{height} {elapsed:.1}s p1={} p50={} p95={} paper={:.1}% ink={:.1}% mids={:.1}%",
                            hist_percentile(&hist, 0.01),
                            hist_percentile(&hist, 0.50),
                            hist_percentile(&hist, 0.95),
                            pct(paper, total),
                            pct(ink, total),
                            pct(mids, total),
                        ));
                    }
                    _ => {
                        let decoded = image::load_from_memory(&bytes)
                            .expect("decode color corpus output")
                            .to_rgb8();
                        let (width, height) = decoded.dimensions();
                        let hist = rgb_luma_hist(&decoded);
                        let mut bright = 0u64;
                        let mut spread_sum = 0u64;
                        let mut colored = 0u64;
                        for pixel in decoded.pixels() {
                            let high = u16::from(pixel[0].max(pixel[1]).max(pixel[2]));
                            let low = u16::from(pixel[0].min(pixel[1]).min(pixel[2]));
                            let spread = high - low;
                            if luma_u8(pixel) >= 200 {
                                bright += 1;
                                spread_sum += u64::from(spread);
                            }
                            if spread >= 40 {
                                colored += 1;
                            }
                        }
                        let total = u64::from(width) * u64::from(height);
                        let paper_spread = if bright == 0 {
                            0.0
                        } else {
                            spread_sum as f64 / bright as f64
                        };
                        push(format!(
                            "   color {width}x{height} {elapsed:.1}s p5={} p50={} p95={} bright={:.1}% bright_spread={paper_spread:.1} colored={:.1}%",
                            hist_percentile(&hist, 0.05),
                            hist_percentile(&hist, 0.50),
                            hist_percentile(&hist, 0.95),
                            pct(bright, total),
                            pct(colored, total),
                        ));
                    }
                }
            }
            assert_eq!(
                before,
                file_hash(input).expect("hash corpus original again"),
                "{name}: original file was modified"
            );
        }
        fs::write(out_root.join("report.txt"), &report).expect("write corpus report");
        println!("report: {}", out_root.join("report.txt").display());
    }
}

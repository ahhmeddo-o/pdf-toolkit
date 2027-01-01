//! Convert images into a single PDF with one page per image.

use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::{DynamicImage, ImageFormat, ImageReader};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use crate::engine::{
    allocate_object_id, ensure_output_not_input, finalize_document, save_document, TaskState,
};
use crate::error::PdfError;
use crate::image_meta::{self, ImageFormatKind, JpegColor, JpegMeta};
use crate::ProgressCallback;

const POINTS_PER_INCH: f64 = 72.0;
const POINTS_PER_MM: f64 = POINTS_PER_INCH / 25.4;
const A4_WIDTH_PT: f64 = 210.0 * POINTS_PER_MM;
const A4_HEIGHT_PT: f64 = 297.0 * POINTS_PER_MM;
const LETTER_WIDTH_PT: f64 = 612.0;
const LETTER_HEIGHT_PT: f64 = 792.0;

/// Target page dimensions for each output page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageSize {
    /// A4 (210 x 297 mm).
    A4,
    /// US Letter (8.5 x 11 in).
    Letter,
    /// Page sized to the image's physical dimensions from its DPI metadata,
    /// plus the configured margin on every side.
    FitImage,
}

/// Page orientation constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Pick per image: fixed-size pages follow the image's pixel orientation;
    /// `FitImage` pages keep the image's physical orientation.
    Auto,
    /// Force width <= height.
    Portrait,
    /// Force width >= height.
    Landscape,
}

/// How an image is placed inside the page's content area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    /// Scale to fit completely inside the content area, centered (no cropping).
    Fit,
    /// Scale to cover the whole content area, centered, cropping the overflow.
    Fill,
}

/// Options for [`images_to_pdf`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImageOptions {
    pub page_size: PageSize,
    pub orientation: Orientation,
    /// Page margin in millimetres on every side (finite, non-negative).
    pub margin_mm: f32,
    /// Ignored when `page_size` is [`PageSize::FitImage`], which always fits
    /// the image without cropping.
    pub fit_mode: FitMode,
}

impl Default for ImageOptions {
    fn default() -> Self {
        Self {
            page_size: PageSize::A4,
            orientation: Orientation::Auto,
            margin_mm: 0.0,
            fit_mode: FitMode::Fit,
        }
    }
}

/// Converts `inputs` into a new PDF at `output`, one page per image in the
/// given order.
///
/// JPEG files are embedded as `/DCTDecode` streams with their original bytes
/// untouched (EXIF orientation is applied through the content stream). PNG,
/// WebP, BMP, and TIFF are decoded, converted to 8-bit gray or RGB, and
/// compressed with `/FlateDecode`; transparency is flattened onto white.
///
/// Progress is reported as `(current, total)` in image order. Cancellation or
/// any error leaves `output` untouched and writes no temporary files.
pub fn images_to_pdf(
    inputs: Vec<PathBuf>,
    options: ImageOptions,
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    validate_options(&options)?;
    if inputs.is_empty() {
        return Err(PdfError::InvalidInput {
            reason: "no input images",
        });
    }
    let input_paths: Vec<&Path> = inputs.iter().map(PathBuf::as_path).collect();
    ensure_output_not_input(&input_paths, output)?;
    let total = u32::try_from(inputs.len()).map_err(|_| PdfError::InvalidInput {
        reason: "too many input images",
    })?;

    let mut task = TaskState::start(progress, cancel, total)?;
    let mut document = Document::with_version("1.4");
    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(inputs.len());

    for input in &inputs {
        task.check()?;
        let page_id = append_image_page(&mut document, input, &options)?;
        page_ids.push(page_id);
        task.step()?;
    }

    task.check()?;
    finalize_document(&mut document, &page_ids, None)?;
    task.check()?;
    save_document(&mut document, output)?;
    Ok(())
}

fn validate_options(options: &ImageOptions) -> Result<(), PdfError> {
    let margin = f64::from(options.margin_mm);
    if !margin.is_finite() || margin < 0.0 {
        return Err(PdfError::InvalidInput {
            reason: "margin_mm must be a finite, non-negative number",
        });
    }
    Ok(())
}

/// Image stream plus the layout inputs derived from its metadata.
struct PreparedImage {
    dict: Dictionary,
    content: Vec<u8>,
    display_px: (u32, u32),
    display_dpi: (f64, f64),
    /// EXIF orientation still to apply to the unit square (identity for
    /// already-rotated decoded pixels).
    orientation: u8,
}

/// Page geometry and drawing rectangle in PDF points.
struct PagePlan {
    page_width: f64,
    page_height: f64,
    clip: Option<(f64, f64, f64, f64)>,
    destination: (f64, f64, f64, f64),
    orientation: u8,
}

fn append_image_page(
    document: &mut Document,
    path: &Path,
    options: &ImageOptions,
) -> Result<ObjectId, PdfError> {
    let bytes = read_input(path)?;
    let format = classify(path, &bytes)?;
    let prepared = match format {
        ImageFormatKind::Jpeg => prepare_jpeg(path, bytes)?,
        other => prepare_decoded(path, other, &bytes)?,
    };
    let plan = layout_page(
        options,
        prepared.display_px,
        prepared.display_dpi,
        prepared.orientation,
    )?;
    let content = build_content_stream(&plan);

    let image_id = allocate_object_id(document)?;
    let mut image_stream = Stream::new(prepared.dict, prepared.content);
    image_stream.allows_compression = false;
    document
        .objects
        .insert(image_id, Object::Stream(image_stream));

    let content_id = allocate_object_id(document)?;
    let content_stream = Stream::new(Dictionary::new(), content.into_bytes());
    document
        .objects
        .insert(content_id, Object::Stream(content_stream));

    let page_id = allocate_object_id(document)?;
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set(
        "MediaBox",
        Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Real(plan.page_width),
            Object::Real(plan.page_height),
        ]),
    );
    let mut xobjects = Dictionary::new();
    xobjects.set("Im0", Object::Reference(image_id));
    let mut resources = Dictionary::new();
    resources.set("XObject", Object::Dictionary(xobjects));
    page.set("Resources", Object::Dictionary(resources));
    page.set("Contents", Object::Reference(content_id));
    document.objects.insert(page_id, Object::Dictionary(page));
    Ok(page_id)
}

fn read_input(path: &Path) -> Result<Vec<u8>, PdfError> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(PdfError::FileNotFound {
            path: path.to_path_buf(),
        }),
        Err(error) => Err(PdfError::Io(error)),
    }
}

fn classify(path: &Path, bytes: &[u8]) -> Result<ImageFormatKind, PdfError> {
    if let Some(format) = image_meta::sniff_format(bytes) {
        return Ok(format);
    }
    if let Some(name) = image_meta::known_unsupported_format_name(bytes) {
        return Err(PdfError::UnsupportedImage {
            path: path.to_path_buf(),
            format: name.to_owned(),
        });
    }
    if bytes.is_empty() {
        if let Some(format) = image_meta::format_from_extension(path) {
            return Err(PdfError::InvalidImage {
                path: path.to_path_buf(),
                reason: format!("file is empty; expected a valid {} image", format.label()),
            });
        }
        return Err(PdfError::UnsupportedImage {
            path: path.to_path_buf(),
            format: image_meta::unsupported_format_name(bytes, path),
        });
    }
    if let Some(format) = image_meta::format_from_extension(path) {
        return Err(PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: format!("data is not a valid {} image", format.label()),
        });
    }
    Err(PdfError::UnsupportedImage {
        path: path.to_path_buf(),
        format: image_meta::unsupported_format_name(bytes, path),
    })
}

fn prepare_jpeg(path: &Path, bytes: Vec<u8>) -> Result<PreparedImage, PdfError> {
    let meta = image_meta::parse_jpeg(&bytes).map_err(|reason| PdfError::InvalidImage {
        path: path.to_path_buf(),
        reason,
    })?;
    let JpegMeta {
        width,
        height,
        color,
        dpi_x,
        dpi_y,
        orientation,
    } = meta;
    let rotated = (5..=8).contains(&orientation);
    let display_px = if rotated {
        (height, width)
    } else {
        (width, height)
    };
    let display_dpi = if rotated {
        (dpi_y, dpi_x)
    } else {
        (dpi_x, dpi_y)
    };

    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(i64::from(width)));
    dict.set("Height", Object::Integer(i64::from(height)));
    dict.set("BitsPerComponent", Object::Integer(8));
    let color_space: &[u8] = match color {
        JpegColor::Gray => b"DeviceGray",
        JpegColor::Rgb => b"DeviceRGB",
        JpegColor::Cmyk { .. } => b"DeviceCMYK",
    };
    dict.set("ColorSpace", Object::Name(color_space.to_vec()));
    dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    if matches!(
        color,
        JpegColor::Cmyk {
            adobe_inverted: true
        }
    ) {
        dict.set(
            "Decode",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
            ]),
        );
    }

    Ok(PreparedImage {
        dict,
        content: bytes,
        display_px,
        display_dpi,
        orientation,
    })
}

fn prepare_decoded(
    path: &Path,
    format: ImageFormatKind,
    bytes: &[u8],
) -> Result<PreparedImage, PdfError> {
    let meta = match format {
        ImageFormatKind::Png => image_meta::parse_png(bytes),
        ImageFormatKind::WebP => image_meta::parse_webp(bytes),
        ImageFormatKind::Bmp => image_meta::parse_bmp(bytes),
        ImageFormatKind::Tiff => image_meta::parse_tiff(bytes),
        ImageFormatKind::Jpeg => image_meta::parse_jpeg(bytes).map(|jpeg| image_meta::ImageMeta {
            dpi_x: jpeg.dpi_x,
            dpi_y: jpeg.dpi_y,
            orientation: jpeg.orientation,
        }),
    }
    .map_err(|reason| PdfError::InvalidImage {
        path: path.to_path_buf(),
        reason,
    })?;

    let image_format = match format {
        ImageFormatKind::Jpeg => ImageFormat::Jpeg,
        ImageFormatKind::Png => ImageFormat::Png,
        ImageFormatKind::WebP => ImageFormat::WebP,
        ImageFormatKind::Bmp => ImageFormat::Bmp,
        ImageFormatKind::Tiff => ImageFormat::Tiff,
    };

    // Decoding happens one image at a time; `decoded` and its compression
    // buffer are dropped before the next input is read.
    let mut decoded = ImageReader::with_format(Cursor::new(bytes), image_format)
        .decode()
        .map_err(|error| PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: format!("could not decode {} image: {error}", format.label()),
        })?;

    let exif_orientation = image::metadata::Orientation::from_exif(meta.orientation)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    decoded.apply_orientation(exif_orientation);
    let width = decoded.width();
    let height = decoded.height();
    if width == 0 || height == 0 {
        return Err(PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: "image has zero width or height".to_owned(),
        });
    }

    // Pixels are upright now; only the physical resolution axis swap remains
    // for orientations that exchange width and height.
    let rotated = (5..=8).contains(&meta.orientation);
    let display_dpi = if rotated {
        (meta.dpi_y, meta.dpi_x)
    } else {
        (meta.dpi_x, meta.dpi_y)
    };

    let pixels = flatten_image(decoded);
    let (color_space, channels, raw) = pixels.into_parts();
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(channels as u64))
        .and_then(|bytes| usize::try_from(bytes).ok());
    if expected != Some(raw.len()) {
        return Err(PdfError::InvalidImage {
            path: path.to_path_buf(),
            reason: "decoded pixel data has an unexpected size".to_owned(),
        });
    }

    let compressed = deflate(&raw)?;
    drop(raw);

    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(i64::from(width)));
    dict.set("Height", Object::Integer(i64::from(height)));
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("ColorSpace", Object::Name(color_space.to_vec()));
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));

    Ok(PreparedImage {
        dict,
        content: compressed,
        display_px: (width, height),
        display_dpi,
        orientation: 1,
    })
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, PdfError> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    let compressed = encoder.finish()?;
    Ok(compressed)
}

enum PixelData {
    Gray(Vec<u8>),
    Rgb(Vec<u8>),
}

impl PixelData {
    fn into_parts(self) -> (&'static [u8], usize, Vec<u8>) {
        match self {
            Self::Gray(raw) => (b"DeviceGray", 1, raw),
            Self::Rgb(raw) => (b"DeviceRGB", 3, raw),
        }
    }
}

/// Converts any decoded `DynamicImage` into 8-bit gray (when the source has
/// no chroma channels) or 8-bit RGB, flattening alpha onto white and
/// narrowing 16-bit samples to 8-bit.
fn flatten_image(image: DynamicImage) -> PixelData {
    match image {
        DynamicImage::ImageLuma8(buffer) => PixelData::Gray(buffer.into_raw()),
        DynamicImage::ImageLumaA8(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len() / 2);
            for pixel in raw.as_chunks::<2>().0 {
                out.push(flatten_channel(pixel[0], pixel[1]));
            }
            PixelData::Gray(out)
        }
        DynamicImage::ImageLuma16(buffer) => {
            PixelData::Gray(buffer.into_raw().into_iter().map(scale_u16).collect())
        }
        DynamicImage::ImageLumaA16(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len() / 2);
            for pixel in raw.as_chunks::<2>().0 {
                out.push(flatten_channel_u16(pixel[0], pixel[1]));
            }
            PixelData::Gray(out)
        }
        DynamicImage::ImageRgb8(buffer) => PixelData::Rgb(buffer.into_raw()),
        DynamicImage::ImageRgba8(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len() / 4 * 3);
            for pixel in raw.as_chunks::<4>().0 {
                out.push(flatten_channel(pixel[0], pixel[3]));
                out.push(flatten_channel(pixel[1], pixel[3]));
                out.push(flatten_channel(pixel[2], pixel[3]));
            }
            PixelData::Rgb(out)
        }
        DynamicImage::ImageRgb16(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len());
            for value in raw {
                out.push(scale_u16(value));
            }
            PixelData::Rgb(out)
        }
        DynamicImage::ImageRgba16(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len() / 4 * 3);
            for pixel in raw.as_chunks::<4>().0 {
                out.push(flatten_channel_u16(pixel[0], pixel[3]));
                out.push(flatten_channel_u16(pixel[1], pixel[3]));
                out.push(flatten_channel_u16(pixel[2], pixel[3]));
            }
            PixelData::Rgb(out)
        }
        DynamicImage::ImageRgb32F(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len());
            for value in raw {
                out.push(float_channel(value));
            }
            PixelData::Rgb(out)
        }
        DynamicImage::ImageRgba32F(buffer) => {
            let raw = buffer.into_raw();
            let mut out = Vec::with_capacity(raw.len() / 4 * 3);
            for pixel in raw.as_chunks::<4>().0 {
                let alpha = float_channel(pixel[3]);
                out.push(flatten_channel(float_channel(pixel[0]), alpha));
                out.push(flatten_channel(float_channel(pixel[1]), alpha));
                out.push(flatten_channel(float_channel(pixel[2]), alpha));
            }
            PixelData::Rgb(out)
        }
        other => {
            let raw = other.to_rgba8().into_raw();
            let mut out = Vec::with_capacity(raw.len() / 4 * 3);
            for pixel in raw.as_chunks::<4>().0 {
                out.push(flatten_channel(pixel[0], pixel[3]));
                out.push(flatten_channel(pixel[1], pixel[3]));
                out.push(flatten_channel(pixel[2], pixel[3]));
            }
            PixelData::Rgb(out)
        }
    }
}

/// Flattens one 8-bit channel onto a white (255) background.
fn flatten_channel(channel: u8, alpha: u8) -> u8 {
    let c = u32::from(channel);
    let a = u32::from(alpha);
    ((c * a + 255 * (255 - a) + 127) / 255) as u8
}

/// Narrows a 16-bit sample to 8 bits with rounding.
fn scale_u16(value: u16) -> u8 {
    ((u32::from(value) * 255 + 32_767) / 65_535) as u8
}

/// Flattens one 16-bit channel onto a white (65535) background and narrows it
/// to 8 bits.
fn flatten_channel_u16(channel: u16, alpha: u16) -> u8 {
    let c = u64::from(channel);
    let a = u64::from(alpha);
    let white = 65_535_u64;
    let blended = (c * a + white * (white - a) + 32_767) / white;
    ((blended * 255 + 32_767) / white) as u8
}

fn float_channel(value: f32) -> u8 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    } else {
        0
    }
}

fn layout_page(
    options: &ImageOptions,
    display_px: (u32, u32),
    display_dpi: (f64, f64),
    orientation: u8,
) -> Result<PagePlan, PdfError> {
    let margin_pt = f64::from(options.margin_mm) * POINTS_PER_MM;
    let image_width_pt = f64::from(display_px.0) / display_dpi.0 * POINTS_PER_INCH;
    let image_height_pt = f64::from(display_px.1) / display_dpi.1 * POINTS_PER_INCH;

    let (mut page_width, mut page_height) = match options.page_size {
        PageSize::A4 => (A4_WIDTH_PT, A4_HEIGHT_PT),
        PageSize::Letter => (LETTER_WIDTH_PT, LETTER_HEIGHT_PT),
        PageSize::FitImage => (
            image_width_pt + 2.0 * margin_pt,
            image_height_pt + 2.0 * margin_pt,
        ),
    };

    let want_landscape = match options.orientation {
        Orientation::Portrait => Some(false),
        Orientation::Landscape => Some(true),
        Orientation::Auto => match options.page_size {
            PageSize::FitImage => None,
            PageSize::A4 | PageSize::Letter => Some(display_px.0 > display_px.1),
        },
    };
    if let Some(landscape) = want_landscape {
        let currently_landscape = page_width > page_height;
        if landscape != currently_landscape {
            std::mem::swap(&mut page_width, &mut page_height);
        }
    }

    let content_width = page_width - 2.0 * margin_pt;
    let content_height = page_height - 2.0 * margin_pt;
    if !(content_width > 0.0 && content_height > 0.0) {
        return Err(PdfError::InvalidInput {
            reason: "margin is too large for the page size",
        });
    }
    if !(image_width_pt.is_finite()
        && image_height_pt.is_finite()
        && image_width_pt > 0.0
        && image_height_pt > 0.0)
    {
        return Err(PdfError::InvalidInput {
            reason: "image size is out of range for PDF output",
        });
    }

    let fill = options.fit_mode == FitMode::Fill && options.page_size != PageSize::FitImage;
    let scale_x = content_width / image_width_pt;
    let scale_y = content_height / image_height_pt;
    let scale = if fill {
        scale_x.max(scale_y)
    } else {
        scale_x.min(scale_y)
    };
    let destination_width = image_width_pt * scale;
    let destination_height = image_height_pt * scale;
    let destination_x = margin_pt + (content_width - destination_width) / 2.0;
    let destination_y = margin_pt + (content_height - destination_height) / 2.0;
    if !(page_width.is_finite()
        && page_height.is_finite()
        && destination_x.is_finite()
        && destination_y.is_finite()
        && destination_width.is_finite()
        && destination_height.is_finite())
    {
        return Err(PdfError::InvalidInput {
            reason: "image size is out of range for PDF output",
        });
    }

    let clip = if fill {
        Some((margin_pt, margin_pt, content_width, content_height))
    } else {
        None
    };

    Ok(PagePlan {
        page_width,
        page_height,
        clip,
        destination: (
            destination_x,
            destination_y,
            destination_width,
            destination_height,
        ),
        orientation,
    })
}

/// Maps stored unit-square coordinates to display unit-square coordinates
/// for each EXIF orientation, in PDF `[a b c d e f]` order.
fn orientation_matrix(orientation: u8) -> Option<[f64; 6]> {
    match orientation {
        2 => Some([-1.0, 0.0, 0.0, 1.0, 1.0, 0.0]),
        3 => Some([-1.0, 0.0, 0.0, -1.0, 1.0, 1.0]),
        4 => Some([1.0, 0.0, 0.0, -1.0, 0.0, 1.0]),
        5 => Some([0.0, -1.0, -1.0, 0.0, 1.0, 1.0]),
        6 => Some([0.0, -1.0, 1.0, 0.0, 0.0, 1.0]),
        7 => Some([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
        8 => Some([0.0, 1.0, -1.0, 0.0, 1.0, 0.0]),
        _ => None,
    }
}

fn build_content_stream(plan: &PagePlan) -> String {
    let mut stream = String::from("q\n");
    if let Some((x, y, width, height)) = plan.clip {
        stream.push_str(&format!(
            "{} {} {} {} re W n\n",
            number(x),
            number(y),
            number(width),
            number(height)
        ));
    }
    if let Some(matrix) = orientation_matrix(plan.orientation) {
        stream.push_str(&format!(
            "{} {} {} {} {} {} cm\n",
            number(matrix[0]),
            number(matrix[1]),
            number(matrix[2]),
            number(matrix[3]),
            number(matrix[4]),
            number(matrix[5])
        ));
    }
    let (x, y, width, height) = plan.destination;
    stream.push_str(&format!(
        "{} 0 0 {} {} {} cm\n",
        number(width),
        number(height),
        number(x),
        number(y)
    ));
    stream.push_str("/Im0 Do\nQ\n");
    stream
}

/// Formats a PDF real number with four decimal places, trimming trailing
/// zeros and avoiding exponent notation.
fn number(value: f64) -> String {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        return "0".to_owned();
    }
    let mut text = format!("{rounded:.4}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use image::codecs::jpeg::PixelDensityUnit;

    use super::{
        flatten_channel, flatten_channel_u16, float_channel, images_to_pdf, number,
        orientation_matrix, scale_u16, FitMode, ImageOptions, Orientation, PageSize,
    };
    use crate::error::{ErrorCode, PdfError};
    use crate::inspect_pdf;
    use crate::test_support::{
        bmp_rgb, content_hash, dir_names, exif_tiff, image_page_views, inflate, inject_jpeg_exif,
        jpeg_gray, jpeg_rgb, patch_bmp_dpi, png_gray, png_gray16, png_gray_alpha, png_gray_alpha16,
        png_rgb, png_rgba, png_rgba16, png_with_phys, synthetic_cmyk_jpeg, tiff_gray, tiff_rgb,
        tiff_rgba, webp_rgba, TempDir,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const A4_WIDTH: f64 = 210.0 * 72.0 / 25.4;
    const A4_HEIGHT: f64 = 297.0 * 72.0 / 25.4;
    const LETTER_WIDTH: f64 = 612.0;
    const LETTER_HEIGHT: f64 = 792.0;
    const POINTS_PER_MM: f64 = 72.0 / 25.4;

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn opts(
        page_size: PageSize,
        orientation: Orientation,
        margin_mm: f32,
        fit_mode: FitMode,
    ) -> ImageOptions {
        ImageOptions {
            page_size,
            orientation,
            margin_mm,
            fit_mode,
        }
    }

    fn run(inputs: &[&Path], options: ImageOptions, output: &Path) -> Result<(), PdfError> {
        let cancel = flag();
        let paths: Vec<PathBuf> = inputs.iter().map(|path| path.to_path_buf()).collect();
        images_to_pdf(paths, options, output, &|_, _| {}, &cancel)
    }

    fn expect_error(result: Result<(), PdfError>) -> Result<PdfError, Box<dyn std::error::Error>> {
        match result {
            Ok(()) => Err("expected the operation to fail".into()),
            Err(error) => Ok(error),
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    fn assert_near(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} +/- {tolerance}, got {actual}"
        );
    }

    fn solid(width: u32, height: u32, channels: usize, seed: u8) -> Vec<u8> {
        let len = (width as usize) * (height as usize) * channels;
        (0..len)
            .map(|index| ((usize::from(seed) + index * 7) % 251) as u8)
            .collect()
    }

    /// Extracts every `[a b c d e f] cm` matrix in content-stream order.
    fn cm_matrices(content: &str) -> Vec<[f64; 6]> {
        let mut matrices = Vec::new();
        for line in content.lines() {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() != 7 || tokens[6] != "cm" {
                continue;
            }
            let mut values = [0.0f64; 6];
            let mut ok = true;
            for (slot, token) in values.iter_mut().zip(&tokens[..6]) {
                match token.parse::<f64>() {
                    Ok(value) => *slot = value,
                    Err(_) => ok = false,
                }
            }
            if ok {
                matrices.push(values);
            }
        }
        matrices
    }

    /// Extracts the `x y width height re W n` clip rectangle, if present.
    fn clip_rect(content: &str) -> Option<[f64; 4]> {
        for line in content.lines() {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() == 7 && tokens[4] == "re" && tokens[5] == "W" && tokens[6] == "n" {
                let x = tokens[0].parse::<f64>().ok()?;
                let y = tokens[1].parse::<f64>().ok()?;
                let width = tokens[2].parse::<f64>().ok()?;
                let height = tokens[3].parse::<f64>().ok()?;
                return Some([x, y, width, height]);
            }
        }
        None
    }

    #[test]
    fn each_supported_format_produces_one_page_per_image_in_order() -> TestResult {
        let dir = TempDir::new("images-formats")?;
        let jpg = dir.path().join("photo.jpg");
        let png = dir.path().join("graphic.png");
        let webp = dir.path().join("picture.webp");
        let bmp = dir.path().join("bitmap.bmp");
        let tiff = dir.path().join("scan.tiff");

        fs::write(&jpg, jpeg_rgb(3, 2, &solid(3, 2, 3, 10), None)?)?;
        fs::write(&png, png_rgba(2, 5, &solid(2, 5, 4, 20), None)?)?;
        fs::write(&webp, webp_rgba(4, 4, &solid(4, 4, 4, 30), None)?)?;
        fs::write(&bmp, bmp_rgb(5, 3, &solid(5, 3, 3, 40))?)?;
        fs::write(&tiff, tiff_rgb(6, 7, &solid(6, 7, 3, 50))?)?;

        let inputs = [&jpg, &png, &webp, &bmp, &tiff];
        let mut before = Vec::new();
        for input in &inputs {
            before.push(content_hash(input)?);
        }
        let output = dir.path().join("album.pdf");
        let cancel = flag();
        let calls = Mutex::new(Vec::new());
        images_to_pdf(
            inputs.iter().map(|path| path.to_path_buf()).collect(),
            ImageOptions::default(),
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        let info = inspect_pdf(&output)?;
        assert_eq!(info.page_count, Some(5));
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 5);

        let expected = [
            ("DCTDecode", (3, 2), (A4_HEIGHT, A4_WIDTH)),
            ("FlateDecode", (2, 5), (A4_WIDTH, A4_HEIGHT)),
            ("FlateDecode", (4, 4), (A4_WIDTH, A4_HEIGHT)),
            ("FlateDecode", (5, 3), (A4_HEIGHT, A4_WIDTH)),
            ("FlateDecode", (6, 7), (A4_WIDTH, A4_HEIGHT)),
        ];
        for (page, (filter, dimensions, page_size)) in pages.iter().zip(expected) {
            assert_eq!(page.filter, filter);
            assert_eq!(page.color_space, "DeviceRGB");
            assert_eq!((page.image_width, page.image_height), dimensions);
            assert_close(page.width, page_size.0);
            assert_close(page.height, page_size.1);
        }

        for (input, hash) in inputs.iter().zip(before) {
            assert_eq!(content_hash(input)?, hash);
        }
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 5), (1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]
        );
        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "album.pdf",
                "bitmap.bmp",
                "graphic.png",
                "photo.jpg",
                "picture.webp",
                "scan.tiff"
            ]
        );
        Ok(())
    }

    #[test]
    fn jpeg_passthrough_preserves_exact_file_bytes() -> TestResult {
        let dir = TempDir::new("images-jpeg-passthrough")?;
        let input = dir.path().join("original.jpg");
        let pixels = solid(4, 4, 3, 11);
        let jpeg_bytes = jpeg_rgb(4, 4, &pixels, Some((300, 300, PixelDensityUnit::Inches)))?;
        fs::write(&input, &jpeg_bytes)?;
        let before = content_hash(&input)?;
        let output = dir.path().join("out.pdf");

        run(
            &[&input],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;

        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        assert_eq!(page.filter, "DCTDecode");
        assert_eq!(page.color_space, "DeviceRGB");
        assert!(page.decode.is_none());
        assert_eq!((page.image_width, page.image_height), (4, 4));
        assert_eq!(page.image_bytes, jpeg_bytes);
        assert_eq!(page.image_bytes, fs::read(&input)?);
        // 4 px at 300 DPI = 0.96 pt on each side.
        assert_close(page.width, 0.96);
        assert_close(page.height, 0.96);

        // The embedded stream is still a decodable JPEG.
        let decoded =
            image::load_from_memory_with_format(&page.image_bytes, image::ImageFormat::Jpeg)?;
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn grayscale_jpeg_uses_device_gray_and_original_bytes() -> TestResult {
        let dir = TempDir::new("images-jpeg-gray")?;
        let input = dir.path().join("gray.jpg");
        let jpeg_bytes = jpeg_gray(2, 4, &[0, 64, 128, 255, 32, 96, 160, 224], None)?;
        fs::write(&input, &jpeg_bytes)?;
        let output = dir.path().join("gray.pdf");

        run(
            &[&input],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        let page = &pages[0];
        assert_eq!(page.filter, "DCTDecode");
        assert_eq!(page.color_space, "DeviceGray");
        assert!(page.decode.is_none());
        assert_eq!(page.image_bytes, jpeg_bytes);
        assert_eq!((page.image_width, page.image_height), (2, 4));
        // 2 x 4 px at the default 96 DPI.
        assert_close(page.width, 2.0 / 96.0 * 72.0);
        assert_close(page.height, 4.0 / 96.0 * 72.0);
        Ok(())
    }

    #[test]
    fn cmyk_jpeg_uses_device_cmyk_and_adobe_decode_array() -> TestResult {
        let dir = TempDir::new("images-jpeg-cmyk")?;
        let adobe = dir.path().join("adobe.jpg");
        let plain = dir.path().join("plain.jpg");
        let adobe_bytes = synthetic_cmyk_jpeg(8, 16, true);
        let plain_bytes = synthetic_cmyk_jpeg(4, 6, false);
        fs::write(&adobe, &adobe_bytes)?;
        fs::write(&plain, &plain_bytes)?;
        let output = dir.path().join("cmyk.pdf");

        run(
            &[&adobe, &plain],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 2);

        assert_eq!(pages[0].filter, "DCTDecode");
        assert_eq!(pages[0].color_space, "DeviceCMYK");
        assert_eq!(pages[0].decode, Some(vec![1, 0, 1, 0, 1, 0, 1, 0]));
        assert_eq!(pages[0].image_bytes, adobe_bytes);
        assert_eq!((pages[0].image_width, pages[0].image_height), (8, 16));

        assert_eq!(pages[1].filter, "DCTDecode");
        assert_eq!(pages[1].color_space, "DeviceCMYK");
        assert!(pages[1].decode.is_none());
        assert_eq!(pages[1].image_bytes, plain_bytes);
        assert_eq!((pages[1].image_width, pages[1].image_height), (4, 6));
        Ok(())
    }

    #[test]
    fn png_transparency_is_flattened_onto_white() -> TestResult {
        let dir = TempDir::new("images-png-alpha")?;
        let input = dir.path().join("alpha.png");
        let pixels = [
            255u8, 0, 0, 255, // opaque red
            0, 255, 0, 128, // half-transparent green
            0, 0, 0, 0, // fully transparent
            10, 20, 30, 255, // opaque
        ];
        fs::write(&input, png_rgba(2, 2, &pixels, None)?)?;
        let output = dir.path().join("alpha.pdf");

        run(
            &[&input],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        let page = &pages[0];
        assert_eq!(page.filter, "FlateDecode");
        assert_eq!(page.color_space, "DeviceRGB");
        assert!(page.decode.is_none());
        assert_eq!((page.image_width, page.image_height), (2, 2));
        assert_close(page.width, 1.5);
        assert_close(page.height, 1.5);
        let raw = inflate(&page.image_bytes)?;
        assert_eq!(
            raw,
            vec![255, 0, 0, 127, 255, 127, 255, 255, 255, 10, 20, 30]
        );
        Ok(())
    }

    #[test]
    fn grayscale_alpha_and_16_bit_png_images_are_normalized() -> TestResult {
        let dir = TempDir::new("images-png-normalize")?;
        let gray8 = dir.path().join("gray8.png");
        let gray_alpha8 = dir.path().join("gray-alpha8.png");
        let gray16 = dir.path().join("gray16.png");
        let gray_alpha16 = dir.path().join("gray-alpha16.png");
        let rgba16 = dir.path().join("rgba16.png");

        fs::write(&gray8, png_gray(2, 1, &[0, 255])?)?;
        fs::write(&gray_alpha8, png_gray_alpha(2, 1, &[0, 0, 200, 128])?)?;
        fs::write(&gray16, png_gray16(2, 1, &[0, 65_535])?)?;
        fs::write(
            &gray_alpha16,
            png_gray_alpha16(2, 1, &[0, 65_535, 65_535, 32_768])?,
        )?;
        fs::write(
            &rgba16,
            png_rgba16(
                2,
                2,
                &[
                    65_535, 0, 32_768, 65_535, // opaque (255, 0, 128)
                    0, 0, 0, 0, // transparent -> white
                    65_535, 65_535, 65_535, 32_768, // half-transparent white
                    0, 65_535, 0, 65_535, // opaque green
                ],
            )?,
        )?;
        let output = dir.path().join("normalized.pdf");

        run(
            &[&gray8, &gray_alpha8, &gray16, &gray_alpha16, &rgba16],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 5);

        assert_eq!(pages[0].color_space, "DeviceGray");
        assert_eq!(inflate(&pages[0].image_bytes)?, vec![0, 255]);

        assert_eq!(pages[1].color_space, "DeviceGray");
        assert_eq!(inflate(&pages[1].image_bytes)?, vec![255, 227]);

        assert_eq!(pages[2].color_space, "DeviceGray");
        assert_eq!(inflate(&pages[2].image_bytes)?, vec![0, 255]);

        assert_eq!(pages[3].color_space, "DeviceGray");
        assert_eq!(inflate(&pages[3].image_bytes)?, vec![0, 255]);

        assert_eq!(pages[4].color_space, "DeviceRGB");
        assert_eq!(
            inflate(&pages[4].image_bytes)?,
            vec![255, 0, 128, 255, 255, 255, 255, 255, 255, 0, 255, 0]
        );
        Ok(())
    }

    #[test]
    fn tiff_gray_and_rgba_variants_are_decoded() -> TestResult {
        let dir = TempDir::new("images-tiff-variants")?;
        let gray = dir.path().join("gray.tif");
        let rgba = dir.path().join("rgba.tiff");
        fs::write(&gray, tiff_gray(2, 1, &[0, 200])?)?;
        fs::write(&rgba, tiff_rgba(2, 1, &[10, 20, 30, 255, 40, 50, 60, 128])?)?;
        let output = dir.path().join("tiff.pdf");

        run(
            &[&gray, &rgba],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].color_space, "DeviceGray");
        assert_eq!(inflate(&pages[0].image_bytes)?, vec![0, 200]);

        assert_eq!(pages[1].color_space, "DeviceRGB");
        let raw = inflate(&pages[1].image_bytes)?;
        assert_eq!(raw.len(), 6);
        assert_eq!(&raw[..3], &[10, 20, 30]);
        // The second pixel is half-transparent and flattened onto white.
        assert_eq!(raw[3], flatten_channel(40, 128));
        assert_eq!(raw[4], flatten_channel(50, 128));
        assert_eq!(raw[5], flatten_channel(60, 128));
        Ok(())
    }

    #[test]
    fn jpeg_exif_orientation_uses_content_stream_matrices() -> TestResult {
        let dir = TempDir::new("images-jpeg-exif")?;
        // 4x2 pixels: top row red, bottom row blue.
        let pixels = [
            255u8, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, // row 0: red x4
            0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, // row 1: blue x4
        ];
        let base = jpeg_rgb(4, 2, &pixels, Some((96, 96, PixelDensityUnit::Inches)))?;
        let expected_matrices: [Option<[f64; 6]>; 9] = [
            None,
            None,
            Some([-1.0, 0.0, 0.0, 1.0, 1.0, 0.0]),
            Some([-1.0, 0.0, 0.0, -1.0, 1.0, 1.0]),
            Some([1.0, 0.0, 0.0, -1.0, 0.0, 1.0]),
            Some([0.0, -1.0, -1.0, 0.0, 1.0, 1.0]),
            Some([0.0, -1.0, 1.0, 0.0, 0.0, 1.0]),
            Some([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
            Some([0.0, 1.0, -1.0, 0.0, 1.0, 0.0]),
        ];

        for orientation in 1u8..=8 {
            let exif = exif_tiff(Some(orientation), None, None);
            let jpeg = inject_jpeg_exif(&base, &exif)?;
            let input = dir.path().join(format!("rotated-{orientation}.jpg"));
            fs::write(&input, &jpeg)?;
            let output = dir.path().join(format!("rotated-{orientation}.pdf"));

            run(
                &[&input],
                opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
                &output,
            )?;
            let pages = image_page_views(&output)?;
            let page = &pages[0];
            // Stored 4x2 px at 96 DPI; EXIF 5..=8 swap the display dimensions.
            let (display_width, display_height) = if orientation >= 5 {
                (1.5, 3.0)
            } else {
                (3.0, 1.5)
            };
            assert_close(page.width, display_width);
            assert_close(page.height, display_height);
            // The stored XObject keeps its original pixel dimensions.
            assert_eq!((page.image_width, page.image_height), (4, 2));

            let matrices = cm_matrices(&page.content);
            let destination = matrices
                .last()
                .copied()
                .ok_or("missing destination matrix")?;
            match expected_matrices[usize::from(orientation)] {
                Some(expected) => {
                    assert_eq!(matrices.len(), 2);
                    for (actual, wanted) in matrices[0].iter().zip(expected) {
                        assert_close(*actual, wanted);
                    }
                }
                None => assert_eq!(matrices.len(), 1),
            }
            assert_close(destination[0], display_width);
            assert_close(destination[3], display_height);
            assert_close(destination[4], 0.0);
            assert_close(destination[5], 0.0);
        }
        Ok(())
    }

    #[test]
    fn decoded_images_apply_exif_orientation_to_pixels() -> TestResult {
        let dir = TempDir::new("images-decoded-exif")?;
        // 4x2 RGBA: top row red, bottom row blue.
        let mut rgba = Vec::new();
        for _ in 0..4 {
            rgba.extend_from_slice(&[255, 0, 0, 255]);
        }
        for _ in 0..4 {
            rgba.extend_from_slice(&[0, 0, 255, 255]);
        }
        let png = dir.path().join("rotated.png");
        fs::write(
            &png,
            png_rgba(4, 2, &rgba, Some(&exif_tiff(Some(6), None, None)))?,
        )?;
        let webp = dir.path().join("mirrored.webp");
        fs::write(
            &webp,
            webp_rgba(4, 2, &rgba, Some(&exif_tiff(Some(3), None, None)))?,
        )?;
        let output = dir.path().join("decoded.pdf");

        run(
            &[&png, &webp],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 2);

        // PNG orientation 6: rotate 90 degrees clockwise -> 2x4, left column
        // blue and right column red. Pixels are rotated, so no matrix is needed.
        let png_page = &pages[0];
        assert_eq!((png_page.image_width, png_page.image_height), (2, 4));
        assert_close(png_page.width, 1.5);
        assert_close(png_page.height, 3.0);
        assert!(clip_rect(&png_page.content).is_none());
        assert_eq!(cm_matrices(&png_page.content).len(), 1);
        let mut expected_png = Vec::new();
        for _ in 0..4 {
            expected_png.extend_from_slice(&[0, 0, 255, 255, 0, 0]);
        }
        assert_eq!(inflate(&png_page.image_bytes)?, expected_png);

        // WebP orientation 3: rotate 180 degrees -> 4x2 with the rows swapped.
        let webp_page = &pages[1];
        assert_eq!((webp_page.image_width, webp_page.image_height), (4, 2));
        assert_close(webp_page.width, 3.0);
        assert_close(webp_page.height, 1.5);
        assert_eq!(cm_matrices(&webp_page.content).len(), 1);
        let mut expected_webp = Vec::new();
        for _ in 0..4 {
            expected_webp.extend_from_slice(&[0, 0, 255]);
        }
        for _ in 0..4 {
            expected_webp.extend_from_slice(&[255, 0, 0]);
        }
        assert_eq!(inflate(&webp_page.image_bytes)?, expected_webp);
        Ok(())
    }

    #[test]
    fn fit_image_uses_metadata_dpi_and_defaults_to_96() -> TestResult {
        let dir = TempDir::new("images-dpi")?;
        let jpeg = dir.path().join("300dpi.jpg");
        let png_base = png_rgb(150, 300, &solid(150, 300, 3, 3), None)?;
        let png = dir.path().join("150dpi.png");
        let bmp = dir.path().join("100dpi.bmp");
        let tiff = dir.path().join("tiff-96dpi.tiff");
        let plain = dir.path().join("plain.png");
        let exif_jpeg = dir.path().join("exif-precedence.jpg");

        fs::write(
            &jpeg,
            jpeg_rgb(
                300,
                150,
                &solid(300, 150, 3, 4),
                Some((300, 300, PixelDensityUnit::Inches)),
            )?,
        )?;
        fs::write(&png, png_with_phys(&png_base, (150.0, 150.0))?)?;
        let mut bmp_bytes = bmp_rgb(100, 200, &solid(100, 200, 3, 5))?;
        patch_bmp_dpi(&mut bmp_bytes, (100, 100))?;
        fs::write(&bmp, &bmp_bytes)?;
        fs::write(&tiff, tiff_rgb(96, 48, &solid(96, 48, 3, 6))?)?;
        fs::write(&plain, png_rgb(48, 48, &solid(48, 48, 3, 7), None)?)?;
        let exif = exif_tiff(None, Some((300.0, 300.0)), Some(2));
        let exif_bytes = inject_jpeg_exif(
            &jpeg_rgb(
                300,
                150,
                &solid(300, 150, 3, 8),
                Some((72, 72, PixelDensityUnit::Inches)),
            )?,
            &exif,
        )?;
        fs::write(&exif_jpeg, &exif_bytes)?;

        let inputs: [&Path; 6] = [&jpeg, &png, &bmp, &tiff, &plain, &exif_jpeg];
        let output = dir.path().join("dpi.pdf");
        run(
            &inputs,
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 6);

        // JPEG with JFIF 300 DPI: 300x150 px -> 72 x 36 pt.
        assert_close(pages[0].width, 72.0);
        assert_close(pages[0].height, 36.0);
        // PNG with pHYs 150 DPI: 150x300 px -> 72 x 144 pt (pHYs stores
        // integer pixels per metre, so allow rounding tolerance).
        assert_near(pages[1].width, 72.0, 0.05);
        assert_near(pages[1].height, 144.0, 0.1);
        // BMP with 100 DPI: 100x200 px -> 72 x 144 pt.
        assert_near(pages[2].width, 72.0, 0.01);
        assert_near(pages[2].height, 144.0, 0.01);
        // The TIFF encoder writes ResolutionUnit = none, so 96 DPI applies.
        assert_close(pages[3].width, 72.0);
        assert_close(pages[3].height, 36.0);
        // PNG without pHYs uses the 96 DPI default.
        assert_close(pages[4].width, 36.0);
        assert_close(pages[4].height, 36.0);
        // EXIF resolution (300 DPI) wins over the JFIF density (72 DPI).
        assert_close(pages[5].width, 72.0);
        assert_close(pages[5].height, 36.0);

        // A 10 mm margin adds 20 mm to both page axes.
        let margined = dir.path().join("dpi-margins.pdf");
        run(
            &[&jpeg],
            opts(PageSize::FitImage, Orientation::Auto, 10.0, FitMode::Fit),
            &margined,
        )?;
        let page = &image_page_views(&margined)?[0];
        assert_close(page.width, 72.0 + 20.0 * POINTS_PER_MM);
        assert_close(page.height, 36.0 + 20.0 * POINTS_PER_MM);
        Ok(())
    }

    #[test]
    fn fit_image_swaps_dpi_axes_for_rotated_jpeg() -> TestResult {
        let dir = TempDir::new("images-dpi-rotated")?;
        // 200x100 px with JFIF density 100 x 200 DPI -> 144 x 36 pt.
        let base = jpeg_rgb(
            200,
            100,
            &solid(200, 100, 3, 9),
            Some((100, 200, PixelDensityUnit::Inches)),
        )?;
        let plain = dir.path().join("plain.jpg");
        let rotated = dir.path().join("rotated.jpg");
        fs::write(&plain, &base)?;
        fs::write(
            &rotated,
            inject_jpeg_exif(&base, &exif_tiff(Some(6), None, None))?,
        )?;
        let output = dir.path().join("swapped.pdf");

        run(
            &[&plain, &rotated],
            opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_close(pages[0].width, 144.0);
        assert_close(pages[0].height, 36.0);
        // Orientation 6 swaps display axes and DPI axes with them:
        // 100 / 200 * 72 = 36 pt wide, 200 / 100 * 72 = 144 pt tall.
        assert_close(pages[1].width, 36.0);
        assert_close(pages[1].height, 144.0);
        Ok(())
    }

    #[test]
    fn page_sizes_and_orientations_follow_options() -> TestResult {
        let dir = TempDir::new("images-layout")?;
        let landscape = dir.path().join("landscape.jpg");
        let portrait = dir.path().join("portrait.jpg");
        fs::write(
            &landscape,
            jpeg_rgb(200, 100, &solid(200, 100, 3, 1), None)?,
        )?;
        fs::write(&portrait, jpeg_rgb(100, 200, &solid(100, 200, 3, 2), None)?)?;

        // 200x100 px and 100x200 px at the default 96 DPI -> 150x75 and 75x150 pt.
        let cases: Vec<(ImageOptions, [(f64, f64); 2])> = vec![
            (
                opts(PageSize::A4, Orientation::Auto, 0.0, FitMode::Fit),
                [(A4_HEIGHT, A4_WIDTH), (A4_WIDTH, A4_HEIGHT)],
            ),
            (
                opts(PageSize::Letter, Orientation::Auto, 0.0, FitMode::Fit),
                [(LETTER_HEIGHT, LETTER_WIDTH), (LETTER_WIDTH, LETTER_HEIGHT)],
            ),
            (
                opts(PageSize::A4, Orientation::Portrait, 0.0, FitMode::Fit),
                [(A4_WIDTH, A4_HEIGHT), (A4_WIDTH, A4_HEIGHT)],
            ),
            (
                opts(PageSize::A4, Orientation::Landscape, 0.0, FitMode::Fit),
                [(A4_HEIGHT, A4_WIDTH), (A4_HEIGHT, A4_WIDTH)],
            ),
            (
                opts(PageSize::Letter, Orientation::Portrait, 0.0, FitMode::Fit),
                [(LETTER_WIDTH, LETTER_HEIGHT), (LETTER_WIDTH, LETTER_HEIGHT)],
            ),
            (
                opts(PageSize::Letter, Orientation::Landscape, 0.0, FitMode::Fit),
                [(LETTER_HEIGHT, LETTER_WIDTH), (LETTER_HEIGHT, LETTER_WIDTH)],
            ),
            (
                opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fit),
                [(150.0, 75.0), (75.0, 150.0)],
            ),
            (
                opts(PageSize::FitImage, Orientation::Portrait, 0.0, FitMode::Fit),
                [(75.0, 150.0), (75.0, 150.0)],
            ),
            (
                opts(
                    PageSize::FitImage,
                    Orientation::Landscape,
                    0.0,
                    FitMode::Fit,
                ),
                [(150.0, 75.0), (150.0, 75.0)],
            ),
            // Fill is ignored when the page size is FitImage.
            (
                opts(PageSize::FitImage, Orientation::Auto, 0.0, FitMode::Fill),
                [(150.0, 75.0), (75.0, 150.0)],
            ),
        ];

        for (index, (options, expected)) in cases.into_iter().enumerate() {
            let output = dir.path().join(format!("layout-{index}.pdf"));
            run(&[&landscape, &portrait], options, &output)?;
            let pages = image_page_views(&output)?;
            assert_eq!(pages.len(), 2);
            for (page, (expected_width, expected_height)) in pages.iter().zip(expected) {
                assert!(
                    (page.width - expected_width).abs() < 0.005
                        && (page.height - expected_height).abs() < 0.005,
                    "case {index}: expected {expected_width}x{expected_height}, got {}x{}",
                    page.width,
                    page.height
                );
            }
            if options.page_size == PageSize::FitImage {
                assert!(pages.iter().all(|page| clip_rect(&page.content).is_none()));
            }
        }

        // A square image uses portrait pages with Auto orientation.
        let square = dir.path().join("square.png");
        fs::write(&square, png_rgb(96, 96, &solid(96, 96, 3, 3), None)?)?;
        let output = dir.path().join("layout-square.pdf");
        run(
            &[&square],
            opts(PageSize::A4, Orientation::Auto, 0.0, FitMode::Fit),
            &output,
        )?;
        let pages = image_page_views(&output)?;
        assert_close(pages[0].width, A4_WIDTH);
        assert_close(pages[0].height, A4_HEIGHT);
        Ok(())
    }

    #[test]
    fn fit_centers_inside_margins_and_fill_covers_with_clip() -> TestResult {
        let dir = TempDir::new("images-fit-mode")?;
        let input = dir.path().join("wide.jpg");
        // 200x100 px at 96 DPI -> 150x75 pt.
        fs::write(&input, jpeg_rgb(200, 100, &solid(200, 100, 3, 4), None)?)?;

        let margin_mm = 10.0f32;
        let margin = f64::from(margin_mm) * POINTS_PER_MM;
        let content_width = LETTER_WIDTH - 2.0 * margin;
        let content_height = LETTER_HEIGHT - 2.0 * margin;
        let image_width = 150.0;
        let image_height = 75.0;

        // Fit: contain inside the content box, centered, no clip.
        let fit_output = dir.path().join("fit.pdf");
        run(
            &[&input],
            opts(
                PageSize::Letter,
                Orientation::Portrait,
                margin_mm,
                FitMode::Fit,
            ),
            &fit_output,
        )?;
        let pages = image_page_views(&fit_output)?;
        let page = &pages[0];
        assert_close(page.width, LETTER_WIDTH);
        assert_close(page.height, LETTER_HEIGHT);
        assert!(clip_rect(&page.content).is_none());
        let matrices = cm_matrices(&page.content);
        assert_eq!(matrices.len(), 1);
        let destination = matrices[0];
        let fit_scale = (content_width / image_width).min(content_height / image_height);
        let fit_width = image_width * fit_scale;
        let fit_height = image_height * fit_scale;
        assert_close(destination[0], fit_width);
        assert_close(destination[1], 0.0);
        assert_close(destination[2], 0.0);
        assert_close(destination[3], fit_height);
        assert_close(destination[4], margin + (content_width - fit_width) / 2.0);
        assert_close(destination[5], margin + (content_height - fit_height) / 2.0);
        assert!(destination[0] <= content_width + 1e-3);
        assert!(destination[3] <= content_height + 1e-3);

        // Fill: cover the content box, centered, clipped to the box.
        let fill_output = dir.path().join("fill.pdf");
        run(
            &[&input],
            opts(
                PageSize::Letter,
                Orientation::Portrait,
                margin_mm,
                FitMode::Fill,
            ),
            &fill_output,
        )?;
        let pages = image_page_views(&fill_output)?;
        let page = &pages[0];
        assert_close(page.width, LETTER_WIDTH);
        assert_close(page.height, LETTER_HEIGHT);
        let clip = clip_rect(&page.content).ok_or("fill page is missing its clip")?;
        assert_close(clip[0], margin);
        assert_close(clip[1], margin);
        assert_close(clip[2], content_width);
        assert_close(clip[3], content_height);
        let matrices = cm_matrices(&page.content);
        assert_eq!(matrices.len(), 1);
        let destination = matrices[0];
        let fill_scale = (content_width / image_width).max(content_height / image_height);
        let fill_width = image_width * fill_scale;
        let fill_height = image_height * fill_scale;
        assert_close(destination[0], fill_width);
        assert_close(destination[1], 0.0);
        assert_close(destination[2], 0.0);
        assert_close(destination[3], fill_height);
        assert!(fill_width >= content_width - 1e-3);
        assert!(fill_height >= content_height - 1e-3);
        assert_close(destination[4], margin + (content_width - fill_width) / 2.0);
        assert_close(
            destination[5],
            margin + (content_height - fill_height) / 2.0,
        );

        // The clip appears before the image is painted.
        let clip_position = page
            .content
            .find(" re W n")
            .ok_or("fill page is missing its clip operator")?;
        let paint_position = page
            .content
            .find("/Im0 Do")
            .ok_or("fill page is missing its paint operator")?;
        assert!(page.content.starts_with("q\n"));
        assert!(clip_position < paint_position);
        Ok(())
    }

    #[test]
    fn unsupported_corrupt_and_missing_inputs_are_rejected() -> TestResult {
        let dir = TempDir::new("images-errors")?;
        let cancel = flag();
        let output = dir.path().join("out.pdf");
        let convert = |paths: Vec<PathBuf>| {
            images_to_pdf(paths, ImageOptions::default(), &output, &|_, _| {}, &cancel)
        };

        // Recognizable unsupported format (GIF), named in the error.
        let gif = dir.path().join("animation.gif");
        fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x80\x00\x00")?;
        let error = expect_error(convert(vec![gif]))?;
        assert_eq!(error.code(), ErrorCode::UnsupportedImage);
        let message = error.to_string();
        assert!(message.contains("animation.gif"));
        assert!(message.contains("GIF"));
        assert!(message.contains("JPG"));
        assert!(message.contains("PNG"));
        assert!(message.contains("WEBP"));
        assert!(message.contains("BMP"));
        assert!(message.contains("TIFF"));

        // Unrecognized content is labelled from the extension.
        let text = dir.path().join("notes.txt");
        fs::write(&text, b"hello world")?;
        let error = expect_error(convert(vec![text]))?;
        assert_eq!(error.code(), ErrorCode::UnsupportedImage);
        assert!(error.to_string().contains("notes.txt"));
        assert!(error.to_string().contains("'TXT'"));

        // SVG is rejected even though it is text.
        let svg = dir.path().join("vector.svg");
        fs::write(&svg, b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>")?;
        let error = expect_error(convert(vec![svg]))?;
        assert_eq!(error.code(), ErrorCode::UnsupportedImage);
        assert!(error.to_string().contains("vector.svg"));
        assert!(error.to_string().contains("SVG"));

        // Empty file with a supported extension is an invalid image.
        let empty = dir.path().join("empty.png");
        fs::write(&empty, b"")?;
        let error = expect_error(convert(vec![empty]))?;
        assert_eq!(error.code(), ErrorCode::InvalidImage);
        assert!(error.to_string().contains("empty.png"));

        // Truncated PNG (valid signature, incomplete header chunk).
        let valid_png = png_rgb(2, 2, &[1u8; 12], None)?;
        let truncated = dir.path().join("truncated.png");
        fs::write(&truncated, &valid_png[..20])?;
        let error = expect_error(convert(vec![truncated]))?;
        assert_eq!(error.code(), ErrorCode::InvalidImage);
        assert!(error.to_string().contains("truncated.png"));

        // PNG with only a valid IHDR chunk: metadata parses, decoding fails.
        let header_only = dir.path().join("header-only.png");
        fs::write(&header_only, &valid_png[..33])?;
        let error = expect_error(convert(vec![header_only]))?;
        assert_eq!(error.code(), ErrorCode::InvalidImage);
        assert!(error.to_string().contains("header-only.png"));

        // Truncated JPEG segment header.
        let valid_jpeg = jpeg_rgb(2, 2, &[0u8; 12], None)?;
        let bad_jpeg = dir.path().join("bad.jpg");
        fs::write(&bad_jpeg, &valid_jpeg[..4])?;
        let error = expect_error(convert(vec![bad_jpeg]))?;
        assert_eq!(error.code(), ErrorCode::InvalidImage);
        assert!(error.to_string().contains("bad.jpg"));

        // Missing input.
        let missing = dir.path().join("missing.png");
        let error = expect_error(convert(vec![missing.clone()]))?;
        assert_eq!(error.code(), ErrorCode::FileNotFound);
        assert!(matches!(&error, PdfError::FileNotFound { path } if path == &missing));
        assert!(error.to_string().contains("missing.png"));

        // None of the failures created an output or left temporary files.
        assert!(!output.exists());
        let expected_names = vec![
            "animation.gif".to_owned(),
            "bad.jpg".to_owned(),
            "empty.png".to_owned(),
            "header-only.png".to_owned(),
            "notes.txt".to_owned(),
            "truncated.png".to_owned(),
            "vector.svg".to_owned(),
        ];
        assert_eq!(dir_names(dir.path())?, expected_names);

        // Content sniffing wins over an unknown extension.
        let disguised = dir.path().join("photo.dat");
        fs::write(&disguised, &valid_png)?;
        convert(vec![disguised])?;
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].filter, "FlateDecode");
        assert_eq!(pages[0].color_space, "DeviceRGB");
        Ok(())
    }

    #[test]
    fn invalid_options_and_output_paths_are_rejected() -> TestResult {
        let dir = TempDir::new("images-options")?;
        let input = dir.path().join("one.png");
        fs::write(&input, png_rgb(2, 2, &[0u8; 12], None)?)?;
        let before = content_hash(&input)?;
        let output = dir.path().join("out.pdf");
        let cancel = flag();

        // No inputs.
        let error = expect_error(images_to_pdf(
            Vec::new(),
            ImageOptions::default(),
            &output,
            &|_, _| {},
            &cancel,
        ))?;
        assert_eq!(error.code(), ErrorCode::InvalidInput);

        // Invalid margins.
        for margin_mm in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            let options = ImageOptions {
                margin_mm,
                ..ImageOptions::default()
            };
            let error = expect_error(images_to_pdf(
                vec![input.clone()],
                options,
                &output,
                &|_, _| {},
                &cancel,
            ))?;
            assert_eq!(error.code(), ErrorCode::InvalidInput);
        }

        // A margin larger than half of the page leaves no content area.
        let error = expect_error(images_to_pdf(
            vec![input.clone()],
            ImageOptions {
                margin_mm: 200.0,
                ..ImageOptions::default()
            },
            &output,
            &|_, _| {},
            &cancel,
        ))?;
        assert_eq!(error.code(), ErrorCode::InvalidInput);
        assert!(error.to_string().contains("margin"));

        // Output path equal to an input is rejected and the input is untouched.
        let error = expect_error(images_to_pdf(
            vec![input.clone()],
            ImageOptions::default(),
            &input,
            &|_, _| {},
            &cancel,
        ))?;
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(content_hash(&input)?, before);

        assert!(!output.exists());
        assert_eq!(dir_names(dir.path())?, vec!["one.png"]);
        Ok(())
    }

    #[test]
    fn cancellation_stops_without_writing_or_leaving_temp_files() -> TestResult {
        let dir = TempDir::new("images-cancel")?;
        let mut inputs = Vec::new();
        for index in 0..3u8 {
            let path = dir.path().join(format!("img-{index}.png"));
            fs::write(&path, png_rgb(4, 4, &solid(4, 4, 3, index * 40), None)?)?;
            inputs.push(path);
        }
        let output = dir.path().join("cancelled.pdf");

        // Pre-cancelled: fails before reporting progress or touching the disk.
        let cancel = Arc::new(AtomicBool::new(true));
        let calls = Mutex::new(Vec::new());
        let error = expect_error(images_to_pdf(
            inputs.clone(),
            ImageOptions::default(),
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        ))?;
        assert_eq!(error.code(), ErrorCode::Cancelled);
        assert!(calls
            .lock()
            .map_err(|_| "progress log poisoned")?
            .is_empty());
        assert!(!output.exists());

        // Cancel after the first image: the loop stops before reading the next
        // input, even when that next input does not exist.
        let missing = dir.path().join("never-read.png");
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_from_callback = Arc::clone(&cancel);
        let calls = Mutex::new(Vec::new());
        let error = expect_error(images_to_pdf(
            vec![inputs[0].clone(), missing],
            ImageOptions::default(),
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
                if current == 1 {
                    cancel_from_callback.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        ))?;
        assert_eq!(error.code(), ErrorCode::Cancelled);
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 2), (1, 2)]
        );
        assert!(!output.exists());
        assert_eq!(
            dir_names(dir.path())?,
            vec!["img-0.png", "img-1.png", "img-2.png"]
        );

        // A full run succeeds and reports every step once.
        let cancel = flag();
        let calls = Mutex::new(Vec::new());
        images_to_pdf(
            inputs.clone(),
            ImageOptions::default(),
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 3), (1, 3), (2, 3), (3, 3)]
        );
        assert_eq!(image_page_views(&output)?.len(), 3);
        Ok(())
    }

    #[test]
    fn arabic_names_and_paths_with_spaces_are_supported() -> TestResult {
        let dir = TempDir::new("images-arabic")?;
        let folder = dir.path().join("مجلد الصور الجديدة");
        fs::create_dir(&folder)?;
        let png = folder.join("صورة أولى.png");
        let jpg = folder.join("صورة ثانية.jpg");
        fs::write(
            &png,
            png_rgba(
                2,
                2,
                &[
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
                ],
                None,
            )?,
        )?;
        let jpeg_bytes = jpeg_rgb(2, 2, &solid(2, 2, 3, 60), None)?;
        fs::write(&jpg, &jpeg_bytes)?;
        let before_png = content_hash(&png)?;
        let before_jpg = content_hash(&jpg)?;
        let output = folder.join("الملف الناتج مع مسافات.pdf");

        run(&[&png, &jpg], ImageOptions::default(), &output)?;

        let info = inspect_pdf(&output)?;
        assert_eq!(info.page_count, Some(2));
        let pages = image_page_views(&output)?;
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].filter, "FlateDecode");
        assert_eq!(pages[1].filter, "DCTDecode");
        assert_eq!(pages[1].image_bytes, jpeg_bytes);
        assert_eq!(content_hash(&png)?, before_png);
        assert_eq!(content_hash(&jpg)?, before_jpg);
        assert_eq!(dir_names(&folder)?.len(), 3);
        Ok(())
    }

    #[test]
    fn orientation_matrices_match_exif_definitions_and_keep_the_unit_square() -> TestResult {
        let expected = [
            (2u8, [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0]),
            (3, [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0]),
            (4, [1.0, 0.0, 0.0, -1.0, 0.0, 1.0]),
            (5, [0.0, -1.0, -1.0, 0.0, 1.0, 1.0]),
            (6, [0.0, -1.0, 1.0, 0.0, 0.0, 1.0]),
            (7, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
            (8, [0.0, 1.0, -1.0, 0.0, 1.0, 0.0]),
        ];
        assert_eq!(orientation_matrix(0), None);
        assert_eq!(orientation_matrix(1), None);
        assert_eq!(orientation_matrix(9), None);

        for (orientation, matrix) in expected {
            let actual = orientation_matrix(orientation).ok_or("missing orientation matrix")?;
            assert_eq!(actual, matrix);
            // Corners map onto a permutation of the unit-square corners.
            let mut mapped = Vec::new();
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let x = actual[0] * u + actual[2] * v + actual[4];
                let y = actual[1] * u + actual[3] * v + actual[5];
                assert!((0.0..=1.0).contains(&x), "x={x} left the unit square");
                assert!((0.0..=1.0).contains(&y), "y={y} left the unit square");
                mapped.push(((x.round()) as i32, (y.round()) as i32));
            }
            mapped.sort_unstable();
            assert_eq!(mapped, vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
        }

        // Orientation 6 rotates clockwise: the stored top-left pixel (PDF unit
        // square coordinate (0, 1)) ends up at the display top-right (1, 1).
        let rotate_cw = orientation_matrix(6).ok_or("missing orientation matrix")?;
        let x = rotate_cw[0] * 0.0 + rotate_cw[2] * 1.0 + rotate_cw[4];
        let y = rotate_cw[1] * 0.0 + rotate_cw[3] * 1.0 + rotate_cw[5];
        assert_eq!((x, y), (1.0, 1.0));
        Ok(())
    }

    #[test]
    fn default_options_are_a4_auto_without_margin_and_fit() {
        let options = ImageOptions::default();
        assert_eq!(options.page_size, PageSize::A4);
        assert_eq!(options.orientation, Orientation::Auto);
        assert_eq!(options.margin_mm, 0.0);
        assert_eq!(options.fit_mode, FitMode::Fit);
    }

    #[test]
    fn number_formatting_produces_plain_pdf_reals() {
        assert_eq!(number(0.0), "0");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(-0.00001), "0");
        assert_eq!(number(595.275590551), "595.2756");
        assert_eq!(number(12.5), "12.5");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(-466.2412), "-466.2412");
        assert!(!number(1_000_000.0).contains('e'));
    }

    #[test]
    fn channel_helpers_flatten_and_narrow_correctly() {
        assert_eq!(flatten_channel(0, 0), 255);
        assert_eq!(flatten_channel(0, 255), 0);
        assert_eq!(flatten_channel(255, 0), 255);
        assert_eq!(flatten_channel(255, 255), 255);
        assert_eq!(flatten_channel(100, 128), 177);

        assert_eq!(scale_u16(0), 0);
        assert_eq!(scale_u16(257), 1);
        assert_eq!(scale_u16(32_768), 128);
        assert_eq!(scale_u16(65_535), 255);

        assert_eq!(flatten_channel_u16(0, 0), 255);
        assert_eq!(flatten_channel_u16(0, 65_535), 0);
        assert_eq!(flatten_channel_u16(65_535, 65_535), 255);
        assert_eq!(flatten_channel_u16(65_535, 0), 255);

        assert_eq!(float_channel(0.0), 0);
        assert_eq!(float_channel(0.5), 128);
        assert_eq!(float_channel(1.0), 255);
        assert_eq!(float_channel(-1.0), 0);
        assert_eq!(float_channel(2.0), 255);
        assert_eq!(float_channel(f32::NAN), 0);
    }
}

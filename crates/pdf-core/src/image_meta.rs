//! Image format detection and metadata parsing for `images_to_pdf`.
//!
//! Only JPG, PNG, WebP, BMP, and TIFF are supported. Metadata needed for page
//! layout (pixel dimensions, EXIF orientation, and resolution) is read
//! directly from the file bytes with bounds-checked parsing so JPEG files can
//! be embedded byte-for-byte without re-encoding, and so every format follows
//! the same orientation and DPI rules.

use std::path::Path;

const DEFAULT_DPI: f64 = 96.0;
const MAX_DPI: f64 = 1_000_000.0;
const CENTIMETERS_PER_INCH: f64 = 2.54;
const METERS_PER_INCH: f64 = 0.0254;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const TIFF_LITTLE_MAGIC: &[u8] = b"II*\0";
const TIFF_BIG_MAGIC: &[u8] = b"MM\0*";
const BIGTIFF_LITTLE_MAGIC: &[u8] = b"II+\0";
const BIGTIFF_BIG_MAGIC: &[u8] = b"MM\0+";

/// Supported input image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageFormatKind {
    Jpeg,
    Png,
    WebP,
    Bmp,
    Tiff,
}

impl ImageFormatKind {
    /// Human-readable format name used in error messages.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPG",
            Self::Png => "PNG",
            Self::WebP => "WEBP",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
        }
    }
}

/// JPEG color model and whether Adobe-style inverted CMYK is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JpegColor {
    Gray,
    Rgb,
    Cmyk { adobe_inverted: bool },
}

/// Parsed metadata for a JPEG file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct JpegMeta {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) color: JpegColor,
    /// Horizontal resolution in the stored image axes (dots per inch).
    pub(crate) dpi_x: f64,
    /// Vertical resolution in the stored image axes (dots per inch).
    pub(crate) dpi_y: f64,
    /// EXIF orientation code in `1..=8`.
    pub(crate) orientation: u8,
}

/// Parsed metadata for a non-JPEG image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ImageMeta {
    /// Horizontal resolution in the stored image axes (dots per inch).
    pub(crate) dpi_x: f64,
    /// Vertical resolution in the stored image axes (dots per inch).
    pub(crate) dpi_y: f64,
    /// EXIF orientation code in `1..=8`.
    pub(crate) orientation: u8,
}

impl Default for ImageMeta {
    fn default() -> Self {
        Self {
            dpi_x: DEFAULT_DPI,
            dpi_y: DEFAULT_DPI,
            orientation: 1,
        }
    }
}

/// Returns the supported format identified by the file's magic bytes.
pub(crate) fn sniff_format(bytes: &[u8]) -> Option<ImageFormatKind> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormatKind::Jpeg);
    }
    if bytes.starts_with(PNG_SIGNATURE) {
        return Some(ImageFormatKind::Png);
    }
    if bytes.get(0..4) == Some(b"RIFF".as_slice()) && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        return Some(ImageFormatKind::WebP);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormatKind::Bmp);
    }
    if bytes.starts_with(TIFF_LITTLE_MAGIC)
        || bytes.starts_with(TIFF_BIG_MAGIC)
        || bytes.starts_with(BIGTIFF_LITTLE_MAGIC)
        || bytes.starts_with(BIGTIFF_BIG_MAGIC)
    {
        return Some(ImageFormatKind::Tiff);
    }
    None
}

/// Maps a supported file extension (case-insensitive) to its format.
pub(crate) fn format_from_extension(path: &Path) -> Option<ImageFormatKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" => Some(ImageFormatKind::Jpeg),
        "png" => Some(ImageFormatKind::Png),
        "webp" => Some(ImageFormatKind::WebP),
        "bmp" => Some(ImageFormatKind::Bmp),
        "tif" | "tiff" => Some(ImageFormatKind::Tiff),
        _ => None,
    }
}

/// Returns a format name when the content is a recognizable but unsupported
/// image format (or a non-image format such as PDF or SVG).
pub(crate) fn known_unsupported_format_name(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("GIF");
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("PDF");
    }
    if bytes.starts_with(&[0, 0, 1, 0]) {
        return Some("ICO");
    }
    if bytes.starts_with(b"qoif") {
        return Some("QOI");
    }
    if bytes.starts_with(b"farbfeld") {
        return Some("FARBFELD");
    }
    if bytes.starts_with(b"DDS ") {
        return Some("DDS");
    }
    if bytes.starts_with(b"#?RADIANCE") {
        return Some("HDR");
    }
    if bytes.starts_with(&[0x76, 0x2F, 0x31, 0x01]) {
        return Some("OPENEXR");
    }
    if bytes.first() == Some(&b'P') && matches!(bytes.get(1), Some(b'1'..=b'7')) {
        return Some("PNM");
    }
    if bytes.get(4..8) == Some(b"ftyp".as_slice()) {
        return Some(match bytes.get(8..12) {
            Some(b"avif" | b"avis") => "AVIF",
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") => "HEIF",
            _ => "ISO-BMFF",
        });
    }
    if looks_like_svg_or_xml(bytes) {
        return Some("SVG");
    }
    None
}

fn looks_like_svg_or_xml(bytes: &[u8]) -> bool {
    let head_len = bytes.len().min(512);
    let Some(head) = bytes.get(..head_len) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(head) else {
        return false;
    };
    let text = text.trim_start();
    if !text.starts_with('<') {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    lower.starts_with("<svg")
        || lower.starts_with("<?xml")
        || lower.starts_with("<!doctype svg")
        || lower.starts_with("<!--")
}

/// Best-effort label for an unsupported file: known magic first, then the
/// uppercased extension, then `UNKNOWN`.
pub(crate) fn unsupported_format_name(bytes: &[u8], path: &Path) -> String {
    if let Some(name) = known_unsupported_format_name(bytes) {
        return name.to_owned();
    }
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        let upper = extension.trim().to_ascii_uppercase();
        if !upper.is_empty() {
            return upper;
        }
    }
    "UNKNOWN".to_owned()
}

/// Parses a JPEG file's frame header, color model, resolution, and EXIF
/// orientation.
pub(crate) fn parse_jpeg(bytes: &[u8]) -> Result<JpegMeta, String> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return Err("missing JPEG start-of-image marker".to_owned());
    }

    let mut position = 2usize;
    let mut frame: Option<(u32, u32, u8)> = None;
    let mut jfif_dpi: Option<(f64, f64)> = None;
    let mut exif = ExifInfo::default();
    let mut saw_exif = false;
    let mut adobe = false;

    loop {
        while matches!(bytes.get(position), Some(byte) if *byte != 0xFF) {
            position += 1;
        }
        while matches!(bytes.get(position), Some(0xFF)) {
            position += 1;
        }
        let Some(&marker) = bytes.get(position) else {
            break;
        };
        position += 1;

        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x00 || marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }

        let Some(length) = be_u16_at(bytes, position) else {
            return Err("truncated JPEG segment header".to_owned());
        };
        if length < 2 {
            return Err("invalid JPEG segment length".to_owned());
        }
        let Some(data_end) = position.checked_add(usize::from(length)) else {
            return Err("invalid JPEG segment length".to_owned());
        };
        let Some(data) = bytes.get(position + 2..data_end) else {
            return Err("truncated JPEG segment".to_owned());
        };
        position = data_end;

        if marker == 0xE0 {
            if jfif_dpi.is_none() {
                jfif_dpi = parse_jfif_density(data);
            }
        } else if marker == 0xE1 {
            if !saw_exif {
                if let Some(payload) = data.strip_prefix(b"Exif\0\0") {
                    exif = parse_tiff_info(payload);
                    saw_exif = true;
                }
            }
        } else if marker == 0xEE {
            if data.starts_with(b"Adobe") {
                adobe = true;
            }
        } else if is_start_of_frame(marker) && frame.is_none() {
            frame = Some(parse_jpeg_frame(data)?);
        }
    }

    let Some((width, height, components)) = frame else {
        return Err("missing JPEG frame header".to_owned());
    };
    let color = match components {
        1 => JpegColor::Gray,
        3 => JpegColor::Rgb,
        4 => JpegColor::Cmyk {
            adobe_inverted: adobe,
        },
        other => return Err(format!("unsupported JPEG component count: {other}")),
    };

    let (dpi_x, dpi_y) = dpi_from_exif(&exif)
        .or(jfif_dpi)
        .unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    let orientation = exif.orientation.unwrap_or(1);

    Ok(JpegMeta {
        width,
        height,
        color,
        dpi_x,
        dpi_y,
        orientation,
    })
}

fn is_start_of_frame(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

fn parse_jpeg_frame(data: &[u8]) -> Result<(u32, u32, u8), String> {
    let Some(&[precision, h_hi, h_lo, w_hi, w_lo, components]) = data.first_chunk::<6>() else {
        return Err("truncated JPEG frame header".to_owned());
    };
    if precision != 8 {
        return Err("only 8-bit JPEG images are supported".to_owned());
    }
    let height = u32::from(u16::from_be_bytes([h_hi, h_lo]));
    let width = u32::from(u16::from_be_bytes([w_hi, w_lo]));
    let expected = 6usize.saturating_add(usize::from(components).saturating_mul(3));
    if data.len() < expected {
        return Err("truncated JPEG frame header".to_owned());
    }
    if width == 0 || height == 0 {
        return Err("JPEG image has zero width or height".to_owned());
    }
    if !matches!(components, 1 | 3 | 4) {
        return Err(format!("unsupported JPEG component count: {components}"));
    }
    Ok((width, height, components))
}

fn parse_jfif_density(data: &[u8]) -> Option<(f64, f64)> {
    let rest = data.strip_prefix(b"JFIF\0")?;
    let &[_, _, unit, x_hi, x_lo, y_hi, y_lo] = rest.first_chunk::<7>()?;
    let x = f64::from(u16::from_be_bytes([x_hi, x_lo]));
    let y = f64::from(u16::from_be_bytes([y_hi, y_lo]));
    let scale = match unit {
        1 => 1.0,
        2 => CENTIMETERS_PER_INCH,
        _ => return None,
    };
    let dpi_x = x * scale;
    let dpi_y = y * scale;
    normalize_dpi_pair(dpi_x, dpi_y)
}

/// Parses PNG chunks for `pHYs` resolution and the `eXIf` orientation and
/// resolution tags.
pub(crate) fn parse_png(bytes: &[u8]) -> Result<ImageMeta, String> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err("missing PNG signature".to_owned());
    }

    let mut position = PNG_SIGNATURE.len();
    let mut saw_header = false;
    let mut phys_dpi: Option<(f64, f64)> = None;
    let mut exif = ExifInfo::default();
    let mut saw_exif = false;

    while position + 8 <= bytes.len() {
        let Some(&[l0, l1, l2, l3, t0, t1, t2, t3]) = bytes.get(position..position + 8) else {
            break;
        };
        let length = u32::from_be_bytes([l0, l1, l2, l3]);
        let chunk_type = [t0, t1, t2, t3];
        let data_start = position + 8;
        let Some(data_end) = data_start.checked_add(length as usize) else {
            return Err("PNG chunk length is out of range".to_owned());
        };
        let Some(data) = bytes.get(data_start..data_end) else {
            return Err("truncated PNG chunk".to_owned());
        };
        let Some(chunk_end) = data_end.checked_add(4) else {
            return Err("PNG chunk length is out of range".to_owned());
        };
        if bytes.get(data_end..chunk_end).is_none() {
            return Err("truncated PNG chunk".to_owned());
        }

        match &chunk_type {
            b"IHDR" => {
                if data.len() < 13 {
                    return Err("invalid PNG header chunk".to_owned());
                }
                let Some(&[w0, w1, w2, w3, h0, h1, h2, h3]) = data.first_chunk::<8>() else {
                    return Err("invalid PNG header chunk".to_owned());
                };
                let width = u32::from_be_bytes([w0, w1, w2, w3]);
                let height = u32::from_be_bytes([h0, h1, h2, h3]);
                if width == 0 || height == 0 {
                    return Err("PNG image has zero width or height".to_owned());
                }
                saw_header = true;
            }
            b"pHYs" => {
                if phys_dpi.is_none() {
                    if let Some(&[x0, x1, x2, x3, y0, y1, y2, y3, 1]) = data.first_chunk::<9>() {
                        let x = f64::from(u32::from_be_bytes([x0, x1, x2, x3]));
                        let y = f64::from(u32::from_be_bytes([y0, y1, y2, y3]));
                        phys_dpi = normalize_dpi_pair(x * METERS_PER_INCH, y * METERS_PER_INCH);
                    }
                }
            }
            b"eXIf" => {
                if !saw_exif {
                    exif = parse_tiff_info(strip_exif_prefix(data));
                    saw_exif = true;
                }
            }
            b"IEND" => break,
            _ => {}
        }

        position = chunk_end;
    }

    if !saw_header {
        return Err("missing PNG header chunk".to_owned());
    }

    let (dpi_x, dpi_y) = dpi_from_exif(&exif)
        .or(phys_dpi)
        .unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    Ok(ImageMeta {
        dpi_x,
        dpi_y,
        orientation: exif.orientation.unwrap_or(1),
    })
}

/// Parses WebP RIFF chunks for an `EXIF` chunk carrying orientation and
/// resolution tags.
pub(crate) fn parse_webp(bytes: &[u8]) -> Result<ImageMeta, String> {
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WEBP".as_slice()) {
        return Err("invalid WebP RIFF header".to_owned());
    }

    let mut position = 12usize;
    let mut exif = ExifInfo::default();
    let mut saw_exif = false;

    while position + 8 <= bytes.len() {
        let Some(&[f0, f1, f2, f3, s0, s1, s2, s3]) = bytes.get(position..position + 8) else {
            break;
        };
        let fourcc = [f0, f1, f2, f3];
        let size = u32::from_le_bytes([s0, s1, s2, s3]) as usize;
        let data_start = position + 8;
        let Some(data_end) = data_start.checked_add(size) else {
            return Err("WebP chunk length is out of range".to_owned());
        };
        let Some(data) = bytes.get(data_start..data_end) else {
            return Err("truncated WebP chunk".to_owned());
        };
        if &fourcc == b"EXIF" && !saw_exif {
            exif = parse_tiff_info(strip_exif_prefix(data));
            saw_exif = true;
        }
        position = data_end.saturating_add(size & 1);
    }

    let (dpi_x, dpi_y) = dpi_from_exif(&exif).unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    Ok(ImageMeta {
        dpi_x,
        dpi_y,
        orientation: exif.orientation.unwrap_or(1),
    })
}

/// Parses a BMP header for resolution metadata.
pub(crate) fn parse_bmp(bytes: &[u8]) -> Result<ImageMeta, String> {
    if bytes.len() < 18 || !bytes.starts_with(b"BM") {
        return Err("truncated BMP header".to_owned());
    }
    let header_size = le_u32_at(bytes, 14).ok_or_else(|| "truncated BMP header".to_owned())?;
    if header_size == 12 {
        // BITMAPCOREHEADER: dimensions only, no resolution fields.
        if bytes.len() < 26 {
            return Err("truncated BMP header".to_owned());
        }
        let Some(width) = le_u16_at(bytes, 18) else {
            return Err("truncated BMP header".to_owned());
        };
        let Some(height) = le_u16_at(bytes, 20) else {
            return Err("truncated BMP header".to_owned());
        };
        if width == 0 || height == 0 {
            return Err("BMP image has zero width or height".to_owned());
        }
        return Ok(ImageMeta::default());
    }
    if header_size < 40 || bytes.len() < 46 {
        return Err("invalid or truncated BMP header".to_owned());
    }
    let Some(width) = le_i32_at(bytes, 18) else {
        return Err("invalid or truncated BMP header".to_owned());
    };
    let Some(height) = le_i32_at(bytes, 22) else {
        return Err("invalid or truncated BMP header".to_owned());
    };
    if width <= 0 || height == 0 {
        return Err("BMP image has invalid dimensions".to_owned());
    }
    let Some(x_ppm) = le_i32_at(bytes, 38) else {
        return Err("invalid or truncated BMP header".to_owned());
    };
    let Some(y_ppm) = le_i32_at(bytes, 42) else {
        return Err("invalid or truncated BMP header".to_owned());
    };
    let (dpi_x, dpi_y) = normalize_dpi_pair(
        f64::from(x_ppm) * METERS_PER_INCH,
        f64::from(y_ppm) * METERS_PER_INCH,
    )
    .unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    Ok(ImageMeta {
        dpi_x,
        dpi_y,
        orientation: 1,
    })
}

/// Parses TIFF IFD0 for orientation and resolution tags.
pub(crate) fn parse_tiff(bytes: &[u8]) -> Result<ImageMeta, String> {
    if !(bytes.starts_with(TIFF_LITTLE_MAGIC)
        || bytes.starts_with(TIFF_BIG_MAGIC)
        || bytes.starts_with(BIGTIFF_LITTLE_MAGIC)
        || bytes.starts_with(BIGTIFF_BIG_MAGIC))
    {
        return Err("invalid TIFF header".to_owned());
    }
    let info = parse_tiff_info(bytes);
    let (dpi_x, dpi_y) = dpi_from_exif(&info).unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    Ok(ImageMeta {
        dpi_x,
        dpi_y,
        orientation: info.orientation.unwrap_or(1),
    })
}

fn strip_exif_prefix(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"Exif\0\0").unwrap_or(data)
}

fn be_u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let value: [u8; 2] = bytes.get(offset..end)?.try_into().ok()?;
    Some(u16::from_be_bytes(value))
}

fn le_u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let value: [u8; 2] = bytes.get(offset..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(value))
}

fn le_u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let value: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(value))
}

fn le_i32_at(bytes: &[u8], offset: usize) -> Option<i32> {
    let end = offset.checked_add(4)?;
    let value: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
    Some(i32::from_le_bytes(value))
}

fn valid_dpi(value: f64) -> bool {
    value.is_finite() && (1.0..=MAX_DPI).contains(&value)
}

/// Accepts both axes when valid, or replicates the valid axis when one is
/// missing; returns `None` when neither axis is usable.
fn normalize_dpi_pair(x: f64, y: f64) -> Option<(f64, f64)> {
    match (valid_dpi(x), valid_dpi(y)) {
        (true, true) => Some((x, y)),
        (true, false) => Some((x, x)),
        (false, true) => Some((y, y)),
        (false, false) => None,
    }
}

/// Orientation and resolution fields read from a TIFF/EXIF IFD0 block.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct ExifInfo {
    orientation: Option<u8>,
    x_resolution: Option<f64>,
    y_resolution: Option<f64>,
    resolution_unit: Option<u16>,
}

struct TiffReader<'a> {
    data: &'a [u8],
    little_endian: bool,
}

impl TiffReader<'_> {
    fn u16(&self, offset: usize) -> Option<u16> {
        if self.little_endian {
            le_u16_at(self.data, offset)
        } else {
            be_u16_at(self.data, offset)
        }
    }

    fn u32(&self, offset: usize) -> Option<u32> {
        let end = offset.checked_add(4)?;
        let value: [u8; 4] = self.data.get(offset..end)?.try_into().ok()?;
        Some(if self.little_endian {
            u32::from_le_bytes(value)
        } else {
            u32::from_be_bytes(value)
        })
    }
}

/// Best-effort IFD0 parse. Malformed offsets and tags are ignored so the
/// image decoder can report corruption consistently.
fn parse_tiff_info(data: &[u8]) -> ExifInfo {
    let mut info = ExifInfo::default();
    let Some(header) = data.get(0..8) else {
        return info;
    };
    let little_endian = match header.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return info,
    };
    let reader = TiffReader {
        data,
        little_endian,
    };
    if reader.u16(2) != Some(42) {
        return info;
    }
    let Some(ifd_offset) = reader.u32(4).map(|value| value as usize) else {
        return info;
    };
    let Some(entry_count) = reader.u16(ifd_offset) else {
        return info;
    };
    let Some(entries_start) = ifd_offset.checked_add(2) else {
        return info;
    };

    for index in 0..usize::from(entry_count) {
        let Some(entry_offset) = index
            .checked_mul(12)
            .and_then(|delta| entries_start.checked_add(delta))
        else {
            break;
        };
        let (Some(tag), Some(field_type)) = (
            reader.u16(entry_offset),
            reader.u16(entry_offset.saturating_add(2)),
        ) else {
            break;
        };
        let Some(count) = reader.u32(entry_offset.saturating_add(4)) else {
            break;
        };
        let value_field = entry_offset.saturating_add(8);

        match tag {
            0x0112 if info.orientation.is_none() => {
                if count == 1 {
                    if let Some(value) = read_tiff_integer(&reader, field_type, value_field) {
                        if (1..=8).contains(&value) {
                            info.orientation = Some(value as u8);
                        }
                    }
                }
            }
            0x011A if info.x_resolution.is_none() => {
                info.x_resolution = read_tiff_rational(&reader, field_type, count, value_field);
            }
            0x011B if info.y_resolution.is_none() => {
                info.y_resolution = read_tiff_rational(&reader, field_type, count, value_field);
            }
            0x0128 if info.resolution_unit.is_none() && count == 1 => {
                let unit = read_tiff_integer(&reader, field_type, value_field)
                    .and_then(|value| u16::try_from(value).ok());
                if let Some(unit) = unit {
                    info.resolution_unit = Some(unit);
                }
            }
            _ => {}
        }
    }

    info
}

fn read_tiff_integer(reader: &TiffReader<'_>, field_type: u16, offset: usize) -> Option<u32> {
    match field_type {
        3 => reader.u16(offset).map(u32::from),
        4 => reader.u32(offset),
        _ => None,
    }
}

fn read_tiff_rational(
    reader: &TiffReader<'_>,
    field_type: u16,
    count: u32,
    value_field: usize,
) -> Option<f64> {
    if field_type != 5 || count == 0 {
        return None;
    }
    let rational_offset = reader.u32(value_field)? as usize;
    let numerator = reader.u32(rational_offset)?;
    let denominator = reader.u32(rational_offset.checked_add(4)?)?;
    if denominator == 0 {
        return None;
    }
    Some(f64::from(numerator) / f64::from(denominator))
}

fn dpi_from_exif(info: &ExifInfo) -> Option<(f64, f64)> {
    let unit = info.resolution_unit?;
    let scale = match unit {
        2 => 1.0,
        3 => CENTIMETERS_PER_INCH,
        _ => return None,
    };
    let x = info.x_resolution.map(|value| value * scale);
    let y = info.y_resolution.map(|value| value * scale);
    let x_valid = x.filter(|value| valid_dpi(*value));
    let y_valid = y.filter(|value| valid_dpi(*value));
    match (x_valid, y_valid) {
        (Some(x), Some(y)) => Some((x, y)),
        (Some(x), None) => Some((x, x)),
        (None, Some(y)) => Some((y, y)),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use image::codecs::jpeg::PixelDensityUnit;

    use super::{
        format_from_extension, known_unsupported_format_name, normalize_dpi_pair, parse_bmp,
        parse_jpeg, parse_png, parse_tiff, parse_webp, sniff_format, unsupported_format_name,
        ImageFormatKind, JpegColor, DEFAULT_DPI,
    };
    use crate::test_support::{
        bmp_rgb, exif_tiff, inject_jpeg_exif, jpeg_gray, jpeg_rgb, patch_bmp_dpi, png_rgba,
        png_with_phys, synthetic_cmyk_jpeg, webp_rgba,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} +/- {tolerance}, got {actual}"
        );
    }

    #[test]
    fn sniff_format_uses_magic_bytes() -> TestResult {
        let rgb = [10u8; 3];
        let jpeg = jpeg_rgb(1, 1, &rgb, None)?;
        let png = png_rgba(1, 1, &[0, 0, 0, 0], None)?;
        let webp = webp_rgba(1, 1, &[0, 0, 0, 0], None)?;
        let bmp = bmp_rgb(1, 1, &rgb)?;

        assert_eq!(sniff_format(&jpeg), Some(ImageFormatKind::Jpeg));
        assert_eq!(sniff_format(&png), Some(ImageFormatKind::Png));
        assert_eq!(sniff_format(&webp), Some(ImageFormatKind::WebP));
        assert_eq!(sniff_format(&bmp), Some(ImageFormatKind::Bmp));
        assert_eq!(sniff_format(b"II*\0rest"), Some(ImageFormatKind::Tiff));
        assert_eq!(sniff_format(b"MM\0*rest"), Some(ImageFormatKind::Tiff));
        assert_eq!(sniff_format(b"II+\0rest"), Some(ImageFormatKind::Tiff));
        assert_eq!(sniff_format(b"MM\0+rest"), Some(ImageFormatKind::Tiff));
        assert_eq!(sniff_format(b"GIF89a"), None);
        assert_eq!(sniff_format(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff_format(b""), None);
        Ok(())
    }

    #[test]
    fn extensions_map_case_insensitively() {
        assert_eq!(
            format_from_extension(Path::new("a.JPG")),
            Some(ImageFormatKind::Jpeg)
        );
        assert_eq!(
            format_from_extension(Path::new("photo.JPEG")),
            Some(ImageFormatKind::Jpeg)
        );
        assert_eq!(
            format_from_extension(Path::new("graphic.Png")),
            Some(ImageFormatKind::Png)
        );
        assert_eq!(
            format_from_extension(Path::new("picture.webp")),
            Some(ImageFormatKind::WebP)
        );
        assert_eq!(
            format_from_extension(Path::new("bitmap.bmp")),
            Some(ImageFormatKind::Bmp)
        );
        assert_eq!(
            format_from_extension(Path::new("scan.TIF")),
            Some(ImageFormatKind::Tiff)
        );
        assert_eq!(
            format_from_extension(Path::new("scan.tiff")),
            Some(ImageFormatKind::Tiff)
        );
        assert_eq!(format_from_extension(Path::new("notes.txt")), None);
        assert_eq!(format_from_extension(Path::new("noext")), None);
    }

    #[test]
    fn unsupported_formats_are_named_from_magic_or_extension() {
        assert_eq!(
            known_unsupported_format_name(b"GIF87a\x01\x00"),
            Some("GIF")
        );
        assert_eq!(
            known_unsupported_format_name(b"GIF89a\x01\x00"),
            Some("GIF")
        );
        assert_eq!(known_unsupported_format_name(b"%PDF-1.7"), Some("PDF"));
        assert_eq!(known_unsupported_format_name(&[0, 0, 1, 0, 1]), Some("ICO"));
        assert_eq!(known_unsupported_format_name(b"qoif1234"), Some("QOI"));
        assert_eq!(
            known_unsupported_format_name(b"farbfeld1234"),
            Some("FARBFELD")
        );
        assert_eq!(known_unsupported_format_name(b"DDS 1234"), Some("DDS"));
        assert_eq!(known_unsupported_format_name(b"#?RADIANCE"), Some("HDR"));
        assert_eq!(
            known_unsupported_format_name(&[0x76, 0x2F, 0x31, 0x01]),
            Some("OPENEXR")
        );
        assert_eq!(
            known_unsupported_format_name(b"P6\n2 2\n255\n"),
            Some("PNM")
        );
        assert_eq!(
            known_unsupported_format_name(b"....ftypavif...."),
            Some("AVIF")
        );
        assert_eq!(
            known_unsupported_format_name(b"....ftypheic...."),
            Some("HEIF")
        );
        assert_eq!(
            known_unsupported_format_name(b"....ftypisom...."),
            Some("ISO-BMFF")
        );
        assert_eq!(
            known_unsupported_format_name(b"<?xml version=\"1.0\"?><svg/>"),
            Some("SVG")
        );
        assert_eq!(
            known_unsupported_format_name(b"  \n<svg xmlns=\"x\"/>"),
            Some("SVG")
        );
        assert_eq!(known_unsupported_format_name(b"hello"), None);
        assert_eq!(known_unsupported_format_name(&[0xFF, 0x00, 0xFE]), None);

        assert_eq!(
            unsupported_format_name(b"hello", Path::new("dir/notes.TXT")),
            "TXT"
        );
        assert_eq!(
            unsupported_format_name(b"GIF89a", Path::new("anim.gif")),
            "GIF"
        );
        assert_eq!(
            unsupported_format_name(b"hello", Path::new("noext")),
            "UNKNOWN"
        );
        assert_eq!(
            unsupported_format_name(b"hello", Path::new("trailing.")),
            "UNKNOWN"
        );
    }

    #[test]
    fn jpeg_metadata_reports_dimensions_and_color_models() -> TestResult {
        let rgb = jpeg_rgb(
            3,
            2,
            &[120u8; 3 * 2 * 3],
            Some((300, 150, PixelDensityUnit::Inches)),
        )?;
        let meta = parse_jpeg(&rgb)?;
        assert_eq!((meta.width, meta.height), (3, 2));
        assert_eq!(meta.color, JpegColor::Rgb);
        assert_eq!((meta.dpi_x, meta.dpi_y), (300.0, 150.0));
        assert_eq!(meta.orientation, 1);

        let gray = jpeg_gray(2, 4, &[90u8; 2 * 4], None)?;
        let meta = parse_jpeg(&gray)?;
        assert_eq!((meta.width, meta.height), (2, 4));
        assert_eq!(meta.color, JpegColor::Gray);
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        assert_eq!(meta.orientation, 1);

        let adobe = synthetic_cmyk_jpeg(8, 16, true);
        let meta = parse_jpeg(&adobe)?;
        assert_eq!((meta.width, meta.height), (8, 16));
        assert_eq!(
            meta.color,
            JpegColor::Cmyk {
                adobe_inverted: true
            }
        );

        let plain = synthetic_cmyk_jpeg(4, 6, false);
        let meta = parse_jpeg(&plain)?;
        assert_eq!(
            meta.color,
            JpegColor::Cmyk {
                adobe_inverted: false
            }
        );
        Ok(())
    }

    #[test]
    fn jpeg_reads_jfif_density_in_inches_and_centimeters() -> TestResult {
        let cm = jpeg_rgb(
            2,
            2,
            &[0u8; 2 * 2 * 3],
            Some((100, 50, PixelDensityUnit::Centimeters)),
        )?;
        let meta = parse_jpeg(&cm)?;
        assert_close(meta.dpi_x, 254.0, 1e-9);
        assert_close(meta.dpi_y, 127.0, 1e-9);

        let aspect = jpeg_rgb(
            2,
            2,
            &[0u8; 2 * 2 * 3],
            Some((2, 1, PixelDensityUnit::PixelAspectRatio)),
        )?;
        let meta = parse_jpeg(&aspect)?;
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        Ok(())
    }

    #[test]
    fn jpeg_prefers_exif_orientation_and_resolution_over_jfif() -> TestResult {
        let base = jpeg_rgb(
            2,
            2,
            &[0u8; 2 * 2 * 3],
            Some((72, 72, PixelDensityUnit::Inches)),
        )?;

        let exif = exif_tiff(Some(6), Some((400.0, 200.0)), Some(2));
        let injected = inject_jpeg_exif(&base, &exif)?;
        let meta = parse_jpeg(&injected)?;
        assert_eq!(meta.orientation, 6);
        assert_eq!((meta.dpi_x, meta.dpi_y), (400.0, 200.0));

        let exif_cm = exif_tiff(Some(8), Some((118.11, 59.055)), Some(3));
        let injected_cm = inject_jpeg_exif(&base, &exif_cm)?;
        let meta = parse_jpeg(&injected_cm)?;
        assert_eq!(meta.orientation, 8);
        assert_close(meta.dpi_x, 300.0, 0.01);
        assert_close(meta.dpi_y, 150.0, 0.01);

        let exif_no_unit = exif_tiff(Some(3), Some((400.0, 400.0)), None);
        let injected_no_unit = inject_jpeg_exif(&base, &exif_no_unit)?;
        let meta = parse_jpeg(&injected_no_unit)?;
        assert_eq!(meta.orientation, 3);
        assert_eq!((meta.dpi_x, meta.dpi_y), (72.0, 72.0));

        let exif_bad_orientation = exif_tiff(Some(9), Some((300.0, 300.0)), Some(2));
        let injected_bad = inject_jpeg_exif(&base, &exif_bad_orientation)?;
        let meta = parse_jpeg(&injected_bad)?;
        assert_eq!(meta.orientation, 1);
        assert_eq!((meta.dpi_x, meta.dpi_y), (300.0, 300.0));
        Ok(())
    }

    #[test]
    fn jpeg_rejects_incomplete_or_malformed_headers() {
        assert!(parse_jpeg(b"").is_err());
        assert!(parse_jpeg(b"not a jpeg").is_err());
        assert!(parse_jpeg(&[0xFF, 0xD8]).is_err());
        // Segment length field is truncated.
        assert!(parse_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]).is_err());
        // Segment length smaller than its own length field.
        assert!(parse_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01, 0x00, 0x00]).is_err());
        // Segment payload extends beyond the file.
        assert!(parse_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x00]).is_err());

        // 12-bit sample precision is rejected.
        let bad_precision = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 12, 0, 2, 0, 2, 1, 1, 0x11, 0, 0xFF, 0xD9,
        ];
        assert!(parse_jpeg(&bad_precision).is_err());

        // Five components are rejected (frame length 8 + 3 * 5 = 23).
        let mut five_components = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x17, 8, 0, 2, 0, 2, 5];
        for id in 1u8..=5 {
            five_components.extend_from_slice(&[id, 0x11, 0]);
        }
        five_components.extend_from_slice(&[0xFF, 0xD9]);
        assert!(parse_jpeg(&five_components).is_err());

        // Zero height is rejected.
        let zero_height = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8, 0, 0, 0, 2, 1, 1, 0x11, 0, 0xFF, 0xD9,
        ];
        assert!(parse_jpeg(&zero_height).is_err());
    }

    #[test]
    fn png_reads_phys_density_and_exif_orientation() -> TestResult {
        let base = png_rgba(2, 2, &[0u8; 16], None)?;
        let with_phys = png_with_phys(&base, (150.0, 300.0))?;
        let meta = parse_png(&with_phys)?;
        assert_eq!(meta.orientation, 1);
        assert_close(meta.dpi_x, 150.0, 0.05);
        assert_close(meta.dpi_y, 300.0, 0.1);

        let exif = exif_tiff(Some(8), Some((200.0, 100.0)), Some(2));
        let with_both = png_rgba(2, 2, &[0u8; 16], Some(&exif))?;
        let with_both = png_with_phys(&with_both, (150.0, 150.0))?;
        let meta = parse_png(&with_both)?;
        assert_eq!(meta.orientation, 8);
        assert_eq!((meta.dpi_x, meta.dpi_y), (200.0, 100.0));

        let exif_bad_unit = exif_tiff(Some(6), Some((5.0, 5.0)), Some(1));
        let exif_png = png_rgba(2, 2, &[0u8; 16], Some(&exif_bad_unit))?;
        let meta = parse_png(&exif_png)?;
        assert_eq!(meta.orientation, 6);
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        Ok(())
    }

    #[test]
    fn png_rejects_missing_header_and_truncated_chunks() -> TestResult {
        assert!(parse_png(b"").is_err());
        assert!(parse_png(b"not a png").is_err());
        assert!(parse_png(b"\x89PNG\r\n\x1a\n").is_err());
        let valid = png_rgba(2, 2, &[0u8; 16], None)?;
        assert!(parse_png(&valid[..20]).is_err());
        assert!(parse_png(&valid[..28]).is_err());
        Ok(())
    }

    #[test]
    fn webp_reads_exif_orientation_and_resolution() -> TestResult {
        let exif = exif_tiff(Some(5), Some((72.0, 72.0)), Some(2));
        let webp = webp_rgba(2, 2, &[0u8; 16], Some(&exif))?;
        let meta = parse_webp(&webp)?;
        assert_eq!(meta.orientation, 5);
        assert_eq!((meta.dpi_x, meta.dpi_y), (72.0, 72.0));

        let plain = webp_rgba(2, 2, &[0u8; 16], None)?;
        let meta = parse_webp(&plain)?;
        assert_eq!(meta.orientation, 1);
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        Ok(())
    }

    #[test]
    fn webp_rejects_invalid_headers_or_truncated_chunks() {
        assert!(parse_webp(b"").is_err());
        assert!(parse_webp(b"RIFF\0\0\0\0WAVE").is_err());
        assert!(parse_webp(b"RIFF\x20\x00\x00\x00WEBPVP8L\x10\x00\x00\x00ab").is_err());
    }

    #[test]
    fn bmp_reads_resolution_from_pixels_per_metre() -> TestResult {
        let mut bmp = bmp_rgb(2, 2, &[10u8; 12])?;
        patch_bmp_dpi(&mut bmp, (100, 200))?;
        let meta = parse_bmp(&bmp)?;
        assert_eq!(meta.orientation, 1);
        assert_close(meta.dpi_x, 100.0, 0.05);
        assert_close(meta.dpi_y, 200.0, 0.05);

        // Zero density fields mean "not specified" and fall back to 96 DPI.
        let mut zero = bmp_rgb(2, 2, &[10u8; 12])?;
        patch_bmp_dpi(&mut zero, (0, 0))?;
        let meta = parse_bmp(&zero)?;
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));

        // One usable axis is replicated onto the other.
        patch_bmp_dpi(&mut zero, (300, 0))?;
        let meta = parse_bmp(&zero)?;
        assert_close(meta.dpi_x, 300.0, 0.05);
        assert_close(meta.dpi_y, 300.0, 0.05);
        Ok(())
    }

    #[test]
    fn bmp_rejects_truncated_or_invalid_headers() -> TestResult {
        assert!(parse_bmp(b"").is_err());
        assert!(parse_bmp(b"BM").is_err());
        let mut header = vec![0u8; 54];
        header[0] = b'B';
        header[1] = b'M';
        assert!(parse_bmp(&header).is_err()); // header size 0

        header[14..18].copy_from_slice(&40u32.to_le_bytes());
        header[18..22].copy_from_slice(&0i32.to_le_bytes()); // zero width
        header[22..26].copy_from_slice(&2i32.to_le_bytes());
        assert!(parse_bmp(&header).is_err());

        header[18..22].copy_from_slice(&2i32.to_le_bytes());
        header[22..26].copy_from_slice(&0i32.to_le_bytes()); // zero height
        assert!(parse_bmp(&header).is_err());

        header[22..26].copy_from_slice(&2i32.to_le_bytes());
        header[14..18].copy_from_slice(&20u32.to_le_bytes()); // unsupported header size
        assert!(parse_bmp(&header).is_err());

        // BITMAPCOREHEADER (size 12) is accepted without resolution metadata.
        let mut core = vec![0u8; 26];
        core[0] = b'B';
        core[1] = b'M';
        core[14..18].copy_from_slice(&12u32.to_le_bytes());
        core[18..20].copy_from_slice(&2u16.to_le_bytes());
        core[20..22].copy_from_slice(&3u16.to_le_bytes());
        let meta = parse_bmp(&core)?;
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));

        core[18..20].copy_from_slice(&0u16.to_le_bytes());
        assert!(parse_bmp(&core).is_err());
        Ok(())
    }

    #[test]
    fn tiff_reads_orientation_resolution_and_unit() -> TestResult {
        let le = exif_tiff(Some(6), Some((300.0, 150.0)), Some(2));
        let meta = parse_tiff(&le)?;
        assert_eq!(meta.orientation, 6);
        assert_eq!((meta.dpi_x, meta.dpi_y), (300.0, 150.0));

        let cm = exif_tiff(Some(8), Some((118.11, 59.055)), Some(3));
        let meta = parse_tiff(&cm)?;
        assert_eq!(meta.orientation, 8);
        assert_close(meta.dpi_x, 300.0, 0.01);
        assert_close(meta.dpi_y, 150.0, 0.01);

        let none_unit = exif_tiff(Some(3), Some((300.0, 300.0)), Some(1));
        let meta = parse_tiff(&none_unit)?;
        assert_eq!(
            (meta.orientation, meta.dpi_x, meta.dpi_y),
            (3, DEFAULT_DPI, DEFAULT_DPI)
        );

        let unit_only = exif_tiff(None, None, Some(2));
        let meta = parse_tiff(&unit_only)?;
        assert_eq!(
            (meta.orientation, meta.dpi_x, meta.dpi_y),
            (1, DEFAULT_DPI, DEFAULT_DPI)
        );

        let resolution_only = exif_tiff(None, Some((300.0, 300.0)), None);
        let meta = parse_tiff(&resolution_only)?;
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));

        // Big-endian IFD0 with a single orientation SHORT tag (value 6).
        let mut be = Vec::new();
        be.extend_from_slice(b"MM");
        be.extend_from_slice(&42u16.to_be_bytes());
        be.extend_from_slice(&8u32.to_be_bytes());
        be.extend_from_slice(&1u16.to_be_bytes());
        be.extend_from_slice(&0x0112u16.to_be_bytes());
        be.extend_from_slice(&3u16.to_be_bytes());
        be.extend_from_slice(&1u32.to_be_bytes());
        be.extend_from_slice(&6u16.to_be_bytes());
        be.extend_from_slice(&[0, 0]);
        be.extend_from_slice(&0u32.to_be_bytes());
        let meta = parse_tiff(&be)?;
        assert_eq!(meta.orientation, 6);
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        Ok(())
    }

    #[test]
    fn tiff_tolerates_truncated_or_malformed_ifd_data() -> TestResult {
        assert!(parse_tiff(b"").is_err());
        assert!(parse_tiff(b"XX*\0\x08\0\0\0").is_err());
        // A truncated classic header still carries the right magic; metadata
        // falls back to defaults and the decoder rejects the file later.
        let meta = parse_tiff(b"II*\0")?;
        assert_eq!(
            (meta.orientation, meta.dpi_x, meta.dpi_y),
            (1, DEFAULT_DPI, DEFAULT_DPI)
        );

        // Valid header with a missing IFD falls back to defaults.
        let meta = parse_tiff(b"II*\0\x08\0\0\0")?;
        assert_eq!(
            (meta.orientation, meta.dpi_x, meta.dpi_y),
            (1, DEFAULT_DPI, DEFAULT_DPI)
        );

        // Out-of-range IFD offset is ignored.
        let meta = parse_tiff(b"II*\0\xFF\xFF\xFF\x7F")?;
        assert_eq!(meta.orientation, 1);

        // BigTIFF magic is recognized, but metadata defaults and the decoder
        // decides whether the pixel data is supported.
        let meta = parse_tiff(b"II+\0\x08\0\0\0\x08\0")?;
        assert_eq!(meta.orientation, 1);
        assert_eq!((meta.dpi_x, meta.dpi_y), (DEFAULT_DPI, DEFAULT_DPI));
        Ok(())
    }

    #[test]
    fn tiff_rational_with_zero_denominator_is_ignored() -> TestResult {
        // Little-endian IFD0 with XResolution = 300/0, YResolution = 150/1,
        // and ResolutionUnit = inches.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&3u16.to_le_bytes());
        let extras_start: u32 = 8 + 2 + 3 * 12 + 4;
        // XResolution -> offset extras_start (numerator 300, denominator 0)
        bytes.extend_from_slice(&0x011Au16.to_le_bytes());
        bytes.extend_from_slice(&5u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&extras_start.to_le_bytes());
        // YResolution -> offset extras_start + 8 (150 / 1)
        bytes.extend_from_slice(&0x011Bu16.to_le_bytes());
        bytes.extend_from_slice(&5u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(extras_start + 8).to_le_bytes());
        // ResolutionUnit = 2 (inch)
        bytes.extend_from_slice(&0x0128u16.to_le_bytes());
        bytes.extend_from_slice(&3u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&300u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&150u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());

        let meta = parse_tiff(&bytes)?;
        assert_eq!(meta.orientation, 1);
        assert_eq!((meta.dpi_x, meta.dpi_y), (150.0, 150.0));
        Ok(())
    }

    #[test]
    fn dpi_normalization_handles_missing_and_invalid_axes() {
        assert_eq!(normalize_dpi_pair(300.0, 150.0), Some((300.0, 150.0)));
        assert_eq!(normalize_dpi_pair(300.0, 0.0), Some((300.0, 300.0)));
        assert_eq!(normalize_dpi_pair(0.0, 150.0), Some((150.0, 150.0)));
        assert_eq!(normalize_dpi_pair(f64::NAN, 150.0), Some((150.0, 150.0)));
        assert_eq!(normalize_dpi_pair(f64::INFINITY, -5.0), None);
        assert_eq!(normalize_dpi_pair(0.5, 0.5), None);
        assert_eq!(normalize_dpi_pair(0.0, 0.0), None);
        assert_eq!(normalize_dpi_pair(2_000_000.0, 2_000_000.0), None);
    }
}

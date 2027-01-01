//! PDF compression: image downsampling and JPEG re-encoding, Flate stream
//! compression, optional metadata stripping, and unused-object removal.
//!
//! Everything that can fail for a single image (unsupported filter, mask,
//! colour space, or corrupt data) is isolated to that image: it is left as-is
//! and reported in [`CompressReport::warnings`]. The only hard failures are
//! unreadable inputs, I/O errors, and cancellation.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::engine::{check_cancelled, ensure_output_not_input, load_pages, PageEntry};
use crate::error::PdfError;
use crate::fsutil::atomic_write;
use crate::ProgressCallback;

const POINTS_PER_INCH: f64 = 72.0;
/// Maximum nesting depth of Form XObjects whose content is inspected.
const MAX_FORM_DEPTH: usize = 16;
/// Maximum difference between the R, G, and B channels of a pixel for the
/// pixel to count as visually gray.
const GRAY_TOLERANCE: u8 = 2;
/// Relative tolerance when comparing an image's effective DPI with the target.
const DPI_EPSILON: f64 = 1e-6;
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const KEPT_ORIGINAL_WARNING: &str = "this file cannot be compressed further";

/// Tunable compression settings for one level.
///
/// All per-level tuning lives in this struct and the three constants below.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LevelSettings {
    /// Images drawn above this effective DPI are downsampled to it; images at
    /// or below it are left completely untouched.
    target_dpi: f64,
    /// JPEG quality used when re-encoding processed images.
    jpeg_quality: u8,
    /// Remove XMP metadata streams and page thumbnails.
    strip_metadata: bool,
    /// Convert colour images whose pixels are visually gray to grayscale.
    convert_grayscale: bool,
}

/// Light: 200 DPI, JPEG quality 85, Flate streams, remove unused objects.
const LIGHT_SETTINGS: LevelSettings = LevelSettings {
    target_dpi: 200.0,
    jpeg_quality: 85,
    strip_metadata: false,
    convert_grayscale: false,
};

/// Medium: Light plus 150 DPI, JPEG quality 70, and metadata stripping.
const MEDIUM_SETTINGS: LevelSettings = LevelSettings {
    target_dpi: 150.0,
    jpeg_quality: 70,
    strip_metadata: true,
    convert_grayscale: false,
};

/// Strong: Medium plus 100 DPI, JPEG quality 55, and grayscale conversion.
const STRONG_SETTINGS: LevelSettings = LevelSettings {
    target_dpi: 100.0,
    jpeg_quality: 55,
    strip_metadata: true,
    convert_grayscale: true,
};

/// Compression strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressLevel {
    /// 200 DPI target, JPEG quality 85, Flate streams, unused objects removed.
    Light,
    /// 150 DPI target, JPEG quality 70, plus XMP metadata and thumbnail removal.
    Medium,
    /// 100 DPI target, JPEG quality 55, plus grayscale conversion of visually gray images.
    Strong,
}

impl CompressLevel {
    const fn settings(self) -> LevelSettings {
        match self {
            Self::Light => LIGHT_SETTINGS,
            Self::Medium => MEDIUM_SETTINGS,
            Self::Strong => STRONG_SETTINGS,
        }
    }
}

/// Outcome of [`compress`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompressReport {
    /// Size of the input file in bytes.
    pub original_size: u64,
    /// Size of the written output file, or `original_size` when the original
    /// was kept.
    pub new_size: u64,
    /// Percentage of bytes saved, between `0.0` and `100.0`.
    pub saved_percent: f64,
    /// Image XObjects that were re-encoded and replaced by a smaller stream.
    pub images_processed: u32,
    /// Image XObjects that were left untouched; each has a reason in `warnings`.
    pub images_skipped: u32,
    /// `true` when the compressed file was not smaller than the input, so no
    /// output was written and the original is untouched.
    pub kept_original: bool,
    /// Human-readable reasons for skipped images, plus the kept-original notice.
    pub warnings: Vec<String>,
}

/// Compresses `input` into `output` at the requested `level`.
///
/// Image XObjects reachable from any page (including images drawn inside Form
/// XObjects) are inspected once per object. An image drawn above the level's
/// target effective DPI is decoded, downsampled with Lanczos3, re-encoded as
/// JPEG (grayscale at [`CompressLevel::Strong`] when the pixels are visually
/// gray), and written back only when the new stream is smaller than the old
/// one. Images at or below the target DPI are kept untouched.
///
/// Images with masks (`/SMask`, `/Mask`, `/ImageMask`), unsupported codecs
/// (JPX/JPEG 2000, JBIG2, CCITT), indexed or ICCBased colour spaces, missing
/// dimensions, non-8-bit samples, or undecodable data are skipped and listed in
/// [`CompressReport::warnings`]; they never fail the operation. Uncompressed
/// streams are Flate-compressed, unreferenced objects are removed, and at
/// Medium and Strong XMP metadata (`/Metadata`) and page thumbnails (`/Thumb`)
/// are stripped. The output is written with object streams and cross-reference
/// streams (PDF 1.5).
///
/// If the serialized result is not smaller than the original file, nothing is
/// written: `kept_original` is `true`, `new_size == original_size`,
/// `saved_percent == 0.0`, and the warning `"this file cannot be compressed
/// further"` is added. The input file is never modified and an `output` equal
/// to `input` is rejected with `IO` (`InvalidInput` kind).
///
/// Progress is reported as `(0, total)` before image processing and then
/// `(current, total)` as each candidate image finishes, where `total` is the
/// number of images that passed the static skip rules. Decoding and encoding
/// run on a bounded Rayon pool with one worker thread per CPU (at most the
/// number of candidate images), so at most one decoded image per worker is in
/// memory at a time. Cancellation is checked before starting, per discovered
/// page, before each image, between images, and before writing; cancellation
/// returns `CANCELLED` and leaves no output or temporary file.
pub fn compress(
    input: &Path,
    level: CompressLevel,
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<CompressReport, PdfError> {
    ensure_output_not_input(&[input], output)?;
    check_cancelled(cancel)?;
    let (mut document, pages) = load_pages(input)?;
    let original_size = fs::metadata(input)?.len();
    check_cancelled(cancel)?;
    let settings = level.settings();

    let (images, mut warnings) = discover_images(&document, &pages, cancel)?;
    let (jobs, mut skipped) = plan_jobs(&document, &images, &settings, &mut warnings);
    let total = u32::try_from(jobs.len()).map_err(|_| PdfError::InvalidInput {
        reason: "too many images",
    })?;

    progress(0, total);
    check_cancelled(cancel)?;
    let outcomes = run_jobs(&jobs, &settings, progress, cancel, total)?;
    let processed = apply_outcomes(&mut document, &jobs, outcomes, &mut skipped, &mut warnings);

    if settings.strip_metadata {
        strip_metadata(&mut document);
    }
    compress_streams(&mut document);
    retain_reachable(&mut document);
    check_cancelled(cancel)?;

    let bytes = serialize(&mut document)?;
    check_cancelled(cancel)?;
    let new_size = bytes.len() as u64;
    if new_size >= original_size {
        push_warning(&mut warnings, KEPT_ORIGINAL_WARNING.to_owned());
        return Ok(CompressReport {
            original_size,
            new_size: original_size,
            saved_percent: 0.0,
            images_processed: processed,
            images_skipped: skipped,
            kept_original: true,
            warnings,
        });
    }

    atomic_write(output, &bytes)?;
    let saved_percent = if original_size == 0 {
        0.0
    } else {
        ((original_size - new_size) as f64 / original_size as f64) * 100.0
    };
    Ok(CompressReport {
        original_size,
        new_size,
        saved_percent,
        images_processed: processed,
        images_skipped: skipped,
        kept_original: false,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// Image discovery: page/form resources and content-stream drawing transforms
// ---------------------------------------------------------------------------

/// Row-vector PDF matrix `[a b c d e f]`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
type Matrix = [f64; 6];

#[derive(Debug, Clone, Copy, Default)]
struct ImageUse {
    drawn: bool,
    max_width_pt: f64,
    max_height_pt: f64,
}

struct UsageWalker<'a> {
    document: &'a Document,
    images: BTreeMap<ObjectId, ImageUse>,
    warnings: Vec<String>,
    active_forms: HashSet<ObjectId>,
}

impl<'a> UsageWalker<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            document,
            images: BTreeMap::new(),
            warnings: Vec::new(),
            active_forms: HashSet::new(),
        }
    }

    fn warn(&mut self, message: String) {
        push_warning(&mut self.warnings, message);
    }

    fn walk_page(&mut self, page_id: ObjectId) {
        let document = self.document;
        let Some(resources) = page_resources(document, page_id) else {
            return;
        };
        let mut visited_forms = HashSet::new();
        self.scan_resources(resources, &mut visited_forms, 0);
        let content = document.get_page_content(page_id);
        self.walk_content(&content, Some(resources), IDENTITY, 0);
    }

    /// Finds every Image XObject reachable through `/XObject` resources,
    /// descending into Form XObjects that carry their own resources.
    fn scan_resources(
        &mut self,
        resources: &'a Dictionary,
        visited_forms: &mut HashSet<ObjectId>,
        depth: usize,
    ) {
        if depth > MAX_FORM_DEPTH {
            return;
        }
        let document = self.document;
        for (_name, id) in xobject_entries(document, resources) {
            let Some(stream) = object_stream(document, id) else {
                continue;
            };
            match subtype_name(stream) {
                Some(b"Image") => {
                    self.images.entry(id).or_default();
                }
                Some(b"Form") if visited_forms.insert(id) => {
                    if let Some(form_stream) = object_stream(document, id) {
                        if let Some(own) = own_resources(document, &form_stream.dict) {
                            self.scan_resources(own, visited_forms, depth + 1);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Walks one content stream, tracking the CTM through `q`, `Q`, and `cm`,
    /// and records the largest drawn size of every image XObject it paints.
    fn walk_content(
        &mut self,
        content: &[u8],
        resources: Option<&'a Dictionary>,
        base: Matrix,
        depth: usize,
    ) {
        if depth > MAX_FORM_DEPTH {
            return;
        }
        let document = self.document;
        let mut ctm = base;
        let mut stack: Vec<Matrix> = Vec::new();
        let mut parse_failed = false;
        for operation in Content::decode_iter(content) {
            let Ok(operation) = operation else {
                parse_failed = true;
                break;
            };
            match operation.operator.as_str() {
                "q" => stack.push(ctm),
                "Q" => {
                    if let Some(previous) = stack.pop() {
                        ctm = previous;
                    }
                }
                "cm" => {
                    if let Some(matrix) = matrix_from_operands(&operation.operands) {
                        ctm = multiply(matrix, ctm);
                    }
                }
                "Do" => {
                    let Some(name) = operation
                        .operands
                        .first()
                        .and_then(|object| object.as_name().ok())
                    else {
                        continue;
                    };
                    let Some(resources) = resources else {
                        continue;
                    };
                    let Some(id) = lookup_xobject(document, resources, name) else {
                        continue;
                    };
                    let Some(stream) = object_stream(document, id) else {
                        continue;
                    };
                    match subtype_name(stream) {
                        Some(b"Image") => {
                            let width = ctm[0].hypot(ctm[1]);
                            let height = ctm[2].hypot(ctm[3]);
                            if width > 0.0
                                && height > 0.0
                                && width.is_finite()
                                && height.is_finite()
                            {
                                let usage = self.images.entry(id).or_default();
                                usage.drawn = true;
                                usage.max_width_pt = usage.max_width_pt.max(width);
                                usage.max_height_pt = usage.max_height_pt.max(height);
                            }
                        }
                        Some(b"Form") => self.walk_form(id, stream, resources, ctm, depth),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if parse_failed {
            self.warn(
                "a content stream could not be fully parsed; some image display sizes may be unknown"
                    .to_owned(),
            );
        }
    }

    fn walk_form(
        &mut self,
        id: ObjectId,
        stream: &'a Stream,
        parent_resources: &'a Dictionary,
        parent_ctm: Matrix,
        depth: usize,
    ) {
        if depth >= MAX_FORM_DEPTH || !self.active_forms.insert(id) {
            return;
        }
        let document = self.document;
        let form_ctm = multiply(dictionary_matrix(document, &stream.dict), parent_ctm);
        let form_resources = own_resources(document, &stream.dict).unwrap_or(parent_resources);
        match stream.decompressed_content() {
            Ok(content) => self.walk_content(&content, Some(form_resources), form_ctm, depth + 1),
            Err(_) => self.warn(format!(
                "form XObject {} could not be decoded; images drawn inside it keep their original size",
                id.0
            )),
        }
        self.active_forms.remove(&id);
    }
}

fn discover_images(
    document: &Document,
    pages: &[PageEntry],
    cancel: &Arc<AtomicBool>,
) -> Result<(BTreeMap<ObjectId, ImageUse>, Vec<String>), PdfError> {
    let mut walker = UsageWalker::new(document);
    for page in pages {
        check_cancelled(cancel)?;
        walker.walk_page(page.id);
    }
    Ok((walker.images, walker.warnings))
}

/// Resolves indirect references up to a small depth.
fn resolve_object<'a>(document: &'a Document, mut object: &'a Object) -> &'a Object {
    for _ in 0..16 {
        match object {
            Object::Reference(id) => match document.objects.get(id) {
                Some(next) => object = next,
                None => return object,
            },
            _ => return object,
        }
    }
    object
}

fn deref_dictionary<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    match resolve_object(document, object) {
        Object::Dictionary(dictionary) => Some(dictionary),
        Object::Stream(stream) => Some(&stream.dict),
        _ => None,
    }
}

fn object_stream(document: &Document, id: ObjectId) -> Option<&Stream> {
    match document.objects.get(&id) {
        Some(Object::Stream(stream)) => Some(stream),
        _ => None,
    }
}

fn subtype_name(stream: &Stream) -> Option<&[u8]> {
    stream.dict.get(b"Subtype").ok()?.as_name().ok()
}

/// Nearest `/Resources` dictionary on the page or one of its `/Pages` ancestors.
fn page_resources(document: &Document, page_id: ObjectId) -> Option<&Dictionary> {
    let mut node = document.get_dictionary(page_id).ok()?;
    let mut seen = HashSet::new();
    loop {
        if let Ok(object) = node.get(b"Resources") {
            if let Some(dictionary) = deref_dictionary(document, object) {
                return Some(dictionary);
            }
        }
        let parent_id = node.get(b"Parent").and_then(Object::as_reference).ok()?;
        if !seen.insert(parent_id) {
            return None;
        }
        node = document.get_dictionary(parent_id).ok()?;
    }
}

fn own_resources<'a>(document: &'a Document, dictionary: &'a Dictionary) -> Option<&'a Dictionary> {
    let object = dictionary.get(b"Resources").ok()?;
    match resolve_object(document, object) {
        Object::Dictionary(resources) => Some(resources),
        _ => None,
    }
}

fn xobject_entries<'a>(
    document: &'a Document,
    resources: &'a Dictionary,
) -> Vec<(&'a [u8], ObjectId)> {
    let mut entries = Vec::new();
    let Ok(object) = resources.get(b"XObject") else {
        return entries;
    };
    let Some(dictionary) = deref_dictionary(document, object) else {
        return entries;
    };
    for (name, value) in dictionary.iter() {
        if let Ok(id) = value.as_reference() {
            entries.push((name.as_slice(), id));
        }
    }
    entries
}

fn lookup_xobject<'a>(
    document: &'a Document,
    resources: &'a Dictionary,
    name: &[u8],
) -> Option<ObjectId> {
    let object = resources.get(b"XObject").ok()?;
    let dictionary = deref_dictionary(document, object)?;
    dictionary.get(name).ok()?.as_reference().ok()
}

fn matrix_from_operands(operands: &[Object]) -> Option<Matrix> {
    if operands.len() < 6 {
        return None;
    }
    let mut matrix = [0.0; 6];
    for (slot, object) in matrix.iter_mut().zip(operands.iter().take(6)) {
        *slot = object.as_float_f64().ok()?;
    }
    Some(matrix)
}

fn dictionary_matrix(document: &Document, dictionary: &Dictionary) -> Matrix {
    let Ok(object) = dictionary.get(b"Matrix") else {
        return IDENTITY;
    };
    let Ok(array) = resolve_object(document, object).as_array() else {
        return IDENTITY;
    };
    if array.len() < 6 {
        return IDENTITY;
    }
    let mut matrix = [0.0; 6];
    for (slot, object) in matrix.iter_mut().zip(array.iter().take(6)) {
        match resolve_object(document, object).as_float_f64() {
            Ok(value) => *slot = value,
            Err(_) => return IDENTITY,
        }
    }
    matrix
}

/// Composes two PDF matrices (`first` applied before `second` in row-vector order).
fn multiply(first: Matrix, second: Matrix) -> Matrix {
    [
        first[0] * second[0] + first[1] * second[2],
        first[0] * second[1] + first[1] * second[3],
        first[2] * second[0] + first[3] * second[2],
        first[2] * second[1] + first[3] * second[3],
        first[4] * second[0] + first[5] * second[2] + second[4],
        first[4] * second[1] + first[5] * second[3] + second[5],
    ]
}

// ---------------------------------------------------------------------------
// Image inspection and decoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorKind {
    Gray,
    Rgb,
    Cmyk,
}

impl ColorKind {
    fn components(self) -> usize {
        match self {
            Self::Gray => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Encoding {
    Jpeg,
    Raw { filtered: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImageSpec {
    width: u32,
    height: u32,
    encoding: Encoding,
    color: ColorKind,
    invert: bool,
}

/// Checks an image XObject dictionary against the supported subset and
/// returns the reason it must be skipped, if any.
fn inspect_image(dict: &Dictionary) -> Result<ImageSpec, String> {
    if dict
        .get(b"ImageMask")
        .ok()
        .and_then(|object| object.as_bool().ok())
        .unwrap_or(false)
    {
        return Err("image is a stencil mask (/ImageMask)".to_owned());
    }
    if has_value(dict, b"SMask") {
        return Err("image has a transparency mask (/SMask)".to_owned());
    }
    if has_value(dict, b"Mask") {
        return Err("image has a mask (/Mask)".to_owned());
    }

    let width = positive_dimension(dict, b"Width")?;
    let height = positive_dimension(dict, b"Height")?;
    let filters = filter_names(dict)?;
    let encoding = classify_filters(&filters)?;
    let color = parse_color_space(dict)?;
    let bits = match dict.get(b"BitsPerComponent") {
        Ok(object) if !object.is_null() => object
            .as_i64()
            .map_err(|_| "image has an invalid /BitsPerComponent".to_owned())?,
        _ => 8,
    };
    if bits != 8 {
        return Err(format!(
            "{bits}-bit samples are not supported (only 8 bits per component)"
        ));
    }
    let invert = decode_inverts(dict, color.components())?;
    Ok(ImageSpec {
        width,
        height,
        encoding,
        color,
        invert,
    })
}

fn has_value(dict: &Dictionary, key: &[u8]) -> bool {
    match dict.get(key) {
        Ok(Object::Null) | Err(_) => false,
        Ok(_) => true,
    }
}

fn positive_dimension(dict: &Dictionary, key: &[u8]) -> Result<u32, String> {
    let label = if key == b"Width" { "Width" } else { "Height" };
    let value = dict
        .get(key)
        .map_err(|_| format!("image is missing /{label}"))?;
    let number = value
        .as_i64()
        .map_err(|_| format!("image has an invalid /{label}"))?;
    match u32::try_from(number) {
        Ok(value) if value > 0 => Ok(value),
        _ => Err(format!("image has an invalid /{label}")),
    }
}

fn filter_names(dict: &Dictionary) -> Result<Vec<Vec<u8>>, String> {
    match dict.get(b"Filter") {
        Err(_) | Ok(Object::Null) => Ok(Vec::new()),
        Ok(Object::Name(name)) => Ok(vec![name.clone()]),
        Ok(Object::Array(items)) => {
            let mut names = Vec::with_capacity(items.len());
            for item in items {
                let name = item
                    .as_name()
                    .map_err(|_| "image has an invalid /Filter array".to_owned())?;
                names.push(name.to_vec());
            }
            Ok(names)
        }
        Ok(_) => Err("image has an invalid /Filter entry".to_owned()),
    }
}

fn is_general_filter(name: &[u8]) -> bool {
    matches!(
        name,
        b"FlateDecode"
            | b"Fl"
            | b"LZWDecode"
            | b"LZW"
            | b"RunLengthDecode"
            | b"RL"
            | b"ASCII85Decode"
            | b"A85"
            | b"ASCIIHexDecode"
            | b"AHx"
    )
}

fn classify_filters(filters: &[Vec<u8>]) -> Result<Encoding, String> {
    let Some(last) = filters.last() else {
        return Ok(Encoding::Raw { filtered: false });
    };
    match last.as_slice() {
        b"DCTDecode" | b"DCT" => {
            if filters.len() == 1 {
                Ok(Encoding::Jpeg)
            } else {
                Err(format!(
                    "unsupported filter chain ending in /{} (only a single /DCTDecode is supported)",
                    String::from_utf8_lossy(last)
                ))
            }
        }
        b"JPXDecode" | b"JPX" => Err("JPX/JPEG 2000 images are not supported".to_owned()),
        b"JBIG2Decode" => Err("JBIG2 images are not supported".to_owned()),
        b"CCITTFaxDecode" | b"CCF" => {
            Err("CCITT fax (CCITTFaxDecode) images are not supported".to_owned())
        }
        _ => {
            for name in filters {
                if !is_general_filter(name) {
                    return Err(format!(
                        "unsupported image filter /{}",
                        String::from_utf8_lossy(name)
                    ));
                }
            }
            Ok(Encoding::Raw { filtered: true })
        }
    }
}

fn parse_color_space(dict: &Dictionary) -> Result<ColorKind, String> {
    let value = dict
        .get(b"ColorSpace")
        .map_err(|_| "image is missing /ColorSpace".to_owned())?;
    match value {
        Object::Name(name) => color_from_name(name),
        Object::Array(items) => {
            let Some(first) = items.first() else {
                return Err("image has an empty /ColorSpace array".to_owned());
            };
            let name = first
                .as_name()
                .map_err(|_| "image has an invalid /ColorSpace array".to_owned())?;
            match name {
                b"ICCBased" => {
                    Err("ICCBased (ICC profile) color spaces are not supported".to_owned())
                }
                b"Indexed" | b"I" => Err("indexed color spaces are not supported".to_owned()),
                b"DeviceGray" | b"G" => Ok(ColorKind::Gray),
                b"DeviceRGB" | b"RGB" => Ok(ColorKind::Rgb),
                b"DeviceCMYK" | b"CMYK" => Ok(ColorKind::Cmyk),
                other => Err(format!(
                    "unsupported color space /{}",
                    String::from_utf8_lossy(other)
                )),
            }
        }
        Object::Reference(_) => Err("indirect /ColorSpace values are not supported".to_owned()),
        _ => Err("image has an invalid /ColorSpace".to_owned()),
    }
}

fn color_from_name(name: &[u8]) -> Result<ColorKind, String> {
    match name {
        b"DeviceGray" | b"G" => Ok(ColorKind::Gray),
        b"DeviceRGB" | b"RGB" => Ok(ColorKind::Rgb),
        b"DeviceCMYK" | b"CMYK" => Ok(ColorKind::Cmyk),
        b"Indexed" | b"I" => Err("indexed color spaces are not supported".to_owned()),
        b"Pattern" => Err("pattern color spaces are not supported".to_owned()),
        other => Err(format!(
            "unsupported color space /{}",
            String::from_utf8_lossy(other)
        )),
    }
}

fn decode_inverts(dict: &Dictionary, components: usize) -> Result<bool, String> {
    let object = match dict.get(b"Decode") {
        Err(_) | Ok(Object::Null) => return Ok(false),
        Ok(object) => object,
    };
    let items = object
        .as_array()
        .map_err(|_| "image has an invalid /Decode array".to_owned())?;
    if items.len() != components * 2 {
        return Err("image has an unsupported /Decode array".to_owned());
    }
    let mut saw_default = false;
    let mut saw_inverted = false;
    for pair in items.as_chunks::<2>().0 {
        let low = pair[0]
            .as_float_f64()
            .map_err(|_| "image has an invalid /Decode array".to_owned())?;
        let high = pair[1]
            .as_float_f64()
            .map_err(|_| "image has an invalid /Decode array".to_owned())?;
        if low.abs() < 1e-6 && (high - 1.0).abs() < 1e-6 {
            saw_default = true;
        } else if (low - 1.0).abs() < 1e-6 && high.abs() < 1e-6 {
            saw_inverted = true;
        } else {
            return Err("image has an unsupported /Decode range".to_owned());
        }
    }
    if saw_default && saw_inverted {
        return Err("per-component /Decode ranges are not supported".to_owned());
    }
    Ok(saw_inverted)
}

fn decode_image(stream: &Stream, spec: &ImageSpec) -> Result<DynamicImage, String> {
    match spec.encoding {
        Encoding::Jpeg => {
            let mut decoded =
                image::load_from_memory_with_format(&stream.content, ImageFormat::Jpeg)
                    .map_err(|error| format!("JPEG decode failed: {error}"))?;
            if spec.invert && spec.color != ColorKind::Cmyk {
                decoded = invert_dynamic(decoded);
            }
            Ok(decoded)
        }
        Encoding::Raw { filtered } => {
            let data = if filtered {
                stream
                    .decompressed_content()
                    .map_err(|error| format!("stream decoding failed: {error}"))?
            } else {
                stream.content.clone()
            };
            raw_samples_to_image(spec, data)
        }
    }
}

fn invert_dynamic(image: DynamicImage) -> DynamicImage {
    if matches!(image, DynamicImage::ImageLuma8(_)) {
        let mut buffer = image.into_luma8();
        for pixel in buffer.pixels_mut() {
            pixel.0[0] = 255 - pixel.0[0];
        }
        DynamicImage::ImageLuma8(buffer)
    } else {
        let mut buffer = image.into_rgb8();
        for pixel in buffer.pixels_mut() {
            let [red, green, blue] = &mut pixel.0;
            *red = 255 - *red;
            *green = 255 - *green;
            *blue = 255 - *blue;
        }
        DynamicImage::ImageRgb8(buffer)
    }
}

fn raw_samples_to_image(spec: &ImageSpec, mut data: Vec<u8>) -> Result<DynamicImage, String> {
    let width = usize::try_from(spec.width).map_err(|_| "image width is too large".to_owned())?;
    let height =
        usize::try_from(spec.height).map_err(|_| "image height is too large".to_owned())?;
    let expected = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(spec.color.components()))
        .ok_or_else(|| "image dimensions are too large".to_owned())?;
    if data.len() < expected {
        return Err(format!(
            "sample data is too short: expected {expected} bytes, found {}",
            data.len()
        ));
    }
    data.truncate(expected);

    match spec.color {
        ColorKind::Gray => {
            if spec.invert {
                for byte in &mut data {
                    *byte = 255 - *byte;
                }
            }
            let image = GrayImage::from_raw(spec.width, spec.height, data)
                .ok_or_else(|| "failed to build grayscale image".to_owned())?;
            Ok(DynamicImage::ImageLuma8(image))
        }
        ColorKind::Rgb => {
            if spec.invert {
                for byte in &mut data {
                    *byte = 255 - *byte;
                }
            }
            let image = RgbImage::from_raw(spec.width, spec.height, data)
                .ok_or_else(|| "failed to build RGB image".to_owned())?;
            Ok(DynamicImage::ImageRgb8(image))
        }
        ColorKind::Cmyk => {
            let mut rgb = Vec::with_capacity(expected / 4 * 3);
            for pixel in data.as_chunks::<4>().0 {
                let [cyan, magenta, yellow, black] = if spec.invert {
                    [
                        255 - pixel[0],
                        255 - pixel[1],
                        255 - pixel[2],
                        255 - pixel[3],
                    ]
                } else {
                    [pixel[0], pixel[1], pixel[2], pixel[3]]
                };
                let black = u16::from(black);
                for channel in [cyan, magenta, yellow] {
                    let value = (u16::from(channel) + black).min(255) as u8;
                    rgb.push(255 - value);
                }
            }
            let image = RgbImage::from_raw(spec.width, spec.height, rgb)
                .ok_or_else(|| "failed to build RGB image".to_owned())?;
            Ok(DynamicImage::ImageRgb8(image))
        }
    }
}

/// New pixel dimensions when an image is drawn above `target_dpi`; `None`
/// means it must not be resized (already at or below target, or unknown size).
fn resize_target(
    width: u32,
    height: u32,
    drawn: Option<(f64, f64)>,
    target_dpi: f64,
) -> Option<(u32, u32)> {
    let (width_pt, height_pt) = drawn?;
    if width_pt <= 0.0 || height_pt <= 0.0 || width == 0 || height == 0 {
        return None;
    }
    let dpi_x = f64::from(width) * POINTS_PER_INCH / width_pt;
    let dpi_y = f64::from(height) * POINTS_PER_INCH / height_pt;
    let effective = dpi_x.max(dpi_y);
    if !effective.is_finite() || effective <= target_dpi * (1.0 + DPI_EPSILON) {
        return None;
    }
    let scale = target_dpi / effective;
    let new_width = ((f64::from(width) * scale).round() as u32).clamp(1, width);
    let new_height = ((f64::from(height) * scale).round() as u32).clamp(1, height);
    if new_width == width && new_height == height {
        return None;
    }
    Some((new_width, new_height))
}

fn is_visually_gray(image: &RgbImage, tolerance: u8) -> bool {
    image.pixels().all(|pixel| {
        let [red, green, blue] = pixel.0;
        let high = red.max(green).max(blue);
        let low = red.min(green).min(blue);
        high - low <= tolerance
    })
}

// ---------------------------------------------------------------------------
// Parallel image processing
// ---------------------------------------------------------------------------

struct ImageJob {
    id: ObjectId,
    stream: Stream,
    drawn: Option<(f64, f64)>,
    /// Length of the image stream as stored in the input PDF.
    original_len: usize,
}

struct ProcessedImage {
    jpeg: Vec<u8>,
    width: u32,
    height: u32,
    gray: bool,
}

enum JobOutcome {
    Processed(ProcessedImage),
    Failed(String),
    Cancelled,
}

fn push_warning(warnings: &mut Vec<String>, message: String) {
    if !warnings.iter().any(|existing| existing == &message) {
        warnings.push(message);
    }
}

fn plan_jobs(
    document: &Document,
    images: &BTreeMap<ObjectId, ImageUse>,
    settings: &LevelSettings,
    warnings: &mut Vec<String>,
) -> (Vec<ImageJob>, u32) {
    let mut jobs = Vec::new();
    let mut skipped: u32 = 0;
    for (&id, usage) in images {
        let Some(stream) = object_stream(document, id) else {
            skipped = skipped.saturating_add(1);
            push_warning(
                warnings,
                format!("image {}: object is missing or not a stream; skipped", id.0),
            );
            continue;
        };
        let spec = match inspect_image(&stream.dict) {
            Ok(spec) => spec,
            Err(reason) => {
                skipped = skipped.saturating_add(1);
                push_warning(warnings, format!("image {}: {reason}; skipped", id.0));
                continue;
            }
        };
        let drawn = if usage.drawn && usage.max_width_pt > 0.0 && usage.max_height_pt > 0.0 {
            Some((usage.max_width_pt, usage.max_height_pt))
        } else {
            None
        };
        if let Some((width_pt, height_pt)) = drawn {
            let dpi_x = f64::from(spec.width) * POINTS_PER_INCH / width_pt;
            let dpi_y = f64::from(spec.height) * POINTS_PER_INCH / height_pt;
            let effective = dpi_x.max(dpi_y);
            if effective <= settings.target_dpi * (1.0 + DPI_EPSILON) {
                skipped = skipped.saturating_add(1);
                push_warning(
                    warnings,
                    format!(
                        "image {}: already at or below the target of {} DPI (about {:.0} DPI); kept original",
                        id.0, settings.target_dpi, effective
                    ),
                );
                continue;
            }
        }
        jobs.push(ImageJob {
            id,
            stream: stream.clone(),
            drawn,
            original_len: stream.content.len(),
        });
    }
    (jobs, skipped)
}

fn run_jobs(
    jobs: &[ImageJob],
    settings: &LevelSettings,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
    total: u32,
) -> Result<Vec<JobOutcome>, PdfError> {
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, jobs.len());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .thread_name(|index| format!("pdf-compress-{index}"))
        .build()
        .map_err(|error| {
            PdfError::Io(io::Error::other(format!(
                "failed to start compression workers: {error}"
            )))
        })?;
    let completed = AtomicU32::new(0);
    let progress_lock = Mutex::new(());
    let outcomes = pool.install(|| {
        jobs.par_iter()
            .map(|job| {
                if cancel.load(Ordering::SeqCst) {
                    return JobOutcome::Cancelled;
                }
                let outcome = match process_image(job, settings) {
                    Ok(image) => JobOutcome::Processed(image),
                    Err(reason) => JobOutcome::Failed(reason),
                };
                if cancel.load(Ordering::SeqCst) {
                    return JobOutcome::Cancelled;
                }
                let _guard = match progress_lock.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                let current = completed.fetch_add(1, Ordering::SeqCst).saturating_add(1);
                progress(current.min(total), total);
                outcome
            })
            .collect::<Vec<_>>()
    });
    check_cancelled(cancel)?;
    Ok(outcomes)
}

fn jpeg_error(error: image::ImageError) -> String {
    format!("JPEG encoding failed: {error}")
}

fn resize_luma(image: GrayImage, target: Option<(u32, u32)>) -> GrayImage {
    match target {
        Some((width, height)) => DynamicImage::ImageLuma8(image)
            .resize_exact(width, height, FilterType::Lanczos3)
            .into_luma8(),
        None => image,
    }
}

fn resize_rgb(image: RgbImage, target: Option<(u32, u32)>) -> RgbImage {
    match target {
        Some((width, height)) => DynamicImage::ImageRgb8(image)
            .resize_exact(width, height, FilterType::Lanczos3)
            .into_rgb8(),
        None => image,
    }
}

/// Decodes, optionally downsamples and converts to grayscale, and re-encodes
/// one image as JPEG. Only one decoded image buffer is live per call, and one
/// call runs per worker thread, so decoded memory is bounded by the worker
/// count.
fn process_image(job: &ImageJob, settings: &LevelSettings) -> Result<ProcessedImage, String> {
    let spec = inspect_image(&job.stream.dict)?;
    let decoded = decode_image(&job.stream, &spec)?;
    let target = resize_target(
        decoded.width(),
        decoded.height(),
        job.drawn,
        settings.target_dpi,
    );
    let mut jpeg = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, settings.jpeg_quality);
    let (width, height, gray) = match decoded {
        DynamicImage::ImageLuma8(luma) => {
            let luma = resize_luma(luma, target);
            let (width, height) = (luma.width(), luma.height());
            encoder.encode_image(&luma).map_err(jpeg_error)?;
            (width, height, true)
        }
        other => {
            let rgb = other.into_rgb8();
            if settings.convert_grayscale && is_visually_gray(&rgb, GRAY_TOLERANCE) {
                let luma = resize_luma(DynamicImage::ImageRgb8(rgb).into_luma8(), target);
                let (width, height) = (luma.width(), luma.height());
                encoder.encode_image(&luma).map_err(jpeg_error)?;
                (width, height, true)
            } else {
                let rgb = resize_rgb(rgb, target);
                let (width, height) = (rgb.width(), rgb.height());
                encoder.encode_image(&rgb).map_err(jpeg_error)?;
                (width, height, false)
            }
        }
    };
    Ok(ProcessedImage {
        jpeg,
        width,
        height,
        gray,
    })
}

fn apply_outcomes(
    document: &mut Document,
    jobs: &[ImageJob],
    outcomes: Vec<JobOutcome>,
    skipped: &mut u32,
    warnings: &mut Vec<String>,
) -> u32 {
    let mut processed: u32 = 0;
    for (job, outcome) in jobs.iter().zip(outcomes) {
        match outcome {
            JobOutcome::Cancelled => {}
            JobOutcome::Failed(reason) => {
                *skipped = (*skipped).saturating_add(1);
                push_warning(warnings, format!("image {}: {reason}; skipped", job.id.0));
            }
            JobOutcome::Processed(image) => {
                if image.jpeg.len() >= job.original_len {
                    *skipped = (*skipped).saturating_add(1);
                    push_warning(
                        warnings,
                        format!(
                            "image {}: re-encoded stream was not smaller ({} -> {} bytes); kept original",
                            job.id.0,
                            job.original_len,
                            image.jpeg.len()
                        ),
                    );
                    continue;
                }
                let Some(Object::Stream(stream)) = document.objects.get_mut(&job.id) else {
                    *skipped = (*skipped).saturating_add(1);
                    push_warning(
                        warnings,
                        format!("image {}: object is missing; kept original", job.id.0),
                    );
                    continue;
                };
                stream.dict.set("Width", i64::from(image.width));
                stream.dict.set("Height", i64::from(image.height));
                stream.dict.set("BitsPerComponent", 8_i64);
                stream.dict.set(
                    "ColorSpace",
                    Object::Name(if image.gray {
                        b"DeviceGray".to_vec()
                    } else {
                        b"DeviceRGB".to_vec()
                    }),
                );
                stream
                    .dict
                    .set("Filter", Object::Name(b"DCTDecode".to_vec()));
                stream.dict.remove(b"DecodeParms");
                stream.dict.remove(b"Decode");
                stream.set_content(image.jpeg);
                stream.allows_compression = false;
                processed = processed.saturating_add(1);
            }
        }
    }
    processed
}

// ---------------------------------------------------------------------------
// Document-level cleanup
// ---------------------------------------------------------------------------

/// Removes XMP metadata references and page thumbnails from every dictionary.
/// The now-unreferenced streams are removed later by [`retain_reachable`].
fn strip_metadata(document: &mut Document) {
    for object in document.objects.values_mut() {
        match object {
            Object::Dictionary(dictionary) => {
                dictionary.remove(b"Metadata");
                dictionary.remove(b"Thumb");
            }
            Object::Stream(stream) => {
                stream.dict.remove(b"Metadata");
                stream.dict.remove(b"Thumb");
            }
            _ => {}
        }
    }
}

/// Flate-compresses every uncompressed stream when doing so makes it smaller.
/// Streams that already carry a filter, XMP metadata streams, and structural
/// streams (XRef, ObjStm) are left alone. Compression is lossless, so skipped
/// and unsupported images with unfiltered raw samples benefit as well.
fn compress_streams(document: &mut Document) {
    for object in document.objects.values_mut() {
        let Object::Stream(stream) = object else {
            continue;
        };
        if !stream.allows_compression {
            continue;
        }
        match stream.dict.get(b"Filter") {
            Ok(Object::Null) => {
                stream.dict.remove(b"Filter");
            }
            Ok(_) => continue,
            Err(_) => {}
        }
        if excluded_from_flate(&stream.dict) {
            continue;
        }
        let _ = stream.compress();
    }
}

fn excluded_from_flate(dict: &Dictionary) -> bool {
    match dict.get(b"Type").and_then(Object::as_name) {
        Ok(name) => matches!(name, b"Metadata" | b"XRef" | b"ObjStm"),
        Err(_) => false,
    }
}

/// Keeps only objects reachable from the trailer (catalog, info dictionary,
/// and everything they reference) and drops the rest.
fn retain_reachable(document: &mut Document) {
    let mut reachable: HashSet<ObjectId> = HashSet::new();
    let mut stack: Vec<&Object> = document.trailer.iter().map(|(_, value)| value).collect();
    while let Some(value) = stack.pop() {
        match value {
            Object::Reference(id) => {
                if reachable.insert(*id) {
                    if let Some(object) = document.objects.get(id) {
                        stack.push(object);
                    }
                }
            }
            Object::Array(items) => stack.extend(items.iter()),
            Object::Dictionary(dictionary) => {
                stack.extend(dictionary.iter().map(|(_, value)| value));
            }
            Object::Stream(stream) => {
                stack.extend(stream.dict.iter().map(|(_, value)| value));
            }
            _ => {}
        }
    }
    drop(stack);
    document.objects.retain(|id, _| reachable.contains(id));
}

/// Serializes with object streams and cross-reference streams when available
/// (PDF 1.5), compressing non-stream objects at level 6.
fn serialize(document: &mut Document) -> Result<Vec<u8>, PdfError> {
    let options = SaveOptions::builder()
        .use_object_streams(true)
        .use_xref_streams(true)
        .compression_level(6)
        .build();
    let mut bytes = Vec::new();
    document
        .save_with_options(&mut bytes, options)
        .map_err(|error| {
            PdfError::Io(io::Error::other(format!(
                "failed to serialize PDF: {error}"
            )))
        })?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use image::{DynamicImage, ImageFormat};
    use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, SaveOptions, Stream};

    use super::{
        inspect_image, is_visually_gray, multiply, resize_target, ColorKind, CompressLevel,
        Encoding, ImageSpec, LevelSettings, IDENTITY, LIGHT_SETTINGS, MEDIUM_SETTINGS,
        STRONG_SETTINGS,
    };
    use crate::error::{ErrorCode, PdfError};
    use crate::test_support::{
        content_hash, deflate, dir_names, page_views, write_pdf, CompressFixture, PageSpec,
        PdfSpec, TempDir,
    };
    use crate::{compress, inspect_pdf, PdfStatus};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    // -----------------------------------------------------------------------
    // Fixture helpers
    // -----------------------------------------------------------------------

    fn noop(_: u32, _: u32) {}

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    /// Deterministic pseudo-random colour pixels: hard to compress and easy
    /// to tell apart by JPEG size at different resolutions and qualities.
    fn noise_rgb(width: u32, height: u32) -> Vec<u8> {
        let mut state: u32 = 0x1234_5678;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
        for _ in 0..width as usize * height as usize {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            pixels.push((state >> 24) as u8);
            pixels.push((state >> 16) as u8);
            pixels.push((state >> 8) as u8);
        }
        pixels
    }

    /// Deterministic grayscale pixels stored as RGB (R == G == B).
    fn visually_gray_rgb(width: u32, height: u32) -> Vec<u8> {
        let mut state: u32 = 0x9E37_79B9;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
        for _ in 0..width as usize * height as usize {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let value = (state >> 24) as u8;
            pixels.extend_from_slice(&[value, value, value]);
        }
        pixels
    }

    fn encode_test_jpeg(
        width: u32,
        height: u32,
        quality: u8,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality);
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                ((x * 37 + y * 11) % 256) as u8,
                ((x * 13 + y * 53) % 256) as u8,
                ((x * 71 + y * 7) % 256) as u8,
            ])
        });
        encoder.encode_image(&image)?;
        Ok(bytes)
    }

    fn rgb_entries(width: i64, height: i64) -> Dictionary {
        dictionary! {
            "Width" => width,
            "Height" => height,
            "ColorSpace" => Object::Name(b"DeviceRGB".to_vec()),
            "BitsPerComponent" => 8,
        }
    }

    /// A one-page PDF (306 x 396 pt) with a 1000 x 800 raw RGB noise image
    /// drawn over the whole page (about 235 effective DPI), so every level
    /// must downsample and re-encode it.
    fn write_large_image_pdf(path: &Path) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let mut fixture = CompressFixture::new()?;
        let image_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        fixture.add_page(
            306,
            396,
            "LARGE-IMAGE",
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
            xobjects,
        )?;
        fixture.write(path)?;
        Ok(image_id)
    }

    fn image_stream(
        document: &Document,
        id: ObjectId,
    ) -> Result<&Stream, Box<dyn std::error::Error>> {
        Ok(document.get_object(id)?.as_stream()?)
    }

    fn color_space_name(stream: &Stream) -> Result<String, Box<dyn std::error::Error>> {
        Ok(String::from_utf8_lossy(stream.dict.get(b"ColorSpace")?.as_name()?).into_owned())
    }

    fn filter_name(stream: &Stream) -> Result<String, Box<dyn std::error::Error>> {
        Ok(String::from_utf8_lossy(stream.dict.get(b"Filter")?.as_name()?).into_owned())
    }

    fn has_warning(report: &crate::CompressReport, needle: &str) -> bool {
        report
            .warnings
            .iter()
            .any(|warning| warning.contains(needle))
    }

    /// Builds an already-compact text-only PDF: streams Flate-compressed and
    /// non-stream objects packed into compressed object streams, with a
    /// cross-reference stream (what `compress` itself writes).
    fn write_compact_text_pdf(path: &Path) -> TestResult {
        let mut fixture = CompressFixture::new()?;
        fixture.add_page(612, 792, "PLAIN-TEXT-ONLY", "", Dictionary::new())?;
        let bytes = fixture.build()?;
        let mut document = Document::load_mem(&bytes)?;
        document.compress();
        // lopdf's writer regenerates object streams and the cross-reference
        // stream; drop the copies it loaded so the fixture is a clean,
        // already-compact PDF rather than an incrementally bloated one.
        document.objects.retain(|_, object| match object {
            Object::Stream(stream) => !stream
                .dict
                .get(b"Type")
                .and_then(Object::as_name)
                .is_ok_and(|name| name == b"XRef" || name == b"ObjStm"),
            _ => true,
        });
        let options = SaveOptions::builder()
            .use_object_streams(true)
            .use_xref_streams(true)
            .compression_level(6)
            .build();
        let mut compact = Vec::new();
        document.save_with_options(&mut compact, options)?;
        fs::write(path, &compact)?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Unit tests for pure helpers
    // -----------------------------------------------------------------------

    #[test]
    fn effective_dpi_resize_rules() {
        // 1000 px over 306 pt is about 235 DPI: above every target.
        assert_eq!(
            resize_target(1000, 800, Some((306.0, 396.0)), 200.0),
            Some((850, 680))
        );
        assert_eq!(
            resize_target(1000, 800, Some((306.0, 396.0)), 150.0),
            Some((638, 510))
        );
        assert_eq!(
            resize_target(1000, 800, Some((306.0, 396.0)), 100.0),
            Some((425, 340))
        );

        // At or below the target: never resized or upscaled.
        assert_eq!(resize_target(200, 160, Some((72.0, 79.2)), 200.0), None);
        assert_eq!(resize_target(100, 80, Some((306.0, 396.0)), 200.0), None);
        // Unknown or degenerate drawn size: no resize.
        assert_eq!(resize_target(1000, 800, None, 200.0), None);
        assert_eq!(resize_target(1000, 800, Some((0.0, 396.0)), 200.0), None);
        // Degenerate pixel size: no resize.
        assert_eq!(resize_target(0, 800, Some((10.0, 10.0)), 200.0), None);
    }

    #[test]
    fn matrix_multiplication_matches_pdf_row_vector_convention() {
        // Matrix M1 then M2 is M1 * M2 in row-vector order: scale by 2, then
        // translate by (10, 20), gives x' = 2x + 10, y' = 2y + 20. Reversing
        // the order translates first, so the offset is doubled too.
        let scale_two = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        let move_ten_twenty = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
        let scaled_then_moved = multiply(scale_two, move_ten_twenty);
        assert_eq!(scaled_then_moved, [2.0, 0.0, 0.0, 2.0, 10.0, 20.0]);
        let moved_then_scaled = multiply(move_ten_twenty, scale_two);
        assert_eq!(moved_then_scaled, [2.0, 0.0, 0.0, 2.0, 20.0, 40.0]);
        assert_eq!(multiply(IDENTITY, scale_two), scale_two);
        assert_eq!(multiply(scale_two, IDENTITY), scale_two);

        // Form matrix [2 0 0 2 0 0] inside a 0.5 scale CTM cancels out.
        let composed = multiply(
            [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            [0.5, 0.0, 0.0, 0.5, 0.0, 0.0],
        );
        assert_eq!(composed, IDENTITY);
    }

    #[test]
    fn level_settings_are_tunable_in_one_place() {
        assert_eq!(
            CompressLevel::Light.settings(),
            LevelSettings {
                target_dpi: 200.0,
                jpeg_quality: 85,
                strip_metadata: false,
                convert_grayscale: false,
            }
        );
        assert_eq!(CompressLevel::Medium.settings(), MEDIUM_SETTINGS);
        assert_eq!(CompressLevel::Strong.settings(), STRONG_SETTINGS);
        assert_eq!(LIGHT_SETTINGS.target_dpi, 200.0);
        assert_eq!(MEDIUM_SETTINGS.target_dpi, 150.0);
        assert_eq!(STRONG_SETTINGS.target_dpi, 100.0);
        let light = CompressLevel::Light.settings();
        let medium = CompressLevel::Medium.settings();
        let strong = CompressLevel::Strong.settings();
        assert!(medium.strip_metadata && !light.strip_metadata);
        assert!(strong.convert_grayscale && !medium.convert_grayscale);
    }

    #[test]
    fn visually_gray_detection_respects_tolerance() {
        let mut near_gray = image::RgbImage::from_pixel(2, 2, image::Rgb([100, 102, 100]));
        assert!(is_visually_gray(&near_gray, 2));
        near_gray.put_pixel(1, 1, image::Rgb([100, 103, 98]));
        assert!(!is_visually_gray(&near_gray, 2));

        let color = image::RgbImage::from_pixel(2, 2, image::Rgb([200, 30, 30]));
        assert!(!is_visually_gray(&color, 2));
        let black = image::RgbImage::from_pixel(1, 1, image::Rgb([0, 0, 0]));
        let white = image::RgbImage::from_pixel(1, 1, image::Rgb([255, 255, 255]));
        assert!(is_visually_gray(&black, 0));
        assert!(is_visually_gray(&white, 0));
    }

    #[test]
    fn inspect_image_classifies_supported_and_unsupported_entries() -> TestResult {
        let spec = inspect_image(&rgb_entries(10, 20))?;
        assert_eq!(
            spec,
            ImageSpec {
                width: 10,
                height: 20,
                encoding: Encoding::Raw { filtered: false },
                color: ColorKind::Rgb,
                invert: false,
            }
        );

        let mut jpeg = rgb_entries(10, 20);
        jpeg.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        assert_eq!(
            inspect_image(&jpeg).map(|spec| spec.encoding),
            Ok(Encoding::Jpeg)
        );

        let mut flate = rgb_entries(10, 20);
        flate.set(
            "Filter",
            Object::Array(vec![
                Object::Name(b"ASCII85Decode".to_vec()),
                Object::Name(b"FlateDecode".to_vec()),
            ]),
        );
        flate.set(
            "Decode",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
            ]),
        );
        assert_eq!(
            inspect_image(&flate),
            Ok(ImageSpec {
                width: 10,
                height: 20,
                encoding: Encoding::Raw { filtered: true },
                color: ColorKind::Rgb,
                invert: true,
            })
        );

        let mut indexed = rgb_entries(10, 20);
        indexed.set(
            "ColorSpace",
            Object::Array(vec![
                Object::Name(b"Indexed".to_vec()),
                Object::Name(b"DeviceRGB".to_vec()),
                Object::Integer(1),
                Object::string_literal(b"\x00\x00\x00\xff\xff\xff"),
            ]),
        );
        assert!(inspect_image(&indexed).is_err_and(|reason| reason.contains("indexed")));

        let mut icc = rgb_entries(10, 20);
        icc.set(
            "ColorSpace",
            Object::Array(vec![Object::Name(b"ICCBased".to_vec())]),
        );
        assert!(inspect_image(&icc).is_err_and(|reason| reason.contains("ICCBased")));

        for (filter, expected) in [
            ("JPXDecode", "JPX"),
            ("JBIG2Decode", "JBIG2"),
            ("CCITTFaxDecode", "CCITT"),
        ] {
            let mut dict = rgb_entries(10, 20);
            dict.set("Filter", Object::Name(filter.as_bytes().to_vec()));
            assert!(
                inspect_image(&dict).is_err_and(|reason| reason.contains(expected)),
                "{filter} should be rejected with a {expected} reason"
            );
        }

        let mut smask = rgb_entries(10, 20);
        smask.set("SMask", Object::Integer(7));
        assert!(inspect_image(&smask).is_err_and(|reason| reason.contains("SMask")));
        let mut mask = rgb_entries(10, 20);
        mask.set("Mask", Object::Integer(7));
        assert!(inspect_image(&mask).is_err_and(|reason| reason.contains("mask")));
        let mut stencil = rgb_entries(10, 20);
        stencil.set("ImageMask", Object::Boolean(true));
        assert!(inspect_image(&stencil).is_err_and(|reason| reason.contains("ImageMask")));

        let mut sixteen = rgb_entries(10, 20);
        sixteen.set("BitsPerComponent", 16);
        assert!(inspect_image(&sixteen).is_err_and(|reason| reason.contains("16-bit")));
        let missing = dictionary! { "Width" => 10, "ColorSpace" => "DeviceRGB" };
        assert!(inspect_image(&missing).is_err_and(|reason| reason.contains("/Height")));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Integration tests
    // -----------------------------------------------------------------------

    #[test]
    fn strong_is_smaller_than_medium_than_light_than_original() -> TestResult {
        let dir = TempDir::new("compress-levels")?;
        let input = dir.path().join("large image.pdf");
        let image_id = write_large_image_pdf(&input)?;
        let original_hash = content_hash(&input)?;
        let original_size = fs::metadata(&input)?.len();

        let mut sizes = Vec::new();
        let expected = [
            (CompressLevel::Light, 850_i64, 680_i64),
            (CompressLevel::Medium, 638, 510),
            (CompressLevel::Strong, 425, 340),
        ];
        for (level, width, height) in expected {
            let output = dir.path().join(format!("{level:?}.pdf"));
            let report = compress(&input, level, &output, &noop, &flag())?;

            assert!(
                !report.kept_original,
                "{level:?} should produce a smaller file"
            );
            assert_eq!(report.original_size, original_size);
            assert_eq!(report.new_size, fs::metadata(&output)?.len());
            assert!(report.new_size < report.original_size);
            assert!(report.saved_percent > 0.0 && report.saved_percent <= 100.0);
            assert_eq!(report.images_processed, 1);
            assert_eq!(report.images_skipped, 0);
            assert!(
                report.warnings.is_empty(),
                "warnings: {:?}",
                report.warnings
            );

            let info = inspect_pdf(&output)?;
            assert_eq!(info.status, PdfStatus::Valid);
            assert_eq!(info.page_count, Some(1));
            let document = Document::load(&output)?;
            let stream = image_stream(&document, image_id)?;
            assert_eq!(filter_name(stream)?, "DCTDecode");
            assert_eq!(color_space_name(stream)?, "DeviceRGB");
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, width);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, height);
            assert!(stream.dict.get(b"DecodeParms").is_err());
            sizes.push(report.new_size);
        }

        assert!(
            sizes[2] < sizes[1],
            "Strong {:?} < Medium {:?}",
            sizes[2],
            sizes[1]
        );
        assert!(
            sizes[1] < sizes[0],
            "Medium {:?} < Light {:?}",
            sizes[1],
            sizes[0]
        );
        assert!(
            sizes[0] < original_size,
            "Light {:?} < original {original_size}",
            sizes[0]
        );
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn text_only_already_compact_pdf_keeps_original_without_output() -> TestResult {
        let dir = TempDir::new("compress-text-only")?;
        let input = dir.path().join("text only.pdf");
        write_compact_text_pdf(&input)?;
        let original_hash = content_hash(&input)?;
        let original_size = fs::metadata(&input)?.len();
        let output = dir.path().join("text only compressed.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert!(
            report.kept_original,
            "expected kept_original, sizes {} -> {} ({:.4}% saved)",
            report.original_size, report.new_size, report.saved_percent
        );
        assert_eq!(report.original_size, original_size);
        assert_eq!(report.new_size, original_size);
        assert_eq!(report.saved_percent, 0.0);
        assert_eq!(report.images_processed, 0);
        assert_eq!(report.images_skipped, 0);
        assert!(has_warning(
            &report,
            "this file cannot be compressed further"
        ));
        assert!(
            !output.exists(),
            "no output may be written when the original is kept"
        );
        assert_eq!(content_hash(&input)?, original_hash);

        // The original still validates and its text is intact.
        let info = inspect_pdf(&input)?;
        assert_eq!(info.status, PdfStatus::Valid);
        assert_eq!(info.page_count, Some(1));
        let views = page_views(&input)?;
        assert!(views[0].has_marker("PLAIN-TEXT-ONLY"));
        Ok(())
    }

    #[test]
    fn below_target_dpi_images_are_not_upscaled_or_degraded() -> TestResult {
        let dir = TempDir::new("compress-below-dpi")?;

        // A low-resolution JPEG drawn over a whole page (about 15 DPI), and a
        // low-resolution raw RGB image. Neither is above any target DPI.
        let mut fixture = CompressFixture::new()?;
        let mut jpeg_entries = rgb_entries(64, 48);
        jpeg_entries.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let mut jpeg_bytes = Vec::new();
        let small = DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8])
        }));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, 92)
            .encode_image(&small)?;
        let jpeg_id = fixture.add_image(jpeg_entries, jpeg_bytes.clone())?;

        let raw_pixels = vec![120_u8; 40 * 30 * 3];
        let raw_id = fixture.add_image(rgb_entries(40, 30), raw_pixels.clone())?;

        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(jpeg_id));
        xobjects.set("Im1", Object::Reference(raw_id));
        fixture.add_page(
            306,
            396,
            "LOW-DPI",
            "q 306 0 0 396 0 0 cm /Im0 Do Q\nq 306 0 0 396 0 0 cm /Im1 Do Q",
            xobjects,
        )?;
        let input = dir.path().join("low dpi.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;

        for level in [
            CompressLevel::Light,
            CompressLevel::Medium,
            CompressLevel::Strong,
        ] {
            let out = dir.path().join(format!("low dpi {level:?}.pdf"));
            let report = compress(&input, level, &out, &noop, &flag())?;
            assert_eq!(report.images_processed, 0, "{level:?}");
            assert_eq!(report.images_skipped, 2, "{level:?}");
            assert!(has_warning(&report, "already at or below the target"));
            assert!(has_warning(&report, "kept original"));

            let document = Document::load(&out)?;
            // JPEG stays byte-for-byte identical and still DCT/64x48.
            let jpeg = image_stream(&document, jpeg_id)?;
            assert_eq!(jpeg.content, jpeg_bytes);
            assert_eq!(filter_name(jpeg)?, "DCTDecode");
            assert_eq!(jpeg.dict.get(b"Width")?.as_i64()?, 64);
            assert_eq!(jpeg.dict.get(b"Height")?.as_i64()?, 48);
            // Raw samples are only Flate-compressed losslessly: same pixels,
            // same dimensions, no JPEG re-encoding or resampling.
            let raw = image_stream(&document, raw_id)?;
            assert_eq!(filter_name(raw)?, "FlateDecode");
            assert_eq!(raw.decompressed_content()?, raw_pixels);
            assert_eq!(raw.dict.get(b"Width")?.as_i64()?, 40);
            assert_eq!(raw.dict.get(b"Height")?.as_i64()?, 30);
            assert_eq!(color_space_name(raw)?, "DeviceRGB");
        }
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn shared_image_on_two_pages_is_processed_once() -> TestResult {
        let dir = TempDir::new("compress-shared-image")?;
        let mut fixture = CompressFixture::new()?;
        let image_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        for marker in ["SHARED-FIRST", "SHARED-SECOND"] {
            fixture.add_page(
                306,
                396,
                marker,
                "q 306 0 0 396 0 0 cm /Im0 Do Q",
                xobjects.clone(),
            )?;
        }
        let input = dir.path().join("shared image.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let output = dir.path().join("shared image out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert_eq!(report.images_processed, 1);
        assert_eq!(report.images_skipped, 0);
        assert!(
            report.warnings.is_empty(),
            "warnings: {:?}",
            report.warnings
        );
        assert!(!report.kept_original);
        let info = inspect_pdf(&output)?;
        assert_eq!(info.page_count, Some(2));
        let views = page_views(&output)?;
        assert!(views[0].has_marker("SHARED-FIRST"));
        assert!(views[1].has_marker("SHARED-SECOND"));
        let document = Document::load(&output)?;
        let stream = image_stream(&document, image_id)?;
        assert_eq!(filter_name(stream)?, "DCTDecode");
        assert_eq!(stream.dict.get(b"Width")?.as_i64()?, 850);
        assert_eq!(stream.dict.get(b"Height")?.as_i64()?, 680);
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn masked_images_are_skipped_with_warnings_while_normal_images_compress() -> TestResult {
        let dir = TempDir::new("compress-masks")?;
        let mut fixture = CompressFixture::new()?;

        let smask_id = fixture.add_image(
            dictionary! {
                "Width" => 1000,
                "Height" => 800,
                "ColorSpace" => Object::Name(b"DeviceGray".to_vec()),
                "BitsPerComponent" => 8,
            },
            vec![200_u8; 1000 * 800],
        )?;
        let smask_pixels = vec![200_u8; 1000 * 800];
        let mut smask_entries = rgb_entries(1000, 800);
        smask_entries.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        smask_entries.set("SMask", Object::Reference(smask_id));
        let smask_image_id = fixture.add_image(smask_entries, noise_rgb(1000, 800))?;

        let mask_id = fixture.add_image(
            dictionary! {
                "Width" => 1000,
                "Height" => 800,
                "ColorSpace" => Object::Name(b"DeviceGray".to_vec()),
                "BitsPerComponent" => 8,
            },
            vec![10_u8; 1000 * 800],
        )?;
        let mut mask_entries = rgb_entries(1000, 800);
        mask_entries.set("Mask", Object::Reference(mask_id));
        let mask_image_id = fixture.add_image(mask_entries, noise_rgb(1000, 800))?;

        let mut stencil_entries = rgb_entries(1000, 800);
        stencil_entries.set("ImageMask", Object::Boolean(true));
        stencil_entries.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        let stencil_id = fixture.add_image(stencil_entries, vec![0_u8; 1000 * 800])?;

        let normal_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;

        let mut xobjects = Dictionary::new();
        xobjects.set("ImSmask", Object::Reference(smask_image_id));
        xobjects.set("ImMask", Object::Reference(mask_image_id));
        xobjects.set("ImStencil", Object::Reference(stencil_id));
        xobjects.set("ImNormal", Object::Reference(normal_id));
        fixture.add_page(
            306,
            396,
            "MASKED-IMAGES",
            "q 306 0 0 396 0 0 cm /ImSmask Do Q\n\
             q 306 0 0 396 0 0 cm /ImMask Do Q\n\
             q 306 0 0 396 0 0 cm /ImStencil Do Q\n\
             q 306 0 0 396 0 0 cm /ImNormal Do Q",
            xobjects,
        )?;
        let input = dir.path().join("masked.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let output = dir.path().join("masked out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert_eq!(report.images_processed, 1);
        assert_eq!(report.images_skipped, 3);
        assert!(has_warning(&report, "transparency mask (/SMask)"));
        assert!(has_warning(&report, "mask (/Mask)"));
        assert!(has_warning(&report, "stencil mask (/ImageMask)"));

        let document = Document::load(&output)?;
        for skipped_id in [smask_image_id, mask_image_id, stencil_id] {
            let stream = image_stream(&document, skipped_id)?;
            let filter = stream
                .dict
                .get(b"Filter")
                .and_then(Object::as_name)
                .ok()
                .map(|name| String::from_utf8_lossy(name).into_owned());
            assert_ne!(filter.as_deref(), Some("DCTDecode"));
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, 1000);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, 800);
        }
        // The alpha mask stream and its reference are preserved, only
        // Flate-compressed losslessly.
        let masked = image_stream(&document, smask_image_id)?;
        assert_eq!(masked.dict.get(b"SMask")?.as_reference()?, smask_id);
        let mask_stream = image_stream(&document, smask_id)?;
        assert_eq!(mask_stream.decompressed_content()?, smask_pixels);

        let normal = image_stream(&document, normal_id)?;
        assert_eq!(filter_name(normal)?, "DCTDecode");
        assert_eq!(normal.dict.get(b"Width")?.as_i64()?, 850);
        assert_eq!(normal.dict.get(b"Height")?.as_i64()?, 680);
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn unsupported_image_types_are_skipped_with_warnings() -> TestResult {
        let dir = TempDir::new("compress-unsupported")?;
        let mut fixture = CompressFixture::new()?;

        let normal_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;

        let mut jpx_entries = rgb_entries(1000, 800);
        jpx_entries.set("Filter", Object::Name(b"JPXDecode".to_vec()));
        let jpx_id = fixture.add_image(jpx_entries, b"jpx payload".to_vec())?;

        let mut ccitt_entries = rgb_entries(1000, 800);
        ccitt_entries.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        ccitt_entries.set("Filter", Object::Name(b"CCITTFaxDecode".to_vec()));
        let ccitt_id = fixture.add_image(ccitt_entries, b"ccitt payload".to_vec())?;

        let mut jbig2_entries = rgb_entries(1000, 800);
        jbig2_entries.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        jbig2_entries.set("Filter", Object::Name(b"JBIG2Decode".to_vec()));
        let jbig2_id = fixture.add_image(jbig2_entries, b"jbig2 payload".to_vec())?;

        let indexed_entries = dictionary! {
            "Width" => 1000,
            "Height" => 800,
            "BitsPerComponent" => 8,
            "ColorSpace" => Object::Array(vec![
                Object::Name(b"Indexed".to_vec()),
                Object::Name(b"DeviceRGB".to_vec()),
                Object::Integer(1),
                Object::string_literal(b"\x00\x00\x00\xff\xff\xff"),
            ]),
            "Filter" => Object::Name(b"FlateDecode".to_vec()),
        };
        let indexed_id = fixture.add_image(indexed_entries, deflate(&vec![0_u8; 800_000])?)?;

        let icc_entries = dictionary! {
            "Width" => 1000,
            "Height" => 800,
            "BitsPerComponent" => 8,
            "ColorSpace" => Object::Array(vec![Object::Name(b"ICCBased".to_vec())]),
        };
        let icc_id = fixture.add_image(icc_entries, vec![0_u8; 4000])?;

        let mut xobjects = Dictionary::new();
        xobjects.set("ImNormal", Object::Reference(normal_id));
        xobjects.set("ImJpx", Object::Reference(jpx_id));
        xobjects.set("ImCcitt", Object::Reference(ccitt_id));
        xobjects.set("ImJbig2", Object::Reference(jbig2_id));
        xobjects.set("ImIndexed", Object::Reference(indexed_id));
        xobjects.set("ImIcc", Object::Reference(icc_id));
        fixture.add_page(
            306,
            396,
            "UNSUPPORTED-IMAGES",
            "q 306 0 0 396 0 0 cm /ImNormal Do Q\n\
             q 306 0 0 396 0 0 cm /ImJpx Do Q\n\
             q 306 0 0 396 0 0 cm /ImCcitt Do Q\n\
             q 306 0 0 396 0 0 cm /ImJbig2 Do Q\n\
             q 306 0 0 396 0 0 cm /ImIndexed Do Q\n\
             q 306 0 0 396 0 0 cm /ImIcc Do Q",
            xobjects,
        )?;
        let input = dir.path().join("unsupported.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let output = dir.path().join("unsupported out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert_eq!(report.images_processed, 1);
        assert_eq!(report.images_skipped, 5);
        assert!(has_warning(
            &report,
            "JPX/JPEG 2000 images are not supported"
        ));
        assert!(has_warning(
            &report,
            "CCITT fax (CCITTFaxDecode) images are not supported"
        ));
        assert!(has_warning(&report, "JBIG2 images are not supported"));
        assert!(has_warning(
            &report,
            "indexed color spaces are not supported"
        ));
        assert!(has_warning(
            &report,
            "ICCBased (ICC profile) color spaces are not supported"
        ));
        for id in [jpx_id, ccitt_id, jbig2_id, indexed_id, icc_id] {
            assert!(
                report
                    .warnings
                    .iter()
                    .any(|warning| warning.contains(&format!("image {}:", id.0))),
                "missing warning for object {}: {:?}",
                id.0,
                report.warnings
            );
        }

        // The file still produced a valid output and the normal image was
        // compressed; unsupported images keep their original filters.
        let info = inspect_pdf(&output)?;
        assert_eq!(info.status, PdfStatus::Valid);
        let document = Document::load(&output)?;
        assert_eq!(
            filter_name(image_stream(&document, normal_id)?)?,
            "DCTDecode"
        );
        assert_eq!(filter_name(image_stream(&document, jpx_id)?)?, "JPXDecode");
        assert_eq!(
            filter_name(image_stream(&document, ccitt_id)?)?,
            "CCITTFaxDecode"
        );
        assert_eq!(
            filter_name(image_stream(&document, jbig2_id)?)?,
            "JBIG2Decode"
        );
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn form_xobject_matrix_and_page_ctm_determine_effective_dpi() -> TestResult {
        let dir = TempDir::new("compress-form-xobject")?;
        let mut fixture = CompressFixture::new()?;
        let image_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;
        let mut form_xobjects = Dictionary::new();
        form_xobjects.set("Im0", Object::Reference(image_id));
        let form_id = fixture.add_form(
            form_xobjects,
            Some([2.0, 0.0, 0.0, 2.0, 10.0, 20.0]),
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
        )?;
        let mut page_xobjects = Dictionary::new();
        page_xobjects.set("Fm0", Object::Reference(form_id));
        fixture.add_page(
            306,
            396,
            "FORM-IMAGE",
            "q 0.5 0 0 0.5 0 0 cm /Fm0 Do Q",
            page_xobjects,
        )?;
        let input = dir.path().join("form image.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;

        let expected = [
            (CompressLevel::Light, 850_i64, 680_i64),
            (CompressLevel::Medium, 638, 510),
            (CompressLevel::Strong, 425, 340),
        ];
        for (level, width, height) in expected {
            let output = dir.path().join(format!("form image {level:?}.pdf"));
            let report = compress(&input, level, &output, &noop, &flag())?;
            assert_eq!(report.images_processed, 1, "{level:?}");
            assert_eq!(report.images_skipped, 0, "{level:?}");
            let document = Document::load(&output)?;
            let stream = image_stream(&document, image_id)?;
            assert_eq!(filter_name(stream)?, "DCTDecode");
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, width);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, height);
        }
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn strong_converts_visually_gray_images_to_grayscale() -> TestResult {
        let dir = TempDir::new("compress-grayscale")?;
        let mut fixture = CompressFixture::new()?;
        let image_id = fixture.add_image(rgb_entries(1000, 800), visually_gray_rgb(1000, 800))?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        fixture.add_page(
            306,
            396,
            "GRAY-RGB",
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
            xobjects,
        )?;
        let input = dir.path().join("visually gray.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;

        for (level, color, width, height) in [
            (CompressLevel::Light, "DeviceRGB", 850_i64, 680_i64),
            (CompressLevel::Medium, "DeviceRGB", 638, 510),
            (CompressLevel::Strong, "DeviceGray", 425, 340),
        ] {
            let output = dir.path().join(format!("visually gray {level:?}.pdf"));
            let report = compress(&input, level, &output, &noop, &flag())?;
            assert_eq!(report.images_processed, 1, "{level:?}");
            let document = Document::load(&output)?;
            let stream = image_stream(&document, image_id)?;
            assert_eq!(filter_name(stream)?, "DCTDecode");
            assert_eq!(color_space_name(stream)?, color, "{level:?}");
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, width);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, height);
            let decoded = image::load_from_memory_with_format(&stream.content, ImageFormat::Jpeg)?;
            if level == CompressLevel::Strong {
                assert!(
                    matches!(decoded, DynamicImage::ImageLuma8(_)),
                    "Strong output must decode as single-channel grayscale"
                );
            } else {
                assert!(
                    matches!(decoded, DynamicImage::ImageRgb8(_)),
                    "{level:?} output must stay three-channel colour data"
                );
            }
        }
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn native_grayscale_images_stay_grayscale_at_all_levels() -> TestResult {
        let dir = TempDir::new("compress-native-gray")?;
        let mut fixture = CompressFixture::new()?;
        let mut gray_entries = rgb_entries(1000, 800);
        gray_entries.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        let mut gray_pixels = Vec::with_capacity(1000 * 800);
        let mut state: u32 = 0xDEAD_BEEF;
        for _ in 0..1000 * 800 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            gray_pixels.push((state >> 24) as u8);
        }
        let image_id = fixture.add_image(gray_entries, gray_pixels)?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        fixture.add_page(
            306,
            396,
            "NATIVE-GRAY",
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
            xobjects,
        )?;
        let input = dir.path().join("native gray.pdf");
        fixture.write(&input)?;

        for (level, width, height) in [
            (CompressLevel::Light, 850_i64, 680_i64),
            (CompressLevel::Strong, 425, 340),
        ] {
            let output = dir.path().join(format!("native gray {level:?}.pdf"));
            let report = compress(&input, level, &output, &noop, &flag())?;
            assert_eq!(report.images_processed, 1, "{level:?}");
            let document = Document::load(&output)?;
            let stream = image_stream(&document, image_id)?;
            assert_eq!(filter_name(stream)?, "DCTDecode");
            assert_eq!(color_space_name(stream)?, "DeviceGray");
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, width);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, height);
            let decoded = image::load_from_memory_with_format(&stream.content, ImageFormat::Jpeg)?;
            assert!(matches!(decoded, DynamicImage::ImageLuma8(_)));
        }
        Ok(())
    }

    /// Counts document objects excluding the structural object stream and
    /// cross-reference stream that lopdf loads back into `Document::objects`
    /// and regenerates on save.
    fn payload_object_count(document: &Document) -> usize {
        document
            .objects
            .values()
            .filter(|object| match object {
                Object::Stream(stream) => {
                    match stream.dict.get(b"Type").and_then(Object::as_name) {
                        Ok(name) => name != b"XRef" && name != b"ObjStm",
                        Err(_) => true,
                    }
                }
                _ => true,
            })
            .count()
    }

    fn metadata_stream_count(document: &Document) -> usize {
        document
            .objects
            .values()
            .filter(|object| match object {
                Object::Stream(stream) => stream
                    .dict
                    .get(b"Type")
                    .and_then(Object::as_name)
                    .is_ok_and(|name| name == b"Metadata"),
                _ => false,
            })
            .count()
    }

    fn catalog_has_entry(
        document: &Document,
        key: &[u8],
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let catalog = document.catalog()?;
        Ok(catalog.get(key).is_ok())
    }

    fn first_page_has_entry(
        document: &Document,
        key: &[u8],
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let (_, page_id) = document
            .get_pages()
            .into_iter()
            .next()
            .ok_or("fixture has no pages")?;
        Ok(document.get_dictionary(page_id)?.get(key).is_ok())
    }

    fn first_content_stream(document: &Document) -> Result<&Stream, Box<dyn std::error::Error>> {
        let (_, page_id) = document
            .get_pages()
            .into_iter()
            .next()
            .ok_or("fixture has no pages")?;
        let page = document.get_dictionary(page_id)?;
        let content_id = page.get(b"Contents")?.as_reference()?;
        Ok(document.get_object(content_id)?.as_stream()?)
    }

    #[test]
    fn metadata_and_thumbnails_are_stripped_only_at_medium_and_strong() -> TestResult {
        let dir = TempDir::new("compress-metadata")?;
        let mut fixture = CompressFixture::new()?;

        // A small JPEG drawn at about 16 DPI so no image processing happens;
        // only metadata stripping and container clean-up differ by level.
        let mut image_entries = rgb_entries(64, 48);
        image_entries.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let image_id = fixture.add_image(image_entries, encode_test_jpeg(64, 48, 90)?)?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        let padding = "% metadata-padding ".repeat(200);
        fixture.add_page(
            306,
            396,
            "METADATA-PAGE",
            &format!("{padding}\nq 306 0 0 396 0 0 cm /Im0 Do Q"),
            xobjects,
        )?;
        let xmp = format!(
            "<?xpacket begin=''?><x:xmpmeta xmlns:x='adobe:ns:meta/'>{}</x:xmpmeta><?xpacket end='w'?>",
            "<rdf:Description xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:title>Compress me</dc:title></rdf:Description>".repeat(20)
        );
        let metadata_id = fixture.set_xmp_metadata(&xmp)?;
        let thumbnail_id = fixture.attach_thumbnail(0, 32, 32, encode_test_jpeg(32, 32, 80)?)?;
        let input = dir.path().join("with metadata.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;

        // Sanity-check the fixture itself.
        let input_document = Document::load(&input)?;
        assert_eq!(metadata_stream_count(&input_document), 1);
        assert!(catalog_has_entry(&input_document, b"Metadata")?);
        assert!(first_page_has_entry(&input_document, b"Thumb")?);

        let light_output = dir.path().join("metadata light.pdf");
        let light = compress(&input, CompressLevel::Light, &light_output, &noop, &flag())?;
        assert!(!light.kept_original);
        assert_eq!(light.images_processed, 0);
        assert_eq!(light.images_skipped, 1);
        let light_document = Document::load(&light_output)?;
        assert_eq!(metadata_stream_count(&light_document), 1);
        assert!(catalog_has_entry(&light_document, b"Metadata")?);
        assert!(first_page_has_entry(&light_document, b"Thumb")?);
        assert!(light_document.objects.contains_key(&metadata_id));
        assert!(light_document.objects.contains_key(&thumbnail_id));

        for level in [CompressLevel::Medium, CompressLevel::Strong] {
            let output = dir.path().join(format!("metadata {level:?}.pdf"));
            let report = compress(&input, level, &output, &noop, &flag())?;
            assert!(!report.kept_original, "{level:?}");
            assert_eq!(report.images_processed, 0, "{level:?}");
            assert_eq!(report.images_skipped, 1, "{level:?}");
            let document = Document::load(&output)?;
            assert_eq!(metadata_stream_count(&document), 0, "{level:?}");
            assert!(!catalog_has_entry(&document, b"Metadata")?, "{level:?}");
            assert!(!first_page_has_entry(&document, b"Thumb")?, "{level:?}");
            assert!(!document.objects.contains_key(&metadata_id), "{level:?}");
            assert!(!document.objects.contains_key(&thumbnail_id), "{level:?}");
            assert_eq!(inspect_pdf(&output)?.page_count, Some(1));
            let views = page_views(&output)?;
            assert!(views[0].has_marker("METADATA-PAGE"));
        }
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn unreachable_objects_are_removed() -> TestResult {
        let dir = TempDir::new("compress-orphans")?;
        let mut fixture = CompressFixture::new()?;
        let mut xobjects = Dictionary::new();
        let image_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;
        xobjects.set("Im0", Object::Reference(image_id));
        fixture.add_page(
            306,
            396,
            "WITH-ORPHAN",
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
            xobjects,
        )?;
        let orphan_id = fixture.add_stream(
            dictionary! { "Type" => Object::Name(b"OrphanData".to_vec()) },
            noise_rgb(400, 300),
        )?;
        let input = dir.path().join("orphan.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let input_document = Document::load(&input)?;
        assert!(input_document.objects.contains_key(&orphan_id));
        let input_payload_objects = payload_object_count(&input_document);
        let output = dir.path().join("orphan out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert!(!report.kept_original);
        assert_eq!(report.images_processed, 1);
        let output_document = Document::load(&output)?;
        assert!(!output_document.objects.contains_key(&orphan_id));
        assert!(output_document.objects.contains_key(&image_id));
        assert!(
            payload_object_count(&output_document) < input_payload_objects,
            "the orphan must be removed: input had {input_payload_objects} payload objects, output has {}",
            payload_object_count(&output_document)
        );
        assert!(inspect_pdf(&output)?.page_count == Some(1));
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn uncompressed_streams_are_flate_compressed_losslessly() -> TestResult {
        let dir = TempDir::new("compress-flate")?;
        let mut fixture = CompressFixture::new()?;
        let padding =
            "% flate-padding: the quick brown fox jumps over the lazy dog 0123456789\n".repeat(120);
        fixture.add_page(612, 792, "FLATE-TEXT", &padding, Dictionary::new())?;
        let input = dir.path().join("flate input.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let input_document = Document::load(&input)?;
        let input_content = first_content_stream(&input_document)?.content.clone();
        assert!(input_document.objects.values().any(
            |object| matches!(object, Object::Stream(stream) if stream.dict.get(b"Filter").is_err())
        ));
        let output = dir.path().join("flate output.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert!(!report.kept_original);
        assert_eq!(report.images_processed, 0);
        assert_eq!(report.images_skipped, 0);
        let output_document = Document::load(&output)?;
        let output_stream = first_content_stream(&output_document)?;
        assert_eq!(filter_name(output_stream)?, "FlateDecode");
        assert_eq!(output_stream.decompressed_content()?, input_content);
        assert!(output_stream.content.len() < input_content.len());
        let views = page_views(&output)?;
        assert!(views[0].has_marker("FLATE-TEXT"));
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn output_preserves_text_page_count_and_page_sizes() -> TestResult {
        let dir = TempDir::new("compress-page-fidelity")?;
        let mut fixture = CompressFixture::new()?;
        let image_id = fixture.add_image(rgb_entries(1000, 800), noise_rgb(1000, 800))?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        let pages = [
            ("TEXT-PAGE-ONE", 306_i64, 396_i64),
            ("TEXT-PAGE-TWO", 420, 500),
            ("TEXT-PAGE-THREE", 612, 792),
        ];
        for (index, (marker, width, height)) in pages.iter().enumerate() {
            let drawing = if index == 1 {
                "q 306 0 0 396 0 0 cm /Im0 Do Q"
            } else {
                ""
            };
            fixture.add_page(
                *width,
                *height,
                marker,
                drawing,
                if index == 1 {
                    xobjects.clone()
                } else {
                    Dictionary::new()
                },
            )?;
        }
        fixture.set_xmp_metadata("<x:xmpmeta>remove me at medium</x:xmpmeta>")?;
        fixture.attach_thumbnail(2, 16, 16, encode_test_jpeg(16, 16, 70)?)?;
        let input = dir.path().join("fidelity.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let before_views = page_views(&input)?;
        let before_info = inspect_pdf(&input)?;
        let output = dir.path().join("fidelity out.pdf");

        let report = compress(&input, CompressLevel::Medium, &output, &noop, &flag())?;

        assert!(!report.kept_original);
        assert_eq!(report.images_processed, 1);
        let after_info = inspect_pdf(&output)?;
        assert_eq!(after_info.status, PdfStatus::Valid);
        assert_eq!(after_info.page_count, before_info.page_count);
        assert_eq!(after_info.page_count, Some(3));
        let after_views = page_views(&output)?;
        assert_eq!(after_views, before_views);
        assert!(after_views[0].has_marker("TEXT-PAGE-ONE"));
        assert!(after_views[1].has_marker("TEXT-PAGE-TWO"));
        assert!(after_views[2].has_marker("TEXT-PAGE-THREE"));
        assert_eq!(
            after_views
                .iter()
                .map(|view| (view.width, view.height))
                .collect::<Vec<_>>(),
            vec![(306, 396), (420, 500), (612, 792)]
        );
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn jpeg_input_is_downsampled_and_reencoded() -> TestResult {
        let dir = TempDir::new("compress-jpeg-input")?;
        let mut fixture = CompressFixture::new()?;
        let mut entries = rgb_entries(1000, 800);
        entries.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let jpeg = encode_test_jpeg(1000, 800, 95)?;
        let original_jpeg_len = jpeg.len();
        let image_id = fixture.add_image(entries, jpeg)?;
        let mut xobjects = Dictionary::new();
        xobjects.set("Im0", Object::Reference(image_id));
        fixture.add_page(
            306,
            396,
            "JPEG-INPUT",
            "q 306 0 0 396 0 0 cm /Im0 Do Q",
            xobjects,
        )?;
        let input = dir.path().join("jpeg input.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let output = dir.path().join("jpeg input out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert!(!report.kept_original);
        assert_eq!(report.images_processed, 1);
        assert_eq!(report.images_skipped, 0);
        let document = Document::load(&output)?;
        let stream = image_stream(&document, image_id)?;
        assert_eq!(filter_name(stream)?, "DCTDecode");
        assert_eq!(color_space_name(stream)?, "DeviceRGB");
        assert_eq!(stream.dict.get(b"Width")?.as_i64()?, 850);
        assert_eq!(stream.dict.get(b"Height")?.as_i64()?, 680);
        assert!(stream.content.len() < original_jpeg_len);
        let decoded = image::load_from_memory_with_format(&stream.content, ImageFormat::Jpeg)?;
        assert_eq!((decoded.width(), decoded.height()), (850, 680));
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn filtered_inverted_cmyk_and_corrupt_images_are_handled() -> TestResult {
        let dir = TempDir::new("compress-raw-variants")?;
        let mut fixture = CompressFixture::new()?;
        let small_page_draw = "q 72 0 0 72 0 0 cm /{} Do Q";

        // Flate-compressed, inverted RGB samples: 400 x 300 at 400 DPI.
        let mut inverted_entries = rgb_entries(400, 300);
        inverted_entries.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        inverted_entries.set(
            "Decode",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
                Object::Integer(1),
                Object::Integer(0),
            ]),
        );
        let inverted_id = fixture.add_image(inverted_entries, deflate(&noise_rgb(400, 300))?)?;

        // Raw CMYK samples: 400 x 300 at 400 DPI.
        let mut cmyk_entries = rgb_entries(400, 300);
        cmyk_entries.set("ColorSpace", Object::Name(b"DeviceCMYK".to_vec()));
        let mut cmyk_pixels = Vec::with_capacity(400 * 300 * 4);
        let mut state: u32 = 0x4D59_4B43;
        for _ in 0..400 * 300 {
            for _ in 0..4 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                cmyk_pixels.push((state >> 24) as u8);
            }
        }
        let cmyk_id = fixture.add_image(cmyk_entries, cmyk_pixels)?;

        // A DCT image whose bytes are not a JPEG at all.
        let mut broken_entries = rgb_entries(1000, 800);
        broken_entries.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let broken_id = fixture.add_image(broken_entries, b"this is not a jpeg stream".to_vec())?;

        // Raw RGB image with far too few sample bytes.
        let short_id = fixture.add_image(rgb_entries(1000, 800), b"too short".to_vec())?;

        let mut xobjects = Dictionary::new();
        xobjects.set("ImInverted", Object::Reference(inverted_id));
        xobjects.set("ImCmyk", Object::Reference(cmyk_id));
        xobjects.set("ImBroken", Object::Reference(broken_id));
        xobjects.set("ImShort", Object::Reference(short_id));
        let drawing = ["ImInverted", "ImCmyk", "ImBroken", "ImShort"]
            .iter()
            .map(|name| small_page_draw.replace("{}", name))
            .collect::<Vec<_>>()
            .join("\n");
        fixture.add_page(306, 396, "RAW-VARIANTS", &drawing, xobjects)?;
        let input = dir.path().join("raw variants.pdf");
        fixture.write(&input)?;
        let original_hash = content_hash(&input)?;
        let output = dir.path().join("raw variants out.pdf");

        let report = compress(&input, CompressLevel::Light, &output, &noop, &flag())?;

        assert_eq!(report.images_processed, 2);
        assert_eq!(report.images_skipped, 2);
        assert!(has_warning(&report, "JPEG decode failed"));
        assert!(has_warning(&report, "sample data is too short"));
        let document = Document::load(&output)?;
        for id in [inverted_id, cmyk_id] {
            let stream = image_stream(&document, id)?;
            assert_eq!(filter_name(stream)?, "DCTDecode");
            assert_eq!(color_space_name(stream)?, "DeviceRGB");
            assert_eq!(stream.dict.get(b"Width")?.as_i64()?, 200);
            assert_eq!(stream.dict.get(b"Height")?.as_i64()?, 150);
            assert!(stream.dict.get(b"Decode").is_err());
        }
        let broken = image_stream(&document, broken_id)?;
        assert_eq!(broken.content, b"this is not a jpeg stream");
        let short = image_stream(&document, short_id)?;
        assert_eq!(short.content, b"too short");
        assert_eq!(inspect_pdf(&output)?.page_count, Some(1));
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn cancellation_before_start_and_from_progress_callback_leaves_no_files() -> TestResult {
        let dir = TempDir::new("compress-cancel")?;
        let input = dir.path().join("cancel me.pdf");
        write_large_image_pdf(&input)?;
        let original_hash = content_hash(&input)?;

        // Pre-cancelled: returns immediately and writes nothing.
        let output = dir.path().join("cancelled early.pdf");
        let cancel = Arc::new(AtomicBool::new(true));
        let error = match compress(&input, CompressLevel::Light, &output, &noop, &cancel) {
            Err(error) => error,
            Ok(_) => return Err("pre-cancelled compression must fail".into()),
        };
        assert_eq!(error.code(), ErrorCode::Cancelled);
        assert!(!output.exists());
        assert_eq!(dir_names(dir.path())?, vec!["cancel me.pdf".to_owned()]);

        // Cancelled from the progress callback after the single image finishes.
        let output = dir.path().join("cancelled late.pdf");
        let cancel = flag();
        let events = Mutex::new(Vec::new());
        let progress = |current: u32, total: u32| {
            let mut events = match events.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            events.push((current, total));
            if current >= total {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let error = match compress(&input, CompressLevel::Light, &output, &progress, &cancel) {
            Err(error) => error,
            Ok(_) => return Err("progress-cancelled compression must fail".into()),
        };
        assert_eq!(error.code(), ErrorCode::Cancelled);
        assert!(!output.exists());
        let recorded = match events.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        assert_eq!(recorded.first().copied(), Some((0, 1)));
        assert_eq!(recorded.last().copied(), Some((1, 1)));
        assert_eq!(dir_names(dir.path())?, vec!["cancel me.pdf".to_owned()]);
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn arabic_filenames_and_paths_with_spaces_round_trip() -> TestResult {
        let dir = TempDir::new("compress-arabic")?;
        let folder = dir.path().join("مجلد اختبار مع مسافات");
        fs::create_dir_all(&folder)?;
        let input = folder.join("ملف الإدخال الأصلي.pdf");
        write_large_image_pdf(&input)?;
        let original_hash = content_hash(&input)?;
        let output = folder.join("ملف النتيجة المضغوطة.pdf");

        let report = compress(&input, CompressLevel::Medium, &output, &noop, &flag())?;

        assert!(!report.kept_original);
        assert_eq!(report.images_processed, 1);
        assert!(output.exists());
        let info = inspect_pdf(&output)?;
        assert_eq!(info.status, PdfStatus::Valid);
        assert_eq!(info.page_count, Some(1));
        let views = page_views(&output)?;
        assert!(views[0].has_marker("LARGE-IMAGE"));
        let mut names = dir_names(&folder)?;
        names.sort();
        let mut expected = vec![
            "ملف الإدخال الأصلي.pdf".to_owned(),
            "ملف النتيجة المضغوطة.pdf".to_owned(),
        ];
        expected.sort();
        assert_eq!(names, expected, "no temporary files may be left behind");
        assert_eq!(content_hash(&input)?, original_hash);
        Ok(())
    }

    #[test]
    fn error_cases_missing_same_output_and_password_protected() -> TestResult {
        let dir = TempDir::new("compress-errors")?;

        // Missing input.
        let missing = dir.path().join("missing.pdf");
        let output = dir.path().join("missing out.pdf");
        let error = match compress(&missing, CompressLevel::Light, &output, &noop, &flag()) {
            Err(error) => error,
            Ok(_) => return Err("missing input must fail".into()),
        };
        assert!(matches!(error, PdfError::FileNotFound { .. }));
        assert_eq!(error.code(), ErrorCode::FileNotFound);
        assert!(!output.exists());

        // Output path equal to input path.
        let input = dir.path().join("same.pdf");
        write_large_image_pdf(&input)?;
        let original_hash = content_hash(&input)?;
        let error = match compress(&input, CompressLevel::Light, &input, &noop, &flag()) {
            Err(error) => error,
            Ok(_) => return Err("output equal to input must fail".into()),
        };
        match &error {
            PdfError::Io(io_error) => {
                assert_eq!(io_error.kind(), std::io::ErrorKind::InvalidInput);
            }
            other => return Err(format!("unexpected same-output error: {other}").into()),
        }
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(content_hash(&input)?, original_hash);
        assert_eq!(dir_names(dir.path())?, vec!["same.pdf".to_owned()]);

        // Password-protected input.
        let protected = dir.path().join("protected.pdf");
        let spec = PdfSpec::new(vec![PageSpec::new("SECRET", 612, 792)]).encrypted("secret");
        write_pdf(&protected, &spec)?;
        let protected_hash = content_hash(&protected)?;
        let protected_out = dir.path().join("protected out.pdf");
        let error = match compress(
            &protected,
            CompressLevel::Strong,
            &protected_out,
            &noop,
            &flag(),
        ) {
            Err(error) => error,
            Ok(_) => return Err("encrypted input must fail".into()),
        };
        assert_eq!(error.code(), ErrorCode::PasswordProtected);
        assert!(!protected_out.exists());
        assert_eq!(content_hash(&protected)?, protected_hash);
        Ok(())
    }

    fn collect_pdfs(
        directory: &Path,
        pdfs: &mut Vec<PathBuf>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut entries = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                collect_pdfs(&path, pdfs)?;
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
            {
                pdfs.push(path);
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "manual test: prints before/after sizes for PDFs under test-assets/"]
    fn manual_compress_test_assets() -> TestResult {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("test-assets");
        if !assets.is_dir() {
            println!(
                "test-assets directory not found at {}; nothing to do",
                assets.display()
            );
            return Ok(());
        }
        let mut pdfs = Vec::new();
        collect_pdfs(&assets, &mut pdfs)?;
        if pdfs.is_empty() {
            println!("no PDF files found under {}", assets.display());
            return Ok(());
        }
        let dir = TempDir::new("compress-manual")?;
        for (index, pdf) in pdfs.iter().enumerate() {
            println!("== {} ==", pdf.display());
            let original = fs::metadata(pdf)?.len();
            println!("  original: {original} bytes");
            for level in [
                CompressLevel::Light,
                CompressLevel::Medium,
                CompressLevel::Strong,
            ] {
                let output = dir.path().join(format!("manual-{index}-{level:?}.pdf"));
                match compress(pdf, level, &output, &noop, &flag()) {
                    Ok(report) => {
                        println!(
                            "  {level:?}: {} bytes ({:.2}% saved), processed={}, skipped={}, kept_original={}",
                            report.new_size,
                            report.saved_percent,
                            report.images_processed,
                            report.images_skipped,
                            report.kept_original
                        );
                        for warning in &report.warnings {
                            println!("    warning: {warning}");
                        }
                    }
                    Err(error) => {
                        println!("  {level:?}: error {} ({error})", error.code());
                    }
                }
            }
        }
        Ok(())
    }
}

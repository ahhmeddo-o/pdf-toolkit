//! Test-only filesystem helpers, programmatic PDF fixtures, and readers used
//! to verify generated outputs.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::ZlibDecoder;
use image::codecs::bmp::BmpEncoder;
use image::codecs::jpeg::{JpegEncoder, PixelDensity, PixelDensityUnit};
use image::codecs::png::PngEncoder;
use image::codecs::tiff::TiffEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder};
use lopdf::{
    dictionary, Dictionary, Document, EncryptionState, EncryptionVersion, Object, ObjectId,
    Permissions, Stream,
};

use crate::error::PdfError;

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// A unique temporary directory removed when the value is dropped.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(label: &str) -> Result<Self, PdfError> {
        for _ in 0..1024 {
            let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("pdf-core-{label}-{}-{id}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(PdfError::Io(error)),
            }
        }

        Err(PdfError::Io(io::Error::new(
            ErrorKind::AlreadyExists,
            "could not create a unique test directory",
        )))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// FNV-1a 64-bit hash of the complete file contents.
///
/// Tests compare this value before and after every operation (and compare
/// whole byte contents where useful) to prove inputs are never modified.
pub(crate) fn content_hash(path: &Path) -> Result<u64, PdfError> {
    let bytes = fs::read(path)?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok(hash)
}

/// Sorted file names directly inside `directory`.
pub(crate) fn dir_names(directory: &Path) -> Result<Vec<String>, PdfError> {
    let mut names = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// A page description for programmatic PDF fixtures.
#[derive(Debug, Clone)]
pub(crate) struct PageSpec {
    pub(crate) marker: String,
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) rotate: Option<i64>,
    pub(crate) own_media_box: bool,
    pub(crate) own_resources: bool,
}

impl PageSpec {
    pub(crate) fn new(marker: &str, width: i64, height: i64) -> Self {
        Self {
            marker: marker.to_owned(),
            width,
            height,
            rotate: None,
            own_media_box: true,
            own_resources: true,
        }
    }

    pub(crate) fn rotated(marker: &str, width: i64, height: i64, degrees: i64) -> Self {
        let mut page = Self::new(marker, width, height);
        page.rotate = Some(degrees);
        page
    }

    /// A page with no own `/MediaBox` or `/Resources`, so both must come from
    /// ancestor `Pages` nodes. Its rotation also comes from an ancestor.
    pub(crate) fn inherited(marker: &str) -> Self {
        Self {
            marker: marker.to_owned(),
            width: 0,
            height: 0,
            rotate: None,
            own_media_box: false,
            own_resources: false,
        }
    }

    pub(crate) fn without_resources(mut self) -> Self {
        self.own_resources = false;
        self
    }
}

/// A bookmark description for programmatic PDF fixtures.
#[derive(Debug, Clone)]
pub(crate) struct OutlineSpec {
    pub(crate) title: &'static str,
    /// 0-based page index.
    pub(crate) page: usize,
    pub(crate) open: bool,
    pub(crate) color: Option<[i64; 3]>,
    pub(crate) flags: Option<i64>,
    pub(crate) action: bool,
    pub(crate) named: bool,
    pub(crate) children: Vec<OutlineSpec>,
}

impl OutlineSpec {
    pub(crate) fn new(title: &'static str, page: usize) -> Self {
        Self {
            title,
            page,
            open: true,
            color: None,
            flags: None,
            action: false,
            named: false,
            children: Vec::new(),
        }
    }

    pub(crate) fn closed(mut self) -> Self {
        self.open = false;
        self
    }

    pub(crate) fn colored(mut self, color: [i64; 3]) -> Self {
        self.color = Some(color);
        self
    }

    pub(crate) fn flagged(mut self, flags: i64) -> Self {
        self.flags = Some(flags);
        self
    }

    pub(crate) fn via_action(mut self) -> Self {
        self.action = true;
        self
    }

    pub(crate) fn via_name(mut self) -> Self {
        self.named = true;
        self
    }

    pub(crate) fn with_children(mut self, children: Vec<OutlineSpec>) -> Self {
        self.children = children;
        self
    }
}

/// Full description of a generated test PDF.
#[derive(Debug, Clone)]
pub(crate) struct PdfSpec {
    pub(crate) pages: Vec<PageSpec>,
    pub(crate) root_media_box: Option<(i64, i64)>,
    pub(crate) root_rotate: Option<i64>,
    pub(crate) root_resources: bool,
    pub(crate) group_start: Option<usize>,
    pub(crate) group_media_box: Option<(i64, i64)>,
    pub(crate) group_rotate: Option<i64>,
    pub(crate) outlines: Vec<OutlineSpec>,
    pub(crate) user_password: Option<String>,
}

impl PdfSpec {
    pub(crate) fn new(pages: Vec<PageSpec>) -> Self {
        Self {
            pages,
            root_media_box: None,
            root_rotate: None,
            root_resources: true,
            group_start: None,
            group_media_box: None,
            group_rotate: None,
            outlines: Vec::new(),
            user_password: None,
        }
    }

    pub(crate) fn with_outlines(mut self, outlines: Vec<OutlineSpec>) -> Self {
        self.outlines = outlines;
        self
    }

    pub(crate) fn encrypted(mut self, password: &str) -> Self {
        self.user_password = Some(password.to_owned());
        self
    }

    /// Puts `/MediaBox` and `/Rotate` on the root `/Pages` node.
    pub(crate) fn root_inherited(mut self, media_box: (i64, i64), rotate: i64) -> Self {
        self.root_media_box = Some(media_box);
        self.root_rotate = Some(rotate);
        self
    }

    /// Moves pages from `start` onward under an intermediate `/Pages` node
    /// that overrides `/MediaBox` and `/Rotate` but not `/Resources`.
    pub(crate) fn grouped_from(mut self, start: usize, media_box: (i64, i64), rotate: i64) -> Self {
        self.group_start = Some(start);
        self.group_media_box = Some(media_box);
        self.group_rotate = Some(rotate);
        self
    }
}

/// Generates a fixture PDF and writes it to `path`.
pub(crate) fn write_pdf(path: &Path, spec: &PdfSpec) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(path, build_pdf(spec)?)?;
    Ok(())
}

/// Generates a small, valid PDF in memory from `spec`.
pub(crate) fn build_pdf(spec: &PdfSpec) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut document = Document::with_version("1.5");
    document.trailer.set(
        "ID",
        Object::Array(vec![
            Object::string_literal("0123456789abcdef"),
            Object::string_literal("fedcba9876543210"),
        ]),
    );

    let font_id = document.try_add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    })?;
    let resources_id = document.try_add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    })?;

    let pages_root_id = document.try_new_object_id()?;
    let group_id = match spec.group_start {
        Some(start) if start < spec.pages.len() => Some(document.try_new_object_id()?),
        _ => None,
    };

    let mut root_kids: Vec<Object> = Vec::new();
    let mut group_kids: Vec<Object> = Vec::new();
    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(spec.pages.len());

    for (index, page_spec) in spec.pages.iter().enumerate() {
        let in_group = group_id.is_some() && spec.group_start.is_some_and(|start| index >= start);
        let parent_id = match group_id {
            Some(group_id) if in_group => group_id,
            _ => pages_root_id,
        };

        let content = format!("BT /F1 12 Tf 72 720 Td ({}) Tj ET", page_spec.marker);
        let content_id =
            document.try_add_object(Stream::new(Dictionary::new(), content.into_bytes()))?;

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(parent_id));
        page.set("Contents", Object::Reference(content_id));
        if page_spec.own_media_box {
            page.set("MediaBox", media_box(page_spec.width, page_spec.height));
        }
        if page_spec.own_resources {
            page.set("Resources", Object::Reference(resources_id));
        }
        if let Some(rotate) = page_spec.rotate {
            page.set("Rotate", Object::Integer(rotate));
        }

        let page_id = document.try_add_object(page)?;
        page_ids.push(page_id);
        let reference = Object::Reference(page_id);
        if in_group {
            group_kids.push(reference);
        } else {
            root_kids.push(reference);
        }
    }

    if let Some(group_id) = group_id {
        let group_count = i64::try_from(group_kids.len())?;
        let mut group = Dictionary::new();
        group.set("Type", Object::Name(b"Pages".to_vec()));
        group.set("Parent", Object::Reference(pages_root_id));
        group.set("Count", Object::Integer(group_count));
        group.set("Kids", Object::Array(std::mem::take(&mut group_kids)));
        if let Some((width, height)) = spec.group_media_box {
            group.set("MediaBox", media_box(width, height));
        }
        if let Some(rotate) = spec.group_rotate {
            group.set("Rotate", Object::Integer(rotate));
        }
        document.objects.insert(group_id, Object::Dictionary(group));
        root_kids.push(Object::Reference(group_id));
    }

    let mut root = Dictionary::new();
    root.set("Type", Object::Name(b"Pages".to_vec()));
    root.set("Count", Object::Integer(i64::try_from(spec.pages.len())?));
    root.set("Kids", Object::Array(root_kids));
    if let Some((width, height)) = spec.root_media_box {
        root.set("MediaBox", media_box(width, height));
    }
    if let Some(rotate) = spec.root_rotate {
        root.set("Rotate", Object::Integer(rotate));
    }
    if spec.root_resources {
        root.set("Resources", Object::Reference(resources_id));
    }
    document
        .objects
        .insert(pages_root_id, Object::Dictionary(root));

    let mut named = Vec::new();
    let outline_root = build_outlines(&mut document, &page_ids, &spec.outlines, &mut named)?;

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    if let Some(outline_root) = outline_root {
        catalog.set("Outlines", Object::Reference(outline_root));
    }
    if !named.is_empty() {
        let mut names_array = Vec::with_capacity(named.len() * 2);
        for (name, page_id) in named {
            names_array.push(Object::string_literal(name));
            names_array.push(Object::Array(vec![
                Object::Reference(page_id),
                Object::Name(b"Fit".to_vec()),
            ]));
        }
        let mut dests = Dictionary::new();
        dests.set("Names", Object::Array(names_array));
        let mut names = Dictionary::new();
        names.set("Dests", Object::Dictionary(dests));
        catalog.set("Names", Object::Dictionary(names));
    }
    let catalog_id = document.try_add_object(catalog)?;
    document.trailer.set("Root", Object::Reference(catalog_id));

    if let Some(password) = &spec.user_password {
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &document,
            owner_password: "owner-secret",
            user_password: password.as_str(),
            key_length: 128,
            permissions: Permissions::all(),
        })?;
        document.encrypt(&state)?;
    }

    let mut bytes = Vec::new();
    document.save_to(&mut bytes)?;
    Ok(bytes)
}

fn media_box(width: i64, height: i64) -> Object {
    Object::Array(vec![
        Object::Integer(0),
        Object::Integer(0),
        Object::Integer(width),
        Object::Integer(height),
    ])
}

fn build_outlines(
    document: &mut Document,
    page_ids: &[ObjectId],
    items: &[OutlineSpec],
    named: &mut Vec<(Vec<u8>, ObjectId)>,
) -> Result<Option<ObjectId>, Box<dyn std::error::Error>> {
    if items.is_empty() {
        return Ok(None);
    }
    let root_id = document.try_new_object_id()?;
    let (first, last, count) = build_outline_siblings(document, page_ids, items, root_id, named)?;

    let mut root = Dictionary::new();
    root.set("Type", Object::Name(b"Outlines".to_vec()));
    if let Some(first) = first {
        root.set("First", Object::Reference(first));
    }
    if let Some(last) = last {
        root.set("Last", Object::Reference(last));
    }
    root.set("Count", Object::Integer(count));
    document.objects.insert(root_id, Object::Dictionary(root));
    Ok(Some(root_id))
}

type OutlineSiblings = (Option<ObjectId>, Option<ObjectId>, i64);

fn build_outline_siblings(
    document: &mut Document,
    page_ids: &[ObjectId],
    items: &[OutlineSpec],
    parent: ObjectId,
    named: &mut Vec<(Vec<u8>, ObjectId)>,
) -> Result<OutlineSiblings, Box<dyn std::error::Error>> {
    if items.is_empty() {
        return Ok((None, None, 0));
    }

    let mut ids = Vec::with_capacity(items.len());
    for _ in items {
        ids.push(document.try_new_object_id()?);
    }

    let mut visible: i64 = 0;
    for (index, item) in items.iter().enumerate() {
        let Some(&id) = ids.get(index) else {
            return Err("fixture outline id is missing".into());
        };
        let page_id = *page_ids
            .get(item.page)
            .ok_or("fixture outline targets an unknown page")?;
        let (first_child, last_child, descendants) =
            build_outline_siblings(document, page_ids, &item.children, id, named)?;

        let mut dictionary = Dictionary::new();
        dictionary.set("Title", Object::string_literal(item.title));
        dictionary.set("Parent", Object::Reference(parent));
        if index > 0 {
            if let Some(&previous) = ids.get(index - 1) {
                dictionary.set("Prev", Object::Reference(previous));
            }
        }
        if let Some(&next) = ids.get(index + 1) {
            dictionary.set("Next", Object::Reference(next));
        }
        if let Some(first_child) = first_child {
            dictionary.set("First", Object::Reference(first_child));
        }
        if let Some(last_child) = last_child {
            dictionary.set("Last", Object::Reference(last_child));
        }
        if !item.children.is_empty() {
            let signed = if item.open { descendants } else { -descendants };
            dictionary.set("Count", Object::Integer(signed));
        }
        if let Some(color) = item.color {
            dictionary.set(
                "C",
                Object::Array(color.iter().map(|&value| Object::Integer(value)).collect()),
            );
        }
        if let Some(flags) = item.flags {
            dictionary.set("F", Object::Integer(flags));
        }

        if item.named {
            let name = format!("named-dest-{}", named.len() + 1).into_bytes();
            named.push((name.clone(), page_id));
            dictionary.set("Dest", Object::string_literal(name));
        } else {
            let destination = Object::Array(vec![
                Object::Reference(page_id),
                Object::Name(b"Fit".to_vec()),
            ]);
            if item.action {
                let mut action = Dictionary::new();
                action.set("S", Object::Name(b"GoTo".to_vec()));
                action.set("D", destination);
                dictionary.set("A", Object::Dictionary(action));
            } else {
                dictionary.set("Dest", destination);
            }
        }

        document.objects.insert(id, Object::Dictionary(dictionary));
        visible = visible.saturating_add(1);
        if item.open {
            visible = visible.saturating_add(descendants);
        }
    }

    Ok((ids.first().copied(), ids.last().copied(), visible))
}

/// Effective, explicitly stored page properties read back from an output PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageView {
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) rotation: i64,
    /// True when the page dictionary itself has `/Resources` with a `/Font`.
    pub(crate) resources_with_font: bool,
    pub(crate) content: String,
}

impl PageView {
    pub(crate) fn has_marker(&self, marker: &str) -> bool {
        self.content.contains(&format!("({marker}) Tj"))
    }
}

/// Loads a saved PDF and reads each page's own attributes (no inheritance
/// resolution, so missing materialized values show up as test failures).
pub(crate) fn page_views(path: &Path) -> Result<Vec<PageView>, Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let document = Document::load_mem(&bytes)?;
    let mut views = Vec::new();
    for (_number, page_id) in document.get_pages() {
        let page = document.get_dictionary(page_id)?;
        let media = page.get_deref(b"MediaBox", &document)?;
        let coordinates = media.as_array()?;
        let [x0, y0, x1, y1] = coordinates.as_slice() else {
            return Err(format!("page MediaBox has {} entries", coordinates.len()).into());
        };
        let width = x1.as_i64()? - x0.as_i64()?;
        let height = y1.as_i64()? - y0.as_i64()?;
        let rotation = page
            .get_deref(b"Rotate", &document)
            .ok()
            .and_then(|object| object.as_i64().ok())
            .unwrap_or(0);
        let resources_with_font = match page.get(b"Resources") {
            Ok(Object::Reference(id)) => document
                .get_dictionary(*id)
                .map(|dictionary| dictionary.get(b"Font").is_ok())
                .unwrap_or(false),
            Ok(Object::Dictionary(dictionary)) => dictionary.get(b"Font").is_ok(),
            _ => false,
        };
        let content_bytes = document.get_page_content(page_id);
        views.push(PageView {
            width,
            height,
            rotation,
            resources_with_font,
            content: String::from_utf8_lossy(&content_bytes).into_owned(),
        });
    }
    Ok(views)
}

/// One bookmark as read back from an output PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutlineNode {
    pub(crate) title: String,
    /// 1-based output page number.
    pub(crate) page: u32,
    pub(crate) closed: bool,
    pub(crate) color: Option<Vec<i64>>,
    pub(crate) flags: Option<i64>,
    pub(crate) children: Vec<OutlineNode>,
}

pub(crate) fn outline_leaf(title: &str, page: u32) -> OutlineNode {
    OutlineNode {
        title: title.to_owned(),
        page,
        closed: false,
        color: None,
        flags: None,
        children: Vec::new(),
    }
}

/// Walks the outline tree of a saved PDF and checks sibling `/Prev` links.
pub(crate) fn outline_tree(path: &Path) -> Result<Vec<OutlineNode>, Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let document = Document::load_mem(&bytes)?;
    let page_numbers: HashMap<ObjectId, u32> = document
        .get_pages()
        .into_iter()
        .map(|(number, id)| (id, number))
        .collect();
    let catalog = document.catalog()?;
    let Some(outlines) = catalog.get(b"Outlines").ok() else {
        return Ok(Vec::new());
    };
    let outlines_dictionary = resolve_dictionary(&document, outlines)?;
    let Some(first) = outlines_dictionary.get(b"First").ok() else {
        return Ok(Vec::new());
    };
    let mut visited = HashSet::new();
    read_outline_list(&document, &page_numbers, first.clone(), &mut visited, 0)
}

fn resolve_dictionary<'a>(
    document: &'a Document,
    object: &'a Object,
) -> Result<&'a Dictionary, Box<dyn std::error::Error>> {
    let mut current = object;
    for _ in 0..32 {
        match current {
            Object::Reference(id) => {
                current = document
                    .objects
                    .get(id)
                    .ok_or("dangling reference in outline structure")?;
            }
            _ => break,
        }
    }
    match current {
        Object::Dictionary(dictionary) => Ok(dictionary),
        _ => Err("expected a dictionary in outline structure".into()),
    }
}

fn read_outline_list(
    document: &Document,
    page_numbers: &HashMap<ObjectId, u32>,
    first: Object,
    visited: &mut HashSet<ObjectId>,
    depth: usize,
) -> Result<Vec<OutlineNode>, Box<dyn std::error::Error>> {
    if depth > 64 {
        return Err("outline hierarchy is too deep".into());
    }

    let mut nodes = Vec::new();
    let mut previous: Option<ObjectId> = None;
    let mut current = Some(first);

    while let Some(object) = current.take() {
        let Object::Reference(item_id) = object else {
            return Err("outline item is not an indirect reference".into());
        };
        if !visited.insert(item_id) {
            return Err("outline list contains a cycle".into());
        }
        let item = document.get_dictionary(item_id)?;

        match (previous, item.get(b"Prev")) {
            (Some(expected), Ok(Object::Reference(actual))) if *actual == expected => {}
            (None, Err(_)) => {}
            _ => return Err("outline item /Prev does not match its previous sibling".into()),
        }
        previous = Some(item_id);

        let title = match item.get_deref(b"Title", document)? {
            Object::String(bytes, _) => String::from_utf8_lossy(bytes).into_owned(),
            _ => return Err("outline item has no string title".into()),
        };
        let destination = item.get_deref(b"Dest", document)?;
        let Some(page_reference) = destination.as_array()?.first() else {
            return Err("outline destination is empty".into());
        };
        let Object::Reference(page_id) = page_reference else {
            return Err("outline destination does not reference a page".into());
        };
        let page = *page_numbers
            .get(page_id)
            .ok_or("outline destination references a non-page object")?;
        let closed = item
            .get(b"Count")
            .ok()
            .and_then(|count| count.as_i64().ok())
            .map(|count| count < 0)
            .unwrap_or(false);
        let color = match item.get_deref(b"C", document) {
            Ok(object) => Some(
                object
                    .as_array()?
                    .iter()
                    .map(|value| value.as_i64())
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Err(_) => None,
        };
        let flags = match item.get_deref(b"F", document) {
            Ok(object) => Some(object.as_i64()?),
            Err(_) => None,
        };
        let children = match item.get(b"First").ok() {
            Some(first_child) => read_outline_list(
                document,
                page_numbers,
                first_child.clone(),
                visited,
                depth + 1,
            )?,
            None => Vec::new(),
        };

        nodes.push(OutlineNode {
            title,
            page,
            closed,
            color,
            flags,
            children,
        });
        current = item.get(b"Next").ok().cloned();
    }

    Ok(nodes)
}

// ---------------------------------------------------------------------------
// Image fixtures
// ---------------------------------------------------------------------------

/// Encodes 8-bit RGB pixels as a baseline JPEG, optionally with a JFIF density.
pub(crate) fn jpeg_rgb(
    width: u32,
    height: u32,
    pixels: &[u8],
    density: Option<(u16, u16, PixelDensityUnit)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    jpeg(width, height, pixels, ExtendedColorType::Rgb8, density)
}

/// Encodes 8-bit grayscale pixels as a baseline JPEG.
pub(crate) fn jpeg_gray(
    width: u32,
    height: u32,
    pixels: &[u8],
    density: Option<(u16, u16, PixelDensityUnit)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    jpeg(width, height, pixels, ExtendedColorType::L8, density)
}

fn jpeg(
    width: u32,
    height: u32,
    pixels: &[u8],
    color: ExtendedColorType,
    density: Option<(u16, u16, PixelDensityUnit)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
    if let Some((x, y, unit)) = density {
        encoder.set_pixel_density(PixelDensity {
            density: (x, y),
            unit,
        });
    }
    encoder.write_image(pixels, width, height, color)?;
    Ok(bytes)
}

/// Encodes 8-bit RGBA pixels as a PNG, optionally carrying an EXIF block.
pub(crate) fn png_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    png(width, height, pixels, ExtendedColorType::Rgba8, exif)
}

/// Encodes 8-bit RGB pixels as a PNG, optionally carrying an EXIF block.
pub(crate) fn png_rgb(
    width: u32,
    height: u32,
    pixels: &[u8],
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    png(width, height, pixels, ExtendedColorType::Rgb8, exif)
}

/// Encodes 8-bit grayscale pixels as a PNG.
pub(crate) fn png_gray(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    png(width, height, pixels, ExtendedColorType::L8, None)
}

/// Encodes 8-bit grayscale-with-alpha pixels as a PNG.
pub(crate) fn png_gray_alpha(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    png(width, height, pixels, ExtendedColorType::La8, None)
}

/// Encodes 16-bit RGBA pixels (native endian input) as a PNG.
pub(crate) fn png_rgba16(
    width: u32,
    height: u32,
    pixels: &[u16],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::with_capacity(pixels.len().saturating_mul(2));
    for value in pixels {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    png(width, height, &bytes, ExtendedColorType::Rgba16, None)
}

/// Encodes 16-bit grayscale pixels (native endian input) as a PNG.
pub(crate) fn png_gray16(
    width: u32,
    height: u32,
    pixels: &[u16],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::with_capacity(pixels.len().saturating_mul(2));
    for value in pixels {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    png(width, height, &bytes, ExtendedColorType::L16, None)
}

/// Encodes 16-bit grayscale-with-alpha pixels (native endian input) as a PNG.
pub(crate) fn png_gray_alpha16(
    width: u32,
    height: u32,
    pixels: &[u16],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::with_capacity(pixels.len().saturating_mul(2));
    for value in pixels {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    png(width, height, &bytes, ExtendedColorType::La16, None)
}

fn png(
    width: u32,
    height: u32,
    pixels: &[u8],
    color: ExtendedColorType,
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif.to_vec())?;
    }
    encoder.write_image(pixels, width, height, color)?;
    Ok(bytes)
}

/// Encodes 8-bit RGBA pixels as a lossless WebP, optionally carrying EXIF.
pub(crate) fn webp_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    exif: Option<&[u8]>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    let mut encoder = WebPEncoder::new_lossless(&mut bytes);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif.to_vec())?;
    }
    encoder.write_image(pixels, width, height, ExtendedColorType::Rgba8)?;
    Ok(bytes)
}

/// Encodes 8-bit RGB pixels as a BMP.
pub(crate) fn bmp_rgb(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    BmpEncoder::new(&mut bytes).encode(pixels, width, height, ExtendedColorType::Rgb8)?;
    Ok(bytes)
}

/// Encodes 8-bit RGB pixels as an uncompressed TIFF.
pub(crate) fn tiff_rgb(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    tiff(width, height, pixels, ExtendedColorType::Rgb8)
}

/// Encodes 8-bit grayscale pixels as an uncompressed TIFF.
pub(crate) fn tiff_gray(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    tiff(width, height, pixels, ExtendedColorType::L8)
}

/// Encodes 8-bit RGBA pixels as an uncompressed TIFF.
pub(crate) fn tiff_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    tiff(width, height, pixels, ExtendedColorType::Rgba8)
}

fn tiff(
    width: u32,
    height: u32,
    pixels: &[u8],
    color: ExtendedColorType,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    let cursor = Cursor::new(&mut bytes);
    TiffEncoder::new(cursor).write_image(pixels, width, height, color)?;
    Ok(bytes)
}

/// Builds a little-endian TIFF/EXIF block with an IFD0 containing the
/// requested orientation, resolution, and resolution unit tags.
pub(crate) fn exif_tiff(
    orientation: Option<u8>,
    resolution: Option<(f64, f64)>,
    unit: Option<u16>,
) -> Vec<u8> {
    #[derive(Clone, Copy)]
    enum Value {
        Short(u16),
        Rational(f64),
    }

    let mut entries: Vec<(u16, u16, u32, Value)> = Vec::new();
    if let Some(orientation) = orientation {
        entries.push((0x0112, 3, 1, Value::Short(u16::from(orientation))));
    }
    if let Some((x, _)) = resolution {
        entries.push((0x011A, 5, 1, Value::Rational(x)));
    }
    if let Some((_, y)) = resolution {
        entries.push((0x011B, 5, 1, Value::Rational(y)));
    }
    if let Some(unit) = unit {
        entries.push((0x0128, 3, 1, Value::Short(unit)));
    }

    let ifd_size = entries.len().saturating_mul(12);
    let extras_start = 8usize
        .saturating_add(2)
        .saturating_add(ifd_size)
        .saturating_add(4);
    let rational_count = entries
        .iter()
        .filter(|(_, _, _, value)| matches!(value, Value::Rational(_)))
        .count();

    let mut bytes = Vec::with_capacity(extras_start + rational_count * 8);
    bytes.extend_from_slice(b"II");
    bytes.extend_from_slice(&42u16.to_le_bytes());
    bytes.extend_from_slice(&8u32.to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(entries.len()).unwrap_or(0).to_le_bytes());

    let mut extra_offset = extras_start;
    for (tag, field_type, count, value) in &entries {
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&field_type.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        match value {
            Value::Short(short) => {
                bytes.extend_from_slice(&short.to_le_bytes());
                bytes.extend_from_slice(&[0, 0]);
            }
            Value::Rational(_) => {
                let offset = u32::try_from(extra_offset).unwrap_or(0);
                bytes.extend_from_slice(&offset.to_le_bytes());
                extra_offset = extra_offset.saturating_add(8);
            }
        }
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());

    for (_, _, _, value) in &entries {
        if let Value::Rational(value) = value {
            let numerator = (value * 1_000_000.0).round().max(0.0) as u32;
            bytes.extend_from_slice(&numerator.to_le_bytes());
            bytes.extend_from_slice(&1_000_000u32.to_le_bytes());
        }
    }

    bytes
}

/// Inserts an `Exif\0\0` APP1 segment directly after a JPEG's start marker.
pub(crate) fn inject_jpeg_exif(
    jpeg: &[u8],
    exif: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return Err("fixture is not a JPEG".into());
    }
    let payload = exif.len().checked_add(6).ok_or("EXIF block is too large")?;
    let length = u16::try_from(payload.saturating_add(2))?;
    let mut out = Vec::with_capacity(jpeg.len() + payload + 2);
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(exif);
    out.extend_from_slice(&jpeg[2..]);
    Ok(out)
}

/// Builds a header-complete CMYK JPEG. `images_to_pdf` embeds JPEG files
/// without decoding, so the entropy-coded data is intentionally minimal.
pub(crate) fn synthetic_cmyk_jpeg(width: u16, height: u16, adobe: bool) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8];
    if adobe {
        bytes.extend_from_slice(&[0xFF, 0xEE, 0x00, 0x0E]);
        bytes.extend_from_slice(b"Adobe");
        bytes.extend_from_slice(&[0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00]);
    }
    bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x14, 0x08]);
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.push(4);
    for id in 1u8..=4 {
        bytes.extend_from_slice(&[id, 0x11, 0x00]);
    }
    bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x0E, 0x04]);
    for id in 1u8..=4 {
        bytes.extend_from_slice(&[id, 0x00]);
    }
    bytes.extend_from_slice(&[0x00, 0x3F, 0x00, 0x00, 0xFF, 0xD9]);
    bytes
}

/// Inserts a `pHYs` chunk with the requested DPI before the PNG `IEND` chunk.
pub(crate) fn png_with_phys(
    png: &[u8],
    dpi: (f64, f64),
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let position = png_chunk_position(png, b"IEND")?;
    let mut data = Vec::with_capacity(9);
    data.extend_from_slice(&dpi_to_pixels_per_meter(dpi.0).to_be_bytes());
    data.extend_from_slice(&dpi_to_pixels_per_meter(dpi.1).to_be_bytes());
    data.push(1);
    let chunk = png_chunk(b"pHYs", &data)?;
    let mut patched = Vec::with_capacity(png.len() + chunk.len());
    patched.extend_from_slice(&png[..position]);
    patched.extend_from_slice(&chunk);
    patched.extend_from_slice(&png[position..]);
    Ok(patched)
}

fn dpi_to_pixels_per_meter(dpi: f64) -> u32 {
    let value = (dpi / 0.0254).round();
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    if value >= f64::from(u32::MAX) {
        return u32::MAX;
    }
    value as u32
}

fn png_chunk_position(png: &[u8], wanted: &[u8; 4]) -> Result<usize, Box<dyn std::error::Error>> {
    let mut position = 8usize;
    while position + 8 <= png.len() {
        let header = &png[position..position + 8];
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if &header[4..8] == wanted {
            return Ok(position);
        }
        position = position
            .checked_add(12)
            .and_then(|value| value.checked_add(length))
            .ok_or("PNG chunk position overflow")?;
    }
    Err("PNG chunk not found".into())
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let length = u32::try_from(data.len())?;
    let mut chunk = Vec::with_capacity(12 + data.len());
    chunk.extend_from_slice(&length.to_be_bytes());
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    Ok(chunk)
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

/// Overwrites the BMP resolution fields (pixels per metre) in a 40+ byte DIB.
pub(crate) fn patch_bmp_dpi(
    bmp: &mut [u8],
    dpi: (u32, u32),
) -> Result<(), Box<dyn std::error::Error>> {
    if bmp.len() < 46 || !bmp.starts_with(b"BM") {
        return Err("fixture is not a complete BMP".into());
    }
    let header_size = u32::from_le_bytes([bmp[14], bmp[15], bmp[16], bmp[17]]);
    if header_size < 40 {
        return Err("BMP fixture does not use an info header".into());
    }
    bmp[38..42].copy_from_slice(&dpi_to_pixels_per_meter(f64::from(dpi.0)).to_le_bytes());
    bmp[42..46].copy_from_slice(&dpi_to_pixels_per_meter(f64::from(dpi.1)).to_le_bytes());
    Ok(())
}

/// Compresses `data` into a zlib stream, mirroring `/FlateDecode` streams.
pub(crate) fn deflate(data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

/// Decodes a zlib stream such as the `/FlateDecode` payload of an output image.
pub(crate) fn inflate(data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut decoder = ZlibDecoder::new(data);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

/// One image page read back from a generated PDF.
#[derive(Debug, Clone)]
pub(crate) struct ImagePageView {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) image_width: i64,
    pub(crate) image_height: i64,
    pub(crate) color_space: String,
    pub(crate) filter: String,
    pub(crate) decode: Option<Vec<i64>>,
    pub(crate) image_bytes: Vec<u8>,
    pub(crate) content: String,
}

/// Reads every page's real-valued MediaBox, its `/Im0` XObject, and its
/// decoded content stream from a generated PDF.
pub(crate) fn image_page_views(
    path: &Path,
) -> Result<Vec<ImagePageView>, Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let document = Document::load_mem(&bytes)?;
    let mut views = Vec::new();
    for (_number, page_id) in document.get_pages() {
        let page = document.get_dictionary(page_id)?;
        let media = page.get_deref(b"MediaBox", &document)?.as_array()?;
        let [x0, y0, x1, y1] = media.as_slice() else {
            return Err(format!("page MediaBox has {} entries", media.len()).into());
        };
        let width = x1.as_float_f64()? - x0.as_float_f64()?;
        let height = y1.as_float_f64()? - y0.as_float_f64()?;

        let resources = page.get_deref(b"Resources", &document)?.as_dict()?;
        let xobjects = resources.get_deref(b"XObject", &document)?.as_dict()?;
        let image_id = xobjects.get(b"Im0")?.as_reference()?;
        let image = document.get_object(image_id)?.as_stream()?;

        let decode = match image.dict.get(b"Decode") {
            Ok(object) => {
                let mut values = Vec::new();
                for item in object.as_array()? {
                    values.push(item.as_i64()?);
                }
                Some(values)
            }
            Err(_) => None,
        };

        let content = document.get_page_content(page_id);
        views.push(ImagePageView {
            width,
            height,
            image_width: image.dict.get(b"Width")?.as_i64()?,
            image_height: image.dict.get(b"Height")?.as_i64()?,
            color_space: String::from_utf8_lossy(image.dict.get(b"ColorSpace")?.as_name()?)
                .into_owned(),
            filter: String::from_utf8_lossy(image.dict.get(b"Filter")?.as_name()?).into_owned(),
            decode,
            image_bytes: image.content.clone(),
            content: String::from_utf8_lossy(&content).into_owned(),
        });
    }
    Ok(views)
}

// ---------------------------------------------------------------------------
// Compress fixture builder
// ---------------------------------------------------------------------------

/// Flexible builder for PDFs with image XObjects, Form XObjects, XMP metadata,
/// page thumbnails, and deliberately unreferenced objects.
pub(crate) struct CompressFixture {
    document: Document,
    pages_root_id: ObjectId,
    catalog_id: ObjectId,
    font_id: ObjectId,
    page_ids: Vec<ObjectId>,
}

impl CompressFixture {
    pub(crate) fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let mut document = Document::with_version("1.5");
        document.trailer.set(
            "ID",
            Object::Array(vec![
                Object::string_literal("0123456789abcdef"),
                Object::string_literal("fedcba9876543210"),
            ]),
        );
        let font_id = document.try_add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        })?;
        let pages_root_id = document.try_new_object_id()?;
        document
            .objects
            .insert(pages_root_id, Object::Dictionary(Dictionary::new()));
        let catalog_id = document.try_new_object_id()?;
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_root_id));
        document
            .objects
            .insert(catalog_id, Object::Dictionary(catalog));
        document.trailer.set("Root", Object::Reference(catalog_id));
        Ok(Self {
            document,
            pages_root_id,
            catalog_id,
            font_id,
            page_ids: Vec::new(),
        })
    }

    /// Adds an `/Image` XObject. `entries` supplies `/Width`, `/Height`,
    /// `/ColorSpace`, `/BitsPerComponent`, `/Filter`, and any mask entries.
    pub(crate) fn add_image(
        &mut self,
        entries: Dictionary,
        content: Vec<u8>,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let mut dict = entries;
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        let stream = Stream::new(dict, content);
        Ok(self.document.try_add_object(stream)?)
    }

    /// Adds a `/Form` XObject with its own `/Resources /XObject` dictionary.
    pub(crate) fn add_form(
        &mut self,
        xobjects: Dictionary,
        matrix: Option<[f64; 6]>,
        content: &str,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Form".to_vec()));
        dict.set(
            "BBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Real(1000.0),
                Object::Real(1000.0),
            ]),
        );
        let mut resources = Dictionary::new();
        resources.set("XObject", Object::Dictionary(xobjects));
        dict.set("Resources", Object::Dictionary(resources));
        if let Some(matrix) = matrix {
            dict.set(
                "Matrix",
                Object::Array(matrix.iter().map(|&value| Object::Real(value)).collect()),
            );
        }
        let stream = Stream::new(dict, content.as_bytes().to_vec());
        Ok(self.document.try_add_object(stream)?)
    }

    /// Adds a page with a text marker and extra drawing operators appended to
    /// its content stream.
    pub(crate) fn add_page(
        &mut self,
        width: i64,
        height: i64,
        marker: &str,
        drawing_ops: &str,
        xobjects: Dictionary,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let content = format!("BT /F1 12 Tf 10 10 Td ({marker}) Tj ET\n{drawing_ops}");
        let content_id = self
            .document
            .try_add_object(Stream::new(Dictionary::new(), content.into_bytes()))?;

        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(self.font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        if !xobjects.is_empty() {
            resources.set("XObject", Object::Dictionary(xobjects));
        }

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(self.pages_root_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(width),
                Object::Integer(height),
            ]),
        );
        page.set("Resources", Object::Dictionary(resources));
        page.set("Contents", Object::Reference(content_id));
        let page_id = self.document.try_add_object(page)?;
        self.page_ids.push(page_id);
        Ok(page_id)
    }

    /// Adds an indirect stream and returns its object ID.
    pub(crate) fn add_stream(
        &mut self,
        dict: Dictionary,
        content: Vec<u8>,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        Ok(self.document.try_add_object(Stream::new(dict, content))?)
    }

    /// Attaches an XMP metadata stream to the document catalog.
    pub(crate) fn set_xmp_metadata(
        &mut self,
        xmp: &str,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"Metadata".to_vec()));
        dict.set("Subtype", Object::Name(b"XML".to_vec()));
        let stream_id = self.add_stream(dict, xmp.as_bytes().to_vec())?;
        if let Some(Object::Dictionary(catalog)) = self.document.objects.get_mut(&self.catalog_id) {
            catalog.set("Metadata", Object::Reference(stream_id));
        }
        Ok(stream_id)
    }

    /// Attaches a `/Thumb` JPEG stream to the selected page.
    pub(crate) fn attach_thumbnail(
        &mut self,
        page_index: usize,
        width: i64,
        height: i64,
        jpeg: Vec<u8>,
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        let page_id = *self
            .page_ids
            .get(page_index)
            .ok_or("thumbnail page index is out of range")?;
        let mut dict = Dictionary::new();
        dict.set("Width", Object::Integer(width));
        dict.set("Height", Object::Integer(height));
        dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        dict.set("BitsPerComponent", Object::Integer(8));
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let thumb_id = self.add_stream(dict, jpeg)?;
        if let Some(Object::Dictionary(page)) = self.document.objects.get_mut(&page_id) {
            page.set("Thumb", Object::Reference(thumb_id));
        }
        Ok(thumb_id)
    }

    pub(crate) fn build(mut self) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut root = Dictionary::new();
        root.set("Type", Object::Name(b"Pages".to_vec()));
        root.set(
            "Count",
            Object::Integer(i64::try_from(self.page_ids.len())?),
        );
        root.set(
            "Kids",
            Object::Array(
                self.page_ids
                    .iter()
                    .map(|&id| Object::Reference(id))
                    .collect(),
            ),
        );
        self.document
            .objects
            .insert(self.pages_root_id, Object::Dictionary(root));
        let mut bytes = Vec::new();
        self.document.save_to(&mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn write(self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        fs::write(path, self.build()?)?;
        Ok(())
    }
}

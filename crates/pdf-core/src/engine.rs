//! Shared PDF loading, page-tree inspection, object copying, and saving.
//!
//! Every operation builds a fresh target document from the pages it keeps.
//! That guarantees object IDs never collide between inputs, inherited page
//! attributes are written explicitly onto each page, and unreferenced objects
//! from the source are never carried into the output.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::PdfError;
use crate::fsutil::atomic_write;

/// Number of leading bytes in which a PDF header may appear.
const HEADER_SEARCH_LIMIT: usize = 1024;
/// Number of trailing bytes in which the final `startxref`/`%%EOF` may appear.
const TRAILER_SEARCH_LIMIT: usize = 1024;
const PDF_MAGIC: &[u8] = b"%PDF-";
const EOF_MARKER: &[u8] = b"%%EOF";
const STARTXREF_MARKER: &[u8] = b"startxref";

const MAX_PAGE_TREE_DEPTH: usize = 256;
const MAX_OBJECT_DEPTH: usize = 256;

/// Result of reading a file that has a PDF header and trailer markers.
pub(crate) enum LoadedFile {
    Readable {
        document: Box<Document>,
        file_size: u64,
    },
    PasswordProtected {
        file_size: u64,
    },
}

/// Page attributes that can be inherited from ancestor `Pages` nodes.
#[derive(Debug, Clone, Default)]
pub(crate) struct InheritedAttributes {
    resources: Option<Object>,
    media_box: Option<Object>,
    crop_box: Option<Object>,
    rotate: Option<Object>,
}

impl InheritedAttributes {
    /// Returns the effective attributes for a node, letting the node override
    /// values inherited from its ancestors.
    fn with_overrides(&self, dictionary: &Dictionary) -> Self {
        Self {
            resources: attribute(dictionary, b"Resources").or_else(|| self.resources.clone()),
            media_box: attribute(dictionary, b"MediaBox").or_else(|| self.media_box.clone()),
            crop_box: attribute(dictionary, b"CropBox").or_else(|| self.crop_box.clone()),
            rotate: attribute(dictionary, b"Rotate").or_else(|| self.rotate.clone()),
        }
    }
}

fn attribute(dictionary: &Dictionary, key: &[u8]) -> Option<Object> {
    match dictionary.get(key) {
        Ok(Object::Null) | Err(_) => None,
        Ok(value) => Some(value.clone()),
    }
}

/// One page in document order, with its effective inheritable attributes.
#[derive(Debug, Clone)]
pub(crate) struct PageEntry {
    pub(crate) id: ObjectId,
    attributes: InheritedAttributes,
}

/// Reads a PDF file and classifies its encryption state.
pub(crate) fn load_pdf_file(path: &Path) -> Result<LoadedFile, PdfError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(PdfError::FileNotFound {
                path: path.to_path_buf(),
            });
        }
        Err(error) => return Err(PdfError::Io(error)),
    };

    let file_size = bytes.len() as u64;

    if !has_pdf_header(&bytes) {
        return Err(PdfError::NotAPdf {
            path: path.to_path_buf(),
        });
    }

    if !has_trailer_markers(&bytes) {
        return Err(corrupt(
            path,
            "startxref or %%EOF marker is missing from the end of the file",
        ));
    }

    let document = Document::load_mem(&bytes).map_err(|error| corrupt(path, error.to_string()))?;

    if document.is_encrypted() {
        return Ok(LoadedFile::PasswordProtected { file_size });
    }

    if document.catalog().is_err() {
        return Err(corrupt(path, "document catalog is missing"));
    }

    Ok(LoadedFile::Readable {
        document: Box::new(document),
        file_size,
    })
}

/// Loads a PDF for a modifying operation, rejecting password-protected files.
pub(crate) fn load_pages(path: &Path) -> Result<(Document, Vec<PageEntry>), PdfError> {
    let document = match load_pdf_file(path)? {
        LoadedFile::Readable { document, .. } => *document,
        LoadedFile::PasswordProtected { .. } => {
            return Err(PdfError::PasswordProtected {
                path: path.to_path_buf(),
            });
        }
    };
    let entries = collect_pages(&document, path)?;
    Ok((document, entries))
}

/// Walks the page tree in document order, resolving inherited attributes and
/// rejecting missing, cyclic, or non-page nodes.
pub(crate) fn collect_pages(document: &Document, path: &Path) -> Result<Vec<PageEntry>, PdfError> {
    let catalog = document
        .catalog()
        .map_err(|_| corrupt(path, "document catalog is missing"))?;
    let pages_root = catalog
        .get(b"Pages")
        .and_then(Object::as_reference)
        .map_err(|_| corrupt(path, "document catalog has no page tree"))?;

    let mut entries = Vec::new();
    let mut visited = HashSet::new();
    collect_node(
        document,
        pages_root,
        &InheritedAttributes::default(),
        path,
        &mut entries,
        &mut visited,
        0,
    )?;

    if entries.is_empty() {
        return Err(corrupt(path, "document contains no pages"));
    }

    Ok(entries)
}

fn collect_node(
    document: &Document,
    node_id: ObjectId,
    inherited: &InheritedAttributes,
    path: &Path,
    entries: &mut Vec<PageEntry>,
    visited: &mut HashSet<ObjectId>,
    depth: usize,
) -> Result<(), PdfError> {
    if depth > MAX_PAGE_TREE_DEPTH {
        return Err(corrupt(path, "page tree is nested too deeply"));
    }
    if !visited.insert(node_id) {
        return Err(corrupt(path, "page tree contains a cycle or shared node"));
    }

    let dictionary = document
        .get_dictionary(node_id)
        .map_err(|_| corrupt(path, "page tree node is missing or not a dictionary"))?;
    let node_type = dictionary
        .get_deref(b"Type", document)
        .and_then(Object::as_name)
        .map_err(|_| corrupt(path, "page tree node is missing a valid /Type"))?;
    let attributes = inherited.with_overrides(dictionary);

    match node_type {
        b"Pages" => {
            let kids = dictionary
                .get_deref(b"Kids", document)
                .and_then(Object::as_array)
                .map_err(|_| corrupt(path, "page tree node has no valid /Kids array"))?;
            for kid in kids {
                let kid_id = kid.as_reference().map_err(|_| {
                    corrupt(path, "page tree /Kids entry is not an indirect reference")
                })?;
                collect_node(
                    document,
                    kid_id,
                    &attributes,
                    path,
                    entries,
                    visited,
                    depth + 1,
                )?;
            }
        }
        b"Page" => entries.push(PageEntry {
            id: node_id,
            attributes,
        }),
        _ => return Err(corrupt(path, "page tree node has an invalid /Type")),
    }

    Ok(())
}

/// Validates a page selection (1-based) against the document page count and
/// returns 0-based indices into the ordered page list.
pub(crate) fn resolve_selection(pages: &[u32], page_count: u32) -> Result<Vec<usize>, PdfError> {
    if pages.is_empty() {
        return Err(PdfError::InvalidRange {
            reason: "page selection is empty",
        });
    }

    let mut indices = Vec::with_capacity(pages.len());
    for &page in pages {
        if page == 0 {
            return Err(PdfError::InvalidRange {
                reason: "page numbers start at 1",
            });
        }
        if page > page_count {
            return Err(PdfError::PageOutOfBounds { page, page_count });
        }
        indices.push((page - 1) as usize);
    }
    Ok(indices)
}

/// Converts a page count to `u32`, reporting an unsupported size as corruption.
pub(crate) fn page_count_u32(entries: &[PageEntry], path: &Path) -> Result<u32, PdfError> {
    u32::try_from(entries.len())
        .map_err(|_| corrupt(path, "page count exceeds the supported limit"))
}

/// One page to copy into a target document, in output order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PagePick {
    pub(crate) entry_index: usize,
    /// Extra clockwise rotation in degrees (0, 90, 180, or 270).
    pub(crate) extra_rotation: i32,
}

/// Pages copied from one source document.
#[derive(Debug)]
pub(crate) struct AppendedPages {
    pub(crate) page_ids: Vec<ObjectId>,
    /// Source page object ID to target page object ID.
    pub(crate) page_map: HashMap<ObjectId, ObjectId>,
}

/// Progress and cancellation state shared by page copying loops.
pub(crate) struct TaskState<'a> {
    progress: &'a (dyn Fn(u32, u32) + Send + Sync),
    cancel: &'a Arc<AtomicBool>,
    total: u32,
    current: u32,
}

impl<'a> TaskState<'a> {
    pub(crate) fn start(
        progress: &'a (dyn Fn(u32, u32) + Send + Sync),
        cancel: &'a Arc<AtomicBool>,
        total: u32,
    ) -> Result<Self, PdfError> {
        check_cancelled(cancel)?;
        let state = Self {
            progress,
            cancel,
            total,
            current: 0,
        };
        (state.progress)(0, total);
        state.check()?;
        Ok(state)
    }

    pub(crate) fn check(&self) -> Result<(), PdfError> {
        check_cancelled(self.cancel)
    }

    pub(crate) fn step(&mut self) -> Result<(), PdfError> {
        self.check()?;
        self.current = self.current.saturating_add(1);
        (self.progress)(self.current, self.total);
        self.check()
    }
}

/// Returns `PdfError::Cancelled` when the shared flag has been raised.
pub(crate) fn check_cancelled(cancel: &Arc<AtomicBool>) -> Result<(), PdfError> {
    if cancel.load(Ordering::SeqCst) {
        Err(PdfError::Cancelled)
    } else {
        Ok(())
    }
}

/// Copies `picks` (in order) from `source` into `target`, renumbering every
/// copied object. The target must not yet contain any objects from `source`.
pub(crate) fn append_pages(
    target: &mut Document,
    source: &Document,
    source_path: &Path,
    entries: &[PageEntry],
    picks: &[PagePick],
    task: &mut TaskState<'_>,
) -> Result<AppendedPages, PdfError> {
    let mut selected_ids = HashSet::with_capacity(picks.len());
    for pick in picks {
        let entry = entries
            .get(pick.entry_index)
            .ok_or(PdfError::InvalidInput {
                reason: "page index is out of range",
            })?;
        selected_ids.insert(entry.id);
    }

    // References to pages that are not part of this output become `/Null`
    // instead of dragging the rest of the source page tree along.
    let skipped: HashSet<ObjectId> = entries
        .iter()
        .filter(|entry| !selected_ids.contains(&entry.id))
        .map(|entry| entry.id)
        .collect();

    let mut copier = Copier::new(source, target, source_path, task.cancel, skipped);

    // Reserve every selected page ID before copying any page dictionary so
    // annotations and destinations pointing at sibling pages are remapped.
    let mut plan = Vec::with_capacity(picks.len());
    for pick in picks {
        let entry = entries
            .get(pick.entry_index)
            .ok_or(PdfError::InvalidInput {
                reason: "page index is out of range",
            })?;
        let new_id = copier.allocate()?;
        copier.remap.insert(entry.id, new_id);
        copier.target.objects.insert(new_id, Object::Null);
        plan.push((pick.entry_index, new_id, pick.extra_rotation));
    }

    let mut page_ids = Vec::with_capacity(plan.len());
    let mut page_map = HashMap::with_capacity(plan.len());
    for (entry_index, new_id, extra_rotation) in plan {
        task.check()?;
        let entry = entries.get(entry_index).ok_or(PdfError::InvalidInput {
            reason: "page index is out of range",
        })?;
        let page_dictionary = prepare_page_dictionary(source, entry, extra_rotation, source_path)?;
        let copied = copier.copy_object(&Object::Dictionary(page_dictionary), 0)?;
        copier.target.objects.insert(new_id, copied);
        page_ids.push(new_id);
        page_map.insert(entry.id, new_id);
        task.step()?;
    }

    Ok(AppendedPages { page_ids, page_map })
}

/// Builds a page dictionary for the target: removes the old parent link,
/// writes inherited attributes explicitly, and applies extra rotation.
fn prepare_page_dictionary(
    document: &Document,
    entry: &PageEntry,
    extra_rotation: i32,
    path: &Path,
) -> Result<Dictionary, PdfError> {
    let source_dictionary = document
        .get_dictionary(entry.id)
        .map_err(|_| corrupt(path, "page object is missing or not a dictionary"))?;
    let mut page = source_dictionary.clone();
    page.remove(b"Parent");

    let inherited = &entry.attributes;
    materialize(&mut page, b"Resources", inherited.resources.as_ref());
    materialize(&mut page, b"MediaBox", inherited.media_box.as_ref());
    materialize(&mut page, b"CropBox", inherited.crop_box.as_ref());
    materialize(&mut page, b"Rotate", inherited.rotate.as_ref());

    if extra_rotation != 0 {
        let existing = page
            .get_deref(b"Rotate", document)
            .ok()
            .and_then(|object| object.as_i64().ok())
            .unwrap_or(0);
        let combined = (existing.rem_euclid(360) + i64::from(extra_rotation)).rem_euclid(360);
        page.set("Rotate", Object::Integer(combined));
    }

    Ok(page)
}

fn materialize(page: &mut Dictionary, key: &[u8], value: Option<&Object>) {
    let missing = matches!(page.get(key), Err(_) | Ok(Object::Null));
    if missing {
        if let Some(value) = value {
            page.set(key, value.clone());
        }
    }
}

struct Copier<'a, 'b> {
    source: &'a Document,
    target: &'b mut Document,
    path: &'a Path,
    cancel: &'a Arc<AtomicBool>,
    remap: HashMap<ObjectId, ObjectId>,
    skipped: HashSet<ObjectId>,
}

impl<'a, 'b> Copier<'a, 'b> {
    fn new(
        source: &'a Document,
        target: &'b mut Document,
        path: &'a Path,
        cancel: &'a Arc<AtomicBool>,
        skipped: HashSet<ObjectId>,
    ) -> Self {
        Self {
            source,
            target,
            path,
            cancel,
            remap: HashMap::new(),
            skipped,
        }
    }

    fn allocate(&mut self) -> Result<ObjectId, PdfError> {
        allocate_object_id(self.target)
    }

    fn copy_object(&mut self, object: &Object, depth: usize) -> Result<Object, PdfError> {
        if depth > MAX_OBJECT_DEPTH {
            return Err(corrupt(self.path, "object nesting is too deep"));
        }
        check_cancelled(self.cancel)?;

        match object {
            Object::Reference(id) => self.copy_reference(*id, depth),
            Object::Array(items) => {
                let mut copied = Vec::with_capacity(items.len());
                for item in items {
                    copied.push(self.copy_object(item, depth + 1)?);
                }
                Ok(Object::Array(copied))
            }
            Object::Dictionary(dictionary) => Ok(Object::Dictionary(
                self.copy_dictionary(dictionary, depth + 1)?,
            )),
            Object::Stream(stream) => {
                let dictionary = self.copy_dictionary(&stream.dict, depth + 1)?;
                let mut copied = Stream::new(dictionary, stream.content.clone());
                copied.allows_compression = stream.allows_compression;
                Ok(Object::Stream(copied))
            }
            other => Ok(other.clone()),
        }
    }

    fn copy_dictionary(
        &mut self,
        dictionary: &Dictionary,
        depth: usize,
    ) -> Result<Dictionary, PdfError> {
        let mut copied = Dictionary::new();
        for (key, value) in dictionary.iter() {
            let value = self.copy_object(value, depth)?;
            copied.set(key.clone(), value);
        }
        Ok(copied)
    }

    fn copy_reference(&mut self, id: ObjectId, depth: usize) -> Result<Object, PdfError> {
        if let Some(mapped) = self.remap.get(&id) {
            return Ok(Object::Reference(*mapped));
        }
        if self.skipped.contains(&id) {
            return Ok(Object::Null);
        }

        let source = self.source;
        let Some(object) = source.objects.get(&id) else {
            return Ok(Object::Null);
        };

        let new_id = self.allocate()?;
        self.remap.insert(id, new_id);
        self.target.objects.insert(new_id, Object::Null);
        let copied = self.copy_object(object, depth + 1)?;
        self.target.objects.insert(new_id, copied);
        Ok(Object::Reference(new_id))
    }
}

/// Allocates the next object ID without using lopdf's panicking helpers.
pub(crate) fn allocate_object_id(document: &mut Document) -> Result<ObjectId, PdfError> {
    document
        .try_new_object_id()
        .map_err(|_| PdfError::Io(io::Error::other("PDF object id limit exceeded")))
}

/// Adds the pages root, catalog, and trailer root to a freshly built document.
pub(crate) fn finalize_document(
    document: &mut Document,
    page_ids: &[ObjectId],
    outline_root: Option<ObjectId>,
) -> Result<(), PdfError> {
    if page_ids.is_empty() {
        return Err(PdfError::EmptyResult);
    }

    let pages_id = allocate_object_id(document)?;
    let catalog_id = allocate_object_id(document)?;

    // Every page must point at the new page-tree root.
    for &page_id in page_ids {
        if let Some(Object::Dictionary(page)) = document.objects.get_mut(&page_id) {
            page.set("Parent", Object::Reference(pages_id));
        }
    }

    let kids: Vec<Object> = page_ids.iter().map(|&id| Object::Reference(id)).collect();
    let count = i64::try_from(page_ids.len())
        .map_err(|_| PdfError::Io(io::Error::other("page count exceeds the PDF limit")))?;

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(count));
    document.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    if let Some(outline_root) = outline_root {
        catalog.set("Outlines", Object::Reference(outline_root));
    }
    document
        .objects
        .insert(catalog_id, Object::Dictionary(catalog));
    document.trailer.set("Root", Object::Reference(catalog_id));

    Ok(())
}

/// Serializes the document in memory and writes it atomically to `output`.
pub(crate) fn save_document(document: &mut Document, output: &Path) -> Result<(), PdfError> {
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).map_err(|error| {
        PdfError::Io(io::Error::other(format!(
            "failed to serialize PDF: {error}"
        )))
    })?;
    atomic_write(output, &bytes)
}

/// Rejects an output path that points at any input file, protecting originals.
pub(crate) fn ensure_output_not_input(inputs: &[&Path], output: &Path) -> Result<(), PdfError> {
    for input in inputs {
        if same_file_path(input, output) {
            return Err(PdfError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "output path must differ from input file: {}",
                    input.display()
                ),
            )));
        }
    }
    Ok(())
}

fn same_file_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (normalized_path(left), normalized_path(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn normalized_path(path: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = fs::canonicalize(path) {
        return Some(canonical);
    }
    let file_name = path.file_name()?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::canonicalize(parent)
        .ok()
        .map(|parent| parent.join(file_name))
}

/// Builds a `PdfError::Corrupted` that names the offending file.
pub(crate) fn corrupt(path: &Path, reason: impl Into<String>) -> PdfError {
    PdfError::Corrupted {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

fn has_pdf_header(bytes: &[u8]) -> bool {
    let Some(search_area) = bytes.get(..bytes.len().min(HEADER_SEARCH_LIMIT)) else {
        return false;
    };
    contains(search_area, PDF_MAGIC)
}

/// Lenient PDF readers can rebuild a truncated cross-reference table, so a
/// file without its final revision markers is still treated as corrupted.
fn has_trailer_markers(bytes: &[u8]) -> bool {
    let tail_start = bytes.len().saturating_sub(TRAILER_SEARCH_LIMIT);
    let Some(tail) = bytes.get(tail_start..) else {
        return false;
    };
    let Some(eof_position) = rfind(tail, EOF_MARKER) else {
        return false;
    };
    tail.get(..eof_position)
        .is_some_and(|prefix| contains(prefix, STARTXREF_MARKER))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

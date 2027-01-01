//! Bookmark (outline) extraction and rebuilding.
//!
//! Only bookmarks that use local `GoTo` destinations pointing at pages kept
//! in the output are preserved. Their hierarchy, titles, colors, flags, and
//! open/closed state are retained; destinations are remapped to new page IDs.

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::engine::{allocate_object_id, PageEntry};
use crate::error::PdfError;

const MAX_OUTLINE_DEPTH: usize = 64;
const MAX_OUTLINE_ITEMS: usize = 100_000;
const MAX_DEREF_DEPTH: usize = 32;

/// A preserved bookmark, ready to be written into a target document.
#[derive(Debug, Clone)]
pub(crate) struct OutlineItem {
    pub(crate) title: Object,
    pub(crate) color: Option<Object>,
    pub(crate) flags: Option<Object>,
    pub(crate) open: bool,
    /// Source page ID until [`remap_outlines`] runs, then the target page ID.
    pub(crate) page: ObjectId,
    /// Destination parameters after the page entry (for example `/Fit`).
    pub(crate) tail: Vec<Object>,
    pub(crate) children: Vec<OutlineItem>,
}

/// Extracts bookmarks whose destinations resolve to pages in `selected_pages`.
/// Bookmarks pointing elsewhere are removed and their kept children promoted.
/// Malformed outlines are ignored instead of failing the PDF operation.
pub(crate) fn extract_outlines(
    document: &Document,
    entries: &[PageEntry],
    selected_pages: &HashSet<ObjectId>,
) -> Vec<OutlineItem> {
    let Ok(catalog) = document.catalog() else {
        return Vec::new();
    };
    let Some(outlines_object) = catalog.get(b"Outlines").ok() else {
        return Vec::new();
    };
    let Some(outlines_dictionary) = resolve_dictionary(document, outlines_object) else {
        return Vec::new();
    };
    let Some(first) = outlines_dictionary.get(b"First").ok().cloned() else {
        return Vec::new();
    };

    let named = collect_named_destinations(document, catalog);
    let page_ids: HashMap<ObjectId, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.id, index))
        .collect();
    let mut reader = OutlineReader {
        document,
        entries,
        page_ids: &page_ids,
        selected_pages,
        named,
        visited: HashSet::new(),
        items_read: 0,
    };
    reader.read_list(&first, 0)
}

/// Rewrites source page IDs to target page IDs. Items whose page is missing
/// from `page_map` are dropped and their remapped children promoted.
pub(crate) fn remap_outlines(
    items: Vec<OutlineItem>,
    page_map: &HashMap<ObjectId, ObjectId>,
) -> Vec<OutlineItem> {
    let mut remapped = Vec::new();
    for mut item in items {
        let children = remap_outlines(item.children, page_map);
        if let Some(&page) = page_map.get(&item.page) {
            item.page = page;
            item.children = children;
            remapped.push(item);
        } else {
            remapped.extend(children);
        }
    }
    remapped
}

/// Extracts bookmarks for `selected_pages`, remaps them into the target
/// document, and writes the resulting outline tree.
pub(crate) fn write_filtered_outlines(
    target: &mut Document,
    source: &Document,
    entries: &[PageEntry],
    selected_pages: &HashSet<ObjectId>,
    page_map: &HashMap<ObjectId, ObjectId>,
) -> Result<Option<ObjectId>, PdfError> {
    let outlines = extract_outlines(source, entries, selected_pages);
    let remapped = remap_outlines(outlines, page_map);
    write_outline_tree(target, &remapped)
}

/// Writes the outline tree into `document` and returns the outline root ID.
/// Returns `None` when `items` is empty.
pub(crate) fn write_outline_tree(
    document: &mut Document,
    items: &[OutlineItem],
) -> Result<Option<ObjectId>, PdfError> {
    if items.is_empty() {
        return Ok(None);
    }

    let root_id = allocate_object_id(document)?;
    let (first, last, count) = write_siblings(document, items, root_id)?;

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

fn write_siblings(
    document: &mut Document,
    items: &[OutlineItem],
    parent: ObjectId,
) -> Result<(Option<ObjectId>, Option<ObjectId>, i64), PdfError> {
    if items.is_empty() {
        return Ok((None, None, 0));
    }

    let mut ids = Vec::with_capacity(items.len());
    for _ in items {
        ids.push(allocate_object_id(document)?);
    }

    let mut visible: i64 = 0;
    for (index, item) in items.iter().enumerate() {
        let Some(&id) = ids.get(index) else {
            continue;
        };

        let (first_child, last_child, descendants) = write_siblings(document, &item.children, id)?;

        let mut dictionary = Dictionary::new();
        dictionary.set("Title", item.title.clone());
        if let Some(color) = &item.color {
            dictionary.set("C", color.clone());
        }
        if let Some(flags) = &item.flags {
            dictionary.set("F", flags.clone());
        }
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

        let mut destination = Vec::with_capacity(1 + item.tail.len().max(1));
        destination.push(Object::Reference(item.page));
        if item.tail.is_empty() {
            destination.push(Object::Name(b"Fit".to_vec()));
        } else {
            destination.extend(item.tail.iter().cloned());
        }
        dictionary.set("Dest", Object::Array(destination));

        document.objects.insert(id, Object::Dictionary(dictionary));
        visible = visible.saturating_add(1);
        if item.open {
            visible = visible.saturating_add(descendants);
        }
    }

    Ok((ids.first().copied(), ids.last().copied(), visible))
}

struct OutlineReader<'a> {
    document: &'a Document,
    entries: &'a [PageEntry],
    page_ids: &'a HashMap<ObjectId, usize>,
    selected_pages: &'a HashSet<ObjectId>,
    named: BTreeMap<Vec<u8>, Object>,
    visited: HashSet<ObjectId>,
    items_read: usize,
}

impl OutlineReader<'_> {
    fn read_list(&mut self, first: &Object, depth: usize) -> Vec<OutlineItem> {
        let mut items = Vec::new();
        if depth > MAX_OUTLINE_DEPTH {
            return items;
        }

        let mut current = Some(first.clone());
        while let Some(object) = current.take() {
            if self.items_read >= MAX_OUTLINE_ITEMS {
                break;
            }
            let Some(dictionary) = self.resolve_node(&object) else {
                break;
            };
            self.items_read += 1;

            let next = dictionary.get(b"Next").ok().cloned();
            let children = match dictionary.get(b"First").ok().cloned() {
                Some(first_child) => self.read_list(&first_child, depth + 1),
                None => Vec::new(),
            };

            // Resolve inherited/indirect values so the output outline never
            // keeps references into the source document.
            let title = dictionary
                .get_deref(b"Title", self.document)
                .ok()
                .filter(|object| matches!(object, Object::String(..)))
                .cloned();
            let destination = self.parse_destination(&dictionary);

            match (title, destination) {
                (Some(title), Some((page, tail))) if self.selected_pages.contains(&page) => {
                    let color = dictionary
                        .get_deref(b"C", self.document)
                        .ok()
                        .filter(|object| !matches!(object, Object::Null))
                        .cloned();
                    let flags = dictionary
                        .get_deref(b"F", self.document)
                        .ok()
                        .filter(|object| !matches!(object, Object::Null))
                        .cloned();
                    let open = dictionary
                        .get(b"Count")
                        .and_then(Object::as_i64)
                        .map(|count| count >= 0)
                        .unwrap_or(true);
                    items.push(OutlineItem {
                        title,
                        color,
                        flags,
                        open,
                        page,
                        tail,
                        children,
                    });
                }
                _ => items.extend(children),
            }

            current = next;
        }

        items
    }

    fn resolve_node(&mut self, object: &Object) -> Option<Dictionary> {
        match object {
            Object::Reference(id) => {
                if !self.visited.insert(*id) {
                    return None;
                }
                self.document.get_dictionary(*id).ok().cloned()
            }
            Object::Dictionary(dictionary) => Some(dictionary.clone()),
            _ => None,
        }
    }

    fn parse_destination(&self, node: &Dictionary) -> Option<(ObjectId, Vec<Object>)> {
        if let Ok(destination) = node.get(b"Dest") {
            return self.resolve_destination(destination, 0);
        }

        let action = resolve_dictionary(self.document, node.get(b"A").ok()?)?;
        let action_type = resolve_object(self.document, action.get(b"S").ok()?)?;
        if action_type.as_name().ok()? != b"GoTo" {
            return None;
        }
        let destination = action.get(b"D").ok()?;
        self.resolve_destination(destination, 0)
    }

    fn resolve_destination(
        &self,
        object: &Object,
        depth: usize,
    ) -> Option<(ObjectId, Vec<Object>)> {
        if depth > MAX_DEREF_DEPTH {
            return None;
        }
        let object = resolve_object(self.document, object)?;
        match object {
            Object::Array(array) => self.destination_from_array(array),
            Object::Dictionary(dictionary) => {
                let destination = dictionary.get(b"D").ok()?;
                self.resolve_destination(destination, depth + 1)
            }
            Object::Name(key) | Object::String(key, _) => {
                let destination = self.named.get(key)?;
                self.resolve_destination(destination, depth + 1)
            }
            _ => None,
        }
    }

    fn destination_from_array(&self, array: &[Object]) -> Option<(ObjectId, Vec<Object>)> {
        let first = array.first()?;
        let page = match first {
            Object::Reference(id) if self.page_ids.contains_key(id) => *id,
            Object::Reference(_) | Object::Integer(_) => {
                let index = match first {
                    Object::Integer(index) => *index,
                    reference => match resolve_object(self.document, reference)? {
                        Object::Integer(index) => *index,
                        _ => return None,
                    },
                };
                self.page_by_index(index)?
            }
            _ => return None,
        };
        let mut tail = Vec::with_capacity(array.len().saturating_sub(1));
        for object in array.iter().skip(1) {
            // Unresolvable destination parameters make the destination
            // unusable, so the bookmark is treated as malformed.
            tail.push(resolve_object(self.document, object)?.clone());
        }
        Some((page, tail))
    }

    fn page_by_index(&self, index: i64) -> Option<ObjectId> {
        let index = usize::try_from(index).ok()?;
        self.entries.get(index).map(|entry| entry.id)
    }
}

fn resolve_object<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Object> {
    let mut current = object;
    for _ in 0..MAX_DEREF_DEPTH {
        match current {
            Object::Reference(id) => current = document.objects.get(id)?,
            Object::Null => return None,
            _ => return Some(current),
        }
    }
    None
}

fn resolve_dictionary(document: &Document, object: &Object) -> Option<Dictionary> {
    resolve_object(document, object)?.as_dict().ok().cloned()
}

fn collect_named_destinations(
    document: &Document,
    catalog: &Dictionary,
) -> BTreeMap<Vec<u8>, Object> {
    let mut named = BTreeMap::new();

    if let Some(dests) = catalog
        .get(b"Dests")
        .ok()
        .and_then(|object| resolve_dictionary(document, object))
    {
        for (key, value) in dests.iter() {
            named.insert(key.clone(), value.clone());
        }
    }

    if let Some(tree) = catalog
        .get(b"Names")
        .ok()
        .and_then(|object| resolve_dictionary(document, object))
        .and_then(|names| names.get(b"Dests").ok().cloned())
    {
        let mut visited = HashSet::new();
        collect_name_tree(document, &tree, &mut named, &mut visited, 0);
    }

    named
}

fn collect_name_tree(
    document: &Document,
    node: &Object,
    named: &mut BTreeMap<Vec<u8>, Object>,
    visited: &mut HashSet<ObjectId>,
    depth: usize,
) {
    if depth > MAX_OUTLINE_DEPTH {
        return;
    }
    if let Object::Reference(id) = node {
        if !visited.insert(*id) {
            return;
        }
    }
    let Some(dictionary) = resolve_dictionary(document, node) else {
        return;
    };

    if let Some(names_array) = dictionary
        .get(b"Names")
        .ok()
        .and_then(|object| resolve_object(document, object))
        .and_then(|object| object.as_array().ok())
    {
        for pair in names_array.as_chunks::<2>().0 {
            let [key, value] = pair;
            let key = match key {
                Object::String(key, _) | Object::Name(key) => key.clone(),
                _ => continue,
            };
            named.insert(key, value.clone());
        }
    }

    if let Some(kids) = dictionary
        .get(b"Kids")
        .ok()
        .and_then(|object| resolve_object(document, object))
        .and_then(|object| object.as_array().ok())
    {
        for kid in kids {
            collect_name_tree(document, kid, named, visited, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    use lopdf::{Document, Object, ObjectId};

    use crate::pages::extract_pages;
    use crate::test_support::{
        content_hash, outline_leaf, outline_tree, page_views, write_pdf, OutlineSpec, PageSpec,
        PdfSpec, TempDir,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn replace_key(document: &mut Document, id: ObjectId, key: &[u8], value: Object) -> TestResult {
        match document.objects.get_mut(&id) {
            Some(Object::Dictionary(dictionary)) => {
                dictionary.set(key.to_vec(), value);
                Ok(())
            }
            _ => Err("expected a dictionary object".into()),
        }
    }

    fn dictionary_reference(
        document: &Document,
        id: ObjectId,
        key: &[u8],
    ) -> Result<ObjectId, Box<dyn std::error::Error>> {
        match document.objects.get(&id) {
            Some(Object::Dictionary(dictionary)) => Ok(dictionary.get(key)?.as_reference()?),
            _ => Err("expected a dictionary object".into()),
        }
    }

    fn save_document(document: &mut Document, path: &Path) -> TestResult {
        let mut bytes = Vec::new();
        document.save_to(&mut bytes)?;
        fs::write(path, bytes)?;
        Ok(())
    }

    fn two_page_spec() -> PdfSpec {
        PdfSpec::new(vec![
            PageSpec::new("M1", 300, 400),
            PageSpec::new("M2", 300, 400),
        ])
    }

    #[test]
    fn malformed_outlines_reference_is_ignored() -> TestResult {
        let dir = TempDir::new("outlines-malformed")?;
        let input = dir.path().join("input.pdf");
        write_pdf(&input, &two_page_spec())?;

        let mut document = Document::load_mem(&fs::read(&input)?)?;
        let catalog_id = document.trailer.get(b"Root")?.as_reference()?;
        let bogus_id =
            document.try_add_object(Object::string_literal("not an outlines dictionary"))?;
        replace_key(
            &mut document,
            catalog_id,
            b"Outlines",
            Object::Reference(bogus_id),
        )?;
        let broken = dir.path().join("broken-outlines.pdf");
        save_document(&mut document, &broken)?;
        let before = content_hash(&broken)?;

        let output = dir.path().join("output.pdf");
        let cancel = Arc::new(AtomicBool::new(false));
        extract_pages(&broken, &[1, 2], &output, &|_, _| {}, &cancel)?;

        assert_eq!(page_views(&output)?.len(), 2);
        assert!(outline_tree(&output)?.is_empty());
        assert_eq!(content_hash(&broken)?, before);
        Ok(())
    }

    #[test]
    fn outline_cycles_terminate_without_dropping_valid_bookmarks() -> TestResult {
        let dir = TempDir::new("outlines-cycle")?;
        let input = dir.path().join("input.pdf");
        write_pdf(
            &input,
            &two_page_spec().with_outlines(vec![
                OutlineSpec::new("First", 0),
                OutlineSpec::new("Second", 1),
            ]),
        )?;

        let mut document = Document::load_mem(&fs::read(&input)?)?;
        let catalog_id = document.trailer.get(b"Root")?.as_reference()?;
        let outlines_id = dictionary_reference(&document, catalog_id, b"Outlines")?;
        let first_id = dictionary_reference(&document, outlines_id, b"First")?;
        // Both the sibling chain and the child chain loop back to First.
        replace_key(
            &mut document,
            first_id,
            b"Next",
            Object::Reference(first_id),
        )?;
        replace_key(
            &mut document,
            first_id,
            b"First",
            Object::Reference(first_id),
        )?;
        let cyclic = dir.path().join("cyclic-outlines.pdf");
        save_document(&mut document, &cyclic)?;
        let before = content_hash(&cyclic)?;

        let output = dir.path().join("output.pdf");
        let cancel = Arc::new(AtomicBool::new(false));
        extract_pages(&cyclic, &[1, 2], &output, &|_, _| {}, &cancel)?;

        assert_eq!(page_views(&output)?.len(), 2);
        // The self-referencing sibling terminates the list, and the cyclic
        // /First entry yields no children, so only "First" survives.
        assert_eq!(outline_tree(&output)?, vec![outline_leaf("First", 1)]);
        assert_eq!(content_hash(&cyclic)?, before);
        Ok(())
    }

    #[test]
    fn outline_destination_errors_do_not_fail_page_operations() -> TestResult {
        let dir = TempDir::new("outlines-bad-dest")?;
        let input = dir.path().join("input.pdf");
        write_pdf(
            &input,
            &two_page_spec().with_outlines(vec![
                OutlineSpec::new("Good", 1),
                OutlineSpec::new("Bad", 0),
            ]),
        )?;

        let mut document = Document::load_mem(&fs::read(&input)?)?;
        let catalog_id = document.trailer.get(b"Root")?.as_reference()?;
        let outlines_id = dictionary_reference(&document, catalog_id, b"Outlines")?;
        let first_id = dictionary_reference(&document, outlines_id, b"First")?;
        let second_id = dictionary_reference(&document, first_id, b"Next")?;
        // Point the second bookmark at a missing object instead of a page.
        replace_key(
            &mut document,
            second_id,
            b"Dest",
            Object::Array(vec![Object::Reference((99_999, 0))]),
        )?;
        let broken = dir.path().join("bad-destination.pdf");
        save_document(&mut document, &broken)?;
        let before = content_hash(&broken)?;

        let output = dir.path().join("output.pdf");
        let cancel = Arc::new(AtomicBool::new(false));
        extract_pages(&broken, &[1, 2], &output, &|_, _| {}, &cancel)?;

        assert_eq!(page_views(&output)?.len(), 2);
        // The broken bookmark is dropped while the valid first one stays.
        assert_eq!(outline_tree(&output)?, vec![outline_leaf("Good", 2)]);
        assert_eq!(content_hash(&broken)?, before);
        Ok(())
    }
}

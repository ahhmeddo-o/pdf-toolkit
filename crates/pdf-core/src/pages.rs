//! Page-level operations: extract, rotate, and delete.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use lopdf::Document;

use crate::engine::{
    append_pages, check_cancelled, corrupt, ensure_output_not_input, finalize_document, load_pages,
    page_count_u32, resolve_selection, save_document, PagePick, TaskState,
};
use crate::error::PdfError;
use crate::outlines::write_filtered_outlines;
use crate::ProgressCallback;

/// Creates a new PDF containing only `pages` (1-based), in the order given.
///
/// Bookmarks that point to kept pages are preserved; all other content is
/// copied with fresh object IDs and inherited page attributes materialized.
///
/// # Errors
///
/// * [`PdfError::InvalidRange`] when `pages` is empty or contains zero.
/// * [`PdfError::PageOutOfBounds`] when a page number exceeds the document.
/// * [`PdfError::Cancelled`] when `cancel` is set before or during the copy.
pub fn extract_pages(
    input: &Path,
    pages: &[u32],
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    check_cancelled(cancel)?;
    ensure_output_not_input(&[input], output)?;

    let (document, entries) = load_pages(input)?;
    let page_count = page_count_u32(&entries, input)?;
    let indices = resolve_selection(pages, page_count)?;
    let total = u32::try_from(indices.len())
        .map_err(|_| corrupt(input, "page count exceeds the supported limit"))?;

    let mut selected_ids = HashSet::with_capacity(indices.len());
    for &index in &indices {
        let Some(entry) = entries.get(index) else {
            return Err(corrupt(input, "page selection index is out of range"));
        };
        selected_ids.insert(entry.id);
    }
    let picks: Vec<PagePick> = indices
        .iter()
        .map(|&entry_index| PagePick {
            entry_index,
            extra_rotation: 0,
        })
        .collect();

    let mut target = Document::with_version(document.version.clone());
    let mut task = TaskState::start(progress, cancel, total)?;
    let appended = append_pages(&mut target, &document, input, &entries, &picks, &mut task)?;

    let outline_root = write_filtered_outlines(
        &mut target,
        &document,
        &entries,
        &selected_ids,
        &appended.page_map,
    )?;
    finalize_document(&mut target, &appended.page_ids, outline_root)?;
    task.check()?;
    save_document(&mut target, output)
}

/// Rotates selected pages (or every page when `pages` is `None`) by adding
/// `degrees` (90, 180, or 270) to each page's existing rotation modulo 360.
///
/// Existing rotation is read from the page or inherited from its parent
/// `Pages` nodes, and the combined value is written explicitly to the output.
///
/// # Errors
///
/// * [`PdfError::InvalidRotation`] for any angle other than 90, 180, or 270.
/// * [`PdfError::InvalidRange`] / [`PdfError::PageOutOfBounds`] for bad pages.
/// * [`PdfError::Cancelled`] when cancelled before or during the copy.
pub fn rotate_pages(
    input: &Path,
    pages: Option<&[u32]>,
    degrees: i32,
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    if !matches!(degrees, 90 | 180 | 270) {
        return Err(PdfError::InvalidRotation { degrees });
    }
    check_cancelled(cancel)?;
    ensure_output_not_input(&[input], output)?;

    let (document, entries) = load_pages(input)?;
    let page_count = page_count_u32(&entries, input)?;
    let selected: HashSet<usize> = match pages {
        Some(pages) => resolve_selection(pages, page_count)?.into_iter().collect(),
        None => (0..entries.len()).collect(),
    };

    let mut picks = Vec::with_capacity(entries.len());
    let mut selected_ids = HashSet::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        selected_ids.insert(entry.id);
        let extra_rotation = if selected.contains(&index) {
            degrees
        } else {
            0
        };
        picks.push(PagePick {
            entry_index: index,
            extra_rotation,
        });
    }

    let mut target = Document::with_version(document.version.clone());
    let mut task = TaskState::start(progress, cancel, page_count)?;
    let appended = append_pages(&mut target, &document, input, &entries, &picks, &mut task)?;

    let outline_root = write_filtered_outlines(
        &mut target,
        &document,
        &entries,
        &selected_ids,
        &appended.page_map,
    )?;
    finalize_document(&mut target, &appended.page_ids, outline_root)?;
    task.check()?;
    save_document(&mut target, output)
}

/// Removes `pages` (1-based) and writes the remaining pages, in their original
/// order, to `output`.
///
/// # Errors
///
/// * [`PdfError::EmptyResult`] when every page would be deleted.
/// * [`PdfError::InvalidRange`] / [`PdfError::PageOutOfBounds`] for bad pages.
/// * [`PdfError::Cancelled`] when cancelled before or during the copy.
pub fn delete_pages(
    input: &Path,
    pages: &[u32],
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    check_cancelled(cancel)?;
    ensure_output_not_input(&[input], output)?;

    let (document, entries) = load_pages(input)?;
    let page_count = page_count_u32(&entries, input)?;
    let indices = resolve_selection(pages, page_count)?;
    let deleted: HashSet<usize> = indices.into_iter().collect();

    if deleted.len() >= entries.len() {
        return Err(PdfError::EmptyResult);
    }

    let mut picks = Vec::with_capacity(entries.len() - deleted.len());
    let mut selected_ids = HashSet::with_capacity(entries.len() - deleted.len());
    for (index, entry) in entries.iter().enumerate() {
        if !deleted.contains(&index) {
            picks.push(PagePick {
                entry_index: index,
                extra_rotation: 0,
            });
            selected_ids.insert(entry.id);
        }
    }
    let total = u32::try_from(picks.len())
        .map_err(|_| corrupt(input, "page count exceeds the supported limit"))?;

    let mut target = Document::with_version(document.version.clone());
    let mut task = TaskState::start(progress, cancel, total)?;
    let appended = append_pages(&mut target, &document, input, &entries, &picks, &mut task)?;

    let outline_root = write_filtered_outlines(
        &mut target,
        &document,
        &entries,
        &selected_ids,
        &appended.page_map,
    )?;
    finalize_document(&mut target, &appended.page_ids, outline_root)?;
    task.check()?;
    save_document(&mut target, output)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{delete_pages, extract_pages, rotate_pages};
    use crate::error::{ErrorCode, PdfError};
    use crate::inspect_pdf;
    use crate::test_support::{
        build_pdf, content_hash, dir_names, outline_leaf, outline_tree, page_views, write_pdf,
        OutlineNode, OutlineSpec, PageSpec, PdfSpec, TempDir,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn five_pages() -> PdfSpec {
        PdfSpec::new(vec![
            PageSpec::new("P1", 595, 842),
            PageSpec::rotated("P2", 612, 792, 90),
            PageSpec::rotated("P3", 842, 595, 180),
            PageSpec::rotated("P4", 500, 500, 270),
            PageSpec::new("P5", 300, 400),
        ])
    }

    #[test]
    fn extract_keeps_selected_pages_in_requested_order() -> TestResult {
        let dir = TempDir::new("pages-extract-order")?;
        let input = dir.path().join("source.pdf");
        let output = dir.path().join("extracted.pdf");
        write_pdf(&input, &five_pages())?;
        let before = content_hash(&input)?;
        let cancel = flag();

        extract_pages(&input, &[4, 2, 5], &output, &|_, _| {}, &cancel)?;

        let info = inspect_pdf(&output)?;
        assert_eq!(info.page_count, Some(3));
        let pages = page_views(&output)?;
        assert_eq!(pages.len(), 3);
        assert!(pages[0].has_marker("P4") && !pages[0].has_marker("P1"));
        assert_eq!(
            (pages[0].width, pages[0].height, pages[0].rotation),
            (500, 500, 270)
        );
        assert!(pages[1].has_marker("P2") && !pages[1].has_marker("P4"));
        assert_eq!(
            (pages[1].width, pages[1].height, pages[1].rotation),
            (612, 792, 90)
        );
        assert!(pages[2].has_marker("P5"));
        assert_eq!(
            (pages[2].width, pages[2].height, pages[2].rotation),
            (300, 400, 0)
        );
        assert!(pages.iter().all(|page| page.resources_with_font));

        assert_eq!(content_hash(&input)?, before);
        assert_eq!(dir_names(dir.path())?, vec!["extracted.pdf", "source.pdf"]);
        Ok(())
    }

    #[test]
    fn extract_materializes_attributes_inherited_through_pages_nodes() -> TestResult {
        let dir = TempDir::new("pages-extract-inherited")?;
        let cancel = flag();

        // Root: MediaBox 595x842, Rotate 90, Resources. The intermediate
        // Pages node overrides MediaBox and Rotate but inherits Resources.
        let grouped = dir.path().join("grouped.pdf");
        write_pdf(
            &grouped,
            &PdfSpec::new(vec![
                PageSpec::inherited("INHERITED"),
                PageSpec::new("PARTIAL", 200, 300).without_resources(),
                PageSpec::new("OWN", 250, 350),
            ])
            .root_inherited((595, 842), 90)
            .grouped_from(0, (400, 500), 270),
        )?;
        let grouped_before = content_hash(&grouped)?;
        let grouped_output = dir.path().join("grouped-out.pdf");

        extract_pages(&grouped, &[2, 1, 3], &grouped_output, &|_, _| {}, &cancel)?;

        let pages = page_views(&grouped_output)?;
        assert_eq!(pages.len(), 3);
        // Page 1: everything inherited from the two Pages ancestors.
        assert!(pages[0].has_marker("PARTIAL"));
        assert_eq!(
            (pages[0].width, pages[0].height, pages[0].rotation),
            (200, 300, 270)
        );
        assert!(pages[0].resources_with_font);
        // Page 2: inherited MediaBox/Rotate/Resources from Pages nodes.
        assert!(pages[1].has_marker("INHERITED"));
        assert_eq!(
            (pages[1].width, pages[1].height, pages[1].rotation),
            (400, 500, 270)
        );
        assert!(pages[1].resources_with_font);
        // Page 3: own MediaBox/Resources, inherited Rotate.
        assert!(pages[2].has_marker("OWN"));
        assert_eq!(
            (pages[2].width, pages[2].height, pages[2].rotation),
            (250, 350, 270)
        );
        assert!(pages[2].resources_with_font);
        assert_eq!(content_hash(&grouped)?, grouped_before);

        // Root-only inheritance (no intermediate node).
        let rooted = dir.path().join("rooted.pdf");
        write_pdf(
            &rooted,
            &PdfSpec::new(vec![PageSpec::inherited("ROOTED")]).root_inherited((300, 400), 180),
        )?;
        let rooted_before = content_hash(&rooted)?;
        let rooted_output = dir.path().join("rooted-out.pdf");

        extract_pages(&rooted, &[1], &rooted_output, &|_, _| {}, &cancel)?;

        let pages = page_views(&rooted_output)?;
        assert_eq!(pages.len(), 1);
        assert!(pages[0].has_marker("ROOTED"));
        assert_eq!(
            (pages[0].width, pages[0].height, pages[0].rotation),
            (300, 400, 180)
        );
        assert!(pages[0].resources_with_font);
        assert_eq!(content_hash(&rooted)?, rooted_before);
        Ok(())
    }

    #[test]
    fn extract_rejects_invalid_and_out_of_bounds_selections() -> TestResult {
        let dir = TempDir::new("pages-extract-errors")?;
        let input = dir.path().join("three.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 300),
                PageSpec::new("B", 300, 300),
                PageSpec::new("C", 300, 300),
            ]),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();

        let empty = dir.path().join("empty.pdf");
        let zero = dir.path().join("zero.pdf");
        let outside = dir.path().join("outside.pdf");
        let result = extract_pages(&input, &[], &empty, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        let result = extract_pages(&input, &[0], &zero, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        let result = extract_pages(&input, &[4], &outside, &|_, _| {}, &cancel);
        assert!(matches!(
            result,
            Err(PdfError::PageOutOfBounds {
                page: 4,
                page_count: 3
            })
        ));

        assert!(!empty.exists());
        assert!(!zero.exists());
        assert!(!outside.exists());
        assert_eq!(content_hash(&input)?, before);
        assert_eq!(page_views(&input)?.len(), 3);
        Ok(())
    }

    #[test]
    fn page_operations_refuse_to_overwrite_the_input() -> TestResult {
        let dir = TempDir::new("pages-protect-input")?;
        let input = dir.path().join("original.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 300),
                PageSpec::new("B", 300, 300),
                PageSpec::new("C", 300, 300),
            ]),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();
        let disguised = dir.path().join(".").join("original.pdf");

        let extract = extract_pages(&input, &[1], &input, &|_, _| {}, &cancel);
        assert!(matches!(extract, Err(error) if error.code() == ErrorCode::Io));
        let rotate = rotate_pages(&input, None, 90, &disguised, &|_, _| {}, &cancel);
        assert!(matches!(rotate, Err(error) if error.code() == ErrorCode::Io));
        let delete = delete_pages(&input, &[1], &input, &|_, _| {}, &cancel);
        assert!(matches!(delete, Err(error) if error.code() == ErrorCode::Io));

        assert_eq!(content_hash(&input)?, before);
        assert_eq!(page_views(&input)?.len(), 3);
        Ok(())
    }

    #[test]
    fn rotate_adds_to_existing_and_inherited_rotation_modulo_360() -> TestResult {
        let dir = TempDir::new("pages-rotate")?;
        let input = dir.path().join("rotation.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("R1", 595, 842),
                PageSpec::rotated("R2", 612, 792, 90),
                PageSpec::rotated("R3", 500, 500, 180),
                PageSpec::new("R4", 400, 400),
            ])
            .root_inherited((595, 842), 270),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();

        let selected = dir.path().join("rotated-selected.pdf");
        let calls = Mutex::new(Vec::new());
        rotate_pages(
            &input,
            Some(&[2, 4]),
            90,
            &selected,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;
        let pages = page_views(&selected)?;
        assert_eq!(
            pages.iter().map(|page| page.rotation).collect::<Vec<_>>(),
            vec![270, 180, 180, 0]
        );
        assert_eq!(
            pages
                .iter()
                .map(|page| (page.width, page.height))
                .collect::<Vec<_>>(),
            vec![(595, 842), (612, 792), (500, 500), (400, 400)]
        );
        for (page, marker) in pages.iter().zip(["R1", "R2", "R3", "R4"]) {
            assert!(page.has_marker(marker));
            assert!(page.resources_with_font);
        }
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]
        );

        let all = dir.path().join("rotated-all.pdf");
        rotate_pages(&input, None, 270, &all, &|_, _| {}, &cancel)?;
        let pages = page_views(&all)?;
        assert_eq!(
            pages.iter().map(|page| page.rotation).collect::<Vec<_>>(),
            vec![180, 0, 90, 180]
        );

        let already_180 = dir.path().join("rotated-180.pdf");
        rotate_pages(&input, Some(&[3]), 180, &already_180, &|_, _| {}, &cancel)?;
        let pages = page_views(&already_180)?;
        assert_eq!(
            pages.iter().map(|page| page.rotation).collect::<Vec<_>>(),
            vec![270, 90, 0, 270]
        );
        assert!(pages[2].has_marker("R3"));

        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn rotate_rejects_unsupported_angles_without_output() -> TestResult {
        let dir = TempDir::new("pages-rotate-angles")?;
        let input = dir.path().join("input.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 300),
                PageSpec::new("B", 300, 300),
            ]),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();

        for (index, degrees) in [0, 45, -90, 360, 450, 91].into_iter().enumerate() {
            let output = dir.path().join(format!("bad-{index}.pdf"));
            let result = rotate_pages(&input, Some(&[1]), degrees, &output, &|_, _| {}, &cancel);
            assert!(
                matches!(result, Err(PdfError::InvalidRotation { degrees: rejected }) if rejected == degrees),
                "angle {degrees} was not rejected as invalid rotation"
            );
            assert!(!output.exists());
        }
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn rotate_rejects_invalid_and_out_of_bounds_selections() -> TestResult {
        let dir = TempDir::new("pages-rotate-errors")?;
        let input = dir.path().join("input.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 300),
                PageSpec::new("B", 300, 300),
            ]),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();

        let empty = dir.path().join("empty.pdf");
        let zero = dir.path().join("zero.pdf");
        let outside = dir.path().join("outside.pdf");
        let result = rotate_pages(&input, Some(&[]), 90, &empty, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        let result = rotate_pages(&input, Some(&[0]), 90, &zero, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        let result = rotate_pages(&input, Some(&[3]), 90, &outside, &|_, _| {}, &cancel);
        assert!(matches!(
            result,
            Err(PdfError::PageOutOfBounds {
                page: 3,
                page_count: 2
            })
        ));
        assert!(!empty.exists() && !zero.exists() && !outside.exists());
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn delete_removes_selected_pages_and_preserves_the_rest() -> TestResult {
        let dir = TempDir::new("pages-delete")?;
        let input = dir.path().join("five.pdf");
        let output = dir.path().join("remaining.pdf");
        write_pdf(&input, &five_pages())?;
        let before = content_hash(&input)?;
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        delete_pages(
            &input,
            &[2, 4],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        let pages = page_views(&output)?;
        assert_eq!(pages.len(), 3);
        assert!(pages[0].has_marker("P1"));
        assert_eq!(
            (pages[0].width, pages[0].height, pages[0].rotation),
            (595, 842, 0)
        );
        assert!(pages[1].has_marker("P3"));
        assert_eq!(
            (pages[1].width, pages[1].height, pages[1].rotation),
            (842, 595, 180)
        );
        assert!(pages[2].has_marker("P5"));
        assert_eq!(
            (pages[2].width, pages[2].height, pages[2].rotation),
            (300, 400, 0)
        );
        assert!(pages.iter().all(|page| page.resources_with_font));
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 3), (1, 3), (2, 3), (3, 3)]
        );
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn delete_rejects_invalid_selections_and_empty_results() -> TestResult {
        let dir = TempDir::new("pages-delete-errors")?;
        let input = dir.path().join("three.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 300),
                PageSpec::new("B", 300, 300),
                PageSpec::new("C", 300, 300),
            ]),
        )?;
        let before = content_hash(&input)?;
        let cancel = flag();

        for (name, pages) in [
            ("all.pdf", vec![1, 2, 3]),
            ("all-duplicates.pdf", vec![1, 2, 2, 3]),
        ] {
            let output = dir.path().join(name);
            let result = delete_pages(&input, &pages, &output, &|_, _| {}, &cancel);
            assert!(matches!(result, Err(PdfError::EmptyResult)));
            assert_eq!(
                result.err().map(|error| error.code()),
                Some(ErrorCode::EmptyResult)
            );
            assert!(!output.exists());
        }

        let outside = dir.path().join("outside.pdf");
        let result = delete_pages(&input, &[4], &outside, &|_, _| {}, &cancel);
        assert!(matches!(
            result,
            Err(PdfError::PageOutOfBounds {
                page: 4,
                page_count: 3
            })
        ));
        let empty = dir.path().join("empty.pdf");
        let result = delete_pages(&input, &[], &empty, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        let zero = dir.path().join("zero.pdf");
        let result = delete_pages(&input, &[0], &zero, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));

        assert!(!outside.exists() && !empty.exists() && !zero.exists());
        assert_eq!(content_hash(&input)?, before);
        assert_eq!(page_views(&input)?.len(), 3);
        Ok(())
    }

    #[test]
    fn extract_preserves_surviving_bookmarks_and_promotes_orphaned_children() -> TestResult {
        let dir = TempDir::new("pages-outlines")?;
        let input = dir.path().join("bookmarked.pdf");
        let output = dir.path().join("partial.pdf");
        let outlines = vec![
            OutlineSpec::new("Chapter 1", 0)
                .colored([1, 0, 0])
                .flagged(2)
                .with_children(vec![
                    OutlineSpec::new("Section 1.1", 1),
                    OutlineSpec::new("Section 1.2", 3).via_action(),
                    OutlineSpec::new("Section 1.3", 3)
                        .via_name()
                        .closed()
                        .with_children(vec![OutlineSpec::new("Sub 1.3.1", 3)]),
                ]),
            OutlineSpec::new("Chapter 2", 2)
                .with_children(vec![OutlineSpec::new("Deep", 4).via_name()]),
            OutlineSpec::new("Last", 4),
        ];
        let spec = PdfSpec::new(vec![
            PageSpec::new("O1", 300, 400),
            PageSpec::new("O2", 300, 400),
            PageSpec::new("O3", 300, 400),
            PageSpec::new("O4", 300, 400),
            PageSpec::new("O5", 300, 400),
        ])
        .with_outlines(outlines);
        write_pdf(&input, &spec)?;
        let before = content_hash(&input)?;
        let cancel = flag();

        extract_pages(&input, &[1, 4, 5], &output, &|_, _| {}, &cancel)?;

        assert_eq!(
            outline_tree(&output)?,
            vec![
                OutlineNode {
                    title: "Chapter 1".to_owned(),
                    page: 1,
                    closed: false,
                    color: Some(vec![1, 0, 0]),
                    flags: Some(2),
                    children: vec![
                        outline_leaf("Section 1.2", 2),
                        OutlineNode {
                            title: "Section 1.3".to_owned(),
                            page: 2,
                            closed: true,
                            color: None,
                            flags: None,
                            children: vec![outline_leaf("Sub 1.3.1", 2)],
                        },
                    ],
                },
                outline_leaf("Deep", 3),
                outline_leaf("Last", 3),
            ]
        );
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn cancelled_page_operations_return_cancelled_without_writing() -> TestResult {
        let dir = TempDir::new("pages-cancel")?;
        let input = dir.path().join("input.pdf");
        write_pdf(
            &input,
            &PdfSpec::new(vec![
                PageSpec::new("A", 300, 400),
                PageSpec::new("B", 300, 400),
                PageSpec::new("C", 300, 400),
                PageSpec::new("D", 300, 400),
            ]),
        )?;
        let before = content_hash(&input)?;

        // A flag raised before starting prevents any output or progress work.
        let already = Arc::new(AtomicBool::new(true));
        let calls = Mutex::new(Vec::new());
        let output = dir.path().join("pre-extract.pdf");
        let result = extract_pages(
            &input,
            &[1],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &already,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(calls
            .lock()
            .map_err(|_| "progress log poisoned")?
            .is_empty());
        let rotate = rotate_pages(
            &input,
            None,
            90,
            &dir.path().join("pre-rotate.pdf"),
            &|_, _| {},
            &already,
        );
        assert!(matches!(rotate, Err(PdfError::Cancelled)));
        let delete = delete_pages(
            &input,
            &[1],
            &dir.path().join("pre-delete.pdf"),
            &|_, _| {},
            &already,
        );
        assert!(matches!(delete, Err(PdfError::Cancelled)));
        assert_eq!(dir_names(dir.path())?, vec!["input.pdf"]);

        // Cancelling from inside the progress callback aborts before saving.
        let cancel = flag();
        let output = dir.path().join("mid-extract.pdf");
        let calls = Mutex::new(Vec::new());
        let result = extract_pages(
            &input,
            &[1, 2, 3],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
                if current == 1 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(!output.exists());
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 3), (1, 3)]
        );

        let cancel = flag();
        let output = dir.path().join("mid-rotate.pdf");
        let result = rotate_pages(
            &input,
            Some(&[1]),
            180,
            &output,
            &|current, _| {
                if current == 2 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(!output.exists());

        let cancel = flag();
        let output = dir.path().join("mid-delete.pdf");
        let result = delete_pages(
            &input,
            &[1],
            &output,
            &|current, _| {
                if current == 1 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(!output.exists());

        // An existing output file is left untouched when cancelled.
        let existing = dir.path().join("existing.pdf");
        fs::write(&existing, b"keep me")?;
        let cancel = flag();
        cancel.store(true, Ordering::SeqCst);
        let result = extract_pages(&input, &[1], &existing, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert_eq!(fs::read(&existing)?, b"keep me");

        assert_eq!(
            dir_names(dir.path())?,
            vec!["existing.pdf".to_owned(), "input.pdf".to_owned()]
        );
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn page_operations_reject_missing_corrupted_protected_and_non_pdf_inputs() -> TestResult {
        let dir = TempDir::new("pages-bad-inputs")?;
        let cancel = flag();

        let truncated = dir.path().join("truncated.pdf");
        let bytes = build_pdf(&five_pages())?;
        fs::write(&truncated, &bytes[..bytes.len() / 2])?;
        let truncated_before = content_hash(&truncated)?;

        let text = dir.path().join("notes.txt");
        fs::write(&text, b"plain text, not a PDF")?;
        let text_before = content_hash(&text)?;

        let protected = dir.path().join("locked.pdf");
        write_pdf(
            &protected,
            &PdfSpec::new(vec![PageSpec::new("L1", 300, 400)]).encrypted("user-secret"),
        )?;
        let protected_before = content_hash(&protected)?;

        let missing = dir.path().join("missing.pdf");
        let missing_case = extract_pages(
            &missing,
            &[1],
            &dir.path().join("out-missing.pdf"),
            &|_, _| {},
            &cancel,
        );
        assert!(matches!(missing_case, Err(PdfError::FileNotFound { .. })));
        assert!(missing_case
            .err()
            .is_some_and(|error| error.to_string().contains("missing.pdf")));

        let cases = [
            (truncated.as_path(), ErrorCode::Corrupted, "truncated.pdf"),
            (text.as_path(), ErrorCode::NotAPdf, "notes.txt"),
            (
                protected.as_path(),
                ErrorCode::PasswordProtected,
                "locked.pdf",
            ),
        ];
        for (index, (path, expected_code, file_name)) in cases.into_iter().enumerate() {
            let output = dir.path().join(format!("out-{index}.pdf"));
            let extract = extract_pages(path, &[1], &output, &|_, _| {}, &cancel);
            assert_eq!(
                extract.as_ref().err().map(PdfError::code),
                Some(expected_code),
                "extract on {} returned an unexpected result",
                path.display()
            );
            assert!(extract
                .err()
                .is_some_and(|error| error.to_string().contains(file_name)));
            let rotate = rotate_pages(path, None, 90, &output, &|_, _| {}, &cancel);
            assert_eq!(rotate.err().map(|error| error.code()), Some(expected_code));
            let delete = delete_pages(path, &[1], &output, &|_, _| {}, &cancel);
            assert_eq!(delete.err().map(|error| error.code()), Some(expected_code));
            assert!(!output.exists());
        }

        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "locked.pdf".to_owned(),
                "notes.txt".to_owned(),
                "truncated.pdf".to_owned(),
            ]
        );
        assert_eq!(content_hash(&truncated)?, truncated_before);
        assert_eq!(content_hash(&text)?, text_before);
        assert_eq!(content_hash(&protected)?, protected_before);
        Ok(())
    }
}

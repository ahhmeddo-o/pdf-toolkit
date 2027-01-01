//! Merging several PDF files into one document.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use lopdf::Document;

use crate::engine::{
    append_pages, check_cancelled, corrupt, ensure_output_not_input, finalize_document, load_pages,
    page_count_u32, resolve_selection, save_document, PagePick, TaskState,
};
use crate::error::PdfError;
use crate::outlines::{extract_outlines, remap_outlines, write_outline_tree};
use crate::ProgressCallback;

/// One merge source: a PDF path and an optional 1-based page selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub path: PathBuf,
    /// Selected pages in the order they should appear; `None` means all pages.
    pub pages: Option<Vec<u32>>,
}

impl Input {
    /// Creates an input using every page of `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            pages: None,
        }
    }

    /// Creates an input using only the given 1-based `pages`.
    pub fn with_pages(path: impl Into<PathBuf>, pages: Vec<u32>) -> Self {
        Self {
            path: path.into(),
            pages: Some(pages),
        }
    }
}

/// Merges `inputs` in order into a new PDF at `output`.
///
/// Objects are copied into a fresh document with fresh IDs, so inputs never
/// collide and pages keep their own sizes, orientations, content, and
/// resources. Local bookmarks pointing at kept pages are preserved and
/// combined in input order.
///
/// # Errors
///
/// * [`PdfError::InvalidInput`] when `inputs` is empty.
/// * [`PdfError::Corrupted`] / [`PdfError::PasswordProtected`] naming the
///   offending input file when any source cannot be used.
/// * [`PdfError::Cancelled`] when cancelled before or during the merge.
pub fn merge(
    inputs: Vec<Input>,
    output: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    if inputs.is_empty() {
        return Err(PdfError::InvalidInput {
            reason: "merge requires at least one input",
        });
    }
    check_cancelled(cancel)?;

    let input_paths: Vec<&Path> = inputs.iter().map(|input| input.path.as_path()).collect();
    ensure_output_not_input(&input_paths, output)?;

    let mut loaded = Vec::with_capacity(inputs.len());
    let mut total: u32 = 0;
    let mut version = String::from("1.5");
    for input in &inputs {
        check_cancelled(cancel)?;
        let (document, entries) = load_pages(&input.path)?;
        let page_count = page_count_u32(&entries, &input.path)?;
        let indices = match &input.pages {
            Some(pages) => resolve_selection(pages, page_count)?,
            None => (0..entries.len()).collect(),
        };
        let count = u32::try_from(indices.len())
            .map_err(|_| corrupt(&input.path, "page count exceeds the supported limit"))?;
        total = total.checked_add(count).ok_or(PdfError::InvalidInput {
            reason: "merged page count exceeds the supported limit",
        })?;
        if document.version > version {
            version = document.version.clone();
        }
        loaded.push((input.path.clone(), document, entries, indices));
    }

    let mut target = Document::with_version(version);
    let mut task = TaskState::start(progress, cancel, total)?;
    let mut all_page_ids = Vec::new();
    let mut all_outlines = Vec::new();

    for (path, document, entries, indices) in &loaded {
        let mut selected_ids = HashSet::with_capacity(indices.len());
        for &index in indices {
            let Some(entry) = entries.get(index) else {
                return Err(corrupt(path, "page selection index is out of range"));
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

        let appended = append_pages(&mut target, document, path, entries, &picks, &mut task)?;
        let outlines = extract_outlines(document, entries, &selected_ids);
        all_outlines.extend(remap_outlines(outlines, &appended.page_map));
        all_page_ids.extend(appended.page_ids);
    }

    let outline_root = write_outline_tree(&mut target, &all_outlines)?;
    finalize_document(&mut target, &all_page_ids, outline_root)?;
    task.check()?;
    save_document(&mut target, output)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{merge, Input};
    use crate::error::{ErrorCode, PdfError};
    use crate::inspect_pdf;
    use crate::test_support::{
        content_hash, dir_names, outline_leaf, outline_tree, page_views, write_pdf, OutlineNode,
        OutlineSpec, PageSpec, PdfSpec, TempDir,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn write_three_inputs(
        dir: &Path,
    ) -> Result<(PathBuf, PathBuf, PathBuf), Box<dyn std::error::Error>> {
        let first = dir.join("first file.pdf");
        let second = dir.join("second file.pdf");
        let third = dir.join("third file.pdf");

        write_pdf(
            &first,
            &PdfSpec::new(vec![
                PageSpec::new("A1", 595, 842),
                PageSpec::rotated("A2", 595, 842, 90),
            ]),
        )?;
        // The second file inherits Rotate 180 from its root Pages node while
        // each page keeps its own MediaBox.
        write_pdf(
            &second,
            &PdfSpec::new(vec![
                PageSpec::new("B1", 842, 595),
                PageSpec::new("B2", 612, 792),
            ])
            .root_inherited((842, 595), 180),
        )?;
        write_pdf(
            &third,
            &PdfSpec::new(vec![PageSpec::rotated("C1", 400, 400, 270)]),
        )?;
        Ok((first, second, third))
    }

    #[test]
    fn merge_combines_three_inputs_with_different_page_sizes() -> TestResult {
        let dir = TempDir::new("merge-three")?;
        let (first, second, third) = write_three_inputs(dir.path())?;
        let before = [
            content_hash(&first)?,
            content_hash(&second)?,
            content_hash(&third)?,
        ];
        let output = dir.path().join("merged all.pdf");
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        merge(
            vec![
                Input::new(first.clone()),
                Input::new(second.clone()),
                Input::new(third.clone()),
            ],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        assert_eq!(inspect_pdf(&output)?.page_count, Some(5));
        let pages = page_views(&output)?;
        let markers = ["A1", "A2", "B1", "B2", "C1"];
        let sizes = [(595, 842), (595, 842), (842, 595), (612, 792), (400, 400)];
        let rotations = [0, 90, 180, 180, 270];
        assert_eq!(pages.len(), markers.len());
        for (index, page) in pages.iter().enumerate() {
            assert!(
                page.has_marker(markers[index]),
                "page {index} lost its content"
            );
            assert_eq!(
                (page.width, page.height),
                sizes[index],
                "page {index} changed size"
            );
            assert_eq!(
                page.rotation, rotations[index],
                "page {index} changed rotation"
            );
            assert!(page.resources_with_font);
        }
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 5), (1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]
        );
        assert_eq!(content_hash(&first)?, before[0]);
        assert_eq!(content_hash(&second)?, before[1]);
        assert_eq!(content_hash(&third)?, before[2]);
        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "first file.pdf".to_owned(),
                "merged all.pdf".to_owned(),
                "second file.pdf".to_owned(),
                "third file.pdf".to_owned(),
            ]
        );
        Ok(())
    }

    #[test]
    fn merge_honours_page_selections_in_the_given_order() -> TestResult {
        let dir = TempDir::new("merge-selected")?;
        let (first, second, third) = write_three_inputs(dir.path())?;
        let before = [
            content_hash(&first)?,
            content_hash(&second)?,
            content_hash(&third)?,
        ];
        let output = dir.path().join("selected.pdf");
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        merge(
            vec![
                Input::with_pages(first.clone(), vec![2]),
                Input::with_pages(second.clone(), vec![2, 1]),
                Input::new(third.clone()),
            ],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        let pages = page_views(&output)?;
        let markers = ["A2", "B2", "B1", "C1"];
        let sizes = [(595, 842), (612, 792), (842, 595), (400, 400)];
        let rotations = [90, 180, 180, 270];
        assert_eq!(pages.len(), markers.len());
        for (index, page) in pages.iter().enumerate() {
            assert!(page.has_marker(markers[index]));
            assert_eq!((page.width, page.height), sizes[index]);
            assert_eq!(page.rotation, rotations[index]);
            assert!(page.resources_with_font);
        }
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]
        );
        assert_eq!(content_hash(&first)?, before[0]);
        assert_eq!(content_hash(&second)?, before[1]);
        assert_eq!(content_hash(&third)?, before[2]);
        Ok(())
    }

    #[test]
    fn merge_preserves_and_combines_bookmarks_from_each_input() -> TestResult {
        let dir = TempDir::new("merge-outlines")?;
        let first = dir.path().join("alpha.pdf");
        let second = dir.path().join("beta.pdf");
        let third = dir.path().join("gamma.pdf");

        write_pdf(
            &first,
            &PdfSpec::new(vec![
                PageSpec::new("A1", 300, 400),
                PageSpec::new("A2", 300, 400),
                PageSpec::new("A3", 300, 400),
            ])
            .with_outlines(vec![
                OutlineSpec::new("A-One", 0),
                OutlineSpec::new("A-Two", 1),
                OutlineSpec::new("A-Three", 2),
            ]),
        )?;
        write_pdf(
            &second,
            &PdfSpec::new(vec![
                PageSpec::new("B1", 300, 400),
                PageSpec::new("B2", 300, 400),
            ])
            .with_outlines(vec![OutlineSpec::new("B-One", 0)
                .with_children(vec![OutlineSpec::new("B-One-Child", 1)])]),
        )?;
        write_pdf(&third, &PdfSpec::new(vec![PageSpec::new("C1", 300, 400)]))?;
        let before = [
            content_hash(&first)?,
            content_hash(&second)?,
            content_hash(&third)?,
        ];
        let output = dir.path().join("combined.pdf");
        let cancel = flag();

        merge(
            vec![
                Input::with_pages(first.clone(), vec![1, 3]),
                Input::new(second.clone()),
                Input::new(third.clone()),
            ],
            &output,
            &|_, _| {},
            &cancel,
        )?;

        let pages = page_views(&output)?;
        let markers = ["A1", "A3", "B1", "B2", "C1"];
        assert_eq!(pages.len(), markers.len());
        for (page, marker) in pages.iter().zip(markers) {
            assert!(page.has_marker(marker));
        }

        assert_eq!(
            outline_tree(&output)?,
            vec![
                outline_leaf("A-One", 1),
                outline_leaf("A-Three", 2),
                OutlineNode {
                    title: "B-One".to_owned(),
                    page: 3,
                    closed: false,
                    color: None,
                    flags: None,
                    children: vec![outline_leaf("B-One-Child", 4)],
                },
            ]
        );
        assert_eq!(content_hash(&first)?, before[0]);
        assert_eq!(content_hash(&second)?, before[1]);
        assert_eq!(content_hash(&third)?, before[2]);
        Ok(())
    }

    #[test]
    fn merge_names_corrupted_protected_and_unusable_input_files() -> TestResult {
        let dir = TempDir::new("merge-bad-inputs")?;
        let good = dir.path().join("good.pdf");
        write_pdf(&good, &PdfSpec::new(vec![PageSpec::new("G1", 300, 400)]))?;
        let good_before = content_hash(&good)?;
        let cancel = flag();

        let corrupted = dir.path().join("damaged file.pdf");
        fs::write(&corrupted, b"%PDF-1.7\nthis body cannot be parsed\n")?;
        let corrupted_before = content_hash(&corrupted)?;
        let output = dir.path().join("corrupted-merge.pdf");
        let result = merge(
            vec![Input::new(good.clone()), Input::new(corrupted.clone())],
            &output,
            &|_, _| {},
            &cancel,
        );
        match result {
            Err(error @ PdfError::Corrupted { .. }) => {
                assert_eq!(error.code(), ErrorCode::Corrupted);
                assert!(error.to_string().contains("damaged file.pdf"));
                match &error {
                    PdfError::Corrupted { path, .. } => assert_eq!(path, &corrupted),
                    _ => return Err("expected Corrupted error".into()),
                }
            }
            Err(other) => return Err(format!("expected Corrupted, got {other}").into()),
            Ok(()) => return Err("corrupted input unexpectedly merged".into()),
        }
        assert!(!output.exists());

        let protected = dir.path().join("protected file.pdf");
        write_pdf(
            &protected,
            &PdfSpec::new(vec![PageSpec::new("P1", 300, 400)]).encrypted("user-secret"),
        )?;
        let protected_before = content_hash(&protected)?;
        let output = dir.path().join("protected-merge.pdf");
        let result = merge(
            vec![Input::new(good.clone()), Input::new(protected.clone())],
            &output,
            &|_, _| {},
            &cancel,
        );
        match result {
            Err(error @ PdfError::PasswordProtected { .. }) => {
                assert_eq!(error.code(), ErrorCode::PasswordProtected);
                assert!(error.to_string().contains("protected file.pdf"));
                match &error {
                    PdfError::PasswordProtected { path } => assert_eq!(path, &protected),
                    _ => return Err("expected PasswordProtected error".into()),
                }
            }
            Err(other) => return Err(format!("expected PasswordProtected, got {other}").into()),
            Ok(()) => return Err("protected input unexpectedly merged".into()),
        }
        assert!(!output.exists());

        let text = dir.path().join("notes.txt");
        fs::write(&text, b"not a PDF at all")?;
        let output = dir.path().join("text-merge.pdf");
        let result = merge(
            vec![Input::new(good.clone()), Input::new(text.clone())],
            &output,
            &|_, _| {},
            &cancel,
        );
        match result {
            Err(error @ PdfError::NotAPdf { .. }) => {
                assert_eq!(error.code(), ErrorCode::NotAPdf);
                assert!(error.to_string().contains("notes.txt"));
                match &error {
                    PdfError::NotAPdf { path } => assert_eq!(path, &text),
                    _ => return Err("expected NotAPdf error".into()),
                }
            }
            Err(other) => return Err(format!("expected NotAPdf, got {other}").into()),
            Ok(()) => return Err("text file unexpectedly merged".into()),
        }
        assert!(!output.exists());

        let missing = dir.path().join("missing.pdf");
        let output = dir.path().join("missing-merge.pdf");
        let result = merge(
            vec![Input::new(good.clone()), Input::new(missing.clone())],
            &output,
            &|_, _| {},
            &cancel,
        );
        match result {
            Err(error @ PdfError::FileNotFound { .. }) => {
                assert_eq!(error.code(), ErrorCode::FileNotFound);
                assert!(error.to_string().contains("missing.pdf"));
                match &error {
                    PdfError::FileNotFound { path } => assert_eq!(path, &missing),
                    _ => return Err("expected FileNotFound error".into()),
                }
            }
            Err(other) => return Err(format!("expected FileNotFound, got {other}").into()),
            Ok(()) => return Err("missing input unexpectedly merged".into()),
        }
        assert!(!output.exists());

        assert_eq!(content_hash(&good)?, good_before);
        assert_eq!(content_hash(&corrupted)?, corrupted_before);
        assert_eq!(content_hash(&protected)?, protected_before);
        Ok(())
    }

    #[test]
    fn merge_rejects_empty_inputs_invalid_selections_and_input_overwrite() -> TestResult {
        let dir = TempDir::new("merge-invalid")?;
        let (first, second, third) = write_three_inputs(dir.path())?;
        let before = [
            content_hash(&first)?,
            content_hash(&second)?,
            content_hash(&third)?,
        ];
        let cancel = flag();

        let output = dir.path().join("no-inputs.pdf");
        let result = merge(Vec::new(), &output, &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidInput { .. })));
        assert!(!output.exists());

        let output = dir.path().join("out-of-bounds.pdf");
        let result = merge(
            vec![
                Input::new(first.clone()),
                Input::with_pages(second.clone(), vec![3]),
            ],
            &output,
            &|_, _| {},
            &cancel,
        );
        assert!(matches!(
            result,
            Err(PdfError::PageOutOfBounds {
                page: 3,
                page_count: 2
            })
        ));
        assert!(!output.exists());

        let output = dir.path().join("empty-selection.pdf");
        let result = merge(
            vec![Input::with_pages(first.clone(), Vec::new())],
            &output,
            &|_, _| {},
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::InvalidRange { .. })));
        assert!(!output.exists());

        let result = merge(
            vec![Input::new(first.clone()), Input::new(second.clone())],
            &second,
            &|_, _| {},
            &cancel,
        );
        assert!(matches!(result, Err(error) if error.code() == ErrorCode::Io));

        assert_eq!(content_hash(&first)?, before[0]);
        assert_eq!(content_hash(&second)?, before[1]);
        assert_eq!(content_hash(&third)?, before[2]);
        assert_eq!(page_views(&first)?.len(), 2);
        assert_eq!(page_views(&second)?.len(), 2);
        assert_eq!(page_views(&third)?.len(), 1);
        Ok(())
    }

    #[test]
    fn merge_cancellation_leaves_no_output_or_temp_files() -> TestResult {
        let dir = TempDir::new("merge-cancel")?;
        let (first, second, third) = write_three_inputs(dir.path())?;
        let before = [
            content_hash(&first)?,
            content_hash(&second)?,
            content_hash(&third)?,
        ];

        let already = Arc::new(AtomicBool::new(true));
        let output = dir.path().join("pre-cancelled.pdf");
        let calls = Mutex::new(Vec::new());
        let result = merge(
            vec![Input::new(first.clone())],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &already,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(!output.exists());
        assert!(calls
            .lock()
            .map_err(|_| "progress log poisoned")?
            .is_empty());

        let cancel = flag();
        let output = dir.path().join("mid-cancelled.pdf");
        let calls = Mutex::new(Vec::new());
        let result = merge(
            vec![
                Input::new(first.clone()),
                Input::new(second.clone()),
                Input::new(third.clone()),
            ],
            &output,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
                if current == 2 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert!(!output.exists());
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 5), (1, 5), (2, 5)]
        );
        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "first file.pdf".to_owned(),
                "second file.pdf".to_owned(),
                "third file.pdf".to_owned(),
            ]
        );
        assert_eq!(content_hash(&first)?, before[0]);
        assert_eq!(content_hash(&second)?, before[1]);
        assert_eq!(content_hash(&third)?, before[2]);
        Ok(())
    }
}

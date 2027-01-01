//! Splitting one PDF into several files.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lopdf::Document;

use crate::engine::{
    append_pages, check_cancelled, finalize_document, load_pages, page_count_u32, save_document,
    PagePick, TaskState,
};
use crate::error::PdfError;
use crate::fsutil::unique_output_path;
use crate::outlines::write_filtered_outlines;
use crate::ranges::parse_page_groups;
use crate::ProgressCallback;

/// How a document is divided into output files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitMode {
    /// One output per comma-separated range group, for example `"1-3,5,8-10"`
    /// produces three files: pages 1-3, page 5, and pages 8-10.
    ByRanges(String),
    /// One output per consecutive block of `n` pages (last block may be
    /// shorter). `n` must be at least 1.
    EveryN(u32),
    /// One output per page.
    EachPage,
}

/// Splits `input` according to `mode`, writing files next to the input named
/// `originalname_part1.pdf`, `originalname_part2.pdf`, and so on.
///
/// Existing files are never overwritten: [`unique_output_path`] appends `_1`,
/// `_2`, ... when a candidate already exists. On cancellation or error, any
/// files already produced by this call are removed.
///
/// # Errors
///
/// * [`PdfError::InvalidRange`] / [`PdfError::PageOutOfBounds`] for an invalid
///   `ByRanges` expression.
/// * [`PdfError::InvalidInput`] for `EveryN(0)`.
/// * [`PdfError::Cancelled`] when cancelled before or during the split.
pub fn split_pdf(
    input: &Path,
    mode: SplitMode,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<PathBuf>, PdfError> {
    split_with_candidates(input, mode, progress, cancel, |part_number| {
        split_candidate(input, part_number)
    })
}

/// Splits `input` like [`split_pdf`], but writes the parts into `output_dir`.
///
/// Part names are still `originalname_part1.pdf`, `originalname_part2.pdf`,
/// and so on, placed inside `output_dir`. The input directory is left
/// untouched. `output_dir` must already exist and be a directory.
///
/// Existing files are never overwritten: [`unique_output_path`] appends `_1`,
/// `_2`, ... when a candidate already exists. On cancellation or error, any
/// files already produced by this call are removed.
///
/// # Errors
///
/// Same as [`split_pdf`], plus [`PdfError::InvalidInput`] when `output_dir`
/// does not exist or is not a directory.
pub fn split_pdf_to_dir(
    input: &Path,
    mode: SplitMode,
    output_dir: &Path,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<PathBuf>, PdfError> {
    if !output_dir.is_dir() {
        return Err(PdfError::InvalidInput {
            reason: "split output directory does not exist",
        });
    }
    split_with_candidates(input, mode, progress, cancel, |part_number| {
        Ok(output_dir.join(split_candidate_name(input, part_number)?))
    })
}

fn split_with_candidates<F>(
    input: &Path,
    mode: SplitMode,
    progress: ProgressCallback<'_>,
    cancel: &Arc<AtomicBool>,
    candidate_for: F,
) -> Result<Vec<PathBuf>, PdfError>
where
    F: Fn(usize) -> Result<PathBuf, PdfError>,
{
    if matches!(mode, SplitMode::EveryN(0)) {
        return Err(PdfError::InvalidInput {
            reason: "split group size must be at least 1",
        });
    }
    check_cancelled(cancel)?;

    let (document, entries) = load_pages(input)?;
    let page_count = page_count_u32(&entries, input)?;
    let groups = build_groups(&mode, page_count, entries.len())?;
    let total = groups.iter().fold(0_u32, |accumulator, group| {
        let len = u32::try_from(group.len()).unwrap_or(u32::MAX);
        accumulator.saturating_add(len)
    });

    let mut task = TaskState::start(progress, cancel, total)?;
    let mut written: Vec<PathBuf> = Vec::with_capacity(groups.len());

    let result: Result<(), PdfError> = (|| {
        for (group_index, group) in groups.iter().enumerate() {
            task.check()?;

            let candidate = candidate_for(group_index + 1)?;
            let output_path = unique_output_path(&candidate)?;

            let mut selected_ids = HashSet::with_capacity(group.len());
            let mut picks = Vec::with_capacity(group.len());
            for &entry_index in group {
                let Some(entry) = entries.get(entry_index) else {
                    return Err(PdfError::InvalidInput {
                        reason: "split page index is out of range",
                    });
                };
                selected_ids.insert(entry.id);
                picks.push(PagePick {
                    entry_index,
                    extra_rotation: 0,
                });
            }

            let mut target = Document::with_version(document.version.clone());
            let appended =
                append_pages(&mut target, &document, input, &entries, &picks, &mut task)?;
            let outline_root = write_filtered_outlines(
                &mut target,
                &document,
                &entries,
                &selected_ids,
                &appended.page_map,
            )?;
            finalize_document(&mut target, &appended.page_ids, outline_root)?;

            task.check()?;
            save_document(&mut target, &output_path)?;
            written.push(output_path);
            if cancel.load(Ordering::SeqCst) {
                return Err(PdfError::Cancelled);
            }
        }
        Ok(())
    })();

    match result {
        Ok(()) => Ok(written),
        Err(error) => {
            for path in &written {
                let _ = fs::remove_file(path);
            }
            Err(error)
        }
    }
}

fn build_groups(
    mode: &SplitMode,
    page_count: u32,
    page_len: usize,
) -> Result<Vec<Vec<usize>>, PdfError> {
    match mode {
        SplitMode::ByRanges(expression) => {
            let range_groups = parse_page_groups(expression, page_count)?;
            let mut groups = Vec::with_capacity(range_groups.len());
            for range_group in range_groups {
                let mut indices = Vec::with_capacity(range_group.len());
                for page in range_group {
                    let Some(zero_based) = page.checked_sub(1) else {
                        return Err(PdfError::InvalidRange {
                            reason: "page numbers start at 1",
                        });
                    };
                    let index = usize::try_from(zero_based)
                        .map_err(|_| PdfError::PageOutOfBounds { page, page_count })?;
                    if index >= page_len {
                        return Err(PdfError::PageOutOfBounds { page, page_count });
                    }
                    indices.push(index);
                }
                groups.push(indices);
            }
            Ok(groups)
        }
        SplitMode::EveryN(step) => {
            if *step == 0 {
                return Err(PdfError::InvalidInput {
                    reason: "split group size must be at least 1",
                });
            }
            let step = usize::try_from(*step).map_err(|_| PdfError::InvalidInput {
                reason: "split group size is too large",
            })?;
            let mut groups = Vec::new();
            let mut start = 0;
            while start < page_len {
                let end = start.saturating_add(step).min(page_len);
                groups.push((start..end).collect());
                start = end;
            }
            Ok(groups)
        }
        SplitMode::EachPage => Ok((0..page_len).map(|index| vec![index]).collect()),
    }
}

fn split_candidate(input: &Path, part_number: usize) -> Result<PathBuf, PdfError> {
    Ok(input.with_file_name(split_candidate_name(input, part_number)?))
}

fn split_candidate_name(input: &Path, part_number: usize) -> Result<OsString, PdfError> {
    let stem = input.file_stem().ok_or_else(|| {
        PdfError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "input path has no file name",
        ))
    })?;
    let extension = input.extension().unwrap_or_else(|| OsStr::new("pdf"));

    let mut name = OsString::from(stem);
    name.push(format!("_part{part_number}"));
    name.push(".");
    name.push(extension);
    Ok(name)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{split_pdf, split_pdf_to_dir, SplitMode};
    use crate::error::{ErrorCode, PdfError};
    use crate::inspect_pdf;
    use crate::test_support::{
        content_hash, dir_names, page_views, write_pdf, PageSpec, PdfSpec, TempDir,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const SIZES: [(i64, i64); 7] = [
        (595, 842),
        (842, 595),
        (612, 792),
        (500, 500),
        (400, 600),
        (300, 400),
        (612, 1008),
    ];
    const ROTATIONS: [i64; 7] = [0, 90, 180, 270, 0, 90, 180];

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn spec_with(count: usize) -> PdfSpec {
        let pages = (0..count)
            .map(|index| {
                let marker = format!("S{}", index + 1);
                let (width, height) = SIZES[index % SIZES.len()];
                let rotation = ROTATIONS[index % ROTATIONS.len()];
                PageSpec::rotated(&marker, width, height, rotation)
            })
            .collect();
        PdfSpec::new(pages)
    }

    /// Asserts that `path` holds exactly the 0-based source pages listed in
    /// `source_indices`, in that order, with their original size, rotation,
    /// content, and resources.
    fn expect_group(path: &Path, source_indices: &[usize]) -> TestResult {
        assert!(path.is_file(), "missing output {}", path.display());
        let info = inspect_pdf(path)?;
        assert_eq!(info.page_count, Some(source_indices.len() as u32));
        let pages = page_views(path)?;
        assert_eq!(pages.len(), source_indices.len());
        for (page, &source_index) in pages.iter().zip(source_indices) {
            let marker = format!("S{}", source_index + 1);
            assert!(
                page.has_marker(&marker),
                "{} does not contain source page {marker}",
                path.display()
            );
            assert_eq!((page.width, page.height), SIZES[source_index]);
            assert_eq!(page.rotation, ROTATIONS[source_index]);
            assert!(page.resources_with_font);
        }
        Ok(())
    }

    #[test]
    fn split_by_ranges_creates_one_file_per_group_with_arabic_names() -> TestResult {
        let dir = TempDir::new("split-ranges")?;
        let nested = dir.path().join("مجلد الاختبار").join("ملفات PDF");
        fs::create_dir_all(&nested)?;
        let input = nested.join("تقرير نهائي.pdf");
        write_pdf(&input, &spec_with(7))?;
        let before = content_hash(&input)?;
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        let outputs = split_pdf(
            &input,
            SplitMode::ByRanges("4,1-2,6-7".to_owned()),
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        let expected = vec![
            nested.join("تقرير نهائي_part1.pdf"),
            nested.join("تقرير نهائي_part2.pdf"),
            nested.join("تقرير نهائي_part3.pdf"),
        ];
        assert_eq!(outputs, expected);
        // Groups stay in expression order: [page 4], [pages 1-2], [pages 6-7].
        expect_group(&outputs[0], &[3])?;
        expect_group(&outputs[1], &[0, 1])?;
        expect_group(&outputs[2], &[5, 6])?;
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 5), (1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]
        );
        assert_eq!(content_hash(&input)?, before);
        assert_eq!(
            dir_names(&nested)?,
            vec![
                "تقرير نهائي.pdf".to_owned(),
                "تقرير نهائي_part1.pdf".to_owned(),
                "تقرير نهائي_part2.pdf".to_owned(),
                "تقرير نهائي_part3.pdf".to_owned(),
            ]
        );
        Ok(())
    }

    #[test]
    fn every_n_splits_into_consecutive_blocks() -> TestResult {
        let dir = TempDir::new("split-every-n")?;
        let input = dir.path().join("chapters.pdf");
        write_pdf(&input, &spec_with(5))?;
        let before = content_hash(&input)?;
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        let outputs = split_pdf(
            &input,
            SplitMode::EveryN(2),
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        assert_eq!(
            outputs,
            vec![
                dir.path().join("chapters_part1.pdf"),
                dir.path().join("chapters_part2.pdf"),
                dir.path().join("chapters_part3.pdf"),
            ]
        );
        expect_group(&outputs[0], &[0, 1])?;
        expect_group(&outputs[1], &[2, 3])?;
        expect_group(&outputs[2], &[4])?;
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 5), (1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]
        );
        assert_eq!(content_hash(&input)?, before);

        // A block larger than the document gives one part with every page.
        let big_dir = TempDir::new("split-every-n-big")?;
        let big_input = big_dir.path().join("two.pdf");
        write_pdf(&big_input, &spec_with(2))?;
        let big_before = content_hash(&big_input)?;
        let outputs = split_pdf(&big_input, SplitMode::EveryN(10), &|_, _| {}, &cancel)?;
        assert_eq!(outputs, vec![big_dir.path().join("two_part1.pdf")]);
        expect_group(&outputs[0], &[0, 1])?;
        assert_eq!(content_hash(&big_input)?, big_before);
        Ok(())
    }

    #[test]
    fn each_page_splits_into_single_page_files() -> TestResult {
        let dir = TempDir::new("split-each-page")?;
        let input = dir.path().join("single.pdf");
        write_pdf(&input, &spec_with(3))?;
        let before = content_hash(&input)?;
        let cancel = flag();
        let calls = Mutex::new(Vec::new());

        let outputs = split_pdf(
            &input,
            SplitMode::EachPage,
            &|current, total| {
                if let Ok(mut log) = calls.lock() {
                    log.push((current, total));
                }
            },
            &cancel,
        )?;

        assert_eq!(
            outputs,
            vec![
                dir.path().join("single_part1.pdf"),
                dir.path().join("single_part2.pdf"),
                dir.path().join("single_part3.pdf"),
            ]
        );
        for (index, output) in outputs.iter().enumerate() {
            expect_group(output, &[index])?;
        }
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 3), (1, 3), (2, 3), (3, 3)]
        );
        assert_eq!(content_hash(&input)?, before);
        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "single.pdf".to_owned(),
                "single_part1.pdf".to_owned(),
                "single_part2.pdf".to_owned(),
                "single_part3.pdf".to_owned(),
            ]
        );
        Ok(())
    }

    #[test]
    fn split_never_overwrites_existing_files() -> TestResult {
        let dir = TempDir::new("split-no-overwrite")?;
        let input = dir.path().join("report.pdf");
        write_pdf(&input, &spec_with(2))?;
        let before = content_hash(&input)?;
        let sentinel_one = dir.path().join("report_part1.pdf");
        let sentinel_two = dir.path().join("report_part2.pdf");
        fs::write(&sentinel_one, b"first sentinel")?;
        fs::write(&sentinel_two, b"second sentinel")?;
        let cancel = flag();

        let first_run = split_pdf(&input, SplitMode::EachPage, &|_, _| {}, &cancel)?;
        assert_eq!(
            first_run,
            vec![
                dir.path().join("report_part1_1.pdf"),
                dir.path().join("report_part2_1.pdf"),
            ]
        );
        expect_group(&first_run[0], &[0])?;
        expect_group(&first_run[1], &[1])?;
        assert_eq!(fs::read(&sentinel_one)?, b"first sentinel");
        assert_eq!(fs::read(&sentinel_two)?, b"second sentinel");

        let second_run = split_pdf(&input, SplitMode::EachPage, &|_, _| {}, &cancel)?;
        assert_eq!(
            second_run,
            vec![
                dir.path().join("report_part1_2.pdf"),
                dir.path().join("report_part2_2.pdf"),
            ]
        );
        expect_group(&second_run[0], &[0])?;
        expect_group(&second_run[1], &[1])?;
        assert_eq!(fs::read(&sentinel_one)?, b"first sentinel");
        assert_eq!(fs::read(&sentinel_two)?, b"second sentinel");
        assert_eq!(content_hash(&input)?, before);
        assert_eq!(
            dir_names(dir.path())?,
            vec![
                "report.pdf".to_owned(),
                "report_part1.pdf".to_owned(),
                "report_part1_1.pdf".to_owned(),
                "report_part1_2.pdf".to_owned(),
                "report_part2.pdf".to_owned(),
                "report_part2_1.pdf".to_owned(),
                "report_part2_2.pdf".to_owned(),
            ]
        );
        Ok(())
    }

    #[test]
    fn split_builds_part_names_from_stem_and_extension() -> TestResult {
        let dir = TempDir::new("split-names")?;
        let cancel = flag();

        let no_extension = dir.path().join("notes");
        write_pdf(&no_extension, &spec_with(2))?;
        let no_extension_before = content_hash(&no_extension)?;
        let outputs = split_pdf(&no_extension, SplitMode::EachPage, &|_, _| {}, &cancel)?;
        assert_eq!(
            outputs,
            vec![
                dir.path().join("notes_part1.pdf"),
                dir.path().join("notes_part2.pdf"),
            ]
        );
        expect_group(&outputs[0], &[0])?;
        expect_group(&outputs[1], &[1])?;
        assert_eq!(content_hash(&no_extension)?, no_extension_before);

        let dotted = dir.path().join("archive.v2.pdf");
        write_pdf(&dotted, &spec_with(1))?;
        let dotted_before = content_hash(&dotted)?;
        let outputs = split_pdf(&dotted, SplitMode::EachPage, &|_, _| {}, &cancel)?;
        assert_eq!(outputs, vec![dir.path().join("archive.v2_part1.pdf")]);
        expect_group(&outputs[0], &[0])?;
        assert_eq!(content_hash(&dotted)?, dotted_before);
        Ok(())
    }

    #[test]
    fn split_rejects_invalid_modes_ranges_and_unusable_inputs() -> TestResult {
        let dir = TempDir::new("split-invalid")?;
        let input = dir.path().join("five.pdf");
        write_pdf(&input, &spec_with(5))?;
        let before = content_hash(&input)?;
        let cancel = flag();

        let result = split_pdf(&input, SplitMode::EveryN(0), &|_, _| {}, &cancel);
        assert!(matches!(result, Err(PdfError::InvalidInput { .. })));
        assert_eq!(dir_names(dir.path())?, vec!["five.pdf"]);

        for expression in [
            "",
            "1-2, 4",
            "0-2",
            "4-2",
            "1-2,",
            ",1",
            "1--2",
            "1-2-3",
            "a",
            "1.5",
            "999999999999999999999999",
        ] {
            let result = split_pdf(
                &input,
                SplitMode::ByRanges(expression.to_owned()),
                &|_, _| {},
                &cancel,
            );
            assert!(
                matches!(result, Err(PdfError::InvalidRange { .. })),
                "expression {expression:?} was not rejected as invalid"
            );
            assert_eq!(dir_names(dir.path())?, vec!["five.pdf"]);
        }

        for expression in ["6", "1-2,6", "6-8"] {
            let result = split_pdf(
                &input,
                SplitMode::ByRanges(expression.to_owned()),
                &|_, _| {},
                &cancel,
            );
            match result {
                Err(PdfError::PageOutOfBounds { page, page_count }) => {
                    assert!(page >= 6, "unexpected first out-of-bounds page {page}");
                    assert_eq!(page_count, 5);
                }
                Err(other) => {
                    return Err(
                        format!("expression {expression:?}: unexpected error {other}").into(),
                    );
                }
                Ok(_) => {
                    return Err(format!("expression {expression:?} unexpectedly split").into());
                }
            }
            assert_eq!(dir_names(dir.path())?, vec!["five.pdf"]);
        }
        assert_eq!(content_hash(&input)?, before);

        let bad_dir = TempDir::new("split-bad-inputs")?;
        let corrupted = bad_dir.path().join("broken.pdf");
        fs::write(&corrupted, b"%PDF-1.7\nnot a parseable body\n")?;
        let corrupted_before = content_hash(&corrupted)?;
        let result = split_pdf(&corrupted, SplitMode::EachPage, &|_, _| {}, &cancel);
        match result {
            Err(error @ PdfError::Corrupted { .. }) => {
                assert_eq!(error.code(), ErrorCode::Corrupted);
                assert!(error.to_string().contains("broken.pdf"));
            }
            Err(other) => return Err(format!("expected Corrupted, got {other}").into()),
            Ok(_) => return Err("corrupted input unexpectedly split".into()),
        }
        assert_eq!(dir_names(bad_dir.path())?, vec!["broken.pdf"]);
        assert_eq!(content_hash(&corrupted)?, corrupted_before);

        let protected = bad_dir.path().join("locked.pdf");
        write_pdf(&protected, &spec_with(1).encrypted("user-secret"))?;
        let protected_before = content_hash(&protected)?;
        let result = split_pdf(&protected, SplitMode::EachPage, &|_, _| {}, &cancel);
        match result {
            Err(error @ PdfError::PasswordProtected { .. }) => {
                assert_eq!(error.code(), ErrorCode::PasswordProtected);
                assert!(error.to_string().contains("locked.pdf"));
            }
            Err(other) => return Err(format!("expected PasswordProtected, got {other}").into()),
            Ok(_) => return Err("protected input unexpectedly split".into()),
        }
        assert_eq!(dir_names(bad_dir.path())?, vec!["broken.pdf", "locked.pdf"]);
        assert_eq!(content_hash(&protected)?, protected_before);
        Ok(())
    }

    #[test]
    fn split_cancellation_leaves_no_partial_outputs_or_temp_files() -> TestResult {
        let dir = TempDir::new("split-cancel")?;
        let input = dir.path().join("book.pdf");
        write_pdf(&input, &spec_with(3))?;
        let before = content_hash(&input)?;

        let already = Arc::new(AtomicBool::new(true));
        let calls = Mutex::new(Vec::new());
        let result = split_pdf(
            &input,
            SplitMode::EachPage,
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
        assert_eq!(dir_names(dir.path())?, vec!["book.pdf"]);

        // Part 1 is fully saved before page 2 raises the cancellation flag;
        // the split must remove part 1 and leave no part 2 or temp files.
        let cancel = flag();
        let calls = Mutex::new(Vec::new());
        let result = split_pdf(
            &input,
            SplitMode::EachPage,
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
        assert_eq!(
            calls.lock().map_err(|_| "progress log poisoned")?.clone(),
            vec![(0, 3), (1, 3), (2, 3)]
        );
        assert_eq!(dir_names(dir.path())?, vec!["book.pdf"]);
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }

    #[test]
    fn split_to_directory_writes_parts_there_without_overwriting() -> TestResult {
        let dir = TempDir::new("split-output-dir")?;
        let input_dir = dir.path().join("مصدر").join("ملفات");
        let output_dir = dir.path().join("تصدير").join("أجزاء PDF");
        fs::create_dir_all(&input_dir)?;
        fs::create_dir_all(&output_dir)?;
        let input = input_dir.join("تقرير نهائي.pdf");
        write_pdf(&input, &spec_with(5))?;
        let before = content_hash(&input)?;
        let existing = output_dir.join("تقرير نهائي_part1.pdf");
        fs::write(&existing, b"keep me")?;
        let cancel = flag();

        let missing = split_pdf_to_dir(
            &input,
            SplitMode::EachPage,
            &dir.path().join("does not exist"),
            &|_, _| {},
            &cancel,
        );
        assert!(matches!(missing, Err(PdfError::InvalidInput { .. })));

        let outputs = split_pdf_to_dir(
            &input,
            SplitMode::EveryN(2),
            &output_dir,
            &|_, _| {},
            &cancel,
        )?;
        let expected = vec![
            output_dir.join("تقرير نهائي_part1_1.pdf"),
            output_dir.join("تقرير نهائي_part2.pdf"),
            output_dir.join("تقرير نهائي_part3.pdf"),
        ];
        assert_eq!(outputs, expected);
        assert_eq!(fs::read(&existing)?, b"keep me");
        expect_group(&outputs[0], &[0, 1])?;
        expect_group(&outputs[1], &[2, 3])?;
        expect_group(&outputs[2], &[4])?;
        assert_eq!(dir_names(&input_dir)?, vec!["تقرير نهائي.pdf"]);
        assert_eq!(content_hash(&input)?, before);

        let cancel = flag();
        let result = split_pdf_to_dir(
            &input,
            SplitMode::EachPage,
            &output_dir,
            &|current, _| {
                if current == 2 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
            &cancel,
        );
        assert!(matches!(result, Err(PdfError::Cancelled)));
        assert_eq!(
            dir_names(&output_dir)?,
            vec![
                "تقرير نهائي_part1.pdf".to_owned(),
                "تقرير نهائي_part1_1.pdf".to_owned(),
                "تقرير نهائي_part2.pdf".to_owned(),
                "تقرير نهائي_part3.pdf".to_owned(),
            ]
        );
        assert_eq!(content_hash(&input)?, before);
        Ok(())
    }
}

//! Atomic file writing and collision-free output names.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::PdfError;

const TEMP_PREFIX: &str = ".pdf-toolkit-";
const TEMP_SUFFIX: &str = ".tmp";
const MAX_TEMP_ATTEMPTS: usize = 1024;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to a uniquely named temporary file in the same directory as
/// `path`, syncs it, and atomically renames it over `path`.
///
/// If writing or renaming fails, the temporary file is removed. The target is
/// never left partially written. Call [`unique_output_path`] first when an
/// existing file must not be replaced.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), PdfError> {
    if path.file_name().is_none() {
        return Err(io_error(
            ErrorKind::InvalidInput,
            "output path has no file name",
        ));
    }

    let directory = parent_dir(path);
    let (temporary_path, mut file) = create_temp_file(directory)?;

    let write_result = write_and_sync(&mut file, bytes);
    // Close the handle before renaming; Windows will not rename an open file.
    drop(file);

    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary_path);
        return Err(PdfError::Io(error));
    }

    if let Err(error) = fs::rename(&temporary_path, path) {
        let _ = fs::remove_file(&temporary_path);
        return Err(PdfError::Io(error));
    }

    Ok(())
}

/// Returns a path that does not exist yet by appending `_1`, `_2`, ... to the
/// file stem when `desired` already exists.
///
/// The parent directory is preserved, including spaces and non-ASCII names.
pub fn unique_output_path(desired: &Path) -> Result<PathBuf, PdfError> {
    let file_name = desired
        .file_name()
        .ok_or_else(|| io_error(ErrorKind::InvalidInput, "output path has no file name"))?;

    if !desired.exists() {
        return Ok(desired.to_path_buf());
    }

    let parent = desired.parent().unwrap_or_else(|| Path::new(""));
    let stem = desired.file_stem().unwrap_or(file_name);
    let extension = desired.extension();

    for suffix in 1_u32..=u32::MAX {
        let mut candidate_name = OsString::from(stem);
        candidate_name.push(format!("_{suffix}"));
        if let Some(extension) = extension {
            candidate_name.push(".");
            candidate_name.push(extension);
        }

        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }

    Err(io_error(
        ErrorKind::AlreadyExists,
        "no unique output name is available",
    ))
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn create_temp_file(directory: &Path) -> Result<(PathBuf, File), PdfError> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("{TEMP_PREFIX}{}-{id}{TEMP_SUFFIX}", process::id());
        let temporary_path = directory.join(name);

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)
        {
            Ok(file) => return Ok((temporary_path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(PdfError::Io(error)),
        }
    }

    Err(io_error(
        ErrorKind::AlreadyExists,
        "could not create a unique temporary file",
    ))
}

fn write_and_sync(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}

fn io_error(kind: ErrorKind, message: &'static str) -> PdfError {
    PdfError::Io(io::Error::new(kind, message))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{atomic_write, unique_output_path};
    use crate::error::ErrorCode;
    use crate::test_support::TempDir;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn temp_leftovers(directory: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let mut leftovers = Vec::new();
        for entry in fs::read_dir(directory)? {
            let name = entry?.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(super::TEMP_PREFIX) {
                leftovers.push(name.into_owned());
            }
        }
        Ok(leftovers)
    }

    #[test]
    fn atomic_write_creates_file_without_leftovers() -> TestResult {
        let dir = TempDir::new("fsutil-create")?;
        let target = dir.path().join("output.pdf");

        atomic_write(&target, b"first content")?;

        assert_eq!(fs::read(&target)?, b"first content");
        assert!(temp_leftovers(dir.path())?.is_empty());
        Ok(())
    }

    #[test]
    fn atomic_write_replaces_existing_file_and_cleans_temp() -> TestResult {
        let dir = TempDir::new("fsutil-replace")?;
        let target = dir.path().join("output.pdf");
        fs::write(&target, b"old content")?;

        atomic_write(&target, b"new content")?;

        assert_eq!(fs::read(&target)?, b"new content");
        assert!(temp_leftovers(dir.path())?.is_empty());
        Ok(())
    }

    #[test]
    fn atomic_write_supports_arabic_names_and_spaces() -> TestResult {
        let dir = TempDir::new("fsutil-arabic")?;
        let nested = dir.path().join("مجلد جديد").join("ملفات PDF");
        fs::create_dir_all(&nested)?;
        let target = nested.join("تقرير نهائي 2026.pdf");

        atomic_write(&target, b"arabic path content")?;

        assert_eq!(fs::read(&target)?, b"arabic path content");
        assert!(temp_leftovers(&nested)?.is_empty());
        Ok(())
    }

    #[test]
    fn failed_rename_removes_temp_and_preserves_target() -> TestResult {
        let dir = TempDir::new("fsutil-rename-fail")?;
        // Renaming a file over an existing directory fails, leaving the
        // directory untouched and the temporary file cleaned up.
        let target = dir.path().join("occupied");
        fs::create_dir(&target)?;

        let result = atomic_write(&target, b"payload");
        assert!(matches!(result, Err(crate::error::PdfError::Io(_))));
        assert!(target.is_dir());
        assert!(temp_leftovers(dir.path())?.is_empty());
        Ok(())
    }

    #[test]
    fn unique_output_path_returns_original_when_free() -> TestResult {
        let dir = TempDir::new("fsutil-unique-free")?;
        let desired = dir.path().join("report.pdf");

        assert_eq!(unique_output_path(&desired)?, desired);
        Ok(())
    }

    #[test]
    fn unique_output_path_appends_incrementing_suffixes() -> TestResult {
        let dir = TempDir::new("fsutil-unique-suffix")?;
        let desired = dir.path().join("report.pdf");
        fs::write(&desired, b"original")?;

        let first = unique_output_path(&desired)?;
        assert_eq!(first, dir.path().join("report_1.pdf"));
        fs::write(&first, b"one")?;

        let second = unique_output_path(&desired)?;
        assert_eq!(second, dir.path().join("report_2.pdf"));
        fs::write(&second, b"two")?;

        let third = unique_output_path(&desired)?;
        assert_eq!(third, dir.path().join("report_3.pdf"));
        assert_eq!(fs::read(&desired)?, b"original");
        Ok(())
    }

    #[test]
    fn unique_output_path_preserves_arabic_directories_and_spaces() -> TestResult {
        let dir = TempDir::new("fsutil-unique-arabic")?;
        let nested = dir.path().join("مجلد التصدير").join("نسخ PDF");
        fs::create_dir_all(&nested)?;
        let desired = nested.join("تقرير نهائي.pdf");
        fs::write(&desired, b"existing")?;

        let unique = unique_output_path(&desired)?;
        assert_eq!(unique, nested.join("تقرير نهائي_1.pdf"));
        atomic_write(&unique, b"new")?;
        assert_eq!(fs::read(&desired)?, b"existing");
        assert_eq!(fs::read(&unique)?, b"new");
        Ok(())
    }

    #[test]
    fn unique_output_path_handles_multiple_dots_and_no_extension() -> TestResult {
        let dir = TempDir::new("fsutil-unique-shapes")?;

        let archive = dir.path().join("archive.tar.gz");
        fs::write(&archive, b"a")?;
        assert_eq!(
            unique_output_path(&archive)?,
            dir.path().join("archive.tar_1.gz")
        );

        let no_extension = dir.path().join("README");
        fs::write(&no_extension, b"r")?;
        assert_eq!(
            unique_output_path(&no_extension)?,
            dir.path().join("README_1")
        );
        Ok(())
    }

    #[test]
    fn unique_output_path_skips_existing_directories() -> TestResult {
        let dir = TempDir::new("fsutil-unique-dir")?;
        let desired = dir.path().join("results");
        fs::create_dir(&desired)?;

        assert_eq!(
            unique_output_path(&desired)?,
            PathBuf::from(dir.path()).join("results_1")
        );
        Ok(())
    }

    #[test]
    fn paths_without_a_file_name_are_rejected() -> TestResult {
        let result = atomic_write(Path::new(""), b"data");
        assert!(matches!(
            result,
            Err(error) if error.code() == ErrorCode::Io
        ));

        let result = unique_output_path(Path::new(""));
        assert!(matches!(
            result,
            Err(error) if error.code() == ErrorCode::Io
        ));
        Ok(())
    }
}

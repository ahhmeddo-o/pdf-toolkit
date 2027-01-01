//! PDF inspection and classification.

use std::path::Path;

use serde::Serialize;

use crate::engine::{collect_pages, load_pdf_file, LoadedFile};
use crate::error::PdfError;

/// Outcome of inspecting a readable, structurally valid PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfStatus {
    /// The document is readable and its page count is known.
    Valid,
    /// The document is encrypted and needs a password before it can be read.
    PasswordProtected,
}

/// Information gathered from a PDF file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PdfInfo {
    pub status: PdfStatus,
    /// Page count, or `None` when the document is password-protected.
    pub page_count: Option<u32>,
    pub password_protected: bool,
    pub file_size: u64,
}

/// Inspects `path` without modifying it.
///
/// A valid PDF yields `Ok(PdfInfo)` with [`PdfStatus::Valid`]. A PDF that
/// needs a password yields `Ok(PdfInfo)` with [`PdfStatus::PasswordProtected`]
/// and no page count. Missing files and non-PDF content are reported as
/// [`PdfError::FileNotFound`] and [`PdfError::NotAPdf`]; a PDF header followed
/// by an unreadable document is [`PdfError::Corrupted`].
pub fn inspect_pdf(path: &Path) -> Result<PdfInfo, PdfError> {
    match load_pdf_file(path)? {
        LoadedFile::PasswordProtected { file_size } => Ok(PdfInfo {
            status: PdfStatus::PasswordProtected,
            page_count: None,
            password_protected: true,
            file_size,
        }),
        LoadedFile::Readable {
            document,
            file_size,
        } => {
            let entries = collect_pages(&document, path)?;
            let page_count = u32::try_from(entries.len()).map_err(|_| PdfError::Corrupted {
                path: path.to_path_buf(),
                reason: "page count exceeds the supported limit".to_owned(),
            })?;
            Ok(PdfInfo {
                status: PdfStatus::Valid,
                page_count: Some(page_count),
                password_protected: false,
                file_size,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use lopdf::{dictionary, Document, EncryptionState, EncryptionVersion, Object, Permissions};

    use super::{inspect_pdf, PdfStatus};
    use crate::error::{ErrorCode, PdfError};
    use crate::test_support::TempDir;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn build_pdf(
        page_count: usize,
        user_password: &str,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut document = Document::with_version("1.5");
        document.trailer.set(
            "ID",
            Object::Array(vec![
                Object::string_literal(b"0123456789abcdef"),
                Object::string_literal(b"fedcba9876543210"),
            ]),
        );

        let pages_id = document.new_object_id();
        let mut kids = Vec::with_capacity(page_count);
        for _ in 0..page_count {
            let page_id = document.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            });
            kids.push(Object::Reference(page_id));
        }
        document.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => page_count as i64,
            }),
        );

        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);

        if !user_password.is_empty() {
            let state = EncryptionState::try_from(EncryptionVersion::V2 {
                document: &document,
                owner_password: "owner-secret",
                user_password,
                key_length: 128,
                permissions: Permissions::all(),
            })?;
            document.encrypt(&state)?;
        }

        let mut bytes = Vec::new();
        document.save_to(&mut bytes)?;
        Ok(bytes)
    }

    #[test]
    fn valid_pdf_reports_page_count_and_size() -> TestResult {
        let dir = TempDir::new("validate-valid")?;
        let bytes = build_pdf(3, "")?;
        let path = dir.path().join("three pages.pdf");
        fs::write(&path, &bytes)?;

        let info = inspect_pdf(&path)?;
        assert_eq!(info.status, PdfStatus::Valid);
        assert_eq!(info.page_count, Some(3));
        assert!(!info.password_protected);
        assert_eq!(info.file_size, bytes.len() as u64);
        Ok(())
    }

    #[test]
    fn missing_file_is_reported_as_file_not_found() -> TestResult {
        let dir = TempDir::new("validate-missing")?;
        let missing = dir.path().join("does-not-exist.pdf");

        let error = match inspect_pdf(&missing) {
            Ok(_) => return Err("missing file unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::FileNotFound);
        Ok(())
    }

    #[test]
    fn plain_text_is_not_a_pdf() -> TestResult {
        let dir = TempDir::new("validate-text")?;
        let path = dir.path().join("notes.txt");
        fs::write(&path, b"just some text pretending to be a document")?;

        let error = match inspect_pdf(&path) {
            Ok(_) => return Err("plain text unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::NotAPdf);
        Ok(())
    }

    #[test]
    fn empty_file_is_not_a_pdf() -> TestResult {
        let dir = TempDir::new("validate-empty")?;
        let path = dir.path().join("empty.pdf");
        fs::write(&path, b"")?;

        let error = match inspect_pdf(&path) {
            Ok(_) => return Err("empty file unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::NotAPdf);
        Ok(())
    }

    #[test]
    fn pdf_header_with_garbage_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-corrupt")?;
        let path = dir.path().join("broken.pdf");
        fs::write(&path, b"%PDF-1.7\nthis is not a valid PDF body\n")?;

        let error = match inspect_pdf(&path) {
            Ok(_) => return Err("corrupted PDF unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn header_only_file_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-header-only")?;
        let path = dir.path().join("header-only.pdf");
        fs::write(&path, b"%PDF-1.7\n")?;

        let error = match inspect_pdf(&path) {
            Ok(_) => return Err("header-only PDF unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn zero_page_document_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-zero-pages")?;
        let path = dir.path().join("zero-pages.pdf");
        fs::write(&path, build_pdf(0, "")?)?;

        let error = match inspect_pdf(&path) {
            Ok(_) => return Err("zero-page PDF unexpectedly passed validation".into()),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn truncated_pdf_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-truncated")?;
        let bytes = build_pdf(3, "")?;
        let path = dir.path().join("truncated.pdf");
        fs::write(&path, &bytes[..bytes.len() / 2])?;

        let error = match inspect_pdf(&path) {
            Ok(info) => {
                return Err(format!("truncated PDF unexpectedly validated: {info:?}").into())
            }
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn missing_eof_marker_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-missing-eof")?;
        let mut bytes = build_pdf(2, "")?;
        let eof_position = bytes
            .windows(5)
            .rposition(|window| window == b"%%EOF")
            .ok_or("generated PDF has no %%EOF marker")?;
        bytes.truncate(eof_position);
        let path = dir.path().join("missing-eof.pdf");
        fs::write(&path, &bytes)?;

        let error = match inspect_pdf(&path) {
            Ok(info) => {
                return Err(format!("PDF without EOF unexpectedly validated: {info:?}").into())
            }
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn missing_startxref_marker_is_corrupted() -> TestResult {
        let dir = TempDir::new("validate-missing-startxref")?;
        let mut bytes = build_pdf(1, "")?;
        let marker = b"startxref";
        let position = bytes
            .windows(marker.len())
            .rposition(|window| window == marker)
            .ok_or("generated PDF has no startxref marker")?;
        bytes[position..position + marker.len()].copy_from_slice(b"xxxxxxxxx");
        let path = dir.path().join("missing-startxref.pdf");
        fs::write(&path, &bytes)?;

        let error = match inspect_pdf(&path) {
            Ok(info) => {
                return Err(
                    format!("PDF without startxref unexpectedly validated: {info:?}").into(),
                );
            }
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        Ok(())
    }

    #[test]
    fn password_protected_pdf_is_classified_without_page_count() -> TestResult {
        let dir = TempDir::new("validate-protected")?;
        let path = dir.path().join("protected.pdf");
        let bytes = build_pdf(2, "user-secret")?;
        fs::write(&path, &bytes)?;

        let info = inspect_pdf(&path)?;
        assert_eq!(info.status, PdfStatus::PasswordProtected);
        assert_eq!(info.page_count, None);
        assert!(info.password_protected);
        assert_eq!(info.file_size, bytes.len() as u64);
        Ok(())
    }

    #[test]
    fn owner_password_only_pdf_opens_without_a_password() -> TestResult {
        let dir = TempDir::new("validate-owner-only")?;
        let path = dir.path().join("owner-only.pdf");
        let mut document = Document::with_version("1.5");
        document.trailer.set(
            "ID",
            Object::Array(vec![
                Object::string_literal(b"0123456789abcdef"),
                Object::string_literal(b"fedcba9876543210"),
            ]),
        );
        let pages_id = document.new_object_id();
        let page_id = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        document.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &document,
            owner_password: "owner-secret",
            user_password: "",
            key_length: 128,
            permissions: Permissions::all(),
        })?;
        document.encrypt(&state)?;
        let mut bytes = Vec::new();
        document.save_to(&mut bytes)?;
        fs::write(&path, &bytes)?;

        let info = inspect_pdf(&path)?;
        assert_eq!(info.status, PdfStatus::Valid);
        assert_eq!(info.page_count, Some(1));
        assert!(!info.password_protected);
        Ok(())
    }

    #[test]
    fn accepts_a_header_with_leading_bytes_and_arabic_path() -> TestResult {
        let dir = TempDir::new("validate-arabic")?;
        let arabic_dir = dir.path().join("ملفات PDF");
        fs::create_dir_all(&arabic_dir)?;
        let path = arabic_dir.join("تقرير نهائي.pdf");
        let mut bytes = b"comment before header\n".to_vec();
        bytes.extend(build_pdf(1, "")?);
        fs::write(&path, &bytes)?;

        let info = inspect_pdf(&path)?;
        assert_eq!(info.status, PdfStatus::Valid);
        assert_eq!(info.page_count, Some(1));
        Ok(())
    }

    #[test]
    fn error_code_is_attached_to_corruption() {
        let error = PdfError::Corrupted {
            path: "broken.pdf".into(),
            reason: "bad".to_owned(),
        };
        assert_eq!(error.code(), ErrorCode::Corrupted);
        assert!(error.to_string().contains("broken.pdf"));
    }
}

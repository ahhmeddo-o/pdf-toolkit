//! Error types shared by every `pdf-core` module.
//!
//! The frontend translates errors by their stable [`ErrorCode`], so no UI
//! message depends on the English `Display` text below.

use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::Serialize;
use thiserror::Error;

/// Stable, translatable identifiers for every error category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    FileNotFound,
    NotAPdf,
    Corrupted,
    PasswordProtected,
    InvalidRange,
    PageOutOfBounds,
    InvalidRotation,
    EmptyResult,
    InvalidInput,
    UnsupportedImage,
    InvalidImage,
    Io,
    Cancelled,
}

impl ErrorCode {
    /// Returns the stable code string consumed by translation tables.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FileNotFound => "FILE_NOT_FOUND",
            Self::NotAPdf => "NOT_A_PDF",
            Self::Corrupted => "CORRUPTED",
            Self::PasswordProtected => "PASSWORD_PROTECTED",
            Self::InvalidRange => "INVALID_RANGE",
            Self::PageOutOfBounds => "PAGE_OUT_OF_BOUNDS",
            Self::InvalidRotation => "INVALID_ROTATION",
            Self::EmptyResult => "EMPTY_RESULT",
            Self::InvalidInput => "INVALID_INPUT",
            Self::UnsupportedImage => "UNSUPPORTED_IMAGE",
            Self::InvalidImage => "INVALID_IMAGE",
            Self::Io => "IO",
            Self::Cancelled => "CANCELLED",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Errors returned by `pdf-core`.
#[derive(Debug, Error)]
pub enum PdfError {
    #[error("file not found: {}", .path.display())]
    FileNotFound { path: PathBuf },

    #[error("not a PDF file: {}", .path.display())]
    NotAPdf { path: PathBuf },

    #[error("corrupted PDF '{}': {reason}", .path.display())]
    Corrupted { path: PathBuf, reason: String },

    #[error("PDF is password-protected: {}", .path.display())]
    PasswordProtected { path: PathBuf },

    #[error("invalid page range: {reason}")]
    InvalidRange { reason: &'static str },

    #[error("page {page} is out of bounds (document has {page_count} pages)")]
    PageOutOfBounds { page: u32, page_count: u32 },

    #[error("invalid rotation angle: {degrees} (expected 90, 180, or 270)")]
    InvalidRotation { degrees: i32 },

    #[error("operation would leave the document with no pages")]
    EmptyResult,

    #[error("invalid input: {reason}")]
    InvalidInput { reason: &'static str },

    #[error(
        "unsupported image format '{format}' for '{}': supported formats are JPG, PNG, WEBP, BMP, and TIFF",
        .path.display()
    )]
    UnsupportedImage { path: PathBuf, format: String },

    #[error("invalid or corrupted image '{}': {reason}", .path.display())]
    InvalidImage { path: PathBuf, reason: String },

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("operation cancelled")]
    Cancelled,
}

impl PdfError {
    /// Returns the translatable code for this error.
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::FileNotFound { .. } => ErrorCode::FileNotFound,
            Self::NotAPdf { .. } => ErrorCode::NotAPdf,
            Self::Corrupted { .. } => ErrorCode::Corrupted,
            Self::PasswordProtected { .. } => ErrorCode::PasswordProtected,
            Self::InvalidRange { .. } => ErrorCode::InvalidRange,
            Self::PageOutOfBounds { .. } => ErrorCode::PageOutOfBounds,
            Self::InvalidRotation { .. } => ErrorCode::InvalidRotation,
            Self::EmptyResult => ErrorCode::EmptyResult,
            Self::InvalidInput { .. } => ErrorCode::InvalidInput,
            Self::UnsupportedImage { .. } => ErrorCode::UnsupportedImage,
            Self::InvalidImage { .. } => ErrorCode::InvalidImage,
            Self::Io(_) => ErrorCode::Io,
            Self::Cancelled => ErrorCode::Cancelled,
        }
    }
}

impl From<&PdfError> for ErrorCode {
    fn from(error: &PdfError) -> Self {
        error.code()
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::{ErrorCode, PdfError};

    fn assert_code(error: PdfError, expected: ErrorCode) {
        assert_eq!(error.code(), expected);
        assert_eq!(ErrorCode::from(&error), expected);
        assert_eq!(error.code().as_str(), expected.as_str());
    }

    #[test]
    fn every_variant_has_a_stable_error_code() {
        assert_code(
            PdfError::FileNotFound {
                path: "missing.pdf".into(),
            },
            ErrorCode::FileNotFound,
        );
        assert_code(
            PdfError::NotAPdf {
                path: "notes.txt".into(),
            },
            ErrorCode::NotAPdf,
        );
        assert_code(
            PdfError::Corrupted {
                path: "broken.pdf".into(),
                reason: "bad xref".into(),
            },
            ErrorCode::Corrupted,
        );
        assert_code(
            PdfError::PasswordProtected {
                path: "locked.pdf".into(),
            },
            ErrorCode::PasswordProtected,
        );
        assert_code(
            PdfError::InvalidRange {
                reason: "input is empty",
            },
            ErrorCode::InvalidRange,
        );
        assert_code(
            PdfError::PageOutOfBounds {
                page: 9,
                page_count: 4,
            },
            ErrorCode::PageOutOfBounds,
        );
        assert_code(
            PdfError::InvalidRotation { degrees: 45 },
            ErrorCode::InvalidRotation,
        );
        assert_code(PdfError::EmptyResult, ErrorCode::EmptyResult);
        assert_code(
            PdfError::InvalidInput {
                reason: "no inputs",
            },
            ErrorCode::InvalidInput,
        );
        assert_code(
            PdfError::UnsupportedImage {
                path: "animation.gif".into(),
                format: "GIF".into(),
            },
            ErrorCode::UnsupportedImage,
        );
        assert_code(
            PdfError::InvalidImage {
                path: "broken.png".into(),
                reason: "bad CRC".into(),
            },
            ErrorCode::InvalidImage,
        );
        assert_code(PdfError::Io(io::Error::other("disk full")), ErrorCode::Io);
        assert_code(PdfError::Cancelled, ErrorCode::Cancelled);
    }

    #[test]
    fn codes_have_stable_screaming_snake_case_strings() {
        let expected = [
            (ErrorCode::FileNotFound, "FILE_NOT_FOUND"),
            (ErrorCode::NotAPdf, "NOT_A_PDF"),
            (ErrorCode::Corrupted, "CORRUPTED"),
            (ErrorCode::PasswordProtected, "PASSWORD_PROTECTED"),
            (ErrorCode::InvalidRange, "INVALID_RANGE"),
            (ErrorCode::PageOutOfBounds, "PAGE_OUT_OF_BOUNDS"),
            (ErrorCode::InvalidRotation, "INVALID_ROTATION"),
            (ErrorCode::EmptyResult, "EMPTY_RESULT"),
            (ErrorCode::InvalidInput, "INVALID_INPUT"),
            (ErrorCode::UnsupportedImage, "UNSUPPORTED_IMAGE"),
            (ErrorCode::InvalidImage, "INVALID_IMAGE"),
            (ErrorCode::Io, "IO"),
            (ErrorCode::Cancelled, "CANCELLED"),
        ];

        for (code, text) in expected {
            assert_eq!(code.as_str(), text);
            assert_eq!(code.to_string(), text);
        }
    }

    #[test]
    fn display_messages_include_useful_context() {
        let missing = PdfError::FileNotFound {
            path: "folder/تقرير.pdf".into(),
        };
        assert!(missing.to_string().contains("تقرير.pdf"));

        let bounds = PdfError::PageOutOfBounds {
            page: 8,
            page_count: 5,
        };
        let message = bounds.to_string();
        assert!(message.contains('8'));
        assert!(message.contains('5'));

        let corrupted = PdfError::Corrupted {
            path: "folder/ملف تالف.pdf".into(),
            reason: "bad xref".into(),
        };
        let message = corrupted.to_string();
        assert!(message.contains("ملف تالف.pdf"));
        assert!(message.contains("bad xref"));

        let protected = PdfError::PasswordProtected {
            path: "folder/محمي.pdf".into(),
        };
        assert!(protected.to_string().contains("محمي.pdf"));

        let rotation = PdfError::InvalidRotation { degrees: 45 };
        assert!(rotation.to_string().contains("45"));

        let unsupported = PdfError::UnsupportedImage {
            path: "folder/صورة متحركة.gif".into(),
            format: "GIF".into(),
        };
        let message = unsupported.to_string();
        assert!(message.contains("صورة متحركة.gif"));
        assert!(message.contains("GIF"));
        assert!(message.contains("unsupported"));

        let invalid = PdfError::InvalidImage {
            path: "folder/تالف.png".into(),
            reason: "truncated".into(),
        };
        let message = invalid.to_string();
        assert!(message.contains("تالف.png"));
        assert!(message.contains("truncated"));
    }
}

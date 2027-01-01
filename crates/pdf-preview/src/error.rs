//! Typed errors for thumbnail loading and rendering.
//!
//! Each variant carries a stable error code so the desktop shell can map it to
//! a translated `CommandError` without exposing raw technical text.

use std::io;
use std::path::PathBuf;

use thiserror::Error;

/// Something went wrong while loading, rendering, or caching a thumbnail.
#[derive(Debug, Error)]
pub enum PreviewError {
    /// The bundled PDFium library is missing, failed to load, or its worker
    /// thread is no longer running.
    #[error("the PDF preview engine is unavailable: {detail}")]
    EngineUnavailable { detail: String },

    /// The requested PDF file does not exist (or is not a regular file).
    #[error("file not found: {}", path.display())]
    FileNotFound { path: PathBuf },

    /// PDFium refused to open the document without a valid password.
    #[error("file is password-protected: {}", path.display())]
    PasswordProtected { path: PathBuf },

    /// The file is not a readable PDF (damaged, truncated, or another format).
    #[error("file is corrupted or not a PDF: {}: {reason}", path.display())]
    Corrupted { path: PathBuf, reason: String },

    /// The requested 1-based page does not exist in the document.
    #[error("page {page} is outside the document ({page_count} pages)")]
    PageOutOfBounds { page: u32, page_count: u32 },

    /// Page numbers are 1-based; zero (or anything below one) is invalid.
    #[error("page numbers start at 1 (got {page})")]
    InvalidPage { page: u32 },

    /// PDFium loaded the document but could not render or encode this page.
    #[error("could not render page {page}: {reason}")]
    Render { page: u32, reason: String },

    /// Reading file metadata or the document failed in the file system.
    #[error("file system error: {source}")]
    Io {
        #[from]
        source: io::Error,
    },
}

impl PreviewError {
    /// Stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EngineUnavailable { .. } => "PREVIEW_UNAVAILABLE",
            Self::FileNotFound { .. } => "FILE_NOT_FOUND",
            Self::PasswordProtected { .. } => "PASSWORD_PROTECTED",
            Self::Corrupted { .. } => "CORRUPTED",
            Self::PageOutOfBounds { .. } => "PAGE_OUT_OF_BOUNDS",
            Self::InvalidPage { .. } => "INVALID_INPUT",
            Self::Render { .. } => "PREVIEW_FAILED",
            Self::Io { .. } => "IO",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::PreviewError;

    #[test]
    fn every_variant_has_a_stable_code() {
        let cases: [(PreviewError, &str); 8] = [
            (
                PreviewError::EngineUnavailable {
                    detail: "missing".to_owned(),
                },
                "PREVIEW_UNAVAILABLE",
            ),
            (
                PreviewError::FileNotFound {
                    path: "a.pdf".into(),
                },
                "FILE_NOT_FOUND",
            ),
            (
                PreviewError::PasswordProtected {
                    path: "a.pdf".into(),
                },
                "PASSWORD_PROTECTED",
            ),
            (
                PreviewError::Corrupted {
                    path: "a.pdf".into(),
                    reason: "bad".to_owned(),
                },
                "CORRUPTED",
            ),
            (
                PreviewError::PageOutOfBounds {
                    page: 9,
                    page_count: 2,
                },
                "PAGE_OUT_OF_BOUNDS",
            ),
            (PreviewError::InvalidPage { page: 0 }, "INVALID_INPUT"),
            (
                PreviewError::Render {
                    page: 1,
                    reason: "failed".to_owned(),
                },
                "PREVIEW_FAILED",
            ),
            (
                PreviewError::Io {
                    source: io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
                },
                "IO",
            ),
        ];

        for (error, expected) in cases {
            assert_eq!(error.code(), expected);
            assert!(!error.to_string().is_empty());
        }
    }
}

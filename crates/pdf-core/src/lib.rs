//! Pure, UI-independent PDF business logic.

#![forbid(unsafe_code)]
// Slice/array indexing can panic when a guard is wrong; production library
// code must use bounds-checked accessors instead.
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub mod compress;
mod engine;
pub mod error;
pub mod fsutil;
mod image_meta;
pub mod images_to_pdf;
pub mod merge;
mod outlines;
pub mod pages;
pub mod ranges;
pub mod split;
pub mod validate;

#[cfg(test)]
mod test_support;

pub use compress::{compress, CompressLevel, CompressReport};
pub use error::{ErrorCode, PdfError};
pub use fsutil::{atomic_write, unique_output_path};
pub use images_to_pdf::{images_to_pdf, FitMode, ImageOptions, Orientation, PageSize};
pub use merge::{merge, Input};
pub use pages::{delete_pages, extract_pages, rotate_pages};
pub use ranges::{parse_page_groups, parse_page_ranges};
pub use split::{split_pdf, split_pdf_to_dir, SplitMode};
pub use validate::{inspect_pdf, PdfInfo, PdfStatus};

/// Progress callback invoked as `(current, total)` while pages are processed.
pub type ProgressCallback<'a> = &'a (dyn Fn(u32, u32) + Send + Sync);

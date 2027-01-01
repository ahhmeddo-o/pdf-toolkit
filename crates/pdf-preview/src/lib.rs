//! Offline PDF page thumbnails rendered with the bundled PDFium library.
//!
//! This crate is deliberately separate from `pdf-core` so the document
//! processing core stays pure Rust with no native library or UI dependency.
//! It never prints to the console and never accesses the network:
//! the caller passes the folder that contains the bundled PDFium library.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

mod cache;
mod engine;
pub mod error;

pub use cache::{CacheStats, MAX_CACHE_BYTES, MAX_CACHE_ENTRIES};
pub use engine::{PdfiumEngine, JPEG_QUALITY, MAX_THUMBNAIL_WIDTH, MIN_THUMBNAIL_WIDTH};
pub use error::PreviewError;

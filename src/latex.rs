//! Offline LaTeX-subset engine: parser, math typesetter, and vector PDF writer.
//!
//! Nothing in this module executes TeX, touches the network, or reads files
//! other than the bundled font assets compiled into the binary.

// The screen only consumes the public compile API and struct error fields;
// remaining engine helpers stay available as the engine's internal API.
#![allow(dead_code)]

mod ast;
mod bidi;
mod fonts;
mod layout;
mod parser;
mod pdf;

#[cfg(test)]
mod tests;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fonts::Fonts;

/// Maximum accepted source size (UTF-8 bytes after newline normalization).
pub const MAX_SOURCE_BYTES: usize = 200_000;
/// Maximum nesting depth for groups, scripts, and environments.
pub const MAX_NESTING_DEPTH: usize = 64;
/// Maximum number of math nodes produced from one source.
pub const MAX_MATH_NODES: usize = 50_000;
/// Maximum rows in one matrix/alignment environment.
pub const MAX_MATRIX_ROWS: usize = 64;
/// Maximum columns in one matrix/alignment row.
pub const MAX_MATRIX_COLUMNS: usize = 32;
/// Maximum pages produced by one document.
pub const MAX_PAGES: usize = 128;

pub(crate) const CAIRO_BYTES: &[u8] = include_bytes!("../assets/Cairo.ttf");
pub(crate) const MATH_FONT_BYTES: &[u8] = include_bytes!("../assets/NotoSansMath-Regular.ttf");

/// Stable, translatable error identifiers for the LaTeX engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LatexErrorCode {
    EmptyInput,
    InputTooLarge,
    UnsupportedCommand,
    UnsupportedEnvironment,
    MissingArgument,
    UnexpectedToken,
    UnbalancedGroup,
    UnbalancedMath,
    TooDeep,
    UnsupportedCharacter,
    LayoutLimit,
    Font,
    Pdf,
    Io,
    Cancelled,
}

impl LatexErrorCode {
    /// Returns the stable code string consumed by translation tables.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyInput => "EMPTY_INPUT",
            Self::InputTooLarge => "INPUT_TOO_LARGE",
            Self::UnsupportedCommand => "UNSUPPORTED_COMMAND",
            Self::UnsupportedEnvironment => "UNSUPPORTED_ENVIRONMENT",
            Self::MissingArgument => "MISSING_ARGUMENT",
            Self::UnexpectedToken => "UNEXPECTED_TOKEN",
            Self::UnbalancedGroup => "UNBALANCED_GROUP",
            Self::UnbalancedMath => "UNBALANCED_MATH",
            Self::TooDeep => "TOO_DEEP",
            Self::UnsupportedCharacter => "UNSUPPORTED_CHARACTER",
            Self::LayoutLimit => "LAYOUT_LIMIT",
            Self::Font => "FONT_ERROR",
            Self::Pdf => "PDF_ERROR",
            Self::Io => "IO",
            Self::Cancelled => "CANCELLED",
        }
    }
}

impl fmt::Display for LatexErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned by every stage of the LaTeX engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatexError {
    code: LatexErrorCode,
    message: String,
    line: Option<u32>,
    column: Option<u32>,
}

impl LatexError {
    pub(crate) fn plain(code: LatexErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            line: None,
            column: None,
        }
    }

    pub(crate) fn at(
        code: LatexErrorCode,
        line: u32,
        column: u32,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            line: Some(line),
            column: Some(column),
        }
    }

    pub(crate) fn cancelled() -> Self {
        Self::plain(LatexErrorCode::Cancelled, "the operation was cancelled")
    }

    pub(crate) fn layout_limit(message: impl Into<String>) -> Self {
        Self::plain(LatexErrorCode::LayoutLimit, message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::plain(LatexErrorCode::Font, message)
    }

    pub const fn code(&self) -> LatexErrorCode {
        self.code
    }

    pub const fn code_str(&self) -> &'static str {
        self.code.as_str()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub const fn line(&self) -> Option<u32> {
        self.line
    }

    pub const fn column(&self) -> Option<u32> {
        self.column
    }
}

impl fmt::Display for LatexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code.as_str())?;
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, " at {line}:{column}")?;
        }
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for LatexError {}

/// Compiles LaTeX-subset source into a vector PDF held in memory.
///
/// `cancel` is checked between layout units and before PDF serialization.
pub fn compile_to_pdf(source: &str, cancel: &AtomicBool) -> Result<Vec<u8>, LatexError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(LatexError::cancelled());
    }
    let normalized = normalize_source(source)?;
    if normalized.trim().is_empty() {
        return Err(LatexError::plain(
            LatexErrorCode::EmptyInput,
            "the LaTeX source is empty",
        ));
    }

    let fonts = Fonts::load()?;
    let document = parser::parse(&normalized, &fonts)?;
    if document.blocks.is_empty() {
        return Err(LatexError::plain(
            LatexErrorCode::EmptyInput,
            "the LaTeX source contains no visible content",
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(LatexError::cancelled());
    }

    let pages = layout::layout_document(&document, &fonts, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(LatexError::cancelled());
    }
    pdf::build_pdf(&pages, &fonts)
}

/// Compiles source and writes it atomically to a collision-free PDF path.
///
/// If `desired_output` already exists, `_1`, `_2`, ... is appended and the
/// existing file is left untouched.
pub fn compile_to_file(
    source: &str,
    desired_output: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, LatexError> {
    let bytes = compile_to_pdf(source, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(LatexError::cancelled());
    }
    let output = pdf_core::unique_output_path(desired_output)
        .map_err(|error| LatexError::plain(LatexErrorCode::Io, error.to_string()))?;
    pdf_core::atomic_write(&output, &bytes)
        .map_err(|error| LatexError::plain(LatexErrorCode::Io, error.to_string()))?;
    Ok(output)
}

fn normalize_source(source: &str) -> Result<String, LatexError> {
    // A UTF-8 BOM is metadata, not source; allow it on top of the byte limit.
    if source.len() > MAX_SOURCE_BYTES + 3 {
        return Err(LatexError::plain(
            LatexErrorCode::InputTooLarge,
            format!("source exceeds {MAX_SOURCE_BYTES} bytes"),
        ));
    }
    let stripped = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut normalized = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(ch);
        }
    }
    if normalized.len() > MAX_SOURCE_BYTES {
        return Err(LatexError::plain(
            LatexErrorCode::InputTooLarge,
            format!("source exceeds {MAX_SOURCE_BYTES} bytes"),
        ));
    }
    Ok(normalized)
}

# Changelog

All notable changes to PDF Toolkit are documented in this file.

## [1.0.0] - 2027-01-01

First public release of the native Windows desktop application. Built with Rust,
Freya (Skia), and PDFium; fully offline; Arabic RTL first with English one click
away.

### Added

- **Merge PDFs** with reordering, validation, page counts, sizes, and clear
  messages for protected or corrupted files.
- **Split PDFs** by ranges, every N pages, or one file per page, with a parts
  preview.
- **Compress PDFs** at Light, Balanced, and Strong levels while keeping text,
  fonts, vectors, and links intact and keeping the original if no reduction is
  possible.
- **Images to PDF** for JPG, PNG, WEBP, BMP, and TIFF with page size, orientation,
  margin, fit/fill, JPEG passthrough, and optional scan enhancement modes
  (auto-crop, deskew, contrast) with preview.
- **Pages** tool for extract, rotate, and delete with lazy PDFium thumbnails,
  selection helpers, and a large preview modal.
- **LaTeX to PDF** offline engine for a safe LaTeX subset including Arabic text,
  math, matrices, tables, lists, quotes, TOC, and report class support.
- **Settings** for language, light/dark/system theme, default output folder, and
  an About panel with version, copyright, privacy statement, and third-party
  notices.
- **Safe output**: atomic writes, unique names, original files untouched,
  background jobs with progress and Cancel, and localized error messages.
- **Fully offline**: no network code, telemetry, analytics, update checks, or
  remote assets.
- **Custom application icon** embedded in the executable and window, and Windows
  version metadata.
- **Portable Windows x64 package** with `pdf-toolkit.exe`, `pdfium/pdfium.dll`,
  and license files.
- **Documentation**: bilingual README, release notes, license, and third-party
  notices.

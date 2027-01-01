# PDF Toolkit 1.0.0 - Windows x64

A fast, fully offline PDF toolkit for Windows with an Arabic (RTL) interface and English one click away. Built with Rust, Freya (Skia), and PDFium.

![PDF Toolkit - Merge screen](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/01-merge-ar.png)

## Highlights

- **Merge, split, compress, images to PDF, pages, and LaTeX to PDF** - all local, with progress and Cancel.
- **Never modifies original files** - outputs are written atomically with unique names.
- **Fully offline** - no network requests, telemetry, ads, or remote assets.
- **Arabic first** - full RTL layout, bundled Cairo font, Arabic file names, and instant English switching.
- **Scan enhancement** - auto-crop, deskew, contrast, grayscale, and black-and-white modes with preview.
- **Real page thumbnails** rendered offline by PDFium.

## Download

Download `PDF-Toolkit-1.0.0-windows-x64.zip`, extract it, and run `pdf-toolkit.exe`. Keep the `pdfium` folder next to the executable.

**Requirements:** Windows 10/11 64-bit. No installer, no WebView2, no .NET, no internet connection needed.

## What's inside the ZIP

```text
PDF-Toolkit-1.0.0/
├── pdf-toolkit.exe
├── pdfium/
│   └── pdfium.dll
├── README.txt
├── LICENSE
└── THIRD_PARTY_LICENSES.txt
```

## Screenshots

| Merge (Arabic) | Split |
| --- | --- |
| ![Merge Arabic](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/01-merge-ar.png) | ![Split](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/03-split.png) |

| Compress | Images to PDF |
| --- | --- |
| ![Compress](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/04-compress.png) | ![Images to PDF](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/05-images-to-pdf.png) |

| Pages | LaTeX to PDF |
| --- | --- |
| ![Pages](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/06-pages.png) | ![LaTeX](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/07-latex-to-pdf.png) |

| Merge (English) | Settings |
| --- | --- |
| ![Merge English](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/02-merge-en.png) | ![Settings](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/08-settings.png) |

## Verification

- `cargo fmt --check` - passed
- `cargo clippy --all-targets -- -D warnings` - passed
- `cargo test --workspace` - 149 passed, 0 failed, 2 ignored
- Packaged executable extracted to a clean folder and smoke-tested: the window opens and PDFium page thumbnails render from the bundled `pdfium\pdfium.dll`.

## Checksums

- `PDF-Toolkit-1.0.0-windows-x64.zip` (17,656,243 bytes)
  - SHA-256: `e4b7816ec3236143a664bd57e5cb03d92fc06a5e6b9d12cb90902bf00387848d`

## Notes

- The application is not code-signed yet, so Windows SmartScreen may show a warning the first time it runs. Choose **More info -> Run anyway** if you trust the source.
- On first launch, Windows may take a few seconds to scan the new executable.

## License

MIT License - Copyright (c) 2026 Ahmed Dourari. Third-party notices are included in the package and in the repository.

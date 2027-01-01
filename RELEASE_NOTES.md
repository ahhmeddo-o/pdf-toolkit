# PDF Toolkit 1.0.0 - Windows x64 and Linux x64

A fast, fully offline PDF toolkit for Windows and Linux with an Arabic (RTL) interface and English one click away. Built with Rust, Freya (Skia), and PDFium.

![PDF Toolkit - Merge screen](https://raw.githubusercontent.com/ahhmeddo-o/pdf/main/screenshots/01-merge-ar.png)

## Highlights

- **Merge, split, compress, images to PDF, pages, and LaTeX to PDF** - all local, with progress and Cancel.
- **Never modifies original files** - outputs are written atomically with unique names.
- **Fully offline** - no network requests, telemetry, ads, or remote assets.
- **Arabic first** - full RTL layout, bundled Cairo font, Arabic file names, and instant English switching.
- **Scan enhancement** - auto-crop, deskew, contrast, grayscale, and black-and-white modes with preview.
- **Real page thumbnails** rendered offline by PDFium.
- **Native packages** for Windows x64 and Linux x86_64 with no installer and no runtime downloads.

## Download

**Windows 10/11 (64-bit):** Download `PDF-Toolkit-1.0.0-windows-x64.zip`, extract it, and run `pdf-toolkit.exe`. Keep the `pdfium` folder next to the executable. No WebView2, no .NET, no internet connection needed.

**Linux (x86_64):** Download `PDF-Toolkit-1.0.0-linux-x64.tar.gz`, extract it, and run `./pdf-toolkit`. Keep the `pdfium` folder next to the executable. Requires glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+, and compatible distributions) and an X11 or Wayland desktop session with OpenGL support. Native file dialogs use XDG Desktop Portal with `libdbus-1.so.3` (standard on most desktop distributions; `zenity` is used as a fallback if the portal is unavailable). No installer or internet connection needed.

## What's inside the Windows ZIP

```text
PDF-Toolkit-1.0.0/
├── pdf-toolkit.exe
├── pdfium/
│   └── pdfium.dll
├── README.txt
├── LICENSE
└── THIRD_PARTY_LICENSES.txt
```

## What's inside the Linux tarball

```text
PDF-Toolkit-1.0.0-linux-x64/
├── pdf-toolkit
├── pdfium/
│   └── libpdfium.so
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

- `cargo fmt --check` - passed on Windows locally and on Linux CI.
- `cargo clippy --all-targets -- -D warnings` - passed on Windows locally and on Linux CI.
- `cargo test --workspace` - 296 passed, 0 failed, 3 ignored on both Windows locally and Linux CI, including live PDFium rendering with the bundled `libpdfium.so` on Linux.
- Linux CI built the release binary and launched it under Xvfb (software OpenGL) for 15 seconds to confirm the window stays open; the packaged tarball was verified and downloaded.
- Windows release build succeeded locally with build-machine paths remapped; the rebuilt executable was smoke-tested from a clean extracted folder with PDFium thumbnails loading from `pdfium\pdfium.dll`.

## Checksums

- `PDF-Toolkit-1.0.0-windows-x64.zip` (17,654,282 bytes)
  - SHA-256: `e824e1aa389804c8f426815d6cec86e15b88543b33c460ee081b770456c4f270`
- `PDF-Toolkit-1.0.0-linux-x64.tar.gz` (19,432,759 bytes)
  - SHA-256: `875c2296f87b0bdbd4443c2cd059461dc3a07264ac4b12fe7f43c0b752f5bc01`

## Notes

- The application is not code-signed on either platform. Windows SmartScreen may show a warning the first time it runs; choose **More info -> Run anyway** if you trust the source. On first launch, Windows may take a few seconds to scan the new executable. On Linux, allow the unsigned binary only if you downloaded it from this release page.
- On Linux, "System" appearance reads GNOME's `color-scheme` preference (or the `GTK_THEME` environment variable) and otherwise falls back to light. Light and Dark can always be selected manually in Settings.
- Linux preferences are stored in `$XDG_CONFIG_HOME/PDF Toolkit/native/settings.txt` (`~/.config/PDF Toolkit/native/settings.txt` by default).

## License

MIT License - Copyright (c) 2026 Ahmed Dourari. Third-party notices are included in the package and in the repository.

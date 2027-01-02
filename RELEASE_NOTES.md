# PDF Toolkit 1.0.0 - Windows x64 and Linux x64

A fast, fully offline PDF toolkit for Windows and Linux with an Arabic (RTL) interface and English one click away. Built with Rust, Freya (Skia), and PDFium.

![PDF Toolkit - Merge screen](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/01-merge-ar.png)

## Highlights

- **Merge, split, compress, images to PDF, pages, and LaTeX to PDF** - all local, with progress and Cancel.
- **Never modifies original files** - outputs are written atomically with unique names.
- **Fully offline** - no network requests, telemetry, ads, or remote assets.
- **Arabic first** - full RTL layout, bundled Cairo font, Arabic file names, and instant English switching.
- **Scan enhancement** - auto-crop, deskew, contrast, grayscale, and black-and-white modes with preview.
- **Real page thumbnails** rendered offline by PDFium.
- **Native installers and portable packages** for Windows x64 and Linux x86_64 with no runtime downloads.

## Download

**Windows 10/11 (64-bit)**

- **MSI installer:** Download [PDF-Toolkit-1.0.0-windows-x64.msi](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.msi), double-click to install, then start PDF Toolkit from the Start Menu. The installer is per-user (no administrator rights required) and uninstalls from Settings > Apps. No WebView2, no .NET, no internet connection needed.
- **Portable ZIP:** Download [PDF-Toolkit-1.0.0-windows-x64.zip](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.zip), extract it, and run `pdf-toolkit.exe`. Keep the `pdfium` folder next to the executable.

**Linux (x86_64)**

- **Debian/Ubuntu (DEB):** Download [PDF-Toolkit-1.0.0-linux-x64.deb](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.deb), then run `sudo apt install ./PDF-Toolkit-1.0.0-linux-x64.deb`.
- **Fedora/RHEL/openSUSE (RPM):** Download [PDF-Toolkit-1.0.0-linux-x64.rpm](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.rpm), then run `sudo dnf install ./PDF-Toolkit-1.0.0-linux-x64.rpm` (or `sudo zypper install ./PDF-Toolkit-1.0.0-linux-x64.rpm`).
- **AppImage:** Download [PDF-Toolkit-1.0.0-linux-x64.AppImage](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.AppImage), then run `chmod +x PDF-Toolkit-1.0.0-linux-x64.AppImage && ./PDF-Toolkit-1.0.0-linux-x64.AppImage`.
- **Portable tarball:** Download [PDF-Toolkit-1.0.0-linux-x64.tar.gz](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.tar.gz), extract it, and run `./pdf-toolkit`. Keep the `pdfium` folder next to the executable.

All Linux packages require glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+, and compatible distributions) and an X11 or Wayland desktop session with OpenGL support. Native file dialogs use XDG Desktop Portal with `libdbus-1.so.3` (standard on most desktop distributions; `zenity` is used as a fallback if the portal is unavailable). No internet connection is needed.

The DEB and RPM installers place the app in `/usr/lib/pdf-toolkit`, add `/usr/bin/pdf-toolkit`, a desktop entry, and application icons, and can be removed with the system package manager. The AppImage is a single-file portable application.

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
| ![Merge Arabic](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/01-merge-ar.png) | ![Split](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/03-split.png) |

| Compress | Images to PDF |
| --- | --- |
| ![Compress](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/04-compress.png) | ![Images to PDF](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/05-images-to-pdf.png) |

| Pages | LaTeX to PDF |
| --- | --- |
| ![Pages](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/06-pages.png) | ![LaTeX](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/07-latex-to-pdf.png) |

| Merge (English) | Settings |
| --- | --- |
| ![Merge English](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/02-merge-en.png) | ![Settings](https://raw.githubusercontent.com/ahhmeddo-o/pdf-toolkit/main/screenshots/08-settings.png) |

## Verification

- `cargo fmt --check` - passed on Windows locally and on Linux CI.
- `cargo clippy --all-targets -- -D warnings` - passed on Windows locally and on Linux CI.
- `cargo test --workspace` - 296 passed, 0 failed, 3 ignored on both Windows locally and Linux CI, including live PDFium rendering with the bundled `libpdfium.so` on Linux.
- Linux CI built the release binary and launched it under Xvfb (software OpenGL) for 15 seconds to confirm the window stays open. It also built the portable tarball, DEB, RPM, and AppImage; verified DEB/RPM metadata; installed and launched the DEB under Xvfb; and launched the AppImage under Xvfb with extraction.
- Windows release build succeeded locally with build-machine paths remapped; the rebuilt executable was smoke-tested from a clean extracted folder with PDFium thumbnails loading from `pdfium\pdfium.dll`. The MSI was installed per-user without administrator rights, launched successfully, and uninstalled cleanly; the MSI contents were scanned for build-machine paths.

## Checksums

- `PDF-Toolkit-1.0.0-windows-x64.msi` (17,928,192 bytes)
  - SHA-256: `0be1374c2af1b001c0ad78ffff3bfe88b9da914046d9dfc30803c52a35da6699`
- `PDF-Toolkit-1.0.0-windows-x64.zip` (17,654,323 bytes)
  - SHA-256: `94eee6017b7980f8a9627ef45b625a3230362d98ef8eefca35848bc210840487`
- `PDF-Toolkit-1.0.0-linux-x64.deb` (15,685,888 bytes)
  - SHA-256: `6deab8dda70818373a5a6de7b0f2050a1103fd7c700beac78e71f93b2172ff20`
- `PDF-Toolkit-1.0.0-linux-x64.rpm` (19,366,741 bytes)
  - SHA-256: `939ba6d94c406079417617bada70652d99b5591a22085ccaf07817f245b17c0a`
- `PDF-Toolkit-1.0.0-linux-x64.AppImage` (18,881,016 bytes)
  - SHA-256: `3a1989fea370f13515944205b096975f16605867575ae07a915864281b04fa13`
- `PDF-Toolkit-1.0.0-linux-x64.tar.gz` (19,433,100 bytes)
  - SHA-256: `612da7d5914e60a8c0407235c9a069b6da2e9502fdd220d1098035dd1d2794e7`

## Notes

- The application and installers are not code-signed on either platform. Windows SmartScreen may show a warning on the first launch or when opening the MSI; choose **More info -> Run anyway** if you trust the source. On first launch, Windows may take a few seconds to scan the new executable. On Linux, allow the unsigned package or binary only if you downloaded it from this release page.
- On Linux, "System" appearance reads GNOME's `color-scheme` preference (or the `GTK_THEME` environment variable) and otherwise falls back to light. Light and Dark can always be selected manually in Settings.
- Linux preferences are stored in `$XDG_CONFIG_HOME/PDF Toolkit/native/settings.txt` (`~/.config/PDF Toolkit/native/settings.txt` by default).

## License

MIT License - Copyright (c) 2026 Ahmed Dourari. Third-party notices are included in the package and in the repository.

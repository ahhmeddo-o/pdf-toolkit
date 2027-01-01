# AGENTS.md: PDF Toolkit

Native offline Windows and Linux desktop app for PDF tools: merge, split,
compress, images to PDF, scan enhancement, extract / rotate / delete pages, and
LaTeX to PDF. Built with Rust, Freya (Skia), and PDFium. The default UI language
is Arabic (RTL), with English as a second language. No webview and no
HTML/CSS/JS UI.

## 1. Non-negotiable rules

1. **Fully offline.** No network access of any kind: no HTTP requests, no
   telemetry, no analytics, no update checks, no CDN, no remote fonts, no remote
   images. Never add a URL to the code, config, or UI. Keep Freya's
   `remote-asset` feature off.
2. **Never modify the user's original files.** Write output to a temp file in
   the same folder, then rename it (atomic write). Never overwrite an existing
   file: use the unique-name helper (name_1.pdf, name_2.pdf).
3. **No panics in production code.** No `unwrap()`, `expect()`, `panic!`,
   unchecked indexing, or `unreachable!` outside tests. Return `Result` with
   `thiserror` types. A panic must never cross a job/UI boundary; map unexpected
   failures to code `INTERNAL`.
4. **Do not add dependencies** without telling me why first. Check the license:
   avoid AGPL and GPL. Prefer MIT / Apache-2.0 / BSD / MPL. Keep
   `THIRD_PARTY_LICENSES` up to date when crates, fonts, or PDFium change.
5. **Do not go beyond the current phase.** Do only what the current prompt
   asks. When it is done, run the checks, report, and STOP. Do not start the
   next phase on your own.
6. **Ask before big changes.** If a task needs changing the architecture,
   crate layout, public APIs, or files outside the current phase, explain and
   ask first.

## 2. Architecture

```text
pdf-toolkit/
├── Cargo.toml                 # workspace + root app package
├── build.rs                   # Windows icon and version metadata (winresource)
├── AGENTS.md
├── src/                       # native Freya UI and app orchestration
│   ├── main.rs                # window, navigation, app shell
│   ├── merge.rs / split.rs / compress.rs / images.rs
│   ├── pages.rs / latex.rs / latex_screen.rs / scan.rs
│   ├── settings.rs / prefs.rs / theme.rs / widgets.rs / model.rs
│   ├── thumbs.rs              # PDFium thumbnail/preview integration
│   ├── ranges.rs              # input range helpers
│   └── i18n.rs + i18n/        # all user-visible strings (AR + EN)
├── crates/
│   ├── pdf-core/              # ALL PDF business logic. Zero UI dependencies.
│   └── pdf-preview/           # PDFium engine + render cache
├── assets/                    # bundled Cairo and Noto Sans Math fonts + OFL
├── resources/pdfium/          # 64-bit Windows pdfium.dll, license, notices
├── resources/pdfium-linux-x64/ # 64-bit Linux libpdfium.so, license, notices
├── packaging/                 # per-platform README files included in packages
├── .github/workflows/         # Linux CI build, checks, and packaging
├── icons/                     # app icon (PNG/ICO) embedded in exe/window
├── screenshots/               # README/release screenshots
└── dist/                      # local release staging/zip (gitignored)
```

- **pdf-core** does the PDF work. It never imports Freya/app UI and never
  prints to the console. It reports progress through callbacks.
- **pdf-preview** owns PDFium loading, rendering, and thumbnail caching. PDFium
  is resolved from `resources/pdfium` (Windows) or `resources/pdfium-linux-x64`
  (Linux) during development, `pdfium/` next to the executable at runtime, or an
  ancestor `resources/pdfium` folder; the Windows ZIP ships `pdfium/pdfium.dll`
  beside the exe and the Linux tarball ships `pdfium/libpdfium.so`.
- **src/** is the Freya/Skia app. Screens validate input, run operations on
  background threads, stream progress to UI state, and map error codes. No
  business logic in screens.
- Do not change `pdf-core` while working on UI-only tasks, or UI while working
  on `pdf-core`, unless the prompt says so.

## 3. Rust conventions

- Edition 2021 or later. Run `cargo fmt` and `cargo clippy --all-targets -- -D
  warnings` with **zero warnings** before reporting.
- Errors: one `PdfError` enum with stable error codes (for example
  `PASSWORD_PROTECTED`, `CORRUPTED`, `INVALID_RANGE`, `CANCELLED`, `INTERNAL`).
  The UI translates codes, so never rely on raw error text; use a generic
  translated fallback that still includes the code.
- Pages are **1-based** in the public API and in the UI. Convert to 0-based
  only inside the internals.
- Long operations take a progress callback `(current, total)` and a
  cancellation flag `Arc<AtomicBool>`, check it between units of work, throttle
  UI progress updates (about 20 per second at most), and delete temp files on
  cancel or failure. Clear each screen's cancel flag when its job finishes,
  even on error.
- Memory: never load a whole large file or many decoded images at once if it
  can be avoided. Use `rayon` with bounded parallelism. Keep PDFium rendering
  lazy/cached.
- Comments: short, explain WHY, not WHAT.
- Paths: always use `Path` / `PathBuf`. Never build paths by string
  concatenation. Support Arabic characters and spaces in paths.

## 4. Testing

- Every module in pdf-core has tests. Generate test PDFs, images, and LaTeX
  inputs **programmatically inside the tests**, so they do not depend on
  external files.
- After every operation test: assert that the original input file's hash is
  unchanged.
- Always cover: invalid input, corrupted file, password-protected file,
  cancellation, Arabic file names, paths with spaces.
- Commands before reporting a phase as done:

  ```powershell
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test --workspace
  cargo build
  cargo build --release
  ```

- Report the real output. Never claim tests pass without running them.

## 5. UI rules (Freya / Skia)

- **Native only.** Use Freya components, inline vector icons, and Skia
  primitives from the existing `widgets.rs`/`theme.rs` patterns. No webview,
  HTML/CSS/JS, bundler, or npm dependencies.
- **Everything local.** Fonts are bundled in `assets/` (Cairo for Arabic and
  Noto Sans Math for LaTeX preview/math) with OFL license texts. No remote
  assets or URLs in UI code.
- **Arabic RTL first.** Start in Arabic RTL with English one click away and
  switch at runtime without reloading. Mirror direction-implying icons and
  layout.
- **Bidi correctness.** File names, paths, numbers, and page ranges (like
  `1-3,5`) must render correctly inside RTL text (isolation/appropriate
  direction), and show Western digits (0-9) in both languages.
- **All user-visible text lives in `src/i18n.rs` and `src/i18n/*.rs`.** No
  hardcoded user-facing strings in screens or widgets. Arabic and English
  structs must define every field; keep both in sync. Backend error codes map
  to translated messages.
- Style through design tokens in `theme.rs` for light and dark themes. One
  accent color, readable body text, good contrast.
- Accessibility: keyboard navigation, visible focus, labelled controls,
  progress/result announcements, and respect reduced motion where applicable.
- Never use blocking message boxes, `alert()`, `confirm()`, or `prompt()`. Use
  in-app notices/modals.

## 6. Security and runtime

- Files reach the app only as paths chosen through native file/folder dialogs
  or drag and drop.
- No shell execution, no arbitrary filesystem capabilities, no network
  capabilities, no update mechanism.
- Run operations off the UI thread; never block rendering while a job runs.
- Catch panics at job/UI boundaries and surface code `INTERNAL` instead of
  crashing.
- Never run the same job concurrently on one screen; ignore/disable duplicate
  starts and always release cancellation state when done.
- Release binaries must not embed local build-machine paths. Avoid runtime
  `env!("CARGO_MANIFEST_DIR")` lookups in shipped code, build packages with
  `--remap-path-prefix`, and scan the executable for usernames, `OneDrive`,
  `Users\`, `.cargo`, and `.rustup` before uploading an asset.
- The app is portable: no installer, no registry writes, no admin rights.
  Preferences live only in `%APPDATA%\PDF Toolkit\native\settings.txt` on Windows
  and `$XDG_CONFIG_HOME/PDF Toolkit/native/settings.txt` (usually
  `~/.config/PDF Toolkit/native/settings.txt`) on Linux.

## 7. Product behavior to preserve

- Compress: if the result is not smaller than the original, keep the original
  and report "cannot be compressed further". This is not an error.
- JPEG images in images-to-PDF are embedded as-is (no re-encoding).
- Protected or corrupted files are rejected with a clear, translated message
  that names the file. Never crash.
- Text, fonts, vector graphics, links, and bookmarks must survive compression
  unchanged. Never rasterize pages.
- LaTeX output is fully vector and processed offline by the built-in engine.

## 8. How to report at the end of each phase

1. List the files created or changed (with paths).
2. Show the real output of fmt, clippy, tests, and builds.
3. List known limitations honestly, including anything that was skipped or
   only partly done.
4. Say exactly what I should see or click to verify it by hand.
5. Stop and wait for my confirmation.

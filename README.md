<div dir="rtl">

# PDF Toolkit

**أداة PDF مكتبية سريعة تعمل دون اتصال بالإنترنت على Windows وLinux، بواجهة عربية أولاً وإنجليزية بضغطة واحدة.**

![PDF Toolkit - شاشة الدمج](screenshots/01-merge-ar.png)

[English version](#english) · [تحميل Windows (MSI)](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.msi) · [تحميل Linux (DEB)](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.deb) · [أحدث إصدار](https://github.com/ahhmeddo-o/pdf-toolkit/releases/latest) · [الترخيص](#الترخيص)

## المزايا

| الأداة | ما تفعله |
| --- | --- |
| **دمج PDF** | اجمع عدة ملفات PDF في مستند واحد، مع إعادة الترتيب والتحقق من كل ملف (عدد الصفحات، الحجم، الملفات المحمية أو التالفة). |
| **تقسيم PDF** | قسّم الملف حسب النطاقات (`1-3,5`)، أو كل عدد محدد من الصفحات، أو صفحة لكل ملف، مع معاينة الأجزاء قبل التنفيذ. |
| **ضغط PDF** | ثلاثة مستويات: خفيف، متوازن، قوي. يحسّن الصور والتدفقات مع الحفاظ على النصوص والخطوط والروابط وعدم تحويل الصفحات إلى صور. إذا لم يكن الملف أصغر يُحتفظ بالأصل. |
| **تحويل الصور إلى PDF** | JPG وPNG وWEBP وBMP وTIFF، مع مقاس A4 أو Letter أو حسب الصورة، والاتجاه والهوامش ووضع الملء. صور JPEG تُدمج كما هي دون إعادة ترميز. |
| **تحسين المسح الضوئي** | أوضاع: إيقاف، ألوان محسّنة، تدرج رمادي ناعم، أبيض وأسود، مع قصّ تلقائي للحواف وتصحيح الميل ومعاينة قبل الحفظ. |
| **إدارة الصفحات** | استخرج أو أدر (90° / 180° / 270°) أو احذف صفحات محددة، مع مصغّرات حقيقية لكل صفحة ومعاينة كبيرة. |
| **LaTeX إلى PDF** | اكتب نصوصاً وعربياً ومعادلات وجداول وفهارس ومصفوفات، واحصل على PDF متجهي بالكامل دون اتصال. |
| **الإعدادات** | اللغة (العربية/الإنجليزية)، المظهر (فاتح/داكن/حسب النظام)، مجلد الحفظ الافتراضي، وشاشة «عن التطبيق» مع التراخيص. |

## لماذا PDF Toolkit؟

- **يعمل دون اتصال تماماً:** لا توجد طلبات شبكة، ولا تتبع، ولا إعلانات، ولا تحديثات تلقائية، ولا خطوط أو صور عن بُعد. كل شيء داخل التطبيق.
- **لا يعدّل ملفاتك الأصلية أبداً:** كل عملية تُكتب إلى ملف مؤقت في المجلد نفسه ثم تُستبدل باسم فريد (`name_1.pdf`، `name_2.pdf`...) ولا تُستبدل أي ملفات موجودة.
- **عربي أولاً:** واجهة RTL كاملة، وخط Cairo مضمّن، ودعم لأسماء الملفات العربية والمسافات، مع تبديل فوري إلى الإنجليزية.
- **سريع وآمن:** العمليات تعمل في الخلفية مع شريط تقدم وزر إلغاء، والواجهة لا تتجمد، والأخطاء تظهر برسائل واضحة تذكر اسم الملف.
- **سهولة الوصول:** تنقل كامل بلوحة المفاتيح، وتركيز مرئي، وإعلانات `aria-live`، واحترام تقليل الحركة.

## التحميل

حمّل مباشرة من الإصدار `v1.0.0`:

### Windows 10/11 (64-bit)

- **المثبّت (MSI):** [PDF-Toolkit-1.0.0-windows-x64.msi](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.msi) — ثبّت دون صلاحيات مسؤول، ثم شغّل التطبيق من قائمة ابدأ. أزل التثبيت من الإعدادات > التطبيقات.
- **النسخة المحمولة (ZIP):** [PDF-Toolkit-1.0.0-windows-x64.zip](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.zip) — فك الضغط ثم شغّل `pdf-toolkit.exe`.

### Linux (x86_64)

- **Debian/Ubuntu (DEB):** [PDF-Toolkit-1.0.0-linux-x64.deb](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.deb) — `sudo apt install ./PDF-Toolkit-1.0.0-linux-x64.deb`
- **Fedora/RHEL/openSUSE (RPM):** [PDF-Toolkit-1.0.0-linux-x64.rpm](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.rpm) — `sudo dnf install ./PDF-Toolkit-1.0.0-linux-x64.rpm` أو `sudo zypper install ./PDF-Toolkit-1.0.0-linux-x64.rpm`
- **AppImage:** [PDF-Toolkit-1.0.0-linux-x64.AppImage](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.AppImage) — `chmod +x PDF-Toolkit-1.0.0-linux-x64.AppImage && ./PDF-Toolkit-1.0.0-linux-x64.AppImage`
- **النسخة المحمولة (tar.gz):** [PDF-Toolkit-1.0.0-linux-x64.tar.gz](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.tar.gz) — فك الضغط ثم شغّل `./pdf-toolkit`.

أو افتح [صفحة الإصدار](https://github.com/ahhmeddo-o/pdf-toolkit/releases/tag/v1.0.0). في النسخ المحمولة أبقِ مجلد `pdfium` بجانب الملف التنفيذي. المثبّتات تنشئ اختصارات وتُدرج التطبيق في قائمة التطبيقات، وتُبقي الإعدادات في مجلد الإعدادات المحلي.

تحتوي الحزمة المحمولة على Windows على:

```text
PDF-Toolkit-1.0.0/
├── pdf-toolkit.exe
├── pdfium/
│   └── pdfium.dll
├── README.txt
├── LICENSE
└── THIRD_PARTY_LICENSES.txt
```

وتحتوي الحزمة المحمولة على Linux على:

```text
PDF-Toolkit-1.0.0-linux-x64/
├── pdf-toolkit
├── pdfium/
│   └── libpdfium.so
├── README.txt
├── LICENSE
└── THIRD_PARTY_LICENSES.txt
```

> **ملاحظة:** لا يعمل التطبيق دون مجلد `pdfium` بجانبه، لأنه يستخدم `pdfium.dll` على Windows و`libpdfium.so` على Linux لرسم مصغّرات الصفحات ومعاينات PDF.

**متطلبات Windows:** Windows 10 أو 11 (64-bit). لا يحتاج WebView2 ولا .NET ولا اتصالاً بالإنترنت.

**متطلبات Linux:** توزيعة x86_64 بمعيار glibc 2.35 أو أحدث (مثل Ubuntu 22.04 فأحدث، Debian 12 فأحدث، Fedora 36 فأحدث)، وجلسة سطح مكتب X11 أو Wayland مع دعم OpenGL. لحوارات الملفات الأصلية يلزم XDG Desktop Portal (موجود عادة في GNOME وKDE وXFCE) والمكتبة `libdbus-1.so.3`؛ وإن لم تتوفر البوابة يمكن تثبيت `zenity` كبديل. لا يحتاج التطبيق إلى اتصال بالإنترنت.

## صور التطبيق

| الدمج (عربي) | التقسيم |
| --- | --- |
| ![الدمج](screenshots/01-merge-ar.png) | ![التقسيم](screenshots/03-split.png) |

| الضغط | الصور إلى PDF |
| --- | --- |
| ![الضغط](screenshots/04-compress.png) | ![الصور إلى PDF](screenshots/05-images-to-pdf.png) |

| الصفحات والمصغّرات | LaTeX إلى PDF |
| --- | --- |
| ![الصفحات](screenshots/06-pages.png) | ![LaTeX](screenshots/07-latex-to-pdf.png) |

| الدمج (إنجليزي) | الإعدادات |
| --- | --- |
| ![الدمج بالإنجليزية](screenshots/02-merge-en.png) | ![الإعدادات](screenshots/08-settings.png) |

## البناء من المصدر

**على Windows** يتطلب:

- Rust stable (MSVC) و`rustup`
- Visual Studio Build Tools 2022 مع «Desktop development with C++» (لأداة `rc.exe` التي تدمج الأيقونة)

```powershell
cargo build --release
```

الناتج: `target\release\pdf-toolkit.exe`.

**على Linux (Ubuntu/Debian)** يتطلب Rust stable ومكتبات التطوير:

```bash
sudo apt-get install -y build-essential pkg-config \
  libfontconfig1-dev libfreetype-dev libgl1-mesa-dev libegl1-mesa-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxcb1-dev libdbus-1-dev
cargo build --release
```

الناتج: `target/release/pdf-toolkit`. ملف `.github/workflows/linux.yml` يبني ويختبر الحزمة على `ubuntu-22.04` ويجهّز `PDF-Toolkit-1.0.0-linux-x64.tar.gz` (مع إمكانية إرفاقها بإصدار GitHub).

للتشغيل من مجلد البناء استخدم الملف التنفيذي مع مجلد `pdfium` بجانبه (كما في الحزمة)، أو شغّله من جذر المستودع حيث يوجد `resources/pdfium` (ويندوز) أو `resources/pdfium-linux-x64` (لينكس).

### الاختبارات

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
```

## هيكل المشروع

```text
src/                    تطبيق Freya الأصلي (Rust + Skia)
crates/pdf-core/        منطق PDF: الدمج، التقسيم، الضغط، الصور، الصفحات، الفحص
crates/pdf-preview/     مصغّرات الصفحات عبر PDFium
assets/                 خطوط Cairo وNoto Sans Math وتراخيصها
resources/pdfium/       مكتبة PDFium 64-bit لويندوز وتراخيصها (BSD-3-Clause)
resources/pdfium-linux-x64/ مكتبة PDFium 64-bit للينكس وتراخيصها (BSD-3-Clause)
packaging/              ملفات README المضمّنة في الحزم
.github/workflows/      بناء واختبار Linux ورفع الحزمة
icons/                  أيقونة التطبيق
screenshots/            صور صفحة الإصدار
```

## الترخيص

هذا المشروع مرخّص تحت **MIT License** — راجع [LICENSE](LICENSE).

حقوق النشر © 2026 Ahmed Dourari.

يستخدم المشروع مكتبات مفتوحة المصدر؛ تفاصيل تراخيصها في [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

</div>

---

## English

**PDF Toolkit** is a fast offline desktop app for Windows and Linux for everyday PDF work, built with Rust, Freya, Skia, and PDFium. The interface is Arabic (RTL) by default with English one click away.

![PDF Toolkit - Merge screen](screenshots/02-merge-en.png)

[Download Windows (MSI)](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.msi) · [Download Linux (DEB)](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.deb) · [Latest release](https://github.com/ahhmeddo-o/pdf-toolkit/releases/tag/v1.0.0)

### Features

- **Merge PDFs** - combine files, reorder them, validate page counts and sizes, and report protected or corrupted inputs.
- **Split PDFs** - by ranges (`1-3,5`), every N pages, or one page per file, with a parts preview.
- **Compress PDFs** - Light / Balanced / Strong. Optimizes images and streams, keeps text, fonts, vectors, and links intact, never rasterizes pages, and keeps the original when no smaller output is possible.
- **Images to PDF** - JPG, PNG, WEBP, BMP, and TIFF with A4/Letter/fit-to-image pages, orientation, margins, and fit/fill modes. JPEG data is embedded as-is.
- **Scan enhancement** - Off, Enhanced color, Soft grayscale, and Black & white with auto-crop, deskew, contrast, and preview before saving.
- **Pages** - extract, rotate (90° / 180° / 270°), or delete pages with real PDFium thumbnails and a large preview.
- **LaTeX to PDF** - a safe offline LaTeX subset with text, Arabic, math, matrices, tables, TOC, lists, and quotes, producing fully vector PDFs.
- **Settings** - language, light/dark/system appearance, default output folder, and an About panel with third-party notices.

### Offline and privacy

- No network code, no telemetry, no analytics, no update checks, no remote assets.
- Original files are never modified. Every output goes to a same-folder temp file and is renamed atomically to a unique name (`name_1.pdf`, ...).
- Arabic file names and spaces are supported.
- Preferences are stored locally under `%APPDATA%\PDF Toolkit\native\settings.txt` on Windows and `$XDG_CONFIG_HOME/PDF Toolkit/native/settings.txt` on Linux (`~/.config/PDF Toolkit/native/settings.txt` by default).

### Download

Download directly from release `v1.0.0`:

**Windows 10/11 (64-bit)**

- **MSI installer:** [PDF-Toolkit-1.0.0-windows-x64.msi](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.msi) - installs per user without administrator rights and adds a Start Menu shortcut. Uninstall from Settings > Apps.
- **Portable ZIP:** [PDF-Toolkit-1.0.0-windows-x64.zip](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-windows-x64.zip) - extract it and run `pdf-toolkit.exe`.

**Linux (x86_64)**

- **Debian/Ubuntu (DEB):** [PDF-Toolkit-1.0.0-linux-x64.deb](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.deb) - `sudo apt install ./PDF-Toolkit-1.0.0-linux-x64.deb`
- **Fedora/RHEL/openSUSE (RPM):** [PDF-Toolkit-1.0.0-linux-x64.rpm](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.rpm) - `sudo dnf install ./PDF-Toolkit-1.0.0-linux-x64.rpm` or `sudo zypper install ./PDF-Toolkit-1.0.0-linux-x64.rpm`
- **AppImage:** [PDF-Toolkit-1.0.0-linux-x64.AppImage](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.AppImage) - `chmod +x PDF-Toolkit-1.0.0-linux-x64.AppImage && ./PDF-Toolkit-1.0.0-linux-x64.AppImage`
- **Portable tarball:** [PDF-Toolkit-1.0.0-linux-x64.tar.gz](https://github.com/ahhmeddo-o/pdf-toolkit/releases/download/v1.0.0/PDF-Toolkit-1.0.0-linux-x64.tar.gz) - extract it and run `./pdf-toolkit`.

Or open the [release page](https://github.com/ahhmeddo-o/pdf-toolkit/releases/tag/v1.0.0). Keep the `pdfium` folder next to the executable in the portable packages (`pdfium.dll` on Windows, `libpdfium.so` on Linux). Installers add the app to the system application menu and keep preferences in the local user settings folder.

**Windows requirements:** Windows 10 or 11, 64-bit. No WebView2, no .NET, no internet connection. The MSI installer is per-user and does not require administrator rights.

**Linux requirements:** x86_64 with glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+, and compatible distributions) and an X11 or Wayland desktop session with OpenGL support. Native file dialogs need an XDG Desktop Portal backend (standard on GNOME, KDE, and XFCE) and `libdbus-1.so.3`; if the portal is unavailable, install `zenity` as a fallback. No internet connection is required.

### Build from source

**Windows:** Rust stable (MSVC) and Visual Studio Build Tools 2022 with Desktop development with C++.

```powershell
cargo build --release
```

The binary is written to `target\release\pdf-toolkit.exe`.

**Linux (Ubuntu/Debian):** Rust stable and the development libraries:

```bash
sudo apt-get install -y build-essential pkg-config \
  libfontconfig1-dev libfreetype-dev libgl1-mesa-dev libegl1-mesa-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxcb1-dev libdbus-1-dev
cargo build --release
```

The binary is written to `target/release/pdf-toolkit`. The `.github/workflows/linux.yml` workflow builds and tests on `ubuntu-22.04`, packages `PDF-Toolkit-1.0.0-linux-x64.tar.gz`, `.deb`, `.rpm`, and `.AppImage`, and can attach them to a GitHub release when dispatched with a release tag. The Windows MSI can be built from `packaging/windows/build-msi.ps1` with WiX Toolset 3.14.

### License

MIT License - see [LICENSE](LICENSE). Copyright (c) 2026 Ahmed Dourari.

Third-party notices are in [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

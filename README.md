<div dir="rtl">

# PDF Toolkit

**أداة PDF مكتبية سريعة تعمل دون اتصال بالإنترنت، بواجهة عربية أولاً وإنجليزية بضغطة واحدة.**

![PDF Toolkit - شاشة الدمج](screenshots/01-merge-ar.png)

[English version](#english) · [أحدث إصدار](https://github.com/ahhmeddo-o/pdf/releases/latest) · [الترخيص](#الترخيص)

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

1. افتح [أحدث إصدار](https://github.com/ahhmeddo-o/pdf/releases/latest).
2. حمّل الملف `PDF-Toolkit-1.0.0-windows-x64.zip`.
3. فك الضغط في أي مجلد ثم شغّل `pdf-toolkit.exe`.

الحزمة لا تحتاج تثبيتاً. تحتوي على:

```text
PDF-Toolkit-1.0.0/
├── pdf-toolkit.exe
├── pdfium/
│   └── pdfium.dll
├── README.txt
├── LICENSE
└── THIRD_PARTY_LICENSES.txt
```

> **ملاحظة:** لا يُشغَّل التطبيق دون مجلد `pdfium` بجانبه، لأنه يستخدم `pdfium.dll` لرسم مصغّرات الصفحات ومعاينات PDF.

**المتطلبات:** Windows 10 أو 11 (64-bit). لا يحتاج WebView2 ولا .NET ولا اتصالاً بالإنترنت.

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

يتطلب Windows مع:

- Rust stable (MSVC) و`rustup`
- Visual Studio Build Tools 2022 مع «Desktop development with C++» (لأداة `rc.exe` التي تدمج الأيقونة)

```powershell
cargo build --release
```

الناتج: `target\release\pdf-toolkit.exe`.

للتشغيل من مجلد البناء استخدم `pdf-toolkit.exe` مع مجلد `pdfium` بجانبه (كما في الحزمة)، أو شغّله من جذر المستودع حيث يوجد `resources\pdfium`.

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
resources/pdfium/       مكتبة PDFium 64-bit وتراخيصها (BSD-3-Clause)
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

**PDF Toolkit** is a fast offline Windows desktop app for everyday PDF work, built with Rust, Freya, Skia, and PDFium. The interface is Arabic (RTL) by default with English one click away.

![PDF Toolkit - Merge screen](screenshots/02-merge-en.png)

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
- Preferences are stored locally under `%APPDATA%\PDF Toolkit\native\settings.txt`.

### Download

1. Open the [latest release](https://github.com/ahhmeddo-o/pdf/releases/latest).
2. Download `PDF-Toolkit-1.0.0-windows-x64.zip`.
3. Extract it anywhere and run `pdf-toolkit.exe` (keep the `pdfium` folder next to it).

**Requirements:** Windows 10 or 11, 64-bit. No installer, no WebView2, no .NET, no internet connection.

### Build from source

Prerequisites: Rust stable (MSVC) and Visual Studio Build Tools 2022 with Desktop development with C++.

```powershell
cargo build --release
```

The binary is written to `target\release\pdf-toolkit.exe`.

### License

MIT License - see [LICENSE](LICENSE). Copyright (c) 2026 Ahmed Dourari.

Third-party notices are in [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

PDF Toolkit 1.0.0 - Windows x64
================================

A fast, fully offline PDF toolkit for Windows with an Arabic (RTL) interface and
English one click away. Built with Rust, Freya (Skia), and PDFium.

أداة PDF سريعة تعمل دون اتصال بالإنترنت، بواجهة عربية أولاً (RTL) وإنجليزية
بضغطة زر. مبنية بـ Rust وFreya (Skia) وPDFium.

Quick start / التشغيل السريع
----------------------------

MSI installer:
1. Double-click PDF-Toolkit-1.0.0-windows-x64.msi.
2. Start PDF Toolkit from the Start Menu.
3. Uninstall from Settings > Apps > PDF Toolkit.

Portable ZIP:
1. Extract the whole folder anywhere.
2. Run pdf-toolkit.exe.
3. Keep the pdfium folder next to pdf-toolkit.exe. Without pdfium\pdfium.dll,
   page thumbnails and previews are unavailable.

مثبّت MSI:
١. انقر نقراً مزدوجاً على PDF-Toolkit-1.0.0-windows-x64.msi.
٢. شغّل PDF Toolkit من قائمة ابدأ.
٣. أزل التثبيت من الإعدادات > التطبيقات > PDF Toolkit.

النسخة المحمولة ZIP:
١. فُك ضغط المجلد كاملاً في أي مكان.
٢. شغّل pdf-toolkit.exe.
٣. أبقِ مجلد pdfium بجوار pdf-toolkit.exe. بدونه (pdfium\pdfium.dll) لن تعمل
   مصغّرات الصفحات ومعاينتها.

The MSI installs per user without administrator rights. No WebView2, no .NET,
and no internet connection are required. Works on Windows 10 and Windows 11
(64-bit).

يثبّت MSI للمستخدم الحالي دون صلاحيات مسؤول. لا يحتاج إلى WebView2 ولا .NET
ولا اتصال بالإنترنت. يعمل على Windows 10 وWindows 11 (64-bit).

Included files / الملفات المضمّنة
--------------------------------

  pdf-toolkit.exe            The application
  pdfium\pdfium.dll          PDF rendering engine used for previews
  README.txt                 This file
  LICENSE                    MIT License
  THIRD_PARTY_LICENSES.txt   Third-party notices and license texts

Features / المزايا
------------------

- Merge PDFs, reorder files, and validate pages and sizes.
- Split PDFs by ranges, every N pages, or one page per file.
- Compress PDFs with Light, Balanced, and Strong levels while keeping text,
  fonts, vectors, and links intact.
- Convert images (JPG, PNG, WEBP, BMP, TIFF) to PDF with scan enhancement
  options and preview.
- Extract, rotate, or delete PDF pages with real PDFium thumbnails.
- Convert a safe offline LaTeX subset to fully vector PDF, including Arabic.
- Settings for language, light/dark/system appearance, and default output
  folder.

Safety and privacy / الأمان والخصوصية
-------------------------------------

- Fully offline: no network requests, telemetry, analytics, ads, update
  checks, or remote assets.
- Original files are never modified. Results are saved with unique names such
  as name_1.pdf, and existing files are never overwritten.
- Preferences are stored locally in
  %APPDATA%\PDF Toolkit\native\settings.txt.
- The application is not code-signed yet. Windows SmartScreen may warn on the
  first launch; choose "More info" then "Run anyway" if you trust the source.

License / الترخيص
-----------------

MIT License - Copyright (c) 2026 Ahmed Dourari.
See LICENSE and THIRD_PARTY_LICENSES.txt.

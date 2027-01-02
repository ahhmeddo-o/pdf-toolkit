PDF Toolkit 1.0.0 - Linux x64
================================

A fast, fully offline PDF toolkit for Linux with an Arabic (RTL) interface and
English one click away. Built with Rust, Freya (Skia), and PDFium.

أداة PDF مكتبية سريعة تعمل دون اتصال بالإنترنت، بواجهة عربية أولاً (RTL)
والإنجليزية بضغطة واحدة. مبنية بـ Rust وFreya (Skia) وPDFium.

Quick start / البدء السريع
--------------------------

DEB/RPM package: launch PDF Toolkit from the application menu or run
pdf-toolkit.

AppImage: make it executable and run it:
  chmod +x PDF-Toolkit-1.0.0-linux-x64.AppImage
  ./PDF-Toolkit-1.0.0-linux-x64.AppImage

Portable tarball:
1. Extract the whole archive in any folder.
2. Run ./pdf-toolkit (or double-click it in your file manager).
3. Keep the pdfium folder next to pdf-toolkit. Without pdfium/libpdfium.so,
   page thumbnails and previews are unavailable.

حزمة DEB/RPM: شغّل PDF Toolkit من قائمة التطبيقات أو نفّذ pdf-toolkit.

ملف AppImage: اجعله قابلاً للتنفيذ ثم شغّله:
  chmod +x PDF-Toolkit-1.0.0-linux-x64.AppImage
  ./PDF-Toolkit-1.0.0-linux-x64.AppImage

النسخة المحمولة tar.gz:
١. فك ضغط الأرشيف كاملاً في أي مجلد.
٢. شغّل ./pdf-toolkit (أو انقر عليه نقراً مزدوجاً في مدير الملفات).
٣. أبقِ مجلد pdfium بجانب pdf-toolkit. بدون pdfium/libpdfium.so لن تعمل
   مصغّرات الصفحات والمعاينات.

No internet connection is required.

لا يحتاج البرنامج إلى اتصال بالإنترنت.

Requirements / المتطلبات
------------------------

- x86_64 Linux with glibc 2.35 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+,
  and compatible distributions).
- An X11 or Wayland desktop session with OpenGL support (Mesa software
  rendering also works).
- For native file/folder dialogs: an XDG Desktop Portal backend (standard on
  GNOME, KDE, and XFCE) and libdbus-1.so.3 (installed by default on most
  desktop distributions). If the portal is unavailable, install zenity as a
  fallback.

- لينكس x86_64 مع glibc 2.35 أو أحدث (Ubuntu 22.04 فأحدث، Debian 12 فأحدث،
  Fedora 36 فأحدث، والتوزيعات المتوافقة).
- جلسة سطح مكتب X11 أو Wayland مع دعم OpenGL (يعمل أيضاً العرض البرمجي من Mesa).
- لحوارات الملفات والمجلدات الأصلية: خلفية XDG Desktop Portal (موجودة عادة في
  GNOME وKDE وXFCE) ومكتبة libdbus-1.so.3 (مثبتة افتراضياً في معظم توزيعات
  سطح المكتب). إن لم يتوفر البوابة يمكن تثبيت zenity كبديل.

Included files / الملفات المضمّنة
---------------------------------

  pdf-toolkit                The application
  pdfium/libpdfium.so        PDF rendering engine used for previews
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
------------------------------------

- Fully offline: no network requests, telemetry, analytics, ads, update
  checks, or remote assets.
- Original files are never modified. Results are saved with unique names such
  as name_1.pdf, and existing files are never overwritten.
- Preferences are stored locally in
  $XDG_CONFIG_HOME/PDF Toolkit/native/settings.txt
  (~/.config/PDF Toolkit/native/settings.txt by default).
- The application is not code-signed. If your desktop warns about running an
  unsigned file, allow it only if you downloaded it from the official GitHub
  release page.

License / الترخيص
-----------------

MIT License - Copyright (c) 2026 Ahmed Dourari.
See LICENSE and THIRD_PARTY_LICENSES.txt.

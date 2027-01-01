//! Strings for the Settings screen and its About panel, in Arabic and English.

use super::Lang;

pub struct SettingsStrings {
    pub nav: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub info_note: &'static str,
    pub language_title: &'static str,
    pub language_desc: &'static str,
    pub language_arabic: &'static str,
    pub language_english: &'static str,
    pub theme_title: &'static str,
    pub theme_desc: &'static str,
    pub theme_light: &'static str,
    pub theme_dark: &'static str,
    pub theme_system: &'static str,
    pub folder_title: &'static str,
    pub folder_desc: &'static str,
    pub folder_clear: &'static str,
    pub about_title: &'static str,
    pub version_label: &'static str,
    pub identifier_label: &'static str,
    pub copyright_label: &'static str,
    pub offline_title: &'static str,
    pub offline_desc: &'static str,
    pub licenses_title: &'static str,
    pub licenses_desc: &'static str,
    pub licenses_button: &'static str,
    pub licenses_hide: &'static str,
    pub licenses_text: &'static str,
}

static AR: SettingsStrings = SettingsStrings {
    nav: "الإعدادات",
    title: "الإعدادات",
    desc: "خصّص اللغة والمظهر ومجلد الحفظ الافتراضي.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز وتُستعاد عند التشغيل التالي.",
    language_title: "اللغة",
    language_desc: "تُطبَّق فوراً دون إعادة تحميل.",
    language_arabic: "العربية",
    language_english: "English",
    theme_title: "المظهر",
    theme_desc: "اختر مظهراً فاتحاً أو داكناً أو اتبع إعداد النظام.",
    theme_light: "فاتح",
    theme_dark: "داكن",
    theme_system: "حسب النظام",
    folder_title: "مجلد الحفظ الافتراضي",
    folder_desc: "يُستخدم كبداية عند اختيار مكان حفظ الملفات في كل الأدوات.",
    folder_clear: "مسح المجلد الافتراضي",
    about_title: "عن PDF Toolkit",
    version_label: "الإصدار",
    identifier_label: "معرّف التطبيق",
    copyright_label: "حقوق النشر",
    offline_title: "يعمل دون اتصال بالإنترنت",
    offline_desc: "هذا التطبيق المبني بـ Freya وSkia لا يتصل بالشبكة إطلاقاً: لا يرفع ملفاتك ولا يجمع أي بيانات استخدام أو قياس عن بُعد.",
    licenses_title: "التراخيص مفتوحة المصدر",
    licenses_desc: "يُوزَّع PDF Toolkit بموجب ترخيص MIT ويستخدم مكتبة Freya (MIT) وrfd (MIT) وخط Cairo وخط Noto Sans Math (SIL OFL 1.1) وpdf-core (MIT) وpdf-preview (MIT) ومحرك PDFium (BSD-3-Clause) المضمَّن محلياً.",
    licenses_button: "عرض تراخيص الأطراف الثالثة",
    licenses_hide: "إخفاء التراخيص",
    licenses_text: "PDF Toolkit - third-party notices\n\nFreya 0.5.4\nLicense: MIT\nNative Rust GUI framework (Skia renderer).\n\nrfd 0.18\nLicense: MIT\nNative file and folder dialogs for Windows and Linux.\n\nCairo font\nLicense: SIL Open Font License 1.1\nBundled Arabic-friendly typeface.\n\nNoto Sans Math\nLicense: SIL Open Font License 1.1\nBundled math typeface for the offline LaTeX engine.\n\npdf-core\nLicense: MIT (this project)\nPDF inspect, merge, split, compress, images-to-PDF and page operations.\n\npdf-preview\nLicense: MIT (this project)\nOffline page thumbnails rendered from the bundled PDFium library.\n\nPDFium\nLicense: BSD-3-Clause\nCopyright 2014 The PDFium Authors. Bundled locally as pdfium.dll on Windows or libpdfium.so on Linux; used only for rendering page previews, with no network access.",
};

static EN: SettingsStrings = SettingsStrings {
    nav: "Settings",
    title: "Settings",
    desc: "Customize language, appearance, and the default output folder.",
    info_note: "Preferences are saved on this device and restored the next time the app starts.",
    language_title: "Language",
    language_desc: "Applies immediately without reloading.",
    language_arabic: "العربية",
    language_english: "English",
    theme_title: "Appearance",
    theme_desc: "Choose light, dark, or follow the system setting.",
    theme_light: "Light",
    theme_dark: "Dark",
    theme_system: "System",
    folder_title: "Default output folder",
    folder_desc: "Used as the starting point when choosing where to save files in every tool.",
    folder_clear: "Clear default folder",
    about_title: "About PDF Toolkit",
    version_label: "Version",
    identifier_label: "App identifier",
    copyright_label: "Copyright",
    offline_title: "Works fully offline",
    offline_desc: "This app, built with Freya and Skia, has no network features: it never uploads or shares your files and collects no telemetry or usage data.",
    licenses_title: "Open-source licenses",
    licenses_desc: "PDF Toolkit is released under the MIT License and uses Freya (MIT), rfd (MIT), the Cairo and Noto Sans Math fonts (SIL OFL 1.1), this project's pdf-core (MIT) and pdf-preview (MIT), and the locally bundled PDFium engine (BSD-3-Clause).",
    licenses_button: "Show third-party licenses",
    licenses_hide: "Hide licenses",
    licenses_text: "PDF Toolkit - third-party notices\n\nFreya 0.5.4\nLicense: MIT\nNative Rust GUI framework (Skia renderer).\n\nrfd 0.18\nLicense: MIT\nNative file and folder dialogs for Windows and Linux.\n\nCairo font\nLicense: SIL Open Font License 1.1\nBundled Arabic-friendly typeface.\n\nNoto Sans Math\nLicense: SIL Open Font License 1.1\nBundled math typeface for the offline LaTeX engine.\n\npdf-core\nLicense: MIT (this project)\nPDF inspect, merge, split, compress, images-to-PDF and page operations.\n\npdf-preview\nLicense: MIT (this project)\nOffline page thumbnails rendered from the bundled PDFium library.\n\nPDFium\nLicense: BSD-3-Clause\nCopyright 2014 The PDFium Authors. Bundled locally as pdfium.dll on Windows or libpdfium.so on Linux; used only for rendering page previews, with no network access.",
};

impl SettingsStrings {
    pub fn app_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    pub fn app_identifier(&self) -> &'static str {
        "pdf-toolkit-native"
    }

    pub fn app_copyright(&self) -> &'static str {
        "Copyright © 2026 Ahmed Dourari"
    }
}

pub fn strings(lang: Lang) -> &'static SettingsStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

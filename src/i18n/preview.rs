//! Strings for the Pages thumbnail toolbar, grid, announcements, and the large
//! preview modal, in Arabic and English.

use super::Lang;

pub struct PreviewStrings {
    pub grid_label: &'static str,
    page_label_tpl: &'static str,
    enlarge_tpl: &'static str,
    pub failed_short: &'static str,
    pub unavailable: &'static str,
    announce_selected_tpl: &'static str,
    announce_deselected_tpl: &'static str,
    announce_range_tpl: &'static str,
    announce_count_tpl: &'static str,
    pub announce_cleared: &'static str,
    selected_summary_tpl: &'static str,
    pub rotating_all: &'static str,
    pub select_all: &'static str,
    pub clear_selection: &'static str,
    pub invert_selection: &'static str,
    large_title_tpl: &'static str,
    large_loading_tpl: &'static str,
    pub large_failed: &'static str,
    pub previous_page: &'static str,
    pub next_page: &'static str,
    pub close: &'static str,
    pub zoom: &'static str,
    detail_unavailable: &'static str,
    detail_password: &'static str,
    detail_corrupted: &'static str,
    detail_not_found: &'static str,
    detail_generic: &'static str,
}

static AR: PreviewStrings = PreviewStrings {
    grid_label: "معاينة الصفحات",
    page_label_tpl: "الصفحة {page}",
    enlarge_tpl: "تكبير الصفحة {page}",
    failed_short: "تعذّر العرض",
    unavailable: "معاينات الصفحات غير متاحة الآن. يمكنك كتابة نطاقات الصفحات في الحقل المجاور.",
    announce_selected_tpl: "تم تحديد الصفحة {page}.",
    announce_deselected_tpl: "تم إلغاء تحديد الصفحة {page}.",
    announce_range_tpl: "تم تحديد الصفحات من {from} إلى {to}.",
    announce_count_tpl: "عدد الصفحات المحددة: {count}.",
    announce_cleared: "تم إلغاء تحديد جميع الصفحات.",
    selected_summary_tpl: "المحدد: {count} من {total}",
    rotating_all: "سيتم تدوير كل الصفحات",
    select_all: "تحديد الكل",
    clear_selection: "إلغاء التحديد",
    invert_selection: "عكس التحديد",
    large_title_tpl: "معاينة الصفحة {page} من {total}",
    large_loading_tpl: "جارٍ تحميل الصفحة {page}…",
    large_failed: "تعذّر عرض هذه الصفحة.",
    previous_page: "الصفحة السابقة",
    next_page: "الصفحة التالية",
    close: "إغلاق المعاينة",
    zoom: "تكبير",
    detail_unavailable: "محرّك المعاينة غير متاح.",
    detail_password: "الملف محميّ بكلمة مرور.",
    detail_corrupted: "الملف تالف أو ليس PDF صالحًا.",
    detail_not_found: "الملف غير موجود.",
    detail_generic: "تعذّر عرض هذه الصفحة.",
};

static EN: PreviewStrings = PreviewStrings {
    grid_label: "Page previews",
    page_label_tpl: "Page {page}",
    enlarge_tpl: "Enlarge page {page}",
    failed_short: "Preview failed",
    unavailable:
        "Page previews are unavailable right now. You can type page ranges in the field instead.",
    announce_selected_tpl: "Page {page} selected.",
    announce_deselected_tpl: "Page {page} deselected.",
    announce_range_tpl: "Selected pages {from} to {to}.",
    announce_count_tpl: "Selected pages: {count}.",
    announce_cleared: "All pages deselected.",
    selected_summary_tpl: "Selected: {count} of {total}",
    rotating_all: "All pages will be rotated",
    select_all: "Select all",
    clear_selection: "Clear selection",
    invert_selection: "Invert selection",
    large_title_tpl: "Page {page} of {total}",
    large_loading_tpl: "Loading page {page}.",
    large_failed: "Could not load this page.",
    previous_page: "Previous page",
    next_page: "Next page",
    close: "Close preview",
    zoom: "Zoom",
    detail_unavailable: "The preview engine is unavailable.",
    detail_password: "The file is password-protected.",
    detail_corrupted: "The file is corrupted or not a valid PDF.",
    detail_not_found: "The file was not found.",
    detail_generic: "Could not render this page.",
};

impl PreviewStrings {
    pub fn page_label(&self, page: u32) -> String {
        self.page_label_tpl.replace("{page}", &page.to_string())
    }

    pub fn enlarge(&self, page: u32) -> String {
        self.enlarge_tpl.replace("{page}", &page.to_string())
    }

    pub fn announce_selected(&self, page: u32) -> String {
        self.announce_selected_tpl
            .replace("{page}", &page.to_string())
    }

    pub fn announce_deselected(&self, page: u32) -> String {
        self.announce_deselected_tpl
            .replace("{page}", &page.to_string())
    }

    pub fn announce_range(&self, from: u32, to: u32) -> String {
        self.announce_range_tpl
            .replace("{from}", &from.to_string())
            .replace("{to}", &to.to_string())
    }

    pub fn announce_count(&self, count: usize) -> String {
        self.announce_count_tpl
            .replace("{count}", &count.to_string())
    }

    pub fn selected_summary(&self, count: usize, total: u32) -> String {
        self.selected_summary_tpl
            .replace("{count}", &count.to_string())
            .replace("{total}", &total.to_string())
    }

    pub fn large_title(&self, page: u32, total: u32) -> String {
        self.large_title_tpl
            .replace("{page}", &page.to_string())
            .replace("{total}", &total.to_string())
    }

    pub fn large_loading(&self, page: u32) -> String {
        self.large_loading_tpl.replace("{page}", &page.to_string())
    }

    /// Human-readable detail for a stable preview error code, with a generic
    /// fallback that still names the code like every other error in the UI.
    pub fn failed_detail(&self, code: &str) -> String {
        match code {
            "PREVIEW_UNAVAILABLE" => self.detail_unavailable.to_owned(),
            "PASSWORD_PROTECTED" => self.detail_password.to_owned(),
            "CORRUPTED" => self.detail_corrupted.to_owned(),
            "FILE_NOT_FOUND" | "IO" => self.detail_not_found.to_owned(),
            "PAGE_OUT_OF_BOUNDS" => self.detail_generic.to_owned(),
            other => format!("{} ({other})", self.detail_generic),
        }
    }
}

pub fn strings(lang: Lang) -> &'static PreviewStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

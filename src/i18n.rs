//! Strings for the native desktop app, in Arabic and English.

use crate::model::EntryStatus;
use crate::ranges::{PartRange, RangesError};

pub mod compress;
pub mod images;
pub mod latex;
pub mod pages;
pub mod preview;
pub mod settings;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ar,
    En,
}

impl Lang {
    pub const fn is_rtl(self) -> bool {
        matches!(self, Lang::Ar)
    }

    pub const fn s(self) -> &'static Strings {
        match self {
            Lang::Ar => &AR,
            Lang::En => &EN,
        }
    }

    pub const fn split(self) -> &'static SplitStrings {
        match self {
            Lang::Ar => &SPLIT_AR,
            Lang::En => &SPLIT_EN,
        }
    }

    pub fn compress(self) -> &'static compress::CompressStrings {
        compress::strings(self)
    }

    pub fn images(self) -> &'static images::ImagesStrings {
        images::strings(self)
    }

    pub fn latex(self) -> &'static latex::LatexStrings {
        latex::strings(self)
    }

    pub fn pages(self) -> &'static pages::PagesStrings {
        pages::strings(self)
    }

    pub fn preview(self) -> &'static preview::PreviewStrings {
        preview::strings(self)
    }

    pub fn settings(self) -> &'static settings::SettingsStrings {
        settings::strings(self)
    }

    /// Accessible name for a radio-style card / segment control.
    pub fn option_a11y(self, title: &str, desc: Option<&str>, selected: bool) -> String {
        let base = match desc {
            Some(detail) if !detail.is_empty() => format!("{title}: {detail}"),
            _ => title.to_owned(),
        };
        match (self, selected) {
            (_, false) => base,
            (Lang::Ar, true) => format!("{base} — محدد"),
            (Lang::En, true) => format!("{base} — selected"),
        }
    }

    /// Notice shown when files without the expected extension are dropped on a
    /// single-PDF tool.
    pub fn ignored_notice(self, count: usize) -> String {
        match (self, count) {
            (Lang::Ar, 1) => "تم تجاهل ملف واحد غير PDF.".to_owned(),
            (Lang::Ar, _) => format!("تم تجاهل {count} ملفات غير PDF."),
            (Lang::En, 1) => "Ignored 1 non-PDF file.".to_owned(),
            (Lang::En, _) => format!("Ignored {count} non-PDF files."),
        }
    }

    pub fn status_text(self, status: &EntryStatus) -> &'static str {
        match (self, status) {
            (_, EntryStatus::Ready) => "",
            (Lang::Ar, EntryStatus::Inspecting) => "جارٍ الفحص…",
            (Lang::En, EntryStatus::Inspecting) => "Inspecting…",
            (Lang::Ar, EntryStatus::Protected) => "محمي بكلمة مرور",
            (Lang::En, EntryStatus::Protected) => "Password-protected",
            (Lang::Ar, EntryStatus::Corrupted) => "تالف",
            (Lang::En, EntryStatus::Corrupted) => "Corrupted",
            (Lang::Ar, EntryStatus::NotPdf) => "ليس ملف PDF",
            (Lang::En, EntryStatus::NotPdf) => "Not a PDF",
            (Lang::Ar, EntryStatus::Missing) => "الملف غير موجود",
            (Lang::En, EntryStatus::Missing) => "File not found",
            (Lang::Ar, EntryStatus::Io) => "تعذّرت قراءة الملف",
            (Lang::En, EntryStatus::Io) => "Cannot open file",
        }
    }

    pub fn status_detail(self, status: &EntryStatus, name: &str) -> Option<String> {
        match (self, status) {
            (Lang::Ar, EntryStatus::Protected) => Some(format!("الملف «{name}» محمي بكلمة مرور.")),
            (Lang::En, EntryStatus::Protected) => {
                Some(format!("\"{name}\" is password-protected."))
            }
            (Lang::Ar, EntryStatus::Corrupted) => {
                Some(format!("تعذّر قراءة الملف «{name}» لأنه تالف أو غير مكتمل."))
            }
            (Lang::En, EntryStatus::Corrupted) => Some(format!(
                "\"{name}\" could not be read because it is corrupted or incomplete."
            )),
            (Lang::Ar, EntryStatus::NotPdf) => Some(format!("الملف «{name}» ليس ملف PDF صالحاً.")),
            (Lang::En, EntryStatus::NotPdf) => Some(format!("\"{name}\" is not a valid PDF file.")),
            (Lang::Ar, EntryStatus::Missing) => Some(format!("تعذّر العثور على الملف «{name}».")),
            (Lang::En, EntryStatus::Missing) => {
                Some(format!("Could not find the file \"{name}\"."))
            }
            (Lang::Ar, EntryStatus::Io) => Some("تعذّرت قراءة الملف.".to_owned()),
            (Lang::En, EntryStatus::Io) => Some("Could not read the file.".to_owned()),
            _ => None,
        }
    }

    pub fn files_badge(self, n: usize) -> String {
        match self {
            Lang::Ar => match n {
                1 => "ملف واحد".to_owned(),
                2 => "ملفان".to_owned(),
                3..=10 => format!("{n} ملفات"),
                _ => format!("{n} ملفًا"),
            },
            Lang::En => {
                if n == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{n} files")
                }
            }
        }
    }

    fn pages_word(self, pages: u32) -> &'static str {
        match (self, pages) {
            (Lang::Ar, 1) => "صفحة",
            (Lang::Ar, 2) => "صفحتان",
            (Lang::Ar, 3..=10) => "صفحات",
            (Lang::Ar, _) => "صفحة",
            (Lang::En, 1) => "page",
            (Lang::En, _) => "pages",
        }
    }

    pub fn row_meta(self, pages: u32, size: u64) -> String {
        format!(
            "{pages} {} · {}",
            self.pages_word(pages),
            format_size(size, self)
        )
    }

    pub fn notice_filtered(self, ignored: usize, duplicates: usize) -> String {
        match (self, ignored > 0, duplicates > 0) {
            (Lang::Ar, true, true) => {
                format!("تم تجاهل {ignored} ملف غير PDF و{duplicates} ملف مكرر.")
            }
            (Lang::Ar, true, false) => format!("تم تجاهل {ignored} ملف غير PDF."),
            (Lang::Ar, false, true) => format!("تم تجاهل {duplicates} ملف مكرر."),
            (Lang::En, true, true) => {
                format!("Ignored {ignored} non-PDF files and {duplicates} duplicate files.")
            }
            (Lang::En, true, false) => format!("Ignored {ignored} non-PDF files."),
            (Lang::En, false, true) => format!("Ignored {duplicates} duplicate files."),
            (_, false, false) => String::new(),
        }
    }

    pub fn notice_folder_empty(self) -> &'static str {
        match self {
            Lang::Ar => "لم نعثر على ملفات PDF في المجلد المحدد.",
            Lang::En => "No PDF files were found in the selected folder.",
        }
    }

    pub fn job_progress_label(self, percent: u32) -> String {
        match self {
            Lang::Ar => format!("جارٍ الدمج… {percent}%"),
            Lang::En => format!("Merging… {percent}%"),
        }
    }

    pub fn job_step(self, files_done: usize, total: usize, name: &str) -> String {
        let shown = files_done.saturating_add(1).min(total.max(1));
        // First-strong isolate keeps an Arabic file name readable inside an
        // English sentence (and a Latin name inside an Arabic one).
        let isolated = format!("\u{2068}{name}\u{2069}");
        match self {
            Lang::Ar => format!("الملف {shown} من {total}: {isolated}"),
            Lang::En => format!("File {shown} of {total}: {isolated}"),
        }
    }

    pub fn job_done_desc(self, files: usize, pages: u32, elapsed_ms: u64, output: &str) -> String {
        let secs = elapsed_ms as f64 / 1000.0;
        match self {
            Lang::Ar => {
                format!("تم دمج {files} ملفات ({pages} صفحة) في {output} خلال {secs:.1} ثانية.")
            }
            Lang::En => {
                format!("Merged {files} files ({pages} pages) into {output} in {secs:.1} s.")
            }
        }
    }

    pub fn job_cancelled_desc(
        self,
        files_done: usize,
        files_total: usize,
        pages_done: u32,
        pages_total: u32,
    ) -> String {
        match self {
            Lang::Ar => format!(
                "توقفنا بعد {files_done} من {files_total} ملف ({pages_done} من {pages_total} صفحة). لم يُكتب أي ملف."
            ),
            Lang::En => format!(
                "Stopped after {files_done} of {files_total} files ({pages_done} of {pages_total} pages). No file was written."
            ),
        }
    }

    pub fn merge_failure_detail(
        self,
        code: &str,
        file: Option<&str>,
        folder: Option<&str>,
    ) -> String {
        let name = file.unwrap_or("");
        match code {
            "PASSWORD_PROTECTED" if !name.is_empty() => match self {
                Lang::Ar => format!("الملف «{name}» محمي بكلمة مرور ولا يمكن دمجه."),
                Lang::En => format!("\"{name}\" is password-protected and cannot be merged."),
            },
            "CORRUPTED" if !name.is_empty() => match self {
                Lang::Ar => format!("تعذّر قراءة الملف «{name}» لأنه تالف أو غير مكتمل."),
                Lang::En => {
                    format!("\"{name}\" could not be read because it is corrupted or incomplete.")
                }
            },
            "NOT_A_PDF" if !name.is_empty() => match self {
                Lang::Ar => format!("الملف «{name}» ليس ملف PDF صالحاً."),
                Lang::En => format!("\"{name}\" is not a valid PDF file."),
            },
            "FILE_NOT_FOUND" if !name.is_empty() => match self {
                Lang::Ar => format!("تعذّر العثور على الملف «{name}»."),
                Lang::En => format!("Could not find the file \"{name}\"."),
            },
            "INVALID_INPUT" | "IO" if folder.is_some() => {
                let folder = folder.unwrap_or("");
                match self {
                    Lang::Ar => format!(
                        "تعذّر حفظ ملف الدمج في مجلد الحفظ «{folder}». تأكد من أنه موجود ويمكن الكتابة فيه."
                    ),
                    Lang::En => format!(
                        "Could not save the merged file to the output folder \"{folder}\". Make sure it exists and is writable."
                    ),
                }
            }
            _ => match self {
                Lang::Ar => format!("تعذّر دمج الملفات ({code})."),
                Lang::En => format!("Could not merge the files ({code})."),
            },
        }
    }

    pub fn move_earlier_a11y(self, name: &str) -> String {
        match self {
            Lang::Ar => format!("نقل {name} إلى الأعلى"),
            Lang::En => format!("Move {name} earlier"),
        }
    }

    pub fn move_later_a11y(self, name: &str) -> String {
        match self {
            Lang::Ar => format!("نقل {name} إلى الأسفل"),
            Lang::En => format!("Move {name} later"),
        }
    }

    pub fn remove_a11y(self, name: &str) -> String {
        match self {
            Lang::Ar => format!("إزالة {name}"),
            Lang::En => format!("Remove {name}"),
        }
    }

    pub fn row_a11y(self, index: usize, name: &str) -> String {
        match self {
            Lang::Ar => format!("الملف رقم {}: {name}", index + 1),
            Lang::En => format!("File {}: {name}", index + 1),
        }
    }
}

pub fn format_size(bytes: u64, lang: Lang) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{bytes} {}", lang.s().unit_bytes)
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else if value < GB {
        format!("{:.1} MB", value / MB)
    } else {
        format!("{:.2} GB", value / GB)
    }
}

/// Prefixes visible RTL text with a Right-to-Left Mark so Skia's paragraph
/// engine picks an RTL base direction for mixed Arabic / digits / filenames.
pub fn bidi(text: &str, rtl: bool) -> String {
    if rtl {
        format!("\u{202B}{text}\u{202C}")
    } else {
        text.to_owned()
    }
}

fn has_rtl_strong(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32,
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF)
    })
}

/// Mirrors `dir="auto"`: like `bidi`, but picks the base direction from the
/// text itself. Use for file names so an Arabic name renders the same way in
/// the English UI as it does in Arabic.
pub fn bidi_auto(text: &str) -> String {
    if has_rtl_strong(text) {
        format!("\u{202B}{text}\u{202C}")
    } else {
        text.to_owned()
    }
}

pub struct Strings {
    pub app_name: &'static str,
    pub screen_title: &'static str,
    pub screen_desc: &'static str,
    pub theme_to_dark: &'static str,
    pub theme_to_light: &'static str,
    pub lang_button: &'static str,
    pub list_title: &'static str,
    pub list_hint: &'static str,
    pub add_files: &'static str,
    pub add_folder: &'static str,
    pub clear_all: &'static str,
    pub drop_hint_active: &'static str,
    pub empty_title: &'static str,
    pub empty_desc: &'static str,
    pub empty_cta: &'static str,
    pub empty_drop: &'static str,
    pub footer_shortcuts: &'static str,
    pub inspecting: &'static str,
    pub err_protected: &'static str,
    pub err_corrupted: &'static str,
    pub err_not_pdf: &'static str,
    pub err_missing: &'static str,
    pub err_io: &'static str,
    pub unit_bytes: &'static str,
    pub summary_title: &'static str,
    pub summary_files: &'static str,
    pub summary_pages: &'static str,
    pub summary_size: &'static str,
    pub summary_blocked: &'static str,
    pub output_label: &'static str,
    pub output_file: &'static str,
    pub output_hint: &'static str,
    pub output_folder_label: &'static str,
    pub output_not_set: &'static str,
    pub choose_folder: &'static str,
    pub change_folder: &'static str,
    pub output_missing: &'static str,
    pub info_note: &'static str,
    pub merge_button: &'static str,
    pub cancel_button: &'static str,
    pub hint_need_two: &'static str,
    pub hint_blocked: &'static str,
    pub hint_inspecting: &'static str,
    pub hint_ready: &'static str,
    pub job_done_title: &'static str,
    pub job_cancelled_title: &'static str,
    pub failed_title: &'static str,
    pub dialog_files_title: &'static str,
    pub dialog_folder_title: &'static str,
    pub dialog_output_folder_title: &'static str,
    pub pdf_filter: &'static str,
}

static AR: Strings = Strings {
    app_name: "أداة PDF",
    screen_title: "دمج ملفات PDF",
    screen_desc: "اجمع عدة ملفات PDF في مستند واحد، مع إعادة الترتيب والتحقق من الملفات.",
    theme_to_dark: "داكن",
    theme_to_light: "فاتح",
    lang_button: "EN",
    list_title: "الملفات المطلوب دمجها",
    list_hint: "Alt+↑/↓ لنقل الملف المحدد",
    add_files: "إضافة ملفات",
    add_folder: "إضافة مجلد",
    clear_all: "مسح الكل",
    drop_hint_active: "أفلت الآن لإضافة ملفات PDF",
    empty_title: "لا توجد ملفات بعد",
    empty_desc: "أضف ملفَّي PDF على الأقل للبدء. اختر ملفات من جهازك أو أفلتها هنا.",
    empty_cta: "إضافة ملفات PDF",
    empty_drop: "يمكنك أيضًا سحب الملفات وإفلاتها داخل النافذة",
    footer_shortcuts: "Tab للتنقل • Alt+↑/↓ لنقل الملف • Esc للإلغاء • Ctrl+O للإضافة",
    inspecting: "جارٍ فحص الملف…",
    err_protected: "محمي بكلمة مرور — لا يمكن دمجه",
    err_corrupted: "ملف PDF تالف — لا يمكن دمجه",
    err_not_pdf: "ليس ملف PDF صالحًا",
    err_missing: "الملف غير موجود",
    err_io: "تعذّرت قراءة الملف",
    unit_bytes: "بايت",
    summary_title: "ملخص الدمج",
    summary_files: "عدد الملفات",
    summary_pages: "مجموع الصفحات",
    summary_size: "الحجم الإجمالي",
    summary_blocked: "ملفات عليها مشاكل",
    output_label: "ملف الناتج",
    output_file: "merged.pdf",
    output_hint: "تُحفظ النتيجة باسم merged.pdf، أو merged_1.pdf إن كان الاسم مستخدمًا.",
    output_folder_label: "مجلد الحفظ",
    output_not_set: "لم يُحدد بعد",
    choose_folder: "اختيار مجلد",
    change_folder: "تغيير",
    output_missing: "اختر مجلد الحفظ أولاً.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز، وتُكتب النتيجة في مجلد الحفظ.",
    merge_button: "دمج الملفات",
    cancel_button: "إلغاء الدمج",
    hint_need_two: "أضف ملفَّي PDF على الأقل.",
    hint_blocked: "أزل الملفات المعلّمة بالأحمر للمتابعة.",
    hint_inspecting: "انتظر انتهاء فحص الملفات.",
    hint_ready: "جاهز للدمج.",
    job_done_title: "تم الدمج بنجاح",
    job_cancelled_title: "تم إلغاء الدمج",
    failed_title: "تعذّر الدمج",
    dialog_files_title: "اختر ملفات PDF",
    dialog_folder_title: "اختر مجلدًا يحتوي على ملفات PDF",
    dialog_output_folder_title: "اختيار مجلد الحفظ",
    pdf_filter: "ملفات PDF",
};

static EN: Strings = Strings {
    app_name: "PDF Toolkit",
    screen_title: "Merge PDF files",
    screen_desc: "Combine several PDF files into one document, with reordering and validation.",
    theme_to_dark: "Dark",
    theme_to_light: "Light",
    lang_button: "ع",
    list_title: "Files to merge",
    list_hint: "Alt+↑/↓ moves the selected file",
    add_files: "Add files",
    add_folder: "Add folder",
    clear_all: "Clear all",
    drop_hint_active: "Drop now to add PDF files",
    empty_title: "No files yet",
    empty_desc: "Add at least two PDF files to begin. Pick them from your PC or drop them here.",
    empty_cta: "Add PDF files",
    empty_drop: "You can also drag and drop files anywhere in the window",
    footer_shortcuts: "Tab to navigate • Alt+↑/↓ to move the file • Esc to cancel • Ctrl+O to add",
    inspecting: "Inspecting…",
    err_protected: "Password-protected — cannot merge",
    err_corrupted: "Corrupted PDF — cannot merge",
    err_not_pdf: "Not a valid PDF file",
    err_missing: "File not found",
    err_io: "Could not read the file",
    unit_bytes: "B",
    summary_title: "Merge summary",
    summary_files: "Files",
    summary_pages: "Total pages",
    summary_size: "Total size",
    summary_blocked: "Flagged files",
    output_label: "Output file",
    output_file: "merged.pdf",
    output_hint: "The result is saved as merged.pdf, or merged_1.pdf if that name is taken.",
    output_folder_label: "Output folder",
    output_not_set: "Not set yet",
    choose_folder: "Choose folder",
    change_folder: "Change",
    output_missing: "Choose where to save first.",
    info_note: "Preferences are saved on this device; the result is written to the output folder.",
    merge_button: "Merge files",
    cancel_button: "Cancel merge",
    hint_need_two: "Add at least two PDF files.",
    hint_blocked: "Remove the flagged files to continue.",
    hint_inspecting: "Wait for file inspection to finish.",
    hint_ready: "Ready to merge.",
    job_done_title: "Merged successfully",
    job_cancelled_title: "Merge cancelled",
    failed_title: "Merge failed",
    dialog_files_title: "Choose PDF files",
    dialog_folder_title: "Choose a folder containing PDFs",
    dialog_output_folder_title: "Choose output folder",
    pdf_filter: "PDF files",
};

// ---------------------------------------------------------------------------
// Split screen strings (kept separate so the Merge screen is untouched)
// ---------------------------------------------------------------------------

pub struct SplitStrings {
    lang: Lang,
    pub nav_merge: &'static str,
    pub nav_split: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub info_note: &'static str,
    pub file_title: &'static str,
    pub drop_title: &'static str,
    pub empty_title: &'static str,
    pub empty_desc: &'static str,
    pub drop_now: &'static str,
    pub change: &'static str,
    pub remove: &'static str,
    pub inspecting: &'static str,
    pub status_protected: &'static str,
    pub status_corrupted: &'static str,
    pub status_not_pdf: &'static str,
    pub status_missing: &'static str,
    pub status_io: &'static str,
    pub blocked: &'static str,
    pub mode_title: &'static str,
    pub mode_ranges: &'static str,
    pub mode_ranges_desc: &'static str,
    pub mode_every_n: &'static str,
    pub mode_every_n_desc: &'static str,
    pub mode_each_page: &'static str,
    pub mode_each_page_desc: &'static str,
    pub ranges_label: &'static str,
    pub ranges_placeholder: &'static str,
    pub ranges_hint: &'static str,
    pub every_n_label: &'static str,
    pub every_n_placeholder: &'static str,
    pub output_hint: &'static str,
    pub preview_title: &'static str,
    pub preview_hint: &'static str,
    pub preview_invalid: &'static str,
    pub side_title: &'static str,
    pub side_pages: &'static str,
    pub side_parts: &'static str,
    pub output_folder: &'static str,
    pub not_set: &'static str,
    pub choose_folder: &'static str,
    pub output_missing: &'static str,
    pub button: &'static str,
    pub cancel_button: &'static str,
    pub hint_ready: &'static str,
    pub success_title: &'static str,
    pub outputs_label: &'static str,
    pub cancelled_title: &'static str,
    pub failed_title: &'static str,
    val_range_invalid: &'static str,
    val_range_order: &'static str,
    val_range_zero: &'static str,
    val_page_out_of_bounds: &'static str,
    val_every_n_invalid: &'static str,
    val_required_pages: &'static str,
    pub dialog_pick_title: &'static str,
    pub dialog_folder_title: &'static str,
    pub pdf_filter: &'static str,
}

static SPLIT_AR: SplitStrings = SplitStrings {
    lang: Lang::Ar,
    nav_merge: "دمج",
    nav_split: "تقسيم",
    title: "تقسيم ملف PDF",
    desc: "قسّم مستنداً إلى عدة ملفات حسب النطاقات أو عدد الصفحات أو صفحة لكل ملف.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز، وتُكتب النتيجة في مجلد الحفظ.",
    file_title: "الملف المطلوب تقسيمه",
    drop_title: "اختيار ملف PDF",
    empty_title: "لم يتم اختيار ملف",
    empty_desc: "أضف ملف PDF لتقسيمه.",
    drop_now: "أفلت الآن لاختيار ملف PDF",
    change: "تغيير",
    remove: "إزالة",
    inspecting: "جارٍ الفحص…",
    status_protected: "محمي بكلمة مرور",
    status_corrupted: "تالف",
    status_not_pdf: "ليس ملف PDF",
    status_missing: "الملف غير موجود",
    status_io: "تعذّرت قراءة الملف",
    blocked: "أزل الملف المميز بعلامة تحذير للمتابعة.",
    mode_title: "طريقة التقسيم",
    mode_ranges: "حسب النطاقات",
    mode_ranges_desc: "كل مجموعة مفصولة بفاصلة تنتج ملفاً مستقلاً.",
    mode_every_n: "كل N صفحات",
    mode_every_n_desc: "قسّم المستند إلى ملفات متتالية بالعدد المحدد.",
    mode_each_page: "صفحة لكل ملف",
    mode_each_page_desc: "كل صفحة تصبح ملف PDF مستقلاً.",
    ranges_label: "نطاقات الصفحات",
    ranges_placeholder: "1-3, 5, 7-9",
    ranges_hint: "مثال: 1-3,5 ينتج ملفين.",
    every_n_label: "عدد الصفحات في كل ملف",
    every_n_placeholder: "1",
    output_hint: "تُحفظ الأجزاء في مجلد الحفظ بأسماء فريدة، ولا تُستبدل أي ملفات موجودة.",
    preview_title: "معاينة الأجزاء",
    preview_hint: "قائمة الأجزاء التي ستنتج عن النطاقات المكتوبة.",
    preview_invalid: "اكتب نطاقات صحيحة لعرض الأجزاء.",
    side_title: "ملخص التقسيم",
    side_pages: "صفحات الملف",
    side_parts: "عدد الأجزاء",
    output_folder: "مجلد الحفظ",
    not_set: "لم يُحدد بعد",
    choose_folder: "اختيار مجلد",
    output_missing: "اختر مكان الحفظ أولاً.",
    button: "تقسيم الملف",
    cancel_button: "إلغاء التقسيم",
    hint_ready: "جاهز للتقسيم.",
    success_title: "تم التقسيم بنجاح",
    outputs_label: "الملفات الناتجة",
    cancelled_title: "تم إلغاء التقسيم",
    failed_title: "تعذّر التقسيم",
    val_range_invalid: "نطاق غير صالح. استخدم أرقاماً مثل 1-3,5.",
    val_range_order: "بداية النطاق يجب ألا تتجاوز نهايته.",
    val_range_zero: "أرقام الصفحات تبدأ من 1.",
    val_page_out_of_bounds: "الصفحة {page} تتجاوز عدد الصفحات ({page_count}).",
    val_every_n_invalid: "أدخل عدداً صحيحاً أكبر من 0.",
    val_required_pages: "حدّد صفحة واحدة على الأقل.",
    dialog_pick_title: "اختيار ملف PDF",
    dialog_folder_title: "اختيار مجلد الحفظ",
    pdf_filter: "ملفات PDF",
};

static SPLIT_EN: SplitStrings = SplitStrings {
    lang: Lang::En,
    nav_merge: "Merge",
    nav_split: "Split",
    title: "Split PDF",
    desc: "Split a document into several files by ranges, pages per file, or one page per file.",
    info_note: "Preferences are saved on this device; the result is written to the output folder.",
    file_title: "File to split",
    drop_title: "Choose a PDF file",
    empty_title: "No file selected",
    empty_desc: "Add a PDF file to split it.",
    drop_now: "Drop now to choose a PDF file",
    change: "Change",
    remove: "Remove",
    inspecting: "Inspecting…",
    status_protected: "Password-protected",
    status_corrupted: "Corrupted",
    status_not_pdf: "Not a PDF",
    status_missing: "File not found",
    status_io: "Cannot open file",
    blocked: "Remove the flagged file to continue.",
    mode_title: "Split method",
    mode_ranges: "By ranges",
    mode_ranges_desc: "Each comma-separated group becomes its own file.",
    mode_every_n: "Every N pages",
    mode_every_n_desc: "Split into consecutive files of the chosen size.",
    mode_each_page: "One file per page",
    mode_each_page_desc: "Each page becomes its own PDF file.",
    ranges_label: "Page ranges",
    ranges_placeholder: "1-3, 5, 7-9",
    ranges_hint: "Example: 1-3,5 produces two files.",
    every_n_label: "Pages per file",
    every_n_placeholder: "1",
    output_hint:
        "Parts are saved in the output folder with unique names; existing files are never replaced.",
    preview_title: "Parts preview",
    preview_hint: "Lists the parts the entered ranges will produce.",
    preview_invalid: "Enter valid ranges to preview the parts.",
    side_title: "Split summary",
    side_pages: "Document pages",
    side_parts: "Parts",
    output_folder: "Output folder",
    not_set: "Not set yet",
    choose_folder: "Choose folder",
    output_missing: "Choose where to save first.",
    button: "Split PDF",
    cancel_button: "Cancel split",
    hint_ready: "Ready to split.",
    success_title: "Split successfully",
    outputs_label: "Output files",
    cancelled_title: "Split cancelled",
    failed_title: "Split failed",
    val_range_invalid: "Invalid range. Use numbers like 1-3,5.",
    val_range_order: "A range's start must not exceed its end.",
    val_range_zero: "Page numbers start from 1.",
    val_page_out_of_bounds: "Page {page} is beyond the page count ({page_count}).",
    val_every_n_invalid: "Enter a whole number greater than 0.",
    val_required_pages: "Select at least one page.",
    dialog_pick_title: "Choose a PDF file",
    dialog_folder_title: "Choose output folder",
    pdf_filter: "PDF files",
};

impl SplitStrings {
    pub fn range_error(&self, err: RangesError) -> String {
        match err {
            RangesError::Required => self.val_required_pages.to_owned(),
            RangesError::Parse(err) => self.syntax_error(err),
        }
    }

    pub fn syntax_error(&self, err: crate::ranges::RangeError) -> String {
        use crate::ranges::RangeError;
        match err {
            RangeError::Invalid => self.val_range_invalid.to_owned(),
            RangeError::Order => self.val_range_order.to_owned(),
            RangeError::Zero => self.val_range_zero.to_owned(),
            RangeError::OutOfBounds { page, page_count } => self
                .val_page_out_of_bounds
                .replace("{page}", &page.to_string())
                .replace("{page_count}", &page_count.to_string()),
        }
    }

    pub fn every_n_error(&self) -> String {
        self.val_every_n_invalid.to_owned()
    }

    pub fn estimate(&self, parts: u64) -> String {
        match self.lang {
            Lang::Ar => format!("سيُنشئ هذا {parts} ملف."),
            Lang::En => format!("This will create {parts} files."),
        }
    }

    pub fn preview_parts(&self, count: u64) -> String {
        match self.lang {
            Lang::Ar => format!("عدد الأجزاء: {count}"),
            Lang::En => format!("Parts: {count}"),
        }
    }

    pub fn part_title(&self, index: u64) -> String {
        match self.lang {
            Lang::Ar => format!("الجزء {index}"),
            Lang::En => format!("Part {index}"),
        }
    }

    pub fn pages_range(&self, range: PartRange) -> String {
        match (self.lang, range.start == range.end) {
            (Lang::Ar, true) => format!("الصفحة {}", range.start),
            (Lang::Ar, false) => format!("الصفحات {}–{}", range.start, range.end),
            (Lang::En, true) => format!("Page {}", range.start),
            (Lang::En, false) => format!("Pages {}–{}", range.start, range.end),
        }
    }

    pub fn more_parts(&self, count: u64) -> String {
        match self.lang {
            Lang::Ar => match count {
                1 => "وجزء آخر".to_owned(),
                2 => "وجزآن آخران".to_owned(),
                3..=10 => format!("و{count} أجزاء أخرى"),
                _ => format!("و{count} جزءًا آخر"),
            },
            Lang::En => {
                if count == 1 {
                    "and 1 more part".to_owned()
                } else {
                    format!("and {count} more parts")
                }
            }
        }
    }

    pub fn unsupported(&self, count: usize) -> String {
        match self.lang {
            Lang::Ar => format!("تم تجاهل {count} ملف غير مدعوم."),
            Lang::En => format!("Ignored {count} unsupported file(s)."),
        }
    }

    pub fn job_progress(&self, percent: u32) -> String {
        match self.lang {
            Lang::Ar => format!("جارٍ التقسيم… {percent}%"),
            Lang::En => format!("Splitting… {percent}%"),
        }
    }

    pub fn job_step(&self, part: u64, total: u64, range: PartRange) -> String {
        let pages = self.pages_range(range);
        match self.lang {
            Lang::Ar => format!("الجزء {part} من {total}: {pages}"),
            Lang::En => format!("Part {part} of {total}: {pages}"),
        }
    }

    pub fn success_message(&self, count: u64) -> String {
        match self.lang {
            Lang::Ar => format!("تم إنشاء {count} ملفاً في مجلد الحفظ."),
            Lang::En => format!("Created {count} files in the output folder."),
        }
    }

    pub fn more_outputs(&self, count: u64) -> String {
        match self.lang {
            Lang::Ar => format!("و{count} ملفات أخرى"),
            Lang::En => format!("and {count} more files"),
        }
    }

    pub fn cancelled_desc(
        &self,
        parts_done: u64,
        parts_total: u64,
        pages_done: u64,
        pages_total: u64,
    ) -> String {
        match self.lang {
            Lang::Ar => format!(
                "توقفنا بعد {parts_done} من {parts_total} جزء ({pages_done} من {pages_total} صفحة). لم يُكتب أي ملف."
            ),
            Lang::En => format!(
                "Stopped after {parts_done} of {parts_total} parts ({pages_done} of {pages_total} pages). No file was written."
            ),
        }
    }

    pub fn protected_detail(&self, file: &str) -> String {
        match self.lang {
            Lang::Ar => format!("الملف «{file}» محمي بكلمة مرور ولا يمكن معالجته."),
            Lang::En => format!("\"{file}\" is password-protected and cannot be processed."),
        }
    }

    pub fn corrupted_detail(&self, file: &str) -> String {
        match self.lang {
            Lang::Ar => format!("تعذّر قراءة الملف «{file}» لأنه تالف أو غير مكتمل."),
            Lang::En => {
                format!("\"{file}\" could not be read because it is corrupted or incomplete.")
            }
        }
    }

    pub fn not_pdf_detail(&self, file: &str) -> String {
        match self.lang {
            Lang::Ar => format!("الملف «{file}» ليس ملف PDF صالحاً."),
            Lang::En => format!("\"{file}\" is not a valid PDF file."),
        }
    }

    pub fn missing_detail(&self, file: &str) -> String {
        match self.lang {
            Lang::Ar => format!("تعذّر العثور على الملف «{file}»."),
            Lang::En => format!("Could not find the file \"{file}\"."),
        }
    }

    pub fn invalid_ranges_detail(&self, file: &str) -> String {
        match self.lang {
            Lang::Ar => format!("نطاق الصفحات المحدد غير صالح للملف «{file}»."),
            Lang::En => format!("The selected page ranges are not valid for \"{file}\"."),
        }
    }

    pub fn output_folder_detail(&self, folder: &str) -> String {
        match self.lang {
            Lang::Ar => format!(
                "تعذّر حفظ الملفات في مجلد الحفظ «{folder}». تأكد من أنه موجود ويمكن الكتابة فيه."
            ),
            Lang::En => format!(
                "Could not save the files to the output folder \"{folder}\". Make sure it exists and is writable."
            ),
        }
    }

    pub fn other_failure(&self, code: &str) -> String {
        match self.lang {
            Lang::Ar => format!("تعذّر تقسيم الملف ({code})."),
            Lang::En => format!("Could not split the file ({code})."),
        }
    }

    pub fn mode_a11y(&self, title: &str, desc: &str, selected: bool) -> String {
        match (self.lang, selected) {
            (Lang::Ar, true) => format!("{title}: {desc} — محدد"),
            (Lang::Ar, false) => format!("{title}: {desc}"),
            (Lang::En, true) => format!("{title}: {desc} — selected"),
            (Lang::En, false) => format!("{title}: {desc}"),
        }
    }
}

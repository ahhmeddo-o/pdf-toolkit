//! Strings for the Pages screen (extract / rotate / delete), in Arabic and English.

use super::Lang;
use crate::pages::PagesMode;
use crate::ranges::RangeError;

pub struct PagesStrings {
    lang: Lang,
    pub nav: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub info_note: &'static str,
    pub drop_title: &'static str,
    pub file_title: &'static str,
    pub empty_title: &'static str,
    pub empty_desc: &'static str,
    pub blocked: &'static str,
    pub change: &'static str,
    pub remove: &'static str,
    pub inspecting: &'static str,
    pub mode_title: &'static str,
    pub mode_extract: &'static str,
    pub mode_extract_desc: &'static str,
    pub mode_rotate: &'static str,
    pub mode_rotate_desc: &'static str,
    pub mode_delete: &'static str,
    pub mode_delete_desc: &'static str,
    pub ranges_label_extract: &'static str,
    pub ranges_label_delete: &'static str,
    pub ranges_label_rotate: &'static str,
    pub ranges_placeholder: &'static str,
    pub ranges_placeholder_rotate: &'static str,
    pub ranges_hint_extract: &'static str,
    pub ranges_hint_delete: &'static str,
    pub ranges_hint_rotate: &'static str,
    pub degrees_title: &'static str,
    pub deg90: &'static str,
    pub deg180: &'static str,
    pub deg270: &'static str,
    pub thumbs_title: &'static str,
    pub thumbs_empty: &'static str,
    pub default_suffix_extract: &'static str,
    pub default_suffix_rotate: &'static str,
    pub default_suffix_delete: &'static str,
    pub output_hint: &'static str,
    pub button_extract: &'static str,
    pub button_rotate: &'static str,
    pub button_delete: &'static str,
    pub success_extract: &'static str,
    pub success_rotate: &'static str,
    pub success_delete: &'static str,
    pub success_message: &'static str,
    pub side_title: &'static str,
    pub side_pages: &'static str,
    pub side_selected: &'static str,
    pub side_output: &'static str,
    pub all_pages: &'static str,
    pub hint_ready: &'static str,
    pub cancel_button: &'static str,
    pub cancelled_title: &'static str,
    pub failed_title: &'static str,
    pub dialog_pick_title: &'static str,
    pub pdf_filter: &'static str,
    pub val_range_invalid: &'static str,
    pub val_range_order: &'static str,
    pub val_range_zero: &'static str,
    pub val_page_out_of_bounds: &'static str,
    pub val_required_pages: &'static str,
    pub val_empty_result: &'static str,
}

static AR: PagesStrings = PagesStrings {
    lang: Lang::Ar,
    nav: "الصفحات",
    title: "إدارة الصفحات",
    desc: "استخرج صفحات محددة أو أدرها أو احذفها في نسخة جديدة من الملف.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز، وتُكتب النتيجة في مجلد الحفظ.",
    drop_title: "اختيار ملف PDF",
    file_title: "الملف",
    empty_title: "لم يتم اختيار ملف",
    empty_desc: "أضف ملف PDF للبدء.",
    blocked: "أزل الملف المميز بعلامة تحذير للمتابعة.",
    change: "تغيير",
    remove: "إزالة",
    inspecting: "جارٍ الفحص…",
    mode_title: "الإجراء",
    mode_extract: "استخراج",
    mode_extract_desc: "احتفظ بالصفحات المحددة فقط في ملف جديد.",
    mode_rotate: "تدوير",
    mode_rotate_desc: "أدر الصفحات المحددة أو كل الصفحات.",
    mode_delete: "حذف",
    mode_delete_desc: "أزل الصفحات المحددة من نسخة جديدة.",
    ranges_label_extract: "الصفحات المطلوب استخراجها",
    ranges_label_delete: "الصفحات المطلوب حذفها",
    ranges_label_rotate: "الصفحات المطلوب تدويرها",
    ranges_placeholder: "مثال: 1-3,5",
    ranges_placeholder_rotate: "اتركه فارغاً لتدوير كل الصفحات",
    ranges_hint_extract: "اكتب أرقام الصفحات أو نطاقاتها مفصولة بفواصل.",
    ranges_hint_delete: "اكتب أرقام الصفحات أو نطاقاتها مفصولة بفواصل.",
    ranges_hint_rotate: "اترك الحقل فارغاً لتدوير كل الصفحات.",
    degrees_title: "زاوية التدوير",
    deg90: "90° مع عقارب الساعة",
    deg180: "180°",
    deg270: "270° مع عقارب الساعة",
    thumbs_title: "معاينة الصفحات",
    thumbs_empty: "اختر ملف PDF صالحاً لعرض مصغّرات الصفحات.",
    default_suffix_extract: "مستخرج",
    default_suffix_rotate: "مدور",
    default_suffix_delete: "محذوف",
    output_hint: "يُقترح اسم الملف في مجلد الحفظ، ولا يُستبدل أي ملف موجود.",
    button_extract: "استخراج الصفحات",
    button_rotate: "تدوير الصفحات",
    button_delete: "حذف الصفحات",
    success_extract: "تم استخراج الصفحات",
    success_rotate: "تم تدوير الصفحات",
    success_delete: "تم حذف الصفحات",
    success_message: "تم حفظ الملف الجديد.",
    side_title: "ملخص الصفحات",
    side_pages: "صفحات الملف",
    side_selected: "الصفحات المحددة",
    side_output: "ملف الناتج",
    all_pages: "كل الصفحات",
    hint_ready: "جاهز للتنفيذ.",
    cancel_button: "إلغاء العملية",
    cancelled_title: "تم إلغاء العملية",
    failed_title: "تعذّر تعديل الصفحات",
    dialog_pick_title: "اختيار ملف PDF",
    pdf_filter: "ملفات PDF",
    val_range_invalid: "نطاق غير صالح. استخدم أرقاماً مثل 1-3,5.",
    val_range_order: "بداية النطاق يجب ألا تتجاوز نهايته.",
    val_range_zero: "أرقام الصفحات تبدأ من 1.",
    val_page_out_of_bounds: "الصفحة {page} تتجاوز عدد الصفحات ({page_count}).",
    val_required_pages: "حدّد صفحة واحدة على الأقل.",
    val_empty_result: "لا يمكن حذف جميع الصفحات؛ يجب أن تبقى صفحة واحدة على الأقل.",
};

static EN: PagesStrings = PagesStrings {
    lang: Lang::En,
    nav: "Pages",
    title: "Pages",
    desc: "Extract, rotate, or delete selected pages in a new copy of the file.",
    info_note: "Preferences are saved on this device; the result is written to the output folder.",
    drop_title: "Choose a PDF file",
    file_title: "File",
    empty_title: "No file selected",
    empty_desc: "Add a PDF file to get started.",
    blocked: "Remove the flagged file to continue.",
    change: "Change",
    remove: "Remove",
    inspecting: "Inspecting…",
    mode_title: "Action",
    mode_extract: "Extract",
    mode_extract_desc: "Keep only the selected pages in a new file.",
    mode_rotate: "Rotate",
    mode_rotate_desc: "Rotate the selected pages, or all pages.",
    mode_delete: "Delete",
    mode_delete_desc: "Remove the selected pages in a new copy.",
    ranges_label_extract: "Pages to extract",
    ranges_label_delete: "Pages to delete",
    ranges_label_rotate: "Pages to rotate",
    ranges_placeholder: "e.g. 1-3,5",
    ranges_placeholder_rotate: "Leave empty to rotate all pages",
    ranges_hint_extract: "Enter page numbers or ranges separated by commas.",
    ranges_hint_delete: "Enter page numbers or ranges separated by commas.",
    ranges_hint_rotate: "Leave this field empty to rotate every page.",
    degrees_title: "Rotation angle",
    deg90: "90° clockwise",
    deg180: "180°",
    deg270: "270° clockwise",
    thumbs_title: "Page previews",
    thumbs_empty: "Choose a valid PDF to see page thumbnails.",
    default_suffix_extract: "extracted",
    default_suffix_rotate: "rotated",
    default_suffix_delete: "deleted",
    output_hint:
        "A file name is suggested in the output folder, and existing files are never replaced.",
    button_extract: "Extract pages",
    button_rotate: "Rotate pages",
    button_delete: "Delete pages",
    success_extract: "Pages extracted",
    success_rotate: "Pages rotated",
    success_delete: "Pages deleted",
    success_message: "The new file has been saved.",
    side_title: "Pages summary",
    side_pages: "Document pages",
    side_selected: "Selected pages",
    side_output: "Output file",
    all_pages: "All pages",
    hint_ready: "Ready to run.",
    cancel_button: "Cancel operation",
    cancelled_title: "Operation cancelled",
    failed_title: "Page edit failed",
    dialog_pick_title: "Choose a PDF file",
    pdf_filter: "PDF files",
    val_range_invalid: "Invalid range. Use numbers like 1-3,5.",
    val_range_order: "A range's start must not exceed its end.",
    val_range_zero: "Page numbers start from 1.",
    val_page_out_of_bounds: "Page {page} is beyond the page count ({page_count}).",
    val_required_pages: "Select at least one page.",
    val_empty_result: "All pages cannot be deleted; the document must keep at least one page.",
};

impl PagesStrings {
    pub fn mode_title(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.mode_extract,
            PagesMode::Rotate => self.mode_rotate,
            PagesMode::Delete => self.mode_delete,
        }
    }

    pub fn mode_desc(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.mode_extract_desc,
            PagesMode::Rotate => self.mode_rotate_desc,
            PagesMode::Delete => self.mode_delete_desc,
        }
    }

    pub fn mode_button(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.button_extract,
            PagesMode::Rotate => self.button_rotate,
            PagesMode::Delete => self.button_delete,
        }
    }

    pub fn mode_success(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.success_extract,
            PagesMode::Rotate => self.success_rotate,
            PagesMode::Delete => self.success_delete,
        }
    }

    pub fn mode_suffix(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.default_suffix_extract,
            PagesMode::Rotate => self.default_suffix_rotate,
            PagesMode::Delete => self.default_suffix_delete,
        }
    }

    pub fn field_label(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.ranges_label_extract,
            PagesMode::Rotate => self.ranges_label_rotate,
            PagesMode::Delete => self.ranges_label_delete,
        }
    }

    pub fn field_hint(&self, mode: PagesMode) -> &'static str {
        match mode {
            PagesMode::Extract => self.ranges_hint_extract,
            PagesMode::Rotate => self.ranges_hint_rotate,
            PagesMode::Delete => self.ranges_hint_delete,
        }
    }

    pub fn syntax_error(&self, err: RangeError) -> String {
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

    pub fn job_progress(&self, percent: u32) -> String {
        match self.lang {
            Lang::Ar => format!("جارٍ تعديل الصفحات… {percent}%"),
            Lang::En => format!("Editing pages… {percent}%"),
        }
    }

    pub fn job_step(&self, done: u32, total: u32) -> String {
        match self.lang {
            Lang::Ar => format!("معالجة الصفحات: {done} من {total}"),
            Lang::En => format!("Processing pages: {done} of {total}"),
        }
    }

    pub fn cancelled_desc(&self) -> String {
        match self.lang {
            Lang::Ar => "أُلغيت العملية ولم يُكتب أي ملف.".to_owned(),
            Lang::En => "The operation was cancelled and no file was written.".to_owned(),
        }
    }

    pub fn selected_summary(&self, selected: usize) -> String {
        match self.lang {
            Lang::Ar => format!("{selected} صفحة"),
            Lang::En => {
                if selected == 1 {
                    "1 page".to_owned()
                } else {
                    format!("{selected} pages")
                }
            }
        }
    }

    pub fn failure_detail(&self, code: &str, file: &str, folder: &str) -> String {
        match code {
            "PASSWORD_PROTECTED" => match self.lang {
                Lang::Ar => format!("الملف «{file}» محمي بكلمة مرور ولا يمكن معالجته."),
                Lang::En => format!("\"{file}\" is password-protected and cannot be processed."),
            },
            "CORRUPTED" => match self.lang {
                Lang::Ar => format!("تعذّر قراءة الملف «{file}» لأنه تالف أو غير مكتمل."),
                Lang::En => {
                    format!("\"{file}\" could not be read because it is corrupted or incomplete.")
                }
            },
            "NOT_A_PDF" => match self.lang {
                Lang::Ar => format!("الملف «{file}» ليس ملف PDF صالحاً."),
                Lang::En => format!("\"{file}\" is not a valid PDF file."),
            },
            "FILE_NOT_FOUND" => match self.lang {
                Lang::Ar => format!("تعذّر العثور على الملف «{file}»."),
                Lang::En => format!("Could not find the file \"{file}\"."),
            },
            "INVALID_RANGE" | "PAGE_OUT_OF_BOUNDS" => match self.lang {
                Lang::Ar => format!("نطاق الصفحات المحدد غير صالح للملف «{file}»."),
                Lang::En => format!("The selected page ranges are not valid for \"{file}\"."),
            },
            "EMPTY_RESULT" => self.val_empty_result.to_owned(),
            "INVALID_ROTATION" => match self.lang {
                Lang::Ar => "زاوية التدوير غير مدعومة. استخدم 90 أو 180 أو 270.".to_owned(),
                Lang::En => "The rotation angle is not supported. Use 90, 180, or 270.".to_owned(),
            },
            "INVALID_INPUT" | "IO" => match self.lang {
                Lang::Ar => format!(
                    "تعذّر حفظ الملف في مجلد الحفظ «{folder}». تأكد من أنه موجود ويمكن الكتابة فيه."
                ),
                Lang::En => format!(
                    "Could not save the file to the output folder \"{folder}\". Make sure it exists and is writable."
                ),
            },
            _ => match self.lang {
                Lang::Ar => format!("تعذّر تعديل الملف ({code})."),
                Lang::En => format!("Could not edit the file ({code})."),
            },
        }
    }
}

pub fn strings(lang: Lang) -> &'static PagesStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

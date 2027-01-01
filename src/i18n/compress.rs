//! Strings for the Compress screen, in Arabic and English.

use super::Lang;

pub struct CompressStrings {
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
    pub level_title: &'static str,
    pub level_light: &'static str,
    pub level_light_desc: &'static str,
    pub level_medium: &'static str,
    pub level_medium_desc: &'static str,
    pub level_strong: &'static str,
    pub level_strong_desc: &'static str,
    pub default_suffix: &'static str,
    pub output_hint: &'static str,
    pub button: &'static str,
    pub success_title: &'static str,
    pub success_message: &'static str,
    pub kept_title: &'static str,
    pub kept_message: &'static str,
    pub before: &'static str,
    pub after: &'static str,
    pub saved: &'static str,
    pub images_processed: &'static str,
    pub images_skipped: &'static str,
    pub notes_title: &'static str,
    pub side_title: &'static str,
    pub side_file: &'static str,
    pub side_level: &'static str,
    pub side_size: &'static str,
    pub side_output: &'static str,
    pub hint_ready: &'static str,
    pub cancel_button: &'static str,
    pub cancelled_title: &'static str,
    pub failed_title: &'static str,
    pub dialog_pick_title: &'static str,
    pub pdf_filter: &'static str,
    pub status_inspecting: &'static str,
}

static AR: CompressStrings = CompressStrings {
    lang: Lang::Ar,
    nav: "ضغط",
    title: "ضغط ملف PDF",
    desc: "قلّل حجم الملف عن طريق تحسين الصور والجداول مع الحفاظ على النصوص والخطوط والروابط.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز، وتُكتب النتيجة في مجلد الحفظ.",
    drop_title: "اختيار ملف PDF",
    file_title: "الملف المطلوب ضغطه",
    empty_title: "لم يتم اختيار ملف",
    empty_desc: "أضف ملف PDF لضغطه.",
    blocked: "أزل الملف المميز بعلامة تحذير للمتابعة.",
    change: "تغيير",
    remove: "إزالة",
    level_title: "مستوى الضغط",
    level_light: "خفيف",
    level_light_desc: "جودة عالية مع توفير بسيط في الحجم.",
    level_medium: "متوازن",
    level_medium_desc: "توازن جيد بين الجودة وحجم الملف.",
    level_strong: "قوي",
    level_strong_desc: "أصغر حجم ممكن، مع جودة أقل للصور.",
    default_suffix: "مضغوط",
    output_hint: "يُقترح اسم الملف تلقائياً في مجلد الحفظ، ولا يُستبدل أي ملف موجود.",
    button: "ضغط الملف",
    success_title: "تم الضغط",
    success_message: "تم حفظ نسخة أصغر من الملف.",
    kept_title: "لا يمكن ضغط هذا الملف أكثر",
    kept_message: "الملف مضغوط بالفعل إلى أقصى حد، لذا أُبقي الملف الأصلي كما هو ولم يُكتب ملف جديد.",
    before: "الحجم قبل",
    after: "بعد",
    saved: "نسبة التوفير",
    images_processed: "صور أُعيد ضغطها",
    images_skipped: "صور تُركت كما هي",
    notes_title: "ملاحظات",
    side_title: "ملخص الضغط",
    side_file: "الملف",
    side_level: "المستوى",
    side_size: "حجم الملف",
    side_output: "ملف الناتج",
    hint_ready: "جاهز للضغط.",
    cancel_button: "إلغاء الضغط",
    cancelled_title: "تم إلغاء الضغط",
    failed_title: "تعذّر الضغط",
    dialog_pick_title: "اختيار ملف PDF",
    pdf_filter: "ملفات PDF",
    status_inspecting: "جارٍ الفحص…",
};

static EN: CompressStrings = CompressStrings {
    lang: Lang::En,
    nav: "Compress",
    title: "Compress PDF",
    desc: "Reduce file size by optimizing images and streams while keeping text, fonts, and links intact.",
    info_note: "Preferences are saved on this device; the result is written to the output folder.",
    drop_title: "Choose a PDF file",
    file_title: "File to compress",
    empty_title: "No file selected",
    empty_desc: "Add a PDF file to compress it.",
    blocked: "Remove the flagged file to continue.",
    change: "Change",
    remove: "Remove",
    level_title: "Compression level",
    level_light: "Light",
    level_light_desc: "High quality with a modest size reduction.",
    level_medium: "Balanced",
    level_medium_desc: "A good balance between quality and file size.",
    level_strong: "Strong",
    level_strong_desc: "Smallest file size, with lower image quality.",
    default_suffix: "compressed",
    output_hint:
        "A file name is suggested in the output folder, and existing files are never replaced.",
    button: "Compress PDF",
    success_title: "Compression complete",
    success_message: "A smaller copy has been saved.",
    kept_title: "This file cannot be compressed further",
    kept_message:
        "The file is already as small as it can be, so the original was kept and no new file was written.",
    before: "Before",
    after: "After",
    saved: "Saved",
    images_processed: "Images optimized",
    images_skipped: "Images skipped",
    notes_title: "Notes",
    side_title: "Compression summary",
    side_file: "File",
    side_level: "Level",
    side_size: "File size",
    side_output: "Output file",
    hint_ready: "Ready to compress.",
    cancel_button: "Cancel compression",
    cancelled_title: "Compression cancelled",
    failed_title: "Compression failed",
    dialog_pick_title: "Choose a PDF file",
    pdf_filter: "PDF files",
    status_inspecting: "Inspecting…",
};

impl CompressStrings {
    pub fn level_name(&self, level: super::super::compress::Level) -> &'static str {
        match level {
            super::super::compress::Level::Light => self.level_light,
            super::super::compress::Level::Medium => self.level_medium,
            super::super::compress::Level::Strong => self.level_strong,
        }
    }

    pub fn level_desc(&self, level: super::super::compress::Level) -> &'static str {
        match level {
            super::super::compress::Level::Light => self.level_light_desc,
            super::super::compress::Level::Medium => self.level_medium_desc,
            super::super::compress::Level::Strong => self.level_strong_desc,
        }
    }

    pub fn job_progress(&self, percent: u32) -> String {
        match self.lang {
            Lang::Ar => format!("جارٍ الضغط… {percent}%"),
            Lang::En => format!("Compressing… {percent}%"),
        }
    }

    pub fn job_step(&self, done: u32, total: u32) -> String {
        match self.lang {
            Lang::Ar => format!("تحسين الصور: {done} من {total}"),
            Lang::En => format!("Optimizing images: {done} of {total}"),
        }
    }

    /// Shipped `formatPercent` rounds to a whole percentage.
    pub fn saved_percent(&self, percent: f64) -> String {
        let value = if percent.is_finite() {
            percent.clamp(0., 100.)
        } else {
            0.
        };
        format!("{value:.0}%")
    }

    pub fn cancelled_desc(&self) -> String {
        match self.lang {
            Lang::Ar => "أُلغيت العملية ولم تُكتب أي ملفات.".to_owned(),
            Lang::En => "The operation was cancelled and no files were written.".to_owned(),
        }
    }

    pub fn failure_detail(&self, code: &str, file: Option<&str>, folder: Option<&str>) -> String {
        let name = file.unwrap_or("");
        match code {
            "PASSWORD_PROTECTED" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("الملف «{name}» محمي بكلمة مرور ولا يمكن ضغطه."),
                Lang::En => format!("\"{name}\" is password-protected and cannot be compressed."),
            },
            "CORRUPTED" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("تعذّر قراءة الملف «{name}» لأنه تالف أو غير مكتمل."),
                Lang::En => {
                    format!("\"{name}\" could not be read because it is corrupted or incomplete.")
                }
            },
            "NOT_A_PDF" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("الملف «{name}» ليس ملف PDF صالحاً."),
                Lang::En => format!("\"{name}\" is not a valid PDF file."),
            },
            "FILE_NOT_FOUND" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("تعذّر العثور على الملف «{name}»."),
                Lang::En => format!("Could not find the file \"{name}\"."),
            },
            "INVALID_INPUT" | "IO" if folder.is_some() => {
                let folder = folder.unwrap_or("");
                match self.lang {
                    Lang::Ar => format!(
                        "تعذّر حفظ الملف المضغوط في مجلد الحفظ «{folder}». تأكد من أنه موجود ويمكن الكتابة فيه."
                    ),
                    Lang::En => format!(
                        "Could not save the compressed file to the output folder \"{folder}\". Make sure it exists and is writable."
                    ),
                }
            }
            _ => match self.lang {
                Lang::Ar => format!("تعذّر ضغط الملف ({code})."),
                Lang::En => format!("Could not compress the file ({code})."),
            },
        }
    }
}

pub fn strings(lang: Lang) -> &'static CompressStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

//! Strings for the Images to PDF screen, in Arabic and English.

use super::Lang;
use crate::images::{OrientationChoice, PageSizeChoice};
use crate::scan::ScanFilter;

pub struct ImagesStrings {
    lang: Lang,
    pub nav: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub info_note: &'static str,
    pub drop_title: &'static str,
    pub empty_title: &'static str,
    pub empty_desc: &'static str,
    pub need_one: &'static str,
    pub list_title: &'static str,
    pub add_more: &'static str,
    pub unsupported_row: &'static str,
    pub blocked: &'static str,
    pub options_title: &'static str,
    pub page_size: &'static str,
    pub size_a4: &'static str,
    pub size_letter: &'static str,
    pub size_fit: &'static str,
    pub orientation: &'static str,
    pub orient_auto: &'static str,
    pub orient_portrait: &'static str,
    pub orient_landscape: &'static str,
    pub margin: &'static str,
    pub margin_hint: &'static str,
    pub margin_invalid: &'static str,
    pub fit_mode: &'static str,
    pub fit: &'static str,
    pub fit_desc: &'static str,
    pub fill: &'static str,
    pub fill_desc: &'static str,
    pub fit_ignored: &'static str,
    pub default_suffix: &'static str,
    pub output_hint: &'static str,
    pub duplicates_ignored: &'static str,
    pub up: &'static str,
    pub down: &'static str,
    pub remove: &'static str,
    pub button: &'static str,
    pub success_title: &'static str,
    pub success_message: &'static str,
    pub side_title: &'static str,
    pub side_count: &'static str,
    pub side_page_size: &'static str,
    pub side_orientation: &'static str,
    pub side_margin: &'static str,
    pub side_output: &'static str,
    pub hint_ready: &'static str,
    pub cancel_button: &'static str,
    pub cancelled_title: &'static str,
    pub failed_title: &'static str,
    pub dialog_pick_title: &'static str,
    pub image_filter: &'static str,
    pub scan_title: &'static str,
    pub scan_off: &'static str,
    pub scan_color: &'static str,
    pub scan_gray: &'static str,
    pub scan_bw: &'static str,
    pub scan_hint: &'static str,
    pub scan_off_desc: &'static str,
    pub scan_color_desc: &'static str,
    pub scan_gray_desc: &'static str,
    pub scan_bw_desc: &'static str,
    pub preview_button: &'static str,
    preview_a11y_tpl: &'static str,
    pub preview_original_title: &'static str,
    pub preview_scan_title: &'static str,
    pub preview_loading: &'static str,
    pub preview_failed: &'static str,
    pub preview_note: &'static str,
    pub preview_close: &'static str,
    pub preview_updating: &'static str,
    pub preview_view_result: &'static str,
    pub preview_view_crop: &'static str,
    pub filters_title: &'static str,
    pub crop_hint: &'static str,
    pub rotate_left: &'static str,
    pub rotate_right: &'static str,
    pub auto_crop: &'static str,
    pub auto_crop_a11y: &'static str,
    pub reset_edits: &'static str,
    pub reset_edits_a11y: &'static str,
    pub contrast: &'static str,
    pub edit_off_hint: &'static str,
    pub corner_tl: &'static str,
    pub corner_tr: &'static str,
    pub corner_br: &'static str,
    pub corner_bl: &'static str,
    preview_view_a11y_tpl: &'static str,
    pub side_scan: &'static str,
    scan_step_tpl: &'static str,
    scan_progress_tpl: &'static str,
    success_scanned_tpl: &'static str,
}

static AR: ImagesStrings = ImagesStrings {
    lang: Lang::Ar,
    nav: "صور إلى PDF",
    title: "تحويل الصور إلى PDF",
    desc: "حوّل عدة صور إلى ملف PDF واحد، صفحة لكل صورة وبالترتيب الذي تختاره.",
    info_note: "تُحفظ التفضيلات على هذا الجهاز، وتُكتب النتيجة في مجلد الحفظ.",
    drop_title: "إضافة صور",
    empty_title: "لا توجد صور بعد",
    empty_desc: "أضف صوراً لتحويلها إلى ملف PDF واحد.",
    need_one: "أضف صورة واحدة على الأقل.",
    list_title: "الصور",
    add_more: "إضافة صور",
    unsupported_row: "«{file}» بصيغة غير مدعومة. استخدم JPG أو PNG أو WEBP أو BMP أو TIFF.",
    blocked: "أزل الصور غير المدعومة للمتابعة.",
    options_title: "خيارات الصفحة",
    page_size: "حجم الصفحة",
    size_a4: "A4",
    size_letter: "Letter",
    size_fit: "بحسب الصورة",
    orientation: "الاتجاه",
    orient_auto: "تلقائي",
    orient_portrait: "طولي",
    orient_landscape: "عرضي",
    margin: "الهامش (مم)",
    margin_hint: "من 0 إلى 50 مم على كل جانب.",
    margin_invalid: "أدخل هامشاً بين 0 و50 مم.",
    fit_mode: "الملاءمة",
    fit: "احتواء كامل",
    fit_desc: "تظهر الصورة كاملة دون قص.",
    fill: "ملء الصفحة",
    fill_desc: "تملأ الصورة الصفحة مع قص الأطراف الزائدة.",
    fit_ignored: "يُتجاهل خيار الملاءمة مع حجم «بحسب الصورة».",
    default_suffix: "صور",
    output_hint: "يُقترح الاسم في مجلد الحفظ، ولا يُستبدل أي ملف موجود.",
    duplicates_ignored: "تم تجاهل {count} صورة مكررة.",
    up: "لأعلى",
    down: "لأسفل",
    remove: "إزالة",
    button: "إنشاء PDF",
    success_title: "تم إنشاء PDF",
    success_message: "تم تحويل {count} صورة إلى ملف PDF.",
    side_title: "ملخص الإنشاء",
    side_count: "عدد الصور",
    side_page_size: "حجم الصفحة",
    side_orientation: "الاتجاه",
    side_margin: "الهامش",
    side_output: "ملف الناتج",
    hint_ready: "جاهز للإنشاء.",
    cancel_button: "إلغاء الإنشاء",
    cancelled_title: "تم إلغاء الإنشاء",
    failed_title: "تعذّر إنشاء PDF",
    dialog_pick_title: "اختيار صور",
    image_filter: "ملفات الصور",
    scan_title: "المسح الضوئي",
    scan_off: "بدون مسح",
    scan_color: "محسّن ملوّن",
    scan_gray: "رمادي ناعم",
    scan_bw: "أبيض وأسود",
    scan_hint:
        "عند الإنشاء: قصّ تلقائي لحواف الورقة، تصويب الميل، وتحسين الصورة. الصور الأصلية لا تتغيّر.",
    scan_off_desc: "تحويل الصور كما هي دون معالجة.",
    scan_color_desc: "توازن أبيض وتباين ولمسة حيوية مع الحفاظ على الألوان.",
    scan_gray_desc: "ورق أبيض نظيف وتدرّج رمادي سلس يحافظ على الخطوط الرقيقة.",
    scan_bw_desc: "نص أسود حاد على خلفية بيضاء للطباعة والقراءة.",
    preview_button: "معاينة",
    preview_a11y_tpl: "معاينة «{file}»",
    preview_original_title: "معاينة الصورة",
    preview_scan_title: "معاينة نتيجة المسح",
    preview_loading: "جارٍ تجهيز المعاينة…",
    preview_failed: "تعذّر تجهيز المعاينة.",
    preview_note: "معاينة تقريبية؛ يُحفظ PDF بالدقة الكاملة.",
    preview_close: "إغلاق المعاينة",
    preview_updating: "جارٍ تحديث المعاينة…",
    preview_view_result: "النتيجة",
    preview_view_crop: "القص والتدوير",
    filters_title: "وضع المسح",
    crop_hint: "اسحب الزوايا لضبط حدود الورقة، أو حرّكها بالأسهم بعد التركيز عليها.",
    rotate_left: "تدوير لليسار",
    rotate_right: "تدوير لليمين",
    auto_crop: "قصّ تلقائي",
    auto_crop_a11y: "استعادة القص التلقائي",
    reset_edits: "إعادة تعيين",
    reset_edits_a11y: "إعادة تعيين القص والتدوير والتباين",
    contrast: "التباين",
    edit_off_hint: "اختر وضع مسح لتفعيل القص والتدوير والتباين.",
    corner_tl: "الزاوية العلوية اليسرى",
    corner_tr: "الزاوية العلوية اليمنى",
    corner_br: "الزاوية السفلية اليمنى",
    corner_bl: "الزاوية السفلية اليسرى",
    preview_view_a11y_tpl: "عرض {view}",
    side_scan: "وضع المسح",
    scan_step_tpl: "مسح الصور: {done} من {total}",
    scan_progress_tpl: "جارٍ مسح الصور… {percent}%",
    success_scanned_tpl: "تم مسح {count} صورة وتحويلها إلى ملف PDF.",
};

static EN: ImagesStrings = ImagesStrings {
    lang: Lang::En,
    nav: "Images to PDF",
    title: "Images to PDF",
    desc: "Turn several images into one PDF, one page per image in the order you choose.",
    info_note:
        "Preferences are saved on this device; the result is written to the output folder.",
    drop_title: "Add images",
    empty_title: "No images yet",
    empty_desc: "Add images to turn them into a single PDF.",
    need_one: "Add at least one image.",
    list_title: "Images",
    add_more: "Add images",
    unsupported_row: "\"{file}\" has an unsupported format. Use JPG, PNG, WEBP, BMP, or TIFF.",
    blocked: "Remove the unsupported images to continue.",
    options_title: "Page options",
    page_size: "Page size",
    size_a4: "A4",
    size_letter: "Letter",
    size_fit: "Fit to image",
    orientation: "Orientation",
    orient_auto: "Auto",
    orient_portrait: "Portrait",
    orient_landscape: "Landscape",
    margin: "Margin (mm)",
    margin_hint: "0 to 50 mm on every side.",
    margin_invalid: "Enter a margin between 0 and 50 mm.",
    fit_mode: "Fit mode",
    fit: "Fit",
    fit_desc: "The whole image is visible, with no cropping.",
    fill: "Fill",
    fill_desc: "The image fills the page and extra edges are cropped.",
    fit_ignored: "Fit mode is ignored when page size is \"Fit to image\".",
    default_suffix: "images",
    output_hint:
        "A file name is suggested in the output folder, and existing files are never replaced.",
    duplicates_ignored: "Ignored {count} duplicate images.",
    up: "Up",
    down: "Down",
    remove: "Remove",
    button: "Create PDF",
    success_title: "PDF created",
    success_message: "Converted {count} images into a PDF.",
    side_title: "Creation summary",
    side_count: "Images",
    side_page_size: "Page size",
    side_orientation: "Orientation",
    side_margin: "Margin",
    side_output: "Output file",
    hint_ready: "Ready to create.",
    cancel_button: "Cancel creation",
    cancelled_title: "Creation cancelled",
    failed_title: "PDF creation failed",
    dialog_pick_title: "Choose images",
    image_filter: "Image files",
    scan_title: "Scan mode",
    scan_off: "Off",
    scan_color: "Enhanced color",
    scan_gray: "Soft grayscale",
    scan_bw: "Black & white",
    scan_hint: "When creating the PDF: auto-crop the page edges, correct tilt, and enhance the image. Original images are never changed.",
    scan_off_desc: "Convert images as they are, with no processing.",
    scan_color_desc: "White balance, contrast, and livelier colors.",
    scan_gray_desc: "Clean white paper with smooth gray tones that keep faint lines readable.",
    scan_bw_desc: "Crisp black text on a white background for reading and printing.",
    preview_button: "Preview",
    preview_a11y_tpl: "Preview \"{file}\"",
    preview_original_title: "Image preview",
    preview_scan_title: "Scan result preview",
    preview_loading: "Preparing preview…",
    preview_failed: "Could not prepare the preview.",
    preview_note: "Approximate preview; the PDF is saved at full resolution.",
    preview_close: "Close preview",
    preview_updating: "Updating preview…",
    preview_view_result: "Result",
    preview_view_crop: "Crop & rotate",
    filters_title: "Scan mode",
    crop_hint: "Drag the corners to adjust the page edges, or move them with the arrow keys after focusing a corner.",
    rotate_left: "Rotate left",
    rotate_right: "Rotate right",
    auto_crop: "Auto-crop",
    auto_crop_a11y: "Restore automatic cropping",
    reset_edits: "Reset",
    reset_edits_a11y: "Reset crop, rotation, and contrast",
    contrast: "Contrast",
    edit_off_hint: "Choose a scan mode to enable cropping, rotation, and contrast.",
    corner_tl: "Top-left corner",
    corner_tr: "Top-right corner",
    corner_br: "Bottom-right corner",
    corner_bl: "Bottom-left corner",
    preview_view_a11y_tpl: "Show {view}",
    side_scan: "Scan mode",
    scan_step_tpl: "Scanning images: {done} of {total}",
    scan_progress_tpl: "Scanning images… {percent}%",
    success_scanned_tpl: "Scanned and converted {count} images into a PDF.",
};

impl ImagesStrings {
    pub fn page_size_name(&self, value: PageSizeChoice) -> &'static str {
        match value {
            PageSizeChoice::A4 => self.size_a4,
            PageSizeChoice::Letter => self.size_letter,
            PageSizeChoice::FitImage => self.size_fit,
        }
    }

    pub fn orientation_name(&self, value: OrientationChoice) -> &'static str {
        match value {
            OrientationChoice::Auto => self.orient_auto,
            OrientationChoice::Portrait => self.orient_portrait,
            OrientationChoice::Landscape => self.orient_landscape,
        }
    }

    pub fn scan_filter_name(&self, value: ScanFilter) -> &'static str {
        match value {
            ScanFilter::Off => self.scan_off,
            ScanFilter::Color => self.scan_color,
            ScanFilter::Gray => self.scan_gray,
            ScanFilter::Bw => self.scan_bw,
        }
    }

    pub fn scan_filter_desc(&self, value: ScanFilter) -> &'static str {
        match value {
            ScanFilter::Off => self.scan_off_desc,
            ScanFilter::Color => self.scan_color_desc,
            ScanFilter::Gray => self.scan_gray_desc,
            ScanFilter::Bw => self.scan_bw_desc,
        }
    }

    pub fn preview_a11y(&self, file: &str) -> String {
        self.preview_a11y_tpl.replace("{file}", file)
    }

    pub fn preview_view_a11y(&self, crop_view: bool) -> String {
        let view = if crop_view {
            self.preview_view_crop
        } else {
            self.preview_view_result
        };
        self.preview_view_a11y_tpl.replace("{view}", view)
    }

    pub fn corner_name(&self, index: usize) -> &'static str {
        match index {
            0 => self.corner_tl,
            1 => self.corner_tr,
            2 => self.corner_br,
            _ => self.corner_bl,
        }
    }

    pub fn preview_title(&self, filter: ScanFilter) -> &'static str {
        if filter.is_on() {
            self.preview_scan_title
        } else {
            self.preview_original_title
        }
    }

    pub fn scan_step(&self, done: u32, total: u32) -> String {
        self.scan_step_tpl
            .replace("{done}", &done.to_string())
            .replace("{total}", &total.to_string())
    }

    pub fn scan_progress(&self, percent: u32) -> String {
        self.scan_progress_tpl
            .replace("{percent}", &percent.to_string())
    }

    pub fn success_message_scanned(&self, count: usize) -> String {
        self.success_scanned_tpl
            .replace("{count}", &count.to_string())
    }

    pub fn count_badge(&self, count: usize) -> String {
        match self.lang {
            Lang::Ar => match count {
                1 => "صورة واحدة".to_owned(),
                2 => "صورتان".to_owned(),
                3..=10 => format!("{count} صور"),
                _ => format!("{count} صورة"),
            },
            Lang::En => {
                if count == 1 {
                    "1 image".to_owned()
                } else {
                    format!("{count} images")
                }
            }
        }
    }

    pub fn unsupported_row(&self, file: &str) -> String {
        self.unsupported_row.replace("{file}", file)
    }

    pub fn duplicates_notice(&self, count: usize) -> String {
        self.duplicates_ignored
            .replace("{count}", &count.to_string())
    }

    pub fn success_message(&self, count: usize) -> String {
        self.success_message.replace("{count}", &count.to_string())
    }

    pub fn job_progress(&self, percent: u32) -> String {
        match self.lang {
            Lang::Ar => format!("جارٍ إنشاء PDF… {percent}%"),
            Lang::En => format!("Creating PDF… {percent}%"),
        }
    }

    pub fn job_step(&self, done: u32, total: u32) -> String {
        match self.lang {
            Lang::Ar => format!("تحويل الصور: {done} من {total}"),
            Lang::En => format!("Converting images: {done} of {total}"),
        }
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
            "UNSUPPORTED_IMAGE" if !name.is_empty() => match self.lang {
                Lang::Ar => format!(
                    "صيغة الصورة «{name}» غير مدعومة. الصيغ المدعومة: JPG وPNG وWEBP وBMP وTIFF."
                ),
                Lang::En => format!(
                    "The image format of \"{name}\" is not supported. Supported formats: JPG, PNG, WEBP, BMP, and TIFF."
                ),
            },
            "INVALID_IMAGE" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("تعذّر قراءة الصورة «{name}» لأنها تالفة أو غير مكتملة."),
                Lang::En => format!(
                    "The image \"{name}\" could not be read because it is corrupted or incomplete."
                ),
            },
            "FILE_NOT_FOUND" if !name.is_empty() => match self.lang {
                Lang::Ar => format!("الصورة «{name}» غير موجودة."),
                Lang::En => format!("The image \"{name}\" was not found."),
            },
            "IO" | "INVALID_INPUT" if folder.is_some() => {
                let folder = folder.unwrap_or("");
                match self.lang {
                    Lang::Ar => format!(
                        "تعذّر حفظ ملف PDF في مجلد الحفظ «{folder}». تأكد من أنه موجود ويمكن الكتابة فيه."
                    ),
                    Lang::En => format!(
                        "Could not save the PDF to the output folder \"{folder}\". Make sure it exists and is writable."
                    ),
                }
            }
            "INVALID_INPUT" => match self.lang {
                Lang::Ar => "المدخلات غير صالحة. تحقق من الصور والخيارات.".to_owned(),
                Lang::En => "The input is invalid. Check the images and options.".to_owned(),
            },
            _ => match self.lang {
                Lang::Ar => format!("تعذّر إنشاء ملف PDF ({code})."),
                Lang::En => format!("Could not create the PDF ({code})."),
            },
        }
    }
}

pub fn strings(lang: Lang) -> &'static ImagesStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

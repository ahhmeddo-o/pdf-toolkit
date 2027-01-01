//! Strings for the LaTeX-to-PDF screen, including translated engine error
//! codes. Both languages must define every field; the compiler enforces parity.

use super::Lang;

pub struct LatexStrings {
    lang: Lang,
    pub nav: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub info_note: &'static str,
    pub editor_title: &'static str,
    pub editor_placeholder: &'static str,
    pub editor_hint: &'static str,
    pub clear: &'static str,
    stats_tpl: &'static str,
    pub examples_title: &'static str,
    pub example_equation: &'static str,
    pub example_matrix: &'static str,
    pub example_document: &'static str,
    pub example_arabic: &'static str,
    pub help_title: &'static str,
    pub help_math_title: &'static str,
    pub help_math_code: &'static str,
    pub help_fraction_title: &'static str,
    pub help_fraction_code: &'static str,
    pub help_matrix_title: &'static str,
    pub help_matrix_code: &'static str,
    pub help_text_title: &'static str,
    pub help_text_code: &'static str,
    pub help_symbols_title: &'static str,
    pub help_symbols_code: &'static str,
    pub help_not_supported: &'static str,
    pub side_title: &'static str,
    pub side_lines: &'static str,
    pub side_chars: &'static str,
    pub side_output: &'static str,
    pub output_hint: &'static str,
    pub output_file: &'static str,
    pub button: &'static str,
    pub cancel_button: &'static str,
    pub running_label: &'static str,
    pub hint_empty: &'static str,
    pub hint_too_large: &'static str,
    pub hint_ready: &'static str,
    pub success_title: &'static str,
    pub cancelled_title: &'static str,
    pub failed_title: &'static str,
    pub preview_button: &'static str,
    pub preview_title: &'static str,
}

static AR: LatexStrings = LatexStrings {
    lang: Lang::Ar,
    nav: "LaTeX",
    title: "تحويل LaTeX إلى PDF",
    desc: "اكتب نصاً وصيغاً رياضية بصيغة LaTeX الفرعية واحصل على ملف PDF متجهي منسّق، دون اتصال بالإنترنت.",
    info_note: "المحتوى متجهي بالكامل، ولا يُستبدل أي ملف موجود.",
    editor_title: "نص LaTeX",
    editor_placeholder: r"$E = mc^2$  \quad \frac{a}{b} + \sqrt{x^2 + y^2}$",
    editor_hint: "اكتب نصاً عادياً (بما فيه العربية) مع رياضيات بين $...$، ومعادلات مستقلة بين $$...$$. يمكنك بدء المستند بـ \\documentclass (article أو report) و\\usepackage (لحزم محددة) و\\geometry، واستخدام \\today و\\tableofcontents وقوائم الجداول والمراجع والملحق وجداول table/tabular. يدعم المحرك مجموعة فرعية آمنة فقط من LaTeX.",
    clear: "مسح",
    stats_tpl: "{lines} سطر • {chars} حرف",
    examples_title: "أو ابدأ بأحد الأمثلة الجاهزة:",
    example_equation: "معادلة",
    example_matrix: "مصفوفة",
    example_document: "مستند",
    example_arabic: "مستند عربي",
    help_title: "ما الذي يمكن كتابته؟",
    help_math_title: "رياضيات داخل النص ومعادلات مستقلة",
    help_math_code: r"$E = mc^2$   •   $$\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$$",
    help_fraction_title: "كسور وجذور وأسس ومجاميع وتكاملات",
    help_fraction_code: r"\frac{a}{b}   \sqrt[n]{x}   x_i^2   \sum_{i=1}^{n}   \int_0^1",
    help_matrix_title: "مصفوفات وحالات ومحاذاة",
    help_matrix_code: r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}   \begin{cases} ... \end{cases}",
    help_text_title: "نصوص وعناوين وفهرس وجداول وقوائم واقتباسات (بالعربية أيضاً)",
    help_text_code: r"\section{...}   \tableofcontents   \begin{tabular}{lcc} ... \end{tabular}   \begin{itemize} \item ... \end{itemize}   \begin{quote} ... \end{quote}",
    help_symbols_title: "حروف يونانية ورموز وعلاقات",
    help_symbols_code: r"\alpha   \beta   \pi   \le   \ge   \to   \infty   \mathbb{R}",
    help_not_supported:
        "غير مدعوم: الماكروهات، والحزم خارج القائمة المقبولة، والأوامر غير المذكورة، وأي كتابة غير مدعومة. الجداول بسيطة (أعمدة l/c/r دون دمج خلايا أو جداول متعددة الصفحات). العربية مدعومة في النص وداخل \\text{...}، وليس مباشرة داخل الرياضيات.",
    side_title: "ملخص التحويل",
    side_lines: "الأسطر",
    side_chars: "الأحرف",
    side_output: "ملف الناتج",
    output_hint: "يُقترح الاسم تلقائياً في مجلد الحفظ، ولا يُستبدل أي ملف موجود.",
    output_file: "latex.pdf",
    button: "تحويل إلى PDF",
    cancel_button: "إلغاء التحويل",
    running_label: "جارٍ إنشاء ملف PDF…",
    hint_empty: "اكتب صيغة LaTeX أولاً.",
    hint_too_large: "النص أطول من الحد المسموح (200,000 بايت).",
    hint_ready: "جاهز للتحويل.",
    success_title: "تم إنشاء ملف PDF",
    cancelled_title: "تم إلغاء التحويل",
    failed_title: "تعذّر التحويل",
    preview_button: "معاينة الناتج",
    preview_title: "معاينة ملف PDF الناتج",
};

static EN: LatexStrings = LatexStrings {
    lang: Lang::En,
    nav: "LaTeX",
    title: "Convert LaTeX to PDF",
    desc: "Type text and math in a safe LaTeX subset and get a clean, fully vector PDF, offline.",
    info_note: "The PDF is fully vector, and existing files are never replaced.",
    editor_title: "LaTeX source",
    editor_placeholder: r"$E = mc^2$  \quad \frac{a}{b} + \sqrt{x^2 + y^2}$",
    editor_hint: "Write regular text (including Arabic) with inline math in $...$ and display math in $$...$$. You can start a document with \\documentclass (article or report), \\usepackage (supported packages only) and \\geometry, and use \\today, \\tableofcontents, lists of tables, references, appendices and table/tabular. Only a safe subset of LaTeX is supported.",
    clear: "Clear",
    stats_tpl: "{lines} lines • {chars} characters",
    examples_title: "Or start with one of these examples:",
    example_equation: "Equation",
    example_matrix: "Matrix",
    example_document: "Document",
    example_arabic: "Arabic document",
    help_title: "What can I write?",
    help_math_title: "Inline math and display equations",
    help_math_code: r"$E = mc^2$   •   $$\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$$",
    help_fraction_title: "Fractions, roots, scripts, sums, integrals",
    help_fraction_code: r"\frac{a}{b}   \sqrt[n]{x}   x_i^2   \sum_{i=1}^{n}   \int_0^1",
    help_matrix_title: "Matrices, cases, alignment",
    help_matrix_code: r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}   \begin{cases} ... \end{cases}",
    help_text_title: "Text, headings, contents, tables, lists, quotes (Arabic too)",
    help_text_code: r"\section{...}   \tableofcontents   \begin{tabular}{lcc} ... \end{tabular}   \begin{itemize} \item ... \end{itemize}   \begin{quote} ... \end{quote}",
    help_symbols_title: "Greek letters, symbols, relations",
    help_symbols_code: r"\alpha   \beta   \pi   \le   \ge   \to   \infty   \mathbb{R}",
    help_not_supported:
        "Not supported: macros, packages outside the accepted list, unlisted commands, and any unsupported script. Tables are simple (l/c/r columns, no merged cells or multi-page tables). Arabic is supported in text and inside \\text{...}, but not directly in math.",
    side_title: "Conversion summary",
    side_lines: "Lines",
    side_chars: "Characters",
    side_output: "Output file",
    output_hint: "The name is suggested automatically in the output folder, and existing files are never replaced.",
    output_file: "latex.pdf",
    button: "Convert to PDF",
    cancel_button: "Cancel conversion",
    running_label: "Creating the PDF…",
    hint_empty: "Type some LaTeX first.",
    hint_too_large: "The source is longer than the allowed limit (200,000 bytes).",
    hint_ready: "Ready to convert.",
    success_title: "PDF created",
    cancelled_title: "Conversion cancelled",
    failed_title: "Conversion failed",
    preview_button: "Preview output",
    preview_title: "Generated PDF preview",
};

impl LatexStrings {
    pub fn stats(&self, lines: usize, chars: usize) -> String {
        self.stats_tpl
            .replace("{lines}", &lines.to_string())
            .replace("{chars}", &chars.to_string())
    }

    pub fn success_desc(&self, name: &str, pages: u32, size: &str) -> String {
        // First-strong isolate keeps Latin file names readable inside an
        // Arabic sentence (and vice versa).
        let isolated = format!("\u{2068}{name}\u{2069}");
        match self.lang {
            Lang::Ar => format!("تم حفظ الملف «{isolated}» ({pages} صفحة، {size})."),
            Lang::En => {
                let page_word = if pages == 1 { "page" } else { "pages" };
                format!("Saved \"{isolated}\" ({pages} {page_word}, {size}).")
            }
        }
    }

    pub fn cancelled_desc(&self) -> String {
        match self.lang {
            Lang::Ar => "أُلغي التحويل ولم يُكتب أي ملف.".to_owned(),
            Lang::En => "Conversion was cancelled and no file was written.".to_owned(),
        }
    }

    /// Translates a stable engine error code, appending the source location
    /// when the parser reported one.
    pub fn error_message(
        &self,
        code: &str,
        line: Option<u32>,
        column: Option<u32>,
        folder: Option<&str>,
    ) -> String {
        let base: String = match code {
            "EMPTY_INPUT" => match self.lang {
                Lang::Ar => "النص فارغ. اكتب صيغة LaTeX أولاً.".to_owned(),
                Lang::En => "The source is empty. Type some LaTeX first.".to_owned(),
            },
            "INPUT_TOO_LARGE" => match self.lang {
                Lang::Ar => "النص أطول من الحد المسموح (200,000 بايت).".to_owned(),
                Lang::En => "The source is longer than the allowed limit (200,000 bytes).".to_owned(),
            },
            "UNSUPPORTED_COMMAND" => match self.lang {
                Lang::Ar => "يحتوي النص على أمر LaTeX غير مدعوم.".to_owned(),
                Lang::En => "The source contains an unsupported LaTeX command.".to_owned(),
            },
            "UNSUPPORTED_ENVIRONMENT" => match self.lang {
                Lang::Ar => "يحتوي النص على بيئة LaTeX غير مدعومة.".to_owned(),
                Lang::En => "The source contains an unsupported LaTeX environment.".to_owned(),
            },
            "MISSING_ARGUMENT" => match self.lang {
                Lang::Ar => "أحد الأوامر ينقصه وسيط إلزامي.".to_owned(),
                Lang::En => "A command is missing a required argument.".to_owned(),
            },
            "UNEXPECTED_TOKEN" => match self.lang {
                Lang::Ar => "رمز غير متوقع في هذا الموضع.".to_owned(),
                Lang::En => "Unexpected token at this position.".to_owned(),
            },
            "UNBALANCED_GROUP" => match self.lang {
                Lang::Ar => "الأقواس المعقوفة { } غير متوازنة.".to_owned(),
                Lang::En => "Unbalanced braces { }.".to_owned(),
            },
            "UNBALANCED_MATH" => match self.lang {
                Lang::Ar => "علامات الرياضيات غير مغلقة أو في غير موضعها.".to_owned(),
                Lang::En => "Math delimiters are unclosed or misplaced.".to_owned(),
            },
            "TOO_DEEP" => match self.lang {
                Lang::Ar => "التداخل أعمق من الحد المسموح.".to_owned(),
                Lang::En => "Nesting is deeper than the allowed limit.".to_owned(),
            },
            "UNSUPPORTED_CHARACTER" => match self.lang {
                Lang::Ar => {
                    "حرف أو رمز غير مدعوم في هذا الموضع. العربية مدعومة في النص وداخل \\text{...}، وليس مباشرة داخل الرياضيات."
                        .to_owned()
                }
                Lang::En => {
                    "Unsupported character or symbol at this position. Arabic is supported in text and inside \\text{...}, not directly in math."
                        .to_owned()
                }
            },
            "LAYOUT_LIMIT" => match self.lang {
                Lang::Ar => {
                    "تعذّر تخطيط المستند ضمن الحدود (العرض أو عدد الصفحات أو عدد العناصر)."
                        .to_owned()
                }
                Lang::En => {
                    "The document could not be laid out within the limits (width, page count, or element count)."
                        .to_owned()
                }
            },
            "FONT_ERROR" => match self.lang {
                Lang::Ar => "تعذّر تحميل الخط المضمّن.".to_owned(),
                Lang::En => "The bundled font could not be loaded.".to_owned(),
            },
            "PDF_ERROR" => match self.lang {
                Lang::Ar => "تعذّرت كتابة ملف PDF.".to_owned(),
                Lang::En => "The PDF file could not be written.".to_owned(),
            },
            "IO" => match (self.lang, folder) {
                (Lang::Ar, Some(folder)) => {
                    let isolated = format!("\u{2068}{folder}\u{2069}");
                    format!(
                        "تعذّر حفظ ملف PDF في مجلد الحفظ «{isolated}». تأكد من أنه موجود ويمكن الكتابة فيه."
                    )
                }
                (Lang::En, Some(folder)) => format!(
                    "Could not save the PDF to the output folder \"{folder}\". Make sure it exists and is writable."
                ),
                (Lang::Ar, None) => "تعذّر حفظ ملف PDF.".to_owned(),
                (Lang::En, None) => "Could not save the PDF file.".to_owned(),
            },
            "CANCELLED" => self.cancelled_desc(),
            other => match self.lang {
                Lang::Ar => format!("تعذّر التحويل ({other})."),
                Lang::En => format!("Could not convert ({other})."),
            },
        };
        match (line, column) {
            (Some(line), Some(column)) => match self.lang {
                Lang::Ar => format!("{base} السطر {line}، العمود {column}."),
                Lang::En => format!("{base} Line {line}, column {column}."),
            },
            (Some(line), None) => match self.lang {
                Lang::Ar => format!("{base} السطر {line}."),
                Lang::En => format!("{base} Line {line}."),
            },
            _ => base,
        }
    }
}

pub fn strings(lang: Lang) -> &'static LatexStrings {
    match lang {
        Lang::Ar => &AR,
        Lang::En => &EN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::latex::LatexErrorCode;

    #[test]
    fn every_engine_error_code_has_a_distinct_translated_message() {
        use LatexErrorCode::*;
        let code = [
            EmptyInput,
            InputTooLarge,
            UnsupportedCommand,
            UnsupportedEnvironment,
            MissingArgument,
            UnexpectedToken,
            UnbalancedGroup,
            UnbalancedMath,
            TooDeep,
            UnsupportedCharacter,
            LayoutLimit,
            Font,
            Pdf,
            Io,
            Cancelled,
        ];
        for variant in code {
            let key = variant.as_str();
            let ar = Lang::Ar.latex().error_message(key, None, None, None);
            let en = Lang::En.latex().error_message(key, None, None, None);
            assert!(!ar.is_empty() && !en.is_empty(), "{key}");
            assert_ne!(ar, en, "{key} must be translated in both languages");
            // Raw English engine codes must never leak into translated text.
            assert!(!ar.contains(key), "{key}: {ar}");
            assert!(!en.contains(key), "{key}: {en}");
        }
        let unknown_ar = Lang::Ar
            .latex()
            .error_message("UNKNOWN_CODE", None, None, None);
        let unknown_en = Lang::En
            .latex()
            .error_message("UNKNOWN_CODE", None, None, None);
        assert!(unknown_ar.contains("UNKNOWN_CODE"), "{unknown_ar}");
        assert!(unknown_en.contains("UNKNOWN_CODE"), "{unknown_en}");
    }

    #[test]
    fn error_messages_append_the_source_location() {
        let ar = Lang::Ar
            .latex()
            .error_message("UNSUPPORTED_COMMAND", Some(3), Some(12), None);
        let en = Lang::En
            .latex()
            .error_message("UNSUPPORTED_COMMAND", Some(3), Some(12), None);
        assert!(ar.contains("السطر 3") && ar.contains("العمود 12"), "{ar}");
        assert!(en.ends_with("Line 3, column 12."), "{en}");
        let line_only = Lang::En
            .latex()
            .error_message("TOO_DEEP", Some(7), None, None);
        assert!(line_only.ends_with("Line 7."), "{line_only}");
        let no_location = Lang::En.latex().error_message("TOO_DEEP", None, None, None);
        assert!(!no_location.contains("Line"), "{no_location}");
        let io_ar = Lang::Ar
            .latex()
            .error_message("IO", None, None, Some("C:/مجلد الحفظ"));
        let io_en = Lang::En
            .latex()
            .error_message("IO", None, None, Some("C:/out folder"));
        assert!(io_ar.contains("C:/مجلد الحفظ"), "{io_ar}");
        assert!(io_en.contains("C:/out folder"), "{io_en}");
    }

    #[test]
    fn both_languages_define_distinct_ui_strings() {
        let ar = Lang::Ar.latex();
        let en = Lang::En.latex();
        assert_ne!(ar.title, en.title);
        assert_ne!(ar.desc, en.desc);
        assert_ne!(ar.button, en.button);
        assert_ne!(ar.cancel_button, en.cancel_button);
        assert_ne!(ar.hint_empty, en.hint_empty);
        assert_ne!(ar.failed_title, en.failed_title);
        assert_ne!(ar.preview_button, en.preview_button);
        assert_eq!(ar.output_file, en.output_file);
        assert_eq!(ar.nav, en.nav);
        for text in [
            ar.editor_title,
            ar.editor_placeholder,
            ar.editor_hint,
            ar.clear,
            ar.examples_title,
            ar.example_equation,
            ar.example_matrix,
            ar.example_document,
            ar.help_title,
            ar.help_math_title,
            ar.help_math_code,
            ar.help_fraction_title,
            ar.help_fraction_code,
            ar.help_matrix_title,
            ar.help_matrix_code,
            ar.help_text_title,
            ar.help_text_code,
            ar.help_symbols_title,
            ar.help_symbols_code,
            ar.help_not_supported,
            ar.side_title,
            ar.side_lines,
            ar.side_chars,
            ar.side_output,
            ar.output_hint,
            ar.running_label,
            ar.hint_too_large,
            ar.hint_ready,
            ar.success_title,
            ar.cancelled_title,
            ar.preview_title,
        ] {
            assert!(!text.trim().is_empty());
        }
        assert!(ar.stats(2, 10).contains('2') && ar.stats(2, 10).contains("10"));
        assert!(en.stats(2, 10).contains('2') && en.stats(2, 10).contains("10"));
    }
}

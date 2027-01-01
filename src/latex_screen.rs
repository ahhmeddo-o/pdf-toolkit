//! Freya screen for the offline LaTeX-to-PDF engine: a multiline source editor
//! with examples and a syntax cheat sheet, a real compile run on a worker
//! thread, translated engine errors, and a page preview modal for the output.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::elements::image::ImageHandle;
use freya::prelude::*;

use crate::i18n::latex::LatexStrings;
use crate::i18n::{bidi, bidi_auto, format_size, Lang};
use crate::latex::{self, LatexError, LatexErrorCode};
use crate::theme::Tokens;
use crate::thumbs;
use crate::widgets::{
    action_card, cancel_button, folder_path_box, heading, layout_safe_input, output_name_box,
    panel_shell, run_button, screen_frame, side_column, small_outline_button, summary_card,
};
use crate::{cross_start, divider, order, result_box, stat_row};

const PROGRESS_POLL_MS: u64 = 50;
static PREVIEW_TOKEN: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Examples
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Example {
    Equation,
    Matrix,
    Document,
    Arabic,
}

impl Example {
    const ALL: [Example; 4] = [
        Example::Equation,
        Example::Matrix,
        Example::Document,
        Example::Arabic,
    ];

    fn label(self, sp: &LatexStrings) -> &'static str {
        match self {
            Example::Equation => sp.example_equation,
            Example::Matrix => sp.example_matrix,
            Example::Document => sp.example_document,
            Example::Arabic => sp.example_arabic,
        }
    }

    fn source(self) -> &'static str {
        match self {
            Example::Equation => {
                r#"\[
\sum_{i=1}^{n} \frac{1}{i^2} = \frac{\pi^2}{6}
\]"#
            }
            Example::Matrix => {
                r#"\[
A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}
\qquad \det(A) = ad - bc
\]"#
            }
            Example::Document => {
                r#"\title{My Notes}
\author{Ada Lovelace}
\date{2026}
\begin{document}
\maketitle

\section{Introduction}
Inline math like $E = mc^2$ and $\alpha + \beta = \gamma$.

\[
\int_0^1 x^2 \, dx = \frac{1}{3}
\]

\begin{itemize}
\item First item
\item Second item with $x^2$
\end{itemize}
\end{document}"#
            }
            Example::Arabic => {
                r#"\title{ملاحظات في الرياضيات}
\author{أحمد}
\date{2026}
\begin{document}
\maketitle

\section{مقدمة}
هذا مستند عربي كامل مع رياضيات مثل $E = mc^2$ وأرقام 123 داخل النص.

\section{قائمة}
\begin{itemize}
\item العنصر الأول
\item العنصر الثاني مع $x^2$
\end{itemize}

\begin{quote}
النص العربي يُكتب من اليمين إلى اليسار.
\end{quote}

\[
\text{المساحة} = \pi r^2
\]
\end{document}"#
            }
        }
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Debug)]
pub enum LatexJob {
    Idle,
    Running {
        run_id: u64,
    },
    Done {
        file: String,
        path: PathBuf,
        pages: u32,
        bytes: u64,
    },
    Cancelled,
    Failed {
        code: &'static str,
        line: Option<u32>,
        column: Option<u32>,
        folder: Option<String>,
    },
}

impl LatexJob {
    pub fn is_running(&self) -> bool {
        matches!(self, LatexJob::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct LatexCtx {
    pub source: State<String>,
    pub folder: State<Option<PathBuf>>,
    pub job: State<LatexJob>,
    pub busy: State<bool>,
    pub run_seq: State<u64>,
    pub cancel: State<Option<Arc<AtomicBool>>>,
    pub preview: State<Option<u32>>,
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// Number of lines (0 for empty text) and Unicode scalar values in `source`.
pub fn source_stats(source: &str) -> (usize, usize) {
    let lines = if source.is_empty() {
        0
    } else {
        source.split('\n').count()
    };
    (lines, source.chars().count())
}

pub fn source_too_large(source: &str) -> bool {
    let stripped = source.strip_prefix('\u{feff}').unwrap_or(source);
    stripped.len() > latex::MAX_SOURCE_BYTES
}

pub fn can_compile(source: &str) -> bool {
    let stripped = source.strip_prefix('\u{feff}').unwrap_or(source);
    !stripped.trim().is_empty() && !source_too_large(source)
}

fn classify_failure(error: &LatexError, folder: Option<String>) -> LatexJob {
    if error.code() == LatexErrorCode::Cancelled {
        LatexJob::Cancelled
    } else {
        LatexJob::Failed {
            code: error.code_str(),
            line: error.line(),
            column: error.column(),
            folder: if error.code() == LatexErrorCode::Io {
                folder
            } else {
                None
            },
        }
    }
}

fn done_from_path(path: PathBuf) -> LatexJob {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let pages = pdf_core::inspect_pdf(&path)
        .ok()
        .and_then(|info| info.page_count)
        .unwrap_or(0);
    LatexJob::Done {
        file,
        path,
        pages,
        bytes,
    }
}

fn clamp_preview_page(current: u32, delta: i32, total: u32) -> u32 {
    let upper = i64::from(total.max(1));
    (i64::from(current) + i64::from(delta)).clamp(1, upper) as u32
}

fn preview_target(job: &LatexJob, page: Option<u32>) -> Option<(Arc<PathBuf>, u32, u32)> {
    let page = page?;
    let LatexJob::Done { path, pages, .. } = job else {
        return None;
    };
    let total = *pages;
    if total == 0 || page == 0 || page > total {
        return None;
    }
    Some((Arc::new(path.clone()), page, total))
}

// ---------------------------------------------------------------------------
// State handlers
// ---------------------------------------------------------------------------

fn reset_job_if_idle(job: State<LatexJob>) {
    let mut job = job;
    if !matches!(&*job.peek(), LatexJob::Running { .. } | LatexJob::Idle) {
        job.set(LatexJob::Idle);
    }
}

fn apply_example(ctx: LatexCtx, example: Example) {
    if *ctx.busy.peek() {
        return;
    }
    let mut source = ctx.source;
    source.set(example.source().to_owned());
    let mut preview = ctx.preview;
    preview.set_if_modified(None);
    reset_job_if_idle(ctx.job);
}

fn clear_source(ctx: LatexCtx) {
    if *ctx.busy.peek() {
        return;
    }
    let mut source = ctx.source;
    source.set(String::new());
    let mut preview = ctx.preview;
    preview.set_if_modified(None);
    reset_job_if_idle(ctx.job);
}

fn start_compile(ctx: LatexCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let source = ctx.source.peek().clone();
    if !can_compile(&source) {
        return;
    }
    let Some(output_dir) = ctx.folder.peek().clone() else {
        return;
    };
    let folder_text = output_dir.display().to_string();
    if !output_dir.is_dir() {
        let mut job = ctx.job;
        job.set(LatexJob::Failed {
            code: LatexErrorCode::Io.as_str(),
            line: None,
            column: None,
            folder: Some(folder_text),
        });
        return;
    }
    let desired = output_dir.join(lang.latex().output_file);
    let run_id = ctx.run_seq.peek().saturating_add(1);
    let mut run_seq = ctx.run_seq;
    run_seq.set(run_id);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut cancel_state = ctx.cancel;
    cancel_state.set(Some(cancel_flag.clone()));
    let mut busy = ctx.busy;
    busy.set(true);
    let mut job = ctx.job;
    job.set(LatexJob::Running { run_id });
    let mut preview = ctx.preview;
    preview.set_if_modified(None);

    let result_slot: Arc<Mutex<Option<Result<PathBuf, LatexError>>>> = Arc::new(Mutex::new(None));
    let worker_slot = result_slot.clone();
    let worker_cancel = cancel_flag.clone();
    let worker_desired = desired.clone();
    let spawned = std::thread::Builder::new()
        .name("freya-latex".to_owned())
        .spawn(move || {
            let result = latex::compile_to_file(&source, &worker_desired, &worker_cancel);
            let mut guard = worker_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(result);
        });
    if spawned.is_err() {
        job.set(LatexJob::Failed {
            code: LatexErrorCode::Io.as_str(),
            line: None,
            column: None,
            folder: Some(folder_text),
        });
        let mut busy = ctx.busy;
        busy.set(false);
        let mut cancel_state = ctx.cancel;
        cancel_state.set(None);
        return;
    }

    spawn_in_window(async move {
        let poll = Duration::from_millis(PROGRESS_POLL_MS);
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                LatexJob::Running { run_id: id } if *id == run_id
            );
            if !alive {
                return;
            }
            let finished = {
                let mut guard = result_slot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.take()
            };
            if let Some(result) = finished {
                let next = match result {
                    Ok(path) => done_from_path(path),
                    Err(error) => classify_failure(&error, Some(folder_text.clone())),
                };
                job.set(next);
                let mut busy = ctx.busy;
                busy.set(false);
                let mut cancel_state = ctx.cancel;
                cancel_state.set(None);
                return;
            }
        }
    });
}

pub fn cancel_compile(ctx: LatexCtx) {
    if !matches!(&*ctx.job.peek(), LatexJob::Running { .. }) {
        return;
    }
    if let Some(flag) = ctx.cancel.peek().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
}

fn open_preview(ctx: LatexCtx) {
    if let LatexJob::Done { pages, .. } = &*ctx.job.peek() {
        if *pages > 0 {
            let mut preview = ctx.preview;
            preview.set(Some(1));
        }
    }
}

pub fn close_preview(ctx: LatexCtx) {
    let mut preview = ctx.preview;
    preview.set_if_modified(None);
}

pub fn preview_step(ctx: LatexCtx, delta: i32) {
    let current = *ctx.preview.peek();
    let Some(current) = current else {
        return;
    };
    let LatexJob::Done { pages, .. } = &*ctx.job.peek() else {
        return;
    };
    let next = clamp_preview_page(current, delta, *pages);
    let mut preview = ctx.preview;
    preview.set_if_modified(Some(next));
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn help_item(tok: Tokens, rtl: bool, title: &str, code: &str) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(3.)
        .padding(Gaps::new(8., 10., 8., 10.))
        .corner_radius(9.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(title, rtl))
                .font_size(13.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(code.to_owned())
                .font_size(12.5)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(TextAlign::Left),
        )
        .into()
}

fn help_panel(lang: Lang, tok: Tokens, rtl: bool) -> Element {
    let sp = lang.latex();
    let mut body = rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(7.);
    for (title, code) in [
        (sp.help_math_title, sp.help_math_code),
        (sp.help_fraction_title, sp.help_fraction_code),
        (sp.help_matrix_title, sp.help_matrix_code),
        (sp.help_text_title, sp.help_text_code),
        (sp.help_symbols_title, sp.help_symbols_code),
    ] {
        body = body.child(help_item(tok, rtl, title, code));
    }
    body = body.child(
        rect()
            .width(Size::fill())
            .padding(Gaps::new(8., 10., 8., 10.))
            .corner_radius(9.)
            .background(tok.warning_soft)
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(sp.help_not_supported, rtl))
                    .font_size(12.5)
                    .color(tok.warning)
                    .width(Size::fill())
                    .text_align(if rtl {
                        TextAlign::Right
                    } else {
                        TextAlign::Left
                    }),
            ),
    );
    panel_shell(tok, rtl, sp.help_title, None, vec![body.into()])
}

fn live_status(rtl: bool, children: Vec<Element>) -> Element {
    rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(6.)
        .a11y_builder(|node| {
            node.set_live(accesskit::Live::Polite);
            node.set_live_atomic();
        })
        .children(children)
        .into()
}

pub fn latex_screen(lang: Lang, tok: Tokens, ctx: LatexCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.latex();
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    let source_snapshot = ctx.source.read().clone();
    let folder_snapshot = ctx.folder.read().clone();
    let job_snapshot = ctx.job.read().clone();
    let running = *ctx.busy.read() || job_snapshot.is_running();
    let (lines, chars) = source_stats(&source_snapshot);
    let too_large = source_too_large(&source_snapshot);
    let ready_source = can_compile(&source_snapshot);
    let has_folder = folder_snapshot.is_some();
    let can_run = !running && ready_source && has_folder;

    let heading = heading(lang, tok, sp.title, sp.desc, sp.info_note);

    // ----- Editor panel ---------------------------------------------------
    let clear_ctx = ctx;
    let clear_button = small_outline_button(
        sp.clear,
        !running && !source_snapshot.is_empty(),
        tok,
        rtl,
        false,
        move |_| clear_source(clear_ctx),
    );
    let editor = Input::new(ctx.source)
        .enabled(!running)
        .multiline(true)
        .placeholder(sp.editor_placeholder)
        .width(Size::fill())
        .height(Size::px(230.))
        .text_align(TextAlign::Left)
        .theme_layout(
            InputLayoutThemePartial::new()
                .corner_radius(10.)
                .padding(Gaps::new(9., 12., 9., 12.)),
        )
        .theme_colors(
            InputColorsThemePartial::new()
                .background(tok.bg)
                .focus_background(tok.bg)
                .border_fill(tok.border_strong)
                .focus_border_fill(tok.accent)
                .color(tok.text)
                .placeholder_color(tok.muted.with_a(150)),
        );
    let editor = layout_safe_input(editor, ctx.source, true);

    let mut editor_children: Vec<Element> = Vec::new();
    editor_children.push(editor.into());
    editor_children.push(
        label()
            .line_height(1.4)
            .text(bidi(&sp.stats(lines, chars), rtl))
            .font_size(12.)
            .color(tok.muted)
            .width(Size::fill())
            .text_align(align)
            .font_tabular()
            .into(),
    );
    editor_children.push(
        label()
            .line_height(1.4)
            .text(bidi(sp.editor_hint, rtl))
            .font_size(12.)
            .color(tok.muted)
            .width(Size::fill())
            .text_align(align)
            .into(),
    );

    if source_snapshot.is_empty() {
        editor_children.push(
            label()
                .line_height(1.4)
                .text(bidi(sp.examples_title, rtl))
                .font_size(12.5)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align)
                .into(),
        );
        let mut chips: Vec<Element> = Vec::new();
        for example in Example::ALL {
            let chip_ctx = ctx;
            chips.push(small_outline_button(
                example.label(sp),
                !running,
                tok,
                rtl,
                false,
                move |_| apply_example(chip_ctx, example),
            ));
        }
        editor_children.push(
            rect()
                .width(Size::fill())
                .horizontal()
                .cross_align(Alignment::Center)
                .spacing(8.)
                .children(order(chips, rtl))
                .into(),
        );
    }

    let editor_panel = panel_shell(
        tok,
        rtl,
        sp.editor_title,
        Some(clear_button),
        editor_children,
    );
    let help_panel = help_panel(lang, tok, rtl);

    let left_children: Vec<Element> = vec![heading, editor_panel, help_panel];

    // ----- Side summary ---------------------------------------------------
    let summary_children: Vec<Element> = vec![
        stat_row(sp.side_lines, lines.to_string(), tok.text, tok, rtl),
        stat_row(sp.side_chars, chars.to_string(), tok.text, tok, rtl),
        divider(tok),
        label()
            .line_height(1.4)
            .text(bidi(s.output_folder_label, rtl))
            .font_size(13.5)
            .font_weight(FontWeight::SEMI_BOLD)
            .color(tok.text)
            .width(Size::fill())
            .text_align(align)
            .into(),
        folder_path_box(lang, tok, rtl, ctx.folder, running),
        divider(tok),
        output_name_box(
            tok,
            rtl,
            sp.side_output,
            sp.output_file,
            Some(sp.output_hint),
        ),
    ];
    let side_summary = summary_card(tok, rtl, sp.side_title, summary_children);

    // ----- Action card ----------------------------------------------------
    let mut action_children: Vec<Element> = Vec::new();
    match &job_snapshot {
        LatexJob::Running { .. } => {
            action_children.push(live_status(
                rtl,
                vec![label()
                    .line_height(1.4)
                    .text(bidi(sp.running_label, rtl))
                    .font_size(15.)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(tok.text)
                    .width(Size::fill())
                    .text_align(align)
                    .into()],
            ));
        }
        LatexJob::Done {
            file, pages, bytes, ..
        } => {
            let size = format_size(*bytes, lang);
            let mut status: Vec<Element> = vec![
                result_box(
                    sp.success_title,
                    &sp.success_desc(file, *pages, &size),
                    tok.success_soft,
                    tok.success,
                    rtl,
                ),
                output_name_box(tok, rtl, sp.side_output, file, None),
            ];
            let preview_ctx = ctx;
            status.push(small_outline_button(
                sp.preview_button,
                *pages > 0,
                tok,
                rtl,
                false,
                move |_| open_preview(preview_ctx),
            ));
            action_children.push(live_status(rtl, status));
        }
        LatexJob::Cancelled => {
            action_children.push(live_status(
                rtl,
                vec![result_box(
                    sp.cancelled_title,
                    &sp.cancelled_desc(),
                    tok.warning_soft,
                    tok.warning,
                    rtl,
                )],
            ));
        }
        LatexJob::Failed {
            code,
            line,
            column,
            folder,
        } => {
            let detail = sp.error_message(code, *line, *column, folder.as_deref());
            action_children.push(live_status(
                rtl,
                vec![result_box(
                    sp.failed_title,
                    &detail,
                    tok.danger_soft,
                    tok.danger,
                    rtl,
                )],
            ));
        }
        LatexJob::Idle => {}
    }

    if running {
        let cancel_ctx = ctx;
        action_children.push(cancel_button(sp.cancel_button, tok, rtl, move |_| {
            cancel_compile(cancel_ctx)
        }));
    } else {
        let (hint_text, hint_color) = if source_snapshot.trim().is_empty() {
            (sp.hint_empty.to_owned(), tok.muted)
        } else if too_large {
            (sp.hint_too_large.to_owned(), tok.danger)
        } else if !has_folder {
            (s.output_missing.to_owned(), tok.muted)
        } else {
            (sp.hint_ready.to_owned(), tok.success)
        };
        action_children.push(
            label()
                .line_height(1.4)
                .text(bidi(&hint_text, rtl))
                .font_size(12.5)
                .color(hint_color)
                .width(Size::fill())
                .text_align(align)
                .into(),
        );
        let start_ctx = ctx;
        action_children.push(run_button(sp.button, can_run, tok, rtl, move |_| {
            start_compile(start_ctx, lang)
        }));
    }

    let side = side_column(
        tok,
        vec![side_summary, action_card(tok, rtl, action_children)],
    );
    screen_frame(rtl, left_children, side)
}

// ---------------------------------------------------------------------------
// Preview modal
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
enum PreviewLoad {
    Idle,
    Loading {
        page: u32,
        token: u64,
    },
    Loaded {
        page: u32,
        token: u64,
        handle: ImageHandle,
    },
    Failed {
        page: u32,
        token: u64,
        code: &'static str,
    },
}

#[derive(PartialEq)]
struct LatexPreviewModal {
    path: Arc<PathBuf>,
    page: u32,
    total: u32,
    lang: Lang,
    tok: Tokens,
    ctx: LatexCtx,
}

impl Component for LatexPreviewModal {
    fn render(&self) -> impl IntoElement {
        let lang = self.lang;
        let tok = self.tok;
        let rtl = lang.is_rtl();
        let sp = lang.latex();
        let ps = lang.preview();
        let page = self.page;
        let total = self.total;
        let ctx = self.ctx;
        let path = self.path.clone();

        let load = use_state(|| PreviewLoad::Idle);
        let title = sp.preview_title.to_owned();
        let load_deps = (page, path.clone());
        use_side_effect_with_deps(&load_deps, move |(next_page, next_path)| {
            let next_page = *next_page;
            let next_path = next_path.clone();
            let token = PREVIEW_TOKEN.fetch_add(1, Ordering::Relaxed);
            let mut state = load;
            state.set(PreviewLoad::Loading {
                page: next_page,
                token,
            });
            spawn(async move {
                let result = thread(move || {
                    thumbs::load_handle(next_path.as_path(), next_page, thumbs::LARGE_WIDTH)
                })
                .await;
                let mut state = load;
                let still_current = matches!(
                    &*state.peek(),
                    PreviewLoad::Loading { token: current, .. } if *current == token
                );
                if !still_current {
                    return;
                }
                match result {
                    Ok(handle) => state.set(PreviewLoad::Loaded {
                        page: next_page,
                        token,
                        handle,
                    }),
                    Err(code) => state.set(PreviewLoad::Failed {
                        page: next_page,
                        token,
                        code,
                    }),
                }
            });
        });

        let load_snapshot = load.read().clone();
        let current_for_page = match &load_snapshot {
            PreviewLoad::Idle => false,
            PreviewLoad::Loading { page: loaded, .. }
            | PreviewLoad::Loaded { page: loaded, .. }
            | PreviewLoad::Failed { page: loaded, .. } => *loaded == page,
        };

        let body_content: Element = if !current_for_page {
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .center()
                .vertical()
                .spacing(10.)
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&ps.large_loading(page), rtl))
                        .font_size(13.5)
                        .color(tok.muted),
                )
                .into()
        } else {
            match &load_snapshot {
                PreviewLoad::Idle | PreviewLoad::Loading { .. } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .vertical()
                    .spacing(10.)
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(&ps.large_loading(page), rtl))
                            .font_size(13.5)
                            .color(tok.muted),
                    )
                    .into(),
                PreviewLoad::Loaded { handle, .. } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .padding(Gaps::new(10., 10., 10., 10.))
                    .child(
                        image(handle.clone())
                            .width(Size::fill())
                            .height(Size::fill())
                            .sampling_mode(SamplingMode::Mitchell)
                            .aspect_ratio(AspectRatio::Min),
                    )
                    .into(),
                PreviewLoad::Failed { code, .. } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .vertical()
                    .spacing(6.)
                    .padding(Gaps::new(16., 16., 16., 16.))
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(ps.large_failed, rtl))
                            .font_size(14.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(tok.danger)
                            .text_align(TextAlign::Center),
                    )
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi_auto(&ps.failed_detail(code)))
                            .font_size(12.)
                            .color(tok.muted)
                            .text_align(TextAlign::Center),
                    )
                    .into(),
            }
        };

        let close_ctx = ctx;
        let close_button = thumbs::action_button(
            ps.close,
            ps.close.to_owned(),
            true,
            tok,
            rtl,
            true,
            move |_| close_preview(close_ctx),
        );

        let prev_ctx = ctx;
        let prev_enabled = page > 1;
        let prev_button = thumbs::action_button(
            ps.previous_page,
            ps.previous_page.to_owned(),
            prev_enabled,
            tok,
            rtl,
            false,
            move |_| preview_step(prev_ctx, -1),
        );
        let next_ctx = ctx;
        let next_enabled = page < total;
        let next_button = thumbs::action_button(
            ps.next_page,
            ps.next_page.to_owned(),
            next_enabled,
            tok,
            rtl,
            false,
            move |_| preview_step(next_ctx, 1),
        );

        let header = rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(10.)
            .children(order(
                vec![
                    label()
                        .line_height(1.4)
                        .text(bidi(&title, rtl))
                        .font_size(16.)
                        .font_weight(FontWeight::BOLD)
                        .color(tok.text)
                        .into(),
                    rect().width(Size::flex(1.)).into(),
                    label()
                        .line_height(1.4)
                        .text(bidi_auto(&format!("{page} / {total}")))
                        .font_size(14.)
                        .color(tok.muted)
                        .font_tabular()
                        .into(),
                    close_button,
                ],
                rtl,
            ));

        let viewport = rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .min_height(Size::px(0.))
            .overflow(Overflow::Clip)
            .corner_radius(12.)
            .background(tok.bg)
            .border(Border::new().fill(tok.border).width(1.))
            .child(body_content);

        let footer = rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .main_align(Alignment::Center)
            .spacing(10.)
            .children(order(vec![prev_button, next_button], rtl));

        let dialog = rect()
            .width(Size::px(840.))
            .height(Size::px(600.))
            .max_width(Size::window_percent(94.))
            .max_height(Size::window_percent(92.))
            .vertical()
            .content(Content::flex())
            .spacing(10.)
            .padding(Gaps::new(14., 14., 14., 14.))
            .corner_radius(16.)
            .background(tok.surface)
            .border(Border::new().fill(tok.border_strong).width(1.))
            .a11y_role(AccessibilityRole::Dialog)
            .a11y_alt(title)
            .a11y_builder(|node| {
                node.set_modal();
            })
            .child(header)
            .child(viewport)
            .child(footer);

        // Same global-overlay layout as the Pages preview modal.
        let backdrop_ctx = ctx;
        let backdrop = rect()
            .position(Position::new_global().top(0.).left(0.))
            .width(Size::window_percent(100.))
            .height(Size::window_percent(100.))
            .background(Color::from_rgb(0, 0, 0).with_a(120))
            .on_press(move |_| close_preview(backdrop_ctx));
        let centered = rect()
            .position(Position::new_global().top(0.).left(0.))
            .width(Size::window_percent(100.))
            .height(Size::window_percent(100.))
            .center()
            .child(dialog);

        rect()
            .layer(Layer::Overlay)
            .position(Position::new_global())
            .child(backdrop)
            .child(centered)
    }
}

/// The output preview modal while a page is open, if any.
pub fn preview_modal(lang: Lang, tok: Tokens, ctx: LatexCtx) -> Option<Element> {
    let job = ctx.job.read().clone();
    let (path, page, total) = preview_target(&job, *ctx.preview.read())?;
    Some(
        LatexPreviewModal {
            path,
            page,
            total,
            lang,
            tok,
            ctx,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn example_sources_compile_to_valid_pdfs() {
        for example in Example::ALL {
            let source = example.source();
            assert!(!source.trim().is_empty(), "{example:?}");
            assert!(can_compile(source), "{example:?}");
            let bytes = latex::compile_to_pdf(source, &no_cancel())
                .unwrap_or_else(|error| panic!("{example:?} failed to compile: {error}"));
            assert!(bytes.starts_with(b"%PDF-"), "{example:?}");
            assert!(bytes.len() > 1000, "{example:?}");
        }
    }

    #[test]
    fn examples_expose_localized_labels() {
        for example in Example::ALL {
            let ar = example.label(Lang::Ar.latex());
            let en = example.label(Lang::En.latex());
            assert!(!ar.is_empty() && !en.is_empty(), "{example:?}");
            assert_ne!(ar, en, "{example:?}");
        }
    }

    #[test]
    fn source_stats_count_lines_and_characters() {
        assert_eq!(source_stats(""), (0, 0));
        assert_eq!(source_stats("abc"), (1, 3));
        assert_eq!(source_stats("a\nbc\n"), (3, 5));
        assert_eq!(source_stats("α + β"), (1, 5));
    }

    #[test]
    fn readiness_checks_empty_whitespace_bom_and_size_limit() {
        assert!(!can_compile(""));
        assert!(!can_compile("  \n\t "));
        assert!(can_compile("x"));
        assert!(can_compile("\u{feff}x"));
        assert!(!can_compile("\u{feff}  "));
        let exact = "a".repeat(latex::MAX_SOURCE_BYTES);
        assert!(can_compile(&exact));
        assert!(!source_too_large(&exact));
        let over = "a".repeat(latex::MAX_SOURCE_BYTES + 1);
        assert!(source_too_large(&over));
        assert!(!can_compile(&over));
        let bom_over = format!("\u{feff}{over}");
        assert!(source_too_large(&bom_over));
        assert!(!can_compile(&bom_over));
    }

    #[test]
    fn engine_errors_map_to_translated_jobs_with_location() {
        let error = latex::compile_to_pdf("$x", &no_cancel()).expect_err("unbalanced math");
        assert_eq!(error.code(), LatexErrorCode::UnbalancedMath);
        let job = classify_failure(&error, Some("D:/out".to_owned()));
        match &job {
            LatexJob::Failed {
                code,
                line,
                column,
                folder,
            } => {
                assert_eq!(*code, "UNBALANCED_MATH");
                assert!(line.is_some(), "parser errors carry a line");
                assert!(column.is_some(), "parser errors carry a column");
                assert!(folder.is_none(), "only IO failures keep the folder");
                let ar = Lang::Ar
                    .latex()
                    .error_message(code, *line, *column, folder.as_deref());
                let en = Lang::En
                    .latex()
                    .error_message(code, *line, *column, folder.as_deref());
                assert!(ar.contains("السطر") && ar.contains("العمود"), "{ar}");
                assert!(en.contains("Line") && en.contains("column"), "{en}");
                assert_ne!(ar, en);
            }
            other => panic!("expected failure, got {other:?}"),
        }

        let empty = latex::compile_to_pdf("   ", &no_cancel()).expect_err("empty");
        let failed = classify_failure(&empty, None);
        match failed {
            LatexJob::Failed {
                code,
                line,
                column,
                folder,
            } => {
                assert_eq!(code, "EMPTY_INPUT");
                assert!(line.is_none() && column.is_none() && folder.is_none());
            }
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[test]
    fn cancellation_maps_to_cancelled_job() {
        let cancel = AtomicBool::new(true);
        let error = latex::compile_to_pdf("x", &cancel).expect_err("cancelled");
        assert_eq!(error.code(), LatexErrorCode::Cancelled);
        assert_eq!(classify_failure(&error, None), LatexJob::Cancelled);
    }

    #[test]
    fn io_failure_keeps_the_folder_for_translation() {
        let dir = std::env::temp_dir().join(format!(
            "freya-latex-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        // The parent directory is never created, so writing must fail with IO.
        let desired = dir.join("nested").join("latex.pdf");
        let error = latex::compile_to_file("x", &desired, &no_cancel())
            .expect_err("missing folder must fail");
        assert_eq!(error.code(), LatexErrorCode::Io);
        let job = classify_failure(&error, Some("D:/out".to_owned()));
        match job {
            LatexJob::Failed { code, folder, .. } => {
                assert_eq!(code, "IO");
                assert_eq!(folder.as_deref(), Some("D:/out"));
            }
            other => panic!("expected failure, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn done_job_reports_pages_size_and_name() {
        let job = done_from_path(PathBuf::from("C:/docs/لا يوجد.pdf"));
        match job {
            LatexJob::Done { file, pages, .. } => {
                assert_eq!(file, "لا يوجد.pdf");
                assert_eq!(pages, 0, "missing files cannot be inspected");
            }
            other => panic!("expected done, got {other:?}"),
        }
    }

    #[test]
    fn success_text_is_localized() {
        let ar = Lang::Ar.latex().success_desc("latex_1.pdf", 2, "12.0 KB");
        let en = Lang::En.latex().success_desc("latex_1.pdf", 2, "12.0 KB");
        assert!(ar.contains("latex_1.pdf") && ar.contains('2') && ar.contains("12.0 KB"));
        assert!(en.contains("latex_1.pdf") && en.contains("2 pages") && en.contains("12.0 KB"));
        let single = Lang::En.latex().success_desc("latex.pdf", 1, "1.0 KB");
        assert!(single.contains("1 page,"), "{single}");
        assert_eq!(Lang::Ar.latex().output_file, "latex.pdf");
        assert_eq!(Lang::En.latex().output_file, "latex.pdf");
    }

    #[test]
    fn preview_page_navigation_clamps_to_the_document() {
        assert_eq!(clamp_preview_page(1, -1, 3), 1);
        assert_eq!(clamp_preview_page(1, 1, 3), 2);
        assert_eq!(clamp_preview_page(2, 1, 3), 3);
        assert_eq!(clamp_preview_page(3, 1, 3), 3);
        assert_eq!(clamp_preview_page(1, 1, 0), 1);
    }

    #[test]
    fn preview_requires_a_done_job_and_valid_page() {
        let done = LatexJob::Done {
            file: "latex.pdf".to_owned(),
            path: PathBuf::from("C:/docs/latex.pdf"),
            pages: 2,
            bytes: 100,
        };
        assert!(preview_target(&done, Some(1)).is_some());
        assert!(preview_target(&done, Some(2)).is_some());
        assert!(preview_target(&done, Some(3)).is_none());
        assert!(preview_target(&done, Some(0)).is_none());
        assert!(preview_target(&done, None).is_none());
        assert!(preview_target(&LatexJob::Idle, Some(1)).is_none());
        assert!(preview_target(&LatexJob::Cancelled, Some(1)).is_none());
        let failed = LatexJob::Failed {
            code: "PDF_ERROR",
            line: None,
            column: None,
            folder: None,
        };
        assert!(preview_target(&failed, Some(1)).is_none());
        let empty = LatexJob::Done {
            file: "latex.pdf".to_owned(),
            path: PathBuf::from("C:/docs/latex.pdf"),
            pages: 0,
            bytes: 100,
        };
        assert!(preview_target(&empty, Some(1)).is_none());
    }
}

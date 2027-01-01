//! Native Pages screen (extract / rotate / delete): one PDF, three actions,
//! live range validation, rotation angle in the rotate mode, real `pdf-core`
//! page edits, and offline page thumbnails with selection and a large preview.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::prelude::*;
use pdf_core::{ErrorCode, PdfError};

use crate::compress::{base_name, suggested_file_name};
use crate::i18n::{bidi, bidi_auto, Lang};
use crate::model::{EntryStatus, FileEntry};
use crate::ranges::{self, RangeError};
use crate::theme::Tokens;
use crate::widgets::{
    action_card, cancel_button, cards_row, cta_button, folder_path_box, heading, input_field,
    output_name_box, panel_shell, run_button, screen_frame, segmented_row, side_column,
    small_outline_button, summary_card, text_input, OptionCard,
};
use crate::{
    cross_start, divider, empty_icon, error_file_name, has_pdf_ext, inspect_one, order,
    progress_bar, result_box, stat_row,
};

const PROGRESS_POLL_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PagesMode {
    Extract,
    Rotate,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SelectionError {
    Required,
    Range(RangeError),
    EmptyResult,
}

#[derive(Clone, PartialEq, Debug)]
pub enum PagesJob {
    Idle,
    Running {
        run_id: u64,
        done: u32,
        total: u32,
        fraction: f32,
    },
    Done {
        mode: PagesMode,
        output: String,
    },
    Cancelled,
    Failed {
        code: &'static str,
        file: Option<String>,
        folder: Option<String>,
    },
}

impl PagesJob {
    pub fn is_running(&self) -> bool {
        matches!(self, PagesJob::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct PagesCtx {
    pub entry: State<Option<FileEntry>>,
    pub mode: State<PagesMode>,
    pub ranges: State<String>,
    pub degrees: State<i32>,
    pub folder: State<Option<PathBuf>>,
    pub job: State<PagesJob>,
    pub busy: State<bool>,
    pub run_seq: State<u64>,
    pub next_id: State<u64>,
    pub notice: State<usize>,
    pub cancel: State<Option<Arc<AtomicBool>>>,
    /// Page shown in the large preview modal, if open.
    pub preview: State<Option<u32>>,
    /// Screen-reader announcement for thumbnail selection changes.
    pub announcement: State<String>,
    /// Whether Shift is currently held (Tracked from global key events so
    /// Shift-click range selection works even though press events carry no
    /// modifiers).
    pub shift: State<bool>,
    /// Last activated thumbnail, used as the anchor for Shift-click ranges.
    pub anchor: State<Option<u32>>,
}

struct PagesShared {
    done: u32,
    total: u32,
    result: Option<Result<(), PdfError>>,
}

fn lock_shared(shared: &Mutex<PagesShared>) -> std::sync::MutexGuard<'_, PagesShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Mirrors the shipped `validateSelection`: empty ranges mean "all pages" only
/// in rotate mode; extract/delete require a range; deleting every page is
/// rejected because the document must keep at least one page. Pages keep the
/// order and duplicates produced by the expression, like the shipped parser.
pub fn validate_selection(
    mode: PagesMode,
    raw: &str,
    page_count: u32,
) -> Result<Option<Vec<u32>>, SelectionError> {
    let normalized = ranges::normalize_range_text(raw);
    if mode == PagesMode::Rotate && normalized.is_empty() {
        return Ok(None);
    }
    if normalized.is_empty() {
        return Err(SelectionError::Required);
    }
    let parsed =
        ranges::parse_expression(&normalized, Some(page_count)).map_err(SelectionError::Range)?;
    let mut pages: Vec<u32> = Vec::new();
    for group in &parsed.groups {
        for page in group.start..=group.end {
            pages.push(page);
        }
    }
    if mode == PagesMode::Delete {
        let unique: HashSet<u32> = pages.iter().copied().collect();
        if unique.len() >= page_count as usize {
            return Err(SelectionError::EmptyResult);
        }
    }
    Ok(Some(pages))
}

pub fn unique_page_count(pages: &[u32]) -> usize {
    pages.iter().copied().collect::<HashSet<u32>>().len()
}

pub fn selection_error_text(lang: Lang, error: SelectionError) -> String {
    let sp = lang.pages();
    match error {
        SelectionError::Required => sp.val_required_pages.to_owned(),
        SelectionError::Range(err) => sp.syntax_error(err),
        SelectionError::EmptyResult => sp.val_empty_result.to_owned(),
    }
}

pub fn mode_suffix(mode: PagesMode, lang: Lang) -> &'static str {
    lang.pages().mode_suffix(mode)
}

pub fn suggested_output_name(base: &str, mode: PagesMode, lang: Lang) -> String {
    suggested_file_name(base, mode_suffix(mode, lang))
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn reset_job_if_idle(job: State<PagesJob>) {
    let mut job = job;
    if !matches!(&*job.peek(), PagesJob::Running { .. } | PagesJob::Idle) {
        job.set(PagesJob::Idle);
    }
}

// ---------------------------------------------------------------------------
// State handlers
// ---------------------------------------------------------------------------

fn set_entry(ctx: PagesCtx, path: Option<PathBuf>) {
    if *ctx.busy.peek() {
        return;
    }
    {
        let mut notice = ctx.notice;
        notice.set_if_modified(0);
    }
    {
        let mut preview = ctx.preview;
        preview.set_if_modified(None);
    }
    {
        let mut anchor = ctx.anchor;
        anchor.set_if_modified(None);
    }
    {
        let mut live = ctx.announcement;
        live.set_if_modified(String::new());
    }
    reset_job_if_idle(ctx.job);
    match path {
        None => {
            let mut entry = ctx.entry;
            entry.set(None);
        }
        Some(path) => {
            let id = *ctx.next_id.peek();
            {
                let mut next_id = ctx.next_id;
                next_id.set(id.saturating_add(1));
            }
            let mut entry_state = ctx.entry;
            entry_state.set(Some(FileEntry {
                id,
                name: file_name_of(&path),
                path: Some(path.clone()),
                pages: None,
                size: 0,
                status: EntryStatus::Inspecting,
            }));
            spawn_in_window(async move {
                let (status, pages, size) = thread(move || inspect_one(&path)).await;
                let mut guard = entry_state.write();
                if let Some(entry) = guard.as_mut().filter(|entry| entry.id == id) {
                    entry.status = status;
                    entry.pages = pages;
                    entry.size = size;
                }
            });
        }
    }
}

pub fn pick_file(ctx: PagesCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.pages();
    let picked = rfd::FileDialog::new()
        .set_title(sp.dialog_pick_title)
        .add_filter(sp.pdf_filter, &["pdf"])
        .pick_file();
    if let Some(path) = picked {
        set_entry(ctx, Some(path));
    }
}

pub fn add_dropped(paths: Vec<PathBuf>, ctx: PagesCtx) {
    if *ctx.busy.peek() || paths.is_empty() {
        return;
    }
    let first_pdf = paths.iter().find(|path| has_pdf_ext(path)).cloned();
    let ignored = paths.len().saturating_sub(usize::from(first_pdf.is_some()));
    {
        let mut notice = ctx.notice;
        notice.set_if_modified(ignored);
    }
    if let Some(path) = first_pdf {
        set_entry(ctx, Some(path));
    }
}

fn start_pages(ctx: PagesCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    {
        let mut preview = ctx.preview;
        preview.set_if_modified(None);
    }
    let Some(entry) = ctx.entry.peek().clone() else {
        return;
    };
    let (Some(input_path), Some(page_count)) = (entry.path.clone(), entry.pages) else {
        return;
    };
    if entry.status != EntryStatus::Ready {
        return;
    }
    let mode = *ctx.mode.peek();
    let selection = match validate_selection(mode, &ctx.ranges.peek(), page_count) {
        Ok(selection) => selection,
        Err(_) => return,
    };
    let Some(output_dir) = ctx.folder.peek().clone() else {
        return;
    };
    let folder_text = output_dir.display().to_string();
    if !output_dir.is_dir() {
        let mut job = ctx.job;
        job.set(PagesJob::Failed {
            code: ErrorCode::InvalidInput.as_str(),
            file: None,
            folder: Some(folder_text),
        });
        return;
    }
    let desired = output_dir.join(suggested_output_name(&base_name(&input_path), mode, lang));
    let output_path = match pdf_core::unique_output_path(&desired) {
        Ok(path) => path,
        Err(error) => {
            let mut job = ctx.job;
            job.set(PagesJob::Failed {
                code: error.code().as_str(),
                file: error_file_name(&error),
                folder: Some(folder_text),
            });
            return;
        }
    };
    let degrees = *ctx.degrees.peek();
    let run_id = ctx.run_seq.peek().saturating_add(1);
    {
        let mut run_seq = ctx.run_seq;
        run_seq.set(run_id);
    }
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut cancel_state = ctx.cancel;
        cancel_state.set(Some(cancel_flag.clone()));
    }
    {
        let mut busy = ctx.busy;
        busy.set(true);
    }
    {
        let mut job = ctx.job;
        job.set(PagesJob::Running {
            run_id,
            done: 0,
            total: 0,
            fraction: 0.0,
        });
    }

    let shared = Arc::new(Mutex::new(PagesShared {
        done: 0,
        total: 0,
        result: None,
    }));
    let worker_shared = shared.clone();
    let worker_cancel = cancel_flag.clone();
    let worker_output = output_path.clone();
    let spawned = std::thread::Builder::new()
        .name("freya-pages".to_owned())
        .spawn(move || {
            let progress = |current: u32, total: u32| {
                let mut guard = lock_shared(&worker_shared);
                guard.total = total;
                let done = current.min(total);
                if done > guard.done {
                    guard.done = done;
                }
            };
            let pages_opt = selection.as_deref();
            let result = match (mode, pages_opt) {
                (PagesMode::Extract, Some(pages)) => pdf_core::extract_pages(
                    &input_path,
                    pages,
                    &worker_output,
                    &progress,
                    &worker_cancel,
                ),
                (PagesMode::Extract, None) => Err(PdfError::InvalidInput {
                    reason: "pages are required",
                }),
                (PagesMode::Rotate, pages) => pdf_core::rotate_pages(
                    &input_path,
                    pages,
                    degrees,
                    &worker_output,
                    &progress,
                    &worker_cancel,
                ),
                (PagesMode::Delete, Some(pages)) => pdf_core::delete_pages(
                    &input_path,
                    pages,
                    &worker_output,
                    &progress,
                    &worker_cancel,
                ),
                (PagesMode::Delete, None) => Err(PdfError::InvalidInput {
                    reason: "pages are required",
                }),
            };
            lock_shared(&worker_shared).result = Some(result);
        });
    if spawned.is_err() {
        {
            let mut job = ctx.job;
            job.set(PagesJob::Failed {
                code: ErrorCode::Io.as_str(),
                file: None,
                folder: Some(folder_text),
            });
        }
        {
            let mut busy = ctx.busy;
            busy.set(false);
        }
        {
            let mut cancel_state = ctx.cancel;
            cancel_state.set(None);
        }
        return;
    }

    spawn_in_window(async move {
        let poll = Duration::from_millis(PROGRESS_POLL_MS);
        let mut job = ctx.job;
        let mut shown = (0u32, 0u32);
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                PagesJob::Running { run_id: id, .. } if *id == run_id
            );
            if !alive {
                return;
            }
            let (done, total, finished) = {
                let mut guard = lock_shared(&shared);
                (guard.done, guard.total, guard.result.take())
            };
            if let Some(result) = finished {
                match result {
                    Ok(()) => {
                        job.set(PagesJob::Done {
                            mode,
                            output: file_name_of(&output_path),
                        });
                    }
                    Err(PdfError::Cancelled) => {
                        job.set(PagesJob::Cancelled);
                    }
                    Err(error) => {
                        let code = error.code().as_str();
                        let file = error_file_name(&error);
                        let folder =
                            matches!(code, "IO" | "INVALID_INPUT").then(|| folder_text.clone());
                        job.set(PagesJob::Failed { code, file, folder });
                    }
                }
                let mut busy = ctx.busy;
                busy.set(false);
                let mut cancel_state = ctx.cancel;
                cancel_state.set(None);
                return;
            }
            if (done, total) != shown {
                shown = (done, total);
                let fraction = if total == 0 {
                    0.0
                } else {
                    (done as f32 / total as f32).clamp(0.0, 1.0)
                };
                job.set(PagesJob::Running {
                    run_id,
                    done,
                    total,
                    fraction,
                });
            }
        }
    });
}

pub fn cancel_pages(ctx: PagesCtx) {
    if !matches!(&*ctx.job.peek(), PagesJob::Running { .. }) {
        return;
    }
    if let Some(flag) = ctx.cancel.peek().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn label_block(tok: Tokens, rtl: bool, text: &str) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    label()
        .line_height(1.4)
        .text(bidi(text, rtl))
        .font_size(13.5)
        .font_weight(FontWeight::SEMI_BOLD)
        .color(tok.text)
        .width(Size::fill())
        .text_align(align)
        .into()
}

fn build_file_panel(
    entry: Option<&FileEntry>,
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    running: bool,
    drop_active: bool,
    ctx: PagesCtx,
) -> Element {
    let sp = lang.pages();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let header_extra: Option<Element> = entry.map(|_| {
        let pick_ctx = ctx;
        small_outline_button(sp.change, !running, tok, rtl, false, move |_| {
            pick_file(pick_ctx, lang)
        })
    });
    let body: Element = match entry {
        None => {
            let cta_ctx = ctx;
            let cta = cta_button(sp.drop_title, !running, tok, rtl, move |_| {
                pick_file(cta_ctx, lang)
            });
            rect()
                .width(Size::fill())
                .center()
                .vertical()
                .spacing(8.)
                .padding(Gaps::new(16., 16., 16., 16.))
                .corner_radius(12.)
                .background(if drop_active { tok.accent_soft } else { tok.bg })
                .border(
                    Border::new()
                        .fill(if drop_active {
                            tok.accent
                        } else {
                            tok.border_strong
                        })
                        .width(if drop_active { 2. } else { 1. }),
                )
                .child(empty_icon(tok))
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(sp.empty_title, rtl))
                        .font_size(18.)
                        .font_weight(FontWeight::BOLD)
                        .color(tok.text)
                        .width(Size::fill())
                        .text_align(TextAlign::Center),
                )
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(
                            if drop_active {
                                sp.drop_title
                            } else {
                                sp.empty_desc
                            },
                            rtl,
                        ))
                        .font_size(14.)
                        .color(tok.muted)
                        .width(Size::fill())
                        .text_align(TextAlign::Center),
                )
                .child(cta)
                .into()
        }
        Some(entry) => {
            let blocked = entry.is_blocked();
            let inspecting = entry.is_inspecting();
            let (badge_bg, badge_fg) = if blocked {
                (tok.danger, tok.accent_contrast)
            } else if inspecting {
                (tok.bg, tok.muted)
            } else {
                (tok.accent_soft, tok.accent)
            };
            let (meta, meta_color) = if entry.status == EntryStatus::Ready {
                (
                    lang.row_meta(entry.pages.unwrap_or(0), entry.size),
                    tok.muted,
                )
            } else {
                (lang.status_text(&entry.status).to_owned(), tok.danger)
            };
            let detail = lang.status_detail(&entry.status, &entry.name);
            let mut text_col = rect()
                .width(Size::flex(1.))
                .min_width(Size::px(0.))
                .vertical()
                .spacing(3.)
                .cross_align(cross_start(rtl))
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi_auto(&entry.name))
                        .font_size(15.)
                        .font_weight(FontWeight::MEDIUM)
                        .color(tok.text)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi_auto(&meta))
                        .font_size(12.5)
                        .color(meta_color)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );
            if let Some(detail) = detail {
                text_col = text_col.child(
                    label()
                        .line_height(1.4)
                        .text(bidi_auto(&detail))
                        .font_size(12.)
                        .color(tok.danger)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(2)
                        .text_overflow(TextOverflow::Ellipsis),
                );
            }
            let remove_ctx = ctx;
            let remove = small_outline_button(sp.remove, !running, tok, rtl, blocked, move |_| {
                set_entry(remove_ctx, None)
            });
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::flex())
                .cross_align(Alignment::Center)
                .spacing(12.)
                .padding(Gaps::new(11., 14., 11., 14.))
                .corner_radius(12.)
                .background(if blocked { tok.danger_soft } else { tok.bg })
                .border(
                    Border::new()
                        .fill(if drop_active {
                            tok.accent
                        } else if blocked {
                            tok.danger
                        } else {
                            tok.border
                        })
                        .width(if drop_active { 2. } else { 1. }),
                )
                .children(order(
                    vec![
                        rect()
                            .width(Size::px(36.))
                            .height(Size::px(34.))
                            .center()
                            .corner_radius(9.)
                            .background(badge_bg)
                            .child(
                                label()
                                    .line_height(1.4)
                                    .text("PDF")
                                    .font_size(10.5)
                                    .font_weight(FontWeight::BOLD)
                                    .color(badge_fg),
                            )
                            .into(),
                        text_col.into(),
                        remove,
                    ],
                    rtl,
                ))
                .into()
        }
    };
    panel_shell(tok, rtl, sp.file_title, header_extra, vec![body])
}

fn mode_panel(
    mode: PagesMode,
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    running: bool,
    ctx: PagesCtx,
) -> Element {
    let sp = lang.pages();
    let cards: Vec<OptionCard<PagesMode>> =
        [PagesMode::Extract, PagesMode::Rotate, PagesMode::Delete]
            .into_iter()
            .map(|value| {
                let selected = mode == value;
                let title = sp.mode_title(value);
                let desc = sp.mode_desc(value);
                OptionCard {
                    value,
                    selected,
                    enabled: !running,
                    title,
                    desc,
                    a11y_label: lang.option_a11y(title, Some(desc), selected),
                    tok,
                    rtl,
                    state: ctx.mode,
                }
            })
            .collect();
    panel_shell(tok, rtl, sp.mode_title, None, vec![cards_row(cards, rtl)])
}

fn fields_panel(
    mode: PagesMode,
    lang: Lang,
    tok: Tokens,
    running: bool,
    field_error: Option<String>,
    ctx: PagesCtx,
) -> Element {
    let rtl = lang.is_rtl();
    let degrees = *ctx.degrees.read();
    let sp = lang.pages();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let placeholder = match mode {
        PagesMode::Rotate => sp.ranges_placeholder_rotate,
        _ => sp.ranges_placeholder,
    };
    let invalid = field_error.is_some();
    let input = text_input(ctx.ranges, placeholder, !running, invalid, tok);
    let mut children: Vec<Element> = vec![input_field(
        tok,
        rtl,
        align,
        sp.field_label(mode),
        input,
        sp.field_hint(mode),
        field_error,
    )];
    if mode == PagesMode::Rotate {
        let options = [90, 180, 270]
            .into_iter()
            .map(|value| {
                let text = match value {
                    90 => sp.deg90,
                    180 => sp.deg180,
                    _ => sp.deg270,
                };
                (value, text, lang.option_a11y(text, None, degrees == value))
            })
            .collect();
        let degrees_block = rect()
            .width(Size::fill())
            .vertical()
            .spacing(6.)
            .cross_align(cross_start(rtl))
            .child(label_block(tok, rtl, sp.degrees_title))
            .child(segmented_row(
                options,
                degrees,
                !running,
                tok,
                rtl,
                ctx.degrees,
            ));
        children.push(degrees_block.into());
    }
    panel_shell(tok, rtl, sp.mode_title, None, children)
}

pub fn pages_screen(lang: Lang, tok: Tokens, drop_active: bool, ctx: PagesCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.pages();
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    let entry_snapshot = ctx.entry.read().clone();
    let mode = *ctx.mode.read();
    let ranges_text = ctx.ranges.read().clone();
    let folder_snapshot = ctx.folder.read().clone();
    let job_snapshot = ctx.job.read().clone();
    let ignored = *ctx.notice.read();
    let running = *ctx.busy.read() || job_snapshot.is_running();

    let page_count = entry_snapshot.as_ref().and_then(|entry| {
        if entry.status == EntryStatus::Ready {
            entry.pages
        } else {
            None
        }
    });
    let validation = page_count.map(|count| validate_selection(mode, &ranges_text, count));
    let field_error = validation
        .as_ref()
        .and_then(|result| result.as_ref().err().copied())
        .map(|error| selection_error_text(lang, error));
    let has_field_error = field_error.is_some();
    let has_folder = folder_snapshot.is_some();
    let can_run =
        !running && page_count.is_some() && matches!(validation, Some(Ok(_))) && has_folder;

    let (hint_text, hint_color) = if running {
        (String::new(), tok.muted)
    } else {
        match (&entry_snapshot, &validation) {
            (None, _) => (sp.empty_desc.to_owned(), tok.muted),
            (Some(entry), _) if entry.is_inspecting() => (sp.inspecting.to_owned(), tok.muted),
            (Some(_), _) if validation.is_none() => (sp.blocked.to_owned(), tok.danger),
            (Some(_), Some(Err(SelectionError::Required))) => {
                (sp.val_required_pages.to_owned(), tok.warning)
            }
            (Some(_), Some(Err(SelectionError::EmptyResult))) => {
                (sp.val_empty_result.to_owned(), tok.danger)
            }
            (Some(_), Some(Err(SelectionError::Range(err)))) => {
                (sp.syntax_error(*err), tok.warning)
            }
            (Some(_), Some(Ok(_))) if !has_folder => (s.output_missing.to_owned(), tok.muted),
            (Some(_), Some(Ok(_))) => (sp.hint_ready.to_owned(), tok.success),
            (Some(_), None) => (sp.blocked.to_owned(), tok.danger),
        }
    };

    let base = entry_snapshot
        .as_ref()
        .and_then(|entry| entry.path.as_deref())
        .map(base_name)
        .unwrap_or_default();
    let suggested = if entry_snapshot.is_some() && !base.is_empty() {
        suggested_output_name(&base, mode, lang)
    } else {
        String::new()
    };

    let pages_value = match (&entry_snapshot, page_count) {
        (_, Some(count)) => count.to_string(),
        (Some(entry), None) if entry.is_inspecting() => sp.inspecting.to_owned(),
        (Some(entry), None) => lang.status_text(&entry.status).to_owned(),
        (None, _) => "-".to_owned(),
    };
    let selected_value = match &validation {
        Some(Ok(None)) => sp.all_pages.to_owned(),
        Some(Ok(Some(pages))) => sp.selected_summary(unique_page_count(pages)),
        _ => "-".to_owned(),
    };

    let heading = heading(lang, tok, sp.title, sp.desc, sp.info_note);
    let file_panel = build_file_panel(
        entry_snapshot.as_ref(),
        lang,
        tok,
        rtl,
        running,
        drop_active,
        ctx,
    );
    let modes = mode_panel(mode, lang, tok, rtl, running, ctx);
    let degrees = *ctx.degrees.read();
    let thumbs_panel = crate::thumbs::thumbs_panel(
        lang,
        tok,
        rtl,
        entry_snapshot.as_ref(),
        page_count,
        mode,
        &ranges_text,
        degrees,
        running,
        ctx,
    );
    let fields = fields_panel(mode, lang, tok, running, field_error, ctx);

    let mut left_children: Vec<Element> = vec![heading, file_panel, modes, thumbs_panel, fields];
    if ignored > 0 {
        left_children.push(
            rect()
                .width(Size::fill())
                .padding(Gaps::new(8., 12., 8., 12.))
                .corner_radius(10.)
                .background(tok.warning_soft)
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&lang.ignored_notice(ignored), rtl))
                        .font_size(13.)
                        .color(tok.warning)
                        .width(Size::fill())
                        .text_align(align),
                )
                .into(),
        );
    }

    // ----- Side summary ---------------------------------------------------
    let summary_children: Vec<Element> = vec![
        stat_row(sp.side_pages, pages_value, tok.text, tok, rtl),
        stat_row(
            sp.side_selected,
            selected_value,
            if has_field_error {
                tok.muted
            } else {
                tok.accent
            },
            tok,
            rtl,
        ),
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
        output_name_box(tok, rtl, sp.side_output, &suggested, Some(sp.output_hint)),
    ];
    let side_summary = summary_card(tok, rtl, sp.side_title, summary_children);

    // ----- Action card ----------------------------------------------------
    let mut action_children: Vec<Element> = Vec::new();
    match &job_snapshot {
        PagesJob::Running {
            done,
            total,
            fraction,
            ..
        } => {
            let percent = (fraction * 100.).round().clamp(0., 100.) as u32;
            let mut progress = rect()
                .width(Size::fill())
                .vertical()
                .cross_align(cross_start(rtl))
                .spacing(7.)
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&sp.job_progress(percent), rtl))
                        .font_size(15.)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(tok.text)
                        .width(Size::fill())
                        .text_align(align)
                        .font_tabular(),
                )
                .child(progress_bar(*fraction, tok, rtl));
            if *total > 0 {
                progress = progress.child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&sp.job_step((*done).min(*total), *total), rtl))
                        .font_size(12.)
                        .color(tok.muted)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );
            }
            action_children.push(progress.into());
        }
        PagesJob::Done {
            mode: done_mode,
            output,
        } => {
            action_children.push(result_box(
                sp.mode_success(*done_mode),
                sp.success_message,
                tok.success_soft,
                tok.success,
                rtl,
            ));
            action_children.push(output_name_box(tok, rtl, sp.side_output, output, None));
        }
        PagesJob::Cancelled => {
            action_children.push(result_box(
                sp.cancelled_title,
                &sp.cancelled_desc(),
                tok.warning_soft,
                tok.warning,
                rtl,
            ));
        }
        PagesJob::Failed { code, file, folder } => {
            let detail = sp.failure_detail(
                code,
                file.as_deref().unwrap_or(""),
                folder.as_deref().unwrap_or(""),
            );
            action_children.push(result_box(
                sp.failed_title,
                &detail,
                tok.danger_soft,
                tok.danger,
                rtl,
            ));
        }
        PagesJob::Idle => {}
    }

    if running {
        let cancel_ctx = ctx;
        action_children.push(cancel_button(sp.cancel_button, tok, rtl, move |_| {
            cancel_pages(cancel_ctx)
        }));
    } else {
        if !hint_text.is_empty() {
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
        }
        let start_ctx = ctx;
        action_children.push(run_button(
            sp.mode_button(mode),
            can_run,
            tok,
            rtl,
            move |_| start_pages(start_ctx, lang),
        ));
    }

    let side = side_column(
        tok,
        vec![side_summary, action_card(tok, rtl, action_children)],
    );
    screen_frame(rtl, left_children, side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_requires_ranges_and_rejects_out_of_bounds() {
        assert_eq!(
            validate_selection(PagesMode::Extract, "   ", 10),
            Err(SelectionError::Required)
        );
        assert_eq!(
            validate_selection(PagesMode::Extract, "1-3,5", 10),
            Ok(Some(vec![1, 2, 3, 5]))
        );
        assert_eq!(
            validate_selection(PagesMode::Extract, "11", 10),
            Err(SelectionError::Range(RangeError::OutOfBounds {
                page: 11,
                page_count: 10
            }))
        );
        assert_eq!(
            validate_selection(PagesMode::Extract, "3-1", 10),
            Err(SelectionError::Range(RangeError::Order))
        );
        assert_eq!(
            validate_selection(PagesMode::Extract, "0", 10),
            Err(SelectionError::Range(RangeError::Zero))
        );
    }

    #[test]
    fn rotate_empty_means_all_pages_and_ranges_are_optional() {
        assert_eq!(validate_selection(PagesMode::Rotate, "", 7), Ok(None));
        assert_eq!(
            validate_selection(PagesMode::Rotate, " 2 , 4-5 ", 7),
            Ok(Some(vec![2, 4, 5]))
        );
        assert_eq!(
            validate_selection(PagesMode::Rotate, "9", 7),
            Err(SelectionError::Range(RangeError::OutOfBounds {
                page: 9,
                page_count: 7
            }))
        );
    }

    #[test]
    fn delete_requires_ranges_and_refuses_deleting_every_page() {
        assert_eq!(
            validate_selection(PagesMode::Delete, "", 4),
            Err(SelectionError::Required)
        );
        assert_eq!(
            validate_selection(PagesMode::Delete, "2", 4),
            Ok(Some(vec![2]))
        );
        assert_eq!(
            validate_selection(PagesMode::Delete, "1-4", 4),
            Err(SelectionError::EmptyResult)
        );
        assert_eq!(
            validate_selection(PagesMode::Delete, "1-2,2-3,4", 4),
            Err(SelectionError::EmptyResult)
        );
    }

    #[test]
    fn duplicates_are_preserved_and_counted_once_for_summary() {
        let pages = validate_selection(PagesMode::Extract, "2,2-3,2", 5)
            .ok()
            .flatten()
            .unwrap_or_default();
        assert_eq!(pages, vec![2, 2, 3, 2]);
        assert_eq!(unique_page_count(&pages), 2);
    }

    #[test]
    fn suffixes_and_suggested_names_follow_the_mode() {
        assert_eq!(mode_suffix(PagesMode::Extract, Lang::Ar), "مستخرج");
        assert_eq!(mode_suffix(PagesMode::Rotate, Lang::Ar), "مدور");
        assert_eq!(mode_suffix(PagesMode::Delete, Lang::En), "deleted");
        assert_eq!(
            suggested_output_name("تقرير 500", PagesMode::Extract, Lang::Ar),
            "تقرير 500_مستخرج.pdf"
        );
        assert_eq!(
            suggested_output_name("report", PagesMode::Rotate, Lang::En),
            "report_rotated.pdf"
        );
    }

    #[test]
    fn selection_error_texts_are_localized() {
        let out_of_bounds = selection_error_text(
            Lang::Ar,
            SelectionError::Range(RangeError::OutOfBounds {
                page: 12,
                page_count: 5,
            }),
        );
        assert!(out_of_bounds.contains("12"));
        assert_eq!(
            selection_error_text(Lang::En, SelectionError::Required),
            "Select at least one page."
        );
        assert_eq!(
            selection_error_text(Lang::En, SelectionError::EmptyResult),
            "All pages cannot be deleted; the document must keep at least one page."
        );
        let range = selection_error_text(Lang::En, SelectionError::Range(RangeError::Order));
        assert!(range.contains("start"));
    }

    #[test]
    fn failure_detail_texts_name_input_and_folder() {
        let locked = Lang::En
            .pages()
            .failure_detail("PASSWORD_PROTECTED", "locked.pdf", "");
        assert!(locked.contains("locked.pdf"));
        let folder = Lang::Ar.pages().failure_detail("IO", "x.pdf", "C:/مجلد");
        assert!(folder.contains("C:/مجلد"));
        let empty = Lang::En.pages().failure_detail("EMPTY_RESULT", "x.pdf", "");
        assert!(empty.contains("at least one page"));
        let other = Lang::En.pages().failure_detail("WEIRD", "x.pdf", "");
        assert!(other.contains("WEIRD"));
    }
}

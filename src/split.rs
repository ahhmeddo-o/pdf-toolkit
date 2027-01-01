//! Native Split screen: a
//! single PDF, three split methods, live range / pages-per-file validation and
//! a real split through `pdf-core` that writes the parts to the chosen folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freya::prelude::*;
use pdf_core::{ErrorCode, PdfError, SplitMode as CoreSplitMode};

use crate::i18n::{bidi, bidi_auto, Lang, SplitStrings};
use crate::model::{EntryStatus, FileEntry};
use crate::ranges::{self, PartPlan, PartRange, RangesError};
use crate::theme::Tokens;
use crate::widgets::layout_safe_input;
use crate::{
    cross_start, divider, empty_icon, has_pdf_ext, inspect_one, is_activation_press, order,
    outline_colors, progress_bar, result_box, stat_row,
};

const SIDE_WIDTH: f32 = 336.;
const PREVIEW_LIMIT: usize = 8;
const OUTPUT_NAME_LIMIT: usize = 4;
const PROGRESS_POLL_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SplitMode {
    Ranges,
    EveryN,
    EachPage,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SplitNotice {
    pub ignored: usize,
}

#[derive(Clone, PartialEq, Debug)]
pub enum SplitJob {
    Idle,
    Running {
        run_id: u64,
        parts_done: u64,
        parts_total: u64,
        current: PartRange,
        fraction: f32,
        pages_done: u64,
        pages_total: u64,
    },
    Done {
        parts: u64,
        pages: u64,
        elapsed_ms: u64,
        outputs: Vec<String>,
    },
    Cancelled {
        parts_done: u64,
        parts_total: u64,
        pages_done: u64,
        pages_total: u64,
    },
    Failed {
        code: &'static str,
    },
}

impl SplitJob {
    pub fn is_running(&self) -> bool {
        matches!(self, SplitJob::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct SplitCtx {
    pub entry: State<Option<FileEntry>>,
    pub mode: State<SplitMode>,
    pub ranges: State<String>,
    pub every_n: State<String>,
    pub folder: State<Option<PathBuf>>,
    pub job: State<SplitJob>,
    pub busy: State<bool>,
    pub run_seq: State<u64>,
    pub next_id: State<u64>,
    pub notice: State<Option<SplitNotice>>,
    pub cancel: State<Option<Arc<AtomicBool>>>,
}

/// Progress shared between the blocking split worker and the UI task.
struct SplitShared {
    pages_done: u64,
    result: Option<Result<Vec<PathBuf>, PdfError>>,
}

fn lock_shared(shared: &Mutex<SplitShared>) -> std::sync::MutexGuard<'_, SplitShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// State handlers
// ---------------------------------------------------------------------------

fn reset_job_if_idle(job: State<SplitJob>) {
    let mut job = job;
    if !matches!(&*job.peek(), SplitJob::Running { .. } | SplitJob::Idle) {
        job.set(SplitJob::Idle);
    }
}

pub fn pick_file(ctx: SplitCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.split();
    let picked = rfd::FileDialog::new()
        .set_title(sp.dialog_pick_title)
        .add_filter(sp.pdf_filter, &["pdf"])
        .pick_file();
    if let Some(path) = picked {
        set_entry(ctx, Some(path));
    }
}

fn set_entry(ctx: SplitCtx, path: Option<PathBuf>) {
    if *ctx.busy.peek() {
        return;
    }
    let mut notice = ctx.notice;
    notice.set_if_modified(None);
    match path {
        None => {
            let mut entry = ctx.entry;
            entry.set(None);
            reset_job_if_idle(ctx.job);
        }
        Some(path) => {
            let mut next = ctx.next_id;
            let id = *next.peek();
            next.set(id + 1);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let mut entry_state = ctx.entry;
            entry_state.set(Some(FileEntry {
                id,
                name,
                path: Some(path.clone()),
                pages: None,
                size: 0,
                status: EntryStatus::Inspecting,
            }));
            reset_job_if_idle(ctx.job);
            // Window-scoped: the Split screen unmounts when navigating away,
            // and `spawn` would cancel the task with it.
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

/// Mirror of the shipped Split `addPaths`: the first PDF wins and everything
/// else is reported as ignored.
pub fn add_dropped(paths: Vec<PathBuf>, ctx: SplitCtx) {
    if *ctx.busy.peek() || paths.is_empty() {
        return;
    }
    let first_pdf = paths.iter().find(|path| has_pdf_ext(path)).cloned();
    let ignored = paths.len().saturating_sub(usize::from(first_pdf.is_some()));
    if let Some(path) = first_pdf {
        set_entry(ctx, Some(path));
    }
    if ignored > 0 {
        let mut notice = ctx.notice;
        notice.set_if_modified(Some(SplitNotice { ignored }));
    }
}

pub fn pick_folder(ctx: SplitCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.split();
    let picked = rfd::FileDialog::new()
        .set_title(sp.dialog_folder_title)
        .pick_folder();
    if let Some(dir) = picked {
        let mut folder = ctx.folder;
        folder.set_if_modified(Some(dir));
    }
}

fn select_mode(ctx: SplitCtx, mode: SplitMode) {
    if *ctx.busy.peek() || *ctx.mode.peek() == mode {
        return;
    }
    let mut state = ctx.mode;
    state.set(mode);
    reset_job_if_idle(ctx.job);
}

fn start_split(ctx: SplitCtx) {
    if *ctx.busy.peek() {
        return;
    }
    let Some(entry) = ctx.entry.peek().clone() else {
        return;
    };
    if entry.status != EntryStatus::Ready {
        return;
    }
    let Some(page_count) = entry.pages.filter(|count| *count > 0) else {
        return;
    };
    let Some(output_dir) = ctx.folder.peek().clone() else {
        return;
    };
    let mode = *ctx.mode.peek();
    let (plan, core_mode) = match mode {
        SplitMode::Ranges => {
            let normalized = ranges::normalize_range_text(&ctx.ranges.peek());
            let Ok(parsed) = ranges::check_ranges(&normalized, Some(page_count)) else {
                return;
            };
            (
                PartPlan::from_parsed(&parsed),
                CoreSplitMode::ByRanges(normalized),
            )
        }
        SplitMode::EveryN => {
            let Ok(step) = ranges::parse_every_n(&ctx.every_n.peek()) else {
                return;
            };
            // The UI accepts values beyond u32; any step >= page count yields
            // one part, so clamping keeps the same output without overflowing.
            let bounded = step.min(u64::from(page_count));
            let effective = u32::try_from(bounded).unwrap_or(page_count);
            (
                PartPlan::EveryN { step, page_count },
                CoreSplitMode::EveryN(effective.max(1)),
            )
        }
        SplitMode::EachPage => (PartPlan::EachPage { page_count }, CoreSplitMode::EachPage),
    };
    let parts_total = plan.parts();
    let Some(first_part) = plan.part(0) else {
        return;
    };
    let pages_total = plan.total_pages();
    let Some(input_path) = entry.path.clone() else {
        return;
    };

    let run_id = *ctx.run_seq.peek() + 1;
    let mut run_seq = ctx.run_seq;
    run_seq.set(run_id);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut cancel_state = ctx.cancel;
    cancel_state.set(Some(cancel_flag.clone()));
    let started = Instant::now();
    let mut busy = ctx.busy;
    busy.set(true);
    let mut job = ctx.job;
    job.set(SplitJob::Running {
        run_id,
        parts_done: 0,
        parts_total,
        current: first_part,
        fraction: 0.0,
        pages_done: 0,
        pages_total,
    });

    let shared = Arc::new(Mutex::new(SplitShared {
        pages_done: 0,
        result: None,
    }));
    let worker_shared = shared.clone();
    let worker_cancel = cancel_flag.clone();
    let spawned = std::thread::Builder::new()
        .name("freya-split".to_owned())
        .spawn(move || {
            let progress = |current: u32, total: u32| {
                let mut guard = lock_shared(&worker_shared);
                let pages = u64::from(current.min(total));
                if pages > guard.pages_done {
                    guard.pages_done = pages;
                }
            };
            let result = pdf_core::split_pdf_to_dir(
                &input_path,
                core_mode,
                &output_dir,
                &progress,
                &worker_cancel,
            );
            lock_shared(&worker_shared).result = Some(result);
        });
    if spawned.is_err() {
        job.set(SplitJob::Failed {
            code: ErrorCode::Io.as_str(),
        });
        busy.set(false);
        cancel_state.set(None);
        return;
    }

    // Window-scoped so the split keeps running while the user is on another
    // screen (a component-scoped `spawn` is cancelled on unmount).
    spawn_in_window(async move {
        let poll = Duration::from_millis(PROGRESS_POLL_MS);
        let mut shown_pages = 0u64;
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                SplitJob::Running { run_id: id, .. } if *id == run_id
            );
            if !alive {
                return;
            }
            let (pages_done, finished) = {
                let mut guard = lock_shared(&shared);
                let pages = guard.pages_done;
                (pages, guard.result.take())
            };
            if let Some(result) = finished {
                let last_pages = pages_done.min(pages_total);
                match result {
                    Ok(paths) => {
                        let outputs: Vec<String> = paths
                            .iter()
                            .take(OUTPUT_NAME_LIMIT)
                            .map(|path| match path.file_name() {
                                Some(name) => name.to_string_lossy().into_owned(),
                                None => path.display().to_string(),
                            })
                            .collect();
                        job.set(SplitJob::Done {
                            parts: paths.len() as u64,
                            pages: pages_total,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            outputs,
                        });
                    }
                    Err(PdfError::Cancelled) => {
                        let (parts_done, _) = plan.progress_at(last_pages);
                        job.set(SplitJob::Cancelled {
                            parts_done,
                            parts_total,
                            pages_done: last_pages,
                            pages_total,
                        });
                    }
                    Err(error) => {
                        job.set(SplitJob::Failed {
                            code: error.code().as_str(),
                        });
                    }
                }
                busy.set(false);
                cancel_state.set(None);
                return;
            }
            let pages = pages_done.min(pages_total);
            if pages != shown_pages {
                shown_pages = pages;
                let (parts_done, current) = plan.progress_at(pages);
                let fraction = if pages_total == 0 {
                    0.0
                } else {
                    (pages as f32 / pages_total as f32).clamp(0.0, 1.0)
                };
                job.set(SplitJob::Running {
                    run_id,
                    parts_done,
                    parts_total,
                    current,
                    fraction,
                    pages_done: pages,
                    pages_total,
                });
            }
        }
    });
}

pub fn cancel_split(ctx: SplitCtx) {
    if !matches!(&*ctx.job.peek(), SplitJob::Running { .. }) {
        return;
    }
    let flag = match &*ctx.cancel.peek() {
        Some(flag) => flag.clone(),
        None => return,
    };
    flag.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn panel_shell(
    tok: Tokens,
    rtl: bool,
    title: &str,
    header_extra: Option<Element>,
    children: Vec<Element>,
) -> Element {
    let mut header_children: Vec<Element> = vec![label()
        .line_height(1.4)
        .text(bidi(title, rtl))
        .font_size(15.)
        .font_weight(FontWeight::SEMI_BOLD)
        .color(tok.text)
        .into()];
    if let Some(extra) = header_extra {
        header_children.push(extra);
    }
    let header = rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .children(order(header_children, rtl));
    rect()
        .width(Size::fill())
        .vertical()
        .content(Content::flex())
        .spacing(10.)
        .padding(Gaps::new(12., 16., 14., 16.))
        .corner_radius(14.)
        .background(tok.surface)
        .border(Border::new().fill(tok.border).width(1.))
        .child(header)
        .children(children)
        .into()
}

fn error_line(text: String, tok: Tokens, rtl: bool) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let mark = rect()
        .width(Size::px(15.))
        .height(Size::px(15.))
        .center()
        .corner_radius(99.)
        .background(tok.danger)
        .child(
            label()
                .line_height(1.4)
                .text("!")
                .font_size(10.)
                .font_weight(FontWeight::BOLD)
                .color(tok.accent_contrast),
        );
    let text = rect().width(Size::flex(1.)).min_width(Size::px(0.)).child(
        label()
            .line_height(1.4)
            .text(bidi(&text, rtl))
            .font_size(12.5)
            .color(tok.danger)
            .width(Size::fill())
            .text_align(align),
    );
    rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .children(order(vec![mark.into(), text.into()], rtl))
        .into()
}

// ---------------------------------------------------------------------------
// Mode choice card
// ---------------------------------------------------------------------------

#[derive(PartialEq)]
struct ChoiceCard {
    mode: SplitMode,
    selected: bool,
    enabled: bool,
    lang: Lang,
    tok: Tokens,
    ctx: SplitCtx,
}

impl Component for ChoiceCard {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let tok = self.tok;
        let rtl = self.lang.is_rtl();
        let sp = self.lang.split();
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let (title, desc) = match self.mode {
            SplitMode::Ranges => (sp.mode_ranges, sp.mode_ranges_desc),
            SplitMode::EveryN => (sp.mode_every_n, sp.mode_every_n_desc),
            SplitMode::EachPage => (sp.mode_each_page, sp.mode_each_page_desc),
        };
        let selected = self.selected;
        let enabled = self.enabled;
        let keyboard_focus = focus() == Focus::Keyboard;
        let is_hovered = enabled && *hovered.read();
        let bg = if selected {
            tok.accent_soft
        } else if is_hovered {
            tok.surface_hover
        } else {
            tok.surface
        };
        let border_fill = if keyboard_focus {
            tok.focus_ring
        } else if selected {
            tok.accent
        } else {
            tok.border
        };
        let border_width = if keyboard_focus || selected { 2. } else { 1. };
        let title_color = if !enabled {
            tok.muted
        } else if selected {
            tok.accent
        } else {
            tok.text
        };
        let desc_color = if enabled {
            tok.muted
        } else {
            tok.muted.with_a(140)
        };
        let dot = rect()
            .width(Size::px(18.))
            .height(Size::px(18.))
            .center()
            .corner_radius(99.)
            .border(
                Border::new()
                    .fill(if selected {
                        tok.accent
                    } else if enabled {
                        tok.border_strong
                    } else {
                        tok.border
                    })
                    .width(2.),
            )
            .maybe_child(selected.then(|| {
                rect()
                    .width(Size::px(8.))
                    .height(Size::px(8.))
                    .corner_radius(99.)
                    .background(tok.accent)
            }));
        let top_row = rect()
            .width(Size::fill())
            .horizontal()
            .cross_align(Alignment::Center)
            .content(Content::flex())
            .spacing(8.)
            .children(order(
                vec![
                    dot.into(),
                    rect()
                        .width(Size::flex(1.))
                        .min_width(Size::px(0.))
                        .child(
                            label()
                                .line_height(1.4)
                                .text(bidi(title, rtl))
                                .font_size(14.5)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(title_color)
                                .width(Size::fill())
                                .text_align(align)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .into(),
                ],
                rtl,
            ));
        let mode = self.mode;
        let ctx = self.ctx;
        rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .height(Size::px(100.))
            .vertical()
            .spacing(6.)
            .cross_align(cross_start(rtl))
            .padding(Gaps::new(11., 12., 11., 12.))
            .corner_radius(12.)
            .background(bg)
            .border(Border::new().fill(border_fill).width(border_width))
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::RadioButton)
            .a11y_alt(sp.mode_a11y(title, desc, selected))
            .a11y_enabled(enabled)
            .a11y_focusable(enabled)
            .cursor(if enabled {
                CursorIcon::Pointer
            } else {
                CursorIcon::NotAllowed
            })
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .on_all_press(move |e: Event<PressEventData>| {
                if !enabled || !is_activation_press(e.data()) {
                    return;
                }
                a11y_id.request_focus();
                e.stop_propagation();
                select_mode(ctx, mode);
            })
            .child(top_row)
            // Freya replaces a container's accessibility label with the value
            // of any direct label child, so keep the description one level down.
            .child(
                rect().width(Size::fill()).child(
                    label()
                        .line_height(1.4)
                        .text(bidi(desc, rtl))
                        .font_size(12.)
                        .color(desc_color)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(3)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
    }
}

// ---------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    None,
    Inspecting,
    Blocked,
    Ready(u32),
}

fn entry_kind(entry: Option<&FileEntry>) -> EntryKind {
    match entry {
        None => EntryKind::None,
        Some(entry) => match entry.status {
            EntryStatus::Inspecting => EntryKind::Inspecting,
            EntryStatus::Ready => match entry.pages {
                Some(count) if count > 0 => EntryKind::Ready(count),
                _ => EntryKind::Blocked,
            },
            _ => EntryKind::Blocked,
        },
    }
}

fn build_file_panel(
    entry: Option<&FileEntry>,
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    running: bool,
    drop_active: bool,
    ctx: SplitCtx,
) -> Element {
    let sp = lang.split();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let header_extra: Option<Element> = entry.map(|_| {
        let (fg, border) = if running {
            (tok.muted, tok.border)
        } else {
            (tok.text, tok.border_strong)
        };
        Button::new()
            .enabled(!running)
            .on_press(move |_| pick_file(ctx, lang))
            .theme_layout(
                ButtonLayoutThemePartial::new()
                    .height(Size::px(30.))
                    .padding(Gaps::new(4., 10., 4., 10.))
                    .corner_radius(8.),
            )
            .theme_colors(outline_colors(
                &tok,
                tok.surface,
                tok.surface_hover,
                border,
                fg,
            ))
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(sp.change, rtl))
                    .font_size(12.5)
                    .font_weight(FontWeight::MEDIUM),
            )
            .into()
    });

    let body: Element = match entry {
        None => {
            let cta_ctx = ctx;
            let cta = Button::new()
                .enabled(!running)
                .on_press(move |_| pick_file(cta_ctx, lang))
                .theme_layout(
                    ButtonLayoutThemePartial::new()
                        .height(Size::px(38.))
                        .padding(Gaps::new(8., 16., 8., 16.))
                        .corner_radius(9.),
                )
                .theme_colors(
                    ButtonColorsThemePartial::new()
                        .background(tok.accent)
                        .hover_background(tok.accent_strong)
                        .border_fill(Color::TRANSPARENT)
                        .focus_border_fill(tok.accent_contrast)
                        .color(tok.accent_contrast),
                )
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(sp.drop_title, rtl))
                        .font_size(14.)
                        .font_weight(FontWeight::SEMI_BOLD),
                );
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
                                sp.drop_now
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
            let meta = match entry.status {
                EntryStatus::Ready => (
                    lang.row_meta(entry.pages.unwrap_or(0), entry.size),
                    tok.muted,
                    None,
                ),
                EntryStatus::Inspecting => (sp.inspecting.to_owned(), tok.muted, None),
                EntryStatus::Protected => (
                    sp.status_protected.to_owned(),
                    tok.danger,
                    Some(sp.protected_detail(&entry.name)),
                ),
                EntryStatus::Corrupted => (
                    sp.status_corrupted.to_owned(),
                    tok.danger,
                    Some(sp.corrupted_detail(&entry.name)),
                ),
                EntryStatus::NotPdf => (
                    sp.status_not_pdf.to_owned(),
                    tok.danger,
                    Some(sp.not_pdf_detail(&entry.name)),
                ),
                EntryStatus::Missing => (sp.status_missing.to_owned(), tok.danger, None),
                EntryStatus::Io => (sp.status_io.to_owned(), tok.danger, None),
            };
            let text_col = rect()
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
                        .text(bidi_auto(&meta.0))
                        .font_size(12.5)
                        .color(meta.1)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );
            let text_col = match meta.2 {
                Some(detail) => text_col.child(
                    label()
                        .line_height(1.4)
                        .text(bidi_auto(&detail))
                        .font_size(12.)
                        .color(tok.danger)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(2)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
                None => text_col,
            };
            let remove_ctx = ctx;
            let (remove_fg, remove_border) = if running {
                (tok.muted, tok.border)
            } else {
                (if blocked { tok.danger } else { tok.text }, tok.border)
            };
            let remove = Button::new()
                .enabled(!running)
                .on_press(move |_| set_entry(remove_ctx, None))
                .theme_layout(
                    ButtonLayoutThemePartial::new()
                        .height(Size::px(32.))
                        .padding(Gaps::new(5., 12., 5., 12.))
                        .corner_radius(8.),
                )
                .theme_colors(outline_colors(
                    &tok,
                    tok.surface,
                    tok.danger_soft,
                    remove_border,
                    remove_fg,
                ))
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(sp.remove, rtl))
                        .font_size(13.)
                        .font_weight(FontWeight::MEDIUM),
                );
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
                        remove.into(),
                    ],
                    rtl,
                ))
                .into()
        }
    };

    panel_shell(tok, rtl, sp.file_title, header_extra, vec![body])
}

fn input_field(
    tok: Tokens,
    rtl: bool,
    align: TextAlign,
    label_text: &str,
    input: Input,
    hint: &str,
    error: Option<String>,
) -> Element {
    let mut field = rect()
        .width(Size::fill())
        .vertical()
        .spacing(5.)
        .cross_align(cross_start(rtl))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(13.5)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(input)
        .child(
            label()
                .line_height(1.4)
                .text(bidi(hint, rtl))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        );
    if let Some(message) = error {
        field = field.child(error_line(message, tok, rtl));
    }
    field.into()
}

fn part_row(
    index: u64,
    range: PartRange,
    sp: &'static SplitStrings,
    tok: Tokens,
    rtl: bool,
) -> Element {
    let badge = rect()
        .width(Size::px(30.))
        .height(Size::px(24.))
        .center()
        .corner_radius(6.)
        .background(tok.accent_soft)
        .child(
            label()
                .line_height(1.4)
                .text(index.to_string())
                .font_size(12.)
                .font_weight(FontWeight::BOLD)
                .color(tok.accent)
                .font_tabular(),
        );
    let title = label()
        .line_height(1.4)
        .text(bidi(&sp.part_title(index), rtl))
        .font_size(13.)
        .font_weight(FontWeight::SEMI_BOLD)
        .color(tok.text);
    let lead = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(8.)
        .children(order(vec![badge.into(), title.into()], rtl));
    let range_label = label()
        .line_height(1.4)
        .text(bidi(&sp.pages_range(range), rtl))
        .font_size(12.5)
        .color(tok.muted)
        .font_tabular();
    rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .padding(Gaps::new(6., 10., 6., 10.))
        .corner_radius(8.)
        .background(tok.bg)
        .children(order(vec![lead.into(), range_label.into()], rtl))
        .into()
}

fn failure_detail(sp: &SplitStrings, code: &str, file: &str, folder: &str) -> String {
    match code {
        "PASSWORD_PROTECTED" => sp.protected_detail(file),
        "CORRUPTED" => sp.corrupted_detail(file),
        "NOT_A_PDF" => sp.not_pdf_detail(file),
        "FILE_NOT_FOUND" => sp.missing_detail(file),
        "INVALID_RANGE" | "PAGE_OUT_OF_BOUNDS" => sp.invalid_ranges_detail(file),
        "INVALID_INPUT" | "IO" => sp.output_folder_detail(folder),
        other => sp.other_failure(other),
    }
}

fn outputs_box(
    outputs: &[String],
    total: u64,
    sp: &'static SplitStrings,
    tok: Tokens,
    rtl: bool,
    align: TextAlign,
) -> Element {
    let mut box_el = rect()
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
                .text(bidi(sp.outputs_label, rtl))
                .font_size(12.5)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        );
    for name in outputs {
        box_el = box_el.child(
            label()
                .line_height(1.4)
                .text(bidi_auto(name))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        );
    }
    let hidden = total.saturating_sub(outputs.len() as u64);
    if hidden > 0 {
        box_el = box_el.child(
            label()
                .line_height(1.4)
                .text(bidi(&sp.more_outputs(hidden), rtl))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        );
    }
    box_el.into()
}

pub fn split_screen(lang: Lang, tok: Tokens, drop_active: bool, ctx: SplitCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.split();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    let entry_snapshot = ctx.entry.read().clone();
    let mode = *ctx.mode.read();
    let ranges_text = ctx.ranges.read().clone();
    let every_n_text = ctx.every_n.read().clone();
    let folder_snapshot = ctx.folder.read().clone();
    let job_snapshot = ctx.job.read().clone();
    let running = *ctx.busy.read() || job_snapshot.is_running();
    let notice = *ctx.notice.read();

    let kind = entry_kind(entry_snapshot.as_ref());
    let ranges_norm = ranges::normalize_range_text(&ranges_text);
    let ranges_checked = match kind {
        EntryKind::Ready(count) => Some(ranges::check_ranges(&ranges_norm, Some(count))),
        _ => None,
    };
    let every_n_checked = ranges::parse_every_n(&every_n_text);

    let range_field_error: Option<String> = match (&ranges_checked, kind) {
        (Some(Err(RangesError::Parse(err))), EntryKind::Ready(_)) if !ranges_norm.is_empty() => {
            Some(sp.syntax_error(*err))
        }
        _ => None,
    };
    let every_n_invalid = every_n_checked.is_err();
    let every_n_field_error: Option<String> =
        if mode == SplitMode::EveryN && !every_n_text.trim().is_empty() && every_n_invalid {
            Some(sp.every_n_error())
        } else {
            None
        };

    let estimate: Option<u64> = match (kind, mode) {
        (EntryKind::Ready(_), SplitMode::Ranges) => match &ranges_checked {
            Some(Ok(parsed)) => Some(parsed.groups.len() as u64),
            _ => None,
        },
        (EntryKind::Ready(count), SplitMode::EveryN) => every_n_checked
            .as_ref()
            .ok()
            .map(|step| ranges::every_n_parts(count, *step)),
        (EntryKind::Ready(count), SplitMode::EachPage) => Some(u64::from(count)),
        _ => None,
    };

    let (can_split, hint_text, hint_color) = if running {
        (false, String::new(), tok.muted)
    } else {
        let blocked_hint = match kind {
            EntryKind::None => Some((false, sp.empty_desc.to_owned(), tok.muted)),
            EntryKind::Inspecting => Some((false, sp.inspecting.to_owned(), tok.muted)),
            EntryKind::Blocked => Some((false, sp.blocked.to_owned(), tok.danger)),
            EntryKind::Ready(_) => None,
        };
        if let Some(found) = blocked_hint {
            found
        } else {
            let validation_error: Option<String> = match mode {
                SplitMode::Ranges => match &ranges_checked {
                    Some(Err(err)) => Some(sp.range_error(*err)),
                    _ => None,
                },
                SplitMode::EveryN => {
                    if every_n_invalid {
                        Some(sp.every_n_error())
                    } else {
                        None
                    }
                }
                SplitMode::EachPage => None,
            };
            if let Some(error) = validation_error {
                (false, error, tok.danger)
            } else if folder_snapshot.is_none() {
                (false, sp.output_missing.to_owned(), tok.muted)
            } else {
                (true, sp.hint_ready.to_owned(), tok.success)
            }
        }
    };

    // ----- Heading --------------------------------------------------------
    let heading = rect()
        .width(Size::fill())
        .vertical()
        .spacing(3.)
        .cross_align(cross_start(rtl))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.title, rtl))
                .font_size(26.)
                .font_weight(FontWeight::BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.desc, rtl))
                .font_size(15.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.info_note, rtl))
                .font_size(12.)
                .color(tok.accent)
                .width(Size::fill())
                .text_align(align)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        );

    // ----- Notice bar -----------------------------------------------------
    let notice_bar: Option<Element> = notice.filter(|n| n.ignored > 0).map(|n| {
        rect()
            .width(Size::fill())
            .padding(Gaps::new(8., 12., 8., 12.))
            .corner_radius(10.)
            .background(tok.warning_soft)
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(&sp.unsupported(n.ignored), rtl))
                    .font_size(13.)
                    .color(tok.warning)
                    .width(Size::fill())
                    .text_align(align),
            )
            .into()
    });

    // ----- File panel -----------------------------------------------------
    let file_panel = build_file_panel(
        entry_snapshot.as_ref(),
        lang,
        tok,
        rtl,
        running,
        drop_active,
        ctx,
    );

    // ----- Mode panel -----------------------------------------------------
    let cards = rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .spacing(10.)
        .children(order(
            vec![
                ChoiceCard {
                    mode: SplitMode::Ranges,
                    selected: mode == SplitMode::Ranges,
                    enabled: !running,
                    lang,
                    tok,
                    ctx,
                }
                .into(),
                ChoiceCard {
                    mode: SplitMode::EveryN,
                    selected: mode == SplitMode::EveryN,
                    enabled: !running,
                    lang,
                    tok,
                    ctx,
                }
                .into(),
                ChoiceCard {
                    mode: SplitMode::EachPage,
                    selected: mode == SplitMode::EachPage,
                    enabled: !running,
                    lang,
                    tok,
                    ctx,
                }
                .into(),
            ],
            rtl,
        ));

    let mut mode_children: Vec<Element> = vec![cards.into()];
    match mode {
        SplitMode::Ranges => {
            let invalid = range_field_error.is_some();
            let input = Input::new(ctx.ranges)
                .placeholder(sp.ranges_placeholder)
                .enabled(!running)
                .width(Size::fill())
                .height(Size::px(42.))
                .text_align(TextAlign::Left)
                .theme_layout(
                    InputLayoutThemePartial::new()
                        .corner_radius(10.)
                        .padding(Gaps::new(9., 12., 9., 12.)),
                )
                .theme_colors(
                    InputColorsThemePartial::new()
                        .background(tok.surface)
                        .focus_background(tok.surface)
                        .border_fill(if invalid {
                            tok.danger
                        } else {
                            tok.border_strong
                        })
                        .focus_border_fill(if invalid { tok.danger } else { tok.accent })
                        .color(tok.text)
                        .placeholder_color(tok.muted.with_a(150)),
                );
            let input = layout_safe_input(input, ctx.ranges, false);
            mode_children.push(input_field(
                tok,
                rtl,
                align,
                sp.ranges_label,
                input,
                sp.ranges_hint,
                range_field_error,
            ));
        }
        SplitMode::EveryN => {
            let invalid = every_n_field_error.is_some();
            let input = Input::new(ctx.every_n)
                .placeholder(sp.every_n_placeholder)
                .enabled(!running)
                .width(Size::fill())
                .height(Size::px(42.))
                .text_align(TextAlign::Left)
                .theme_layout(
                    InputLayoutThemePartial::new()
                        .corner_radius(10.)
                        .padding(Gaps::new(9., 12., 9., 12.)),
                )
                .theme_colors(
                    InputColorsThemePartial::new()
                        .background(tok.surface)
                        .focus_background(tok.surface)
                        .border_fill(if invalid {
                            tok.danger
                        } else {
                            tok.border_strong
                        })
                        .focus_border_fill(if invalid { tok.danger } else { tok.accent })
                        .color(tok.text)
                        .placeholder_color(tok.muted.with_a(150)),
                );
            let input = layout_safe_input(input, ctx.every_n, false);
            mode_children.push(input_field(
                tok,
                rtl,
                align,
                sp.every_n_label,
                input,
                sp.output_hint,
                every_n_field_error,
            ));
        }
        SplitMode::EachPage => {}
    }
    let mode_panel = panel_shell(tok, rtl, sp.mode_title, None, mode_children);

    // ----- Preview panel (ranges mode only, mirrors the shipped tab) ------
    let preview_panel: Option<Element> =
        if mode == SplitMode::Ranges && matches!(kind, EntryKind::Ready(_)) {
            let mut preview_children: Vec<Element> = vec![label()
                .line_height(1.4)
                .text(bidi(sp.preview_hint, rtl))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align)
                .into()];
            let mut header_extra: Option<Element> = None;
            match &ranges_checked {
                Some(Ok(parsed)) if !parsed.groups.is_empty() => {
                    header_extra = Some(
                        label()
                            .line_height(1.4)
                            .text(bidi(&sp.preview_parts(parsed.groups.len() as u64), rtl))
                            .font_size(12.5)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(tok.accent)
                            .font_tabular()
                            .into(),
                    );
                    for (index, group) in parsed.groups.iter().take(PREVIEW_LIMIT).enumerate() {
                        preview_children.push(part_row(index as u64 + 1, *group, sp, tok, rtl));
                    }
                    let hidden = parsed.groups.len().saturating_sub(PREVIEW_LIMIT) as u64;
                    if hidden > 0 {
                        preview_children.push(
                            label()
                                .line_height(1.4)
                                .text(bidi(&sp.more_parts(hidden), rtl))
                                .font_size(12.)
                                .color(tok.muted)
                                .width(Size::fill())
                                .text_align(align)
                                .into(),
                        );
                    }
                }
                _ => {
                    preview_children.push(
                        label()
                            .line_height(1.4)
                            .text(bidi(sp.preview_invalid, rtl))
                            .font_size(13.)
                            .color(tok.muted)
                            .width(Size::fill())
                            .text_align(align)
                            .into(),
                    );
                }
            }
            Some(panel_shell(
                tok,
                rtl,
                sp.preview_title,
                header_extra,
                preview_children,
            ))
        } else {
            None
        };

    // ----- Left column (scrolls when the window is short) -----------------
    let mut left_children: Vec<Element> = vec![heading.into()];
    if let Some(bar) = notice_bar {
        left_children.push(bar);
    }
    left_children.push(file_panel);
    left_children.push(mode_panel);
    if let Some(preview) = preview_panel {
        left_children.push(preview);
    }
    let left_scroll = ScrollView::new()
        .width(Size::fill())
        .height(Size::flex(1.))
        .show_scrollbar(true)
        .auto_hide_scrollbars(true)
        .child(
            rect()
                .width(Size::fill())
                .vertical()
                .spacing(12.)
                .cross_align(cross_start(rtl))
                .padding(Gaps::new(0., 0., 10., 0.))
                .children(left_children),
        );
    let left_col = rect()
        .width(Size::flex(1.))
        .min_width(Size::px(0.))
        .height(Size::fill())
        .vertical()
        .content(Content::flex())
        .child(left_scroll);

    // ----- Side column ----------------------------------------------------
    let (page_value, parts_value) = match kind {
        EntryKind::Ready(count) => (
            count.to_string(),
            estimate
                .map(|parts| parts.to_string())
                .unwrap_or_else(|| "-".to_owned()),
        ),
        _ => ("-".to_owned(), "-".to_owned()),
    };
    let folder_text = folder_snapshot
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| sp.not_set.to_owned());
    let has_folder = folder_snapshot.is_some();
    let folder_ctx = ctx;
    let (choose_fg, choose_border) = if running {
        (tok.muted, tok.border)
    } else {
        (tok.text, tok.border_strong)
    };
    let choose_btn = Button::new()
        .enabled(!running)
        .on_press(move |_| pick_folder(folder_ctx, lang))
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(32.))
                .padding(Gaps::new(5., 10., 5., 10.))
                .corner_radius(8.),
        )
        .theme_colors(outline_colors(
            &tok,
            tok.surface,
            tok.surface_hover,
            choose_border,
            choose_fg,
        ))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(
                    if has_folder {
                        sp.change
                    } else {
                        sp.choose_folder
                    },
                    rtl,
                ))
                .font_size(12.5)
                .font_weight(FontWeight::MEDIUM),
        );
    let path_box = rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .cross_align(Alignment::Center)
        .spacing(8.)
        .padding(Gaps::new(8., 10., 8., 10.))
        .corner_radius(9.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .children(order(
            vec![
                rect()
                    .width(Size::flex(1.))
                    .min_width(Size::px(0.))
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi_auto(&folder_text))
                            .font_size(13.)
                            .color(if has_folder { tok.text } else { tok.muted })
                            .width(Size::fill())
                            .text_align(align)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .into(),
                choose_btn.into(),
            ],
            rtl,
        ));

    let mut summary_card = rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(4.)
        .padding(Gaps::new(11., 16., 11., 16.))
        .corner_radius(14.)
        .background(tok.surface)
        .border(Border::new().fill(tok.border).width(1.))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.side_title, rtl))
                .font_size(16.)
                .font_weight(FontWeight::BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(divider(tok))
        .child(stat_row(sp.side_pages, page_value, tok.text, tok, rtl))
        .child(stat_row(
            sp.side_parts,
            parts_value,
            if estimate.is_some() {
                tok.accent
            } else {
                tok.text
            },
            tok,
            rtl,
        ))
        .child(divider(tok))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.output_folder, rtl))
                .font_size(13.5)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(path_box);
    if let Some(parts) = estimate {
        summary_card = summary_card.child(
            label()
                .line_height(1.4)
                .text(bidi(&sp.estimate(parts), rtl))
                .font_size(12.5)
                .font_weight(FontWeight::MEDIUM)
                .color(tok.accent)
                .width(Size::fill())
                .text_align(align),
        );
    }

    let mut action_children: Vec<Element> = Vec::new();
    match &job_snapshot {
        SplitJob::Running {
            parts_done,
            parts_total,
            current,
            fraction,
            ..
        } => {
            let percent = (fraction * 100.).round().clamp(0., 100.) as u32;
            let step_text = sp.job_step((*parts_done).max(1), *parts_total, *current);
            action_children.push(
                rect()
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
                    .child(progress_bar(*fraction, tok, rtl))
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(&step_text, rtl))
                            .font_size(12.)
                            .color(tok.muted)
                            .width(Size::fill())
                            .text_align(align)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .into(),
            );
        }
        SplitJob::Done { parts, outputs, .. } => {
            action_children.push(result_box(
                sp.success_title,
                &sp.success_message(*parts),
                tok.success_soft,
                tok.success,
                rtl,
            ));
            action_children.push(outputs_box(outputs, *parts, sp, tok, rtl, align));
        }
        SplitJob::Cancelled {
            parts_done,
            parts_total,
            pages_done,
            pages_total,
        } => {
            action_children.push(result_box(
                sp.cancelled_title,
                &sp.cancelled_desc(*parts_done, *parts_total, *pages_done, *pages_total),
                tok.warning_soft,
                tok.warning,
                rtl,
            ));
        }
        SplitJob::Failed { code } => {
            let file = entry_snapshot
                .as_ref()
                .map(|entry| entry.name.as_str())
                .unwrap_or("");
            let folder = folder_snapshot
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            action_children.push(result_box(
                sp.failed_title,
                &failure_detail(sp, code, file, &folder),
                tok.danger_soft,
                tok.danger,
                rtl,
            ));
        }
        SplitJob::Idle => {}
    }

    if running {
        let cancel_ctx = ctx;
        action_children.push(
            Button::new()
                .on_press(move |_| cancel_split(cancel_ctx))
                .theme_layout(
                    ButtonLayoutThemePartial::new()
                        .width(Size::fill())
                        .height(Size::px(44.))
                        .padding(Gaps::new(10., 16., 10., 16.))
                        .corner_radius(11.),
                )
                .theme_colors(outline_colors(
                    &tok,
                    tok.surface,
                    tok.danger_soft,
                    tok.danger,
                    tok.danger,
                ))
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(sp.cancel_button, rtl))
                        .font_size(15.)
                        .font_weight(FontWeight::SEMI_BOLD),
                )
                .into(),
        );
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
        let (split_bg, split_hover, split_fg) = if can_split {
            (tok.accent, tok.accent_strong, tok.accent_contrast)
        } else {
            (tok.border, tok.border, tok.muted)
        };
        let start_ctx = ctx;
        action_children.push(
            Button::new()
                .enabled(can_split)
                .on_press(move |_| start_split(start_ctx))
                .theme_layout(
                    ButtonLayoutThemePartial::new()
                        .width(Size::fill())
                        .height(Size::px(44.))
                        .padding(Gaps::new(9., 16., 9., 16.))
                        .corner_radius(11.),
                )
                .theme_colors(
                    ButtonColorsThemePartial::new()
                        .background(split_bg)
                        .hover_background(split_hover)
                        .border_fill(Color::TRANSPARENT)
                        .focus_border_fill(tok.accent_contrast)
                        .color(split_fg),
                )
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(sp.button, rtl))
                        .font_size(16.)
                        .font_weight(FontWeight::BOLD),
                )
                .into(),
        );
    }

    let action_card = rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(6.)
        .padding(Gaps::new(11., 16., 11., 16.))
        .corner_radius(14.)
        .background(tok.surface)
        .border(Border::new().fill(tok.border).width(1.))
        .children(action_children);

    let side_col = rect()
        .width(Size::px(SIDE_WIDTH))
        .min_width(Size::px(SIDE_WIDTH))
        .height(Size::fill())
        .vertical()
        .spacing(12.)
        .cross_align(Alignment::Start)
        .child(summary_card)
        .child(action_card);

    rect()
        .width(Size::fill())
        .height(Size::fill())
        .horizontal()
        .content(Content::flex())
        .spacing(18.)
        .padding(Gaps::new(20., 24., 20., 24.))
        .children(order(vec![left_col.into(), side_col.into()], rtl))
        .into()
}

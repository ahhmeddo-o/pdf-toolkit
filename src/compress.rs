//! Native Compress screen:
//! one PDF, three compression levels, and a real compression run through
//! `pdf-core` that writes a smaller copy (or keeps the original when it is
//! already as small as it can be).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::prelude::*;
use pdf_core::{CompressLevel as CoreLevel, CompressReport, ErrorCode, PdfError};

use crate::i18n::{bidi, bidi_auto, format_size, Lang};
use crate::model::{EntryStatus, FileEntry};
use crate::theme::Tokens;
use crate::widgets::{
    action_card, cancel_button, cards_row, cta_button, folder_path_box, heading, output_name_box,
    panel_shell, run_button, screen_frame, side_column, small_outline_button, summary_card,
    OptionCard,
};
use crate::{
    cross_start, divider, empty_icon, error_file_name, has_pdf_ext, inspect_one, order,
    progress_bar, result_box, stat_row,
};

const PROGRESS_POLL_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Light,
    Medium,
    Strong,
}

impl Level {
    const fn core(self) -> CoreLevel {
        match self {
            Level::Light => CoreLevel::Light,
            Level::Medium => CoreLevel::Medium,
            Level::Strong => CoreLevel::Strong,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum CompressJob {
    Idle,
    Running {
        run_id: u64,
        done: u32,
        total: u32,
        fraction: f32,
    },
    Done {
        report: CompressReport,
        output: Option<String>,
    },
    Cancelled,
    Failed {
        code: &'static str,
        file: Option<String>,
        folder: Option<String>,
    },
}

impl CompressJob {
    pub fn is_running(&self) -> bool {
        matches!(self, CompressJob::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct CompressCtx {
    pub entry: State<Option<FileEntry>>,
    pub level: State<Level>,
    pub folder: State<Option<PathBuf>>,
    pub job: State<CompressJob>,
    pub busy: State<bool>,
    pub run_seq: State<u64>,
    pub next_id: State<u64>,
    pub notice: State<usize>,
    pub cancel: State<Option<Arc<AtomicBool>>>,
}

struct CompressShared {
    done: u32,
    total: u32,
    result: Option<Result<CompressReport, PdfError>>,
}

fn lock_shared(shared: &Mutex<CompressShared>) -> std::sync::MutexGuard<'_, CompressShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn reset_job_if_idle(job: State<CompressJob>) {
    let mut job = job;
    if !matches!(
        &*job.peek(),
        CompressJob::Running { .. } | CompressJob::Idle
    ) {
        job.set(CompressJob::Idle);
    }
}

/// File stem used in suggested output names, mirroring `baseName`.
pub fn base_name(path: &Path) -> String {
    match path.file_stem().and_then(|stem| stem.to_str()) {
        Some(stem) if !stem.is_empty() => stem.to_owned(),
        _ => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "document".to_owned()),
    }
}

pub fn suggested_file_name(base: &str, suffix: &str) -> String {
    let stem = if base.is_empty() { "document" } else { base };
    format!("{stem}_{suffix}.pdf")
}

/// Extracts the plain file name from `path` without ever panicking.
fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

// ---------------------------------------------------------------------------
// State handlers
// ---------------------------------------------------------------------------

pub fn pick_file(ctx: CompressCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.compress();
    let picked = rfd::FileDialog::new()
        .set_title(sp.dialog_pick_title)
        .add_filter(sp.pdf_filter, &["pdf"])
        .pick_file();
    if let Some(path) = picked {
        set_entry(ctx, Some(path));
    }
}

fn set_entry(ctx: CompressCtx, path: Option<PathBuf>) {
    if *ctx.busy.peek() {
        return;
    }
    let mut notice = ctx.notice;
    notice.set_if_modified(0);
    reset_job_if_idle(ctx.job);
    match path {
        None => {
            let mut entry = ctx.entry;
            entry.set(None);
        }
        Some(path) => {
            let id = *ctx.next_id.peek();
            let mut next_id = ctx.next_id;
            next_id.set(id.saturating_add(1));
            let mut entry_state = ctx.entry;
            entry_state.set(Some(FileEntry {
                id,
                name: file_name_of(&path),
                path: Some(path.clone()),
                pages: None,
                size: 0,
                status: EntryStatus::Inspecting,
            }));
            // Window-scoped so inspection finishes even if the screen is left.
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

pub fn add_dropped(paths: Vec<PathBuf>, ctx: CompressCtx) {
    if *ctx.busy.peek() || paths.is_empty() {
        return;
    }
    let first_pdf = paths.iter().find(|path| has_pdf_ext(path)).cloned();
    let ignored = paths.len().saturating_sub(usize::from(first_pdf.is_some()));
    let mut notice = ctx.notice;
    notice.set_if_modified(ignored);
    if let Some(path) = first_pdf {
        set_entry(ctx, Some(path));
    }
}

fn start_compress(ctx: CompressCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.compress();
    let Some(entry) = ctx.entry.peek().clone() else {
        return;
    };
    if entry.status != EntryStatus::Ready {
        return;
    }
    let Some(input_path) = entry.path.clone() else {
        return;
    };
    let Some(output_dir) = ctx.folder.peek().clone() else {
        return;
    };
    let folder_text = output_dir.display().to_string();
    if !output_dir.is_dir() {
        let mut job = ctx.job;
        job.set(CompressJob::Failed {
            code: ErrorCode::InvalidInput.as_str(),
            file: None,
            folder: Some(folder_text),
        });
        return;
    }
    let desired = output_dir.join(suggested_file_name(
        &base_name(&input_path),
        sp.default_suffix,
    ));
    let output_path = match pdf_core::unique_output_path(&desired) {
        Ok(path) => path,
        Err(error) => {
            let mut job = ctx.job;
            job.set(CompressJob::Failed {
                code: error.code().as_str(),
                file: None,
                folder: Some(folder_text),
            });
            return;
        }
    };
    let level = *ctx.level.peek();
    let run_id = ctx.run_seq.peek().saturating_add(1);
    let mut run_seq = ctx.run_seq;
    run_seq.set(run_id);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut cancel_state = ctx.cancel;
    cancel_state.set(Some(cancel_flag.clone()));
    let mut busy = ctx.busy;
    busy.set(true);
    let mut job = ctx.job;
    job.set(CompressJob::Running {
        run_id,
        done: 0,
        total: 0,
        fraction: 0.0,
    });

    let shared = Arc::new(Mutex::new(CompressShared {
        done: 0,
        total: 0,
        result: None,
    }));
    let worker_shared = shared.clone();
    let worker_cancel = cancel_flag.clone();
    let worker_output = output_path.clone();
    let spawned = std::thread::Builder::new()
        .name("freya-compress".to_owned())
        .spawn(move || {
            let progress = |current: u32, total: u32| {
                let mut guard = lock_shared(&worker_shared);
                guard.total = total;
                let done = current.min(total);
                if done > guard.done {
                    guard.done = done;
                }
            };
            let result = pdf_core::compress(
                &input_path,
                level.core(),
                &worker_output,
                &progress,
                &worker_cancel,
            );
            lock_shared(&worker_shared).result = Some(result);
        });
    if spawned.is_err() {
        let mut job = ctx.job;
        job.set(CompressJob::Failed {
            code: ErrorCode::Io.as_str(),
            file: None,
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
        let mut shown = (0u32, 0u32);
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                CompressJob::Running { run_id: id, .. } if *id == run_id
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
                    Ok(report) => {
                        let output = if report.kept_original {
                            None
                        } else {
                            Some(file_name_of(&output_path))
                        };
                        job.set(CompressJob::Done { report, output });
                    }
                    Err(PdfError::Cancelled) => {
                        job.set(CompressJob::Cancelled);
                    }
                    Err(error) => {
                        let code = error.code().as_str();
                        let file = error_file_name(&error);
                        let folder =
                            matches!(code, "IO" | "INVALID_INPUT").then(|| folder_text.clone());
                        job.set(CompressJob::Failed { code, file, folder });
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
                job.set(CompressJob::Running {
                    run_id,
                    done,
                    total,
                    fraction,
                });
            }
        }
    });
}

pub fn cancel_compress(ctx: CompressCtx) {
    if !matches!(&*ctx.job.peek(), CompressJob::Running { .. }) {
        return;
    }
    if let Some(flag) = ctx.cancel.peek().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn report_stats(report: &CompressReport, lang: Lang, tok: Tokens, rtl: bool) -> Element {
    let sp = lang.compress();
    let saved = if report.kept_original {
        sp.saved_percent(0.)
    } else {
        sp.saved_percent(report.saved_percent)
    };
    rect()
        .width(Size::fill())
        .vertical()
        .spacing(5.)
        .padding(Gaps::new(8., 10., 8., 10.))
        .corner_radius(9.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .child(stat_row(
            sp.before,
            format_size(report.original_size, lang),
            tok.text,
            tok,
            rtl,
        ))
        .child(stat_row(
            sp.after,
            format_size(report.new_size, lang),
            tok.text,
            tok,
            rtl,
        ))
        .child(stat_row(
            sp.saved,
            saved,
            if report.kept_original {
                tok.muted
            } else {
                tok.success
            },
            tok,
            rtl,
        ))
        .child(stat_row(
            sp.images_processed,
            report.images_processed.to_string(),
            tok.text,
            tok,
            rtl,
        ))
        .child(stat_row(
            sp.images_skipped,
            report.images_skipped.to_string(),
            tok.text,
            tok,
            rtl,
        ))
        .into()
}

fn build_file_panel(
    entry: Option<&FileEntry>,
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    running: bool,
    drop_active: bool,
    ctx: CompressCtx,
) -> Element {
    let sp = lang.compress();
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

fn level_cards(
    ctx: CompressCtx,
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    level: Level,
    enabled: bool,
) -> Element {
    let sp = lang.compress();
    let cards = [Level::Light, Level::Medium, Level::Strong]
        .into_iter()
        .map(|value| {
            let selected = level == value;
            let title = sp.level_name(value);
            let desc = sp.level_desc(value);
            OptionCard {
                value,
                selected,
                enabled,
                title,
                desc,
                a11y_label: lang.option_a11y(title, Some(desc), selected),
                tok,
                rtl,
                state: ctx.level,
            }
        })
        .collect();
    cards_row(cards, rtl)
}

pub fn compress_screen(lang: Lang, tok: Tokens, drop_active: bool, ctx: CompressCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.compress();
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    let entry_snapshot = ctx.entry.read().clone();
    let level = *ctx.level.read();
    let folder_snapshot = ctx.folder.read().clone();
    let job_snapshot = ctx.job.read().clone();
    let running = *ctx.busy.read() || job_snapshot.is_running();
    let ignored = *ctx.notice.read();

    let ready = entry_snapshot
        .as_ref()
        .is_some_and(|entry| entry.status == EntryStatus::Ready);
    let inspecting = entry_snapshot
        .as_ref()
        .is_some_and(|entry| entry.is_inspecting());
    let has_folder = folder_snapshot.is_some();
    let can_run = !running && ready && has_folder;

    let (hint_text, hint_color) = if running {
        (String::new(), tok.muted)
    } else if entry_snapshot.is_none() {
        (sp.empty_desc.to_owned(), tok.muted)
    } else if inspecting {
        (sp.status_inspecting.to_owned(), tok.muted)
    } else if !ready {
        (sp.blocked.to_owned(), tok.danger)
    } else if !has_folder {
        (s.output_missing.to_owned(), tok.muted)
    } else {
        (sp.hint_ready.to_owned(), tok.success)
    };

    let base = entry_snapshot
        .as_ref()
        .and_then(|entry| entry.path.as_deref())
        .map(base_name)
        .unwrap_or_default();
    let suggested = if entry_snapshot.is_some() && !base.is_empty() {
        suggested_file_name(&base, sp.default_suffix)
    } else {
        String::new()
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
    let level_panel = panel_shell(
        tok,
        rtl,
        sp.level_title,
        None,
        vec![level_cards(ctx, lang, tok, rtl, level, !running)],
    );

    let mut left_children: Vec<Element> = vec![heading, file_panel, level_panel];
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
    let mut summary_children: Vec<Element> = Vec::new();
    if let Some(entry) = entry_snapshot.as_ref() {
        summary_children.push(output_name_box(tok, rtl, sp.side_file, &entry.name, None));
    }
    summary_children.push(stat_row(
        sp.side_level,
        sp.level_name(level).to_owned(),
        tok.accent,
        tok,
        rtl,
    ));
    let size_value = entry_snapshot
        .as_ref()
        .filter(|entry| entry.status == EntryStatus::Ready)
        .map(|entry| format_size(entry.size, lang))
        .unwrap_or_else(|| "-".to_owned());
    summary_children.push(stat_row(sp.side_size, size_value, tok.text, tok, rtl));
    summary_children.push(divider(tok));
    summary_children.push(
        label()
            .line_height(1.4)
            .text(bidi(s.output_folder_label, rtl))
            .font_size(13.5)
            .font_weight(FontWeight::SEMI_BOLD)
            .color(tok.text)
            .width(Size::fill())
            .text_align(align)
            .into(),
    );
    summary_children.push(folder_path_box(lang, tok, rtl, ctx.folder, running));
    summary_children.push(divider(tok));
    summary_children.push(output_name_box(
        tok,
        rtl,
        sp.side_output,
        &suggested,
        Some(sp.output_hint),
    ));
    let side_summary = summary_card(tok, rtl, sp.side_title, summary_children);

    // ----- Action card ----------------------------------------------------
    let mut action_children: Vec<Element> = Vec::new();
    match &job_snapshot {
        CompressJob::Running {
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
        CompressJob::Done { report, output } => {
            if report.kept_original || output.is_none() {
                action_children.push(result_box(
                    sp.kept_title,
                    sp.kept_message,
                    tok.accent_soft,
                    tok.accent,
                    rtl,
                ));
                action_children.push(report_stats(report, lang, tok, rtl));
            } else {
                action_children.push(result_box(
                    sp.success_title,
                    sp.success_message,
                    tok.success_soft,
                    tok.success,
                    rtl,
                ));
                action_children.push(report_stats(report, lang, tok, rtl));
                if let Some(name) = output {
                    action_children.push(output_name_box(tok, rtl, sp.side_output, name, None));
                }
            }
            if !report.warnings.is_empty() {
                let mut notes = rect()
                    .width(Size::fill())
                    .vertical()
                    .cross_align(cross_start(rtl))
                    .spacing(2.)
                    .padding(Gaps::new(7., 9., 7., 9.))
                    .corner_radius(8.)
                    .background(tok.warning_soft)
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(sp.notes_title, rtl))
                            .font_size(12.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(tok.warning)
                            .width(Size::fill())
                            .text_align(align),
                    );
                for warning in report.warnings.iter().take(3) {
                    notes = notes.child(
                        label()
                            .line_height(1.4)
                            .text(bidi_auto(warning))
                            .font_size(11.5)
                            .color(tok.warning)
                            .width(Size::fill())
                            .text_align(align)
                            .max_lines(2)
                            .text_overflow(TextOverflow::Ellipsis),
                    );
                }
                action_children.push(notes.into());
            }
        }
        CompressJob::Cancelled => {
            action_children.push(result_box(
                sp.cancelled_title,
                &sp.cancelled_desc(),
                tok.warning_soft,
                tok.warning,
                rtl,
            ));
        }
        CompressJob::Failed { code, file, folder } => {
            let detail = sp.failure_detail(code, file.as_deref(), folder.as_deref());
            action_children.push(result_box(
                sp.failed_title,
                &detail,
                tok.danger_soft,
                tok.danger,
                rtl,
            ));
        }
        CompressJob::Idle => {}
    }

    if running {
        let cancel_ctx = ctx;
        action_children.push(cancel_button(sp.cancel_button, tok, rtl, move |_| {
            cancel_compress(cancel_ctx)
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
        action_children.push(run_button(sp.button, can_run, tok, rtl, move |_| {
            start_compress(start_ctx, lang)
        }));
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
    fn base_name_handles_arabic_spaces_and_extensions() {
        assert_eq!(
            base_name(Path::new("C:/docs/تقرير 500 صفحة.pdf")),
            "تقرير 500 صفحة"
        );
        assert_eq!(base_name(Path::new("C:/docs/My File.PDF")), "My File");
        assert_eq!(base_name(Path::new("C:/docs/.pdf")), ".pdf");
        assert_eq!(base_name(Path::new("")), "document");
    }

    #[test]
    fn suggested_output_name_uses_level_suffix() {
        assert_eq!(suggested_file_name("تقرير", "مضغوط"), "تقرير_مضغوط.pdf");
        assert_eq!(
            suggested_file_name("", "compressed"),
            "document_compressed.pdf"
        );
    }

    #[test]
    fn error_names_map_to_the_input_file() {
        let cases = [
            (
                PdfError::PasswordProtected {
                    path: "C:/docs/محمي.pdf".into(),
                },
                Some("محمي.pdf"),
            ),
            (
                PdfError::Corrupted {
                    path: "C:/docs/تالف.pdf".into(),
                    reason: "bad xref".into(),
                },
                Some("تالف.pdf"),
            ),
            (
                PdfError::NotAPdf {
                    path: "C:/docs/صورة.png".into(),
                },
                Some("صورة.png"),
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error_file_name(&error).as_deref(), expected);
        }
    }

    #[test]
    fn compress_failure_texts_are_localized() {
        let ar = Lang::Ar
            .compress()
            .failure_detail("PASSWORD_PROTECTED", Some("محمي.pdf"), None);
        assert!(ar.contains("محمي.pdf"));
        let en = Lang::En
            .compress()
            .failure_detail("PASSWORD_PROTECTED", Some("locked.pdf"), None);
        assert!(en.contains("locked.pdf"));
        assert!(en.contains("password-protected"));
        let folder = Lang::En
            .compress()
            .failure_detail("INVALID_INPUT", None, Some("D:/out"));
        assert!(folder.contains("D:/out"));
        let fallback = Lang::Ar
            .compress()
            .failure_detail("INVALID_INPUT", None, None);
        assert!(fallback.contains("INVALID_INPUT"));
    }

    #[test]
    fn saved_percent_and_progress_are_formatted() {
        assert_eq!(Lang::En.compress().saved_percent(12.4), "12%");
        assert_eq!(Lang::Ar.compress().saved_percent(f64::NAN), "0%");
        assert!(Lang::En.compress().job_progress(50).contains("50%"));
        assert!(Lang::Ar.compress().job_step(2, 5).contains("2"));
    }
}

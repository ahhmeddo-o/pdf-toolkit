//! Native PDF Toolkit desktop app built with Freya (Skia) and Rust. PDF
//! inspection, merging, splitting, and file dialogs run fully offline.

// Release builds use the Windows GUI subsystem so no console window appears.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod compress;
mod i18n;
mod images;
mod latex;
mod latex_screen;
mod model;
mod pages;
mod prefs;
mod ranges;
mod scan;
mod settings;
mod split;
mod theme;
mod thumbs;
mod widgets;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use compress::{CompressCtx, CompressJob};
use freya::prelude::*;
use i18n::{bidi, bidi_auto, format_size, Lang};
use images::{FitChoice, ImagesCtx, ImagesJob, OrientationChoice, PageSizeChoice};
use latex_screen::{LatexCtx, LatexJob};
use model::{EntryStatus, FileEntry, Job, ListData, Notice};
use pages::{PagesCtx, PagesJob, PagesMode};
use pdf_core::{ErrorCode, PdfError};
use scan::{ScanEdits, ScanFilter};
use settings::{SettingsCtx, ThemeChoice};
use split::{SplitCtx, SplitJob, SplitMode, SplitNotice};
use theme::{freya_theme, tokens, Tokens};

const ROW_HEIGHT: f32 = 64.;
const SIDE_WIDTH: f32 = 336.;
const BRAND_TEXT_WIDTH: f32 = 252.;
const PROGRESS_POLL_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Merge,
    Split,
    Compress,
    Images,
    Pages,
    Latex,
    Settings,
}

fn main() {
    // GUI builds have no console, so keep panic details in a temp file for
    // troubleshooting.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let log = std::env::temp_dir().join("pdf-toolkit-panic.log");
        let _ = std::fs::write(&log, format!("{info}\n"));
        default_hook(info);
    }));

    launch(
        LaunchConfig::new()
            .with_font(
                "Cairo",
                Bytes::from_static(include_bytes!("../assets/Cairo.ttf")),
            )
            .with_default_font("Cairo")
            .with_window(
                WindowConfig::new(app)
                    .with_title("PDF Toolkit")
                    .with_size(1160., 700.)
                    .with_min_size(1020., 620.)
                    .with_icon(LaunchConfig::window_icon(include_bytes!(
                        "../icons/icon.png"
                    )))
                    .with_background(Color::from_rgb(0xf2, 0xf5, 0xf7)),
            ),
    );
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Freya has no RTL layout mode, so horizontal rows are mirrored by reversing
/// their logical (start -> end) child order.
pub(crate) fn order(mut items: Vec<Element>, rtl: bool) -> Vec<Element> {
    if rtl {
        items.reverse();
    }
    items
}

pub(crate) fn cross_start(rtl: bool) -> Alignment {
    if rtl {
        Alignment::End
    } else {
        Alignment::Start
    }
}

pub(crate) fn divider(tok: Tokens) -> Element {
    rect()
        .width(Size::fill())
        .height(Size::px(1.))
        .background(tok.border)
        .into()
}

pub(crate) fn outline_colors(
    tok: &Tokens,
    bg: Color,
    hover: Color,
    border: Color,
    fg: Color,
) -> ButtonColorsThemePartial {
    ButtonColorsThemePartial::new()
        .background(bg)
        .hover_background(hover)
        .border_fill(border)
        .focus_border_fill(tok.focus_ring)
        .color(fg)
}

/// Custom controls built on `on_all_press` receive every key-down while
/// focused, not only activation keys. Filter to mouse/touch/assistive
/// activation and Enter / Space, like the native `Button`.
pub(crate) fn is_activation_press(data: &PressEventData) -> bool {
    match data {
        PressEventData::Mouse(mouse) => mouse.button == Some(MouseButton::Left),
        PressEventData::Touch(_) | PressEventData::Accessibility(_) => true,
        PressEventData::Keyboard(key) => match &key.key {
            Key::Named(NamedKey::Enter) => true,
            Key::Character(c) => c.as_str() == " ",
            _ => false,
        },
    }
}

// ---------------------------------------------------------------------------
// Paths and PDF inspection
// ---------------------------------------------------------------------------

pub(crate) fn has_pdf_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

/// Comparison key for deduplicating picked files. Windows paths are
/// case-insensitive and accept either separator; Linux paths are not.
pub(crate) fn path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(windows) {
        raw.replace('/', "\\").to_lowercase()
    } else {
        raw.into_owned()
    }
}

fn collect_pdfs_in_dir(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && has_pdf_ext(path))
        .collect();
    out.sort_by_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    out
}

pub(crate) fn inspect_one(path: &Path) -> (EntryStatus, Option<u32>, u64) {
    match pdf_core::inspect_pdf(path) {
        Ok(info) => {
            let status = match info.status {
                pdf_core::PdfStatus::Valid => EntryStatus::Ready,
                pdf_core::PdfStatus::PasswordProtected => EntryStatus::Protected,
            };
            (status, info.page_count, info.file_size)
        }
        Err(err) => {
            let status = match err.code() {
                pdf_core::ErrorCode::PasswordProtected => EntryStatus::Protected,
                pdf_core::ErrorCode::NotAPdf => EntryStatus::NotPdf,
                pdf_core::ErrorCode::Corrupted => EntryStatus::Corrupted,
                pdf_core::ErrorCode::FileNotFound => EntryStatus::Missing,
                _ => EntryStatus::Io,
            };
            (status, None, 0)
        }
    }
}

fn spawn_inspection(to_inspect: Vec<(u64, PathBuf)>, mut files: State<Vec<FileEntry>>) {
    if to_inspect.is_empty() {
        return;
    }
    spawn(async move {
        for (id, path) in to_inspect {
            let (status, pages, size) = thread(move || inspect_one(&path)).await;
            let mut guard = files.write();
            if let Some(entry) = guard.iter_mut().find(|entry| entry.id == id) {
                entry.status = status;
                entry.pages = pages;
                entry.size = size;
            }
        }
    });
}

fn reset_job_if_idle(job: State<Job>) {
    let mut job = job;
    let stale = !matches!(&*job.peek(), Job::Running { .. } | Job::Idle);
    if stale {
        job.set(Job::Idle);
    }
}

fn add_paths(
    paths: Vec<PathBuf>,
    mut files: State<Vec<FileEntry>>,
    mut selected: State<Option<u64>>,
    mut next_id: State<u64>,
    mut notice: State<Option<Notice>>,
    job: State<Job>,
) {
    let mut ignored = 0usize;
    let mut duplicates = 0usize;
    let mut new_entries: Vec<FileEntry> = Vec::new();
    let mut to_inspect: Vec<(u64, PathBuf)> = Vec::new();

    {
        let existing = files.peek();
        let mut seen: HashSet<String> = existing
            .iter()
            .filter_map(|entry| entry.path.as_deref().map(path_key))
            .collect();
        let mut id = *next_id.peek();
        for path in paths {
            if !path.is_file() || !has_pdf_ext(&path) {
                ignored += 1;
                continue;
            }
            let key = path_key(&path);
            if seen.contains(&key) {
                duplicates += 1;
                continue;
            }
            seen.insert(key);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            new_entries.push(FileEntry {
                id,
                name,
                path: Some(path.clone()),
                pages: None,
                size: 0,
                status: EntryStatus::Inspecting,
            });
            to_inspect.push((id, path));
            id += 1;
        }
        next_id.set(id);
    }

    if !new_entries.is_empty() {
        let first_new = new_entries[0].id;
        let needs_selection = selected.peek().is_none();
        if needs_selection {
            selected.set(Some(first_new));
        }
        files.write().extend(new_entries);
    }

    notice.set_if_modified(if ignored > 0 || duplicates > 0 {
        Some(Notice {
            ignored,
            duplicates,
            folder_empty: false,
        })
    } else {
        None
    });
    reset_job_if_idle(job);
    spawn_inspection(to_inspect, files);
}

fn add_dropped(
    paths: Vec<PathBuf>,
    files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    next_id: State<u64>,
    mut notice: State<Option<Notice>>,
    job: State<Job>,
) {
    let mut expanded = Vec::new();
    let mut empty_dirs = 0usize;
    for path in paths {
        if path.is_dir() {
            let found = collect_pdfs_in_dir(&path);
            if found.is_empty() {
                empty_dirs += 1;
            } else {
                expanded.extend(found);
            }
        } else {
            expanded.push(path);
        }
    }
    if expanded.is_empty() && empty_dirs > 0 {
        notice.set_if_modified(Some(Notice {
            folder_empty: true,
            ..Notice::default()
        }));
        return;
    }
    add_paths(expanded, files, selected, next_id, notice, job);
}

fn open_files_dialog(
    lang: Lang,
    files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    next_id: State<u64>,
    notice: State<Option<Notice>>,
    busy: State<bool>,
    job: State<Job>,
) {
    if *busy.peek() {
        return;
    }
    let strings = lang.s();
    let picked = rfd::FileDialog::new()
        .set_title(strings.dialog_files_title)
        .add_filter(strings.pdf_filter, &["pdf"])
        .pick_files();
    if let Some(paths) = picked {
        add_paths(paths, files, selected, next_id, notice, job);
    }
}

fn open_folder_dialog(
    lang: Lang,
    files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    next_id: State<u64>,
    mut notice: State<Option<Notice>>,
    busy: State<bool>,
    job: State<Job>,
) {
    if *busy.peek() {
        return;
    }
    let strings = lang.s();
    let Some(dir) = rfd::FileDialog::new()
        .set_title(strings.dialog_folder_title)
        .pick_folder()
    else {
        return;
    };
    let pdfs = collect_pdfs_in_dir(&dir);
    if pdfs.is_empty() {
        notice.set_if_modified(Some(Notice {
            folder_empty: true,
            ..Notice::default()
        }));
        return;
    }
    add_paths(pdfs, files, selected, next_id, notice, job);
}

// ---------------------------------------------------------------------------
// Row operations and the real merge job
// ---------------------------------------------------------------------------

fn move_entry(
    mut files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    job: State<Job>,
    id: u64,
    delta: i32,
) {
    if job.peek().is_running() {
        return;
    }
    let mut guard = files.write();
    let Some(index) = guard.iter().position(|entry| entry.id == id) else {
        return;
    };
    let Some(target) = index
        .checked_add_signed(delta as isize)
        .filter(|t| *t < guard.len())
    else {
        return;
    };
    guard.swap(index, target);
    drop(guard);
    let mut selected = selected;
    selected.set_if_modified(Some(id));
    reset_job_if_idle(job);
}

fn remove_entry(
    mut files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    job: State<Job>,
    id: u64,
) {
    if job.peek().is_running() {
        return;
    }
    let mut guard = files.write();
    let Some(index) = guard.iter().position(|entry| entry.id == id) else {
        return;
    };
    guard.remove(index);
    let fallback = if index < guard.len() {
        guard.get(index).map(|entry| entry.id)
    } else if index > 0 {
        guard.get(index - 1).map(|entry| entry.id)
    } else {
        None
    };
    drop(guard);
    let current = *selected.peek();
    let mut selected = selected;
    if current == Some(id) {
        selected.set_if_modified(fallback);
    }
    reset_job_if_idle(job);
}

/// Progress shared between the blocking merge worker and the UI task.
struct MergeShared {
    processed_pages: u32,
    result: Option<Result<PathBuf, PdfError>>,
}

fn lock_merge_shared(shared: &Mutex<MergeShared>) -> std::sync::MutexGuard<'_, MergeShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn pick_merge_folder(lang: Lang, busy: State<bool>, mut folder: State<Option<PathBuf>>) {
    if *busy.peek() {
        return;
    }
    let picked = rfd::FileDialog::new()
        .set_title(lang.s().dialog_output_folder_title)
        .pick_folder();
    if let Some(dir) = picked {
        folder.set_if_modified(Some(dir));
    }
}

/// Maps processed pages onto the completed file count and the file currently
/// being appended.
fn merge_progress_at(files: &[(String, PathBuf, u32)], processed: u32) -> (usize, String) {
    let mut cumulative = 0u32;
    let mut completed = 0usize;
    let mut last_name = String::new();
    for (name, _, pages) in files {
        last_name = name.clone();
        cumulative = cumulative.saturating_add(*pages);
        if processed < cumulative {
            return (completed, name.clone());
        }
        completed += 1;
    }
    (completed, last_name)
}

fn error_file_name(error: &PdfError) -> Option<String> {
    let path = match error {
        PdfError::FileNotFound { path }
        | PdfError::NotAPdf { path }
        | PdfError::PasswordProtected { path }
        | PdfError::Corrupted { path, .. }
        | PdfError::UnsupportedImage { path, .. }
        | PdfError::InvalidImage { path, .. } => path,
        _ => return None,
    };
    Some(
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
    )
}

fn start_merge(
    mut job: State<Job>,
    mut busy: State<bool>,
    files: State<Vec<FileEntry>>,
    mut run_seq: State<u64>,
    folder: State<Option<PathBuf>>,
    mut cancel_state: State<Option<Arc<AtomicBool>>>,
    values: &SummaryValues,
) {
    if *busy.peek() || values.blocked > 0 || values.inspecting > 0 || values.files < 2 {
        return;
    }
    let Some(output_dir) = folder.peek().clone() else {
        return;
    };
    let folder_text = output_dir.display().to_string();
    if !output_dir.is_dir() {
        job.set(Job::Failed {
            code: ErrorCode::InvalidInput.as_str(),
            file: None,
            folder: Some(folder_text),
        });
        return;
    }
    let snapshot: Vec<(String, PathBuf, u32)> = files
        .peek()
        .iter()
        .filter_map(|entry| {
            entry
                .path
                .as_ref()
                .map(|path| (entry.name.clone(), path.clone(), entry.pages.unwrap_or(0)))
        })
        .collect();
    let total_files = snapshot.len();
    if total_files < 2 {
        return;
    }
    let mut total_pages: u32 = 0;
    for (_, _, pages) in &snapshot {
        let Some(sum) = total_pages.checked_add(*pages) else {
            job.set(Job::Failed {
                code: ErrorCode::InvalidInput.as_str(),
                file: None,
                folder: None,
            });
            return;
        };
        total_pages = sum;
    }
    let desired = output_dir.join("merged.pdf");
    let output = match pdf_core::unique_output_path(&desired) {
        Ok(path) => path,
        Err(error) => {
            job.set(Job::Failed {
                code: error.code().as_str(),
                file: None,
                folder: Some(folder_text),
            });
            return;
        }
    };
    let output_name = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| output.display().to_string());
    let Some((first_name, _, _)) = snapshot.first().cloned() else {
        return;
    };
    let inputs: Vec<pdf_core::Input> = snapshot
        .iter()
        .map(|(_, path, _)| pdf_core::Input::new(path.clone()))
        .collect();

    let run_id = *run_seq.peek() + 1;
    run_seq.set(run_id);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    cancel_state.set(Some(cancel_flag.clone()));
    let started = Instant::now();
    busy.set(true);
    job.set(Job::Running {
        run_id,
        files_done: 0,
        file_name: first_name,
        fraction: 0.0,
        processed_pages: 0,
        total_pages,
        total_files,
    });

    let shared = Arc::new(Mutex::new(MergeShared {
        processed_pages: 0,
        result: None,
    }));
    let worker_shared = shared.clone();
    let worker_cancel = cancel_flag.clone();
    let worker_output = output.clone();
    let spawned = std::thread::Builder::new()
        .name("pdf-toolkit".to_owned())
        .spawn(move || {
            let progress = |current: u32, total: u32| {
                let mut guard = lock_merge_shared(&worker_shared);
                let pages = current.min(total);
                if pages > guard.processed_pages {
                    guard.processed_pages = pages;
                }
            };
            let result = pdf_core::merge(inputs, &worker_output, &progress, &worker_cancel)
                .map(|()| worker_output);
            lock_merge_shared(&worker_shared).result = Some(result);
        });
    if spawned.is_err() {
        job.set(Job::Failed {
            code: ErrorCode::Io.as_str(),
            file: None,
            folder: Some(folder_text),
        });
        busy.set(false);
        cancel_state.set(None);
        return;
    }

    // Window-scoped so the merge keeps running while the user is on another
    // screen (a component-scoped `spawn` is cancelled on unmount).
    spawn_in_window(async move {
        let poll = Duration::from_millis(PROGRESS_POLL_MS);
        let mut shown_pages = 0u32;
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                Job::Running { run_id: id, .. } if *id == run_id
            );
            if !alive {
                return;
            }
            let (pages_done, finished) = {
                let mut guard = lock_merge_shared(&shared);
                (guard.processed_pages, guard.result.take())
            };
            if let Some(result) = finished {
                let last_pages = pages_done.min(total_pages);
                match result {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| output_name.clone());
                        job.set(Job::Done {
                            files: total_files,
                            pages: total_pages,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            output: name,
                        });
                    }
                    Err(PdfError::Cancelled) => {
                        let (files_done, _) = merge_progress_at(&snapshot, last_pages);
                        job.set(Job::Cancelled {
                            files_done,
                            files_total: total_files,
                            pages_done: last_pages,
                            pages_total: total_pages,
                        });
                    }
                    Err(error) => {
                        let code = error.code().as_str();
                        let file = error_file_name(&error);
                        let folder =
                            matches!(code, "IO" | "INVALID_INPUT").then(|| folder_text.clone());
                        job.set(Job::Failed { code, file, folder });
                    }
                }
                busy.set(false);
                cancel_state.set(None);
                return;
            }
            let pages = pages_done.min(total_pages);
            if pages != shown_pages {
                shown_pages = pages;
                let (files_done, file_name) = merge_progress_at(&snapshot, pages);
                let fraction = if total_pages == 0 {
                    0.0
                } else {
                    (pages as f32 / total_pages as f32).clamp(0.0, 1.0)
                };
                job.set(Job::Running {
                    run_id,
                    files_done,
                    file_name,
                    fraction,
                    processed_pages: pages,
                    total_pages,
                    total_files,
                });
            }
        }
    });
}

fn cancel_job(job: State<Job>, cancel: State<Option<Arc<AtomicBool>>>) {
    if !matches!(&*job.peek(), Job::Running { .. }) {
        return;
    }
    if let Some(flag) = cancel.peek().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// Icons (drawn from rects so no font glyph coverage is needed)
// ---------------------------------------------------------------------------

fn chevron_icon(up: bool, color: Color) -> Element {
    rect()
        .width(Size::px(8.))
        .height(Size::px(8.))
        .border(Border::new().fill(color).width(BorderWidth {
            top: 2.,
            right: 0.,
            bottom: 0.,
            left: 2.,
        }))
        .rotation(if up { 45. } else { -135. })
        .into()
}

fn close_icon(color: Color) -> Element {
    let bar = |angle: f32| -> Element {
        rect()
            .position(Position::new_absolute().top(6.).left(1.))
            .width(Size::px(12.))
            .height(Size::px(2.))
            .corner_radius(1.)
            .background(color)
            .rotation(angle)
            .into()
    };
    rect()
        .width(Size::px(14.))
        .height(Size::px(14.))
        .child(bar(45.))
        .child(bar(-45.))
        .into()
}

pub(crate) fn empty_icon(tok: Tokens) -> Element {
    rect()
        .width(Size::px(72.))
        .height(Size::px(72.))
        .center()
        .corner_radius(20.)
        .background(tok.accent_soft)
        .child(
            rect()
                .width(Size::px(28.))
                .height(Size::px(36.))
                .corner_radius(5.)
                .background(tok.surface)
                .border(Border::new().fill(tok.accent).width(2.))
                .center()
                .vertical()
                .spacing(4.)
                .child(
                    rect()
                        .width(Size::px(14.))
                        .height(Size::px(2.))
                        .corner_radius(1.)
                        .background(tok.accent),
                )
                .child(
                    rect()
                        .width(Size::px(14.))
                        .height(Size::px(2.))
                        .corner_radius(1.)
                        .background(tok.accent),
                )
                .child(
                    rect()
                        .width(Size::px(9.))
                        .height(Size::px(2.))
                        .corner_radius(1.)
                        .background(tok.accent),
                ),
        )
        .into()
}

// ---------------------------------------------------------------------------
// Row action button (custom focusable control with a real accessible name)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowAction {
    Earlier,
    Later,
    Remove,
}

#[derive(PartialEq)]
struct IconButton {
    action: RowAction,
    label: String,
    enabled: bool,
    tok: Tokens,
    entry_id: u64,
    files: State<Vec<FileEntry>>,
    selected: State<Option<u64>>,
    job: State<Job>,
}

impl Component for IconButton {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let tok = self.tok;
        let enabled = self.enabled;
        let keyboard_focus = focus() == Focus::Keyboard;
        let is_hovered = enabled && *hovered.read();
        let bg = if is_hovered {
            tok.surface_hover
        } else {
            Color::TRANSPARENT
        };
        let fg = if !enabled {
            tok.muted.with_a(110)
        } else if is_hovered {
            tok.text
        } else {
            tok.muted
        };
        let border: Option<Border> = if keyboard_focus {
            Some(Border::new().fill(tok.focus_ring).width(2.))
        } else {
            None
        };
        let icon = match self.action {
            RowAction::Earlier => chevron_icon(true, fg),
            RowAction::Later => chevron_icon(false, fg),
            RowAction::Remove => close_icon(fg),
        };
        let action = self.action;
        let entry_id = self.entry_id;
        let files = self.files;
        let selected = self.selected;
        let job = self.job;
        rect()
            .width(Size::px(30.))
            .height(Size::px(30.))
            .center()
            .corner_radius(8.)
            .background(bg)
            .border(border)
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .a11y_enabled(enabled)
            .a11y_focusable(enabled)
            .cursor(if enabled {
                Some(CursorIcon::Pointer)
            } else {
                Some(CursorIcon::NotAllowed)
            })
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .on_all_press(move |e: Event<PressEventData>| {
                if !enabled || !is_activation_press(e.data()) {
                    return;
                }
                a11y_id.request_focus();
                e.stop_propagation();
                match action {
                    RowAction::Earlier => move_entry(files, selected, job, entry_id, -1),
                    RowAction::Later => move_entry(files, selected, job, entry_id, 1),
                    RowAction::Remove => remove_entry(files, selected, job, entry_id),
                }
            })
            .child(icon)
    }
}

// ---------------------------------------------------------------------------
// File row
// ---------------------------------------------------------------------------

#[derive(PartialEq)]
struct FileRow {
    key: DiffKey,
    entry: FileEntry,
    index: usize,
    total: usize,
    lang: Lang,
    tok: Tokens,
    selected: bool,
    busy: bool,
    files: State<Vec<FileEntry>>,
    selected_state: State<Option<u64>>,
    job: State<Job>,
}

impl KeyExt for FileRow {
    fn key_mut(&mut self) -> &mut DiffKey {
        &mut self.key
    }
}

impl Component for FileRow {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let s = self.lang.s();
        let rtl = self.lang.is_rtl();
        let tok = self.tok;
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let entry = &self.entry;
        let blocked = entry.is_blocked();
        let inspecting = entry.is_inspecting();
        let is_selected = self.selected;
        let keyboard_focus = focus() == Focus::Keyboard;
        let bg = if is_selected {
            tok.accent_soft
        } else if blocked {
            tok.danger_soft
        } else if *hovered.read() {
            tok.surface_hover
        } else {
            tok.surface
        };
        let border: Option<Border> = if keyboard_focus {
            Some(Border::new().fill(tok.focus_ring).width(2.))
        } else if is_selected {
            Some(Border::new().fill(tok.accent).width(2.))
        } else {
            None
        };
        let (badge_bg, badge_fg) = if blocked {
            (tok.danger, tok.accent_contrast)
        } else if inspecting {
            (tok.bg, tok.muted)
        } else {
            (tok.accent_soft, tok.accent)
        };
        let (meta_text, meta_color) = match &entry.status {
            EntryStatus::Ready => (
                self.lang.row_meta(entry.pages.unwrap_or(0), entry.size),
                tok.muted,
            ),
            EntryStatus::Inspecting => (s.inspecting.to_owned(), tok.muted),
            EntryStatus::Protected => (s.err_protected.to_owned(), tok.danger),
            EntryStatus::Corrupted => (s.err_corrupted.to_owned(), tok.danger),
            EntryStatus::NotPdf => (s.err_not_pdf.to_owned(), tok.danger),
            EntryStatus::Missing => (s.err_missing.to_owned(), tok.danger),
            EntryStatus::Io => (s.err_io.to_owned(), tok.danger),
        };

        let entry_id = entry.id;
        let index = self.index;
        let files = self.files;
        let selected_state = self.selected_state;
        let job = self.job;

        let content = rect()
            .width(Size::fill())
            .height(Size::px(ROW_HEIGHT - 1.))
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(12.)
            .padding(Gaps::new(0., 14., 0., 14.))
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
                                .text((index + 1).to_string())
                                .font_size(13.)
                                .font_weight(FontWeight::BOLD)
                                .color(badge_fg)
                                .font_tabular(),
                        )
                        .into(),
                    rect()
                        .width(Size::flex(1.))
                        .min_width(Size::px(0.))
                        .vertical()
                        .spacing(3.)
                        .cross_align(cross_start(rtl))
                        .child(
                            label()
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
                                .text(bidi_auto(&meta_text))
                                .font_size(12.5)
                                .color(meta_color)
                                .width(Size::fill())
                                .text_align(align)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .into(),
                    rect()
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .spacing(2.)
                        .children(order(
                            vec![
                                IconButton {
                                    action: RowAction::Earlier,
                                    label: self.lang.move_earlier_a11y(&entry.name),
                                    enabled: !self.busy && index > 0,
                                    tok,
                                    entry_id,
                                    files,
                                    selected: selected_state,
                                    job,
                                }
                                .into(),
                                IconButton {
                                    action: RowAction::Later,
                                    label: self.lang.move_later_a11y(&entry.name),
                                    enabled: !self.busy && index + 1 < self.total,
                                    tok,
                                    entry_id,
                                    files,
                                    selected: selected_state,
                                    job,
                                }
                                .into(),
                                IconButton {
                                    action: RowAction::Remove,
                                    label: self.lang.remove_a11y(&entry.name),
                                    enabled: !self.busy,
                                    tok,
                                    entry_id,
                                    files,
                                    selected: selected_state,
                                    job,
                                }
                                .into(),
                            ],
                            rtl,
                        ))
                        .into(),
                ],
                rtl,
            ));

        rect()
            .width(Size::fill())
            .height(Size::px(ROW_HEIGHT))
            .vertical()
            .background(bg)
            .border(border)
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::ListItem)
            .a11y_alt(self.lang.row_a11y(index, &entry.name))
            .a11y_focusable(true)
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .on_all_press(move |e: Event<PressEventData>| {
                if !is_activation_press(e.data()) {
                    return;
                }
                a11y_id.request_focus();
                let mut selected_state = selected_state;
                selected_state.set_if_modified(Some(entry_id));
            })
            .child(content)
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(1.))
                    .background(tok.border),
            )
    }

    fn render_key(&self) -> DiffKey {
        self.key.clone().or(self.default_key())
    }
}

// ---------------------------------------------------------------------------
// Summary / action panel
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
struct SummaryValues {
    files: usize,
    pages: u64,
    size: u64,
    blocked: usize,
    inspecting: usize,
}

pub(crate) fn stat_row(
    label_text: &'static str,
    value_text: String,
    value_color: Color,
    tok: Tokens,
    rtl: bool,
) -> Element {
    rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .children(order(
            vec![
                label()
                    .text(bidi(label_text, rtl))
                    .font_size(14.)
                    .color(tok.muted)
                    .into(),
                label()
                    .text(bidi(&value_text, rtl))
                    .font_size(15.)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(value_color)
                    .font_tabular()
                    .into(),
            ],
            rtl,
        ))
        .into()
}

pub(crate) fn progress_bar(fraction: f32, tok: Tokens, rtl: bool) -> Element {
    let frac = fraction.clamp(0., 1.);
    let fill_pct = frac * 100.;
    let rest_pct = 100. - fill_pct;
    let fill = rect()
        .width(Size::percent(fill_pct))
        .height(Size::fill())
        .corner_radius(4.)
        .background(tok.accent);
    let rest = rect()
        .width(Size::percent(rest_pct))
        .height(Size::fill())
        .background(Color::TRANSPARENT);
    let children: Vec<Element> = if rtl {
        vec![rest.into(), fill.into()]
    } else {
        vec![fill.into(), rest.into()]
    };
    rect()
        .width(Size::fill())
        .height(Size::px(8.))
        .horizontal()
        .overflow(Overflow::Clip)
        .corner_radius(4.)
        .background(tok.border)
        .children(children)
        .into()
}

pub(crate) fn result_box(title: &str, desc: &str, bg: Color, fg: Color, rtl: bool) -> Element {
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
        .padding(Gaps::new(8., 12., 8., 12.))
        .corner_radius(10.)
        .background(bg)
        .child(
            label()
                .text(bidi(title, rtl))
                .font_size(13.5)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(fg)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .text(bidi(desc, rtl))
                .font_size(12.)
                .color(fg)
                .width(Size::fill())
                .text_align(align),
        )
        .into()
}

#[derive(PartialEq)]
struct SummaryPanel {
    values: SummaryValues,
    lang: Lang,
    tok: Tokens,
    job: State<Job>,
    busy: State<bool>,
    files: State<Vec<FileEntry>>,
    run_seq: State<u64>,
    folder: State<Option<PathBuf>>,
    cancel: State<Option<Arc<AtomicBool>>>,
}

impl Component for SummaryPanel {
    fn render(&self) -> impl IntoElement {
        let s = self.lang.s();
        let rtl = self.lang.is_rtl();
        let tok = self.tok;
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let values = self.values.clone();
        let job = { self.job.read().clone() };
        let folder_snapshot = { self.folder.read().clone() };
        let has_folder = folder_snapshot.is_some();
        let is_running = job.is_running();
        let can_merge = !is_running
            && values.files >= 2
            && values.blocked == 0
            && values.inspecting == 0
            && has_folder;

        let output_box = rect()
            .width(Size::fill())
            .horizontal()
            .cross_align(Alignment::Center)
            .main_align(Alignment::SpaceBetween)
            .padding(Gaps::new(9., 12., 9., 12.))
            .corner_radius(9.)
            .background(tok.bg)
            .border(Border::new().fill(tok.border).width(1.))
            .children(order(
                vec![
                    label()
                        .text(s.output_file)
                        .font_size(14.)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(tok.text)
                        .into(),
                    rect()
                        .padding(Gaps::new(3., 7., 3., 7.))
                        .corner_radius(6.)
                        .background(tok.accent_soft)
                        .child(
                            label()
                                .text("PDF")
                                .font_size(11.)
                                .font_weight(FontWeight::BOLD)
                                .color(tok.accent),
                        )
                        .into(),
                ],
                rtl,
            ));

        let blocked_color = if values.blocked > 0 {
            tok.danger
        } else {
            tok.success
        };

        let folder_text = folder_snapshot
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| s.output_not_set.to_owned());
        let pick_lang = self.lang;
        let pick_busy = self.busy;
        let pick_folder = self.folder;
        let (choose_fg, choose_border) = if is_running {
            (tok.muted, tok.border)
        } else {
            (tok.text, tok.border_strong)
        };
        let choose_btn = Button::new()
            .enabled(!is_running)
            .on_press(move |_| pick_merge_folder(pick_lang, pick_busy, pick_folder))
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
                            s.change_folder
                        } else {
                            s.choose_folder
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

        let summary_card = rect()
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
                    .text(bidi(s.summary_title, rtl))
                    .font_size(16.)
                    .font_weight(FontWeight::BOLD)
                    .color(tok.text)
                    .width(Size::fill())
                    .text_align(align),
            )
            .child(divider(tok))
            .child(stat_row(
                s.summary_files,
                values.files.to_string(),
                tok.text,
                tok,
                rtl,
            ))
            .child(stat_row(
                s.summary_pages,
                values.pages.to_string(),
                tok.text,
                tok,
                rtl,
            ))
            .child(stat_row(
                s.summary_size,
                format_size(values.size, self.lang),
                tok.text,
                tok,
                rtl,
            ))
            .child(stat_row(
                s.summary_blocked,
                values.blocked.to_string(),
                blocked_color,
                tok,
                rtl,
            ))
            .child(divider(tok))
            .child(output_box)
            .child(
                label()
                    .text(bidi(&format!("{}: {}", s.output_label, s.output_hint), rtl))
                    .font_size(12.)
                    .color(tok.muted)
                    .width(Size::fill())
                    .text_align(align),
            )
            .child(divider(tok))
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(s.output_folder_label, rtl))
                    .font_size(13.5)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(tok.text)
                    .width(Size::fill())
                    .text_align(align),
            )
            .child(path_box);

        let mut action_children: Vec<Element> = Vec::new();
        match &job {
            Job::Running {
                files_done,
                file_name,
                fraction,
                total_files,
                ..
            } => {
                let percent = (fraction * 100.).round().clamp(0., 100.) as u32;
                let step_text = self.lang.job_step(*files_done, *total_files, file_name);
                action_children.push(
                    rect()
                        .width(Size::fill())
                        .vertical()
                        .cross_align(cross_start(rtl))
                        .spacing(7.)
                        .child(
                            label()
                                .text(bidi(&self.lang.job_progress_label(percent), rtl))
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
                                .text(bidi_auto(&step_text))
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
            Job::Done {
                files,
                pages,
                elapsed_ms,
                output,
            } => {
                action_children.push(result_box(
                    s.job_done_title,
                    &self.lang.job_done_desc(*files, *pages, *elapsed_ms, output),
                    tok.success_soft,
                    tok.success,
                    rtl,
                ));
            }
            Job::Cancelled {
                files_done,
                files_total,
                pages_done,
                pages_total,
            } => {
                action_children.push(result_box(
                    s.job_cancelled_title,
                    &self.lang.job_cancelled_desc(
                        *files_done,
                        *files_total,
                        *pages_done,
                        *pages_total,
                    ),
                    tok.warning_soft,
                    tok.warning,
                    rtl,
                ));
            }
            Job::Failed { code, file, folder } => {
                let detail =
                    self.lang
                        .merge_failure_detail(code, file.as_deref(), folder.as_deref());
                action_children.push(result_box(
                    s.failed_title,
                    &detail,
                    tok.danger_soft,
                    tok.danger,
                    rtl,
                ));
            }
            Job::Idle => {}
        }

        if is_running {
            let job_cancel = self.job;
            let cancel_state = self.cancel;
            action_children.push(
                Button::new()
                    .on_press(move |_| cancel_job(job_cancel, cancel_state))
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
                            .text(bidi(s.cancel_button, rtl))
                            .font_size(15.)
                            .font_weight(FontWeight::SEMI_BOLD),
                    )
                    .into(),
            );
        } else {
            let (hint_text, hint_color) = if values.files < 2 {
                (s.hint_need_two, tok.muted)
            } else if values.blocked > 0 {
                (s.hint_blocked, tok.danger)
            } else if values.inspecting > 0 {
                (s.hint_inspecting, tok.muted)
            } else if !has_folder {
                (s.output_missing, tok.muted)
            } else {
                (s.hint_ready, tok.success)
            };
            action_children.push(
                label()
                    .text(bidi(hint_text, rtl))
                    .font_size(12.5)
                    .color(hint_color)
                    .width(Size::fill())
                    .text_align(align)
                    .into(),
            );

            let (merge_bg, merge_hover, merge_fg) = if can_merge {
                (tok.accent, tok.accent_strong, tok.accent_contrast)
            } else {
                (tok.border, tok.border, tok.muted)
            };
            let job_start = self.job;
            let busy_start = self.busy;
            let files_start = self.files;
            let seq_start = self.run_seq;
            let folder_start = self.folder;
            let cancel_start = self.cancel;
            let values_start = values.clone();
            action_children.push(
                Button::new()
                    .enabled(can_merge)
                    .on_press(move |_| {
                        start_merge(
                            job_start,
                            busy_start,
                            files_start,
                            seq_start,
                            folder_start,
                            cancel_start,
                            &values_start,
                        )
                    })
                    .theme_layout(
                        ButtonLayoutThemePartial::new()
                            .width(Size::fill())
                            .height(Size::px(44.))
                            .padding(Gaps::new(9., 16., 9., 16.))
                            .corner_radius(11.),
                    )
                    .theme_colors(
                        ButtonColorsThemePartial::new()
                            .background(merge_bg)
                            .hover_background(merge_hover)
                            .border_fill(Color::TRANSPARENT)
                            .focus_border_fill(tok.accent_contrast)
                            .color(merge_fg),
                    )
                    .child(
                        label()
                            .text(bidi(s.merge_button, rtl))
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

        rect()
            .width(Size::px(SIDE_WIDTH))
            .min_width(Size::px(SIDE_WIDTH))
            .height(Size::fill())
            .vertical()
            .spacing(12.)
            .cross_align(Alignment::Start)
            .child(summary_card)
            .child(action_card)
    }
}

// ---------------------------------------------------------------------------
// Root component
// ---------------------------------------------------------------------------

fn app() -> impl IntoElement {
    // Preferences persist across runs (language, appearance, default folder,
    // compression level), mirroring the keys the shipped UI keeps in storage.
    let loaded_prefs = use_hook(prefs::load_prefs);
    let loaded_lang = loaded_prefs.language;
    let loaded_theme = loaded_prefs.theme;
    let loaded_folder = loaded_prefs.default_folder;
    let loaded_level = loaded_prefs.compress_level;

    let mut lang_state = use_state(move || loaded_lang);
    let mut theme_choice = use_state(move || loaded_theme);
    let screen_state = use_state(|| Screen::Merge);
    let files = use_state(Vec::<FileEntry>::new);
    let selected = use_state(|| None::<u64>);
    let next_id = use_state(|| 1u64);
    let notice = use_state(|| None::<Notice>);
    let job = use_state(|| Job::Idle);
    let busy = use_state(|| false);
    let mut drag_hover = use_state(|| false);
    let run_seq = use_state(|| 1u64);
    // One shared output folder, like the shipped `store.defaultFolder`.
    let default_folder = use_state(move || loaded_folder);
    let merge_cancel = use_state(|| None::<Arc<AtomicBool>>);

    // Each tool keeps its own state so switching screens never disturbs a job.
    let split_entry = use_state(|| None::<FileEntry>);
    let split_next = use_state(|| 1u64);
    let split_mode = use_state(|| SplitMode::Ranges);
    let split_ranges = use_state(String::new);
    let split_every_n = use_state(String::new);
    let split_job = use_state(|| SplitJob::Idle);
    let split_busy = use_state(|| false);
    let split_run_seq = use_state(|| 1u64);
    let split_notice = use_state(|| None::<SplitNotice>);
    let split_cancel = use_state(|| None::<Arc<AtomicBool>>);
    let split_ctx = SplitCtx {
        entry: split_entry,
        mode: split_mode,
        ranges: split_ranges,
        every_n: split_every_n,
        folder: default_folder,
        job: split_job,
        busy: split_busy,
        run_seq: split_run_seq,
        next_id: split_next,
        notice: split_notice,
        cancel: split_cancel,
    };

    let compress_entry = use_state(|| None::<FileEntry>);
    let compress_level = use_state(move || loaded_level);
    let compress_job = use_state(|| CompressJob::Idle);
    let compress_busy = use_state(|| false);
    let compress_run_seq = use_state(|| 1u64);
    let compress_next = use_state(|| 1u64);
    let compress_notice = use_state(|| 0usize);
    let compress_cancel = use_state(|| None::<Arc<AtomicBool>>);
    let compress_ctx = CompressCtx {
        entry: compress_entry,
        level: compress_level,
        folder: default_folder,
        job: compress_job,
        busy: compress_busy,
        run_seq: compress_run_seq,
        next_id: compress_next,
        notice: compress_notice,
        cancel: compress_cancel,
    };

    let images_items = use_state(Vec::new);
    let images_page_size = use_state(|| PageSizeChoice::A4);
    let images_orientation = use_state(|| OrientationChoice::Auto);
    let images_fit_mode = use_state(|| FitChoice::Fit);
    let images_margin = use_state(|| "0".to_owned());
    let images_scan = use_state(|| ScanFilter::Off);
    let images_edits = use_state(BTreeMap::<u64, ScanEdits>::new);
    let images_preview = use_state(|| None::<u64>);
    let images_job = use_state(|| ImagesJob::Idle);
    let images_busy = use_state(|| false);
    let images_run_seq = use_state(|| 1u64);
    let images_next = use_state(|| 1u64);
    let images_notice = use_state(|| 0usize);
    let images_cancel = use_state(|| None::<Arc<AtomicBool>>);
    let images_ctx = ImagesCtx {
        items: images_items,
        page_size: images_page_size,
        orientation: images_orientation,
        fit_mode: images_fit_mode,
        margin: images_margin,
        scan: images_scan,
        edits: images_edits,
        preview: images_preview,
        folder: default_folder,
        job: images_job,
        busy: images_busy,
        run_seq: images_run_seq,
        next_id: images_next,
        notice: images_notice,
        cancel: images_cancel,
    };

    let pages_entry = use_state(|| None::<FileEntry>);
    let pages_mode = use_state(|| PagesMode::Extract);
    let pages_ranges = use_state(String::new);
    let pages_degrees = use_state(|| 90i32);
    let pages_job = use_state(|| PagesJob::Idle);
    let pages_busy = use_state(|| false);
    let pages_run_seq = use_state(|| 1u64);
    let pages_next = use_state(|| 1u64);
    let pages_notice = use_state(|| 0usize);
    let pages_cancel = use_state(|| None::<Arc<AtomicBool>>);
    let pages_preview = use_state(|| None::<u32>);
    let pages_announcement = use_state(String::new);
    let pages_shift = use_state(|| false);
    let pages_anchor = use_state(|| None::<u32>);
    let pages_ctx = PagesCtx {
        entry: pages_entry,
        mode: pages_mode,
        ranges: pages_ranges,
        degrees: pages_degrees,
        folder: default_folder,
        job: pages_job,
        busy: pages_busy,
        run_seq: pages_run_seq,
        next_id: pages_next,
        notice: pages_notice,
        cancel: pages_cancel,
        preview: pages_preview,
        announcement: pages_announcement,
        shift: pages_shift,
        anchor: pages_anchor,
    };

    let latex_source = use_state(String::new);
    let latex_job = use_state(|| LatexJob::Idle);
    let latex_busy = use_state(|| false);
    let latex_run_seq = use_state(|| 1u64);
    let latex_cancel = use_state(|| None::<Arc<AtomicBool>>);
    let latex_preview = use_state(|| None::<u32>);
    let latex_ctx = LatexCtx {
        source: latex_source,
        folder: default_folder,
        job: latex_job,
        busy: latex_busy,
        run_seq: latex_run_seq,
        cancel: latex_cancel,
        preview: latex_preview,
    };

    let show_licenses = use_state(|| false);
    let settings_ctx = SettingsCtx {
        lang: lang_state,
        theme: theme_choice,
        folder: default_folder,
        show_licenses,
    };

    // Save the four persistent preferences whenever one of them changes.
    // Writes are atomic (temp file + rename) and nothing is sent anywhere.
    use_side_effect(move || {
        let current = prefs::Prefs {
            language: *lang_state.read(),
            theme: *theme_choice.read(),
            default_folder: default_folder.read().clone(),
            compress_level: *compress_level.read(),
        };
        let _ = prefs::save_prefs(&current);
    });

    // Freya only pumps its async tasks while the tree is being redrawn, so the
    // root must subscribe to every job. Otherwise an active job stalls when its
    // screen is unmounted (for example while on another tab).
    let _split_job_keepalive = split_job.read().clone();
    let _merge_job_keepalive = job.read().clone();
    let _compress_job_keepalive = compress_job.read().clone();
    let _images_job_keepalive = images_job.read().clone();
    let _pages_job_keepalive = pages_job.read().clone();
    let _latex_job_keepalive = latex_job.read().clone();

    let theme = use_init_theme(|| freya_theme(&tokens(false), false));
    use_side_effect(move || {
        let is_dark = ThemeChoice::resolve_dark(*theme_choice.read());
        let mut theme = theme;
        theme.set(freya_theme(&tokens(is_dark), is_dark));
    });

    let lang = *lang_state.read();
    let is_dark = ThemeChoice::resolve_dark(*theme_choice.read());
    let screen = *screen_state.read();
    let tok = tokens(is_dark);
    let rtl = lang.is_rtl();
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let any_running = *busy.read()
        || *split_busy.read()
        || *compress_busy.read()
        || *images_busy.read()
        || *pages_busy.read()
        || *latex_busy.read()
        || job.read().is_running()
        || split_job.read().is_running()
        || compress_job.read().is_running()
        || images_job.read().is_running()
        || pages_job.read().is_running()
        || latex_job.read().is_running();

    let snapshot = files.read().clone();
    let cur_selected = *selected.read();
    let is_busy = *busy.read();
    let cur_notice = *notice.read();
    let drop_active = *drag_hover.read();

    let total_files = snapshot.len();
    let blocked = snapshot.iter().filter(|entry| entry.is_blocked()).count();
    let inspecting = snapshot
        .iter()
        .filter(|entry| entry.is_inspecting())
        .count();
    let pages: u64 = snapshot
        .iter()
        .filter(|entry| entry.is_ready())
        .filter_map(|entry| entry.pages)
        .map(u64::from)
        .sum();
    let size: u64 = snapshot
        .iter()
        .filter(|entry| !entry.is_blocked())
        .map(|entry| entry.size)
        .sum();
    let values = SummaryValues {
        files: total_files,
        pages,
        size,
        blocked,
        inspecting,
    };

    // ----- Top bar -------------------------------------------------------
    let theme_label = if is_dark {
        s.theme_to_light
    } else {
        s.theme_to_dark
    };
    let theme_btn = Button::new()
        .on_press(move |_| {
            let currently_dark = ThemeChoice::resolve_dark(*theme_choice.peek());
            theme_choice.set(if currently_dark {
                ThemeChoice::Light
            } else {
                ThemeChoice::Dark
            });
        })
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(34.))
                .padding(Gaps::new(6., 12., 6., 12.))
                .corner_radius(9.),
        )
        .theme_colors(outline_colors(
            &tok,
            tok.bg,
            tok.surface_hover,
            tok.border,
            tok.text,
        ))
        .child(
            label()
                .text(bidi(theme_label, rtl))
                .font_size(13.)
                .font_weight(FontWeight::MEDIUM),
        );
    let lang_btn = Button::new()
        .on_press(move |_| {
            let next = if *lang_state.peek() == Lang::Ar {
                Lang::En
            } else {
                Lang::Ar
            };
            lang_state.set(next);
        })
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(34.))
                .padding(Gaps::new(6., 12., 6., 12.))
                .corner_radius(9.),
        )
        .theme_colors(outline_colors(
            &tok,
            tok.bg,
            tok.surface_hover,
            tok.border,
            tok.text,
        ))
        .child(
            label()
                .text(s.lang_button)
                .font_size(13.)
                .font_weight(FontWeight::BOLD),
        );

    let brand = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(10.)
        .children(order(
            vec![
                rect()
                    .width(Size::px(36.))
                    .height(Size::px(36.))
                    .center()
                    .corner_radius(10.)
                    .background(tok.accent)
                    .child(
                        label()
                            .text("PDF")
                            .font_size(12.)
                            .font_weight(FontWeight::BOLD)
                            .color(tok.accent_contrast),
                    )
                    .into(),
                rect()
                    .width(Size::px(BRAND_TEXT_WIDTH))
                    .vertical()
                    .spacing(1.)
                    .cross_align(cross_start(rtl))
                    .child(
                        label()
                            .text(bidi(s.app_name, rtl))
                            .font_size(16.)
                            .font_weight(FontWeight::BOLD)
                            .color(tok.text)
                            .width(Size::fill())
                            .text_align(align)
                            .max_lines(1),
                    )
                    .into(),
            ],
            rtl,
        ));

    let top_controls = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(8.)
        .children(order(vec![theme_btn.into(), lang_btn.into()], rtl));

    let nav_tabs = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(4.)
        .padding(Gaps::new(4., 4., 4., 4.))
        .corner_radius(999.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .children(order(
            vec![
                nav_tab(
                    lang.split().nav_merge,
                    screen == Screen::Merge,
                    tok,
                    rtl,
                    Screen::Merge,
                    screen_state,
                ),
                nav_tab(
                    lang.split().nav_split,
                    screen == Screen::Split,
                    tok,
                    rtl,
                    Screen::Split,
                    screen_state,
                ),
                nav_tab(
                    lang.compress().nav,
                    screen == Screen::Compress,
                    tok,
                    rtl,
                    Screen::Compress,
                    screen_state,
                ),
                nav_tab(
                    lang.images().nav,
                    screen == Screen::Images,
                    tok,
                    rtl,
                    Screen::Images,
                    screen_state,
                ),
                nav_tab(
                    lang.pages().nav,
                    screen == Screen::Pages,
                    tok,
                    rtl,
                    Screen::Pages,
                    screen_state,
                ),
                nav_tab(
                    lang.latex().nav,
                    screen == Screen::Latex,
                    tok,
                    rtl,
                    Screen::Latex,
                    screen_state,
                ),
                nav_tab(
                    lang.settings().nav,
                    screen == Screen::Settings,
                    tok,
                    rtl,
                    Screen::Settings,
                    screen_state,
                ),
            ],
            rtl,
        ));

    let top_bar = rect()
        .width(Size::fill())
        .height(Size::px(58.))
        .horizontal()
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .padding(Gaps::new(0., 20., 0., 20.))
        .background(tok.surface)
        .border(Border::new().fill(tok.border).width(BorderWidth {
            top: 0.,
            right: 0.,
            bottom: 1.,
            left: 0.,
        }))
        .children(order(
            vec![brand.into(), nav_tabs.into(), top_controls.into()],
            rtl,
        ));

    let main_area: Element = match screen {
        Screen::Split => split::split_screen(lang, tok, drop_active, split_ctx),
        Screen::Compress => compress::compress_screen(lang, tok, drop_active, compress_ctx),
        Screen::Images => images::images_screen(lang, tok, drop_active, images_ctx),
        Screen::Pages => pages::pages_screen(lang, tok, drop_active, pages_ctx),
        Screen::Latex => latex_screen::latex_screen(lang, tok, latex_ctx),
        Screen::Settings => settings::settings_screen(lang, tok, settings_ctx, any_running),
        Screen::Merge => {
            // ----- Left column: heading + toolbar + list --------------------------
            let heading = rect()
                .width(Size::fill())
                .vertical()
                .spacing(3.)
                .cross_align(cross_start(rtl))
                .child(
                    label()
                        .text(bidi(s.screen_title, rtl))
                        .font_size(26.)
                        .font_weight(FontWeight::BOLD)
                        .color(tok.text)
                        .width(Size::fill())
                        .text_align(align),
                )
                .child(
                    label()
                        .text(bidi(s.screen_desc, rtl))
                        .font_size(15.)
                        .color(tok.muted)
                        .width(Size::fill())
                        .text_align(align),
                )
                .child(
                    label()
                        .text(bidi(s.info_note, rtl))
                        .font_size(12.)
                        .color(tok.accent)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );

            let mut toolbar_items: Vec<Element> = Vec::new();
            {
                let (bg, hover, fg) = if is_busy {
                    (tok.border, tok.border, tok.muted)
                } else {
                    (tok.accent, tok.accent_strong, tok.accent_contrast)
                };
                toolbar_items.push(
                    Button::new()
                        .enabled(!is_busy)
                        .on_press(move |_| {
                            open_files_dialog(lang, files, selected, next_id, notice, busy, job)
                        })
                        .theme_layout(
                            ButtonLayoutThemePartial::new()
                                .height(Size::px(42.))
                                .padding(Gaps::new(9., 16., 9., 16.))
                                .corner_radius(10.),
                        )
                        .theme_colors(
                            ButtonColorsThemePartial::new()
                                .background(bg)
                                .hover_background(hover)
                                .border_fill(Color::TRANSPARENT)
                                .focus_border_fill(tok.accent_contrast)
                                .color(fg),
                        )
                        .child(
                            label()
                                .text(bidi(s.add_files, rtl))
                                .font_size(15.)
                                .font_weight(FontWeight::SEMI_BOLD),
                        )
                        .into(),
                );
            }
            {
                let (fg, border) = if is_busy {
                    (tok.muted, tok.border)
                } else {
                    (tok.text, tok.border_strong)
                };
                toolbar_items.push(
                    Button::new()
                        .enabled(!is_busy)
                        .on_press(move |_| {
                            open_folder_dialog(lang, files, selected, next_id, notice, busy, job)
                        })
                        .theme_layout(
                            ButtonLayoutThemePartial::new()
                                .height(Size::px(42.))
                                .padding(Gaps::new(9., 16., 9., 16.))
                                .corner_radius(10.),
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
                                .text(bidi(s.add_folder, rtl))
                                .font_size(15.)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .into(),
                );
            }
            {
                let can_clear = !is_busy && total_files > 0;
                let mut clear_files = files;
                let mut clear_selected = selected;
                let mut clear_notice = notice;
                let clear_job = job;
                toolbar_items.push(
                    Button::new()
                        .enabled(can_clear)
                        .on_press(move |_| {
                            clear_files.write().clear();
                            clear_selected.set(None);
                            clear_notice.set_if_modified(None);
                            reset_job_if_idle(clear_job);
                        })
                        .theme_layout(
                            ButtonLayoutThemePartial::new()
                                .height(Size::px(42.))
                                .padding(Gaps::new(9., 14., 9., 14.))
                                .corner_radius(10.),
                        )
                        .theme_colors(outline_colors(
                            &tok,
                            Color::TRANSPARENT,
                            tok.surface_hover,
                            Color::TRANSPARENT,
                            if can_clear { tok.text } else { tok.muted },
                        ))
                        .child(
                            label()
                                .text(bidi(s.clear_all, rtl))
                                .font_size(14.)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .into(),
                );
            }
            let primary_group = rect()
                .horizontal()
                .cross_align(Alignment::Center)
                .spacing(8.)
                .children(order(toolbar_items, rtl));
            let toolbar = rect()
                .width(Size::fill())
                .horizontal()
                .cross_align(Alignment::Center)
                .main_align(if rtl {
                    Alignment::End
                } else {
                    Alignment::Start
                })
                .child(primary_group);

            // ----- Notice ---------------------------------------------------------
            let notice_text = cur_notice.and_then(|n| {
                if n.folder_empty {
                    Some(lang.notice_folder_empty().to_owned())
                } else {
                    let text = lang.notice_filtered(n.ignored, n.duplicates);
                    (!text.is_empty()).then_some(text)
                }
            });
            let notice_bar: Option<Element> = notice_text.map(|text| {
                rect()
                    .width(Size::fill())
                    .padding(Gaps::new(8., 12., 8., 12.))
                    .corner_radius(10.)
                    .background(tok.warning_soft)
                    .child(
                        label()
                            .text(bidi(&text, rtl))
                            .font_size(13.)
                            .color(tok.warning)
                            .width(Size::fill())
                            .text_align(align),
                    )
                    .into()
            });

            // ----- List panel -----------------------------------------------------
            let list_area: Element = if total_files == 0 {
                let cta_files = files;
                let cta_selected = selected;
                let cta_next = next_id;
                let cta_notice = notice;
                let cta_busy = busy;
                let cta_job = job;
                let cta = Button::new()
                    .on_press(move |_| {
                        open_files_dialog(
                            lang,
                            cta_files,
                            cta_selected,
                            cta_next,
                            cta_notice,
                            cta_busy,
                            cta_job,
                        )
                    })
                    .theme_layout(
                        ButtonLayoutThemePartial::new()
                            .height(Size::px(44.))
                            .padding(Gaps::new(10., 18., 10., 18.))
                            .corner_radius(10.),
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
                            .text(bidi(s.empty_cta, rtl))
                            .font_size(15.)
                            .font_weight(FontWeight::SEMI_BOLD),
                    );
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .min_height(Size::px(0.))
                    .center()
                    .padding(Gaps::new(20., 20., 20., 20.))
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::fill())
                            .min_height(Size::px(0.))
                            .center()
                            .vertical()
                            .spacing(10.)
                            .padding(Gaps::new(16., 16., 16., 16.))
                            .corner_radius(14.)
                            .background(if drop_active { tok.accent_soft } else { tok.bg })
                            .border(
                                Border::new()
                                    .fill(if drop_active {
                                        tok.accent
                                    } else {
                                        tok.border_strong
                                    })
                                    .width(2.),
                            )
                            .child(empty_icon(tok))
                            .child(
                                label()
                                    .text(bidi(s.empty_title, rtl))
                                    .font_size(20.)
                                    .font_weight(FontWeight::BOLD)
                                    .color(tok.text)
                                    .width(Size::fill())
                                    .text_align(TextAlign::Center),
                            )
                            .child(
                                label()
                                    .text(bidi(
                                        if drop_active {
                                            s.drop_hint_active
                                        } else {
                                            s.empty_desc
                                        },
                                        rtl,
                                    ))
                                    .font_size(15.)
                                    .color(tok.muted)
                                    .width(Size::px(430.))
                                    .text_align(TextAlign::Center),
                            )
                            .child(cta)
                            .child(
                                label()
                                    .text(bidi(s.empty_drop, rtl))
                                    .font_size(13.)
                                    .color(tok.muted)
                                    .width(Size::fill())
                                    .text_align(TextAlign::Center),
                            ),
                    )
                    .into()
            } else {
                let list_data = ListData {
                    files: snapshot.clone(),
                    lang,
                    tok,
                    selected: cur_selected,
                    busy: is_busy,
                };
                let list = VirtualScrollView::new_with_data(
                    list_data,
                    move |item, data: &ListData| -> Element {
                        match data.files.get(item.index) {
                            Some(entry) => {
                                let row = FileRow {
                                    key: DiffKey::None,
                                    entry: entry.clone(),
                                    index: item.index,
                                    total: data.files.len(),
                                    lang: data.lang,
                                    tok: data.tok,
                                    selected: data.selected == Some(entry.id),
                                    busy: data.busy,
                                    files,
                                    selected_state: selected,
                                    job,
                                };
                                row.key(entry.id).into()
                            }
                            None => rect().key(item.index).into(),
                        }
                    },
                )
                .length(total_files)
                .item_size(ROW_HEIGHT)
                .auto_hide_scrollbars(false)
                .scroll_with_arrows(true)
                .width(Size::fill())
                .height(Size::fill());

                let count_badge = rect()
                    .padding(Gaps::new(3., 9., 3., 9.))
                    .corner_radius(999.)
                    .background(tok.accent_soft)
                    .child(
                        label()
                            .text(bidi(&lang.files_badge(total_files), rtl))
                            .font_size(12.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(tok.accent)
                            .font_tabular(),
                    );

                let header_title = rect()
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(8.)
                    .children(order(
                        vec![
                            label()
                                .text(bidi(s.list_title, rtl))
                                .font_size(15.)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(tok.text)
                                .into(),
                            count_badge.into(),
                        ],
                        rtl,
                    ));

                let header = rect()
                    .width(Size::fill())
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .main_align(Alignment::SpaceBetween)
                    .padding(Gaps::new(10., 16., 10., 16.))
                    .children(order(
                        vec![
                            header_title.into(),
                            label()
                                .text(bidi(s.list_hint, rtl))
                                .font_size(12.)
                                .color(tok.muted)
                                .into(),
                        ],
                        rtl,
                    ));

                let footer = rect()
                    .width(Size::fill())
                    .padding(Gaps::new(8., 16., 8., 16.))
                    .child(
                        label()
                            .text(bidi(s.footer_shortcuts, rtl))
                            .font_size(12.)
                            .color(tok.muted)
                            .width(Size::fill())
                            .text_align(align)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    );

                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .min_height(Size::px(0.))
                    .vertical()
                    .content(Content::flex())
                    .overflow(Overflow::Clip)
                    .corner_radius(14.)
                    .background(if drop_active {
                        tok.accent_soft
                    } else {
                        tok.surface
                    })
                    .border(
                        Border::new()
                            .fill(if drop_active { tok.accent } else { tok.border })
                            .width(if drop_active { 2. } else { 1. }),
                    )
                    .child(header)
                    .child(divider(tok))
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::flex(1.))
                            .min_height(Size::px(0.))
                            .child(list),
                    )
                    .child(divider(tok))
                    .child(footer)
                    .into()
            };

            let mut left_children: Vec<Element> = vec![heading.into(), toolbar.into()];
            if let Some(bar) = notice_bar {
                left_children.push(bar);
            }
            left_children.push(list_area);

            let left_col = rect()
                .width(Size::flex(1.))
                .min_width(Size::px(0.))
                .height(Size::fill())
                .vertical()
                .content(Content::flex())
                .spacing(12.)
                .cross_align(cross_start(rtl))
                .children(left_children);

            let side_col: Element = SummaryPanel {
                values,
                lang,
                tok,
                job,
                busy,
                files,
                run_seq,
                folder: default_folder,
                cancel: merge_cancel,
            }
            .into();

            rect()
                .width(Size::fill())
                .height(Size::fill())
                .horizontal()
                .content(Content::flex())
                .spacing(18.)
                .padding(Gaps::new(20., 24., 20., 24.))
                .children(order(vec![left_col.into(), side_col], rtl))
                .into()
        }
    };

    // ----- Root -----------------------------------------------------------
    let large_preview = if screen == Screen::Pages {
        thumbs::preview_modal(lang, tok, pages_ctx)
    } else if screen == Screen::Images {
        images::preview_modal(lang, tok, images_ctx)
    } else if screen == Screen::Latex {
        latex_screen::preview_modal(lang, tok, latex_ctx)
    } else {
        None
    };
    let mut root = rect()
        .width(Size::fill())
        .height(Size::fill())
        .vertical()
        .background(tok.bg)
        .color(tok.text)
        .font_family("Cairo")
        .on_file_drop(move |e: Event<FileEventData>| {
            drag_hover.set_if_modified(false);
            let paths = e.data().file_paths.clone();
            match screen {
                Screen::Merge => {
                    add_dropped(paths, files, selected, next_id, notice, job);
                }
                Screen::Split => split::add_dropped(paths, split_ctx),
                Screen::Compress => compress::add_dropped(paths, compress_ctx),
                Screen::Images => images::add_dropped(paths, images_ctx),
                Screen::Pages => pages::add_dropped(paths, pages_ctx),
                Screen::Latex => {}
                Screen::Settings => {}
            }
        })
        .on_global_file_hover(move |_| drag_hover.set_if_modified(true))
        .on_global_file_hover_cancelled(move |_| drag_hover.set_if_modified(false))
        .on_global_key_down(move |e: Event<KeyboardEventData>| {
            // Press events carry no modifiers, so track Shift from key events
            // for thumbnail range selection.
            {
                let mut shift = pages_shift;
                shift.set_if_modified(e.modifiers.contains(Modifiers::SHIFT));
            }
            if screen == Screen::Pages && pages_ctx.preview.peek().is_some() {
                match &e.key {
                    Key::Named(NamedKey::Escape) => {
                        e.prevent_default();
                        thumbs::close_preview(pages_ctx);
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        e.prevent_default();
                        let rtl_now = (*lang_state.peek()).is_rtl();
                        thumbs::preview_step(pages_ctx, if rtl_now { 1 } else { -1 });
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        e.prevent_default();
                        let rtl_now = (*lang_state.peek()).is_rtl();
                        thumbs::preview_step(pages_ctx, if rtl_now { -1 } else { 1 });
                    }
                    _ => {}
                }
                return;
            }
            if screen == Screen::Images && images_ctx.preview.peek().is_some() {
                if let Key::Named(NamedKey::Escape) = &e.key {
                    e.prevent_default();
                    images::close_preview(images_ctx);
                }
                return;
            }
            if screen == Screen::Latex && latex_ctx.preview.peek().is_some() {
                match &e.key {
                    Key::Named(NamedKey::Escape) => {
                        e.prevent_default();
                        latex_screen::close_preview(latex_ctx);
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        e.prevent_default();
                        let rtl_now = (*lang_state.peek()).is_rtl();
                        latex_screen::preview_step(latex_ctx, if rtl_now { 1 } else { -1 });
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        e.prevent_default();
                        let rtl_now = (*lang_state.peek()).is_rtl();
                        latex_screen::preview_step(latex_ctx, if rtl_now { -1 } else { 1 });
                    }
                    _ => {}
                }
                return;
            }
            let alt = e.modifiers.contains(Modifiers::ALT);
            let ctrl = e.modifiers.contains(Modifiers::CONTROL);
            match &e.key {
                Key::Character(c) if ctrl && c.as_str().eq_ignore_ascii_case("o") => {
                    e.prevent_default();
                    let current_lang = *lang_state.peek();
                    match screen {
                        Screen::Merge => open_files_dialog(
                            current_lang,
                            files,
                            selected,
                            next_id,
                            notice,
                            busy,
                            job,
                        ),
                        Screen::Split => split::pick_file(split_ctx, current_lang),
                        Screen::Compress => compress::pick_file(compress_ctx, current_lang),
                        Screen::Images => images::pick_images(images_ctx, current_lang),
                        Screen::Pages => pages::pick_file(pages_ctx, current_lang),
                        Screen::Latex => {}
                        Screen::Settings => {}
                    }
                }
                Key::Named(NamedKey::ArrowUp) if alt && screen == Screen::Merge => {
                    let current = *selected.peek();
                    if let Some(id) = current {
                        move_entry(files, selected, job, id, -1);
                        e.stop_propagation();
                    }
                }
                Key::Named(NamedKey::ArrowDown) if alt && screen == Screen::Merge => {
                    let current = *selected.peek();
                    if let Some(id) = current {
                        move_entry(files, selected, job, id, 1);
                        e.stop_propagation();
                    }
                }
                Key::Named(NamedKey::Delete) if !ctrl && !alt && screen == Screen::Merge => {
                    if !*busy.peek() {
                        let current = *selected.peek();
                        if let Some(id) = current {
                            remove_entry(files, selected, job, id);
                        }
                    }
                }
                Key::Named(NamedKey::Escape) => match screen {
                    Screen::Split => split::cancel_split(split_ctx),
                    Screen::Compress => compress::cancel_compress(compress_ctx),
                    Screen::Images => images::cancel_images(images_ctx),
                    Screen::Pages => pages::cancel_pages(pages_ctx),
                    Screen::Latex => latex_screen::cancel_compile(latex_ctx),
                    Screen::Merge => cancel_job(job, merge_cancel),
                    Screen::Settings => {}
                },
                _ => {}
            }
        })
        .on_global_key_up(move |e: Event<KeyboardEventData>| {
            let mut shift = pages_shift;
            shift.set_if_modified(e.modifiers.contains(Modifiers::SHIFT));
        })
        .child(top_bar)
        .child(main_area);
    if let Some(modal) = large_preview {
        root = root.child(modal);
    }
    root
}

fn nav_tab(
    label_text: &str,
    active: bool,
    tok: Tokens,
    rtl: bool,
    target: Screen,
    mut screen_state: State<Screen>,
) -> Element {
    let (bg, hover, border, fg) = if active {
        (tok.accent_soft, tok.accent_soft, tok.accent, tok.accent)
    } else {
        (
            Color::TRANSPARENT,
            tok.surface_hover,
            Color::TRANSPARENT,
            tok.muted,
        )
    };
    Button::new()
        .on_press(move |_| screen_state.set(target))
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(34.))
                .padding(Gaps::new(5., 12., 5., 12.))
                .corner_radius(999.),
        )
        .theme_colors(outline_colors(&tok, bg, hover, border, fg))
        .child(
            label()
                .text(bidi(label_text, rtl))
                .font_size(14.)
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                }),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge_inputs(pages: &[u32]) -> Vec<(String, PathBuf, u32)> {
        pages
            .iter()
            .enumerate()
            .map(|(index, &count)| {
                (
                    format!("file-{}.pdf", index + 1),
                    PathBuf::from(format!("C:/docs/file-{}.pdf", index + 1)),
                    count,
                )
            })
            .collect()
    }

    #[test]
    fn merge_progress_maps_pages_to_completed_files_and_current_name() {
        let files = merge_inputs(&[2, 3, 1]);
        assert_eq!(merge_progress_at(&files, 0), (0, "file-1.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 1), (0, "file-1.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 2), (1, "file-2.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 4), (1, "file-2.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 5), (2, "file-3.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 6), (3, "file-3.pdf".to_owned()));
        assert_eq!(merge_progress_at(&files, 99), (3, "file-3.pdf".to_owned()));
    }

    #[test]
    fn merge_errors_expose_the_offending_file_name() {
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
            (
                PdfError::FileNotFound {
                    path: "C:/docs/مفقود.pdf".into(),
                },
                Some("مفقود.pdf"),
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error_file_name(&error).as_deref(), expected);
        }
        assert_eq!(error_file_name(&PdfError::Cancelled), None);
        assert_eq!(
            error_file_name(&PdfError::InvalidInput { reason: "test" }),
            None
        );
        assert_eq!(
            error_file_name(&PdfError::Io(std::io::Error::other("disk"))),
            None
        );
    }

    #[test]
    fn merge_result_texts_are_localized_and_name_the_output() {
        let done_ar = Lang::Ar.job_done_desc(2, 620, 230, "merged_1.pdf");
        assert!(done_ar.contains("merged_1.pdf"));
        assert!(done_ar.contains("620"));
        let done_en = Lang::En.job_done_desc(2, 620, 230, "merged.pdf");
        assert!(done_en.contains("merged.pdf"));
        assert!(done_en.contains("2 files"));
        let cancel_ar = Lang::Ar.job_cancelled_desc(6, 12, 3043, 6000);
        assert!(cancel_ar.contains("لم يُكتب أي ملف."));
        let cancel_en = Lang::En.job_cancelled_desc(6, 12, 3043, 6000);
        assert!(cancel_en.contains("No file was written."));

        let protected_ar =
            Lang::Ar.merge_failure_detail("PASSWORD_PROTECTED", Some("محمي.pdf"), None);
        assert!(protected_ar.contains("محمي.pdf"));
        let protected_en =
            Lang::En.merge_failure_detail("PASSWORD_PROTECTED", Some("محمي.pdf"), None);
        assert!(protected_en.contains("password-protected"));
        let folder_ar = Lang::Ar.merge_failure_detail("IO", None, Some("D:/out"));
        assert!(folder_ar.contains("D:/out"));
        let folder_en = Lang::En.merge_failure_detail("IO", None, Some("D:/out"));
        assert!(folder_en.contains("D:/out"));
        let fallback = Lang::En.merge_failure_detail("INVALID_RANGE", None, None);
        assert!(fallback.contains("INVALID_RANGE"));
    }
}

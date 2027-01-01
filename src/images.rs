//! Native Images to PDF screen: several images with reorder/remove,
//! unsupported formats flagged, page size / orientation / margin / fit options,
//! scan enhancement modes, and a real `pdf_core` run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freya::elements::image::ImageHandle;
use freya::engine::prelude::{
    Canvas as SkCanvas, Color as SkColor, Data as SkData, Image as SkImage, Paint as SkPaint,
    PaintCap, PaintJoin, PaintStyle, PathBuilder, PathFillType, Point as SkPoint, Rect as SkRect,
};
use freya::prelude::*;
use pdf_core::{
    FitMode as CoreFitMode, ImageOptions, Orientation as CoreOrientation, PageSize as CorePageSize,
    PdfError,
};

use crate::compress::{base_name, suggested_file_name};
use crate::i18n::{bidi, bidi_auto, Lang};
use crate::scan::{self, NormQuad, PreviewSession, ScanEdits, ScanFilter};
use crate::theme::Tokens;
use crate::widgets::{
    action_card, cancel_button, cards_row, cta_button, folder_path_box, heading, input_field,
    output_name_box, panel_shell, run_button, screen_frame, segmented_row, side_column,
    small_outline_button, summary_card, text_input, OptionCard,
};
use crate::{
    cross_start, divider, empty_icon, error_file_name, is_activation_press, order, progress_bar,
    result_box, stat_row,
};

const PROGRESS_POLL_MS: u64 = 50;
const IMAGE_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];
const PREVIEW_DEBOUNCE_MS: u64 = 180;
const THUMB_DEBOUNCE_MS: u64 = 220;
const CONTRAST_STEP: i16 = 5;
const CONTRAST_FAST_STEP: i16 = 20;
const CONTRAST_LIMIT: i16 = 100;
const FILTERS: [ScanFilter; 4] = [
    ScanFilter::Off,
    ScanFilter::Color,
    ScanFilter::Gray,
    ScanFilter::Bw,
];

fn filter_index(filter: ScanFilter) -> usize {
    match filter {
        ScanFilter::Off => 0,
        ScanFilter::Color => 1,
        ScanFilter::Gray => 2,
        ScanFilter::Bw => 3,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PageSizeChoice {
    A4,
    Letter,
    FitImage,
}

impl PageSizeChoice {
    const fn core(self) -> CorePageSize {
        match self {
            PageSizeChoice::A4 => CorePageSize::A4,
            PageSizeChoice::Letter => CorePageSize::Letter,
            PageSizeChoice::FitImage => CorePageSize::FitImage,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrientationChoice {
    Auto,
    Portrait,
    Landscape,
}

impl OrientationChoice {
    const fn core(self) -> CoreOrientation {
        match self {
            OrientationChoice::Auto => CoreOrientation::Auto,
            OrientationChoice::Portrait => CoreOrientation::Portrait,
            OrientationChoice::Landscape => CoreOrientation::Landscape,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FitChoice {
    Fit,
    Fill,
}

impl FitChoice {
    const fn core(self) -> CoreFitMode {
        match self {
            FitChoice::Fit => CoreFitMode::Fit,
            FitChoice::Fill => CoreFitMode::Fill,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImageEntry {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub supported: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImagesPhase {
    Scanning,
    Converting,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ImagesJob {
    Idle,
    Running {
        run_id: u64,
        phase: ImagesPhase,
        done: u32,
        total: u32,
        fraction: f32,
    },
    Done {
        count: usize,
        output: String,
        scanned: bool,
    },
    Cancelled,
    Failed {
        code: &'static str,
        file: Option<String>,
        folder: Option<String>,
    },
}

impl ImagesJob {
    pub fn is_running(&self) -> bool {
        matches!(self, ImagesJob::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct ImagesCtx {
    pub items: State<Vec<ImageEntry>>,
    pub page_size: State<PageSizeChoice>,
    pub orientation: State<OrientationChoice>,
    pub fit_mode: State<FitChoice>,
    pub margin: State<String>,
    pub scan: State<ScanFilter>,
    /// Per-image crop, rotation, and contrast chosen in the preview modal.
    pub edits: State<BTreeMap<u64, ScanEdits>>,
    pub preview: State<Option<u64>>,
    pub folder: State<Option<PathBuf>>,
    pub job: State<ImagesJob>,
    pub busy: State<bool>,
    pub run_seq: State<u64>,
    pub next_id: State<u64>,
    pub notice: State<usize>,
    pub cancel: State<Option<Arc<AtomicBool>>>,
}

struct ImagesShared {
    phase: ImagesPhase,
    done: u32,
    total: u32,
    result: Option<Result<(), PdfError>>,
}

impl ImagesShared {
    fn set_scan(&mut self, done: u32, total: u32) {
        self.phase = ImagesPhase::Scanning;
        self.total = total;
        self.done = done.min(total);
    }

    fn set_convert(&mut self, current: u32, total: u32) {
        self.phase = ImagesPhase::Converting;
        self.total = total;
        self.done = current.min(total);
    }
}

fn lock_shared(shared: &Mutex<ImagesShared>) -> std::sync::MutexGuard<'_, ImagesShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Pure mirror of the shipped margin grammar `^[0-9]+(\.[0-9]+)?$` plus the
/// 0–50 mm range. Returns `None` for anything else.
pub fn parse_margin(raw: &str) -> Option<f32> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split('.');
    let whole = parts.next()?;
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(frac) = parts.next() {
        if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    let value = text.parse::<f32>().ok()?;
    (value.is_finite() && (0.0..=50.0).contains(&value)).then_some(value)
}

pub fn format_margin(value: f32) -> String {
    if value.fract().abs() < f32::EPSILON {
        format!("{value:.0} mm")
    } else {
        format!("{value} mm")
    }
}

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.as_str()))
}

fn extension_label(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_uppercase)
        .unwrap_or_default()
}

fn duplicate_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn reset_job_if_idle(job: State<ImagesJob>) {
    let mut job = job;
    if !matches!(&*job.peek(), ImagesJob::Running { .. } | ImagesJob::Idle) {
        job.set(ImagesJob::Idle);
    }
}

pub fn edits_in_map(map: &BTreeMap<u64, ScanEdits>, id: u64) -> ScanEdits {
    map.get(&id).copied().unwrap_or_default().sanitized()
}

pub fn set_edits_in_map(map: &mut BTreeMap<u64, ScanEdits>, id: u64, edits: ScanEdits) {
    let clean = edits.sanitized();
    if clean.is_neutral() {
        map.remove(&id);
    } else {
        map.insert(id, clean);
    }
}

fn edits_for(ctx: ImagesCtx, id: u64) -> ScanEdits {
    let map = ctx.edits.peek();
    edits_in_map(&map, id)
}

fn write_edits(ctx: ImagesCtx, id: u64, edits: ScanEdits) {
    let mut state = ctx.edits;
    set_edits_in_map(&mut state.write(), id, edits);
}

fn mutate_edits(ctx: ImagesCtx, id: u64, change: impl FnOnce(&mut ScanEdits)) {
    let mut edits = edits_for(ctx, id);
    change(&mut edits);
    write_edits(ctx, id, edits);
}

// ---------------------------------------------------------------------------
// State handlers
// ---------------------------------------------------------------------------

fn add_paths(ctx: ImagesCtx, mut paths: Vec<PathBuf>) {
    if *ctx.busy.peek() || paths.is_empty() {
        return;
    }
    let existing: Vec<String> = ctx
        .items
        .peek()
        .iter()
        .map(|entry| duplicate_key(&entry.path))
        .collect();
    let mut seen = existing;
    let mut duplicates = 0usize;
    let mut fresh: Vec<ImageEntry> = Vec::new();
    let mut next_id = ctx.next_id;
    for path in paths.drain(..) {
        let key = duplicate_key(&path);
        if seen.contains(&key) {
            duplicates += 1;
            continue;
        }
        seen.push(key);
        let id = *next_id.peek();
        next_id.set(id.saturating_add(1));
        fresh.push(ImageEntry {
            id,
            name: file_name_of(&path),
            supported: is_supported_image(&path),
            path,
        });
    }
    if !fresh.is_empty() {
        let mut items = ctx.items;
        items.write().extend(fresh);
        reset_job_if_idle(ctx.job);
    }
    let mut notice = ctx.notice;
    notice.set_if_modified(duplicates);
}

pub fn add_dropped(paths: Vec<PathBuf>, ctx: ImagesCtx) {
    add_paths(ctx, paths);
}

pub fn pick_images(ctx: ImagesCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    let sp = lang.images();
    let picked = rfd::FileDialog::new()
        .set_title(sp.dialog_pick_title)
        .add_filter(sp.image_filter, &IMAGE_EXTENSIONS)
        .pick_files();
    if let Some(paths) = picked {
        add_paths(ctx, paths);
    }
}

pub fn move_image(ctx: ImagesCtx, index: usize, delta: isize) {
    if *ctx.busy.peek() {
        return;
    }
    let mut items = ctx.items;
    let mut guard = items.write();
    let len = guard.len();
    let target = if delta < 0 {
        index.checked_sub(delta.unsigned_abs())
    } else {
        index.checked_add(delta.unsigned_abs())
    };
    match target {
        Some(other) if other < len => {
            guard.swap(index, other);
            drop(guard);
            reset_job_if_idle(ctx.job);
        }
        _ => {}
    }
}

pub fn remove_image(ctx: ImagesCtx, id: u64) {
    if *ctx.busy.peek() {
        return;
    }
    let mut items = ctx.items;
    let removed = {
        let mut guard = items.write();
        let before = guard.len();
        guard.retain(|entry| entry.id != id);
        guard.len() != before
    };
    if removed {
        let mut edits = ctx.edits;
        edits.write().remove(&id);
        reset_job_if_idle(ctx.job);
    }
}

pub fn open_preview(ctx: ImagesCtx, id: u64) {
    if *ctx.busy.peek() {
        return;
    }
    if !ctx
        .items
        .peek()
        .iter()
        .any(|entry| entry.id == id && entry.supported)
    {
        return;
    }
    let mut preview = ctx.preview;
    preview.set(Some(id));
}

pub fn close_preview(ctx: ImagesCtx) {
    let mut preview = ctx.preview;
    preview.set_if_modified(None);
}

fn job_fraction(scanned: bool, phase: ImagesPhase, done: u32, total: u32) -> f32 {
    let ratio = if total == 0 {
        0.0
    } else {
        (done.min(total) as f32 / total as f32).clamp(0.0, 1.0)
    };
    match (scanned, phase) {
        (true, ImagesPhase::Scanning) => 0.75 * ratio,
        (true, ImagesPhase::Converting) => 0.75 + 0.25 * ratio,
        (false, _) => ratio,
    }
}

/// Scan mode plus per-image edits passed to the worker thread.
struct ScanRequest<'a> {
    filter: ScanFilter,
    edits: &'a [ScanEdits],
}

fn run_scan_job(
    inputs: Vec<PathBuf>,
    options: ImageOptions,
    output: &Path,
    request: ScanRequest<'_>,
    run_id: u64,
    shared: &Arc<Mutex<ImagesShared>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), PdfError> {
    let total = u32::try_from(inputs.len()).map_err(|_| PdfError::InvalidInput {
        reason: "too many input images",
    })?;
    let temp = scan::TempImages::new(run_id)?;
    let mut processed: Vec<PathBuf> = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(PdfError::Cancelled);
        }
        let output_page = temp.path_for(index, request.filter.extension());
        let edits = request.edits.get(index).copied().unwrap_or_default();
        scan::process_image_with_edits(input, &output_page, request.filter, edits, cancel)?;
        processed.push(output_page);
        let done = u32::try_from(index + 1).map_err(|_| PdfError::InvalidInput {
            reason: "too many input images",
        })?;
        lock_shared(shared).set_scan(done, total);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(PdfError::Cancelled);
    }
    lock_shared(shared).set_convert(0, total);
    let progress_shared = shared.clone();
    let progress = move |current: u32, total: u32| {
        lock_shared(&progress_shared).set_convert(current, total);
    };
    pdf_core::images_to_pdf(processed, options, output, &progress, cancel)
}

fn start_images(ctx: ImagesCtx, lang: Lang) {
    if *ctx.busy.peek() {
        return;
    }
    close_preview(ctx);
    let sp = lang.images();
    let items = ctx.items.peek().clone();
    if items.is_empty() || items.iter().any(|item| !item.supported) {
        return;
    }
    let Some(margin_mm) = parse_margin(&ctx.margin.peek()) else {
        return;
    };
    let Some(output_dir) = ctx.folder.peek().clone() else {
        return;
    };
    let folder_text = output_dir.display().to_string();
    if !output_dir.is_dir() {
        let mut job = ctx.job;
        job.set(ImagesJob::Failed {
            code: "INVALID_INPUT",
            file: None,
            folder: Some(folder_text),
        });
        return;
    }
    let base = items
        .first()
        .map(|item| base_name(&item.path))
        .unwrap_or_default();
    let desired = output_dir.join(suggested_file_name(&base, sp.default_suffix));
    let output_path = match pdf_core::unique_output_path(&desired) {
        Ok(path) => path,
        Err(error) => {
            let mut job = ctx.job;
            job.set(ImagesJob::Failed {
                code: error.code().as_str(),
                file: error_file_name(&error),
                folder: Some(folder_text),
            });
            return;
        }
    };
    let page_size = *ctx.page_size.peek();
    let fit_mode = if page_size == PageSizeChoice::FitImage {
        FitChoice::Fit
    } else {
        *ctx.fit_mode.peek()
    };
    let options = ImageOptions {
        page_size: page_size.core(),
        orientation: ctx.orientation.peek().core(),
        margin_mm,
        fit_mode: fit_mode.core(),
    };
    let filter = *ctx.scan.peek();
    let scanned = filter.is_on();
    let inputs: Vec<PathBuf> = items.iter().map(|item| item.path.clone()).collect();
    let image_edits: Vec<ScanEdits> = items.iter().map(|item| edits_for(ctx, item.id)).collect();
    let count = items.len();
    let total_count = u32::try_from(count).unwrap_or(u32::MAX);
    let initial_phase = if scanned {
        ImagesPhase::Scanning
    } else {
        ImagesPhase::Converting
    };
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
        job.set(if scanned {
            ImagesJob::Running {
                run_id,
                phase: initial_phase,
                done: 0,
                total: total_count,
                fraction: 0.0,
            }
        } else {
            ImagesJob::Running {
                run_id,
                phase: initial_phase,
                done: 0,
                total: 0,
                fraction: 0.0,
            }
        });
    }

    let shared = Arc::new(Mutex::new(ImagesShared {
        phase: initial_phase,
        done: 0,
        total: if scanned { total_count } else { 0 },
        result: None,
    }));
    let worker_shared = shared.clone();
    let worker_cancel = cancel_flag.clone();
    let worker_output = output_path.clone();
    let spawned = std::thread::Builder::new()
        .name("freya-images".to_owned())
        .spawn(move || {
            let result = if scanned {
                run_scan_job(
                    inputs,
                    options,
                    &worker_output,
                    ScanRequest {
                        filter,
                        edits: &image_edits,
                    },
                    run_id,
                    &worker_shared,
                    &worker_cancel,
                )
            } else {
                let progress_shared = worker_shared.clone();
                let progress = move |current: u32, total: u32| {
                    lock_shared(&progress_shared).set_convert(current, total);
                };
                pdf_core::images_to_pdf(inputs, options, &worker_output, &progress, &worker_cancel)
            };
            lock_shared(&worker_shared).result = Some(result);
        });
    if spawned.is_err() {
        {
            let mut job = ctx.job;
            job.set(ImagesJob::Failed {
                code: "IO",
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
        let mut shown = (initial_phase, 0u32, 0u32);
        loop {
            thread(move || std::thread::sleep(poll)).await;
            let alive = matches!(
                &*job.peek(),
                ImagesJob::Running { run_id: id, .. } if *id == run_id
            );
            if !alive {
                return;
            }
            let (phase, done, total, finished) = {
                let mut guard = lock_shared(&shared);
                (guard.phase, guard.done, guard.total, guard.result.take())
            };
            if let Some(result) = finished {
                match result {
                    Ok(()) => {
                        job.set(ImagesJob::Done {
                            count,
                            output: file_name_of(&output_path),
                            scanned,
                        });
                    }
                    Err(PdfError::Cancelled) => {
                        job.set(ImagesJob::Cancelled);
                    }
                    Err(error) => {
                        let code = error.code().as_str();
                        let folder =
                            matches!(code, "IO" | "INVALID_INPUT").then(|| folder_text.clone());
                        job.set(ImagesJob::Failed {
                            code,
                            file: error_file_name(&error),
                            folder,
                        });
                    }
                }
                let mut busy = ctx.busy;
                busy.set(false);
                let mut cancel_state = ctx.cancel;
                cancel_state.set(None);
                return;
            }
            if (phase, done, total) != shown {
                shown = (phase, done, total);
                let fraction = job_fraction(scanned, phase, done, total);
                job.set(ImagesJob::Running {
                    run_id,
                    phase,
                    done,
                    total,
                    fraction,
                });
            }
        }
    });
}

pub fn cancel_images(ctx: ImagesCtx) {
    if !matches!(&*ctx.job.peek(), ImagesJob::Running { .. }) {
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

/// One row's Preview button. Built as its own component because
/// `action_button` owns hooks and must not run inside the row loop.
#[derive(PartialEq)]
struct RowPreviewButton {
    text: &'static str,
    a11y: String,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    id: u64,
    ctx: ImagesCtx,
}

impl Component for RowPreviewButton {
    fn render(&self) -> impl IntoElement {
        let ctx = self.ctx;
        let id = self.id;
        crate::thumbs::action_button(
            self.text,
            self.a11y.clone(),
            self.enabled,
            self.tok,
            self.rtl,
            false,
            move |_| open_preview(ctx, id),
        )
    }
}

fn image_row(
    index: usize,
    total: usize,
    entry: &ImageEntry,
    lang: Lang,
    tok: Tokens,
    running: bool,
    ctx: ImagesCtx,
) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.images();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let unsupported = !entry.supported;
    let (badge_bg, badge_fg) = if unsupported {
        (tok.danger, tok.accent_contrast)
    } else {
        (tok.accent_soft, tok.accent)
    };
    let badge_text = format!("{}", index.saturating_add(1));
    let badge = rect()
        .width(Size::px(34.))
        .height(Size::px(30.))
        .center()
        .corner_radius(8.)
        .background(badge_bg)
        .child(
            label()
                .line_height(1.4)
                .text(badge_text)
                .font_size(12.)
                .font_weight(FontWeight::BOLD)
                .color(badge_fg)
                .font_tabular(),
        );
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
                .text(bidi(&extension_label(&entry.path), rtl))
                .font_size(12.)
                .color(if unsupported { tok.danger } else { tok.muted })
                .width(Size::fill())
                .text_align(align)
                .max_lines(1),
        );
    if unsupported {
        text_col = text_col.child(
            label()
                .line_height(1.4)
                .text(bidi_auto(&sp.unsupported_row(&entry.name)))
                .font_size(12.)
                .color(tok.danger)
                .width(Size::fill())
                .text_align(align)
                .max_lines(2)
                .text_overflow(TextOverflow::Ellipsis),
        );
    }

    let id = entry.id;
    let preview: Element = RowPreviewButton {
        text: sp.preview_button,
        a11y: sp.preview_a11y(&entry.name),
        enabled: !running && !unsupported,
        tok,
        rtl,
        id,
        ctx,
    }
    .into();
    let up_ctx = ctx;
    let up_enabled = !running && index > 0;
    let up = small_outline_button(sp.up, up_enabled, tok, rtl, false, move |_| {
        move_image(up_ctx, index, -1)
    });
    let down_ctx = ctx;
    let down_enabled = !running && index.saturating_add(1) < total;
    let down = small_outline_button(sp.down, down_enabled, tok, rtl, false, move |_| {
        move_image(down_ctx, index, 1)
    });
    let remove_ctx = ctx;
    let remove = small_outline_button(sp.remove, !running, tok, rtl, true, move |_| {
        remove_image(remove_ctx, id)
    });
    let actions = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .children(order(vec![preview, up, down, remove], rtl));

    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .cross_align(Alignment::Center)
        .spacing(12.)
        .padding(Gaps::new(9., 12., 9., 12.))
        .corner_radius(12.)
        .background(if unsupported { tok.danger_soft } else { tok.bg })
        .border(
            Border::new()
                .fill(if unsupported { tok.danger } else { tok.border })
                .width(1.),
        )
        .children(order(
            vec![badge.into(), text_col.into(), actions.into()],
            rtl,
        ))
        .into()
}

fn list_panel(
    items: &[ImageEntry],
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    running: bool,
    drop_active: bool,
    ctx: ImagesCtx,
) -> Element {
    let sp = lang.images();
    let add_ctx = ctx;
    let add_btn = small_outline_button(sp.add_more, !running, tok, rtl, false, move |_| {
        pick_images(add_ctx, lang)
    });
    let count_badge = rect()
        .padding(Gaps::new(3., 9., 3., 9.))
        .corner_radius(999.)
        .background(tok.accent_soft)
        .child(
            label()
                .line_height(1.4)
                .text(bidi(&sp.count_badge(items.len()), rtl))
                .font_size(12.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.accent)
                .font_tabular(),
        );
    let header_extra = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(8.)
        .children(order(vec![count_badge.into(), add_btn], rtl));

    let body: Element = if items.is_empty() {
        let cta_ctx = ctx;
        let cta = cta_button(sp.drop_title, !running, tok, rtl, move |_| {
            pick_images(cta_ctx, lang)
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
                    .text(bidi(sp.empty_desc, rtl))
                    .font_size(14.)
                    .color(tok.muted)
                    .width(Size::fill())
                    .text_align(TextAlign::Center),
            )
            .child(cta)
            .into()
    } else {
        let total = items.len();
        rect()
            .width(Size::fill())
            .vertical()
            .spacing(8.)
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| image_row(index, total, entry, lang, tok, running, ctx))
                    .collect::<Vec<Element>>(),
            )
            .into()
    };
    panel_shell(
        tok,
        rtl,
        sp.list_title,
        Some(header_extra.into()),
        vec![body],
    )
}

fn scan_panel(lang: Lang, tok: Tokens, running: bool, ctx: ImagesCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.images();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let selected = *ctx.scan.read();
    let options: Vec<(ScanFilter, &'static str, String)> = [
        ScanFilter::Off,
        ScanFilter::Color,
        ScanFilter::Gray,
        ScanFilter::Bw,
    ]
    .into_iter()
    .map(|value| {
        let name = sp.scan_filter_name(value);
        let desc = sp.scan_filter_desc(value);
        (
            value,
            name,
            lang.option_a11y(name, Some(desc), value == selected),
        )
    })
    .collect();
    let control = segmented_row(options, selected, !running, tok, rtl, ctx.scan);
    let description = label()
        .line_height(1.4)
        .text(bidi(sp.scan_filter_desc(selected), rtl))
        .font_size(12.5)
        .color(tok.text)
        .width(Size::fill())
        .text_align(align);
    let hint = label()
        .line_height(1.4)
        .text(bidi(sp.scan_hint, rtl))
        .font_size(12.)
        .color(tok.muted)
        .width(Size::fill())
        .text_align(align);
    panel_shell(
        tok,
        rtl,
        sp.scan_title,
        None,
        vec![control, description.into(), hint.into()],
    )
}

fn options_panel(
    lang: Lang,
    tok: Tokens,
    running: bool,
    margin_invalid: bool,
    ctx: ImagesCtx,
) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.images();
    let page_size = *ctx.page_size.read();
    let orientation = *ctx.orientation.read();
    let fit_mode = *ctx.fit_mode.read();
    let fit_disabled = running || page_size == PageSizeChoice::FitImage;

    let size_cards: Vec<OptionCard<PageSizeChoice>> = [
        PageSizeChoice::A4,
        PageSizeChoice::Letter,
        PageSizeChoice::FitImage,
    ]
    .into_iter()
    .map(|value| {
        let selected = page_size == value;
        let title = sp.page_size_name(value);
        OptionCard {
            value,
            selected,
            enabled: !running,
            title,
            desc: "",
            a11y_label: lang.option_a11y(title, None, selected),
            tok,
            rtl,
            state: ctx.page_size,
        }
    })
    .collect();
    let page_size_block = rect()
        .width(Size::fill())
        .vertical()
        .spacing(6.)
        .cross_align(cross_start(rtl))
        .child(label_block(tok, rtl, sp.page_size))
        .child(cards_row(size_cards, rtl));

    let orient_options = [
        (OrientationChoice::Auto, sp.orient_auto),
        (OrientationChoice::Portrait, sp.orient_portrait),
        (OrientationChoice::Landscape, sp.orient_landscape),
    ]
    .into_iter()
    .map(|(value, text)| {
        let selected = orientation == value;
        (value, text, lang.option_a11y(text, None, selected))
    })
    .collect();
    let orientation_block = rect()
        .width(Size::fill())
        .vertical()
        .spacing(6.)
        .cross_align(cross_start(rtl))
        .child(label_block(tok, rtl, sp.orientation))
        .child(segmented_row(
            orient_options,
            orientation,
            !running,
            tok,
            rtl,
            ctx.orientation,
        ));

    let margin_input = text_input(ctx.margin, "0", !running, margin_invalid, tok);
    let margin_block = input_field(
        tok,
        rtl,
        if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        },
        sp.margin,
        margin_input,
        sp.margin_hint,
        margin_invalid.then(|| sp.margin_invalid.to_owned()),
    );

    let fit_cards: Vec<OptionCard<FitChoice>> = [FitChoice::Fit, FitChoice::Fill]
        .into_iter()
        .map(|value| {
            let selected = fit_mode == value;
            let (title, desc) = match value {
                FitChoice::Fit => (sp.fit, sp.fit_desc),
                FitChoice::Fill => (sp.fill, sp.fill_desc),
            };
            OptionCard {
                value,
                selected,
                enabled: !fit_disabled,
                title,
                desc,
                a11y_label: lang.option_a11y(title, Some(desc), selected),
                tok,
                rtl,
                state: ctx.fit_mode,
            }
        })
        .collect();
    let mut fit_block = rect()
        .width(Size::fill())
        .vertical()
        .spacing(6.)
        .cross_align(cross_start(rtl))
        .child(label_block(tok, rtl, sp.fit_mode))
        .child(cards_row(fit_cards, rtl));
    if page_size == PageSizeChoice::FitImage {
        fit_block = fit_block.child(
            label()
                .line_height(1.4)
                .text(bidi(sp.fit_ignored, rtl))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(if rtl {
                    TextAlign::Right
                } else {
                    TextAlign::Left
                }),
        );
    }

    panel_shell(
        tok,
        rtl,
        sp.options_title,
        None,
        vec![
            page_size_block.into(),
            orientation_block.into(),
            margin_block,
            fit_block.into(),
        ],
    )
}

pub fn images_screen(lang: Lang, tok: Tokens, drop_active: bool, ctx: ImagesCtx) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.images();
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    let items = ctx.items.read().clone();
    let page_size = *ctx.page_size.read();
    let orientation = *ctx.orientation.read();
    let scan_filter = *ctx.scan.read();
    let margin_text = ctx.margin.read().clone();
    let folder_snapshot = ctx.folder.read().clone();
    let job_snapshot = ctx.job.read().clone();
    let duplicates = *ctx.notice.read();
    let running = *ctx.busy.read() || job_snapshot.is_running();

    let parsed_margin = parse_margin(&margin_text);
    let margin_invalid = parsed_margin.is_none();
    let all_supported = items.iter().all(|item| item.supported);
    let has_folder = folder_snapshot.is_some();
    let can_run = !running && !items.is_empty() && all_supported && !margin_invalid && has_folder;

    let (hint_text, hint_color) = if running {
        (String::new(), tok.muted)
    } else if items.is_empty() {
        (sp.need_one.to_owned(), tok.muted)
    } else if !all_supported {
        (sp.blocked.to_owned(), tok.danger)
    } else if margin_invalid {
        (sp.margin_invalid.to_owned(), tok.danger)
    } else if !has_folder {
        (s.output_missing.to_owned(), tok.muted)
    } else {
        (sp.hint_ready.to_owned(), tok.success)
    };

    let base = items
        .first()
        .map(|item| base_name(&item.path))
        .unwrap_or_default();
    let suggested = if items.is_empty() || base.is_empty() {
        String::new()
    } else {
        suggested_file_name(&base, sp.default_suffix)
    };

    let heading = heading(lang, tok, sp.title, sp.desc, sp.info_note);
    let list = list_panel(&items, lang, tok, rtl, running, drop_active, ctx);
    let scan = scan_panel(lang, tok, running, ctx);
    let options = options_panel(lang, tok, running, margin_invalid, ctx);

    let mut left_children: Vec<Element> = vec![heading, list, scan, options];
    if duplicates > 0 {
        left_children.push(
            rect()
                .width(Size::fill())
                .padding(Gaps::new(8., 12., 8., 12.))
                .corner_radius(10.)
                .background(tok.warning_soft)
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&sp.duplicates_notice(duplicates), rtl))
                        .font_size(13.)
                        .color(tok.warning)
                        .width(Size::fill())
                        .text_align(align),
                )
                .into(),
        );
    }

    // ----- Side summary ---------------------------------------------------
    let mut summary_children: Vec<Element> = vec![stat_row(
        sp.side_count,
        sp.count_badge(items.len()),
        tok.text,
        tok,
        rtl,
    )];
    summary_children.push(stat_row(
        sp.side_page_size,
        sp.page_size_name(page_size).to_owned(),
        tok.text,
        tok,
        rtl,
    ));
    summary_children.push(stat_row(
        sp.side_orientation,
        sp.orientation_name(orientation).to_owned(),
        tok.text,
        tok,
        rtl,
    ));
    summary_children.push(stat_row(
        sp.side_margin,
        parsed_margin
            .map(format_margin)
            .unwrap_or_else(|| "-".to_owned()),
        if margin_invalid { tok.danger } else { tok.text },
        tok,
        rtl,
    ));
    summary_children.push(stat_row(
        sp.side_scan,
        sp.scan_filter_name(scan_filter).to_owned(),
        if scan_filter.is_on() {
            tok.accent
        } else {
            tok.text
        },
        tok,
        rtl,
    ));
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
        ImagesJob::Running {
            phase,
            done,
            total,
            fraction,
            ..
        } => {
            let percent = (fraction * 100.).round().clamp(0., 100.) as u32;
            let heading_text = match phase {
                ImagesPhase::Scanning => sp.scan_progress(percent),
                ImagesPhase::Converting => sp.job_progress(percent),
            };
            let mut progress = rect()
                .width(Size::fill())
                .vertical()
                .cross_align(cross_start(rtl))
                .spacing(7.)
                .child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&heading_text, rtl))
                        .font_size(15.)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(tok.text)
                        .width(Size::fill())
                        .text_align(align)
                        .font_tabular(),
                )
                .child(progress_bar(*fraction, tok, rtl));
            if *total > 0 {
                let step_text = match phase {
                    ImagesPhase::Scanning => sp.scan_step((*done).min(*total), *total),
                    ImagesPhase::Converting => sp.job_step((*done).min(*total), *total),
                };
                progress = progress.child(
                    label()
                        .line_height(1.4)
                        .text(bidi(&step_text, rtl))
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
        ImagesJob::Done {
            count,
            output,
            scanned,
        } => {
            let message = if *scanned {
                sp.success_message_scanned(*count)
            } else {
                sp.success_message(*count)
            };
            action_children.push(result_box(
                sp.success_title,
                &message,
                tok.success_soft,
                tok.success,
                rtl,
            ));
            action_children.push(output_name_box(tok, rtl, sp.side_output, output, None));
        }
        ImagesJob::Cancelled => {
            action_children.push(result_box(
                sp.cancelled_title,
                &sp.cancelled_desc(),
                tok.warning_soft,
                tok.warning,
                rtl,
            ));
        }
        ImagesJob::Failed { code, file, folder } => {
            let detail = sp.failure_detail(code, file.as_deref(), folder.as_deref());
            action_children.push(result_box(
                sp.failed_title,
                &detail,
                tok.danger_soft,
                tok.danger,
                rtl,
            ));
        }
        ImagesJob::Idle => {}
    }

    if running {
        let cancel_ctx = ctx;
        action_children.push(cancel_button(sp.cancel_button, tok, rtl, move |_| {
            cancel_images(cancel_ctx)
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
            start_images(start_ctx, lang)
        }));
    }

    let side = side_column(
        tok,
        vec![side_summary, action_card(tok, rtl, action_children)],
    );
    screen_frame(rtl, left_children, side)
}

// ---------------------------------------------------------------------------
// Scan preview modal
// ---------------------------------------------------------------------------

static PREVIEW_TOKEN: AtomicU64 = AtomicU64::new(1);

const VIEWPORT_PAD: f32 = 16.0;
const HANDLE_SIZE: f32 = 32.0;
const MAGNIFIER_RADIUS: f32 = 58.0;
const MAGNIFIER_ZOOM: f32 = 2.2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModalView {
    Result,
    Crop,
}

#[derive(Clone, PartialEq)]
enum SessionLoad {
    Idle,
    Loading { token: u64 },
    Ready,
    Failed { token: u64, code: &'static str },
}

#[derive(Clone, PartialEq)]
struct FrameState {
    rotation: u8,
    handle: ImageHandle,
    width: u32,
    height: u32,
    auto_quad: Option<NormQuad>,
}

#[derive(Clone, PartialEq)]
enum ResultPreview {
    Idle,
    Loaded { handle: ImageHandle },
    Failed { code: &'static str },
}

#[derive(Clone, PartialEq)]
struct ThumbState {
    handles: [Option<ImageHandle>; 4],
}

impl ThumbState {
    fn empty() -> Self {
        Self {
            handles: std::array::from_fn(|_| None),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct FitRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn fit_image_rect(viewport_w: f32, viewport_h: f32, image_w: u32, image_h: u32) -> FitRect {
    let avail_w = (viewport_w - VIEWPORT_PAD * 2.0).max(0.0);
    let avail_h = (viewport_h - VIEWPORT_PAD * 2.0).max(0.0);
    if avail_w <= 0.0 || avail_h <= 0.0 || image_w == 0 || image_h == 0 {
        return FitRect {
            x: VIEWPORT_PAD,
            y: VIEWPORT_PAD,
            w: 0.0,
            h: 0.0,
        };
    }
    let scale = (avail_w / image_w as f32).min(avail_h / image_h as f32);
    let w = image_w as f32 * scale;
    let h = image_h as f32 * scale;
    FitRect {
        x: VIEWPORT_PAD + (avail_w - w) * 0.5,
        y: VIEWPORT_PAD + (avail_h - h) * 0.5,
        w,
        h,
    }
}

fn corner_in_view(fit: FitRect, point: scan::NormPoint) -> (f32, f32) {
    (fit.x + point.x * fit.w, fit.y + point.y * fit.h)
}

fn decode_preview(bytes: &[u8]) -> Option<ImageHandle> {
    let image = SkImage::from_encoded(SkData::new_copy(bytes))?;
    let image = image.make_raster_image(None, None).unwrap_or(image);
    Some(ImageHandle::new(image, Bytes::copy_from_slice(bytes)))
}

fn load_preview_session(path: Arc<PathBuf>) -> Result<Arc<PreviewSession>, &'static str> {
    let cancel = Arc::new(AtomicBool::new(false));
    PreviewSession::open(path.as_path(), &cancel)
        .map(Arc::new)
        .map_err(|error| error.code().as_str())
}

fn load_editor_frame(
    session: Arc<PreviewSession>,
    rotation: u8,
) -> Result<FrameState, &'static str> {
    let cancel = Arc::new(AtomicBool::new(false));
    let frame = session
        .editor_frame(rotation, &cancel)
        .map_err(|error| error.code().as_str())?;
    let handle = decode_preview(&frame.image.bytes).ok_or("PREVIEW_FAILED")?;
    Ok(FrameState {
        rotation,
        handle,
        width: frame.image.width,
        height: frame.image.height,
        auto_quad: frame.auto_quad,
    })
}

fn load_result_preview(
    session: Arc<PreviewSession>,
    filter: ScanFilter,
    edits: ScanEdits,
) -> Result<ImageHandle, &'static str> {
    let cancel = Arc::new(AtomicBool::new(false));
    let preview = session
        .render_result(filter, edits, &cancel)
        .map_err(|error| error.code().as_str())?;
    decode_preview(&preview.bytes).ok_or("PREVIEW_FAILED")
}

fn load_thumbnails(session: Arc<PreviewSession>, edits: ScanEdits) -> ThumbState {
    let mut handles: [Option<ImageHandle>; 4] = std::array::from_fn(|_| None);
    for (index, filter) in FILTERS.iter().enumerate() {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(preview) = session.render_thumbnail(*filter, edits, &cancel) {
            handles[index] = decode_preview(&preview.bytes);
        }
    }
    ThumbState { handles }
}

fn preview_loading_box(text: &str, tok: Tokens, rtl: bool) -> Element {
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .center()
        .padding(Gaps::new(10., 10., 10., 10.))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(text, rtl))
                .font_size(13.5)
                .color(tok.muted)
                .text_align(TextAlign::Center),
        )
        .into()
}

fn preview_error_box(
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    name: &str,
    code: &'static str,
) -> Element {
    let sp = lang.images();
    let detail = if code == "PREVIEW_FAILED" {
        sp.preview_failed.to_owned()
    } else {
        sp.failure_detail(code, Some(name), None)
    };
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .center()
        .vertical()
        .spacing(6.)
        .padding(Gaps::new(16., 16., 16., 16.))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.preview_failed, rtl))
                .font_size(14.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.danger)
                .text_align(TextAlign::Center),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi_auto(&detail))
                .font_size(12.)
                .color(tok.muted)
                .text_align(TextAlign::Center),
        )
        .into()
}

fn draw_crop_overlay(
    canvas: &SkCanvas,
    width: f32,
    height: f32,
    fit: FitRect,
    quad: NormQuad,
    tok: Tokens,
) {
    if width <= 0.0 || height <= 0.0 || fit.w <= 0.0 || fit.h <= 0.0 {
        return;
    }
    let accent = SkColor::from(tok.accent);
    let dim = SkColor::from(Color::from_rgb(0, 0, 0).with_a(115));
    let grid = SkColor::from(Color::from_rgb(255, 255, 255).with_a(72));
    let corners: [SkPoint; 4] = std::array::from_fn(|index| {
        let (x, y) = corner_in_view(fit, quad.corners[index]);
        SkPoint::new(x, y)
    });

    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Fill);
    paint.set_color(dim);

    // Dim everything except the selected quad using the even-odd fill rule.
    let mut dim_builder = PathBuilder::new();
    dim_builder.set_fill_type(PathFillType::EvenOdd);
    dim_builder.add_rect(SkRect::from_xywh(0.0, 0.0, width, height), None, None);
    dim_builder.move_to(corners[0]);
    for corner in corners.iter().skip(1) {
        dim_builder.line_to(*corner);
    }
    dim_builder.close();
    let dim_path = dim_builder.detach();
    canvas.draw_path(&dim_path, &paint);

    let mut outline_builder = PathBuilder::new();
    outline_builder.move_to(corners[0]);
    for corner in corners.iter().skip(1) {
        outline_builder.line_to(*corner);
    }
    outline_builder.close();
    let outline_path = outline_builder.detach();
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(2.5);
    paint.set_stroke_cap(PaintCap::Round);
    paint.set_stroke_join(PaintJoin::Round);
    paint.set_color(accent);
    canvas.draw_path(&outline_path, &paint);

    // Rule-of-thirds guides inside the crop.
    paint.set_stroke_width(1.0);
    paint.set_color(grid);
    for t in [1.0f32 / 3.0, 2.0 / 3.0] {
        // Only two edge directions are needed; the other two would redraw the
        // same guides mirrored.
        for index in 0..2 {
            let a = corners[index];
            let b = corners[(index + 1) % 4];
            let c = corners[(index + 2) % 4];
            let d = corners[(index + 3) % 4];
            let start = (a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            let end = (d.x + (c.x - d.x) * t, d.y + (c.y - d.y) * t);
            canvas.draw_line(start, end, &paint);
        }
    }
}

fn draw_contrast_slider(
    canvas: &SkCanvas,
    width: f32,
    height: f32,
    fraction: f32,
    rtl: bool,
    tok: Tokens,
) {
    let track = SkColor::from(tok.border);
    let accent = SkColor::from(tok.accent);
    let surface = SkColor::from(tok.surface);
    let cy = height * 0.5;
    let x0 = 10.0;
    let x1 = (width - 10.0).max(x0 + 1.0);
    let usable = x1 - x0;
    let fraction = fraction.clamp(0.0, 1.0);
    let thumb_x = if rtl {
        x1 - fraction * usable
    } else {
        x0 + fraction * usable
    };
    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Fill);
    paint.set_color(track);
    canvas.draw_round_rect(
        SkRect::from_xywh(x0, cy - 3.0, usable, 6.0),
        3.0,
        3.0,
        &paint,
    );
    let (fill_x, fill_w) = if rtl {
        (thumb_x, x1 - thumb_x)
    } else {
        (x0, thumb_x - x0)
    };
    if fill_w > 0.5 {
        paint.set_color(accent);
        canvas.draw_round_rect(
            SkRect::from_xywh(fill_x, cy - 3.0, fill_w, 6.0),
            3.0,
            3.0,
            &paint,
        );
    }
    paint.set_color(surface);
    canvas.draw_circle((thumb_x, cy), 10.0, &paint);
    paint.set_color(accent);
    canvas.draw_circle((thumb_x, cy), 7.0, &paint);
}

#[derive(PartialEq)]
struct FilterTile {
    filter: ScanFilter,
    selected: bool,
    label: &'static str,
    a11y: String,
    tok: Tokens,
    rtl: bool,
    thumbs: State<ThumbState>,
    ctx: ImagesCtx,
}

impl Component for FilterTile {
    fn render(&self) -> impl IntoElement {
        let tok = self.tok;
        let rtl = self.rtl;
        let selected = self.selected;
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let keyboard = focus() == Focus::Keyboard;
        let is_hovered = *hovered.read();
        let (bg, border, border_width) = if selected {
            (tok.accent_soft, tok.accent, 2.)
        } else if keyboard {
            (tok.surface, tok.focus_ring, 2.)
        } else if is_hovered {
            (tok.surface_hover, tok.border_strong, 1.)
        } else {
            (tok.bg, tok.border, 1.)
        };
        let thumb = self.thumbs.read().handles[filter_index(self.filter)].clone();
        let preview: Element = match thumb {
            Some(handle) => image(handle)
                .width(Size::fill())
                .height(Size::fill())
                .sampling_mode(SamplingMode::Bilinear)
                .aspect_ratio(AspectRatio::Min)
                .image_cover(ImageCover::Center)
                .into(),
            None => rect().width(Size::fill()).height(Size::fill()).into(),
        };
        let mut scan = self.ctx.scan;
        let filter = self.filter;
        let label_color = if selected { tok.accent } else { tok.text };
        rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .height(Size::px(84.))
            .padding(Gaps::new(4., 4., 4., 4.))
            .corner_radius(10.)
            .background(bg)
            .border(Border::new().fill(border).width(border_width))
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.a11y.clone())
            .a11y_focusable(true)
            .cursor(CursorIcon::Pointer)
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .on_all_press(move |e: Event<PressEventData>| {
                if !is_activation_press(e.data()) {
                    return;
                }
                a11y_id.request_focus();
                e.stop_propagation();
                scan.set(filter);
            })
            .child(
                rect()
                    .width(Size::fill())
                    .vertical()
                    .spacing(4.)
                    .cross_align(Alignment::Center)
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(48.))
                            .corner_radius(6.)
                            .overflow(Overflow::Clip)
                            .background(tok.bg)
                            .center()
                            .child(preview),
                    )
                    .child(
                        label()
                            .line_height(1.3)
                            .text(bidi(self.label, rtl))
                            .font_size(11.5)
                            .font_weight(if selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .color(label_color)
                            .width(Size::fill())
                            .text_align(TextAlign::Center)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ImageEditAction {
    RotateLeft,
    RotateRight,
    AutoCrop,
    Reset,
}

#[derive(PartialEq)]
struct ImageToolButton {
    action: ImageEditAction,
    label: &'static str,
    a11y: String,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    image_id: u64,
    ctx: ImagesCtx,
}

impl Component for ImageToolButton {
    fn render(&self) -> impl IntoElement {
        let tok = self.tok;
        let rtl = self.rtl;
        let enabled = self.enabled;
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let keyboard = focus() == Focus::Keyboard;
        let is_hovered = enabled && *hovered.read();
        let (bg, fg, border, border_width) = if !enabled {
            (Color::TRANSPARENT, tok.muted, tok.border, 1.)
        } else if keyboard {
            (tok.surface, tok.text, tok.focus_ring, 2.)
        } else if is_hovered {
            (tok.surface_hover, tok.text, tok.border_strong, 1.)
        } else {
            (tok.surface, tok.text, tok.border_strong, 1.)
        };
        let ctx = self.ctx;
        let image_id = self.image_id;
        let action = self.action;
        rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .height(Size::px(32.))
            .padding(Gaps::new(4., 6., 4., 6.))
            .corner_radius(8.)
            .center()
            .background(bg)
            .border(Border::new().fill(border).width(border_width))
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.a11y.clone())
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
                match action {
                    ImageEditAction::RotateLeft => {
                        mutate_edits(ctx, image_id, |edits| edits.rotate_ccw())
                    }
                    ImageEditAction::RotateRight => {
                        mutate_edits(ctx, image_id, |edits| edits.rotate_cw())
                    }
                    ImageEditAction::AutoCrop => {
                        mutate_edits(ctx, image_id, |edits| edits.crop = None)
                    }
                    ImageEditAction::Reset => write_edits(ctx, image_id, ScanEdits::default()),
                }
            })
            .child(
                rect().child(
                    label()
                        .line_height(1.3)
                        .text(bidi(self.label, rtl))
                        .font_size(12.5)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(fg)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
    }
}

#[derive(PartialEq)]
struct ContrastSlider {
    label: &'static str,
    value: i16,
    tok: Tokens,
    rtl: bool,
    view_tag: u8,
    image_id: u64,
    ctx: ImagesCtx,
}

impl Component for ContrastSlider {
    fn render_key(&self) -> DiffKey {
        // Freya keeps stale accessibility bounds when a node only moves; keying
        // by view remounts the slider after the crop hint shifts the column.
        DiffKey::from(&(self.view_tag, self.rtl))
    }

    fn render(&self) -> impl IntoElement {
        let tok = self.tok;
        let rtl = self.rtl;
        let value = self.value.clamp(-CONTRAST_LIMIT, CONTRAST_LIMIT);
        let ctx = self.ctx;
        let image_id = self.image_id;
        let mut clicking = use_state(|| false);
        let mut area = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let keyboard = focus() == Focus::Keyboard;

        let commit = move |next: i16| {
            let clean = next.clamp(-CONTRAST_LIMIT, CONTRAST_LIMIT);
            if clean != value {
                mutate_edits(ctx, image_id, |edits| edits.contrast = clean);
            }
        };
        let value_from_x = move |x_local: f32, width: f32| -> i16 {
            let usable = (width - 20.0).max(1.0);
            let offset = (x_local - 10.0).clamp(0.0, usable);
            let fraction = if rtl {
                1.0 - offset / usable
            } else {
                offset / usable
            };
            let limit = f32::from(CONTRAST_LIMIT);
            let raw = -limit + fraction * limit * 2.0;
            let step = f32::from(CONTRAST_STEP);
            let snapped = (raw / step).round() * step;
            snapped.round().clamp(-limit, limit) as i16
        };

        let on_pointer_down = move |e: Event<PointerEventData>| {
            if !e.data().is_primary() {
                return;
            }
            a11y_id.request_focus();
            clicking.set(true);
            e.stop_propagation();
            e.prevent_default();
            let width = area.peek().width();
            let loc = e.element_location();
            commit(value_from_x(loc.x as f32, width));
        };
        let on_global_move = move |e: Event<PointerEventData>| {
            if !*clicking.peek() {
                return;
            }
            e.prevent_default();
            let (local_x, width) = {
                let guard = area.peek();
                let loc = e.global_location();
                ((loc.x - f64::from(guard.min_x())) as f32, guard.width())
            };
            commit(value_from_x(local_x, width));
        };
        let on_global_up = move |_: Event<PointerEventData>| {
            clicking.set(false);
        };
        let on_key_down = move |e: Event<KeyboardEventData>| {
            let delta = match e.key {
                Key::Named(NamedKey::ArrowLeft) => {
                    if rtl {
                        CONTRAST_STEP
                    } else {
                        -CONTRAST_STEP
                    }
                }
                Key::Named(NamedKey::ArrowRight) => {
                    if rtl {
                        -CONTRAST_STEP
                    } else {
                        CONTRAST_STEP
                    }
                }
                Key::Named(NamedKey::ArrowUp) => CONTRAST_STEP,
                Key::Named(NamedKey::ArrowDown) => -CONTRAST_STEP,
                Key::Named(NamedKey::PageUp) => CONTRAST_FAST_STEP,
                Key::Named(NamedKey::PageDown) => -CONTRAST_FAST_STEP,
                Key::Named(NamedKey::Home) => {
                    e.stop_propagation();
                    e.prevent_default();
                    commit(-CONTRAST_LIMIT);
                    return;
                }
                Key::Named(NamedKey::End) => {
                    e.stop_propagation();
                    e.prevent_default();
                    commit(CONTRAST_LIMIT);
                    return;
                }
                _ => return,
            };
            e.stop_propagation();
            e.prevent_default();
            commit(value.saturating_add(delta));
        };

        let fraction = f32::from(value + CONTRAST_LIMIT) / f32::from(CONTRAST_LIMIT * 2);
        let callback = RenderCallback::new(move |ctx: &mut FillRenderContext| {
            let RenderTarget::Background { canvas, .. } = &ctx.target else {
                return;
            };
            draw_contrast_slider(canvas, ctx.size.width, ctx.size.height, fraction, rtl, tok);
        });

        let value_text = if value > 0 {
            format!("+{value}")
        } else {
            value.to_string()
        };
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let header = rect()
            .width(Size::fill())
            .min_width(Size::px(0.))
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(6.)
            .children(order(
                vec![
                    rect()
                        .width(Size::flex(1.))
                        .min_width(Size::px(0.))
                        .child(
                            label()
                                .line_height(1.3)
                                .text(bidi(self.label, rtl))
                                .font_size(12.5)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(tok.text)
                                .text_align(align),
                        )
                        .into(),
                    label()
                        .line_height(1.3)
                        .text(value_text)
                        .font_size(12.5)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(if value == 0 { tok.muted } else { tok.accent })
                        .font_tabular()
                        .into(),
                ],
                rtl,
            ));
        let slider = rect()
            .width(Size::fill())
            .height(Size::px(28.))
            .corner_radius(8.)
            .background(callback)
            .border(
                Border::new()
                    .fill(if keyboard {
                        tok.focus_ring
                    } else {
                        Color::TRANSPARENT
                    })
                    .width(if keyboard { 2. } else { 0. }),
            )
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_alt(self.label.to_owned())
            .a11y_focusable(true)
            .a11y_builder(move |node| {
                node.set_numeric_value(f64::from(value));
                node.set_min_numeric_value(-f64::from(CONTRAST_LIMIT));
                node.set_max_numeric_value(f64::from(CONTRAST_LIMIT));
                node.set_numeric_value_step(f64::from(CONTRAST_STEP));
            })
            .cursor(CursorIcon::Pointer)
            .on_sized(move |e: Event<SizedEventData>| area.set_if_modified(e.area))
            .on_key_down(on_key_down)
            .on_pointer_down(on_pointer_down)
            .on_capture_global_pointer_move(on_global_move)
            .on_global_pointer_up(on_global_up);

        rect()
            .width(Size::fill())
            .vertical()
            .spacing(4.)
            .cross_align(cross_start(rtl))
            .child(header)
            .child(slider)
    }
}

#[derive(PartialEq)]
struct CropHandle {
    index: usize,
    center_x: f32,
    center_y: f32,
    label: String,
    tok: Tokens,
    dragging: State<Option<usize>>,
    ctx: ImagesCtx,
    image_id: u64,
    fit: FitRect,
    auto_quad: Option<NormQuad>,
    viewport: Area,
}

impl Component for CropHandle {
    fn render(&self) -> impl IntoElement {
        let tok = self.tok;
        let index = self.index;
        let mut dragging = self.dragging;
        let ctx = self.ctx;
        let image_id = self.image_id;
        let fit = self.fit;
        let auto_quad = self.auto_quad;
        let viewport = self.viewport;
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let keyboard = focus() == Focus::Keyboard;
        let active = *self.dragging.read() == Some(index);

        let on_pointer_down = move |e: Event<PointerEventData>| {
            if !e.data().is_primary() {
                return;
            }
            a11y_id.request_focus();
            dragging.set(Some(index));
            e.stop_propagation();
            e.prevent_default();
        };
        let on_move = move |e: Event<PointerEventData>| {
            if *dragging.peek() != Some(index) {
                return;
            }
            e.prevent_default();
            e.stop_propagation();
            if fit.w <= 1.0 || fit.h <= 1.0 {
                return;
            }
            let loc = e.global_location();
            let local_x = loc.x - f64::from(viewport.min_x());
            let local_y = loc.y - f64::from(viewport.min_y());
            let nx = ((local_x as f32 - fit.x) / fit.w).clamp(0.0, 1.0);
            let ny = ((local_y as f32 - fit.y) / fit.h).clamp(0.0, 1.0);
            mutate_edits(ctx, image_id, |edits| {
                let mut quad = edits.crop.or(auto_quad).unwrap_or_else(NormQuad::full);
                if scan::move_corner(&mut quad, index, nx, ny) {
                    edits.crop = Some(quad);
                }
            });
        };
        let on_up = move |_: Event<PointerEventData>| {
            if *dragging.peek() == Some(index) {
                dragging.set(None);
            }
        };
        let on_key_down = move |e: Event<KeyboardEventData>| {
            let (dx, dy) = match e.key {
                Key::Named(NamedKey::ArrowLeft) => (-1.0f32, 0.0f32),
                Key::Named(NamedKey::ArrowRight) => (1.0, 0.0),
                Key::Named(NamedKey::ArrowUp) => (0.0, -1.0),
                Key::Named(NamedKey::ArrowDown) => (0.0, 1.0),
                _ => return,
            };
            e.stop_propagation();
            e.prevent_default();
            let step = if e.modifiers.contains(Modifiers::SHIFT) {
                0.05
            } else {
                0.01
            };
            mutate_edits(ctx, image_id, |edits| {
                let mut quad = edits.crop.or(auto_quad).unwrap_or_else(NormQuad::full);
                let corner = quad.corners[index];
                if scan::move_corner(&mut quad, index, corner.x + dx * step, corner.y + dy * step) {
                    edits.crop = Some(quad);
                }
            });
        };

        let ring = if keyboard || active {
            tok.focus_ring
        } else {
            tok.accent
        };
        let half = HANDLE_SIZE * 0.5;
        rect()
            .position(
                Position::new_absolute()
                    .top(self.center_y - half)
                    .left(self.center_x - half),
            )
            .width(Size::px(HANDLE_SIZE))
            .height(Size::px(HANDLE_SIZE))
            .center()
            .corner_radius(half)
            .background(tok.surface)
            .border(
                Border::new()
                    .fill(ring)
                    .width(if keyboard { 3. } else { 2.5 }),
            )
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .a11y_focusable(true)
            .cursor(CursorIcon::Pointer)
            .on_pointer_down(on_pointer_down)
            .on_capture_global_pointer_move(on_move)
            .on_global_pointer_up(on_up)
            .on_key_down(on_key_down)
            .child(
                rect()
                    .width(Size::px(12.))
                    .height(Size::px(12.))
                    .corner_radius(6.)
                    .background(tok.accent),
            )
    }
}

#[derive(PartialEq)]
struct ImagePreviewModal {
    id: u64,
    path: Arc<PathBuf>,
    name: String,
    filter: ScanFilter,
    lang: Lang,
    tok: Tokens,
    ctx: ImagesCtx,
}

impl Component for ImagePreviewModal {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&(self.path.clone(), self.id))
    }

    fn render(&self) -> impl IntoElement {
        let lang = self.lang;
        let tok = self.tok;
        let rtl = lang.is_rtl();
        let sp = lang.images();
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let filter = self.filter;
        let name = self.name.clone();
        let path = self.path.clone();
        let id = self.id;
        let ctx = self.ctx;
        let edits = {
            let map = ctx.edits.read();
            edits_in_map(&map, id)
        };

        let session_state = use_state(|| None::<Arc<PreviewSession>>);
        let session_load = use_state(|| SessionLoad::Idle);
        let frame_state = use_state(|| None::<FrameState>);
        let frame_token = use_state(|| 0u64);
        let result_state = use_state(|| ResultPreview::Idle);
        let result_busy = use_state(|| false);
        let result_token = use_state(|| 0u64);
        let thumb_state = use_state(ThumbState::empty);
        let thumb_token = use_state(|| 0u64);
        let view = use_state(|| ModalView::Result);
        let dragging = use_state(|| None::<usize>);
        let mut viewport = use_state(Area::default);

        {
            let path = path.clone();
            use_side_effect_with_deps(&path, move |next_path| {
                let next_path = next_path.clone();
                let token = PREVIEW_TOKEN.fetch_add(1, Ordering::Relaxed);
                let mut load = session_load;
                load.set(SessionLoad::Loading { token });
                let mut session_slot = session_state;
                spawn(async move {
                    let result = thread(move || load_preview_session(next_path)).await;
                    let mut load = session_load;
                    let Some(mut guard) = load.try_write() else {
                        return;
                    };
                    let current = matches!(
                        &*guard,
                        SessionLoad::Loading { token: active } if *active == token
                    );
                    if !current {
                        return;
                    }
                    match result {
                        Ok(session) => {
                            *guard = SessionLoad::Ready;
                            drop(guard);
                            if let Some(mut slot) = session_slot.try_write() {
                                *slot = Some(session);
                            }
                        }
                        Err(code) => {
                            *guard = SessionLoad::Failed { token, code };
                        }
                    }
                });
            });
        }

        let session_ready = session_state.read().is_some();
        let filter_on = filter.is_on();
        let effective_view = if filter_on {
            *view.read()
        } else {
            ModalView::Result
        };
        let rotation = if filter_on { edits.rotation } else { 0 };

        {
            let deps = (session_ready && effective_view == ModalView::Crop, rotation);
            use_side_effect_with_deps(&deps, move |(needed, next_rotation)| {
                let needed = *needed;
                let next_rotation = *next_rotation;
                let seq = PREVIEW_TOKEN.fetch_add(1, Ordering::Relaxed);
                let mut token_state = frame_token;
                token_state.set(seq);
                if !needed {
                    return;
                }
                let already_loaded = frame_state
                    .peek()
                    .as_ref()
                    .is_some_and(|frame| frame.rotation == next_rotation);
                if already_loaded {
                    return;
                }
                let mut frame_slot = frame_state;
                spawn(async move {
                    let Some(session) = session_state.peek().clone() else {
                        return;
                    };
                    let result = thread(move || load_editor_frame(session, next_rotation)).await;
                    let Ok(frame) = result else {
                        return;
                    };
                    if *token_state.peek() != seq {
                        return;
                    }
                    if let Some(mut slot) = frame_slot.try_write() {
                        *slot = Some(frame);
                    }
                });
            });
        }

        {
            let deps = (session_ready, filter, edits, effective_view);
            use_side_effect_with_deps(&deps, move |(ready, next_filter, next_edits, next_view)| {
                let ready = *ready;
                let next_filter = *next_filter;
                let next_edits = *next_edits;
                let next_view = *next_view;
                let seq = PREVIEW_TOKEN.fetch_add(1, Ordering::Relaxed);
                let mut token_state = result_token;
                token_state.set(seq);
                let mut busy = result_busy;
                if !ready || next_view != ModalView::Result {
                    busy.set_if_modified(false);
                    return;
                }
                busy.set(true);
                let mut state = result_state;
                spawn(async move {
                    thread(move || std::thread::sleep(Duration::from_millis(PREVIEW_DEBOUNCE_MS)))
                        .await;
                    if *token_state.peek() != seq {
                        return;
                    }
                    let Some(session) = session_state.peek().clone() else {
                        if let Some(mut flag) = busy.try_write() {
                            if *token_state.peek() == seq {
                                *flag = false;
                            }
                        }
                        return;
                    };
                    let result =
                        thread(move || load_result_preview(session, next_filter, next_edits)).await;
                    if *token_state.peek() != seq {
                        return;
                    }
                    if let Some(mut slot) = state.try_write() {
                        *slot = match result {
                            Ok(handle) => ResultPreview::Loaded { handle },
                            Err(code) => ResultPreview::Failed { code },
                        };
                    }
                    if let Some(mut flag) = busy.try_write() {
                        *flag = false;
                    }
                });
            });
        }

        {
            let deps = (session_ready, edits);
            use_side_effect_with_deps(&deps, move |(ready, next_edits)| {
                let ready = *ready;
                let next_edits = *next_edits;
                let seq = PREVIEW_TOKEN.fetch_add(1, Ordering::Relaxed);
                let mut token_state = thumb_token;
                token_state.set(seq);
                if !ready {
                    return;
                }
                let mut state = thumb_state;
                spawn(async move {
                    thread(move || std::thread::sleep(Duration::from_millis(THUMB_DEBOUNCE_MS)))
                        .await;
                    if *token_state.peek() != seq {
                        return;
                    }
                    let Some(session) = session_state.peek().clone() else {
                        return;
                    };
                    let result = thread(move || load_thumbnails(session, next_edits)).await;
                    if *token_state.peek() != seq {
                        return;
                    }
                    if let Some(mut slot) = state.try_write() {
                        *slot = result;
                    }
                });
            });
        }

        let load_snapshot = session_load.read().clone();
        let frame_snapshot = frame_state.read().clone();
        let result_snapshot = result_state.read().clone();
        let is_busy = *result_busy.read();
        let dragging_now = *dragging.read();
        let vp = *viewport.read();
        let vw = vp.width();
        let vh = vp.height();

        let body_content: Element = match effective_view {
            ModalView::Result => match &result_snapshot {
                ResultPreview::Loaded { handle } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .padding(Gaps::new(10., 10., 10., 10.))
                    .child(
                        image(handle.clone())
                            .width(Size::fill())
                            .height(Size::fill())
                            .sampling_mode(SamplingMode::Mitchell)
                            .aspect_ratio(AspectRatio::Min)
                            .image_cover(ImageCover::Center),
                    )
                    .into(),
                ResultPreview::Failed { code } => preview_error_box(lang, tok, rtl, &name, code),
                ResultPreview::Idle => preview_loading_box(sp.preview_loading, tok, rtl),
            },
            ModalView::Crop => {
                if let SessionLoad::Failed { code, .. } = &load_snapshot {
                    preview_error_box(lang, tok, rtl, &name, code)
                } else {
                    let frame_match = frame_snapshot
                        .as_ref()
                        .filter(|frame| frame.rotation == rotation);
                    match (session_ready, frame_match) {
                        (true, Some(frame)) if vw > 1.0 && vh > 1.0 => {
                            let fit = fit_image_rect(vw, vh, frame.width, frame.height);
                            let quad = edits
                                .crop
                                .or(frame.auto_quad)
                                .unwrap_or_else(NormQuad::full);
                            let overlay_cb =
                                RenderCallback::new(move |ctx: &mut FillRenderContext| {
                                    let RenderTarget::Background { canvas, .. } = &ctx.target
                                    else {
                                        return;
                                    };
                                    draw_crop_overlay(
                                        canvas,
                                        ctx.size.width,
                                        ctx.size.height,
                                        fit,
                                        quad,
                                        tok,
                                    );
                                });
                            let base_image = image(frame.handle.clone())
                                .position(Position::new_absolute().top(fit.y).left(fit.x))
                                .width(Size::px(fit.w.max(1.0)))
                                .height(Size::px(fit.h.max(1.0)))
                                .sampling_mode(SamplingMode::Trilinear)
                                .aspect_ratio(AspectRatio::None);
                            let mut handles: Vec<Element> = Vec::with_capacity(4);
                            for (index, point) in quad.corners.iter().enumerate() {
                                let (cx, cy) = corner_in_view(fit, *point);
                                handles.push(
                                    CropHandle {
                                        index,
                                        center_x: cx,
                                        center_y: cy,
                                        label: sp.corner_name(index).to_owned(),
                                        tok,
                                        dragging,
                                        ctx,
                                        image_id: id,
                                        fit,
                                        auto_quad: frame.auto_quad,
                                        viewport: vp,
                                    }
                                    .into(),
                                );
                            }
                            let mut magnifier: Option<Element> = None;
                            if let Some(active) = dragging_now {
                                if active < 4 && fit.w > 1.0 && fit.h > 1.0 {
                                    let (px, py) = corner_in_view(fit, quad.corners[active]);
                                    let mut sum_x = 0.0f32;
                                    let mut sum_y = 0.0f32;
                                    for point in quad.corners {
                                        let (cx, cy) = corner_in_view(fit, point);
                                        sum_x += cx;
                                        sum_y += cy;
                                    }
                                    let (mut dx, mut dy) = (sum_x * 0.25 - px, sum_y * 0.25 - py);
                                    let len = (dx * dx + dy * dy).sqrt();
                                    if len < 1.0 {
                                        dx = 0.0;
                                        dy = -1.0;
                                    } else {
                                        dx /= len;
                                        dy /= len;
                                    }
                                    let r = MAGNIFIER_RADIUS;
                                    let min_x = r + 2.0;
                                    let max_x = (vw - r - 2.0).max(min_x);
                                    let min_y = r + 2.0;
                                    let max_y = (vh - r - 2.0).max(min_y);
                                    let mag_cx = (px + dx * 96.0).clamp(min_x, max_x);
                                    let mag_cy = (py + dy * 96.0).clamp(min_y, max_y);
                                    let zoom = MAGNIFIER_ZOOM;
                                    let src_x = (px - fit.x) * zoom;
                                    let src_y = (py - fit.y) * zoom;
                                    let img_w = fit.w * zoom;
                                    let img_h = fit.h * zoom;
                                    magnifier = Some(
                                        rect()
                                            .position(
                                                Position::new_absolute()
                                                    .top(mag_cy - r)
                                                    .left(mag_cx - r),
                                            )
                                            .width(Size::px(r * 2.0))
                                            .height(Size::px(r * 2.0))
                                            .corner_radius(r)
                                            .overflow(Overflow::Clip)
                                            .background(tok.bg)
                                            .border(Border::new().fill(tok.accent).width(2.))
                                            .child(
                                                image(frame.handle.clone())
                                                    .position(
                                                        Position::new_absolute()
                                                            .top(r - src_y)
                                                            .left(r - src_x),
                                                    )
                                                    .width(Size::px(img_w))
                                                    .height(Size::px(img_h))
                                                    .sampling_mode(SamplingMode::Nearest)
                                                    .aspect_ratio(AspectRatio::None),
                                            )
                                            .child(
                                                rect()
                                                    .position(
                                                        Position::new_absolute()
                                                            .top(r - 1.0)
                                                            .left(r - 11.0),
                                                    )
                                                    .width(Size::px(22.))
                                                    .height(Size::px(2.))
                                                    .background(tok.focus_ring),
                                            )
                                            .child(
                                                rect()
                                                    .position(
                                                        Position::new_absolute()
                                                            .top(r - 11.0)
                                                            .left(r - 1.0),
                                                    )
                                                    .width(Size::px(2.))
                                                    .height(Size::px(22.))
                                                    .background(tok.focus_ring),
                                            )
                                            .child(
                                                rect()
                                                    .position(
                                                        Position::new_absolute()
                                                            .top(r - 4.0)
                                                            .left(r - 4.0),
                                                    )
                                                    .width(Size::px(8.))
                                                    .height(Size::px(8.))
                                                    .corner_radius(4.)
                                                    .background(tok.surface)
                                                    .border(
                                                        Border::new().fill(tok.accent).width(2.),
                                                    ),
                                            )
                                            .into(),
                                    );
                                }
                            }
                            let mut overlay_children = handles;
                            if let Some(mag) = magnifier {
                                overlay_children.push(mag);
                            }
                            rect()
                                .width(Size::fill())
                                .height(Size::fill())
                                .child(base_image)
                                .child(
                                    rect()
                                        .position(Position::new_absolute().top(0.0).left(0.0))
                                        .width(Size::px(vw))
                                        .height(Size::px(vh))
                                        .background(overlay_cb)
                                        .children(overlay_children),
                                )
                                .into()
                        }
                        _ => preview_loading_box(sp.preview_loading, tok, rtl),
                    }
                }
            }
        };

        let view_toggle: Option<Element> = if filter_on {
            let options: Vec<(ModalView, &'static str, String)> = vec![
                (
                    ModalView::Result,
                    sp.preview_view_result,
                    sp.preview_view_a11y(false),
                ),
                (
                    ModalView::Crop,
                    sp.preview_view_crop,
                    sp.preview_view_a11y(true),
                ),
            ];
            Some(segmented_row(options, effective_view, true, tok, rtl, view))
        } else {
            None
        };

        let tile = |value: ScanFilter| -> Element {
            let label = sp.scan_filter_name(value);
            let desc = sp.scan_filter_desc(value);
            FilterTile {
                filter: value,
                selected: value == filter,
                label,
                a11y: lang.option_a11y(label, Some(desc), value == filter),
                tok,
                rtl,
                thumbs: thumb_state,
                ctx,
            }
            .into()
        };
        let tile_row_one = rect()
            .width(Size::fill())
            .min_width(Size::px(0.))
            .horizontal()
            .content(Content::flex())
            .spacing(6.)
            .children(order(
                vec![tile(ScanFilter::Off), tile(ScanFilter::Color)],
                rtl,
            ));
        let tile_row_two = rect()
            .width(Size::fill())
            .min_width(Size::px(0.))
            .horizontal()
            .content(Content::flex())
            .spacing(6.)
            .children(order(
                vec![tile(ScanFilter::Gray), tile(ScanFilter::Bw)],
                rtl,
            ));

        let mut control_children: Vec<Element> = Vec::new();
        if let Some(toggle) = view_toggle {
            control_children.push(toggle);
        }
        if filter_on && effective_view == ModalView::Crop {
            control_children.push(
                label()
                    .line_height(1.5)
                    .text(bidi(sp.crop_hint, rtl))
                    .font_size(11.5)
                    .color(tok.muted)
                    .width(Size::fill())
                    .text_align(align)
                    .into(),
            );
        }
        control_children.push(
            label()
                .line_height(1.4)
                .text(bidi(sp.filters_title, rtl))
                .font_size(13.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align)
                .into(),
        );
        control_children.push(tile_row_one.into());
        control_children.push(tile_row_two.into());

        if filter_on {
            let rotate_left = ImageToolButton {
                action: ImageEditAction::RotateLeft,
                label: sp.rotate_left,
                a11y: sp.rotate_left.to_owned(),
                enabled: true,
                tok,
                rtl,
                image_id: id,
                ctx,
            };
            let rotate_right = ImageToolButton {
                action: ImageEditAction::RotateRight,
                label: sp.rotate_right,
                a11y: sp.rotate_right.to_owned(),
                enabled: true,
                tok,
                rtl,
                image_id: id,
                ctx,
            };
            let auto_crop = ImageToolButton {
                action: ImageEditAction::AutoCrop,
                label: sp.auto_crop,
                a11y: sp.auto_crop_a11y.to_owned(),
                enabled: edits.crop.is_some(),
                tok,
                rtl,
                image_id: id,
                ctx,
            };
            let reset = ImageToolButton {
                action: ImageEditAction::Reset,
                label: sp.reset_edits,
                a11y: sp.reset_edits_a11y.to_owned(),
                enabled: !edits.is_neutral(),
                tok,
                rtl,
                image_id: id,
                ctx,
            };
            let rotate_row = rect()
                .width(Size::fill())
                .min_width(Size::px(0.))
                .horizontal()
                .content(Content::flex())
                .spacing(6.)
                .children(order(vec![rotate_left.into(), rotate_right.into()], rtl));
            let crop_row = rect()
                .width(Size::fill())
                .min_width(Size::px(0.))
                .horizontal()
                .content(Content::flex())
                .spacing(6.)
                .children(order(vec![auto_crop.into(), reset.into()], rtl));
            control_children.push(
                rect()
                    .width(Size::fill())
                    .vertical()
                    .spacing(6.)
                    .child(rotate_row)
                    .child(crop_row)
                    .into(),
            );
            control_children.push(
                ContrastSlider {
                    label: sp.contrast,
                    value: edits.contrast,
                    tok,
                    rtl,
                    view_tag: u8::from(effective_view == ModalView::Crop),
                    image_id: id,
                    ctx,
                }
                .into(),
            );
        } else {
            control_children.push(
                label()
                    .line_height(1.5)
                    .text(bidi(sp.edit_off_hint, rtl))
                    .font_size(12.)
                    .color(tok.muted)
                    .width(Size::fill())
                    .text_align(align)
                    .into(),
            );
        }

        let controls = rect()
            .width(Size::px(236.))
            .min_width(Size::px(236.))
            .max_width(Size::px(236.))
            .height(Size::fill())
            .vertical()
            .spacing(10.)
            .children(control_children);

        let close_ctx = ctx;
        let close_button = crate::thumbs::action_button(
            sp.preview_close,
            sp.preview_close.to_owned(),
            true,
            tok,
            rtl,
            true,
            move |_| close_preview(close_ctx),
        );

        let title_block = rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .vertical()
            .spacing(2.)
            .cross_align(cross_start(rtl))
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(sp.preview_title(filter), rtl))
                    .font_size(16.)
                    .font_weight(FontWeight::BOLD)
                    .color(tok.text)
                    .width(Size::fill())
                    .text_align(align),
            )
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi_auto(&name))
                    .font_size(12.5)
                    .color(tok.muted)
                    .width(Size::fill())
                    .text_align(align)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            );

        let header = rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(10.)
            .children(order(vec![title_block.into(), close_button], rtl));

        let viewport_el = rect()
            .width(Size::flex(1.))
            .height(Size::fill())
            .min_width(Size::px(0.))
            .min_height(Size::px(0.))
            .overflow(Overflow::Clip)
            .corner_radius(12.)
            .background(tok.bg)
            .border(Border::new().fill(tok.border).width(1.))
            .on_sized(move |e: Event<SizedEventData>| viewport.set_if_modified(e.area))
            .child(body_content);

        let body = rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .min_width(Size::px(0.))
            .min_height(Size::px(0.))
            .horizontal()
            .content(Content::flex())
            .spacing(12.)
            .children(order(vec![viewport_el.into(), controls.into()], rtl));

        // Keep the disclaimer visible even while an updated preview renders;
        // the busy hint is appended so the note never disappears.
        let footer_text = if is_busy && effective_view == ModalView::Result {
            format!("{} · {}", sp.preview_note, sp.preview_updating)
        } else {
            sp.preview_note.to_owned()
        };
        let footer = label()
            .line_height(1.4)
            .text(bidi(&footer_text, rtl))
            .font_size(12.)
            .color(tok.muted)
            .width(Size::fill())
            .text_align(TextAlign::Center)
            .a11y_builder(|node| {
                node.set_live(accesskit::Live::Polite);
            });

        let dialog = rect()
            .width(Size::px(960.))
            .height(Size::px(660.))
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
            .a11y_alt(sp.preview_title(filter).to_owned())
            .a11y_builder(|node| {
                node.set_modal();
            })
            .child(header)
            .child(body)
            .child(footer);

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

/// The scan preview modal element while an image preview is open, if any.
pub fn preview_modal(lang: Lang, tok: Tokens, ctx: ImagesCtx) -> Option<Element> {
    let id = (*ctx.preview.read())?;
    let entry = ctx
        .items
        .read()
        .iter()
        .find(|entry| entry.id == id && entry.supported)
        .cloned()?;
    let filter = *ctx.scan.read();
    Some(
        ImagePreviewModal {
            id,
            path: Arc::new(entry.path),
            name: entry.name,
            filter,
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

    #[test]
    fn margins_follow_the_shipped_grammar_and_range() {
        assert_eq!(parse_margin("0"), Some(0.0));
        assert_eq!(parse_margin(" 12.5 "), Some(12.5));
        assert_eq!(parse_margin("50"), Some(50.0));
        assert_eq!(parse_margin("50.01"), None);
        assert_eq!(parse_margin("-1"), None);
        assert_eq!(parse_margin("1."), None);
        assert_eq!(parse_margin(".5"), None);
        assert_eq!(parse_margin("1.2.3"), None);
        assert_eq!(parse_margin("١٢"), None);
        assert_eq!(parse_margin(""), None);
        assert_eq!(parse_margin("abc"), None);
    }

    #[test]
    fn margin_display_drops_trailing_zero_for_whole_numbers() {
        assert_eq!(format_margin(0.0), "0 mm");
        assert_eq!(format_margin(12.5), "12.5 mm");
        assert_eq!(format_margin(50.0), "50 mm");
    }

    #[test]
    fn supported_extensions_are_case_insensitive() {
        for name in [
            "a.jpg", "b.JPEG", "c.png", "d.WebP", "e.bmp", "f.tif", "g.TIFF",
        ] {
            assert!(is_supported_image(Path::new(name)), "{name}");
        }
        for name in ["a.gif", "b.pdf", "c", "d.svg", "e.heic"] {
            assert!(!is_supported_image(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn suggested_name_uses_first_image_base() {
        assert_eq!(
            suggested_file_name(&base_name(Path::new("C:/صور/غلاف المشروع.png")), "صور"),
            "غلاف المشروع_صور.pdf"
        );
        assert_eq!(
            suggested_file_name(&base_name(Path::new("C:/pics/photo.JPG")), "images"),
            "photo_images.pdf"
        );
    }

    #[test]
    fn localized_images_strings_cover_success_counts_and_failures() {
        assert_eq!(Lang::Ar.images().count_badge(1), "صورة واحدة");
        assert_eq!(Lang::Ar.images().count_badge(2), "صورتان");
        assert_eq!(Lang::En.images().count_badge(3), "3 images");
        assert!(Lang::En.images().success_message(4).contains('4'));
        assert!(Lang::Ar.images().success_message(4).contains('4'));
        let bad = Lang::En
            .images()
            .failure_detail("INVALID_IMAGE", Some("corrupt.png"), None);
        assert!(bad.contains("corrupt.png"));
        let folder = Lang::Ar
            .images()
            .failure_detail("IO", None, Some("D:/مجلد"));
        assert!(folder.contains("D:/مجلد"));
        assert!(Lang::En
            .images()
            .failure_detail("IO", None, None)
            .contains("IO"));
    }

    #[test]
    fn mapping_to_core_options_keeps_fit_image_uncropped() {
        assert_eq!(PageSizeChoice::FitImage.core(), CorePageSize::FitImage);
        assert_eq!(
            OrientationChoice::Portrait.core(),
            CoreOrientation::Portrait
        );
        assert_eq!(FitChoice::Fill.core(), CoreFitMode::Fill);
    }

    #[test]
    fn localized_scan_strings_cover_filters_progress_and_preview() {
        for lang in [Lang::Ar, Lang::En] {
            let sp = lang.images();
            for filter in [
                ScanFilter::Off,
                ScanFilter::Color,
                ScanFilter::Gray,
                ScanFilter::Bw,
            ] {
                assert!(!sp.scan_filter_name(filter).is_empty());
                assert!(!sp.scan_filter_desc(filter).is_empty());
            }
            assert!(sp.scan_step(2, 5).contains('2') && sp.scan_step(2, 5).contains('5'));
            assert!(sp.scan_progress(40).contains("40"));
            assert!(sp.success_message_scanned(3).contains('3'));
            assert!(sp.preview_a11y("صفحة.png").contains("صفحة.png"));
            assert_eq!(sp.preview_title(ScanFilter::Off), sp.preview_original_title);
            assert_eq!(sp.preview_title(ScanFilter::Gray), sp.preview_scan_title);
            for text in [
                sp.preview_updating,
                sp.preview_view_result,
                sp.preview_view_crop,
                sp.filters_title,
                sp.crop_hint,
                sp.rotate_left,
                sp.rotate_right,
                sp.auto_crop,
                sp.auto_crop_a11y,
                sp.reset_edits,
                sp.reset_edits_a11y,
                sp.contrast,
                sp.edit_off_hint,
            ] {
                assert!(!text.is_empty());
            }
            for index in 0..4 {
                assert!(!sp.corner_name(index).is_empty());
            }
            assert!(sp.preview_view_a11y(false).contains(sp.preview_view_result));
            assert!(sp.preview_view_a11y(true).contains(sp.preview_view_crop));
        }
        assert_ne!(
            Lang::Ar.images().preview_view_crop,
            Lang::En.images().preview_view_crop
        );
        assert_ne!(Lang::Ar.images().reset_edits, Lang::En.images().reset_edits);
        assert_ne!(
            Lang::Ar.images().edit_off_hint,
            Lang::En.images().edit_off_hint
        );
        assert_ne!(Lang::Ar.images().corner_tl, Lang::En.images().corner_tl);
        assert_ne!(
            Lang::Ar.images().scan_filter_name(ScanFilter::Bw),
            Lang::En.images().scan_filter_name(ScanFilter::Bw)
        );
        assert_ne!(
            Lang::Ar.images().scan_filter_name(ScanFilter::Gray),
            Lang::En.images().scan_filter_name(ScanFilter::Gray)
        );
        assert_ne!(
            Lang::Ar.images().scan_filter_desc(ScanFilter::Gray),
            Lang::En.images().scan_filter_desc(ScanFilter::Gray)
        );
        assert_eq!(ScanFilter::Gray.extension(), "png");
        assert_eq!(ScanFilter::Bw.extension(), "png");
        assert_eq!(ScanFilter::Color.extension(), "jpg");
    }

    #[test]
    fn phased_fraction_splits_scan_and_convert() {
        assert_eq!(job_fraction(false, ImagesPhase::Converting, 1, 4), 0.25);
        assert_eq!(job_fraction(false, ImagesPhase::Converting, 9, 4), 1.0);
        assert_eq!(job_fraction(false, ImagesPhase::Converting, 0, 0), 0.0);
        assert_eq!(job_fraction(true, ImagesPhase::Scanning, 1, 4), 0.1875);
        assert_eq!(job_fraction(true, ImagesPhase::Scanning, 4, 4), 0.75);
        assert_eq!(job_fraction(true, ImagesPhase::Converting, 2, 4), 0.875);
        assert_eq!(job_fraction(true, ImagesPhase::Converting, 4, 4), 1.0);
    }

    fn test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "freya-images-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    fn scan_temp_dirs_for(run_id: u64) -> Vec<PathBuf> {
        let base = std::env::temp_dir();
        let prefix = format!("pdf-toolkit-scan-{}-{run_id}-", std::process::id());
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with(&prefix))
                    })
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        dirs
    }

    #[test]
    fn scan_job_writes_pdf_cleans_temp_and_keeps_originals() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let hash = |path: &Path| -> u64 {
            let bytes = std::fs::read(path).expect("read original");
            let mut hasher = DefaultHasher::new();
            bytes.hash(&mut hasher);
            hasher.finish()
        };

        let root = test_dir("scan");
        let src = root.join("صور ممسوحة");
        std::fs::create_dir_all(&src).expect("create source folder");
        let mut inputs = Vec::new();
        for (index, name) in ["صفحة أولى.png", "صفحة ثانية.png"].iter().enumerate()
        {
            let path = src.join(name);
            let mut page = image::RgbImage::from_pixel(360, 480, image::Rgb([244, 240, 228]));
            for y in (80 + index as u32 * 30)..(120 + index as u32 * 30) {
                for x in 60..300 {
                    page.put_pixel(x, y, image::Rgb([25, 22, 20]));
                }
            }
            page.save_with_format(&path, image::ImageFormat::Png)
                .expect("save test page");
            inputs.push(path);
        }
        let before: Vec<u64> = inputs.iter().map(|path| hash(path)).collect();
        let output = root.join("نتيجة المسح.pdf");
        let before_dirs = scan_temp_dirs_for(77);
        for filter in [ScanFilter::Color, ScanFilter::Gray, ScanFilter::Bw] {
            let shared = Arc::new(Mutex::new(ImagesShared {
                phase: ImagesPhase::Scanning,
                done: 0,
                total: u32::try_from(inputs.len()).unwrap_or(0),
                result: None,
            }));
            let cancel = Arc::new(AtomicBool::new(false));
            run_scan_job(
                inputs.clone(),
                ImageOptions {
                    page_size: CorePageSize::A4,
                    orientation: CoreOrientation::Auto,
                    margin_mm: 0.0,
                    fit_mode: CoreFitMode::Fit,
                },
                &output,
                ScanRequest { filter, edits: &[] },
                77,
                &shared,
                &cancel,
            )
            .expect("scan job succeeds");
            let guard = lock_shared(&shared);
            assert_eq!(guard.phase, ImagesPhase::Converting);
            assert_eq!(guard.done, inputs.len() as u32);
            drop(guard);
            let bytes = std::fs::read(&output).expect("read output pdf");
            assert!(bytes.starts_with(b"%PDF-"), "{filter:?} output is not PDF");
            assert_eq!(
                scan_temp_dirs_for(77),
                before_dirs,
                "temp scan folder left behind after {filter:?}"
            );
            let _ = std::fs::remove_file(&output);
        }
        let after: Vec<u64> = inputs.iter().map(|path| hash(path)).collect();
        assert_eq!(before, after, "original images were modified");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn edits_map_sanitizes_drops_neutral_and_removes_with_image() {
        let mut map = BTreeMap::new();
        assert_eq!(edits_in_map(&map, 9), ScanEdits::default());
        set_edits_in_map(
            &mut map,
            7,
            ScanEdits {
                rotation: 6,
                crop: None,
                contrast: 250,
            },
        );
        let stored = edits_in_map(&map, 7);
        assert_eq!(stored.rotation, 2);
        assert_eq!(stored.contrast, CONTRAST_LIMIT);
        assert!(map.contains_key(&7));
        set_edits_in_map(&mut map, 7, ScanEdits::default());
        assert!(map.is_empty(), "neutral edits must not stay in the map");
        set_edits_in_map(
            &mut map,
            3,
            ScanEdits {
                rotation: 0,
                crop: None,
                contrast: -25,
            },
        );
        assert!(map.contains_key(&3));
        assert_eq!(edits_in_map(&map, 3).contrast, -25);
    }

    #[test]
    fn scan_job_applies_edits_and_keeps_originals() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let hash = |path: &Path| -> u64 {
            let bytes = std::fs::read(path).expect("read original");
            let mut hasher = DefaultHasher::new();
            bytes.hash(&mut hasher);
            hasher.finish()
        };

        let root = test_dir("scan-edits");
        let input = root.join("صفحة معدلة.png");
        let mut page = image::RgbImage::new(320, 420);
        for y in 0..420 {
            for x in 0..320 {
                let pixel = if x < 160 {
                    image::Rgb([210, 50, 40])
                } else {
                    image::Rgb([30, 70, 200])
                };
                page.put_pixel(x, y, pixel);
            }
        }
        page.save_with_format(&input, image::ImageFormat::Png)
            .expect("save test page");
        let before = hash(&input);
        let options = ImageOptions {
            page_size: CorePageSize::A4,
            orientation: CoreOrientation::Auto,
            margin_mm: 0.0,
            fit_mode: CoreFitMode::Fit,
        };
        let run = |name: &str, edits: &[ScanEdits]| -> Vec<u8> {
            let out = root.join(name);
            let shared = Arc::new(Mutex::new(ImagesShared {
                phase: ImagesPhase::Scanning,
                done: 0,
                total: 1,
                result: None,
            }));
            let cancel = Arc::new(AtomicBool::new(false));
            run_scan_job(
                vec![input.clone()],
                options,
                &out,
                ScanRequest {
                    filter: ScanFilter::Color,
                    edits,
                },
                91,
                &shared,
                &cancel,
            )
            .expect("edited scan job succeeds");
            std::fs::read(out).expect("read pdf")
        };

        let plain = run("plain.pdf", &[]);
        let edited = run(
            "edited.pdf",
            &[ScanEdits {
                rotation: 1,
                crop: Some(NormQuad {
                    corners: [
                        scan::NormPoint { x: 0.5, y: 0.0 },
                        scan::NormPoint { x: 1.0, y: 0.0 },
                        scan::NormPoint { x: 1.0, y: 1.0 },
                        scan::NormPoint { x: 0.5, y: 1.0 },
                    ],
                }),
                contrast: 40,
            }],
        );
        assert!(plain.starts_with(b"%PDF-"));
        assert!(edited.starts_with(b"%PDF-"));
        assert_ne!(plain, edited, "rotation/crop/contrast must affect the PDF");
        assert_eq!(before, hash(&input), "original image was modified");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelled_scan_job_removes_temp_files_and_writes_nothing() {
        let root = test_dir("cancel");
        let input = root.join("ورقة.png");
        image::RgbImage::from_pixel(120, 160, image::Rgb([250, 250, 250]))
            .save_with_format(&input, image::ImageFormat::Png)
            .expect("save page");
        let output = root.join("out.pdf");
        let shared = Arc::new(Mutex::new(ImagesShared {
            phase: ImagesPhase::Scanning,
            done: 0,
            total: 1,
            result: None,
        }));
        let cancel = Arc::new(AtomicBool::new(true));
        let before_dirs = scan_temp_dirs_for(78);
        let error = run_scan_job(
            vec![input],
            ImageOptions {
                page_size: CorePageSize::A4,
                orientation: CoreOrientation::Auto,
                margin_mm: 0.0,
                fit_mode: CoreFitMode::Fit,
            },
            &output,
            ScanRequest {
                filter: ScanFilter::Bw,
                edits: &[],
            },
            78,
            &shared,
            &cancel,
        )
        .expect_err("cancelled job fails");
        assert_eq!(error.code().as_str(), "CANCELLED");
        assert!(!output.exists(), "cancelled job wrote a PDF");
        assert_eq!(
            scan_temp_dirs_for(78),
            before_dirs,
            "temp folder left behind"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

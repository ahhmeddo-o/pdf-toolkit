//! Offline page thumbnails for the Pages screen: real previews rendered by
//! the bundled PDFium library through the local `pdf-preview` crate, a
//! select / clear / invert toolbar, per-card selection and rotation preview,
//! and a large preview modal with keyboard paging.
//!
//! Nothing here touches the network. Rendering and JPEG decoding happen off
//! the UI thread; decoded images are cached in memory (bounded) so scrolling
//! and reopening the modal do not decode the same page again.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use freya::elements::image::ImageHandle;
use freya::engine::prelude::{SkData, SkImage};
use freya::prelude::*;
use pdf_preview::PdfiumEngine;

use crate::i18n::{bidi, bidi_auto, Lang};
use crate::pages::{PagesCtx, PagesMode};
use crate::ranges::{self, format_page_expression};
use crate::theme::Tokens;
use crate::widgets::{ghost_button, panel_shell};
use crate::{cross_start, is_activation_press, order};

pub const THUMB_WIDTH: u32 = 160;
pub const LARGE_WIDTH: u32 = 560;
pub const THUMB_COLUMNS: usize = 4;
const MAX_DECODED_THUMBS: usize = 240;

// ---------------------------------------------------------------------------
// PDFium engine and decoded image cache
// ---------------------------------------------------------------------------

static ENGINE: OnceLock<Result<PdfiumEngine, String>> = OnceLock::new();

/// Folders that may hold the bundled PDFium library (`pdfium.dll` on Windows,
/// `libpdfium.so` on Linux), most specific first: beside the executable and in
/// nearby source-tree ancestors. Kept path-independent so the release binary
/// never embeds a build machine's folder names.
fn library_candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("pdfium"));
            candidates.push(exe_dir.join("resources").join("pdfium"));
            if cfg!(target_os = "linux") {
                candidates.push(exe_dir.join("resources").join("pdfium-linux-x64"));
            }
            let mut cursor = Some(exe_dir);
            for _ in 0..5 {
                let Some(dir) = cursor else {
                    break;
                };
                candidates.push(dir.join("resources").join("pdfium"));
                if cfg!(target_os = "linux") {
                    candidates.push(dir.join("resources").join("pdfium-linux-x64"));
                }
                cursor = dir.parent();
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

fn engine() -> Result<&'static PdfiumEngine, String> {
    ENGINE
        .get_or_init(|| {
            let mut last_error = "PDFium library was not found".to_owned();
            for dir in library_candidates() {
                if !dir.is_dir() {
                    continue;
                }
                match PdfiumEngine::load(&dir) {
                    Ok(engine) => return Ok(engine),
                    Err(error) => last_error = error.to_string(),
                }
            }
            Err(last_error)
        })
        .as_ref()
        .map_err(|error| error.clone())
}

/// True when the bundled engine loaded; checked before drawing the grid so
/// a missing library shows a clear notice instead of a wall of failed cards.
pub fn engine_available() -> bool {
    engine().is_ok()
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ThumbKey {
    path: PathBuf,
    modified: Option<(u64, u32)>,
    page: u32,
    width: u32,
}

impl ThumbKey {
    fn new(path: &Path, page: u32, width: u32) -> Self {
        let modified = fs::metadata(path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|delta| (delta.as_secs(), delta.subsec_nanos()));
        Self {
            path: path.to_path_buf(),
            modified,
            page,
            width,
        }
    }
}

struct ThumbCache {
    map: HashMap<ThumbKey, ImageHandle>,
    order: VecDeque<ThumbKey>,
}

static THUMB_CACHE: OnceLock<Mutex<ThumbCache>> = OnceLock::new();

fn cache_cell() -> &'static Mutex<ThumbCache> {
    THUMB_CACHE.get_or_init(|| {
        Mutex::new(ThumbCache {
            map: HashMap::new(),
            order: VecDeque::new(),
        })
    })
}

fn cache_get(key: &ThumbKey) -> Option<ImageHandle> {
    let guard = cache_cell()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.map.get(key).cloned()
}

fn cache_put(key: ThumbKey, handle: ImageHandle) {
    let mut guard = cache_cell()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.map.contains_key(&key) {
        return;
    }
    while guard.order.len() >= MAX_DECODED_THUMBS {
        match guard.order.pop_front() {
            Some(oldest) => {
                guard.map.remove(&oldest);
            }
            None => break,
        }
    }
    guard.order.push_back(key.clone());
    guard.map.insert(key, handle);
}

fn decode_jpeg(bytes: &[u8]) -> Option<ImageHandle> {
    let image = SkImage::from_encoded(SkData::new_copy(bytes))?;
    let image = image.make_raster_image(None, None).unwrap_or(image);
    Some(ImageHandle::new(image, Bytes::copy_from_slice(bytes)))
}

/// Renders (or reuses) one page preview. Blocking: call from `thread(...)`.
/// Errors are stable codes, never raw PDFium text, so the UI can translate them.
pub fn load_handle(path: &Path, page: u32, width: u32) -> Result<ImageHandle, &'static str> {
    let key = ThumbKey::new(path, page, width);
    if let Some(handle) = cache_get(&key) {
        return Ok(handle);
    }
    let engine = engine().map_err(|_| "PREVIEW_UNAVAILABLE")?;
    let bytes = engine
        .render_thumbnail(path, page, width)
        .map_err(|error| error.code())?;
    let handle = decode_jpeg(&bytes).ok_or("PREVIEW_FAILED")?;
    cache_put(key, handle.clone());
    Ok(handle)
}

// ---------------------------------------------------------------------------
// Pure selection / rotation helpers (mirroring `ui/js/tabs/pages.js`)
// ---------------------------------------------------------------------------

/// Pages 1..=page_count that are currently selected by the ranges field.
/// An empty field selects nothing; a syntax or bounds error returns `None`.
pub fn parse_selected_pages(normalized: &str, page_count: u32) -> Option<Vec<u32>> {
    if normalized.is_empty() {
        return Some(Vec::new());
    }
    let parsed = ranges::parse_expression(normalized, Some(page_count)).ok()?;
    let mut pages: Vec<u32> = Vec::new();
    for group in &parsed.groups {
        for page in group.start..=group.end {
            pages.push(page);
        }
    }
    pages.sort_unstable();
    pages.dedup();
    Some(pages)
}

fn sorted_unique(pages: &[u32], page_count: u32) -> Vec<u32> {
    let mut unique: Vec<u32> = pages
        .iter()
        .copied()
        .filter(|&page| page >= 1 && page <= page_count)
        .collect();
    unique.sort_unstable();
    unique.dedup();
    unique
}

pub fn toggle_page_selection(pages: &[u32], page: u32, page_count: u32) -> Vec<u32> {
    let mut next = sorted_unique(pages, page_count);
    if let Some(index) = next.iter().position(|&current| current == page) {
        next.remove(index);
    } else if page >= 1 && page <= page_count {
        next.push(page);
        next.sort_unstable();
    }
    next
}

pub fn add_range_selection(pages: &[u32], from: u32, to: u32, page_count: u32) -> Vec<u32> {
    let mut next = sorted_unique(pages, page_count);
    let low = from.min(to).max(1);
    let high = from.max(to).min(page_count);
    if low <= high {
        for page in low..=high {
            next.push(page);
        }
    }
    next.sort_unstable();
    next.dedup();
    next
}

pub fn invert_page_selection(pages: &[u32], page_count: u32) -> Vec<u32> {
    let selected: HashSet<u32> = sorted_unique(pages, page_count).into_iter().collect();
    (1..=page_count)
        .filter(|page| !selected.contains(page))
        .collect()
}

pub fn select_all_text(page_count: u32) -> String {
    if page_count <= 1 {
        "1".to_owned()
    } else {
        format!("1-{page_count}")
    }
}

pub fn normalize_degrees(degrees: i32) -> u16 {
    match degrees {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

/// Rotation shown on one card in the rotate mode preview.
pub fn card_rotation(
    preview_degrees: u16,
    all_when_empty: bool,
    selected: bool,
    has_selection: bool,
) -> u16 {
    if preview_degrees == 0 {
        return 0;
    }
    if has_selection {
        if selected {
            preview_degrees
        } else {
            0
        }
    } else if all_when_empty {
        preview_degrees
    } else {
        0
    }
}

// ---------------------------------------------------------------------------
// Shared small native button (exposes a caller-supplied accessible label)
// ---------------------------------------------------------------------------

pub(crate) fn action_button(
    text: &str,
    a11y_label: String,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    auto_focus: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    let mut hovered = use_state(|| false);
    let a11y_id = use_a11y();
    let focus = use_focus(a11y_id);
    let keyboard_focus = focus() == Focus::Keyboard;
    let is_hovered = enabled && *hovered.read();
    let (bg, fg, border_fill) = if !enabled {
        (Color::TRANSPARENT, tok.muted, Color::TRANSPARENT)
    } else if keyboard_focus {
        (tok.surface, tok.text, tok.focus_ring)
    } else if is_hovered {
        (tok.surface_hover, tok.text, Color::TRANSPARENT)
    } else {
        (Color::TRANSPARENT, tok.text, tok.border)
    };
    rect()
        .height(Size::px(28.))
        .padding(Gaps::new(4., 9., 4., 9.))
        .corner_radius(8.)
        .center()
        .background(bg)
        .border(Border::new().fill(border_fill).width(1.))
        .a11y_id(a11y_id)
        .a11y_role(AccessibilityRole::Button)
        .a11y_alt(a11y_label)
        .a11y_enabled(enabled)
        .a11y_focusable(enabled)
        .a11y_auto_focus(auto_focus)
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
            on_press(e);
        })
        // The visible label is wrapped so Freya's accessibility name does not
        // get replaced by the child's text: each zoom button must keep its
        // unique "Enlarge page N" name for screen readers.
        .child(
            rect().child(
                label()
                    .line_height(1.3)
                    .text(bidi(text, rtl))
                    .font_size(12.)
                    .font_weight(FontWeight::MEDIUM)
                    .color(fg)
                    .max_lines(1),
            ),
        )
        .into()
}

// ---------------------------------------------------------------------------
// Selection and modal state handlers
// ---------------------------------------------------------------------------

fn set_ranges_and_announcement(ctx: PagesCtx, text: String, announcement: String) {
    let mut ranges = ctx.ranges;
    ranges.set_if_modified(text);
    let mut live = ctx.announcement;
    live.set_if_modified(announcement);
}

fn set_selection(ctx: PagesCtx, pages: &[u32], anchor: Option<u32>, announcement: String) {
    let formatted = format_page_expression(pages);
    set_ranges_and_announcement(ctx, formatted, announcement);
    let mut anchor_state = ctx.anchor;
    anchor_state.set_if_modified(anchor);
}

pub fn open_preview(ctx: PagesCtx, page: u32) {
    if *ctx.busy.peek() {
        return;
    }
    let mut preview = ctx.preview;
    preview.set_if_modified(Some(page));
    let mut live = ctx.announcement;
    live.set_if_modified(String::new());
}

pub fn close_preview(ctx: PagesCtx) {
    let mut preview = ctx.preview;
    preview.set_if_modified(None);
}

/// Moves the large preview by `delta` pages, clamped to the document.
pub fn preview_step(ctx: PagesCtx, delta: i32) {
    let Some(current) = *ctx.preview.peek() else {
        return;
    };
    let total = ctx
        .entry
        .peek()
        .as_ref()
        .filter(|entry| entry.is_ready())
        .and_then(|entry| entry.pages)
        .unwrap_or(0);
    if total == 0 {
        return;
    }
    let next = (i64::from(current) + i64::from(delta)).clamp(1, i64::from(total)) as u32;
    if next != current {
        let mut preview = ctx.preview;
        preview.set_if_modified(Some(next));
    }
}

fn thumb_activated(ctx: PagesCtx, page: u32, total: u32, lang: Lang) {
    if *ctx.busy.peek() || total == 0 || page == 0 || page > total {
        return;
    }
    let sp = lang.preview();
    let normalized = ranges::normalize_range_text(&ctx.ranges.peek());
    let current = parse_selected_pages(&normalized, total).unwrap_or_default();
    let shift = *ctx.shift.peek();
    if shift {
        let stored_anchor = (*ctx.anchor.peek()).filter(|&anchor| anchor >= 1 && anchor <= total);
        let anchor = stored_anchor.or_else(|| current.first().copied());
        if let Some(anchor_page) = anchor {
            if anchor_page != page {
                let from = anchor_page.min(page);
                let to = anchor_page.max(page);
                let next = add_range_selection(&current, from, to, total);
                set_selection(ctx, &next, Some(anchor_page), sp.announce_range(from, to));
                return;
            }
        }
    }
    let was_selected = current.contains(&page);
    let next = toggle_page_selection(&current, page, total);
    let message = if was_selected {
        sp.announce_deselected(page)
    } else {
        sp.announce_selected(page)
    };
    set_selection(ctx, &next, Some(page), message);
}

fn select_all_pages(ctx: PagesCtx, total: u32, lang: Lang) {
    if *ctx.busy.peek() || total == 0 {
        return;
    }
    let text = select_all_text(total);
    let message = lang.preview().announce_count(total as usize);
    set_ranges_and_announcement(ctx, text, message);
}

fn clear_selection(ctx: PagesCtx, total: u32, lang: Lang) {
    if *ctx.busy.peek() || total == 0 {
        return;
    }
    let message = lang.preview().announce_cleared.to_owned();
    set_ranges_and_announcement(ctx, String::new(), message);
}

fn invert_selection(ctx: PagesCtx, total: u32, lang: Lang) {
    if *ctx.busy.peek() || total == 0 {
        return;
    }
    let normalized = ranges::normalize_range_text(&ctx.ranges.peek());
    let current = parse_selected_pages(&normalized, total).unwrap_or_default();
    let next = invert_page_selection(&current, total);
    let text = format_page_expression(&next);
    let message = lang.preview().announce_count(next.len());
    set_ranges_and_announcement(ctx, text, message);
}

// ---------------------------------------------------------------------------
// One selectable page thumbnail card
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
enum ThumbLoad {
    Idle,
    Loading,
    Loaded(ImageHandle),
    Failed(&'static str),
}

#[derive(PartialEq)]
struct PageThumb {
    path: Arc<PathBuf>,
    page: u32,
    total: u32,
    selected: bool,
    rotation: u16,
    enabled: bool,
    lang: Lang,
    tok: Tokens,
    ctx: PagesCtx,
}

impl Component for PageThumb {
    // Cards are keyed by document + page so changing the PDF remounts them and
    // their lazy-load state never shows pages from the previous file.
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&(self.path.clone(), self.page))
    }

    fn render(&self) -> impl IntoElement {
        let lang = self.lang;
        let tok = self.tok;
        let rtl = lang.is_rtl();
        let sp = lang.preview();
        let page = self.page;
        let total = self.total;
        let selected = self.selected;
        let enabled = self.enabled;
        let rotation = self.rotation;
        let ctx = self.ctx;
        let path = self.path.clone();

        let load = use_state(|| ThumbLoad::Idle);
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let keyboard_focus = focus() == Focus::Keyboard;
        let load_snapshot = load.read().clone();
        let is_hovered = enabled && *hovered.read();

        let (backdrop, border_fill, border_width) = if selected {
            (tok.accent_soft, tok.accent, 2.)
        } else if is_hovered {
            (tok.surface_hover, tok.border_strong, 1.)
        } else {
            (tok.bg, tok.border, 1.)
        };
        let border_fill = if keyboard_focus {
            tok.focus_ring
        } else {
            border_fill
        };
        let border_width = if keyboard_focus { 2. } else { border_width };

        let preview_layer: Element = match &load_snapshot {
            ThumbLoad::Idle | ThumbLoad::Loading => rect()
                .width(Size::px(50.))
                .height(Size::px(66.))
                .corner_radius(6.)
                .background(tok.border)
                .into(),
            ThumbLoad::Loaded(handle) => image(handle.clone())
                .width(Size::fill())
                .height(Size::fill())
                .sampling_mode(SamplingMode::Mitchell)
                .aspect_ratio(AspectRatio::Min)
                .rotation(rotation as f32)
                .into(),
            ThumbLoad::Failed(_code) => label()
                .line_height(1.4)
                .text(bidi(sp.failed_short, rtl))
                .font_size(12.)
                .color(tok.danger)
                .width(Size::fill())
                .text_align(TextAlign::Center)
                .into(),
        };

        let failed_detail = match &load_snapshot {
            ThumbLoad::Failed(code) => Some(sp.failed_detail(code)),
            _ => None,
        };
        let visible_path = path.clone();
        let on_visible = move |_e: Event<VisibleEventData>| {
            if !matches!(*load.peek(), ThumbLoad::Idle) {
                return;
            }
            let page = page;
            let path = visible_path.clone();
            let mut loading = load;
            loading.set(ThumbLoad::Loading);
            spawn(async move {
                let result = thread(move || load_handle(&path, page, THUMB_WIDTH)).await;
                let mut loading = load;
                match result {
                    Ok(handle) => loading.set(ThumbLoad::Loaded(handle)),
                    Err(code) => loading.set(ThumbLoad::Failed(code)),
                }
            });
        };

        let body = rect()
            .width(Size::fill())
            .height(Size::px(150.))
            .center()
            .padding(Gaps::new(6., 6., 6., 6.))
            .corner_radius(10.)
            .overflow(Overflow::Clip)
            .background(backdrop)
            .border(Border::new().fill(border_fill).width(border_width))
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::ListBoxOption)
            .a11y_alt(sp.page_label(page))
            .a11y_enabled(enabled)
            .a11y_focusable(enabled)
            .a11y_builder(move |node| {
                node.set_selected(selected);
                if let Some(detail) = &failed_detail {
                    node.set_description(detail.clone());
                }
            })
            .cursor(if enabled {
                CursorIcon::Pointer
            } else {
                CursorIcon::NotAllowed
            })
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .on_visible(on_visible)
            .on_all_press(move |e: Event<PressEventData>| {
                if !enabled || !is_activation_press(e.data()) {
                    return;
                }
                a11y_id.request_focus();
                e.stop_propagation();
                thumb_activated(ctx, page, total, lang);
            })
            // Wrapped so a failed card keeps its "Page N" accessible name
            // even though the failure text is also shown inside the card.
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .child(preview_layer),
            );

        let zoom_button = action_button(
            sp.zoom,
            sp.enlarge(page),
            enabled,
            tok,
            rtl,
            false,
            move |_| open_preview(ctx, page),
        );

        let footer = rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .main_align(Alignment::SpaceBetween)
            .spacing(4.)
            .children(order(
                vec![
                    rect()
                        .min_width(Size::px(0.))
                        .child(
                            label()
                                .line_height(1.4)
                                .text(bidi(&sp.page_label(page), rtl))
                                .font_size(12.)
                                .color(tok.muted)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis)
                                .font_tabular(),
                        )
                        .into(),
                    zoom_button,
                ],
                rtl,
            ));

        rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .vertical()
            .spacing(3.)
            .cross_align(cross_start(rtl))
            .child(body)
            .child(footer)
    }
}

// ---------------------------------------------------------------------------
// Toolbar, grid, and live announcements
// ---------------------------------------------------------------------------

fn unavailable_panel(tok: Tokens, rtl: bool, title: &str, message: &str) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    panel_shell(
        tok,
        rtl,
        title,
        None,
        vec![label()
            .line_height(1.4)
            .text(bidi(message, rtl))
            .font_size(13.)
            .color(tok.muted)
            .width(Size::fill())
            .text_align(align)
            .into()],
    )
}

fn live_region(text: &str, tok: Tokens) -> Element {
    label()
        .line_height(1.)
        .text(bidi_auto(text))
        .font_size(1.)
        .color(tok.bg)
        .width(Size::px(1.))
        .height(Size::px(1.))
        .max_lines(1)
        .a11y_builder(|node| {
            node.set_live(accesskit::Live::Polite);
            node.set_live_atomic();
        })
        .into()
}

#[allow(clippy::too_many_arguments)]
pub fn thumbs_panel(
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    entry: Option<&crate::model::FileEntry>,
    page_count: Option<u32>,
    mode: PagesMode,
    ranges_text: &str,
    degrees: i32,
    running: bool,
    ctx: PagesCtx,
) -> Element {
    let sp = lang.pages();
    let preview = lang.preview();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let Some(total) = page_count
        .filter(|&count| count >= 1)
        .filter(|_| entry.is_some_and(|item| item.status == crate::model::EntryStatus::Ready))
    else {
        return unavailable_panel(tok, rtl, sp.thumbs_title, sp.thumbs_empty);
    };
    if !engine_available() {
        return unavailable_panel(tok, rtl, sp.thumbs_title, preview.unavailable);
    }
    let Some(entry) = entry else {
        return unavailable_panel(tok, rtl, sp.thumbs_title, sp.thumbs_empty);
    };
    let Some(path) = entry.path.clone() else {
        return unavailable_panel(tok, rtl, sp.thumbs_title, sp.thumbs_empty);
    };
    let path = Arc::new(path);

    let normalized = ranges::normalize_range_text(ranges_text);
    let parsed = parse_selected_pages(&normalized, total);
    let parse_valid = parsed.is_some();
    let selected_pages = parsed.clone().unwrap_or_default();
    let selected_set: HashSet<u32> = selected_pages.iter().copied().collect();
    let has_selection = !selected_set.is_empty();

    let preview_degrees = if mode == PagesMode::Rotate && parse_valid {
        normalize_degrees(degrees)
    } else {
        0
    };
    let rotating_all = mode == PagesMode::Rotate && parse_valid && selected_set.is_empty();

    let summary = if mode == PagesMode::Rotate
        && (normalized.is_empty() || (parse_valid && selected_set.is_empty()))
    {
        preview.rotating_all.to_owned()
    } else {
        preview.selected_summary(selected_set.len(), total)
    };

    let can_use_toolbar = !running && total >= 1;
    let toolbar = rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .spacing(8.)
        .children(order(
            vec![
                label()
                    .line_height(1.4)
                    .text(bidi(&summary, rtl))
                    .font_size(12.5)
                    .color(tok.muted)
                    .font_tabular()
                    .into(),
                rect()
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(2.)
                    .children(order(
                        vec![
                            ghost_button(
                                preview.select_all,
                                can_use_toolbar,
                                tok,
                                rtl,
                                move |_| select_all_pages(ctx, total, lang),
                            ),
                            ghost_button(
                                preview.clear_selection,
                                can_use_toolbar,
                                tok,
                                rtl,
                                move |_| clear_selection(ctx, total, lang),
                            ),
                            ghost_button(
                                preview.invert_selection,
                                can_use_toolbar,
                                tok,
                                rtl,
                                move |_| invert_selection(ctx, total, lang),
                            ),
                        ],
                        rtl,
                    ))
                    .into(),
            ],
            rtl,
        ));

    let announcement = ctx.announcement.read().clone();
    let live = live_region(&announcement, tok);

    let mut rows: Vec<Element> = Vec::new();
    let ids: Vec<u32> = (1..=total).collect();
    for (row_index, chunk) in ids.chunks(THUMB_COLUMNS).enumerate() {
        let mut cells: Vec<Element> = Vec::new();
        for &page in chunk {
            let selected = selected_set.contains(&page);
            let rotation = card_rotation(preview_degrees, rotating_all, selected, has_selection);
            cells.push(
                PageThumb {
                    path: path.clone(),
                    page,
                    total,
                    selected,
                    rotation,
                    enabled: can_use_toolbar,
                    lang,
                    tok,
                    ctx,
                }
                .into(),
            );
        }
        for _ in chunk.len()..THUMB_COLUMNS {
            cells.push(rect().width(Size::flex(1.)).min_width(Size::px(0.)).into());
        }
        let row = rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Start)
            .spacing(10.)
            .key((path.to_string_lossy().into_owned(), "thumb-row", row_index))
            .children(order(cells, rtl));
        rows.push(row.into());
    }

    // Cap the grid at three visible rows and scroll inside it, so a 500-page
    // document never pushes the ranges field thousands of pixels down. Cards
    // scrolled out of this viewport stay unloaded until they become visible.
    let visible_rows = rows.len().clamp(1, 3) as f32;
    let grid_height = visible_rows * 181. + (visible_rows - 1.) * 10.;
    let grid = rect()
        .width(Size::fill())
        .a11y_role(AccessibilityRole::ListBox)
        .a11y_alt(preview.grid_label)
        .child(
            ScrollView::new()
                .width(Size::fill())
                .height(Size::px(grid_height))
                .show_scrollbar(true)
                .auto_hide_scrollbars(true)
                .spacing(10.)
                .child(
                    rect()
                        .width(Size::fill())
                        .vertical()
                        .spacing(10.)
                        .padding(Gaps::new(0., 0., 0., 6.))
                        .children(rows),
                ),
        );

    let mut body: Vec<Element> = vec![toolbar.into(), live];
    if total > 0 {
        body.push(grid.into());
    } else {
        body.push(
            label()
                .line_height(1.4)
                .text(bidi(sp.thumbs_empty, rtl))
                .font_size(13.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align)
                .into(),
        );
    }
    panel_shell(tok, rtl, sp.thumbs_title, None, body)
}

// ---------------------------------------------------------------------------
// Large preview modal
// ---------------------------------------------------------------------------

static LARGE_TOKEN: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, PartialEq)]
enum LargeLoad {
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
struct PreviewModal {
    path: Arc<PathBuf>,
    page: u32,
    total: u32,
    lang: Lang,
    tok: Tokens,
    ctx: PagesCtx,
}

impl Component for PreviewModal {
    fn render(&self) -> impl IntoElement {
        let lang = self.lang;
        let tok = self.tok;
        let rtl = lang.is_rtl();
        let sp = lang.preview();
        let page = self.page;
        let total = self.total;
        let ctx = self.ctx;
        let path = self.path.clone();

        let load = use_state(|| LargeLoad::Idle);
        let title = sp.large_title(page, total);
        let load_deps = (page, path.clone());
        use_side_effect_with_deps(&load_deps, move |(next_page, next_path)| {
            let next_page = *next_page;
            let next_path = next_path.clone();
            let token = LARGE_TOKEN.fetch_add(1, Ordering::Relaxed);
            let mut state = load;
            state.set(LargeLoad::Loading {
                page: next_page,
                token,
            });
            spawn(async move {
                let result =
                    thread(move || load_handle(next_path.as_path(), next_page, LARGE_WIDTH)).await;
                let mut state = load;
                let still_current = matches!(
                    &*state.peek(),
                    LargeLoad::Loading { token: current, .. } if *current == token
                );
                if !still_current {
                    return;
                }
                match result {
                    Ok(handle) => state.set(LargeLoad::Loaded {
                        page: next_page,
                        token,
                        handle,
                    }),
                    Err(code) => state.set(LargeLoad::Failed {
                        page: next_page,
                        token,
                        code,
                    }),
                }
            });
        });

        let load_snapshot = load.read().clone();
        let current_for_page = match &load_snapshot {
            LargeLoad::Idle => false,
            LargeLoad::Loading { page: loaded, .. }
            | LargeLoad::Loaded { page: loaded, .. }
            | LargeLoad::Failed { page: loaded, .. } => *loaded == page,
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
                        .text(bidi(&sp.large_loading(page), rtl))
                        .font_size(13.5)
                        .color(tok.muted),
                )
                .into()
        } else {
            match &load_snapshot {
                LargeLoad::Idle | LargeLoad::Loading { .. } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .vertical()
                    .spacing(10.)
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(&sp.large_loading(page), rtl))
                            .font_size(13.5)
                            .color(tok.muted),
                    )
                    .into(),
                LargeLoad::Loaded { handle, .. } => rect()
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
                LargeLoad::Failed { code, .. } => rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .vertical()
                    .spacing(6.)
                    .padding(Gaps::new(16., 16., 16., 16.))
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(sp.large_failed, rtl))
                            .font_size(14.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(tok.danger)
                            .text_align(TextAlign::Center),
                    )
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi_auto(&sp.failed_detail(code)))
                            .font_size(12.)
                            .color(tok.muted)
                            .text_align(TextAlign::Center),
                    )
                    .into(),
            }
        };

        let close_ctx = ctx;
        let close_button = action_button(
            sp.close,
            sp.close.to_owned(),
            true,
            tok,
            rtl,
            true,
            move |_| close_preview(close_ctx),
        );

        let prev_ctx = ctx;
        let prev_enabled = page > 1;
        let prev_button = action_button(
            sp.previous_page,
            sp.previous_page.to_owned(),
            prev_enabled,
            tok,
            rtl,
            false,
            move |_| preview_step(prev_ctx, -1),
        );
        let next_ctx = ctx;
        let next_enabled = page < total;
        let next_button = action_button(
            sp.next_page,
            sp.next_page.to_owned(),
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
            .a11y_alt(title.clone())
            .a11y_builder(|node| {
                node.set_modal();
            })
            .child(header)
            .child(viewport)
            .child(footer);

        // Mirror Freya's built-in Popup: the overlay root is a global,
        // out-of-flow layer and full-window children use window percentages.
        // `Size::fill()` on a global element resolves against the wrong box,
        // which left the dialog off-centre and its header off-screen.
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

/// The large preview modal element while a page is open, if any.
pub fn preview_modal(lang: Lang, tok: Tokens, ctx: PagesCtx) -> Option<Element> {
    let page = (*ctx.preview.read())?;
    let entry = ctx.entry.read();
    let entry = entry.as_ref()?;
    if !entry.is_ready() {
        return None;
    }
    let total = entry.pages?;
    if total == 0 || page == 0 || page > total {
        return None;
    }
    let path = Arc::new(entry.path.clone()?);
    Some(
        PreviewModal {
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

    #[test]
    fn selection_helpers_mirror_the_shipped_grid() {
        assert_eq!(parse_selected_pages("", 6), Some(vec![]));
        assert_eq!(parse_selected_pages("1-3,5", 6), Some(vec![1, 2, 3, 5]));
        assert_eq!(parse_selected_pages("2,2-3", 6), Some(vec![2, 3]));
        assert_eq!(parse_selected_pages("9", 6), None);
        assert_eq!(parse_selected_pages("3-1", 6), None);

        assert_eq!(toggle_page_selection(&[1, 2, 3, 5], 2, 6), vec![1, 3, 5]);
        assert_eq!(toggle_page_selection(&[1, 3, 5], 2, 6), vec![1, 2, 3, 5]);
        assert_eq!(toggle_page_selection(&[], 4, 6), vec![4]);
        assert_eq!(toggle_page_selection(&[1], 9, 6), vec![1]);

        // Shift-click adds the inclusive range to the current selection.
        assert_eq!(add_range_selection(&[5], 2, 4, 6), vec![2, 3, 4, 5]);
        assert_eq!(add_range_selection(&[4, 2], 2, 3, 6), vec![2, 3, 4]);
        assert_eq!(add_range_selection(&[], 1, 99, 4), vec![1, 2, 3, 4]);

        assert_eq!(invert_page_selection(&[1, 2, 5], 6), vec![3, 4, 6]);
        assert_eq!(invert_page_selection(&[], 3), vec![1, 2, 3]);
        assert_eq!(invert_page_selection(&[1, 2, 3], 3), Vec::<u32>::new());
        assert_eq!(invert_page_selection(&[99], 2), vec![1, 2]);

        assert_eq!(select_all_text(1), "1");
        assert_eq!(select_all_text(5), "1-5");

        // Round trip through the shipped formatter/parser.
        let pages = [1, 2, 3, 5, 7, 8];
        let text = format_page_expression(&pages);
        assert_eq!(text, "1-3,5,7-8");
        assert_eq!(parse_selected_pages(&text, 8), Some(pages.to_vec()));
    }

    #[test]
    fn rotation_preview_follows_mode_degrees_and_selection() {
        assert_eq!(normalize_degrees(0), 0);
        assert_eq!(normalize_degrees(90), 90);
        assert_eq!(normalize_degrees(180), 180);
        assert_eq!(normalize_degrees(270), 270);
        assert_eq!(normalize_degrees(45), 0);

        // Selected pages rotate, unselected pages stay upright.
        assert_eq!(card_rotation(90, true, true, true), 90);
        assert_eq!(card_rotation(90, true, false, true), 0);
        // Empty selection in rotate mode rotates every page.
        assert_eq!(card_rotation(180, true, false, false), 180);
        assert_eq!(card_rotation(180, false, false, false), 0);
        // Non-rotate modes pass zero preview degrees.
        assert_eq!(card_rotation(0, false, true, true), 0);
    }

    #[test]
    fn missing_engine_directory_fails_cleanly() {
        // No panic and no network: an empty candidate folder is rejected by
        // the engine loader with an error instead of unwinding.
        let missing = std::env::temp_dir().join("pdf-toolkit-no-pdfium-here");
        assert!(PdfiumEngine::load(&missing).is_err());
    }

    #[test]
    fn bundled_engine_is_available_for_thumbnails() {
        // Wherever the repository's bundled PDFium library can be found, the
        // engine must load it; missing libraries degrade to a notice, not a crash.
        let dll_names = ["pdfium.dll", "libpdfium.so", "libpdfium.dylib"];
        let present = library_candidates()
            .iter()
            .any(|dir| dll_names.iter().any(|name| dir.join(name).is_file()));
        if present {
            assert!(
                engine_available(),
                "bundled PDFium failed to load: {:?}",
                engine().err()
            );
            assert!(load_handle(Path::new("Z:/missing/file.pdf"), 1, THUMB_WIDTH).is_err());
        } else {
            assert!(engine().is_err());
        }
    }
}

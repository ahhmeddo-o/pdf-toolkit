//! Shared native widgets for the Compress, Images to PDF, Pages, and Settings
//! screens. Plain Freya rects and labels, styled with the same tokens as the
//! Merge and Split screens.

use std::path::PathBuf;

use freya::prelude::*;

use crate::i18n::{bidi, bidi_auto, Lang};
use crate::theme::Tokens;
use crate::{cross_start, divider, is_activation_press, order, outline_colors};

pub const SIDE_WIDTH: f32 = 336.;

// ---------------------------------------------------------------------------
// Panels, headings, frame
// ---------------------------------------------------------------------------

pub fn panel_shell(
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

pub fn error_line(text: String, tok: Tokens, rtl: bool) -> Element {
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

pub fn heading(lang: Lang, tok: Tokens, title: &str, desc: &str, info_note: &str) -> Element {
    let rtl = lang.is_rtl();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    rect()
        .width(Size::fill())
        .vertical()
        .spacing(3.)
        .cross_align(cross_start(rtl))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(title, rtl))
                .font_size(26.)
                .font_weight(FontWeight::BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi(desc, rtl))
                .font_size(15.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi(info_note, rtl))
                .font_size(12.)
                .color(tok.accent)
                .width(Size::fill())
                .text_align(align)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        )
        .into()
}

pub fn screen_frame(rtl: bool, left_children: Vec<Element>, side: Element) -> Element {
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
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .horizontal()
        .content(Content::flex())
        .spacing(18.)
        .padding(Gaps::new(20., 24., 20., 24.))
        .children(order(vec![left_col.into(), side], rtl))
        .into()
}

/// Full-width scrollable column used by Settings (which has no side column).
pub fn wide_scroll_frame(rtl: bool, children: Vec<Element>) -> Element {
    let scroll = ScrollView::new()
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
                .children(children),
        );
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .vertical()
        .padding(Gaps::new(20., 24., 20., 24.))
        .child(scroll)
        .into()
}

pub fn side_column(tok: Tokens, children: Vec<Element>) -> Element {
    let _ = tok;
    rect()
        .width(Size::px(SIDE_WIDTH))
        .min_width(Size::px(SIDE_WIDTH))
        .height(Size::fill())
        .vertical()
        .spacing(12.)
        .cross_align(Alignment::Start)
        .children(children)
        .into()
}

pub fn summary_card(tok: Tokens, rtl: bool, title: &str, children: Vec<Element>) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    rect()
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
                .text(bidi(title, rtl))
                .font_size(16.)
                .font_weight(FontWeight::BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(divider(tok))
        .children(children)
        .into()
}

pub fn action_card(tok: Tokens, rtl: bool, children: Vec<Element>) -> Element {
    rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(6.)
        .padding(Gaps::new(11., 16., 11., 16.))
        .corner_radius(14.)
        .background(tok.surface)
        .border(Border::new().fill(tok.border).width(1.))
        .children(children)
        .into()
}

/// A small non-primary box used to list the suggested output file name.
pub fn output_name_box(
    tok: Tokens,
    rtl: bool,
    label_text: &str,
    name: &str,
    hint: Option<&str>,
) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let text = if name.is_empty() {
        "—".to_owned()
    } else {
        bidi_auto(name)
    };
    let mut box_el = rect()
        .width(Size::fill())
        .vertical()
        .cross_align(cross_start(rtl))
        .spacing(2.)
        .padding(Gaps::new(8., 10., 8., 10.))
        .corner_radius(9.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(12.)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(text)
                .font_size(13.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(if name.is_empty() { tok.muted } else { tok.text })
                .width(Size::fill())
                .text_align(align)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        );
    if let Some(detail) = hint {
        box_el = box_el.child(
            label()
                .line_height(1.4)
                .text(bidi(detail, rtl))
                .font_size(11.5)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align)
                .max_lines(2)
                .text_overflow(TextOverflow::Ellipsis),
        );
    }
    box_el.into()
}

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

pub fn run_button(
    label_text: &str,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    let (bg, hover, fg) = if enabled {
        (tok.accent, tok.accent_strong, tok.accent_contrast)
    } else {
        (tok.border, tok.border, tok.muted)
    };
    Button::new()
        .enabled(enabled)
        .on_press(on_press)
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .width(Size::fill())
                .height(Size::px(44.))
                .padding(Gaps::new(9., 16., 9., 16.))
                .corner_radius(11.),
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
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(16.)
                .font_weight(FontWeight::BOLD),
        )
        .into()
}

pub fn cancel_button(
    label_text: &str,
    tok: Tokens,
    rtl: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    Button::new()
        .on_press(on_press)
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
                .text(bidi(label_text, rtl))
                .font_size(15.)
                .font_weight(FontWeight::SEMI_BOLD),
        )
        .into()
}

/// Secondary outline button (Change / Add images / Remove / Show licenses).
pub fn small_outline_button(
    label_text: &str,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    danger_hover: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    let (fg, border) = if enabled {
        if danger_hover {
            (tok.danger, tok.border)
        } else {
            (tok.text, tok.border_strong)
        }
    } else {
        (tok.muted, tok.border)
    };
    let hover = if danger_hover {
        tok.danger_soft
    } else {
        tok.surface_hover
    };
    Button::new()
        .enabled(enabled)
        .on_press(on_press)
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(32.))
                .padding(Gaps::new(5., 12., 5., 12.))
                .corner_radius(8.),
        )
        .theme_colors(outline_colors(&tok, tok.surface, hover, border, fg))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(13.)
                .font_weight(FontWeight::MEDIUM),
        )
        .into()
}

/// Filled accent button used for the empty-state call to action.
pub fn cta_button(
    label_text: &str,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    let (bg, hover, fg) = if enabled {
        (tok.accent, tok.accent_strong, tok.accent_contrast)
    } else {
        (tok.border, tok.border, tok.muted)
    };
    Button::new()
        .enabled(enabled)
        .on_press(on_press)
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(38.))
                .padding(Gaps::new(8., 16., 8., 16.))
                .corner_radius(9.),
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
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(14.)
                .font_weight(FontWeight::SEMI_BOLD),
        )
        .into()
}

pub fn ghost_button(
    label_text: &str,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    on_press: impl Fn(Event<PressEventData>) + 'static,
) -> Element {
    Button::new()
        .enabled(enabled)
        .on_press(on_press)
        .theme_layout(
            ButtonLayoutThemePartial::new()
                .height(Size::px(32.))
                .padding(Gaps::new(5., 12., 5., 12.))
                .corner_radius(8.),
        )
        .theme_colors(outline_colors(
            &tok,
            Color::TRANSPARENT,
            tok.surface_hover,
            Color::TRANSPARENT,
            if enabled { tok.text } else { tok.muted },
        ))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(label_text, rtl))
                .font_size(13.)
                .font_weight(FontWeight::MEDIUM),
        )
        .into()
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// Clipboard/editing shortcuts that are resolved from the physical key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutShortcut {
    Paste,
    Copy,
    Cut,
    SelectAll,
    Undo,
    Redo,
}

impl LayoutShortcut {
    fn for_code(code: Code) -> Option<Self> {
        match code {
            Code::KeyA => Some(Self::SelectAll),
            Code::KeyC => Some(Self::Copy),
            Code::KeyV => Some(Self::Paste),
            Code::KeyX => Some(Self::Cut),
            Code::KeyY => Some(Self::Redo),
            Code::KeyZ => Some(Self::Undo),
            _ => None,
        }
    }

    /// Lowercase Latin character Freya's `Input` matches for this shortcut.
    fn expected_char(self) -> char {
        match self {
            Self::Paste => 'v',
            Self::Copy => 'c',
            Self::Cut => 'x',
            Self::SelectAll => 'a',
            Self::Undo => 'z',
            Self::Redo => 'y',
        }
    }
}

/// Returns the shortcut when Freya's built-in handling would miss it.
///
/// Freya matches Ctrl shortcuts against the layout-dependent logical
/// character, so on an Arabic layout Ctrl+V arrives as "ر" and gets typed
/// into the field. Physical codes let us detect the shortcut anyway, while
/// Latin layouts (including Dvorak, where the character differs from the
/// physical letter) stay on Freya's own path.
pub fn layout_shortcut_fallback(
    key: &Key,
    code: Code,
    modifiers: Modifiers,
) -> Option<LayoutShortcut> {
    let ctrl = (modifiers.contains(Modifiers::CONTROL) || modifiers.contains(Modifiers::META))
        && !modifiers.contains(Modifiers::ALT);
    if !ctrl {
        return None;
    }
    let shortcut = LayoutShortcut::for_code(code)?;
    let Key::Character(text) = key else {
        return None;
    };
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let expected = shortcut.expected_char();
    if ch == expected {
        return None;
    }
    if ch.is_ascii() && !ch.eq_ignore_ascii_case(&expected) {
        return None;
    }
    Some(shortcut)
}

fn normalize_pasted(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn paste_into(mut state: State<String>) {
    let Ok(clipboard) = Clipboard::get() else {
        return;
    };
    let pasted = normalize_pasted(&clipboard);
    if pasted.is_empty() {
        return;
    }
    let mut next = state.read().clone();
    next.push_str(&pasted);
    state.set(next);
}

/// Wires the layout-independent shortcut fallback into an `Input`.
///
/// When the fallback handles a shortcut it skips Freya's own key handling;
/// every other key follows the same route as the default `Input` handler.
pub fn layout_safe_input(input: Input, state: State<String>, multiline: bool) -> Input {
    input.on_pre_key_down(move |e: Event<KeyboardEventData>| {
        let key = e.key.clone();
        if let Some(shortcut) = layout_shortcut_fallback(&key, e.code, e.modifiers) {
            if shortcut == LayoutShortcut::Paste {
                paste_into(state);
            }
            e.stop_propagation();
            e.prevent_default();
            return false;
        }
        match &key {
            Key::Named(NamedKey::Enter) if !multiline => true,
            Key::Named(NamedKey::Escape) | Key::Named(NamedKey::Shift) => true,
            Key::Named(NamedKey::Tab) => false,
            _ => {
                e.stop_propagation();
                e.prevent_default();
                true
            }
        }
    })
}

pub fn text_input(
    state: State<String>,
    placeholder: &'static str,
    enabled: bool,
    invalid: bool,
    tok: Tokens,
) -> Input {
    let input = Input::new(state)
        .placeholder(placeholder)
        .enabled(enabled)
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
    layout_safe_input(input, state, false)
}

pub fn input_field(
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

// ---------------------------------------------------------------------------
// Shared default output folder
// ---------------------------------------------------------------------------

pub fn pick_folder_dialog(lang: Lang, disabled: bool, mut folder: State<Option<PathBuf>>) {
    if disabled {
        return;
    }
    let picked = rfd::FileDialog::new()
        .set_title(lang.s().dialog_output_folder_title)
        .pick_folder();
    if let Some(dir) = picked {
        folder.set_if_modified(Some(dir));
    }
}

/// Path box with the shared Change / Choose folder button. Every tool screen
/// edits the same default output folder, mirroring the shipped `store`.
pub fn folder_path_box(
    lang: Lang,
    tok: Tokens,
    rtl: bool,
    folder: State<Option<PathBuf>>,
    disabled: bool,
) -> Element {
    let s = lang.s();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let folder_snapshot = folder.read().clone();
    let has_folder = folder_snapshot.is_some();
    let folder_text = folder_snapshot
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| s.output_not_set.to_owned());
    let button_label = if has_folder {
        s.change_folder
    } else {
        s.choose_folder
    };
    let button = Button::new()
        .enabled(!disabled)
        .on_press(move |_| pick_folder_dialog(lang, disabled, folder))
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
            if disabled {
                tok.border
            } else {
                tok.border_strong
            },
            if disabled { tok.muted } else { tok.text },
        ))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(button_label, rtl))
                .font_size(12.5)
                .font_weight(FontWeight::MEDIUM),
        );
    rect()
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
                button.into(),
            ],
            rtl,
        ))
        .into()
}

// ---------------------------------------------------------------------------
// Choice cards and segmented controls
// ---------------------------------------------------------------------------

#[derive(PartialEq)]
pub struct OptionCard<T: Copy + PartialEq + 'static> {
    pub value: T,
    pub selected: bool,
    pub enabled: bool,
    pub title: &'static str,
    pub desc: &'static str,
    pub a11y_label: String,
    pub tok: Tokens,
    pub rtl: bool,
    pub state: State<T>,
}

impl<T: Copy + PartialEq + 'static> Component for OptionCard<T> {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let tok = self.tok;
        let rtl = self.rtl;
        let align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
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
                                .text(bidi(self.title, rtl))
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
        let value = self.value;
        let mut state = self.state;
        let has_desc = !self.desc.is_empty();
        let mut card = rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .height(Size::px(if has_desc { 100. } else { 58. }))
            .vertical()
            .main_align(if has_desc {
                Alignment::Start
            } else {
                Alignment::Center
            })
            .spacing(6.)
            .cross_align(cross_start(rtl))
            .padding(Gaps::new(11., 12., 11., 12.))
            .corner_radius(12.)
            .background(bg)
            .border(Border::new().fill(border_fill).width(border_width))
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::RadioButton)
            .a11y_alt(self.a11y_label.clone())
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
                state.set(value);
            })
            .child(top_row);
        if has_desc {
            // Keep the description one level below the card so Freya does not
            // replace the card's accessible name with it.
            card = card.child(
                rect().width(Size::fill()).child(
                    label()
                        .line_height(1.4)
                        .text(bidi(self.desc, rtl))
                        .font_size(12.)
                        .color(desc_color)
                        .width(Size::fill())
                        .text_align(align)
                        .max_lines(3)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            );
        }
        card
    }
}

#[derive(PartialEq)]
pub struct SegmentButton<T: Copy + PartialEq + 'static> {
    pub value: T,
    pub selected: bool,
    pub enabled: bool,
    pub label: &'static str,
    pub a11y_label: String,
    pub tok: Tokens,
    pub rtl: bool,
    pub state: State<T>,
}

impl<T: Copy + PartialEq + 'static> Component for SegmentButton<T> {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let a11y_id = use_a11y();
        let tok = self.tok;
        let rtl = self.rtl;
        let selected = self.selected;
        let enabled = self.enabled;
        let is_hovered = enabled && *hovered.read();
        let (bg, fg) = if !enabled {
            (Color::TRANSPARENT, tok.muted)
        } else if selected {
            (tok.accent_soft, tok.accent)
        } else if is_hovered {
            (tok.surface_hover, tok.text)
        } else {
            (Color::TRANSPARENT, tok.muted)
        };
        let border = if selected && enabled {
            Border::new().fill(tok.accent).width(1.)
        } else {
            Border::new().fill(Color::TRANSPARENT).width(1.)
        };
        let value = self.value;
        let mut state = self.state;
        rect()
            .width(Size::flex(1.))
            .min_width(Size::px(0.))
            .height(Size::px(36.))
            .center()
            .padding(Gaps::new(4., 8., 4., 8.))
            .corner_radius(8.)
            .background(bg)
            .border(border)
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::RadioButton)
            .a11y_alt(self.a11y_label.clone())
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
                state.set(value);
            })
            // Nest the text one level down so Freya keeps our a11y label
            // (which carries the selected suffix) instead of the bare text.
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .center()
                    .child(
                        label()
                            .line_height(1.4)
                            .text(bidi(self.label, rtl))
                            .font_size(13.)
                            .font_weight(if selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .color(fg)
                            .text_align(TextAlign::Center)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            )
    }
}

/// Horizontal segmented control built from `SegmentButton`s.
pub fn segmented_row<T: Copy + PartialEq + 'static>(
    options: Vec<(T, &'static str, String)>,
    selected: T,
    enabled: bool,
    tok: Tokens,
    rtl: bool,
    state: State<T>,
) -> Element {
    let buttons: Vec<Element> = options
        .into_iter()
        .map(|(value, label, a11y)| {
            SegmentButton {
                value,
                selected: value == selected,
                enabled,
                label,
                a11y_label: a11y,
                tok,
                rtl,
                state,
            }
            .into()
        })
        .collect();
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .spacing(4.)
        .padding(Gaps::new(4., 4., 4., 4.))
        .corner_radius(10.)
        .background(tok.bg)
        .border(Border::new().fill(tok.border).width(1.))
        .children(order(buttons, rtl))
        .into()
}

/// Panel-style radio cards laid out in a horizontal row.
pub fn cards_row<T: Copy + PartialEq + 'static>(cards: Vec<OptionCard<T>>, rtl: bool) -> Element {
    let children: Vec<Element> = cards.into_iter().map(Element::from).collect();
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::flex())
        .spacing(10.)
        .children(order(children, rtl))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Key {
        Key::Character(text.to_string())
    }

    #[test]
    fn shortcut_fallback_catches_non_latin_layouts_by_physical_key() {
        assert_eq!(
            layout_shortcut_fallback(&key("ر"), Code::KeyV, Modifiers::CONTROL),
            Some(LayoutShortcut::Paste)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ش"), Code::KeyA, Modifiers::CONTROL),
            Some(LayoutShortcut::SelectAll)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ؤ"), Code::KeyC, Modifiers::CONTROL),
            Some(LayoutShortcut::Copy)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ء"), Code::KeyX, Modifiers::CONTROL),
            Some(LayoutShortcut::Cut)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ئ"), Code::KeyZ, Modifiers::CONTROL),
            Some(LayoutShortcut::Undo)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("غ"), Code::KeyY, Modifiers::CONTROL),
            Some(LayoutShortcut::Redo)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ر"), Code::KeyV, Modifiers::META),
            Some(LayoutShortcut::Paste)
        );
    }

    #[test]
    fn shortcut_fallback_leaves_latin_layouts_and_other_keys_to_freya() {
        assert_eq!(
            layout_shortcut_fallback(&key("v"), Code::KeyV, Modifiers::CONTROL),
            None
        );
        assert_eq!(
            layout_shortcut_fallback(&key("c"), Code::KeyC, Modifiers::CONTROL),
            None
        );
        assert_eq!(
            layout_shortcut_fallback(&key("a"), Code::KeyA, Modifiers::CONTROL),
            None
        );
        // Dvorak: the physical V key types "k", so Ctrl here is Ctrl+K.
        assert_eq!(
            layout_shortcut_fallback(&key("k"), Code::KeyV, Modifiers::CONTROL),
            None
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ر"), Code::KeyB, Modifiers::CONTROL),
            None
        );
        assert_eq!(
            layout_shortcut_fallback(&key("ر"), Code::KeyV, Modifiers::empty()),
            None
        );
        // AltGr arrives as Ctrl+Alt and must not become a shortcut.
        assert_eq!(
            layout_shortcut_fallback(&key("ر"), Code::KeyV, Modifiers::CONTROL | Modifiers::ALT),
            None
        );
        assert_eq!(
            layout_shortcut_fallback(&Key::Named(NamedKey::Enter), Code::KeyV, Modifiers::CONTROL),
            None
        );
    }

    #[test]
    fn shortcut_fallback_handles_uppercase_and_multi_char_keys() {
        assert_eq!(
            layout_shortcut_fallback(&key("V"), Code::KeyV, Modifiers::CONTROL | Modifiers::SHIFT),
            Some(LayoutShortcut::Paste)
        );
        assert_eq!(
            layout_shortcut_fallback(&key("رر"), Code::KeyV, Modifiers::CONTROL),
            None
        );
    }

    #[test]
    fn pasted_text_normalizes_windows_line_endings_and_bom() {
        assert_eq!(normalize_pasted("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(normalize_pasted("\u{feff}hello"), "hello");
        assert_eq!(normalize_pasted(""), "");
    }
}

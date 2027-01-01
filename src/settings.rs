//! Native Settings screen and its About panel: language, light/dark/system
//! appearance, the shared default output folder, offline note, and bundled
//! third-party license text.

use std::path::PathBuf;
use std::sync::OnceLock;

use freya::prelude::*;

use crate::cross_start;
use crate::i18n::{bidi, bidi_auto, Lang};
use crate::theme::Tokens;
use crate::widgets::{
    folder_path_box, ghost_button, heading, panel_shell, segmented_row, small_outline_button,
    wide_scroll_frame,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeChoice {
    Light,
    Dark,
    System,
}

impl ThemeChoice {
    /// Resolves the theme the same way the UI does: explicit light/dark, or
    /// follow the operating system app theme setting (light fallback).
    pub fn resolve_dark(self) -> bool {
        match self {
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
            ThemeChoice::System => system_prefers_dark(),
        }
    }
}

static SYSTEM_DARK: OnceLock<bool> = OnceLock::new();

fn system_prefers_dark() -> bool {
    *SYSTEM_DARK.get_or_init(|| {
        read_apps_use_light_theme()
            .map(|light| !light)
            .unwrap_or(false)
    })
}

/// Parses the line `AppsUseLightTheme    REG_DWORD    0x1` printed by
/// `reg query`. Kept pure so the Windows lookup can be tested on any host.
#[cfg(any(windows, test))]
pub fn parse_apps_use_light_theme(output: &str) -> Option<bool> {
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("AppsUseLightTheme") {
            continue;
        }
        let _kind = parts.next()?;
        let value = parts.next()?;
        let hex = value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))
            .unwrap_or(value);
        let parsed = u32::from_str_radix(hex, 16).ok()?;
        return Some(parsed != 0);
    }
    None
}

#[cfg(windows)]
fn read_apps_use_light_theme() -> Option<bool> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // CREATE_NO_WINDOW: never flash a console window from the GUI process.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_apps_use_light_theme(&String::from_utf8_lossy(&output.stdout))
}

/// Parses `gsettings get org.gnome.desktop.interface color-scheme` output.
/// Returns `Some(true)` for a light preference and `Some(false)` for dark.
#[cfg(any(target_os = "linux", test))]
pub fn parse_gnome_color_scheme(output: &str) -> Option<bool> {
    let value = output.trim().trim_matches('\'').trim_matches('"');
    match value {
        "prefer-dark" => Some(false),
        "prefer-light" => Some(true),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn read_apps_use_light_theme() -> Option<bool> {
    use std::process::Command;

    // GNOME / freedesktop color-scheme preference. Other desktops may not
    // provide it, so fall back to GTK_THEME and finally the light default.
    if let Ok(output) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        if output.status.success() {
            if let Some(light) = parse_gnome_color_scheme(&String::from_utf8_lossy(&output.stdout))
            {
                return Some(light);
            }
        }
    }
    let gtk_theme = std::env::var("GTK_THEME").ok()?;
    if gtk_theme.to_ascii_lowercase().contains("dark") {
        Some(false)
    } else {
        None
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read_apps_use_light_theme() -> Option<bool> {
    None
}

#[derive(Clone, Copy, PartialEq)]
pub struct SettingsCtx {
    pub lang: State<Lang>,
    pub theme: State<ThemeChoice>,
    pub folder: State<Option<PathBuf>>,
    pub show_licenses: State<bool>,
}

fn settings_panel(
    tok: Tokens,
    rtl: bool,
    title: &'static str,
    desc: &'static str,
    children: Vec<Element>,
) -> Element {
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let mut body: Vec<Element> = vec![label()
        .line_height(1.4)
        .text(bidi(desc, rtl))
        .font_size(13.)
        .color(tok.muted)
        .width(Size::fill())
        .text_align(align)
        .into()];
    body.extend(children);
    panel_shell(tok, rtl, title, None, body)
}

fn clear_folder(mut folder: State<Option<PathBuf>>) {
    folder.set_if_modified(None);
}

fn toggle_licenses(mut show: State<bool>) {
    let next = !*show.peek();
    show.set_if_modified(next);
}

fn info_row(tok: Tokens, rtl: bool, label_text: &str, value: &str) -> Element {
    rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .main_align(Alignment::SpaceBetween)
        .children(crate::order(
            vec![
                label()
                    .line_height(1.4)
                    .text(bidi(label_text, rtl))
                    .font_size(13.5)
                    .color(tok.muted)
                    .into(),
                label()
                    .line_height(1.4)
                    .text(bidi_auto(value))
                    .font_size(13.5)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(tok.text)
                    .into(),
            ],
            rtl,
        ))
        .into()
}

pub fn settings_screen(lang: Lang, tok: Tokens, ctx: SettingsCtx, any_running: bool) -> Element {
    let rtl = lang.is_rtl();
    let sp = lang.settings();
    let align = if rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let theme = *ctx.theme.read();
    let folder_snapshot = ctx.folder.read().clone();
    let show_licenses = *ctx.show_licenses.read();

    let heading = heading(lang, tok, sp.title, sp.desc, sp.info_note);

    // ----- Language -------------------------------------------------------
    let language_options = [
        (Lang::Ar, sp.language_arabic),
        (Lang::En, sp.language_english),
    ]
    .into_iter()
    .map(|(value, text)| (value, text, lang.option_a11y(text, None, lang == value)))
    .collect();
    let language_panel = settings_panel(
        tok,
        rtl,
        sp.language_title,
        sp.language_desc,
        vec![rect()
            .width(Size::px(440.))
            .child(segmented_row(
                language_options,
                lang,
                true,
                tok,
                rtl,
                ctx.lang,
            ))
            .into()],
    );

    // ----- Appearance -----------------------------------------------------
    let theme_options = [
        (ThemeChoice::Light, sp.theme_light),
        (ThemeChoice::Dark, sp.theme_dark),
        (ThemeChoice::System, sp.theme_system),
    ]
    .into_iter()
    .map(|(value, text)| (value, text, lang.option_a11y(text, None, theme == value)))
    .collect();
    let theme_panel = settings_panel(
        tok,
        rtl,
        sp.theme_title,
        sp.theme_desc,
        vec![rect()
            .width(Size::px(440.))
            .child(segmented_row(
                theme_options,
                theme,
                true,
                tok,
                rtl,
                ctx.theme,
            ))
            .into()],
    );

    // ----- Default output folder -----------------------------------------
    let mut folder_children: Vec<Element> =
        vec![folder_path_box(lang, tok, rtl, ctx.folder, any_running)];
    if folder_snapshot.is_some() {
        let can_clear = !any_running;
        let folder = ctx.folder;
        folder_children.push(
            rect()
                .horizontal()
                .children(crate::order(
                    vec![ghost_button(
                        sp.folder_clear,
                        can_clear,
                        tok,
                        rtl,
                        move |_| clear_folder(folder),
                    )],
                    rtl,
                ))
                .into(),
        );
    }
    let folder_panel = settings_panel(tok, rtl, sp.folder_title, sp.folder_desc, folder_children);

    // ----- About ----------------------------------------------------------
    let mut about_children: Vec<Element> = vec![
        info_row(tok, rtl, sp.version_label, sp.app_version()),
        info_row(tok, rtl, sp.identifier_label, sp.app_identifier()),
        info_row(tok, rtl, sp.copyright_label, sp.app_copyright()),
        crate::divider(tok),
        rect()
            .width(Size::fill())
            .vertical()
            .spacing(4.)
            .cross_align(cross_start(rtl))
            .padding(Gaps::new(10., 12., 10., 12.))
            .corner_radius(10.)
            .background(tok.success_soft)
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(sp.offline_title, rtl))
                    .font_size(14.)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(tok.success)
                    .width(Size::fill())
                    .text_align(align),
            )
            .child(
                label()
                    .line_height(1.4)
                    .text(bidi(sp.offline_desc, rtl))
                    .font_size(12.5)
                    .color(tok.text)
                    .width(Size::fill())
                    .text_align(align),
            )
            .into(),
    ];
    let mut licenses_block = rect()
        .width(Size::fill())
        .vertical()
        .spacing(5.)
        .cross_align(cross_start(rtl))
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.licenses_title, rtl))
                .font_size(14.)
                .font_weight(FontWeight::SEMI_BOLD)
                .color(tok.text)
                .width(Size::fill())
                .text_align(align),
        )
        .child(
            label()
                .line_height(1.4)
                .text(bidi(sp.licenses_desc, rtl))
                .font_size(12.5)
                .color(tok.muted)
                .width(Size::fill())
                .text_align(align),
        );
    let show_state = ctx.show_licenses;
    let toggle_label = if show_licenses {
        sp.licenses_hide
    } else {
        sp.licenses_button
    };
    licenses_block = licenses_block.child(rect().horizontal().children(crate::order(
        vec![small_outline_button(
            toggle_label,
            true,
            tok,
            rtl,
            false,
            move |_| toggle_licenses(show_state),
        )],
        rtl,
    )));
    if show_licenses {
        licenses_block = licenses_block.child(
            rect()
                .width(Size::fill())
                .padding(Gaps::new(10., 12., 10., 12.))
                .corner_radius(9.)
                .background(tok.bg)
                .border(Border::new().fill(tok.border).width(1.))
                .child(
                    label()
                        .line_height(1.55)
                        .text(bidi_auto(sp.licenses_text))
                        .font_size(12.)
                        .color(tok.text)
                        .width(Size::fill()),
                ),
        );
    }
    about_children.push(licenses_block.into());
    let about_panel = settings_panel(tok, rtl, sp.about_title, "", about_children);

    wide_scroll_frame(
        rtl,
        vec![
            heading,
            language_panel,
            theme_panel,
            folder_panel,
            about_panel,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_theme_choices_do_not_depend_on_the_system() {
        assert!(!ThemeChoice::Light.resolve_dark());
        assert!(ThemeChoice::Dark.resolve_dark());
    }

    #[test]
    fn registry_output_parser_reads_light_and_dark_values() {
        let light = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\r\n    AppsUseLightTheme    REG_DWORD    0x1\r\n\r\n";
        assert_eq!(parse_apps_use_light_theme(light), Some(true));
        let dark = "    AppsUseLightTheme    REG_DWORD    0x0\r\n";
        assert_eq!(parse_apps_use_light_theme(dark), Some(false));
        assert_eq!(parse_apps_use_light_theme(""), None);
        assert_eq!(
            parse_apps_use_light_theme("    AppsUseLightTheme    REG_DWORD    nope"),
            None
        );
    }

    #[test]
    fn gnome_color_scheme_parser_reads_light_and_dark_values() {
        assert_eq!(parse_gnome_color_scheme("'prefer-dark'\n"), Some(false));
        assert_eq!(parse_gnome_color_scheme("'prefer-light'\n"), Some(true));
        assert_eq!(parse_gnome_color_scheme("'default'\n"), None);
        assert_eq!(parse_gnome_color_scheme("garbage"), None);
    }

    #[test]
    fn settings_and_about_strings_are_localized() {
        assert_eq!(Lang::Ar.settings().nav, "الإعدادات");
        assert_eq!(Lang::En.settings().nav, "Settings");
        assert_eq!(Lang::En.settings().app_version(), env!("CARGO_PKG_VERSION"));
        assert!(Lang::Ar.settings().offline_desc.contains("الشبكة"));
        assert!(Lang::En.settings().licenses_text.contains("MIT"));
        assert!(Lang::Ar.settings().licenses_text.contains("Freya"));
        assert!(Lang::En.settings().licenses_text.contains("pdf-preview"));
        assert!(Lang::En.settings().licenses_text.contains("PDFium"));
        assert!(Lang::En.settings().licenses_text.contains("BSD-3-Clause"));
        assert!(Lang::Ar.settings().licenses_text.contains("BSD-3-Clause"));
        assert!(Lang::En.settings().licenses_text.contains("libpdfium.so"));
        assert!(Lang::Ar.settings().licenses_text.contains("libpdfium.so"));
        assert!(Lang::Ar.settings().licenses_desc.contains("pdf-preview"));
        assert!(Lang::Ar.settings().licenses_desc.contains("Cairo"));
        assert!(Lang::Ar.settings().licenses_desc.contains("Noto Sans Math"));
        assert!(Lang::En.settings().licenses_desc.contains("pdf-preview"));
        assert!(Lang::Ar.settings().app_copyright().contains("2026"));
        assert!(Lang::En
            .settings()
            .app_copyright()
            .contains("Ahmed Dourari"));
        assert!(Lang::En
            .settings()
            .info_note
            .contains("saved on this device"));
        assert!(Lang::Ar.settings().info_note.contains("تُحفظ التفضيلات"));
        assert_eq!(Lang::En.settings().app_identifier(), "pdf-toolkit-native");
        assert_ne!(
            Lang::Ar.settings().licenses_button,
            Lang::En.settings().licenses_button
        );
        assert!(Lang::Ar.settings().copyright_label.contains("حقوق"));
    }
}

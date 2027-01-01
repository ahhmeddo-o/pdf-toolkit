//! Design tokens and theme colors for the native app.

use freya::prelude::*;

const fn rgb(hex: u32) -> Color {
    Color::from_rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tokens {
    pub bg: Color,
    pub surface: Color,
    pub surface_hover: Color,
    pub text: Color,
    pub muted: Color,
    pub border: Color,
    pub border_strong: Color,
    pub accent: Color,
    pub accent_strong: Color,
    pub accent_soft: Color,
    pub accent_contrast: Color,
    pub focus_ring: Color,
    pub success: Color,
    pub success_soft: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub warning: Color,
    pub warning_soft: Color,
}

pub const fn tokens(dark: bool) -> Tokens {
    if dark {
        Tokens {
            bg: rgb(0x0d1317),
            surface: rgb(0x141c22),
            surface_hover: rgb(0x1a252d),
            text: rgb(0xe9eff4),
            muted: rgb(0x96a7b4),
            border: rgb(0x25323c),
            border_strong: rgb(0x35454f),
            accent: rgb(0x2fb9a9),
            accent_strong: rgb(0x47cebe),
            accent_soft: rgb(0x11322f),
            accent_contrast: rgb(0x04201d),
            focus_ring: rgb(0x5ad6c6),
            success: rgb(0x57c98f),
            success_soft: rgb(0x123021),
            danger: rgb(0xff8f85),
            danger_soft: rgb(0x3a1d1b),
            warning: rgb(0xf0b45c),
            warning_soft: rgb(0x372a13),
        }
    } else {
        Tokens {
            bg: rgb(0xf2f5f7),
            surface: rgb(0xffffff),
            surface_hover: rgb(0xf7f9fa),
            text: rgb(0x15212b),
            muted: rgb(0x566774),
            border: rgb(0xdbe3e9),
            border_strong: rgb(0xc1ced7),
            accent: rgb(0x0f766e),
            accent_strong: rgb(0x0b5d57),
            accent_soft: rgb(0xe0f1ef),
            accent_contrast: rgb(0xffffff),
            focus_ring: rgb(0x0f766e),
            success: rgb(0x17724a),
            success_soft: rgb(0xe2f3e9),
            danger: rgb(0xb42318),
            danger_soft: rgb(0xfdecea),
            warning: rgb(0x94580a),
            warning_soft: rgb(0xfbf0dc),
        }
    }
}

/// Starts from Freya's built-in light/dark theme (so all component themes are
/// registered) and replaces every colour-sheet entry with our tokens.
/// Built-in Button / scrollbar themes resolve against this sheet.
pub fn freya_theme(tok: &Tokens, dark: bool) -> Theme {
    let mut theme = if dark { dark_theme() } else { light_theme() };
    let c = &mut theme.colors;
    c.primary = tok.accent;
    c.secondary = tok.focus_ring;
    c.tertiary = tok.accent_strong;
    c.success = tok.success;
    c.warning = tok.warning;
    c.error = tok.danger;
    c.info = tok.accent;
    c.background = tok.bg;
    c.surface_primary = tok.border_strong;
    c.surface_secondary = tok.surface_hover;
    c.surface_tertiary = tok.surface;
    c.surface_inverse = tok.muted;
    c.surface_inverse_secondary = tok.text;
    c.surface_inverse_tertiary = tok.text;
    c.border = tok.border;
    c.border_focus = tok.accent;
    c.border_disabled = tok.border;
    c.text_primary = tok.text;
    c.text_secondary = tok.muted;
    c.text_placeholder = tok.muted;
    c.text_inverse = tok.accent_contrast;
    c.text_highlight = tok.accent;
    c.focus = tok.accent_soft;
    c.active = tok.border;
    c.disabled = tok.bg;
    theme
}

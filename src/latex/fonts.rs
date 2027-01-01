//! Bundled font access: glyph lookup, metrics, and math-alphabet mapping.

use std::fmt;

use ttf_parser::{Face, GlyphId, Rect};

use super::ast::MathAlphabet;
use super::{LatexError, LatexErrorCode, CAIRO_BYTES, MATH_FONT_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FontKind {
    Text,
    Math,
}

impl FontKind {
    pub(crate) const fn resource_name(self) -> &'static str {
        match self {
            Self::Text => "F1",
            Self::Math => "F2",
        }
    }
}

/// Glyph bounding box in PDF points relative to the glyph origin on the baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GlyphBounds {
    pub x_min: f32,
    pub y_min: f32,
    pub x_max: f32,
    pub y_max: f32,
}

pub(crate) struct Font {
    kind: FontKind,
    name: &'static str,
    bytes: &'static [u8],
    face: Face<'static>,
    units_per_em: f32,
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Font")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("units_per_em", &self.units_per_em)
            .finish()
    }
}

impl Font {
    fn parse(kind: FontKind, name: &'static str, bytes: &'static [u8]) -> Result<Self, LatexError> {
        let face = Face::parse(bytes, 0).map_err(|error| {
            LatexError::plain(
                LatexErrorCode::Font,
                format!("bundled font {name} could not be parsed: {error:?}"),
            )
        })?;
        let units_per_em = f32::from(face.units_per_em());
        if !(units_per_em.is_finite() && units_per_em > 0.0) {
            return Err(LatexError::plain(
                LatexErrorCode::Font,
                format!("bundled font {name} has invalid units-per-em"),
            ));
        }
        Ok(Self {
            kind,
            name,
            bytes,
            face,
            units_per_em,
        })
    }

    pub(crate) const fn kind(&self) -> FontKind {
        self.kind
    }

    pub(crate) const fn ps_name(&self) -> &'static str {
        self.name
    }

    pub(crate) const fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

    pub(crate) fn glyph_count(&self) -> usize {
        usize::from(self.face.number_of_glyphs())
    }

    pub(crate) fn glyph_index(&self, ch: char) -> Option<u16> {
        self.face.glyph_index(ch).map(|id| id.0)
    }

    fn advance_units(&self, gid: u16) -> Option<u16> {
        self.face.glyph_hor_advance(GlyphId(gid))
    }

    /// Advance width in PDF points at `size`.
    pub(crate) fn advance(&self, gid: u16, size: f32) -> f32 {
        let Some(units) = self.advance_units(gid) else {
            return 0.0;
        };
        f32::from(units) * size / self.units_per_em
    }

    /// Advance width in 1/1000 text-space units, for the PDF `/W` array.
    pub(crate) fn width_1000(&self, gid: u16) -> i64 {
        let Some(units) = self.advance_units(gid) else {
            return 0;
        };
        (f32::from(units) * 1000.0 / self.units_per_em).round() as i64
    }

    fn scaled_bounds(&self, rect: Rect, size: f32) -> GlyphBounds {
        let scale = size / self.units_per_em;
        GlyphBounds {
            x_min: f32::from(rect.x_min) * scale,
            y_min: f32::from(rect.y_min) * scale,
            x_max: f32::from(rect.x_max) * scale,
            y_max: f32::from(rect.y_max) * scale,
        }
    }

    /// Tight glyph bounds in PDF points; `None` for blank glyphs such as space.
    pub(crate) fn glyph_bounds(&self, gid: u16, size: f32) -> Option<GlyphBounds> {
        self.face
            .glyph_bounding_box(GlyphId(gid))
            .map(|rect| self.scaled_bounds(rect, size))
    }

    pub(crate) fn ascent(&self, size: f32) -> f32 {
        f32::from(self.face.ascender()) * size / self.units_per_em
    }

    pub(crate) fn descent(&self, size: f32) -> f32 {
        f32::from(self.face.descender()) * size / self.units_per_em
    }

    /// Font bounding box scaled to 1000 units for the PDF descriptor.
    pub(crate) fn bbox_1000(&self) -> (i64, i64, i64, i64) {
        let rect = self.face.global_bounding_box();
        let scale = 1000.0 / self.units_per_em;
        (
            (f32::from(rect.x_min) * scale).round() as i64,
            (f32::from(rect.y_min) * scale).round() as i64,
            (f32::from(rect.x_max) * scale).round() as i64,
            (f32::from(rect.y_max) * scale).round() as i64,
        )
    }

    pub(crate) fn ascent_1000(&self) -> i64 {
        (f32::from(self.face.ascender()) * 1000.0 / self.units_per_em).round() as i64
    }

    pub(crate) fn descent_1000(&self) -> i64 {
        (f32::from(self.face.descender()) * 1000.0 / self.units_per_em).round() as i64
    }
}

pub(crate) struct Fonts {
    pub text: Font,
    pub math: Font,
}

impl Fonts {
    pub(crate) fn load() -> Result<Self, LatexError> {
        Ok(Self {
            text: Font::parse(FontKind::Text, "Cairo", CAIRO_BYTES)?,
            math: Font::parse(FontKind::Math, "NotoSansMath-Regular", MATH_FONT_BYTES)?,
        })
    }

    pub(crate) fn font(&self, kind: FontKind) -> &Font {
        match kind {
            FontKind::Text => &self.text,
            FontKind::Math => &self.math,
        }
    }

    pub(crate) fn text_glyph(&self, ch: char) -> Option<u16> {
        self.text.glyph_index(ch)
    }

    pub(crate) fn math_glyph(&self, ch: char) -> Option<u16> {
        self.math.glyph_index(ch)
    }
}

/// Maps an ASCII letter or digit to its Unicode mathematical alphabet glyph.
/// Other characters are returned unchanged.
pub(crate) fn alphabet_char(ch: char, alphabet: MathAlphabet) -> char {
    if ch.is_ascii_digit() {
        let digit = ch as u32 - '0' as u32;
        let base = match alphabet {
            MathAlphabet::Bold => Some(0x1D7CE),
            MathAlphabet::DoubleStruck => Some(0x1D7D8),
            MathAlphabet::Sans => Some(0x1D7E2),
            MathAlphabet::Mono => Some(0x1D7F6),
            MathAlphabet::Italic | MathAlphabet::Upright | MathAlphabet::Script => None,
        };
        return base
            .and_then(|base| char::from_u32(base + digit))
            .unwrap_or(ch);
    }
    if !ch.is_ascii_alphabetic() {
        return ch;
    }
    let upper = ch.is_ascii_uppercase();
    let index = ch as u32 - if upper { 'A' as u32 } else { 'a' as u32 };
    let mapped = match alphabet {
        MathAlphabet::Upright => None,
        MathAlphabet::Italic => {
            if upper {
                char::from_u32(0x1D434 + index)
            } else if ch == 'h' {
                // U+1D455 is unassigned; italic small h is U+210E.
                Some('\u{210E}')
            } else {
                char::from_u32(0x1D44E + index)
            }
        }
        MathAlphabet::Bold => {
            let base = if upper { 0x1D400 } else { 0x1D41A };
            char::from_u32(base + index)
        }
        MathAlphabet::DoubleStruck => {
            if upper {
                let exceptional = match ch {
                    'C' => Some('\u{2102}'),
                    'H' => Some('\u{210D}'),
                    'N' => Some('\u{2115}'),
                    'P' => Some('\u{2119}'),
                    'Q' => Some('\u{211A}'),
                    'R' => Some('\u{211D}'),
                    'Z' => Some('\u{2124}'),
                    _ => None,
                };
                exceptional.or_else(|| char::from_u32(0x1D538 + index))
            } else {
                char::from_u32(0x1D552 + index)
            }
        }
        MathAlphabet::Script => {
            if upper {
                let exceptional = match ch {
                    'B' => Some('\u{212C}'),
                    'E' => Some('\u{2130}'),
                    'F' => Some('\u{2131}'),
                    'H' => Some('\u{210B}'),
                    'I' => Some('\u{2110}'),
                    'L' => Some('\u{2112}'),
                    'M' => Some('\u{2133}'),
                    'R' => Some('\u{211B}'),
                    _ => None,
                };
                exceptional.or_else(|| char::from_u32(0x1D49C + index))
            } else {
                let exceptional = match ch {
                    'e' => Some('\u{212F}'),
                    'g' => Some('\u{210A}'),
                    'o' => Some('\u{2134}'),
                    _ => None,
                };
                exceptional.or_else(|| char::from_u32(0x1D4B6 + index))
            }
        }
        MathAlphabet::Sans => {
            let base = if upper { 0x1D5A0 } else { 0x1D5BA };
            char::from_u32(base + index)
        }
        MathAlphabet::Mono => {
            let base = if upper { 0x1D670 } else { 0x1D68A };
            char::from_u32(base + index)
        }
    };
    mapped.unwrap_or(ch)
}

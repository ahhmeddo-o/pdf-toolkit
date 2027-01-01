//! Bidirectional text and Arabic shaping for the LaTeX engine.
//!
//! Joining is resolved directly to Unicode Arabic Presentation Forms (Cairo
//! exposes those glyphs), so no system shaping stack is needed. Mixed text is
//! ordered with `unicode-bidi` (UAX #9) while every glyph keeps its logical
//! Unicode value for PDF text extraction.

use unicode_bidi::{BidiInfo, Level};
use unicode_normalization::UnicodeNormalization;

use super::ast::TextStyle;
use super::fonts::Fonts;
use super::{LatexError, LatexErrorCode};

/// A visible text character with the style and bidi level resolved for it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StyledChar {
    pub ch: char,
    pub style: TextStyle,
    pub level: u8,
}

/// One positioned glyph relative to its word/box left edge.
#[derive(Debug, Clone)]
pub(crate) struct GlyphSpec {
    pub glyph: u16,
    pub ch: char,
    pub x: f32,
    pub style: TextStyle,
}

/// A shaped text box: total advance and glyphs in logical emission order.
#[derive(Debug, Clone, Default)]
pub(crate) struct WordLayout {
    pub width: f32,
    pub glyphs: Vec<GlyphSpec>,
}

/// Bidi levels for one paragraph string, indexed by UTF-8 byte offset.
#[derive(Debug, Clone)]
pub(crate) struct ParagraphLevels {
    levels: Vec<u8>,
    rtl: bool,
}

impl ParagraphLevels {
    pub(crate) fn level(&self, byte: usize) -> u8 {
        self.levels.get(byte).copied().unwrap_or(0)
    }

    pub(crate) const fn rtl(&self) -> bool {
        self.rtl
    }
}

/// Computes bidi levels for one paragraph with automatic base direction.
pub(crate) fn analyze(text: &str) -> ParagraphLevels {
    analyze_with_base(text, None)
}

/// Computes bidi levels, optionally forcing the paragraph base direction.
pub(crate) fn analyze_with_base(text: &str, base_rtl: Option<bool>) -> ParagraphLevels {
    let base = base_rtl.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
    let info = BidiInfo::new(text, base);
    let levels = info.levels.iter().map(|level| level.number()).collect();
    let rtl = info
        .paragraphs
        .first()
        .map(|para| para.level.number() % 2 == 1)
        .unwrap_or_else(|| base_rtl.unwrap_or(false));
    ParagraphLevels { levels, rtl }
}

/// True for invisible directional controls and marks handled by UAX #9.
pub(crate) fn is_bidi_format(ch: char) -> bool {
    matches!(
        ch as u32,
        0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
    )
}

/// True for the Arabic script blocks (including presentation forms).
pub(crate) fn is_arabic_block(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x0870..=0x089F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF
    )
}

/// Scripts that still need shaping/RTL work that the engine does not provide.
pub(crate) fn is_unsupported_rtl(ch: char) -> bool {
    if is_bidi_format(ch) {
        return false;
    }
    let cp = ch as u32;
    if (0x0590..=0x08FF).contains(&cp) {
        return !is_arabic_block(ch);
    }
    matches!(cp, 0xFB1D..=0xFB4F | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Expands Arabic presentation forms to their base characters; other
/// characters are kept unchanged.
fn normalized_chars(ch: char) -> Vec<char> {
    let cp = ch as u32;
    if matches!(cp, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF) {
        let mut out: Vec<char> = ch.nfkc().collect();
        if out.is_empty() {
            out.push(ch);
        }
        out
    } else {
        vec![ch]
    }
}

/// Validates a character for text mode; returns a human-readable reason.
pub(crate) fn validate_text_char(fonts: &Fonts, ch: char) -> Result<(), String> {
    if is_unsupported_rtl(ch) {
        return Err(format!(
            "right-to-left script U+{:04X} is not supported; Arabic is the only supported RTL script",
            ch as u32
        ));
    }
    if is_bidi_format(ch) {
        return Ok(());
    }
    if ch.is_control() {
        return Err(format!(
            "control character U+{:04X} is not allowed in text",
            ch as u32
        ));
    }
    for base in normalized_chars(ch) {
        if base == ' ' || is_bidi_format(base) {
            continue;
        }
        if base.is_control() {
            return Err(format!(
                "control character U+{:04X} is not allowed in text",
                base as u32
            ));
        }
        if fonts.text_glyph(base).is_none() {
            return Err(format!(
                "the text font has no glyph for U+{:04X}",
                base as u32
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// Non-joining (hamza, extended letters, digits, punctuation).
    Non,
    /// Joins only to the previous letter.
    Right,
    /// Joins to both sides.
    Dual,
}

/// Joining class and contextual forms of a standard Arabic letter.
#[derive(Debug, Clone, Copy)]
struct ArabicForm {
    base: char,
    join: Join,
    fin: char,
    ini: char,
    med: char,
}

const fn af(base: char, join: Join, fin: char, ini: char, med: char) -> ArabicForm {
    ArabicForm {
        base,
        join,
        fin,
        ini,
        med,
    }
}

// Isolated forms use the base glyph (Cairo maps those directly); the final,
// initial, and medial glyphs come from Arabic Presentation Forms-B.
static ARABIC_FORMS: &[ArabicForm] = &[
    af('\u{0622}', Join::Right, '\u{FE82}', '\u{0622}', '\u{0622}'),
    af('\u{0623}', Join::Right, '\u{FE84}', '\u{0623}', '\u{0623}'),
    af('\u{0624}', Join::Right, '\u{FE86}', '\u{0624}', '\u{0624}'),
    af('\u{0625}', Join::Right, '\u{FE88}', '\u{0625}', '\u{0625}'),
    af('\u{0626}', Join::Dual, '\u{FE8A}', '\u{FE8B}', '\u{FE8C}'),
    af('\u{0627}', Join::Right, '\u{FE8E}', '\u{0627}', '\u{0627}'),
    af('\u{0628}', Join::Dual, '\u{FE90}', '\u{FE91}', '\u{FE92}'),
    af('\u{0629}', Join::Right, '\u{FE94}', '\u{0629}', '\u{0629}'),
    af('\u{062A}', Join::Dual, '\u{FE96}', '\u{FE97}', '\u{FE98}'),
    af('\u{062B}', Join::Dual, '\u{FE9A}', '\u{FE9B}', '\u{FE9C}'),
    af('\u{062C}', Join::Dual, '\u{FE9E}', '\u{FE9F}', '\u{FEA0}'),
    af('\u{062D}', Join::Dual, '\u{FEA2}', '\u{FEA3}', '\u{FEA4}'),
    af('\u{062E}', Join::Dual, '\u{FEA6}', '\u{FEA7}', '\u{FEA8}'),
    af('\u{062F}', Join::Right, '\u{FEAA}', '\u{062F}', '\u{062F}'),
    af('\u{0630}', Join::Right, '\u{FEAC}', '\u{0630}', '\u{0630}'),
    af('\u{0631}', Join::Right, '\u{FEAE}', '\u{0631}', '\u{0631}'),
    af('\u{0632}', Join::Right, '\u{FEB0}', '\u{0632}', '\u{0632}'),
    af('\u{0633}', Join::Dual, '\u{FEB2}', '\u{FEB3}', '\u{FEB4}'),
    af('\u{0634}', Join::Dual, '\u{FEB6}', '\u{FEB7}', '\u{FEB8}'),
    af('\u{0635}', Join::Dual, '\u{FEBA}', '\u{FEBB}', '\u{FEBC}'),
    af('\u{0636}', Join::Dual, '\u{FEBE}', '\u{FEBF}', '\u{FEC0}'),
    af('\u{0637}', Join::Dual, '\u{FEC2}', '\u{FEC3}', '\u{FEC4}'),
    af('\u{0638}', Join::Dual, '\u{FEC6}', '\u{FEC7}', '\u{FEC8}'),
    af('\u{0639}', Join::Dual, '\u{FECA}', '\u{FECB}', '\u{FECC}'),
    af('\u{063A}', Join::Dual, '\u{FECE}', '\u{FECF}', '\u{FED0}'),
    af('\u{0640}', Join::Dual, '\u{0640}', '\u{0640}', '\u{0640}'),
    af('\u{0641}', Join::Dual, '\u{FED2}', '\u{FED3}', '\u{FED4}'),
    af('\u{0642}', Join::Dual, '\u{FED6}', '\u{FED7}', '\u{FED8}'),
    af('\u{0643}', Join::Dual, '\u{FEDA}', '\u{FEDB}', '\u{FEDC}'),
    af('\u{0644}', Join::Dual, '\u{FEDE}', '\u{FEDF}', '\u{FEE0}'),
    af('\u{0645}', Join::Dual, '\u{FEE2}', '\u{FEE3}', '\u{FEE4}'),
    af('\u{0646}', Join::Dual, '\u{FEE6}', '\u{FEE7}', '\u{FEE8}'),
    af('\u{0647}', Join::Dual, '\u{FEEA}', '\u{FEEB}', '\u{FEEC}'),
    af('\u{0648}', Join::Right, '\u{FEEE}', '\u{0648}', '\u{0648}'),
    af('\u{0649}', Join::Right, '\u{FEF0}', '\u{0649}', '\u{0649}'),
    af('\u{064A}', Join::Dual, '\u{FEF2}', '\u{FEF3}', '\u{FEF4}'),
];

fn arabic_form(ch: char) -> Option<&'static ArabicForm> {
    ARABIC_FORMS.iter().find(|form| form.base == ch)
}

/// Combining marks stay attached to their base letter and are transparent for
/// joining.
fn is_transparent_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
    )
}

fn prev_is_dual(chars: &[char], index: usize) -> bool {
    let mut k = index;
    while k > 0 {
        k -= 1;
        if is_transparent_char(chars[k]) {
            continue;
        }
        return arabic_form(chars[k]).is_some_and(|form| form.join == Join::Dual);
    }
    false
}

fn next_connects(chars: &[char], index: usize) -> bool {
    let mut k = index + 1;
    while k < chars.len() {
        if is_transparent_char(chars[k]) {
            k += 1;
            continue;
        }
        return arabic_form(chars[k])
            .is_some_and(|form| matches!(form.join, Join::Dual | Join::Right));
    }
    false
}

fn font_glyph(fonts: &Fonts, ch: char) -> Result<u16, LatexError> {
    fonts.text_glyph(ch).ok_or_else(|| {
        LatexError::plain(
            LatexErrorCode::UnsupportedCharacter,
            format!("the text font has no glyph for U+{:04X}", ch as u32),
        )
    })
}

#[derive(Debug, Clone)]
struct ShapedGlyph {
    glyph: u16,
    ch: char,
    style: TextStyle,
    mark: bool,
}

/// Shapes one bidi-level run (logical order in, logical order out).
fn shape_run(cells: &[StyledChar], fonts: &Fonts) -> Result<Vec<ShapedGlyph>, LatexError> {
    let mut flat: Vec<StyledChar> = Vec::with_capacity(cells.len());
    for cell in cells {
        for ch in normalized_chars(cell.ch) {
            if is_bidi_format(ch) || ch == ' ' || ch == '\t' {
                continue;
            }
            flat.push(StyledChar {
                ch,
                style: cell.style,
                level: cell.level,
            });
        }
    }
    let chars: Vec<char> = flat.iter().map(|cell| cell.ch).collect();
    let mut out = Vec::with_capacity(flat.len());
    let mut i = 0;
    while i < flat.len() {
        let cell = flat[i];
        let ch = cell.ch;
        if is_transparent_char(ch) {
            out.push(ShapedGlyph {
                glyph: font_glyph(fonts, ch)?,
                ch,
                style: cell.style,
                mark: true,
            });
            i += 1;
            continue;
        }
        if ch == '\u{0644}' {
            // Lam followed by an alef variant becomes one ligature glyph;
            // marks between them (unusual) stay attached to the ligature.
            let mut j = i + 1;
            while j < flat.len() && is_transparent_char(flat[j].ch) {
                j += 1;
            }
            if j < flat.len() {
                let joined = prev_is_dual(&chars, i);
                let ligature = match flat[j].ch {
                    '\u{0622}' => Some(if joined { '\u{FEF6}' } else { '\u{FEF5}' }),
                    '\u{0623}' => Some(if joined { '\u{FEF8}' } else { '\u{FEF7}' }),
                    '\u{0625}' => Some(if joined { '\u{FEFA}' } else { '\u{FEF9}' }),
                    '\u{0627}' => Some(if joined { '\u{FEFC}' } else { '\u{FEFB}' }),
                    _ => None,
                };
                if let Some(form) = ligature {
                    out.push(ShapedGlyph {
                        glyph: font_glyph(fonts, form)?,
                        ch: form,
                        style: cell.style,
                        mark: false,
                    });
                    for mark in &flat[(i + 1)..j] {
                        out.push(ShapedGlyph {
                            glyph: font_glyph(fonts, mark.ch)?,
                            ch: mark.ch,
                            style: mark.style,
                            mark: true,
                        });
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        if let Some(form) = arabic_form(ch) {
            let joins_prev = prev_is_dual(&chars, i);
            let chosen = match form.join {
                Join::Non => ch,
                Join::Right => {
                    if joins_prev {
                        form.fin
                    } else {
                        ch
                    }
                }
                Join::Dual => {
                    let joins_next = next_connects(&chars, i);
                    match (joins_prev, joins_next) {
                        (true, true) => form.med,
                        (true, false) => form.fin,
                        (false, true) => form.ini,
                        (false, false) => ch,
                    }
                }
            };
            out.push(ShapedGlyph {
                glyph: font_glyph(fonts, chosen)?,
                ch,
                style: cell.style,
                mark: false,
            });
        } else {
            out.push(ShapedGlyph {
                glyph: font_glyph(fonts, ch)?,
                ch,
                style: cell.style,
                mark: false,
            });
        }
        i += 1;
    }
    Ok(out)
}

struct LaidRun {
    width: f32,
    /// (glyph, x offset from the run's left edge) in logical order.
    glyphs: Vec<(ShapedGlyph, f32)>,
}

fn mark_x(fonts: &Fonts, gid: u16, size: f32, center: f32) -> f32 {
    match fonts.text.glyph_bounds(gid, size) {
        Some(bounds) => center - (bounds.x_min + bounds.x_max) / 2.0,
        None => center,
    }
}

fn lay_run(shape: Vec<ShapedGlyph>, rtl: bool, fonts: &Fonts, size: f32) -> LaidRun {
    let font = &fonts.text;
    let advances: Vec<f32> = shape
        .iter()
        .map(|glyph| {
            if glyph.mark {
                0.0
            } else {
                font.advance(glyph.glyph, size)
            }
        })
        .collect();
    let width: f32 = advances.iter().sum();
    let mut glyphs = Vec::with_capacity(shape.len());
    let mut prev_center = 0.0_f32;
    if rtl {
        let mut right = width;
        for (glyph, advance) in shape.into_iter().zip(advances) {
            if glyph.mark {
                let x = mark_x(fonts, glyph.glyph, size, prev_center);
                glyphs.push((glyph, x));
            } else {
                right -= advance;
                prev_center = right + advance / 2.0;
                glyphs.push((glyph, right));
            }
        }
    } else {
        let mut cursor = 0.0_f32;
        for (glyph, advance) in shape.into_iter().zip(advances) {
            if glyph.mark {
                let x = mark_x(fonts, glyph.glyph, size, prev_center);
                glyphs.push((glyph, x));
            } else {
                prev_center = cursor + advance / 2.0;
                glyphs.push((glyph, cursor));
                cursor += advance;
            }
        }
    }
    LaidRun { width, glyphs }
}

/// Shapes and positions one whitespace-free word. `cells` are in logical
/// order with per-character bidi levels; the returned glyphs are emitted in
/// logical order but carry token-relative visual `x` positions.
pub(crate) fn layout_word(
    cells: &[StyledChar],
    fonts: &Fonts,
    size: f32,
) -> Result<WordLayout, LatexError> {
    let visible: Vec<StyledChar> = cells
        .iter()
        .copied()
        .filter(|cell| !is_bidi_format(cell.ch))
        .collect();
    if visible.is_empty() {
        return Ok(WordLayout::default());
    }
    let mut runs: Vec<(u8, bool, Vec<StyledChar>)> = Vec::new();
    for cell in &visible {
        let rtl = cell.level % 2 == 1;
        match runs.last_mut() {
            Some((run_level, last_rtl, run)) if *last_rtl == rtl => {
                *run_level = (*run_level).max(cell.level);
                run.push(*cell);
            }
            _ => runs.push((cell.level, rtl, vec![*cell])),
        }
    }
    let mut laid: Vec<(u8, LaidRun)> = Vec::with_capacity(runs.len());
    for (level, rtl, run_cells) in &runs {
        let shape = shape_run(run_cells, fonts)?;
        laid.push((*level, lay_run(shape, *rtl, fonts, size)));
    }
    // UAX #9 rule L2 applies inside a word too: e.g. digits inside an RTL
    // word, or an RTL run inside an LTR word with trailing digits.
    let mut order: Vec<usize> = (0..laid.len()).collect();
    reorder_by_level(&mut order, |&index| laid[index].0);
    let mut offsets = vec![0.0_f32; laid.len()];
    let mut width = 0.0_f32;
    for index in order {
        offsets[index] = width;
        width += laid[index].1.width;
    }
    let mut glyphs = Vec::new();
    for (index, (_, run)) in laid.into_iter().enumerate() {
        let offset = offsets[index];
        for (glyph, x) in run.glyphs {
            glyphs.push(GlyphSpec {
                glyph: glyph.glyph,
                ch: glyph.ch,
                x: offset + x,
                style: glyph.style,
            });
        }
    }
    Ok(WordLayout { width, glyphs })
}

/// Reorders tokens in place with UAX #9 rule L2 (highest level down to the
/// lowest odd level present).
pub(crate) fn reorder_by_level<T>(tokens: &mut [T], level: impl Fn(&T) -> u8) {
    let mut max = 0_u8;
    let mut min_odd: Option<u8> = None;
    for token in tokens.iter() {
        let value = level(token);
        max = max.max(value);
        if value % 2 == 1 {
            min_odd = Some(min_odd.map_or(value, |old| old.min(value)));
        }
    }
    let Some(min_odd) = min_odd else {
        return;
    };
    let mut current = max;
    loop {
        let mut index = 0;
        while index < tokens.len() {
            if level(&tokens[index]) >= current {
                let start = index;
                while index < tokens.len() && level(&tokens[index]) >= current {
                    index += 1;
                }
                tokens[start..index].reverse();
            } else {
                index += 1;
            }
        }
        if current <= min_odd {
            break;
        }
        current -= 1;
    }
}

/// Lays out a complete short text (such as `\text{...}` in math) as one
/// left-to-right box with internal bidi runs. No line wrapping is performed.
pub(crate) fn layout_plain_text(
    text: &str,
    style: TextStyle,
    fonts: &Fonts,
    size: f32,
) -> Result<WordLayout, LatexError> {
    if text.is_empty() {
        return Ok(WordLayout::default());
    }
    let analysis = analyze(text);
    let space_width = fonts
        .text
        .glyph_index(' ')
        .map(|gid| fonts.text.advance(gid, size))
        .unwrap_or(0.0);

    enum Piece {
        Word { layout: WordLayout, level: u8 },
        Space { width: f32, level: u8 },
    }
    impl Piece {
        fn level(&self) -> u8 {
            match self {
                Self::Word { level, .. } | Self::Space { level, .. } => *level,
            }
        }
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let mut cells: Vec<StyledChar> = Vec::new();
    for (byte, ch) in text.char_indices() {
        if is_bidi_format(ch) {
            continue;
        }
        let level = analysis.level(byte);
        if matches!(ch, ' ' | '\t' | '\n') {
            if !cells.is_empty() {
                let layout = layout_word(&cells, fonts, size)?;
                let word_level = cells.iter().map(|cell| cell.level).min().unwrap_or(0);
                cells.clear();
                pieces.push(Piece::Word {
                    layout,
                    level: word_level,
                });
            }
            pieces.push(Piece::Space {
                width: space_width,
                level,
            });
        } else {
            cells.push(StyledChar { ch, style, level });
        }
    }
    if !cells.is_empty() {
        let layout = layout_word(&cells, fonts, size)?;
        let word_level = cells.iter().map(|cell| cell.level).min().unwrap_or(0);
        pieces.push(Piece::Word {
            layout,
            level: word_level,
        });
    }

    let mut order: Vec<usize> = (0..pieces.len()).collect();
    reorder_by_level(&mut order, |&index| pieces[index].level());
    let mut placed: Vec<Vec<GlyphSpec>> = vec![Vec::new(); pieces.len()];
    let mut cursor = 0.0_f32;
    for index in order {
        match &pieces[index] {
            Piece::Word { layout, .. } => {
                placed[index] = layout
                    .glyphs
                    .iter()
                    .map(|glyph| GlyphSpec {
                        x: cursor + glyph.x,
                        ..glyph.clone()
                    })
                    .collect();
                cursor += layout.width;
            }
            Piece::Space { width, .. } => cursor += *width,
        }
    }
    Ok(WordLayout {
        width: cursor,
        glyphs: placed.into_iter().flatten().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::latex::fonts::Fonts;

    #[test]
    fn arabic_joining_forms_are_covered_by_the_bundled_font() {
        let fonts = Fonts::load().expect("fonts");
        for form in ARABIC_FORMS {
            assert!(
                fonts.text_glyph(form.base).is_some(),
                "missing base U+{:04X}",
                form.base as u32
            );
            for ch in [form.fin, form.ini, form.med] {
                assert!(
                    fonts.text_glyph(ch).is_some(),
                    "missing form U+{:04X}",
                    ch as u32
                );
            }
        }
        for ch in ['\u{FEF5}', '\u{FEFB}', '\u{FEFC}'] {
            assert!(
                fonts.text_glyph(ch).is_some(),
                "missing U+{:04X}",
                ch as u32
            );
        }
    }

    #[test]
    fn bidi_levels_place_math_as_ltr_inside_rtl() {
        let text = "مرحبا \u{2066}\u{FFFC}\u{2069} عالم";
        let analysis = analyze(text);
        assert!(analysis.rtl());
        let arabic = text.find('م').expect("arabic");
        assert_eq!(analysis.level(arabic) % 2, 1);
        let object = text.find('\u{FFFC}').expect("object");
        assert_eq!(analysis.level(object), 2);
        let nibble = text.find('ع').expect("arabic");
        assert_eq!(analysis.level(nibble) % 2, 1);
    }

    #[test]
    fn digits_inside_rtl_keep_ltr_order_visually() {
        let fonts = Fonts::load().expect("fonts");
        let text = "محمد 123";
        let analysis = analyze(text);
        let digits_start = text.find("123").expect("digits");
        let mut cells: Vec<StyledChar> = Vec::new();
        for (byte, ch) in "123".char_indices() {
            cells.push(StyledChar {
                ch,
                style: TextStyle::default(),
                level: analysis.level(digits_start + byte),
            });
        }
        assert_eq!(analysis.level(digits_start) % 2, 0, "digits should be LTR");
        let layout = layout_word(&cells, &fonts, 11.0).expect("word");
        let xs: Vec<f32> = layout.glyphs.iter().map(|glyph| glyph.x).collect();
        assert_eq!(layout.glyphs.len(), 3);
        assert!(
            xs[0] < xs[1] && xs[1] < xs[2],
            "digits must stay LTR: {xs:?}"
        );
    }
}

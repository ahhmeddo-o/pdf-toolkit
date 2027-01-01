//! Box-based math typesetting and document layout into vector pages.
//!
//! Coordinates inside a `MathBox` are in PDF points relative to the box's
//! baseline, with y growing upward. `Page::ops` uses PDF page coordinates with
//! the origin at the bottom-left corner, ready for the PDF writer.

mod math;

use std::sync::atomic::{AtomicBool, Ordering};

use super::ast::{
    AtomClass, Block, ColumnAlign, DisplayLayout, Document, DocumentConfig, Inline, ListItem,
    ListKind, MathBlock, MathStyle, StyleLevel, TableBlock, TableRow, TableRule, TextStyle,
    TitlePageItem,
};
use super::bidi::{self, StyledChar, WordLayout};
use super::fonts::{FontKind, Fonts};
use super::{LatexError, LatexErrorCode, MAX_PAGES};

pub(crate) const PAGE_WIDTH: f32 = 595.28;
pub(crate) const PAGE_HEIGHT: f32 = 841.89;
pub(crate) const MARGIN_X: f32 = 72.0;
pub(crate) const MARGIN_TOP: f32 = 72.0;
pub(crate) const MARGIN_BOTTOM: f32 = 72.0;
pub(crate) const CONTENT_WIDTH: f32 = PAGE_WIDTH - 2.0 * MARGIN_X;
pub(crate) const CONTENT_HEIGHT: f32 = PAGE_HEIGHT - MARGIN_TOP - MARGIN_BOTTOM;

pub(crate) const BODY_SIZE: f32 = 11.0;
pub(crate) const DISPLAY_SIZE: f32 = 12.0;
pub(crate) const FOOTER_SIZE: f32 = 10.0;
const FOOTER_BASELINE_Y: f32 = 34.0;

/// Paragraph line metrics for regular text, in ems of the font size.
const TEXT_ASCENT: f32 = 0.82;
const TEXT_DESCENT: f32 = 0.24;
const LINE_GAP: f32 = 0.36;

#[derive(Debug, Clone)]
pub(crate) struct GlyphDraw {
    pub font: FontKind,
    pub glyph: u16,
    pub ch: char,
    pub size: f32,
    pub x: f32,
    pub y: f32,
    pub bold: bool,
    /// Synthetic oblique applied by the PDF writer for italic text runs.
    pub italic: bool,
    /// Delimiter glyphs may be stretched non-uniformly.
    pub xscale: f32,
    pub yscale: f32,
}

#[derive(Debug, Clone)]
pub(crate) enum DrawOp {
    Glyph(GlyphDraw),
    Rect { x: f32, y: f32, w: f32, h: f32 },
    Stroke { points: Vec<(f32, f32)>, width: f32 },
    FillPoly { points: Vec<(f32, f32)> },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    pub ops: Vec<DrawOp>,
}

/// A laid-out math box: width, ascent, descent, and drawing ops relative to
/// the baseline origin at the left edge.
#[derive(Debug, Clone)]
pub(crate) struct MathBox {
    pub width: f32,
    pub height: f32,
    pub depth: f32,
    pub ops: Vec<DrawOp>,
    pub class: AtomClass,
    pub italic_corr: f32,
}

impl MathBox {
    pub(crate) fn empty() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            depth: 0.0,
            ops: Vec::new(),
            class: AtomClass::Ord,
            italic_corr: 0.0,
        }
    }
}

pub(crate) use math::layout_math_list;

pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<(), LatexError> {
    if cancel.load(Ordering::Relaxed) {
        Err(LatexError::cancelled())
    } else {
        Ok(())
    }
}

pub(crate) fn font_error(message: impl Into<String>) -> LatexError {
    LatexError::plain(LatexErrorCode::Font, message)
}

/// Appends `ops` translated by `(dx, dy)` into `out`.
pub(crate) fn append_ops_translated(ops: &[DrawOp], dx: f32, dy: f32, out: &mut Vec<DrawOp>) {
    for op in ops {
        out.push(translate_op(op, dx, dy));
    }
}

pub(crate) fn translate_op(op: &DrawOp, dx: f32, dy: f32) -> DrawOp {
    match op {
        DrawOp::Glyph(g) => {
            let mut copy = g.clone();
            copy.x += dx;
            copy.y += dy;
            DrawOp::Glyph(copy)
        }
        DrawOp::Rect { x, y, w, h } => DrawOp::Rect {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
        },
        DrawOp::Stroke { points, width } => DrawOp::Stroke {
            points: points.iter().map(|(x, y)| (x + dx, y + dy)).collect(),
            width: *width,
        },
        DrawOp::FillPoly { points } => DrawOp::FillPoly {
            points: points.iter().map(|(x, y)| (x + dx, y + dy)).collect(),
        },
    }
}

fn scale_op(op: &DrawOp, s: f32) -> DrawOp {
    match op {
        DrawOp::Glyph(g) => {
            let mut copy = g.clone();
            copy.size *= s;
            copy.x *= s;
            copy.y *= s;
            DrawOp::Glyph(copy)
        }
        DrawOp::Rect { x, y, w, h } => DrawOp::Rect {
            x: x * s,
            y: y * s,
            w: w * s,
            h: h * s,
        },
        DrawOp::Stroke { points, width } => DrawOp::Stroke {
            points: points.iter().map(|(x, y)| (x * s, y * s)).collect(),
            width: width * s,
        },
        DrawOp::FillPoly { points } => DrawOp::FillPoly {
            points: points.iter().map(|(x, y)| (x * s, y * s)).collect(),
        },
    }
}

impl MathBox {
    /// Uniformly scales the box around its baseline origin.
    pub(crate) fn scale(&mut self, s: f32) {
        self.width *= s;
        self.height *= s;
        self.depth *= s;
        self.italic_corr *= s;
        for op in &mut self.ops {
            *op = scale_op(op, s);
        }
    }

    /// Shifts the box origin.
    pub(crate) fn shift(&mut self, dx: f32, dy: f32) {
        for op in &mut self.ops {
            *op = translate_op(op, dx, dy);
        }
    }
}

/// One line in the table of contents, captured from the AST before layout.
#[derive(Debug, Clone)]
struct TocEntry {
    level: u8,
    number: String,
    content: Vec<Inline>,
}

fn collect_toc_entries(blocks: &[Block]) -> Vec<TocEntry> {
    let mut counters = [0_u32; 5];
    let mut appendix = false;
    let mut entries = Vec::new();
    collect_toc_blocks(blocks, &mut counters, &mut appendix, &mut entries);
    entries
}

fn heading_number(counters: &[u32; 5], index: usize, appendix: bool) -> String {
    counters[..=index]
        .iter()
        .enumerate()
        .map(|(position, value)| {
            if appendix && position == 0 {
                chapter_letter(*value)
            } else {
                value.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn chapter_letter(value: u32) -> String {
    let count = value.max(1);
    let letter = char::from_u32('A' as u32 + ((count - 1) % 26)).unwrap_or('A');
    let repeat = ((count - 1) / 26 + 1) as usize;
    std::iter::repeat_n(letter, repeat).collect()
}

fn collect_toc_blocks(
    blocks: &[Block],
    counters: &mut [u32; 5],
    appendix: &mut bool,
    entries: &mut Vec<TocEntry>,
) {
    for block in blocks {
        match block {
            Block::Heading {
                level,
                numbered,
                content,
            } => {
                if *numbered {
                    let index = usize::from((*level).clamp(1, 5) - 1);
                    counters[index] = counters[index].saturating_add(1);
                    for counter in counters.iter_mut().skip(index + 1) {
                        *counter = 0;
                    }
                    if *level <= 3 {
                        entries.push(TocEntry {
                            level: *level,
                            number: heading_number(counters, index, *appendix),
                            content: strip_toc_bold(content),
                        });
                    }
                }
            }
            Block::Appendix => {
                *appendix = true;
                *counters = [0; 5];
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_toc_blocks(&item.blocks, counters, appendix, entries);
                }
            }
            Block::Quote(inner)
            | Block::Center(inner)
            | Block::FlushLeft(inner)
            | Block::Abstract(inner) => {
                collect_toc_blocks(inner, counters, appendix, entries);
            }
            _ => {}
        }
    }
}

fn collect_table_entries(blocks: &[Block], out: &mut Vec<Vec<Inline>>) {
    for block in blocks {
        match block {
            Block::Table(table) => {
                if let Some(caption) = &table.caption {
                    out.push(caption.clone());
                }
            }
            Block::List { items, .. } => {
                for item in items {
                    collect_table_entries(&item.blocks, out);
                }
            }
            Block::Quote(inner)
            | Block::Center(inner)
            | Block::FlushLeft(inner)
            | Block::Abstract(inner) => {
                collect_table_entries(inner, out);
            }
            _ => {}
        }
    }
}

fn strip_toc_bold(inlines: &[Inline]) -> Vec<Inline> {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text { text, style } => Inline::Text {
                text: text.clone(),
                style: TextStyle {
                    bold: false,
                    italic: style.italic,
                },
            },
            other => other.clone(),
        })
        .collect()
}

/// Compiles a parsed document into pages of drawing operations.
///
/// Documents with a table of contents are laid out twice: once to measure
/// the pages each heading lands on, then again with those page numbers.
pub(crate) fn layout_document(
    document: &Document,
    fonts: &Fonts,
    cancel: &AtomicBool,
) -> Result<Vec<Page>, LatexError> {
    let toc_entries = collect_toc_entries(&document.blocks);
    let mut table_captions = Vec::new();
    collect_table_entries(&document.blocks, &mut table_captions);
    let mut toc_pages: Option<Vec<u32>> = None;
    let mut table_pages: Option<Vec<u32>> = None;
    let mut last_pages: Option<Vec<Page>> = None;
    for attempt in 0..5 {
        check_cancel(cancel)?;
        let mut flow = Flow::new(
            fonts,
            cancel,
            document.config,
            toc_entries.clone(),
            toc_pages.clone(),
            table_captions.clone(),
            table_pages.clone(),
        );
        flow.render_document(document)?;
        let (pages, heading_pages, recorded_table_pages) = flow.finish()?;
        let up_to_date = toc_pages.as_deref() == Some(heading_pages.as_slice())
            && table_pages.as_deref() == Some(recorded_table_pages.as_slice());
        if toc_entries.is_empty() && table_captions.is_empty() {
            return Ok(pages);
        }
        if up_to_date {
            return Ok(pages);
        }
        if attempt == 4 {
            return Ok(pages);
        }
        last_pages = Some(pages);
        toc_pages = Some(heading_pages);
        table_pages = Some(recorded_table_pages);
    }
    last_pages.ok_or_else(|| LatexError::layout_limit("document did not converge"))
}

type RenderedFlow = (Vec<Page>, Vec<u32>, Vec<u32>);

struct Flow<'a> {
    fonts: &'a Fonts,
    cancel: &'a AtomicBool,
    config: DocumentConfig,
    pages: Vec<Page>,
    current: Page,
    /// PDF y coordinate of the top of the next content line/block.
    y: f32,
    heading_counters: [u32; 5],
    appendix: bool,
    equation_counter: u32,
    table_counter: u32,
    /// Whether the next body paragraph starts with a first-line indent.
    indent_next: bool,
    toc_entries: Vec<TocEntry>,
    toc_pages: Option<Vec<u32>>,
    table_captions: Vec<Vec<Inline>>,
    table_pages: Option<Vec<u32>>,
    recorded_table_pages: Vec<u32>,
    heading_pages: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    left: f32,
    width: f32,
}

#[derive(Debug, Clone, Copy)]
struct LineStyle {
    rtl: bool,
    center: bool,
    justify: bool,
    first_indent: f32,
}

#[derive(Debug, Clone, Copy)]
struct LabelPlacement {
    rtl: bool,
    list_left: f32,
    list_right: f32,
    hanging: f32,
}

impl LabelPlacement {
    const GAP: f32 = 7.0;

    fn label_left(self, label_width: f32) -> f32 {
        if self.rtl {
            self.list_right - self.hanging + Self::GAP
        } else {
            self.list_left + self.hanging - Self::GAP - label_width
        }
    }
}

#[derive(Debug, Clone)]
enum VisualItem {
    Word(WordLayout),
    Math(MathBox),
}

impl VisualItem {
    fn width(&self) -> f32 {
        match self {
            Self::Word(layout) => layout.width,
            Self::Math(bx) => bx.width,
        }
    }
}

#[derive(Debug, Clone)]
struct PlacedItem {
    x: f32,
    space_units: u32,
    item: VisualItem,
}

#[derive(Debug, Clone)]
struct Line {
    items: Vec<PlacedItem>,
    width: f32,
    ascent: f32,
    depth: f32,
    advance: f32,
    forced_break: bool,
    /// True for the final line of a paragraph (or a line ended by `\\`);
    /// trailing lines are never stretched by justification.
    is_last: bool,
    space_count: u32,
}

#[derive(Debug, Clone)]
enum TokenKind {
    Word {
        cells: Vec<StyledChar>,
        layout: WordLayout,
    },
    Math(MathBox),
    Space(f32),
    Break,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    level: u8,
}

impl Token {
    fn width(&self) -> f32 {
        match &self.kind {
            TokenKind::Word { layout, .. } => layout.width,
            TokenKind::Math(bx) => bx.width,
            TokenKind::Space(width) => *width,
            TokenKind::Break => 0.0,
        }
    }
}

struct RawAtom<'a> {
    text: Option<(&'a str, TextStyle)>,
    math: Option<MathBox>,
    line_break: bool,
}

impl<'a> RawAtom<'a> {
    fn text(text: &'a str, style: TextStyle) -> Self {
        Self {
            text: Some((text, style)),
            math: None,
            line_break: false,
        }
    }

    fn math(bx: MathBox) -> Self {
        Self {
            text: None,
            math: Some(bx),
            line_break: false,
        }
    }

    fn line_break() -> Self {
        Self {
            text: None,
            math: None,
            line_break: true,
        }
    }
}

struct PreparedLabel {
    line: Line,
    width: f32,
}

const SPACE_ADVANCE_FALLBACK: f32 = 0.25;
const LIST_LABEL_GAP: f32 = 7.0;
const LIST_MIN_HANGING: f32 = 24.0;
const QUOTE_INDENT: f32 = 24.0;
const LABEL_LINE_LIMIT: f32 = 1.0e6;

type LaidCell = (Line, bool);
type MeasuredTableCells = (Vec<f32>, Vec<Vec<LaidCell>>);

enum TableLaid {
    Rule {
        thickness: f32,
        space_before: f32,
        space_after: f32,
    },
    Row {
        data_index: usize,
        ascent: f32,
        depth: f32,
        pad: f32,
    },
}

fn table_rule_metrics(rule: TableRule, cell_size: f32, scale: f32) -> (f32, f32, f32) {
    match rule {
        TableRule::Top => (0.8 * scale, 0.15 * cell_size, 0.25 * cell_size),
        TableRule::Mid => (0.5 * scale, 0.4 * cell_size, 0.35 * cell_size),
        TableRule::Bottom => (0.8 * scale, 0.25 * cell_size, 0.15 * cell_size),
    }
}

impl<'a> Flow<'a> {
    fn new(
        fonts: &'a Fonts,
        cancel: &'a AtomicBool,
        config: DocumentConfig,
        toc_entries: Vec<TocEntry>,
        toc_pages: Option<Vec<u32>>,
        table_captions: Vec<Vec<Inline>>,
        table_pages: Option<Vec<u32>>,
    ) -> Self {
        Self {
            fonts,
            cancel,
            config,
            pages: Vec::new(),
            current: Page::default(),
            y: PAGE_HEIGHT - config.margin_top,
            heading_counters: [0; 5],
            appendix: false,
            equation_counter: 0,
            table_counter: 0,
            indent_next: false,
            toc_entries,
            toc_pages,
            table_captions,
            table_pages,
            recorded_table_pages: Vec::new(),
            heading_pages: Vec::new(),
        }
    }

    fn body_size(&self) -> f32 {
        self.config.body_size
    }

    fn display_size(&self) -> f32 {
        self.config.body_size * (12.0 / 11.0)
    }

    fn footer_size(&self) -> f32 {
        self.config.body_size * (10.0 / 11.0)
    }

    fn scale(&self) -> f32 {
        self.config.body_size / 11.0
    }

    fn content_width(&self) -> f32 {
        (PAGE_WIDTH - self.config.margin_left - self.config.margin_right).max(40.0)
    }

    fn content_height(&self) -> f32 {
        (PAGE_HEIGHT - self.config.margin_top - self.config.margin_bottom).max(40.0)
    }

    fn at_page_top(&self) -> bool {
        self.current.ops.is_empty()
    }

    fn new_page(&mut self) -> Result<(), LatexError> {
        if !self.current.ops.is_empty() {
            if self.pages.len() >= MAX_PAGES {
                return Err(LatexError::layout_limit(format!(
                    "document exceeds {MAX_PAGES} pages"
                )));
            }
            let finished = std::mem::take(&mut self.current);
            self.pages.push(finished);
        }
        self.y = PAGE_HEIGHT - self.config.margin_top;
        Ok(())
    }

    /// Ensures `height` fits above the bottom margin, breaking the page if needed.
    fn ensure_space(&mut self, height: f32) -> Result<(), LatexError> {
        check_cancel(self.cancel)?;
        if height > self.content_height() + 0.01 {
            return Err(LatexError::layout_limit(format!(
                "a block of {height:.1}pt is taller than the printable page"
            )));
        }
        if !self.current.ops.is_empty() && self.y - height < self.config.margin_bottom - 0.01 {
            self.new_page()?;
        }
        Ok(())
    }

    /// Adds vertical space; ignored at the very top of a page.
    fn space(&mut self, amount: f32) {
        if !self.current.ops.is_empty() {
            self.y -= amount;
        }
    }

    fn finish(mut self) -> Result<RenderedFlow, LatexError> {
        check_cancel(self.cancel)?;
        if !self.current.ops.is_empty() || self.pages.is_empty() {
            self.pages.push(std::mem::take(&mut self.current));
        }
        let total = self.pages.len();
        let mut footers: Vec<Vec<DrawOp>> = Vec::with_capacity(total);
        let footer_size = self.footer_size();
        for index in 0..total {
            let label = format!("{} / {}", index + 1, total);
            let width = self.text_width(&label, footer_size)?;
            let x = (PAGE_WIDTH - width) / 2.0;
            let mut ops = Vec::new();
            self.append_text_run(
                &label,
                TextStyle::default(),
                footer_size,
                x,
                FOOTER_BASELINE_Y,
                &mut ops,
            )?;
            footers.push(ops);
        }
        for (page, ops) in self.pages.iter_mut().zip(footers) {
            page.ops.extend(ops);
        }
        if self.pages.len() > MAX_PAGES {
            return Err(LatexError::layout_limit(format!(
                "document exceeds {MAX_PAGES} pages"
            )));
        }
        Ok((self.pages, self.heading_pages, self.recorded_table_pages))
    }

    fn text_width(&self, text: &str, size: f32) -> Result<f32, LatexError> {
        let font = &self.fonts.text;
        let mut width = 0.0;
        for ch in text.chars() {
            let gid = font
                .glyph_index(ch)
                .ok_or_else(|| font_error(format!("text font lacks U+{:04X}", ch as u32)))?;
            width += font.advance(gid, size);
        }
        Ok(width)
    }

    fn space_width(&self, size: f32) -> f32 {
        self.fonts
            .text
            .glyph_index(' ')
            .map(|gid| self.fonts.text.advance(gid, size))
            .unwrap_or(size * SPACE_ADVANCE_FALLBACK)
    }

    /// Appends a single plain text run (no wrapping) as Cairo glyph ops.
    fn append_text_run(
        &self,
        text: &str,
        style: TextStyle,
        size: f32,
        x: f32,
        y: f32,
        out: &mut Vec<DrawOp>,
    ) -> Result<f32, LatexError> {
        let layout = bidi::layout_plain_text(text, style, self.fonts, size)?;
        self.emit_word_ops(&layout, size, x, y, out);
        Ok(layout.width)
    }

    fn emit_word_ops(
        &self,
        layout: &WordLayout,
        size: f32,
        x: f32,
        baseline: f32,
        out: &mut Vec<DrawOp>,
    ) {
        for glyph in &layout.glyphs {
            out.push(DrawOp::Glyph(GlyphDraw {
                font: FontKind::Text,
                glyph: glyph.glyph,
                ch: glyph.ch,
                size,
                x: x + glyph.x,
                y: baseline,
                bold: glyph.style.bold,
                italic: glyph.style.italic,
                xscale: 1.0,
                yscale: 1.0,
            }));
        }
    }

    /// Splits inline content into logical-order tokens, resolving bidi levels
    /// per character. Embedded math is isolated as a left-to-right object.
    fn build_tokens(
        &self,
        inlines: &[Inline],
        size: f32,
    ) -> Result<(Vec<Token>, bool), LatexError> {
        let mut atoms: Vec<RawAtom<'_>> = Vec::new();
        for inline in inlines {
            match inline {
                Inline::Text { text, style } => {
                    if !text.is_empty() {
                        atoms.push(RawAtom::text(text.as_str(), *style));
                    }
                }
                Inline::Math(nodes) => {
                    let style = MathStyle {
                        level: StyleLevel::Text,
                        size,
                        alphabet: super::ast::MathAlphabet::Italic,
                    };
                    let bx = layout_math_list(self.fonts, nodes, style, self.cancel)?;
                    atoms.push(RawAtom::math(bx));
                }
                Inline::LineBreak => atoms.push(RawAtom::line_break()),
            }
        }

        let mut probe = String::new();
        for atom in &atoms {
            if let Some((text, _)) = atom.text {
                probe.push_str(text);
            } else if atom.math.is_some() {
                probe.push('\u{FFFC}');
            } else {
                probe.push(' ');
            }
        }
        let base_rtl = bidi::analyze(&probe).rtl();

        let mut tokens: Vec<Token> = Vec::new();
        let mut segment: Vec<RawAtom<'_>> = Vec::new();
        for atom in atoms {
            if atom.line_break {
                self.tokens_for_segment(std::mem::take(&mut segment), size, base_rtl, &mut tokens)?;
                tokens.push(Token {
                    kind: TokenKind::Break,
                    level: 0,
                });
            } else {
                segment.push(atom);
            }
        }
        self.tokens_for_segment(segment, size, base_rtl, &mut tokens)?;
        Ok((tokens, base_rtl))
    }

    fn tokens_for_segment(
        &self,
        atoms: Vec<RawAtom<'_>>,
        size: f32,
        base_rtl: bool,
        out: &mut Vec<Token>,
    ) -> Result<(), LatexError> {
        if atoms.is_empty() {
            return Ok(());
        }
        let mut synth = String::new();
        let mut offsets: Vec<usize> = Vec::with_capacity(atoms.len());
        for atom in &atoms {
            offsets.push(synth.len());
            if let Some((text, _)) = atom.text {
                synth.push_str(text);
            } else if atom.math.is_some() {
                // Isolate the object as an LTR neutral atom.
                synth.push('\u{2066}');
                synth.push('\u{FFFC}');
                synth.push('\u{2069}');
            }
        }
        let analysis = bidi::analyze_with_base(&synth, Some(base_rtl));
        let space_width = self.space_width(size);
        let mut cells: Vec<StyledChar> = Vec::new();
        let mut last_was_space = true;

        for (atom, start) in atoms.into_iter().zip(offsets) {
            if let Some((text, style)) = atom.text {
                for (rel, ch) in text.char_indices() {
                    let level = analysis.level(start + rel);
                    if bidi::is_bidi_format(ch) {
                        continue;
                    }
                    if matches!(ch, ' ' | '\t' | '\n' | '\r') {
                        flush_word_tokens(&mut cells, self.fonts, size, out)?;
                        if !last_was_space && !out.is_empty() {
                            out.push(Token {
                                kind: TokenKind::Space(space_width),
                                level,
                            });
                            last_was_space = true;
                        }
                    } else {
                        cells.push(StyledChar { ch, style, level });
                        last_was_space = false;
                    }
                }
            } else if let Some(bx) = atom.math {
                flush_word_tokens(&mut cells, self.fonts, size, out)?;
                // LRI is three UTF-8 bytes, so U+FFFC sits at start + 3.
                let level = analysis.level(start + 3);
                out.push(Token {
                    kind: TokenKind::Math(bx),
                    level,
                });
                last_was_space = false;
            }
        }
        flush_word_tokens(&mut cells, self.fonts, size, out)?;
        while matches!(
            out.last().map(|token| &token.kind),
            Some(TokenKind::Space(_))
        ) {
            out.pop();
        }
        Ok(())
    }

    fn wrap_tokens(
        &self,
        tokens: Vec<Token>,
        max_width: f32,
        size: f32,
        first_indent: f32,
    ) -> Result<Vec<Line>, LatexError> {
        let max_width = max_width.max(20.0);
        let first_indent = first_indent.clamp(0.0, max_width * 0.5);
        let smallest = (max_width - first_indent).max(20.0);

        let mut normalized: Vec<Token> = Vec::with_capacity(tokens.len());
        for token in tokens {
            let level = token.level;
            match token.kind {
                TokenKind::Word { cells, layout } if layout.width > smallest + 0.01 => {
                    self.split_word_token(cells, level, size, smallest, &mut normalized)?;
                }
                TokenKind::Math(mut bx) if bx.width > smallest + 0.01 => {
                    let factor = smallest / bx.width;
                    if !(factor.is_finite() && factor >= 0.45) {
                        return Err(LatexError::layout_limit(
                            "an inline formula is too wide to fit on the page",
                        ));
                    }
                    bx.scale(factor);
                    normalized.push(Token {
                        kind: TokenKind::Math(bx),
                        level,
                    });
                }
                other => normalized.push(Token { kind: other, level }),
            }
        }

        let limit_for = |lines: &[Line]| -> f32 {
            if lines.is_empty() {
                (max_width - first_indent).max(20.0)
            } else {
                max_width
            }
        };

        let mut lines: Vec<Line> = Vec::new();
        let mut current: Vec<Token> = Vec::new();
        let mut cursor = 0.0_f32;

        for token in normalized {
            check_cancel(self.cancel)?;
            match token.kind {
                TokenKind::Break => {
                    if !current.is_empty() {
                        drop_trailing_spaces(&mut current, &mut cursor);
                        if !current.is_empty() {
                            lines.push(finish_line(std::mem::take(&mut current), true, true, size));
                        }
                        cursor = 0.0;
                    }
                }
                TokenKind::Space(width) => {
                    if current.is_empty() {
                        continue;
                    }
                    let limit = limit_for(&lines);
                    if cursor + width > limit + 0.01 {
                        lines.push(finish_line(
                            std::mem::take(&mut current),
                            false,
                            false,
                            size,
                        ));
                        cursor = 0.0;
                    } else {
                        cursor += width;
                        current.push(Token {
                            kind: TokenKind::Space(width),
                            level: token.level,
                        });
                    }
                }
                _ => {
                    let width = token.width();
                    let limit = limit_for(&lines);
                    if !current.is_empty() && cursor + width > limit + 0.01 {
                        drop_trailing_spaces(&mut current, &mut cursor);
                        if !current.is_empty() {
                            lines.push(finish_line(
                                std::mem::take(&mut current),
                                false,
                                false,
                                size,
                            ));
                        }
                        cursor = width;
                        current.push(token);
                    } else {
                        cursor += width;
                        current.push(token);
                    }
                }
            }
        }
        if !current.is_empty() {
            drop_trailing_spaces(&mut current, &mut cursor);
            if !current.is_empty() {
                lines.push(finish_line(current, false, true, size));
            }
        }
        Ok(lines)
    }

    fn split_word_token(
        &self,
        cells: Vec<StyledChar>,
        level: u8,
        size: f32,
        max_width: f32,
        out: &mut Vec<Token>,
    ) -> Result<(), LatexError> {
        let mut chunk: Vec<StyledChar> = Vec::new();
        let mut chunk_layout: Option<WordLayout> = None;
        for cell in cells {
            chunk.push(cell);
            let layout = bidi::layout_word(&chunk, self.fonts, size)?;
            if layout.width > max_width + 0.01 && chunk.len() > 1 {
                if let Some(last) = chunk.pop() {
                    let final_layout = bidi::layout_word(&chunk, self.fonts, size)?;
                    out.push(Token {
                        kind: TokenKind::Word {
                            cells: std::mem::take(&mut chunk),
                            layout: final_layout,
                        },
                        level,
                    });
                    chunk.push(last);
                    chunk_layout = Some(bidi::layout_word(&chunk, self.fonts, size)?);
                }
            } else {
                chunk_layout = Some(layout);
            }
        }
        if let Some(layout) = chunk_layout {
            if !chunk.is_empty() {
                out.push(Token {
                    kind: TokenKind::Word {
                        cells: chunk,
                        layout,
                    },
                    level,
                });
            }
        }
        Ok(())
    }

    fn render_document(&mut self, document: &Document) -> Result<(), LatexError> {
        self.render_blocks(
            &document.blocks,
            Frame {
                left: self.config.margin_left,
                width: self.content_width(),
            },
        )
    }

    fn render_blocks(&mut self, blocks: &[Block], frame: Frame) -> Result<(), LatexError> {
        for block in blocks {
            check_cancel(self.cancel)?;
            self.render_block(block, frame)?;
        }
        Ok(())
    }

    fn render_block(&mut self, block: &Block, frame: Frame) -> Result<(), LatexError> {
        match block {
            Block::Paragraph { content, no_indent } => {
                self.render_paragraph(content, *no_indent, frame, false)
            }
            Block::Heading {
                level,
                numbered,
                content,
            } => self.render_heading(*level, *numbered, content, frame),
            Block::DisplayMath(math_block) => self.render_display_math(math_block, frame),
            Block::List { kind, items } => self.render_list(*kind, items, frame),
            Block::Quote(blocks) => self.render_quote(blocks, frame),
            Block::Center(blocks) => self.render_center(blocks, frame),
            Block::FlushLeft(blocks) => {
                self.indent_next = false;
                self.render_blocks(blocks, frame)?;
                self.indent_next = false;
                Ok(())
            }
            Block::Title {
                title,
                author,
                date,
            } => self.render_title(title, author.as_deref(), date.as_deref(), frame),
            Block::TitlePage(items) => self.render_title_page(items, frame),
            Block::Abstract(blocks) => self.render_abstract(blocks, frame),
            Block::Bibliography(entries) => self.render_bibliography(entries, frame),
            Block::PageBreak => {
                if !self.current.ops.is_empty() {
                    self.new_page()?;
                }
                self.indent_next = false;
                Ok(())
            }
            Block::VerticalSpace(amount) => {
                self.space(*amount);
                Ok(())
            }
            Block::Appendix => {
                self.appendix = true;
                self.heading_counters = [0; 5];
                self.indent_next = false;
                Ok(())
            }
            Block::TableOfContents => self.render_toc(frame),
            Block::ListOfTables => self.render_list_of_tables(frame),
            Block::Table(table) => self.render_table(table, frame),
        }
    }

    fn render_quote(&mut self, blocks: &[Block], frame: Frame) -> Result<(), LatexError> {
        let inner = Frame {
            left: frame.left + QUOTE_INDENT,
            width: (frame.width - 2.0 * QUOTE_INDENT).max(40.0),
        };
        self.space(0.3 * self.body_size());
        self.indent_next = false;
        let result = self.render_blocks(blocks, inner);
        self.indent_next = false;
        result?;
        self.space(0.3 * self.body_size());
        Ok(())
    }

    fn render_center(&mut self, blocks: &[Block], frame: Frame) -> Result<(), LatexError> {
        self.space(0.25 * self.body_size());
        self.indent_next = false;
        for block in blocks {
            check_cancel(self.cancel)?;
            match block {
                Block::Paragraph { content, .. } => {
                    self.render_paragraph(content, true, frame, true)?;
                }
                other => self.render_block(other, frame)?,
            }
        }
        self.indent_next = false;
        self.space(0.25 * self.body_size());
        Ok(())
    }

    fn render_paragraph(
        &mut self,
        content: &[Inline],
        no_indent: bool,
        frame: Frame,
        center: bool,
    ) -> Result<(), LatexError> {
        let indent = if center || no_indent || !self.indent_next {
            0.0
        } else {
            1.5 * self.body_size()
        };
        let (tokens, rtl) = self.build_tokens(content, self.body_size())?;
        let lines = self.wrap_tokens(tokens, frame.width, self.body_size(), indent)?;
        let style = LineStyle {
            rtl,
            center,
            justify: !center,
            first_indent: indent,
        };
        self.draw_lines(&lines, frame.left, frame.width, style, self.body_size())?;
        self.space(0.55 * self.body_size());
        self.indent_next = true;
        Ok(())
    }

    fn render_paragraph_labeled(
        &mut self,
        content: &[Inline],
        no_indent: bool,
        frame: Frame,
        label: Option<&PreparedLabel>,
        placement: LabelPlacement,
    ) -> Result<(), LatexError> {
        let indent = if no_indent || !self.indent_next {
            0.0
        } else {
            1.5 * self.body_size()
        };
        let (tokens, rtl) = self.build_tokens(content, self.body_size())?;
        let mut lines = self.wrap_tokens(tokens, frame.width, self.body_size(), indent)?;
        if lines.is_empty() {
            if label.is_some() {
                lines.push(finish_line(Vec::new(), false, true, self.body_size()));
            } else {
                self.indent_next = true;
                return Ok(());
            }
        }
        let style = LineStyle {
            rtl,
            center: false,
            justify: true,
            first_indent: indent,
        };
        for (index, line) in lines.iter().enumerate() {
            let label_ref = if index == 0 {
                label.map(|label| (label, placement))
            } else {
                None
            };
            self.draw_one_line(
                line,
                index == 0,
                frame.left,
                frame.width,
                style,
                self.body_size(),
                label_ref,
            )?;
        }
        self.space(0.55 * self.body_size());
        self.indent_next = true;
        Ok(())
    }

    fn render_heading(
        &mut self,
        level: u8,
        numbered: bool,
        content: &[Inline],
        frame: Frame,
    ) -> Result<(), LatexError> {
        let index = usize::from(level.clamp(1, 5) - 1);
        if self.config.chaptered && index == 0 && !self.at_page_top() {
            self.new_page()?;
        }
        let scale = self.scale();
        let size = match index {
            0 => 16.0,
            1 => 13.5,
            2 => 12.0,
            3 => 11.5,
            _ => 11.0,
        } * scale;
        let space_before = match index {
            0 => 16.0,
            1 => 13.0,
            2 => 10.0,
            3 => 9.0,
            _ => 8.0,
        } * scale;
        let space_after = match index {
            0 => 8.0,
            1 => 6.0,
            2 => 4.0,
            3 => 3.0,
            _ => 2.0,
        } * scale;
        let bold = TextStyle {
            bold: true,
            italic: false,
        };

        let mut combined: Vec<Inline> = Vec::new();
        if numbered {
            self.heading_counters[index] = self.heading_counters[index].saturating_add(1);
            for counter in self.heading_counters.iter_mut().skip(index + 1) {
                *counter = 0;
            }
            let number = heading_number(&self.heading_counters, index, self.appendix);
            // Isolate the number so its dots stay LTR inside RTL headings.
            combined.push(Inline::Text {
                text: format!("\u{2066}{number}.\u{2069} "),
                style: bold,
            });
        }
        combined.extend(content.iter().cloned());

        let (tokens, rtl) = self.build_tokens(&combined, size)?;
        let lines = self.wrap_tokens(tokens, frame.width, size, 0.0)?;
        if lines.is_empty() {
            if numbered && level <= 3 {
                self.heading_pages.push((self.pages.len() + 1) as u32);
            }
            self.indent_next = false;
            return Ok(());
        }
        let first_advance = lines.first().map_or(1.4 * size, |line| line.advance);
        let body_line = (TEXT_ASCENT + TEXT_DESCENT + LINE_GAP) * self.body_size();
        self.space(space_before);
        self.ensure_space(first_advance + 2.0 * body_line)?;
        if numbered && level <= 3 {
            self.heading_pages.push((self.pages.len() + 1) as u32);
        }
        let style = LineStyle {
            rtl,
            center: false,
            justify: false,
            first_indent: 0.0,
        };
        self.draw_lines(&lines, frame.left, frame.width, style, size)?;
        self.space(space_after);
        self.indent_next = false;
        Ok(())
    }

    fn render_title(
        &mut self,
        title: &[Inline],
        author: Option<&[Inline]>,
        date: Option<&[Inline]>,
        frame: Frame,
    ) -> Result<(), LatexError> {
        if !self.at_page_top() && !self.current.ops.is_empty() {
            self.new_page()?;
        }
        let bold_title: Vec<Inline> = title
            .iter()
            .map(|inline| match inline {
                Inline::Text { text, style } => Inline::Text {
                    text: text.clone(),
                    style: TextStyle {
                        bold: true,
                        italic: style.italic,
                    },
                },
                other => other.clone(),
            })
            .collect();
        let scale = self.scale();
        let sections: [(Option<&[Inline]>, f32, f32); 3] = [
            (Some(&bold_title), 18.0 * scale, 6.0 * scale),
            (author, 12.0 * scale, 4.0 * scale),
            (date, self.body_size(), 6.0 * scale),
        ];
        for (content, size, gap) in sections {
            let Some(content) = content else { continue };
            if content.is_empty() {
                continue;
            }
            let (tokens, rtl) = self.build_tokens(content, size)?;
            let lines = self.wrap_tokens(tokens, frame.width, size, 0.0)?;
            let style = LineStyle {
                rtl,
                center: true,
                justify: false,
                first_indent: 0.0,
            };
            self.draw_lines(&lines, frame.left, frame.width, style, size)?;
            self.space(gap);
        }
        self.ensure_space(18.0 * scale)?;
        let rule_y = self.y - 6.0 * scale;
        self.current.ops.push(DrawOp::Rect {
            x: frame.left,
            y: rule_y,
            w: frame.width,
            h: 0.8,
        });
        self.y = rule_y - 14.0 * scale;
        self.indent_next = false;
        Ok(())
    }

    fn render_title_page(
        &mut self,
        items: &[TitlePageItem],
        frame: Frame,
    ) -> Result<(), LatexError> {
        if !self.current.ops.is_empty() {
            self.new_page()?;
        }
        self.indent_next = false;
        for item in items {
            check_cancel(self.cancel)?;
            match item {
                TitlePageItem::Paragraph {
                    content,
                    size_factor,
                    center,
                } => {
                    let size = (self.body_size() * size_factor)
                        .clamp(self.body_size() * 0.7, self.body_size() * 2.2);
                    let (tokens, rtl) = self.build_tokens(content, size)?;
                    let lines = self.wrap_tokens(tokens, frame.width, size, 0.0)?;
                    let style = LineStyle {
                        rtl,
                        center: *center,
                        justify: false,
                        first_indent: 0.0,
                    };
                    self.draw_lines(&lines, frame.left, frame.width, style, size)?;
                    self.space(0.4 * size);
                }
                TitlePageItem::Space(amount) => self.space(*amount),
            }
        }
        if !self.current.ops.is_empty() {
            self.new_page()?;
        }
        self.indent_next = false;
        Ok(())
    }

    fn render_abstract(&mut self, blocks: &[Block], frame: Frame) -> Result<(), LatexError> {
        let rtl = self.blocks_probe_rtl(blocks).unwrap_or(false);
        let title = if rtl { "الملخص" } else { "Abstract" };
        let size = 14.0 * self.scale();
        let title_inlines = [Inline::Text {
            text: title.to_owned(),
            style: TextStyle {
                bold: true,
                italic: false,
            },
        }];
        let (tokens, title_rtl) = self.build_tokens(&title_inlines, size)?;
        let lines = self.wrap_tokens(tokens, frame.width, size, 0.0)?;
        self.space(0.3 * self.body_size());
        let style = LineStyle {
            rtl: title_rtl,
            center: true,
            justify: false,
            first_indent: 0.0,
        };
        self.draw_lines(&lines, frame.left, frame.width, style, size)?;
        self.space(0.5 * self.body_size());
        let inner = Frame {
            left: frame.left + QUOTE_INDENT,
            width: (frame.width - 2.0 * QUOTE_INDENT).max(40.0),
        };
        self.indent_next = false;
        let result = self.render_blocks(blocks, inner);
        self.indent_next = false;
        result?;
        self.space(0.4 * self.body_size());
        Ok(())
    }

    fn render_bibliography(
        &mut self,
        entries: &[Vec<Inline>],
        frame: Frame,
    ) -> Result<(), LatexError> {
        if entries.is_empty() {
            return Ok(());
        }
        let rtl = entries
            .iter()
            .find_map(|entry| self.inlines_probe_rtl(entry))
            .unwrap_or(false);
        if self.config.chaptered && !self.at_page_top() {
            self.new_page()?;
            self.indent_next = false;
        }
        let body = self.body_size();
        let scale = self.scale();
        let title = if rtl { "المراجع" } else { "References" };
        let title_size = 16.0 * scale;
        let title_inlines = [Inline::Text {
            text: title.to_owned(),
            style: TextStyle {
                bold: true,
                italic: false,
            },
        }];
        let (tokens, title_rtl) = self.build_tokens(&title_inlines, title_size)?;
        let lines = self.wrap_tokens(tokens, frame.width, title_size, 0.0)?;
        self.space(0.35 * body);
        self.ensure_space(title_size * 1.5 + 1.5 * body)?;
        let title_style = LineStyle {
            rtl: title_rtl,
            center: false,
            justify: false,
            first_indent: 0.0,
        };
        self.draw_lines(&lines, frame.left, frame.width, title_style, title_size)?;
        self.space(0.6 * body);

        let mut labels: Vec<PreparedLabel> = Vec::with_capacity(entries.len());
        for index in 0..entries.len() {
            let text = format!("[{}]", index + 1);
            if let Some(label) = self.prepare_label_text(&text, TextStyle::default(), body)? {
                labels.push(label);
            }
        }
        let max_label_width = labels
            .iter()
            .map(|label| label.width)
            .fold(0.0_f32, f32::max);
        let max_hanging = (frame.width * 0.45).max(LIST_MIN_HANGING);
        let hanging = (max_label_width + LIST_LABEL_GAP + 7.0)
            .clamp(LIST_MIN_HANGING, max_hanging)
            .min((frame.width * 0.6).max(LIST_MIN_HANGING));
        let text_frame = if rtl {
            Frame {
                left: frame.left,
                width: (frame.width - hanging).max(40.0),
            }
        } else {
            Frame {
                left: frame.left + hanging,
                width: (frame.width - hanging).max(40.0),
            }
        };
        let placement = LabelPlacement {
            rtl,
            list_left: frame.left,
            list_right: frame.left + frame.width,
            hanging,
        };
        self.indent_next = false;
        for (index, content) in entries.iter().enumerate() {
            check_cancel(self.cancel)?;
            let label = labels.get(index);
            self.render_paragraph_labeled(content, true, text_frame, label, placement)?;
            self.space(0.22 * body);
            self.indent_next = false;
        }
        self.indent_next = false;
        Ok(())
    }

    fn bullet_glyph(&self) -> &'static str {
        if self.fonts.text.glyph_index('\u{2022}').is_some() {
            "\u{2022}"
        } else {
            "-"
        }
    }

    fn inlines_probe_rtl(&self, inlines: &[Inline]) -> Option<bool> {
        let mut probe = String::new();
        for inline in inlines {
            match inline {
                Inline::Text { text, .. } => probe.push_str(text),
                Inline::Math(_) => probe.push('\u{FFFC}'),
                Inline::LineBreak => probe.push(' '),
            }
        }
        if probe.trim().is_empty() {
            return None;
        }
        Some(bidi::analyze(&probe).rtl())
    }

    fn blocks_probe_rtl(&self, blocks: &[Block]) -> Option<bool> {
        for block in blocks {
            match block {
                Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                    if let Some(rtl) = self.inlines_probe_rtl(content) {
                        return Some(rtl);
                    }
                }
                Block::List { items, .. } => {
                    for item in items {
                        if let Some(rtl) = self.blocks_probe_rtl(&item.blocks) {
                            return Some(rtl);
                        }
                    }
                }
                Block::Quote(inner)
                | Block::Center(inner)
                | Block::FlushLeft(inner)
                | Block::Abstract(inner) => {
                    if let Some(rtl) = self.blocks_probe_rtl(inner) {
                        return Some(rtl);
                    }
                }
                Block::TitlePage(items) => {
                    for item in items {
                        if let TitlePageItem::Paragraph { content, .. } = item {
                            if let Some(rtl) = self.inlines_probe_rtl(content) {
                                return Some(rtl);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn prepare_label(
        &self,
        label: &[Inline],
        size: f32,
    ) -> Result<Option<PreparedLabel>, LatexError> {
        if label.is_empty() {
            return Ok(None);
        }
        let (tokens, _rtl) = self.build_tokens(label, size)?;
        if tokens.is_empty() {
            return Ok(None);
        }
        let mut lines = self.wrap_tokens(tokens, LABEL_LINE_LIMIT, size, 0.0)?;
        let Some(line) = lines.drain(..).next() else {
            return Ok(None);
        };
        let width = line.width;
        Ok(Some(PreparedLabel { line, width }))
    }

    fn prepare_label_text(
        &self,
        text: &str,
        style: TextStyle,
        size: f32,
    ) -> Result<Option<PreparedLabel>, LatexError> {
        let inlines = [Inline::Text {
            text: text.to_owned(),
            style,
        }];
        self.prepare_label(&inlines, size)
    }

    fn render_list(
        &mut self,
        kind: ListKind,
        items: &[ListItem],
        frame: Frame,
    ) -> Result<(), LatexError> {
        let mut labels: Vec<Option<PreparedLabel>> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let label = match (&item.label, kind) {
                (Some(inlines), _) => self.prepare_label(inlines, self.body_size())?,
                (None, ListKind::Itemize) => {
                    let bullet = self.bullet_glyph();
                    self.prepare_label_text(bullet, TextStyle::default(), self.body_size())?
                }
                (None, ListKind::Enumerate) => {
                    let text = format!("{}.", index.saturating_add(1));
                    self.prepare_label_text(&text, TextStyle::default(), self.body_size())?
                }
                (None, ListKind::Description) => None,
            };
            labels.push(label);
        }
        let mut rtl = false;
        for item in items {
            if let Some(direction) = self.blocks_probe_rtl(&item.blocks) {
                rtl = direction;
                break;
            }
        }
        let max_label_width = labels
            .iter()
            .filter_map(|label| label.as_ref())
            .map(|label| label.width)
            .fold(0.0_f32, f32::max);
        let max_hanging = (frame.width * 0.45).max(LIST_MIN_HANGING);
        let hanging = (max_label_width + LIST_LABEL_GAP + 7.0)
            .clamp(LIST_MIN_HANGING, max_hanging)
            .min((frame.width * 0.6).max(LIST_MIN_HANGING));
        let text_frame = if rtl {
            Frame {
                left: frame.left,
                width: (frame.width - hanging).max(40.0),
            }
        } else {
            Frame {
                left: frame.left + hanging,
                width: (frame.width - hanging).max(40.0),
            }
        };
        let placement = LabelPlacement {
            rtl,
            list_left: frame.left,
            list_right: frame.left + frame.width,
            hanging,
        };

        self.indent_next = false;
        for (index, item) in items.iter().enumerate() {
            check_cancel(self.cancel)?;
            self.indent_next = false;
            let label = labels.get(index).and_then(|label| label.as_ref());
            self.render_list_item(&item.blocks, text_frame, label, placement)?;
            self.space(0.22 * self.body_size());
            self.indent_next = false;
        }
        self.indent_next = false;
        self.space(0.45 * self.body_size());
        Ok(())
    }

    fn render_list_item(
        &mut self,
        blocks: &[Block],
        text_frame: Frame,
        label: Option<&PreparedLabel>,
        placement: LabelPlacement,
    ) -> Result<(), LatexError> {
        if let Some((Block::Paragraph { content, no_indent }, rest)) = blocks.split_first() {
            self.render_paragraph_labeled(content, *no_indent, text_frame, label, placement)?;
            for block in rest {
                check_cancel(self.cancel)?;
                self.render_block(block, text_frame)?;
            }
            return Ok(());
        }
        if let Some(label) = label {
            self.render_label_only(label, placement)?;
        }
        self.render_blocks(blocks, text_frame)?;
        Ok(())
    }

    fn render_label_only(
        &mut self,
        label: &PreparedLabel,
        placement: LabelPlacement,
    ) -> Result<(), LatexError> {
        let line = finish_line(Vec::new(), false, true, self.body_size());
        self.ensure_space(line.advance)?;
        let baseline = self.y - line.ascent;
        let mut ops = Vec::new();
        let x = placement.label_left(label.width);
        let style = LineStyle {
            rtl: false,
            center: false,
            justify: false,
            first_indent: 0.0,
        };
        self.emit_line(
            &label.line,
            x,
            label.width,
            style,
            self.body_size(),
            baseline,
            &mut ops,
        );
        self.current.ops.extend(ops);
        self.y = baseline - line.depth - LINE_GAP * self.body_size();
        Ok(())
    }

    fn line_region(is_first: bool, left: f32, width: f32, style: LineStyle) -> (f32, f32) {
        let indent = if is_first && !style.center {
            style.first_indent.clamp(0.0, width * 0.5)
        } else {
            0.0
        };
        if style.rtl && !style.center {
            (left, (width - indent).max(1.0))
        } else {
            (left + indent, (width - indent).max(1.0))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_one_line(
        &mut self,
        line: &Line,
        is_first: bool,
        left: f32,
        width: f32,
        style: LineStyle,
        size: f32,
        label: Option<(&PreparedLabel, LabelPlacement)>,
    ) -> Result<(), LatexError> {
        check_cancel(self.cancel)?;
        self.ensure_space(line.advance)?;
        let (region_left, region_width) = Self::line_region(is_first, left, width, style);
        let baseline = self.y - line.ascent;
        let mut ops = Vec::new();
        if let Some((label, placement)) = label {
            let label_left = placement.label_left(label.width);
            let label_style = LineStyle {
                rtl: false,
                center: false,
                justify: false,
                first_indent: 0.0,
            };
            self.emit_line(
                &label.line,
                label_left,
                label.width,
                label_style,
                size,
                baseline,
                &mut ops,
            );
        }
        self.emit_line(
            line,
            region_left,
            region_width,
            style,
            size,
            baseline,
            &mut ops,
        );
        self.current.ops.extend(ops);
        self.y = baseline - line.depth - LINE_GAP * size;
        Ok(())
    }

    fn draw_lines(
        &mut self,
        lines: &[Line],
        left: f32,
        width: f32,
        style: LineStyle,
        size: f32,
    ) -> Result<(), LatexError> {
        for (index, line) in lines.iter().enumerate() {
            self.draw_one_line(line, index == 0, left, width, style, size, None)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_line(
        &self,
        line: &Line,
        left: f32,
        width: f32,
        style: LineStyle,
        size: f32,
        baseline: f32,
        out: &mut Vec<DrawOp>,
    ) {
        let mut extra_per_space = 0.0_f32;
        if style.justify
            && !style.center
            && !line.forced_break
            && !line.is_last
            && line.space_count > 0
            && line.width + 0.01 < width
        {
            let extra = (width - line.width) / line.space_count as f32;
            extra_per_space = extra.min(2.0 * size);
        }
        let total_extra = extra_per_space * line.space_count as f32;
        let origin_left = if style.center {
            left + ((width - line.width) / 2.0).max(0.0)
        } else if style.rtl {
            left + (width - (line.width + total_extra)).max(0.0)
        } else {
            left
        };
        let mut extra_accum = 0.0_f32;
        for placed in &line.items {
            extra_accum += extra_per_space * placed.space_units as f32;
            let x = origin_left + placed.x + extra_accum;
            match &placed.item {
                VisualItem::Word(layout) => {
                    self.emit_word_ops(layout, size, x, baseline, out);
                }
                VisualItem::Math(bx) => {
                    append_ops_translated(&bx.ops, x, baseline, out);
                }
            }
        }
    }

    fn render_display_math(&mut self, block: &MathBlock, frame: Frame) -> Result<(), LatexError> {
        if block.is_empty() {
            return Ok(());
        }
        let size = self.display_size();
        let style = MathStyle {
            level: StyleLevel::Display,
            size,
            alphabet: super::ast::MathAlphabet::Italic,
        };

        // Equation numbers are assigned up front so the space reserved for
        // tags is known before rows are scaled to fit.
        let mut numbers: Vec<Option<u32>> = Vec::new();
        for _ in &block.rows {
            if block.numbered {
                self.equation_counter = self.equation_counter.saturating_add(1);
                numbers.push(Some(self.equation_counter));
            } else {
                numbers.push(None);
            }
        }

        let mut rows: Vec<MathBox> = Vec::new();
        match block.layout {
            DisplayLayout::Single | DisplayLayout::Gather => {
                for row in &block.rows {
                    let cells = row.first().map(Vec::as_slice).unwrap_or(&[]);
                    let bx = layout_math_list(self.fonts, cells, style, self.cancel)?;
                    rows.push(bx);
                }
            }
            DisplayLayout::Align => {
                let ncols = block.rows.iter().map(Vec::len).max().unwrap_or(0);
                if ncols == 0 {
                    self.indent_next = false;
                    return Ok(());
                }
                let gap_small = 0.35 * size;
                let gap_big = 1.8 * size;
                let gap_before = |col: usize| -> f32 {
                    if col == 0 {
                        0.0
                    } else if col % 2 == 1 {
                        gap_small
                    } else {
                        gap_big
                    }
                };
                let mut laid: Vec<Vec<MathBox>> = Vec::new();
                for row in &block.rows {
                    let mut cells = Vec::new();
                    for cell in row {
                        cells.push(layout_math_list(self.fonts, cell, style, self.cancel)?);
                    }
                    laid.push(cells);
                }
                let mut col_widths = vec![0.0_f32; ncols];
                for cells in &laid {
                    for (col, cell) in cells.iter().enumerate() {
                        if let Some(slot) = col_widths.get_mut(col) {
                            *slot = slot.max(cell.width);
                        }
                    }
                }
                for cells in laid {
                    let mut row_box = MathBox::empty();
                    let mut col_x = 0.0_f32;
                    for col in 0..ncols {
                        let col_width = col_widths.get(col).copied().unwrap_or(0.0);
                        if col > 0 {
                            col_x += gap_before(col);
                        }
                        if let Some(cell) = cells.get(col) {
                            let offset = if col % 2 == 1 {
                                col_width - cell.width
                            } else {
                                0.0
                            };
                            row_box.height = row_box.height.max(cell.height);
                            row_box.depth = row_box.depth.max(cell.depth);
                            append_ops_translated(&cell.ops, col_x + offset, 0.0, &mut row_box.ops);
                        }
                        col_x += col_width;
                    }
                    row_box.width = col_x;
                    row_box.class = AtomClass::Ord;
                    rows.push(row_box);
                }
            }
        }

        let tag_texts: Vec<Option<String>> = numbers
            .iter()
            .map(|number| number.map(|value| format!("({value})")))
            .collect();
        let mut max_tag_width = 0.0_f32;
        for tag in tag_texts.iter().flatten() {
            max_tag_width = max_tag_width.max(self.text_width(tag, size)?);
        }
        let reserve = if max_tag_width > 0.0 {
            max_tag_width + 10.0
        } else {
            0.0
        };
        let avail = (frame.width - reserve).max(40.0);
        let max_row_width = rows.iter().map(|row| row.width).fold(0.0_f32, f32::max);
        if max_row_width > avail {
            let factor = avail / max_row_width;
            if !(factor.is_finite() && factor >= 0.4) {
                return Err(LatexError::layout_limit(
                    "a display formula is too wide to fit on the page",
                ));
            }
            for row in &mut rows {
                row.scale(factor);
            }
        }

        let row_gap = 0.45 * size;
        let total_height: f32 = rows.iter().map(|row| row.height + row.depth).sum::<f32>()
            + row_gap * rows.len().saturating_sub(1) as f32;
        if total_height > self.content_height() {
            return Err(LatexError::layout_limit(
                "a display formula is taller than the printable page",
            ));
        }
        let margin = 0.55 * size;
        self.space(margin);
        self.ensure_space(total_height + margin)?;

        let mut top = self.y;
        for (index, row) in rows.iter().enumerate() {
            check_cancel(self.cancel)?;
            let baseline = top - row.height;
            let left = frame.left + (avail - row.width) / 2.0;
            let mut ops = Vec::new();
            append_ops_translated(&row.ops, left, baseline, &mut ops);
            if let Some(Some(tag)) = tag_texts.get(index) {
                let tag_width = self.text_width(tag, size)?;
                let tag_x = frame.left + frame.width - tag_width;
                self.append_text_run(tag, TextStyle::default(), size, tag_x, baseline, &mut ops)?;
            }
            self.current.ops.extend(ops);
            top = baseline - row.depth - row_gap;
        }
        self.y = top + row_gap;
        self.space(margin);
        self.indent_next = false;
        Ok(())
    }

    fn emit_dot_leader(
        &self,
        start: f32,
        end: f32,
        size: f32,
        baseline: f32,
        out: &mut Vec<DrawOp>,
    ) -> Result<(), LatexError> {
        let span = end - start;
        if span < 0.6 * size {
            return Ok(());
        }
        let period = self.text_width(".", size)?;
        if !(period.is_finite() && period > 0.1) {
            return Ok(());
        }
        let step = period * 1.7;
        let count = ((span + period * 0.4) / step).floor().max(0.0) as usize;
        let total = count as f32 * step - (step - period);
        let mut x = start + (span - total).max(0.0) / 2.0;
        for _ in 0..count {
            self.append_text_run(".", TextStyle::default(), size, x, baseline, out)?;
            x += step;
        }
        Ok(())
    }

    fn render_toc(&mut self, frame: Frame) -> Result<(), LatexError> {
        let entries = self.toc_entries.clone();
        let pages = self.toc_pages.clone();
        if !entries.is_empty() && self.config.chaptered && !self.at_page_top() {
            self.new_page()?;
            self.indent_next = false;
        }
        self.render_entry_list(frame, &entries, pages.as_deref(), "Contents", "المحتويات")
    }

    fn render_list_of_tables(&mut self, frame: Frame) -> Result<(), LatexError> {
        if self.table_captions.is_empty() {
            return Ok(());
        }
        if self.config.chaptered && !self.at_page_top() {
            self.new_page()?;
            self.indent_next = false;
        }
        let rtl = self
            .table_captions
            .iter()
            .find_map(|caption| self.inlines_probe_rtl(caption))
            .unwrap_or(false);
        let label = if rtl { "جدول" } else { "Table" };
        let bold = TextStyle {
            bold: true,
            italic: false,
        };
        let mut entries: Vec<TocEntry> = Vec::with_capacity(self.table_captions.len());
        for (index, caption) in self.table_captions.iter().enumerate() {
            let mut content: Vec<Inline> = vec![Inline::Text {
                text: format!("{label} {}: ", index + 1),
                style: bold,
            }];
            content.extend(caption.iter().cloned());
            entries.push(TocEntry {
                level: 1,
                number: String::new(),
                content,
            });
        }
        let pages = self.table_pages.clone();
        self.render_entry_list(
            frame,
            &entries,
            pages.as_deref(),
            "List of Tables",
            "قائمة الجداول",
        )
    }

    fn render_entry_list(
        &mut self,
        frame: Frame,
        entries: &[TocEntry],
        pages: Option<&[u32]>,
        title_en: &str,
        title_ar: &str,
    ) -> Result<(), LatexError> {
        if entries.is_empty() {
            return Ok(());
        }
        let body = self.body_size();
        let scale = self.scale();
        let rtl = entries
            .iter()
            .find_map(|entry| self.inlines_probe_rtl(&entry.content))
            .unwrap_or(false);
        let title = if rtl { title_ar } else { title_en };
        let title_size = 16.0 * scale;
        let title_style = TextStyle {
            bold: true,
            italic: false,
        };
        let title_inlines = [Inline::Text {
            text: title.to_owned(),
            style: title_style,
        }];
        let (title_tokens, title_rtl) = self.build_tokens(&title_inlines, title_size)?;
        let title_lines = self.wrap_tokens(title_tokens, frame.width, title_size, 0.0)?;
        let title_space_after = 0.8 * body;
        let title_height: f32 = title_lines.iter().map(|line| line.advance).sum();
        self.space(0.2 * body);
        self.ensure_space(title_height + title_space_after + 1.6 * body)?;
        let title_line_style = LineStyle {
            rtl: title_rtl,
            center: false,
            justify: false,
            first_indent: 0.0,
        };
        for line in &title_lines {
            self.draw_one_line(
                line,
                false,
                frame.left,
                frame.width,
                title_line_style,
                title_size,
                None,
            )?;
        }
        self.space(title_space_after);
        let num_area = self.text_width("000", body)?;
        let gap = 0.6 * body;
        for (index, entry) in entries.iter().enumerate() {
            check_cancel(self.cancel)?;
            let page_number = pages.and_then(|pages| pages.get(index)).copied();
            let indent = f32::from(entry.level.saturating_sub(1)) * 1.8 * body;
            let content_width = (frame.width - indent).max(60.0);
            let line_width = (content_width - num_area - 2.0 * gap).max(30.0);
            let entry_bold = entry.level == 1;
            let style = TextStyle {
                bold: entry_bold,
                italic: false,
            };
            let mut inlines: Vec<Inline> = Vec::new();
            if !entry.number.is_empty() {
                inlines.push(Inline::Text {
                    text: format!("\u{2066}{}.\u{2069} ", entry.number),
                    style,
                });
            }
            for inline in &entry.content {
                inlines.push(match inline {
                    Inline::Text { text, style: s } => Inline::Text {
                        text: text.clone(),
                        style: TextStyle {
                            bold: entry_bold || s.bold,
                            italic: s.italic,
                        },
                    },
                    other => other.clone(),
                });
            }
            let (tokens, entry_rtl) = self.build_tokens(&inlines, body)?;
            let base_rtl = if self.inlines_probe_rtl(&entry.content).is_some() {
                entry_rtl
            } else {
                rtl
            };
            let lines = self.wrap_tokens(tokens, line_width, body, 0.0)?;
            if lines.is_empty() {
                continue;
            }
            let content_left = if base_rtl {
                frame.left
            } else {
                frame.left + indent
            };
            let line_style = LineStyle {
                rtl: base_rtl,
                center: false,
                justify: false,
                first_indent: 0.0,
            };
            let page_area_left = if base_rtl {
                frame.left
            } else {
                frame.left + frame.width - num_area
            };
            let last_index = lines.len().saturating_sub(1);
            for (line_index, line) in lines.iter().enumerate() {
                self.ensure_space(line.advance)?;
                let baseline = self.y - line.ascent;
                self.draw_one_line(
                    line,
                    false,
                    content_left,
                    line_width,
                    line_style,
                    body,
                    None,
                )?;
                if line_index == last_index {
                    let mut ops = Vec::new();
                    let page_text = page_number.map(|n| n.to_string()).unwrap_or_default();
                    let page_width = if page_text.is_empty() {
                        0.0
                    } else {
                        self.text_width(&page_text, body)?
                    };
                    let page_x = if base_rtl {
                        page_area_left
                    } else {
                        page_area_left + num_area - page_width
                    };
                    let (leader_start, leader_end) = if base_rtl {
                        (
                            page_x + page_width + gap,
                            content_left + line_width - line.width - gap,
                        )
                    } else {
                        (content_left + line.width + gap, page_x - gap)
                    };
                    self.emit_dot_leader(leader_start, leader_end, body, baseline, &mut ops)?;
                    if !page_text.is_empty() {
                        self.append_text_run(
                            &page_text,
                            TextStyle::default(),
                            body,
                            page_x,
                            baseline,
                            &mut ops,
                        )?;
                    }
                    self.current.ops.extend(ops);
                }
            }
            self.space(0.35 * body);
        }
        self.indent_next = false;
        Ok(())
    }

    fn measure_table_cells(
        &self,
        table: &TableBlock,
        ncols: usize,
        size: f32,
    ) -> Result<MeasuredTableCells, LatexError> {
        let mut col_widths = vec![0.0_f32; ncols];
        let mut rows = Vec::new();
        let empty: [Inline; 0] = [];
        for row in &table.rows {
            let TableRow::Cells(cells) = row else {
                continue;
            };
            let mut laid = Vec::with_capacity(ncols);
            for (col, width) in col_widths.iter_mut().enumerate() {
                let content = cells.get(col).map(Vec::as_slice).unwrap_or(&empty);
                let (tokens, cell_rtl) = self.build_tokens(content, size)?;
                let mut lines = self.wrap_tokens(tokens, LABEL_LINE_LIMIT, size, 0.0)?;
                let line = lines
                    .drain(..)
                    .next()
                    .unwrap_or_else(|| finish_line(Vec::new(), false, true, size));
                *width = width.max(line.width);
                laid.push((line, cell_rtl));
            }
            rows.push(laid);
        }
        Ok((col_widths, rows))
    }

    fn render_table(&mut self, table: &TableBlock, frame: Frame) -> Result<(), LatexError> {
        let body = self.body_size();
        let scale = self.scale();
        let ncols = table.columns.len();
        if ncols == 0
            || !table
                .rows
                .iter()
                .any(|row| matches!(row, TableRow::Cells(_)))
        {
            return Ok(());
        }
        let mut rtl_probe: Option<bool> = None;
        if let Some(caption) = &table.caption {
            rtl_probe = self.inlines_probe_rtl(caption);
        }
        if rtl_probe.is_none() {
            'outer: for row in &table.rows {
                if let TableRow::Cells(cells) = row {
                    for cell in cells {
                        if let Some(direction) = self.inlines_probe_rtl(cell) {
                            rtl_probe = Some(direction);
                            break 'outer;
                        }
                    }
                }
            }
        }
        let rtl = rtl_probe.unwrap_or(false);
        let base_tabcolsep = 6.0_f32;
        let (mut col_widths, mut cell_lines) = self.measure_table_cells(table, ncols, body)?;
        let mut cell_size = body;
        let mut tabcolsep = base_tabcolsep;
        let mut total: f32 = col_widths.iter().sum::<f32>() + 2.0 * tabcolsep * ncols as f32;
        if total > frame.width + 0.01 {
            let factor = frame.width / total;
            if !(factor.is_finite() && factor >= 0.4) {
                return Err(LatexError::layout_limit(
                    "a table is too wide to fit on the page",
                ));
            }
            for _ in 0..4 {
                let next_size = cell_size * (frame.width / total).min(1.0);
                if !(next_size.is_finite() && next_size >= body * 0.4 - 0.001) {
                    return Err(LatexError::layout_limit(
                        "a table is too wide to fit on the page",
                    ));
                }
                cell_size = next_size;
                tabcolsep = base_tabcolsep * (cell_size / body);
                let measured = self.measure_table_cells(table, ncols, cell_size)?;
                col_widths = measured.0;
                cell_lines = measured.1;
                total = col_widths.iter().sum::<f32>() + 2.0 * tabcolsep * ncols as f32;
                if total <= frame.width + 0.01 {
                    break;
                }
            }
            if total > frame.width + 0.01 {
                return Err(LatexError::layout_limit(
                    "a table is too wide to fit on the page",
                ));
            }
        }

        let mut laid_rows: Vec<TableLaid> = Vec::new();
        let mut table_height = 0.0_f32;
        let mut data_index = 0_usize;
        for row in &table.rows {
            match row {
                TableRow::Rule(rule) => {
                    let (thickness, space_before, space_after) =
                        table_rule_metrics(*rule, cell_size, scale);
                    laid_rows.push(TableLaid::Rule {
                        thickness,
                        space_before,
                        space_after,
                    });
                    table_height += space_before + thickness + space_after;
                }
                TableRow::Cells(_) => {
                    let Some(laid) = cell_lines.get(data_index) else {
                        continue;
                    };
                    let ascent = laid
                        .iter()
                        .map(|(line, _)| line.ascent)
                        .fold(TEXT_ASCENT * cell_size, f32::max);
                    let depth = laid
                        .iter()
                        .map(|(line, _)| line.depth)
                        .fold(TEXT_DESCENT * cell_size, f32::max);
                    let pad = 0.30 * cell_size;
                    laid_rows.push(TableLaid::Row {
                        data_index,
                        ascent,
                        depth,
                        pad,
                    });
                    table_height += 2.0 * pad + ascent + depth;
                    data_index += 1;
                }
            }
        }

        let mut caption_lines: Vec<Line> = Vec::new();
        let mut caption_rtl = rtl;
        if let Some(caption) = &table.caption {
            self.table_counter = self.table_counter.saturating_add(1);
            let label = if rtl { "جدول" } else { "Table" };
            let mut inlines: Vec<Inline> = vec![Inline::Text {
                text: format!("{label} {}: ", self.table_counter),
                style: TextStyle {
                    bold: true,
                    italic: false,
                },
            }];
            inlines.extend(caption.iter().cloned());
            let (tokens, direction) = self.build_tokens(&inlines, body)?;
            caption_rtl = direction;
            caption_lines = self.wrap_tokens(tokens, frame.width, body, 0.0)?;
        }
        let caption_height: f32 = caption_lines.iter().map(|line| line.advance).sum();
        let caption_gap = if caption_lines.is_empty() {
            0.0
        } else {
            0.35 * body
        };
        let total_height = caption_height + caption_gap + table_height;
        if total_height > self.content_height() + 0.01 {
            return Err(LatexError::layout_limit(
                "a table is taller than the printable page",
            ));
        }
        self.space(0.4 * body);
        self.ensure_space(total_height)?;
        if !caption_lines.is_empty() {
            self.recorded_table_pages
                .push((self.pages.len() + 1) as u32);
            let style = LineStyle {
                rtl: caption_rtl,
                center: true,
                justify: false,
                first_indent: 0.0,
            };
            for line in &caption_lines {
                self.draw_one_line(line, false, frame.left, frame.width, style, body, None)?;
            }
            self.space(caption_gap);
        }

        let start_x = frame.left + (frame.width - total).max(0.0) / 2.0;
        let mut col_left = vec![0.0_f32; ncols];
        let mut cursor_x = start_x;
        for visual in 0..ncols {
            let col = if rtl { ncols - 1 - visual } else { visual };
            col_left[col] = cursor_x;
            cursor_x += col_widths.get(col).copied().unwrap_or(0.0) + 2.0 * tabcolsep;
        }
        let mut y = self.y;
        for item in &laid_rows {
            match item {
                TableLaid::Rule {
                    thickness,
                    space_before,
                    space_after,
                } => {
                    y -= space_before;
                    self.current.ops.push(DrawOp::Rect {
                        x: start_x,
                        y: y - thickness,
                        w: total,
                        h: *thickness,
                    });
                    y -= thickness + space_after;
                }
                TableLaid::Row {
                    data_index,
                    ascent,
                    depth,
                    pad,
                } => {
                    let Some(cells) = cell_lines.get(*data_index) else {
                        continue;
                    };
                    y -= pad;
                    let baseline = y - ascent;
                    for (col, (line, _cell_rtl)) in cells.iter().enumerate() {
                        let align = table.columns.get(col).copied().unwrap_or(ColumnAlign::Left);
                        let style = match align {
                            ColumnAlign::Center => LineStyle {
                                rtl,
                                center: true,
                                justify: false,
                                first_indent: 0.0,
                            },
                            ColumnAlign::Left => LineStyle {
                                rtl,
                                center: false,
                                justify: false,
                                first_indent: 0.0,
                            },
                            ColumnAlign::Right => LineStyle {
                                rtl: !rtl,
                                center: false,
                                justify: false,
                                first_indent: 0.0,
                            },
                        };
                        let cell_x = col_left.get(col).copied().unwrap_or(frame.left) + tabcolsep;
                        let cell_width = col_widths.get(col).copied().unwrap_or(0.0);
                        let mut ops = Vec::new();
                        self.emit_line(
                            line, cell_x, cell_width, style, cell_size, baseline, &mut ops,
                        );
                        self.current.ops.extend(ops);
                    }
                    y = baseline - depth - pad;
                }
            }
        }
        self.y = y.min(self.y);
        self.space(0.5 * body);
        self.indent_next = false;
        Ok(())
    }
}

fn finish_line(mut tokens: Vec<Token>, forced_break: bool, is_last: bool, size: f32) -> Line {
    let start = tokens
        .iter()
        .position(|token| !matches!(token.kind, TokenKind::Space(_)))
        .unwrap_or(tokens.len());
    let end = tokens
        .iter()
        .rposition(|token| !matches!(token.kind, TokenKind::Space(_)))
        .map(|index| index.saturating_add(1))
        .unwrap_or(start);
    let mut visual: Vec<Token> = tokens.drain(start..end).collect();
    bidi::reorder_by_level(&mut visual, |token| token.level);

    let mut x = 0.0_f32;
    let mut gap = 0.0_f32;
    let mut units = 0u32;
    let mut space_count = 0u32;
    let mut ascent = TEXT_ASCENT * size;
    let mut depth = TEXT_DESCENT * size;
    let mut placed = Vec::new();
    for token in visual {
        match token.kind {
            TokenKind::Space(width) => {
                gap += width;
                units = units.saturating_add(1);
            }
            TokenKind::Word { layout, .. } => {
                let width = layout.width;
                let item_x = x + gap;
                space_count = space_count.saturating_add(units);
                placed.push(PlacedItem {
                    x: item_x,
                    space_units: units,
                    item: VisualItem::Word(layout),
                });
                x = item_x + width;
                gap = 0.0;
                units = 0;
            }
            TokenKind::Math(bx) => {
                ascent = ascent.max(bx.height);
                depth = depth.max(bx.depth);
                let width = bx.width;
                let item_x = x + gap;
                space_count = space_count.saturating_add(units);
                placed.push(PlacedItem {
                    x: item_x,
                    space_units: units,
                    item: VisualItem::Math(bx),
                });
                x = item_x + width;
                gap = 0.0;
                units = 0;
            }
            TokenKind::Break => {}
        }
    }
    Line {
        items: placed,
        width: x,
        ascent,
        depth,
        advance: ascent + depth + LINE_GAP * size,
        forced_break,
        is_last,
        space_count,
    }
}

fn drop_trailing_spaces(tokens: &mut Vec<Token>, cursor: &mut f32) {
    while let Some(Token {
        kind: TokenKind::Space(width),
        ..
    }) = tokens.last()
    {
        let width = *width;
        tokens.pop();
        *cursor = (*cursor - width).max(0.0);
    }
}

fn flush_word_tokens(
    cells: &mut Vec<StyledChar>,
    fonts: &Fonts,
    size: f32,
    out: &mut Vec<Token>,
) -> Result<(), LatexError> {
    if cells.is_empty() {
        return Ok(());
    }
    let level = cells.iter().map(|cell| cell.level).min().unwrap_or(0);
    let layout = bidi::layout_word(cells, fonts, size)?;
    let taken = std::mem::take(cells);
    out.push(Token {
        kind: TokenKind::Word {
            cells: taken,
            layout,
        },
        level,
    });
    Ok(())
}

//! Programmatic tests for the LaTeX-subset engine. No external files are
//! needed: every PDF is generated in memory and inspected with lopdf.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};

use super::fonts::{alphabet_char, Fonts};
use super::layout::{layout_document, DrawOp, GlyphDraw, Page};
use super::{compile_to_file, compile_to_pdf, parser, LatexError, LatexErrorCode};
use crate::latex::ast::{AtomClass, MathAlphabet};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "freya-latex-test-{}-{}-{}",
            std::process::id(),
            id,
            label
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn compile_ok(source: &str) -> Vec<u8> {
    compile_to_pdf(source, &no_cancel()).expect("source should compile")
}

fn compile_err(source: &str) -> LatexError {
    compile_to_pdf(source, &no_cancel()).expect_err("source should be rejected")
}

fn load_pdf(bytes: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(bytes).expect("generated PDF should parse")
}

fn pdf_page_count(bytes: &[u8]) -> usize {
    load_pdf(bytes).get_pages().len()
}

fn pdf_text(bytes: &[u8]) -> String {
    let document = load_pdf(bytes);
    let numbers: Vec<u32> = document.get_pages().keys().copied().collect();
    document.extract_text(&numbers).unwrap_or_default()
}

fn pdf_page_texts(bytes: &[u8]) -> Vec<String> {
    let document = load_pdf(bytes);
    let mut numbers: Vec<u32> = document.get_pages().keys().copied().collect();
    numbers.sort_unstable();
    numbers
        .into_iter()
        .map(|number| squash(&document.extract_text(&[number]).unwrap_or_default()))
        .collect()
}

/// Reads the page number that follows the dot leader after `needle`.
/// `digits` says how many digits the page number has in the test document,
/// because PDF text extraction glues following section numbers and footers
/// onto the page number with no separator.
fn toc_page_number(text: &str, needle: &str, digits: usize) -> Option<u32> {
    let start = text.find(needle)? + needle.len();
    let rest = &text[start..];
    for (index, ch) in rest.char_indices() {
        if ch == '.' && rest[index..].starts_with("...") {
            let after = &rest[index..];
            let end = after.find(|c: char| c != '.').unwrap_or(after.len());
            let number: String = after[end..].chars().take(digits).collect();
            return number.parse().ok();
        }
    }
    None
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn layout_pages(source: &str) -> Vec<Page> {
    let fonts = Fonts::load().expect("fonts");
    let document = parser::parse(source, &fonts).expect("parse");
    layout_document(&document, &fonts, &no_cancel()).expect("layout")
}

fn collect_pdf_names(object: &lopdf::Object, names: &mut Vec<Vec<u8>>) {
    match object {
        lopdf::Object::Name(name) => names.push(name.clone()),
        lopdf::Object::Array(items) => {
            for item in items {
                collect_pdf_names(item, names);
            }
        }
        lopdf::Object::Dictionary(dict) => {
            for (key, value) in dict.iter() {
                names.push(key.clone());
                collect_pdf_names(value, names);
            }
        }
        lopdf::Object::Stream(stream) => {
            for (key, value) in stream.dict.iter() {
                names.push(key.clone());
                collect_pdf_names(value, names);
            }
        }
        _ => {}
    }
}

fn assert_no_active_content(bytes: &[u8]) {
    let document = load_pdf(bytes);
    let forbidden = [
        "JavaScript",
        "JS",
        "OpenAction",
        "AA",
        "Annots",
        "URI",
        "Launch",
        "EmbeddedFile",
        "RichMedia",
        "XFA",
        "Filespec",
        "GoToR",
    ];
    // Inspect PDF objects structurally: compressed streams are arbitrary
    // bytes and can coincidentally spell a forbidden name like "/JS".
    for (id, object) in &document.objects {
        let mut names = Vec::new();
        collect_pdf_names(object, &mut names);
        for name in names {
            let name = String::from_utf8_lossy(&name);
            assert!(
                !forbidden.contains(&name.as_ref()),
                "generated PDF object {id:?} must not contain /{name}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Font coverage
// ---------------------------------------------------------------------------

#[test]
fn bundled_fonts_cover_text_and_all_math_tables() {
    let fonts = Fonts::load().expect("fonts load");

    // Every printable ASCII character must exist in Cairo for text mode.
    for cp in 0x20_u32..=0x7E {
        let ch = char::from_u32(cp).expect("ascii");
        assert!(
            fonts.text_glyph(ch).is_some(),
            "text font lacks U+{cp:04X} ({ch})"
        );
    }

    // All symbol-table entries must exist in the math font.
    let mut failures = Vec::new();
    for entry in parser::SYMBOLS {
        if fonts.math_glyph(entry.ch).is_none() {
            failures.push(format!("\\{} U+{:04X}", entry.name, entry.ch as u32));
        }
    }
    for entry in parser::GREEK {
        let mapped = if entry.italic {
            let cp = entry.ch as u32;
            if (0x03B1..=0x03C9).contains(&cp) {
                char::from_u32(0x1D6FC + (cp - 0x03B1)).unwrap_or(entry.ch)
            } else {
                entry.ch
            }
        } else {
            entry.ch
        };
        if fonts.math_glyph(mapped).is_none() {
            failures.push(format!("\\{} U+{:04X}", entry.name, mapped as u32));
        }
    }
    for entry in parser::BIG_OPS {
        if fonts.math_glyph(entry.ch).is_none() {
            failures.push(format!("\\{} U+{:04X}", entry.name, entry.ch as u32));
        }
    }
    assert!(failures.is_empty(), "missing math glyphs: {failures:?}");

    // Operators and delimiter names are plain ASCII letters/symbols.
    for cp in 0x20_u32..=0x7E {
        let ch = char::from_u32(cp).expect("ascii");
        assert!(
            fonts.math_glyph(ch).is_some(),
            "math font lacks ASCII delimiter U+{cp:04X}"
        );
    }
    for ch in [
        '\u{2016}', '\u{27E8}', '\u{27E9}', '\u{230A}', '\u{230B}', '\u{2308}', '\u{2309}',
    ] {
        assert!(
            fonts.math_glyph(ch).is_some(),
            "math font lacks delimiter U+{:04X}",
            ch as u32
        );
    }

    // All math alphabets must resolve every ASCII letter and digit.
    let alphabets = [
        MathAlphabet::Italic,
        MathAlphabet::Upright,
        MathAlphabet::Bold,
        MathAlphabet::DoubleStruck,
        MathAlphabet::Script,
        MathAlphabet::Sans,
        MathAlphabet::Mono,
    ];
    let mut alphabet_failures = Vec::new();
    for alphabet in alphabets {
        for ch in ('A'..='Z').chain('a'..='z').chain('0'..='9') {
            let mapped = alphabet_char(ch, alphabet);
            if fonts.math_glyph(mapped).is_none() {
                alphabet_failures.push(format!("{alphabet:?}:{ch}->U+{:04X}", mapped as u32));
            }
        }
    }
    assert!(
        alphabet_failures.is_empty(),
        "missing alphabet glyphs: {alphabet_failures:?}"
    );
}

// ---------------------------------------------------------------------------
// Parser errors and safety
// ---------------------------------------------------------------------------

#[test]
fn empty_and_oversized_inputs_are_rejected_with_stable_codes() {
    assert_eq!(compile_err("").code(), LatexErrorCode::EmptyInput);
    assert_eq!(compile_err("  \n\t \n").code(), LatexErrorCode::EmptyInput);
    assert_eq!(
        compile_err("% only a comment\n   ").code(),
        LatexErrorCode::EmptyInput
    );
    let big = "a".repeat(super::MAX_SOURCE_BYTES + 1);
    assert_eq!(compile_err(&big).code(), LatexErrorCode::InputTooLarge);
    // A BOM is allowed on top of the byte limit.
    let with_bom = format!("\u{feff}{}", "a".repeat(super::MAX_SOURCE_BYTES));
    assert!(compile_to_pdf(&with_bom, &no_cancel()).is_ok());
}

#[test]
fn dangerous_and_unknown_commands_are_rejected() {
    for command in [
        "\\input{x}",
        "\\include{x}",
        "\\write18{dir}",
        "\\openout1=x",
        "\\read1 to \\x",
        "\\catcode`\\@=11",
        "\\def\\x{1}",
        "\\newcommand{\\x}{1}",
        "\\renewcommand{\\x}{1}",
        "\\usepackage{amsmath}",
        "\\documentclass{article}",
        "\\usepackage{tikz}",
        "\\special{ps: x}",
        "\\directlua{os.execute('x')}",
        "\\shellescape",
        "\\unknowncommand",
    ] {
        let error = compile_err(&format!("Hello {command} world"));
        assert_eq!(
            error.code(),
            LatexErrorCode::UnsupportedCommand,
            "{command} produced {error}"
        );
    }
}

#[test]
fn errors_carry_line_and_column() {
    let error = compile_err("first line\nsecond line \\unknown");
    assert_eq!(error.code(), LatexErrorCode::UnsupportedCommand);
    assert_eq!(error.line(), Some(2));
    // Column points at the backslash of \unknown (second line, 13th char).
    assert_eq!(error.column(), Some(13));

    let error = compile_err("ok text\n\n  $x^{2$");
    assert!(
        matches!(
            error.code(),
            LatexErrorCode::UnexpectedToken | LatexErrorCode::UnbalancedMath
        ),
        "unexpected code {error:?}"
    );
    assert_eq!(error.line(), Some(3));
    assert!(error.column().is_some());

    let error = compile_err("line one\n\n\\textbf{unclosed");
    assert_eq!(error.code(), LatexErrorCode::UnbalancedGroup);
    assert_eq!(error.line(), Some(3));

    let error = compile_err("value: $\\frac{1}$");
    assert_eq!(error.code(), LatexErrorCode::MissingArgument, "{error}");
    assert_eq!(error.line(), Some(1));

    let error = compile_err("a\n\\begin{foo}x\\end{foo}");
    assert_eq!(error.code(), LatexErrorCode::UnsupportedEnvironment);
    assert_eq!(error.line(), Some(2));

    let error = compile_err("text\n$\\begin{matrix}1&2\\end{pmatrix}$");
    assert_eq!(error.code(), LatexErrorCode::UnexpectedToken);
    assert_eq!(error.line(), Some(2));

    let error = compile_err("\\begin{document}\nhello");
    assert_eq!(error.code(), LatexErrorCode::UnbalancedGroup);
    assert!(error.line().is_some());
}

#[test]
fn unsupported_scripts_and_control_characters_are_rejected() {
    for source in ["中文", "text $x + ب$ text", "text\u{0007}more"] {
        let error = compile_err(source);
        assert_eq!(
            error.code(),
            LatexErrorCode::UnsupportedCharacter,
            "{source:?} produced {error}"
        );
    }
    let error = compile_err("first\n中文");
    assert_eq!(error.line(), Some(2));
    assert_eq!(error.column(), Some(1));
}

#[test]
fn nesting_and_matrix_limits_are_enforced() {
    let deep_math = format!("${}{}$", "{".repeat(80), "}".repeat(80));
    assert_eq!(compile_err(&deep_math).code(), LatexErrorCode::TooDeep);

    let deep_text = format!("{}x{}", "\\textbf{".repeat(80), "}".repeat(80));
    assert_eq!(compile_err(&deep_text).code(), LatexErrorCode::TooDeep);

    let rows = vec!["1"; super::MAX_MATRIX_ROWS + 1].join("\\\\");
    let error = compile_err(&format!("$\\begin{{matrix}}{rows}\\end{{matrix}}$"));
    assert_eq!(error.code(), LatexErrorCode::LayoutLimit);

    let cols = vec!["1"; super::MAX_MATRIX_COLUMNS + 1].join("&");
    let error = compile_err(&format!("$\\begin{{matrix}}{cols}\\end{{matrix}}$"));
    assert_eq!(error.code(), LatexErrorCode::LayoutLimit);
}

#[test]
fn cancellation_stops_compilation_and_file_output() {
    let cancelled = AtomicBool::new(true);
    let error = compile_to_pdf("Hello $x$", &cancelled).expect_err("cancelled");
    assert_eq!(error.code(), LatexErrorCode::Cancelled);

    let dir = TempDir::new("cancel");
    let desired = dir.path().join("out.pdf");
    let error = compile_to_file("Hello $x$", &desired, &cancelled).expect_err("cancelled");
    assert_eq!(error.code(), LatexErrorCode::Cancelled);
    assert!(!desired.exists());
    assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 0);
}

// ---------------------------------------------------------------------------
// PDF structure and text content
// ---------------------------------------------------------------------------

fn squash(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

#[test]
fn minimal_pdf_is_valid_and_self_contained() {
    let bytes = compile_ok("Hello world");
    assert!(bytes.starts_with(b"%PDF-1.7"));
    assert!(bytes.windows(5).any(|window| window == b"%%EOF"));
    let document = load_pdf(&bytes);
    assert_eq!(document.get_pages().len(), 1);

    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/Cairo"));
    assert!(!raw.contains("/NotoSansMath-Regular"));
    assert!(raw.contains("/Type0"));
    assert!(raw.contains("/CIDFontType2"));
    assert!(raw.contains("/FontFile2"));
    assert!(raw.contains("/ToUnicode"));
    assert!(raw.contains("/Identity-H"));
    assert_no_active_content(&bytes);

    let extracted = squash(&pdf_text(&bytes));
    assert!(extracted.contains("Helloworld"), "text was: {extracted:?}");
    assert!(
        extracted.contains("1/1"),
        "page number missing: {extracted:?}"
    );
}

#[test]
fn math_document_embeds_both_fonts_and_extracts_symbols() {
    let source = "Energy $E = mc^2$ and $\\alpha + \\frac{1}{2}$ plus $\\sqrt{x}$.";
    let bytes = compile_ok(source);
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/Cairo"));
    assert!(raw.contains("/NotoSansMath-Regular"));
    assert_no_active_content(&bytes);
    let extracted = squash(&pdf_text(&bytes));
    for expected in ["Energy", "and", "plus", "1/1"] {
        assert!(
            extracted.contains(expected),
            "missing {expected:?} in {extracted:?}"
        );
    }
    // ToUnicode maps math glyphs back to readable Unicode characters.
    assert!(
        extracted.contains('\u{1D6FC}') || extracted.contains('\u{03B1}'),
        "alpha not mapped in extracted text: {extracted:?}"
    );
    assert!(extracted.contains("Energy"), "{extracted:?}");
}

#[test]
fn pdf_output_is_deterministic() {
    let source = "Same input $x^2 + \\frac{a}{b}$ repeated.";
    assert_eq!(compile_ok(source), compile_ok(source));
}

#[test]
fn inline_formula_layout_has_vector_structures() {
    let pages = layout_pages("$\\frac{a}{b}$");
    let has_rect = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .any(|op| matches!(op, DrawOp::Rect { .. }));
    assert!(has_rect, "fraction bar rectangle missing");

    let pages = layout_pages("$\\sqrt[3]{x} + \\sqrt{y}$");
    let stroke_count = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .filter(|op| matches!(op, DrawOp::Stroke { .. }))
        .count();
    assert!(stroke_count >= 4, "radical strokes missing: {stroke_count}");

    let pages = layout_pages("$\\dot{x} + \\ddot{y}$");
    let filled = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .filter(|op| matches!(op, DrawOp::FillPoly { .. }))
        .count();
    assert!(filled >= 3, "accent dots missing: {filled}");

    let pages = layout_pages("$\\boxed{a + b}$");
    let boxed = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .any(|op| matches!(op, DrawOp::Stroke { points, .. } if points.len() == 5));
    assert!(boxed, "boxed frame missing");

    let pages = layout_pages("$\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$");
    let scaled_delimiter = pages.iter().flat_map(|page| page.ops.iter()).any(|op| {
        matches!(
            op,
            DrawOp::Glyph(glyph) if glyph.ch == '(' && glyph.yscale > 1.05
        )
    });
    assert!(scaled_delimiter, "pmatrix delimiter was not stretched");
}

#[test]
fn matrix_is_centered_on_the_math_axis_like_tex() {
    let source =
        "\\[A^T = \\begin{pmatrix} 1 & 4 & 7 \\\\ 2 & 5 & 8 \\\\ 3 & 6 & 9 \\end{pmatrix}\\]";
    let glyphs = glyphs_for(source);
    let fonts = Fonts::load().expect("fonts");
    let visual_extent = |glyph: &GlyphDraw| -> (f32, f32) {
        let bounds = fonts
            .math
            .glyph_bounds(glyph.glyph, glyph.size)
            .expect("math glyph bounds");
        (
            glyph.y + bounds.y_max * glyph.yscale,
            glyph.y + bounds.y_min * glyph.yscale,
        )
    };
    let parens: Vec<&GlyphDraw> = glyphs
        .iter()
        .filter(|glyph| glyph.ch == '(' || glyph.ch == ')')
        .collect();
    assert_eq!(parens.len(), 2, "pmatrix should draw two delimiters");
    let (paren_top, paren_bottom) = parens.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(top, bottom), glyph| {
            let (glyph_top, glyph_bottom) = visual_extent(glyph);
            (top.min(glyph_top), bottom.max(glyph_bottom))
        },
    );
    let digits: Vec<&GlyphDraw> = glyphs
        .iter()
        .filter(|glyph| glyph.y > 60.0 && glyph.ch.is_ascii_digit())
        .collect();
    let (body_top, body_bottom) = digits.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(top, bottom), glyph| {
            let (glyph_top, glyph_bottom) = visual_extent(glyph);
            (top.min(glyph_top), bottom.max(glyph_bottom))
        },
    );
    let top_gap = paren_top - body_top;
    let bottom_gap = body_bottom - paren_bottom;
    assert!(
        (top_gap - bottom_gap).abs() < 0.03 * parens[0].size,
        "delimiter padding should be symmetric: top={top_gap} bottom={bottom_gap}"
    );
    let equals = glyphs
        .iter()
        .find(|glyph| glyph.ch == '=')
        .expect("relation glyph");
    let (equals_top, equals_bottom) = visual_extent(equals);
    let equals_center = (equals_top + equals_bottom) / 2.0;
    let matrix_center = (body_top + body_bottom) / 2.0;
    assert!(
        (equals_center - matrix_center).abs() < 0.2 * equals.size,
        "relation sign should align with the middle of the matrix: equals={equals_center} matrix={matrix_center}"
    );
}

#[test]
fn display_limits_place_scripts_above_and_below_operators() {
    let pages = layout_pages("$$\\sum_{i=1}^{n} \\frac{1}{2}$$");
    let glyphs: Vec<_> = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .filter_map(|op| match op {
            DrawOp::Glyph(glyph) => Some(glyph),
            _ => None,
        })
        .collect();
    let sum = glyphs
        .iter()
        .find(|glyph| glyph.ch == '\u{2211}')
        .expect("sum glyph");
    let italic_i = alphabet_char('i', MathAlphabet::Italic);
    let italic_n = alphabet_char('n', MathAlphabet::Italic);
    let sub = glyphs
        .iter()
        .find(|glyph| glyph.ch == italic_i)
        .expect("subscript i glyph");
    let sup = glyphs
        .iter()
        .find(|glyph| glyph.ch == italic_n)
        .expect("superscript n glyph");
    assert!(
        sub.y < sum.y,
        "subscript should be below the sum: sub={} sum={}",
        sub.y,
        sum.y
    );
    assert!(
        sup.y > sum.y + 0.15 * sum.size,
        "superscript should be above the sum: sup={} sum={}",
        sup.y,
        sum.y
    );
    let sum_center = sum.x + 0.45 * sum.size;
    assert!(
        (sub.x - sum_center).abs() < 0.8 * sum.size,
        "subscript not centered under sum: sub.x={} center={sum_center}",
        sub.x
    );
    assert!(
        (sup.x - sum_center).abs() < 0.8 * sum.size,
        "superscript not centered over sum: sup.x={} center={sum_center}",
        sup.x
    );

    // Text style keeps side scripts beside the operator, not on top of it.
    let pages = layout_pages("$\\sum_{i=1}^{n}$");
    let glyphs: Vec<_> = pages
        .iter()
        .flat_map(|page| page.ops.iter())
        .filter_map(|op| match op {
            DrawOp::Glyph(glyph) => Some(glyph),
            _ => None,
        })
        .collect();
    let sum = glyphs
        .iter()
        .find(|glyph| glyph.ch == '\u{2211}')
        .expect("sum glyph");
    let sub = glyphs
        .iter()
        .find(|glyph| glyph.ch == italic_i)
        .expect("subscript i glyph");
    assert!(
        sub.x > sum.x + 0.5 * sum.size,
        "inline subscript should sit to the side"
    );
}

#[test]
fn display_integral_limits_stack_tightly_on_the_sign() {
    let glyphs = body_glyphs("$$\\int_0^1 x^2 \\, dx = \\frac{2}{3}$$");
    let fonts = Fonts::load().expect("fonts");
    let extent = |glyph: &GlyphDraw| -> (f32, f32, f32, f32) {
        let bounds = fonts
            .math
            .glyph_bounds(glyph.glyph, glyph.size)
            .expect("math glyph bounds");
        (
            glyph.x + bounds.x_min * glyph.xscale,
            glyph.x + bounds.x_max * glyph.xscale,
            glyph.y + bounds.y_min * glyph.yscale,
            glyph.y + bounds.y_max * glyph.yscale,
        )
    };
    let integral = glyphs
        .iter()
        .find(|glyph| glyph.ch == '\u{222B}')
        .expect("integral glyph");
    let one = glyphs
        .iter()
        .find(|glyph| glyph.ch == '1')
        .expect("upper limit");
    let zero = glyphs
        .iter()
        .find(|glyph| glyph.ch == '0')
        .expect("lower limit");
    let (ix0, ix1, iy0, iy1) = extent(integral);
    let (one_x0, one_x1, one_y0, _one_y1) = extent(one);
    let (zero_x0, zero_x1, _zero_y0, zero_y1) = extent(zero);
    assert!(
        one.size < 0.6 * integral.size && zero.size < 0.6 * integral.size,
        "integral limits should be small: one={} zero={} integral={}",
        one.size,
        zero.size,
        integral.size
    );
    assert!(
        one_y0 > iy1 && zero_y1 < iy0,
        "limits should sit above and below the integral: one_bottom={one_y0} integral_top={iy1} zero_top={zero_y1} integral_bottom={iy0}"
    );
    let top_gap = one_y0 - iy1;
    let bottom_gap = iy0 - zero_y1;
    assert!(
        top_gap < 0.15 * integral.size && bottom_gap < 0.15 * integral.size,
        "limits should hug the integral: top={top_gap} bottom={bottom_gap}"
    );
    let integral_center = (ix0 + ix1) / 2.0;
    assert!(
        ((one_x0 + one_x1) / 2.0 - integral_center).abs() < 0.15 * one.size
            && ((zero_x0 + zero_x1) / 2.0 - integral_center).abs() < 0.15 * zero.size,
        "limits should be centered on the integral sign"
    );

    // Inline integrals keep compact side limits.
    let inline = body_glyphs("$\\int_0^1 x$");
    let inline_integral = inline
        .iter()
        .find(|glyph| glyph.ch == '\u{222B}')
        .expect("inline integral glyph");
    let (_, inline_right, _, _) = extent(inline_integral);
    for limit in inline
        .iter()
        .filter(|glyph| glyph.ch == '1' || glyph.ch == '0')
    {
        assert!(
            limit.x > inline_right,
            "inline integral limit should stay to the side"
        );
    }
}

#[test]
fn structured_document_compiles_and_extracts_expected_text() {
    let source = r#"
\title{My Notes}
\author{Ada Lovelace}
\date{2026}
\begin{document}
\maketitle
\section{Intro}
Hello \textbf{bold} and \emph{italic} with $a_i^2$.
\subsection{Details}
Some text with a list:
\begin{itemize}
\item First item
\item Second item with $x^2$
\end{itemize}
\begin{enumerate}
\item One
\item Two
\end{enumerate}
\section*{Unnumbered}
$$ \int_0^1 x^2 \, dx = \frac{1}{3} $$
\begin{equation}
E = mc^2
\end{equation}
\begin{align}
a &= b + c \\
x &= y
\end{align}
\begin{gather*}
p = q \\
r = s
\end{gather*}
\[ \begin{aligned} u &= v \\ w &= z \end{aligned} \]
\begin{equation*} \begin{cases} 1 & x > 0 \\ 0 & x \le 0 \end{cases} \end{equation*}
\begin{equation*} \begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix} \end{equation*}
\begin{equation*} \begin{Bmatrix} a \end{Bmatrix} \begin{vmatrix} b \end{vmatrix} \begin{Vmatrix} c \end{Vmatrix} \end{equation*}
\end{document}
"#;
    let bytes = compile_ok(source);
    let document = load_pdf(&bytes);
    assert_eq!(document.get_pages().len(), 1);
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("/NotoSansMath-Regular"));
    assert_no_active_content(&bytes);

    let extracted = squash(&pdf_text(&bytes));
    for expected in [
        "MyNotes",
        "AdaLovelace",
        "2026",
        "1.Intro",
        "1.1.Details",
        "Firstitem",
        "Seconditemwith",
        "Unnumbered",
        "(1)",
        "(2)",
        "1/1",
    ] {
        assert!(
            extracted.contains(expected),
            "missing {expected:?} in extracted text {extracted:?}"
        );
    }
}

#[test]
fn every_supported_command_renders_without_error() {
    let source = r#"
Text styles: \textbf{bold} \textit{italic} \emph{emph} \textnormal{normal}
\textrm{roman} \textsf{sans} \texttt{mono} 10\% \$ \& \_ \# \{ \} \textbackslash{} \ldots{} \LaTeX{} \TeX{}.
Escapes: \(a+b\) and line\\break.

\[
\alpha \beta \gamma \delta \epsilon \varepsilon \zeta \eta \theta \vartheta \iota \kappa \lambda \mu \nu \xi
\omicron \pi \varpi \rho \varrho \sigma \varsigma \tau \upsilon \phi \varphi \chi \psi \omega
\Gamma \Delta \Theta \Lambda \Xi \Pi \Sigma \Upsilon \Phi \Psi \Omega
\]

\[ \pm \mp \times \div \cdot \ast \star \circ \bullet \cap \cup \sqcap \sqcup \vee \wedge \setminus \]
\[ \oplus \ominus \otimes \oslash \odot \uplus \diamond \wr \dagger \ddagger \]
\[ \le \leq \ge \geq \ne \neq \equiv \approx \sim \simeq \cong \propto \ll \gg \prec \]
\[ \preceq \succ \succeq \in \notin \ni \subset \supset \subseteq \supseteq \subsetneq \]
\[ \supsetneq \sqsubseteq \sqsupseteq \doteq \asymp \models \vdash \dashv \perp \parallel \mid \nmid \]
\[ \to \rightarrow \leftarrow \gets \leftrightarrow \Rightarrow \Leftarrow \Leftrightarrow \]
\[ \mapsto \longmapsto \longrightarrow \longleftarrow \Longrightarrow \Longleftarrow \implies \iff \]
\[ \uparrow \downarrow \updownarrow \nearrow \searrow \swarrow \nwarrow \hookrightarrow \hookleftarrow \]
\[ \infty \partial \nabla \forall \exists \nexists \emptyset \aleph \hbar \ell \Re \Im \wp \]
\[ \angle \measuredangle \triangle \square \blacksquare \lozenge \diamondsuit \heartsuit \clubsuit \spadesuit \]
\[ \prime \degree \neg \top \bot \surd \flat \natural \sharp \checkmark \imath \jmath \ldots \cdots \vdots \ddots \]
\[ \arcsin \arccos \arctan \arg \cos \cosh \cot \coth \csc \deg \dim \exp \hom \ker \]
\[ \lg \ln \log \sec \sin \sinh \tan \tanh \det \gcd \inf \lim \liminf \limsup \max \min \Pr \sup \]

\[ \sum_{i=1}^{n} \prod_{j=1}^{m} \coprod \int_0^1 \iint \iiint \oint \]
\[ \bigcup \bigcap \bigsqcup \bigvee \bigwedge \bigoplus \bigotimes \bigodot \biguplus \]
\[ \lim_{x \to 0} \frac{\sin x}{x} = 1 \]

\[ \frac{a}{b} \quad \dfrac{a}{b} \quad \tfrac{a}{b} \quad \binom{n}{k} \quad \dbinom{n}{k} \quad \tbinom{n}{k} \]
\[ \sqrt{x} \quad \sqrt[3]{x} \quad \sqrt[4]{\frac{a}{b}} \quad x^2 \quad x_i \quad x_i^2 \quad x^{y^z} \quad f' \quad f'' \quad f''' \]
\[ \left( \frac{a}{b} \right) \quad \left[ x \right] \quad \left\{ y \right\} \quad \left| z \right| \quad \left\langle a \mid b \right\rangle \]
"#;
    let bytes = compile_ok(source);
    let document = load_pdf(&bytes);
    assert!(!document.get_pages().is_empty());
    let extracted = squash(&pdf_text(&bytes));
    assert!(extracted.contains("Textstyles:"), "{extracted:?}");
    assert!(extracted.contains("bold"), "{extracted:?}");
    assert_no_active_content(&bytes);
}

#[test]
fn matrices_accents_and_fonts_render() {
    let source = r#"
\[
\mathbf{A} \mathbb{R} \mathbb{N} \mathcal{L} \mathsf{S} \mathtt{T} \mathrm{d} \mathit{x}
\mathbf{123} \mathbb{1} \alpha + \mathbf{\alpha} + \beta
\]

\[
\begin{matrix} a & b \\ c & d \end{matrix} \quad
\begin{pmatrix} 1 \\ 2 \\ 3 \end{pmatrix} \quad
\begin{bmatrix} x & y \end{bmatrix} \quad
\begin{Bmatrix} 1 & 2 \\ 3 & 4 \end{Bmatrix}
\begin{vmatrix} a & b \\ c & d \end{vmatrix}
\begin{Vmatrix} a & b \\ c & d \end{Vmatrix}
\begin{cases} x & x > 0 \\ -x & x \le 0 \end{cases}
\begin{aligned} f(x) &= (x+1)^2 \\ &= x^2 + 2x + 1 \end{aligned}
\]

\[
\hat{x} \widehat{xyz} \tilde{x} \widetilde{xyz} \bar{x} \overline{AB} \underline{CD}
\vec{v} \dot{a} \ddot{a} \check{a} \breve{a} \acute{a} \grave{a}
\overset{!}{=} \underset{n \to \infty}{\lim} \stackrel{\text{def}}{=} \boxed{E = mc^2}
\]

\[
\big( \Big[ \bigg\{ \Bigg| x \big) \Big] \bigg\} \Bigg|
\left. \frac{df}{dx} \right|_{x=0}
\quad \text{for all } x \in \mathbb{R}, \quad \operatorname{rank}(A) \operatorname*{argmax}_{x}
\]
"#;
    let bytes = compile_ok(source);
    assert!(!load_pdf(&bytes).get_pages().is_empty());
    assert_no_active_content(&bytes);
}

// ---------------------------------------------------------------------------
// Pagination
// ---------------------------------------------------------------------------

#[test]
fn long_document_paginates_with_page_numbers() {
    let mut source = String::new();
    for index in 0..80 {
        source.push_str(&format!(
            "Paragraph {index}: {}\n\n",
            "lorem ipsum dolor sit amet consectetur adipiscing elit ".repeat(4)
        ));
    }
    let bytes = compile_ok(&source);
    let document = load_pdf(&bytes);
    let pages = document.get_pages().len();
    assert!(pages >= 3, "expected several pages, got {pages}");
    assert!(pages <= super::MAX_PAGES);
    let text = squash(&pdf_text(&bytes));
    for page in 1..=pages {
        let label = format!("{page}/{pages}");
        assert!(
            text.contains(&label),
            "page number {label} missing from extracted text"
        );
    }
    assert_no_active_content(&bytes);

    let manual = compile_ok("First page\\newpage Second page\\clearpage Third page");
    assert_eq!(pdf_page_count(&manual), 3);
    let text = squash(&pdf_text(&manual));
    for label in ["Firstpage", "Secondpage", "Thirdpage", "1/3", "2/3", "3/3"] {
        assert!(text.contains(label), "missing {label} in {text:?}");
    }
}

#[test]
fn oversized_blocks_fail_cleanly() {
    let wide = format!("$${}$$", vec!["x"; 400].join("+"));
    assert_eq!(compile_err(&wide).code(), LatexErrorCode::LayoutLimit);

    let inline_wide = format!("start ${}$ end", vec!["x"; 400].join("+"));
    assert_eq!(
        compile_err(&inline_wide).code(),
        LatexErrorCode::LayoutLimit
    );

    let tall = format!(
        "$$\\begin{{pmatrix}}{}\\end{{pmatrix}}$$",
        vec!["1"; super::MAX_MATRIX_ROWS].join("\\\\")
    );
    let error = compile_err(&tall);
    assert_eq!(error.code(), LatexErrorCode::LayoutLimit, "{error}");
}

// ---------------------------------------------------------------------------
// File output safety
// ---------------------------------------------------------------------------

#[test]
fn file_output_uses_unique_names_with_arabic_paths_and_leaves_originals() {
    let dir = TempDir::new("files");
    let arabic_dir = dir.path().join("مجلد مع مسافات");
    fs::create_dir_all(&arabic_dir).expect("create arabic dir");
    let source_path = arabic_dir.join("ملاحظاتي.tex");
    let source = "Energy relation $E = mc^2$.\n";
    fs::write(&source_path, source).expect("write source");
    let source_hash = fnv1a(&fs::read(&source_path).expect("read source"));

    let desired = arabic_dir.join("نتيجة نهائية.pdf");
    fs::write(&desired, b"existing original file").expect("write sentinel");

    let first = compile_to_file(source, &desired, &no_cancel()).expect("first compile");
    let second = compile_to_file(source, &desired, &no_cancel()).expect("second compile");
    assert_eq!(
        first
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some("نتيجة نهائية_1.pdf".to_owned())
    );
    assert_eq!(
        second
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some("نتيجة نهائية_2.pdf".to_owned())
    );
    assert_eq!(
        fs::read(&desired).expect("read sentinel"),
        b"existing original file",
        "existing file must not be overwritten"
    );
    assert_eq!(
        fnv1a(&fs::read(&source_path).expect("read source")),
        source_hash,
        "original source file must be unchanged"
    );
    for output in [&first, &second] {
        let bytes = fs::read(output).expect("read output");
        assert_eq!(load_pdf(&bytes).get_pages().len(), 1);
        assert_no_active_content(&bytes);
    }
    // No temporary files remain next to the outputs.
    let mut names: Vec<String> = fs::read_dir(&arabic_dir)
        .expect("list dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    let mut expected = vec![
        "ملاحظاتي.tex".to_owned(),
        "نتيجة نهائية.pdf".to_owned(),
        "نتيجة نهائية_1.pdf".to_owned(),
        "نتيجة نهائية_2.pdf".to_owned(),
    ];
    expected.sort();
    assert_eq!(names, expected);
}

#[test]
fn failed_compilation_creates_no_files_or_temp_leftovers() {
    let dir = TempDir::new("failed");
    let desired = dir.path().join("out.pdf");
    let error = compile_to_file("broken $\\frac{1}$", &desired, &no_cancel())
        .expect_err("invalid source must fail");
    assert_eq!(error.code(), LatexErrorCode::MissingArgument);
    assert_eq!(
        fs::read_dir(dir.path()).expect("list dir").count(),
        0,
        "no file or temp file may be created on failure"
    );
}

#[test]
fn all_glyphs_stay_on_the_page() {
    let source = "\\title{T} \\author{A} \\date{D} \\maketitle\n\\section{H}\nText $\\frac{a}{b} + \\sum_{i=1}^n x_i$.\n$$\\begin{pmatrix}1&2\\\\3&4\\end{pmatrix}$$\n";
    let pages = layout_pages(source);
    for page in &pages {
        for op in &page.ops {
            match op {
                DrawOp::Glyph(glyph) => {
                    assert!(glyph.x.is_finite() && glyph.y.is_finite());
                    assert!(glyph.x >= -1.0, "glyph left of page: {}", glyph.x);
                    assert!(
                        glyph.x <= super::layout::PAGE_WIDTH + 1.0,
                        "glyph right of page: {}",
                        glyph.x
                    );
                    assert!(glyph.y >= 0.0, "glyph below page: {}", glyph.y);
                    assert!(
                        glyph.y <= super::layout::PAGE_HEIGHT,
                        "glyph above page: {}",
                        glyph.y
                    );
                }
                DrawOp::Rect { x, y, w, h } => {
                    assert!(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite());
                    assert!(*y >= 0.0 && y + h <= super::layout::PAGE_HEIGHT);
                }
                DrawOp::Stroke { points, width } => {
                    assert!(width.is_finite() && *width > 0.0);
                    for (px, py) in points {
                        assert!(px.is_finite() && py.is_finite());
                        assert!(*py >= 0.0 && *py <= super::layout::PAGE_HEIGHT);
                    }
                }
                DrawOp::FillPoly { points } => {
                    for (px, py) in points {
                        assert!(px.is_finite() && py.is_finite());
                    }
                }
            }
        }
    }
}

/// Manual-check helper: writes two sample PDFs (`sample-rich.pdf` and
/// `sample-long.pdf`) into `<system temp>/freya-latex-preview`. Ignored in
/// normal runs because it writes outside the build directory.
#[test]
#[ignore = "writes preview PDFs for manual visual inspection"]
fn export_preview_samples_for_manual_check() {
    let dir = std::env::temp_dir().join("freya-latex-preview");
    fs::create_dir_all(&dir).expect("preview dir");
    let rich = r#"
\title{Sample Notes on Analysis}
\author{Ada Lovelace}
\date{2026}
\begin{document}
\maketitle
\section{Introduction}
This is a test of the offline LaTeX engine. Inline math like $E = mc^2$, $\alpha + \beta = \gamma$, and $\frac{a+b}{c}$ should wrap nicely inside a paragraph of text that is long enough to reach a second line so justification is visible.

\subsection{Operators and Limits}
\[
\sum_{i=1}^{n} \frac{1}{i^2} = \frac{\pi^2}{6}, \qquad \int_0^1 x^2 \, dx = \frac{1}{3}, \qquad \lim_{x \to 0} \frac{\sin x}{x} = 1
\]
\begin{equation}
\sqrt{x^2 + y^2} \le |x| + |y|
\end{equation}
\begin{align}
(a+b)^2 &= a^2 + 2ab + b^2 \\
(a-b)^2 &= a^2 - 2ab + b^2
\end{align}

\section{Matrices and Cases}
\[
A = \begin{pmatrix} 1 & 2 & 3 \\ 4 & 5 & 6 \\ 7 & 8 & 9 \end{pmatrix}, \qquad
B = \begin{bmatrix} a & b \\ c & d \end{bmatrix}, \qquad
f(x) = \begin{cases} x^2 & x \ge 0 \\ -x & x < 0 \end{cases}
\]
\[
\mathbf{A} \mathbb{R} \mathcal{L} \mathsf{S} \mathtt{T} \quad \hat{x} + \tilde{y} + \vec{v} + \overline{AB} + \boxed{E = mc^2}
\]

\section{Lists}
\begin{itemize}
\item First item with $\sqrt[3]{8} = 2$.
\item Second item with $\left( \frac{1}{x} \right) \to 0$.
\end{itemize}
\begin{enumerate}
\item One
\item Two
\end{enumerate}
\end{document}
"#;
    fs::write(dir.join("sample-rich.pdf"), compile_ok(rich)).expect("write rich");
    let mut long = String::from("\\section{Many Pages}\n");
    for index in 0..40 {
        long.push_str(&format!(
            "Paragraph {index}: {} Inline $x_{{{index}}}^2 + \\frac{{1}}{{{index}+1}}$.\n\n",
            "the quick brown fox jumps over the lazy dog and keeps running ".repeat(3)
        ));
    }
    fs::write(dir.join("sample-long.pdf"), compile_ok(&long)).expect("write long");

    let arabic = r#"
\title{ملاحظات في الرياضيات}
\author{أحمد}
\date{2026}
\begin{document}
\maketitle
\section{مقدمة}
هذا مستند عربي كامل مع رياضيات مثل $E = mc^2$ وأرقام 123 داخل النص. والغرض من هذا النص الطويل نسبياً هو اختبار التفاف الأسطر ومحاذاة النص العربي من اليمين إلى اليسار مع وجود كلمات إنجليزية مثل offline داخل الجملة.

\subsection{قائمة}
\begin{itemize}
\item العنصر الأول
\item العنصر الثاني مع $x^2$
\end{itemize}
\begin{description}
\item[تعريف] وصف مختصر للمصطلح.
\end{description}
\begin{quote}
النص العربي يُكتب من اليمين إلى اليسار، والرياضيات تبقى من اليسار إلى اليمين.
\end{quote}
\begin{center}
نص في المنتصف
\end{center}
\[
\text{المساحة} = \pi r^2
\]
\end{document}
"#;
    fs::write(dir.join("sample-arabic.pdf"), compile_ok(arabic)).expect("write arabic");
    fs::write(
        dir.join("sample-article.pdf"),
        compile_ok(statistics_article_source()),
    )
    .expect("write article");
    let arabic_table = r#"
\documentclass[12pt]{article}
\usepackage{booktabs}
\geometry{margin=2cm}
\title{تقرير النتائج}
\author{أحمد}
\date{\today}
\begin{document}
\maketitle
\tableofcontents
\newpage
\section{مقدمة}
هذا تقرير مختصر يعرض النتائج الرئيسية بالأرقام مع معادلة مثل $E = mc^2$.
\subsection{المنهجية}
اعتمدنا على قياسات دقيقة ومتكررة.
\section{النتائج}
\begin{table}[h]
\centering
\caption{ملخص القياسات}
\begin{tabular}{lcc}
\toprule
المتغير & المتوسط & الانحراف \\
\midrule
الطول & 172.4 & 8.1 \\
الوزن & 68.9 & 11.3 \\
\bottomrule
\end{tabular}
\end{table}
\end{document}
"#;
    fs::write(
        dir.join("sample-arabic-table.pdf"),
        compile_ok(arabic_table),
    )
    .expect("write arabic table");
    println!("preview PDFs written to {}", dir.display());
}

#[test]
fn degenerate_empty_arguments_render_without_panics() {
    let cases = [
        "$\\frac{1}{}$",
        "$\\frac{}{}$",
        "$\\sqrt{}$",
        "$\\sqrt[]{x}$",
        "$\\text{}$",
        "$\\boxed{}$",
        "$\\left( \\right)$",
        "$\\left. \\right|$",
        "$x^{}_{}$",
        "$\\begin{matrix}\\end{matrix}$",
        "$\\begin{pmatrix} & \\\\ & \\end{pmatrix}$",
        "$\\begin{cases} & \\end{cases}$",
        "$\\begin{aligned} & \\end{aligned}$",
        "$\\sum_{}^{}$",
        "$\\overset{}{}$",
        "$\\hat{}$",
        "$\\overline{}$",
        "\\begin{itemize}\\item\\end{itemize}",
        "\\begin{enumerate}\\item \\item\\end{enumerate}",
    ];
    for source in cases {
        let bytes = compile_to_pdf(source, &no_cancel())
            .unwrap_or_else(|error| panic!("{source:?} failed: {error}"));
        assert!(
            !load_pdf(&bytes).get_pages().is_empty(),
            "{source:?} produced no pages"
        );
        assert_no_active_content(&bytes);
    }

    // A missing script argument is a source error, not a crash.
    for source in [
        "$x^$",
        "$x_$",
        "$\\frac{1}$",
        "$\\sqrt[3$",
        "$\\left( x$",
        "$\\operatorname{}$",
        "$$ $$",
    ] {
        assert!(
            compile_to_pdf(source, &no_cancel()).is_err(),
            "{source:?} should be rejected"
        );
    }
}

#[test]
fn atom_classes_are_preserved_for_spacing() {
    let fonts = Fonts::load().expect("fonts");
    let document = parser::parse("$a + b = c$", &fonts).expect("parse");
    let crate::latex::ast::Block::Paragraph {
        content: inlines, ..
    } = &document.blocks[0]
    else {
        panic!("expected paragraph");
    };
    let crate::latex::ast::Inline::Math(nodes) = &inlines[0] else {
        panic!("expected math");
    };
    assert!(nodes.iter().any(|node| matches!(
        node,
        crate::latex::ast::MathNode::Symbol {
            class: AtomClass::Bin,
            ..
        }
    )));
    assert!(nodes.iter().any(|node| matches!(
        node,
        crate::latex::ast::MathNode::Symbol {
            class: AtomClass::Rel,
            ..
        }
    )));
}

// ---------------------------------------------------------------------------
// Phase 3: wider documents and Arabic / RTL support
// ---------------------------------------------------------------------------

fn glyphs_for(source: &str) -> Vec<GlyphDraw> {
    layout_pages(source)
        .into_iter()
        .flat_map(|page| page.ops)
        .filter_map(|op| match op {
            DrawOp::Glyph(glyph) => Some(glyph),
            _ => None,
        })
        .collect()
}

fn body_glyphs(source: &str) -> Vec<GlyphDraw> {
    glyphs_for(source)
        .into_iter()
        .filter(|glyph| glyph.y > 60.0)
        .collect()
}

fn is_arabic_glyph(glyph: &GlyphDraw) -> bool {
    matches!(
        glyph.ch as u32,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    )
}

fn x_of(glyphs: &[GlyphDraw], ch: char) -> f32 {
    glyphs
        .iter()
        .find(|glyph| glyph.ch == ch)
        .unwrap_or_else(|| panic!("missing glyph {ch:?}"))
        .x
}

fn min_x(glyphs: &[GlyphDraw]) -> f32 {
    glyphs
        .iter()
        .map(|glyph| glyph.x)
        .fold(f32::INFINITY, f32::min)
}

fn max_x(glyphs: &[GlyphDraw]) -> f32 {
    glyphs
        .iter()
        .map(|glyph| glyph.x)
        .fold(f32::NEG_INFINITY, f32::max)
}

/// Groups glyphs into lines by their baseline, top line first.
fn line_groups(glyphs: &[GlyphDraw]) -> Vec<Vec<GlyphDraw>> {
    let mut groups: Vec<(f32, Vec<GlyphDraw>)> = Vec::new();
    for glyph in glyphs {
        if let Some((_, group)) = groups
            .iter_mut()
            .find(|(baseline, _)| (*baseline - glyph.y).abs() < 0.5)
        {
            group.push(glyph.clone());
        } else {
            groups.push((glyph.y, vec![glyph.clone()]));
        }
    }
    groups.sort_by(|a, b| b.0.total_cmp(&a.0));
    groups.into_iter().map(|(_, group)| group).collect()
}

#[test]
fn arabic_text_is_shaped_with_rtl_visual_order() {
    let fonts = Fonts::load().expect("fonts");
    let glyphs = body_glyphs("سلام");
    let seen = glyphs
        .iter()
        .find(|glyph| glyph.ch == 'س')
        .expect("seen glyph");
    let meem = glyphs
        .iter()
        .find(|glyph| glyph.ch == 'م')
        .expect("meem glyph");
    let ligature = glyphs
        .iter()
        .find(|glyph| glyph.ch == '\u{FEFC}')
        .expect("joined lam-alef ligature");

    // The seen at the start of the word takes its initial form, and the
    // lam-alef uses the final ligature because the preceding seen joins.
    assert_eq!(
        seen.glyph,
        fonts.text_glyph('\u{FEB3}').expect("initial seen")
    );
    // Visual order is right-to-left: seen is rightmost, meem leftmost.
    assert!(
        seen.x > ligature.x && ligature.x > meem.x,
        "unexpected RTL positions: seen={} ligature={} meem={}",
        seen.x,
        ligature.x,
        meem.x
    );

    // A non-ligature word uses medial/final presentation forms too.
    let glyphs = body_glyphs("عليكم");
    let ain = glyphs
        .iter()
        .find(|glyph| glyph.ch == 'ع')
        .expect("ain glyph");
    assert_eq!(
        ain.glyph,
        fonts.text_glyph('\u{FECB}').expect("initial ain")
    );
    let meem = glyphs
        .iter()
        .find(|glyph| glyph.ch == 'م')
        .expect("final meem");
    assert_eq!(
        meem.glyph,
        fonts.text_glyph('\u{FEE2}').expect("final meem form")
    );

    // A combining mark is drawn over its base letter without advance.
    let marked = body_glyphs("بَ");
    let base = marked
        .iter()
        .find(|glyph| glyph.ch == 'ب')
        .expect("base beh");
    let mark = marked
        .iter()
        .find(|glyph| glyph.ch == '\u{064E}')
        .expect("fatha mark");
    assert!(
        mark.x > base.x - 1.0 && mark.x < base.x + base.size,
        "mark is not over its base: base={} mark={}",
        base.x,
        mark.x
    );
}

#[test]
fn presentation_forms_and_bidi_controls_are_accepted() {
    let glyphs = body_glyphs("ﺳﻼﻡ \u{200F}مرحبا\u{200F} \u{2067}abc\u{2069}");
    assert!(
        !glyphs.iter().any(|glyph| matches!(
            glyph.ch,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )),
        "invisible bidi controls must not be drawn"
    );
    // The presentation-form input was normalized and shaped, not rejected.
    assert!(glyphs.iter().any(is_arabic_glyph));
    assert!(glyphs.iter().any(|glyph| glyph.ch.is_ascii_alphabetic()));
}

#[test]
fn mixed_direction_line_orders_arabic_digits_and_math_correctly() {
    // RTL paragraph: "in front 123 behind" -> visually behind, 123, in front.
    let glyphs = body_glyphs("أمام 123 خلف");
    assert!(
        x_of(&glyphs, 'خ') < x_of(&glyphs, '1')
            && x_of(&glyphs, '1') < x_of(&glyphs, '2')
            && x_of(&glyphs, '2') < x_of(&glyphs, '3')
            && x_of(&glyphs, '3') < x_of(&glyphs, 'أ'),
        "digits must stay LTR inside the RTL line"
    );

    // An embedded formula is an isolated LTR box in the middle of the line.
    let glyphs = body_glyphs("أمام $x = 12$ خلف");
    let italic_x = alphabet_char('x', MathAlphabet::Italic);
    let xs: Vec<f32> = ['خ', italic_x, '=', '1', '2', 'أ']
        .iter()
        .map(|ch| x_of(&glyphs, *ch))
        .collect();
    assert!(
        xs.windows(2).all(|pair| pair[0] < pair[1]),
        "math isolate is out of order: {xs:?}"
    );

    // Arabic wrapped in \text{...} keeps its own RTL layout inside math.
    let source = "$\\text{عربي} + x$";
    let bytes = compile_ok(source);
    let glyphs = body_glyphs(source);
    let arabic_max = max_x(
        &glyphs
            .iter()
            .filter(|g| is_arabic_glyph(g))
            .cloned()
            .collect::<Vec<_>>(),
    );
    let plus = x_of(&glyphs, '+');
    let math_x = x_of(&glyphs, italic_x);
    assert!(
        arabic_max < plus && plus < math_x,
        "math text box order: arabic_max={arabic_max} plus={plus} x={math_x}"
    );
    let extracted = pdf_text(&bytes);
    assert!(
        extracted.contains("عربي"),
        "Arabic \\text not extractable: {extracted:?}"
    );
}

#[test]
fn arabic_headings_number_from_the_right_and_have_five_levels() {
    let source = "\\section{مقدمة}\n\\subsection{تفاصيل}\n\\subsubsection{عميق}\n\\paragraph{فقرة}\n\\subparagraph{دقيق}\n\\section{خاتمة}";
    let bytes = compile_ok(source);
    let glyphs: Vec<GlyphDraw> = glyphs_for(source)
        .into_iter()
        .filter(|glyph| glyph.y > 60.0)
        .collect();

    let sizes: Vec<i32> = glyphs
        .iter()
        .map(|glyph| (glyph.size * 10.0).round() as i32)
        .collect();
    for expected in [160, 135, 120, 115, 110] {
        assert!(sizes.contains(&expected), "missing heading size {expected}");
    }

    let top = glyphs
        .iter()
        .map(|glyph| glyph.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let first_heading: Vec<GlyphDraw> = glyphs
        .iter()
        .filter(|glyph| (glyph.y - top).abs() < 0.5)
        .cloned()
        .collect();
    let title = first_heading
        .iter()
        .find(|glyph| glyph.ch == 'م')
        .expect("Arabic heading title");
    // In RTL the number sits on the right, while "1." itself stays LTR.
    assert!(
        title.x < x_of(&first_heading, '1')
            && x_of(&first_heading, '1') < x_of(&first_heading, '.'),
        "heading number is not isolated on the right"
    );
    assert!(
        first_heading.iter().all(|glyph| glyph.bold),
        "heading and number must be bold"
    );

    let extracted = squash(&pdf_text(&bytes));
    assert!(extracted.contains("مقدمة"), "{extracted:?}");
    assert!(extracted.contains("خاتمة"), "{extracted:?}");
    assert!(extracted.contains("1."), "{extracted:?}");
    assert!(extracted.contains("1.1."), "{extracted:?}");
    assert!(extracted.contains("1.1.1."), "{extracted:?}");
    assert!(extracted.contains("1.1.1.1."), "{extracted:?}");
    assert!(extracted.contains("1.1.1.1.1."), "{extracted:?}");
    assert!(extracted.contains("2."), "{extracted:?}");
}

#[test]
fn ltr_heading_numbering_counts_and_resets_by_level() {
    let source = "\\section{One}\n\\subsection{Two}\n\\subsubsection{Three}\n\\paragraph{Four}\n\\subparagraph{Five}\n\\section{Again}\n\\subsection{Next}\n\\section*{Free}";
    let bytes = compile_ok(source);
    let extracted = squash(&pdf_text(&bytes));
    for expected in [
        "1.One",
        "1.1.Two",
        "1.1.1.Three",
        "1.1.1.1.Four",
        "1.1.1.1.1.Five",
        "2.Again",
        "2.1.Next",
        "Free",
    ] {
        assert!(
            extracted.contains(expected),
            "missing {expected:?} in {extracted:?}"
        );
    }
    assert!(!extracted.contains("2.1.1.Three"), "{extracted:?}");
}

#[test]
fn arabic_paragraph_indent_and_noindent_are_mirrored_for_rtl() {
    let glyphs = body_glyphs("بيت\n\nبيت\n\n\\noindent بيت");
    let groups = line_groups(&glyphs);
    assert_eq!(groups.len(), 3, "expected three lines: {groups:?}");
    let first = max_x(&groups[0]);
    let indented = max_x(&groups[1]);
    let suppressed = max_x(&groups[2]);
    assert!(
        (first - suppressed).abs() < 0.5,
        "\\noindent must remove the first-line indent: first={first} suppressed={suppressed}"
    );
    let indent = first - indented;
    assert!(
        (indent - 16.5).abs() < 0.5,
        "RTL first-line indent should be 16.5pt from the right, got {indent}"
    );
}

#[test]
fn rtl_wrapped_paragraph_right_aligns_lines_and_justifies_inner_lines() {
    let source = "مرحبا ".repeat(36);
    let source = source.trim_end();
    let glyphs = body_glyphs(source);
    let groups = line_groups(&glyphs);
    assert!(groups.len() >= 3, "text should wrap over several lines");
    let first = &groups[0];
    let last = groups.last().expect("last line");
    let right = |line: &[GlyphDraw]| max_x(line);
    assert!(
        (right(first) - right(last)).abs() < 0.6,
        "RTL lines must share the right edge: first={} last={}",
        right(first),
        right(last)
    );
    let left = |line: &[GlyphDraw]| min_x(line);
    assert!(
        left(first) < left(last) - 20.0,
        "short last line should not reach the left margin: first={} last={}",
        left(first),
        left(last)
    );
    for line in &groups {
        assert!(min_x(line) >= super::layout::MARGIN_X - 1.0);
        assert!(max_x(line) <= super::layout::PAGE_WIDTH - super::layout::MARGIN_X + 1.0);
    }
}

#[test]
fn rtl_and_ltr_lists_descriptions_quotes_and_centering_work() {
    // RTL bullet list: bullets sit in the right gutter, not on the left.
    let rtl_items =
        body_glyphs("\\begin{itemize}\n\\item العنصر الأول\n\\item العنصر الثاني\n\\end{itemize}");
    let bullets: Vec<GlyphDraw> = rtl_items
        .iter()
        .filter(|glyph| glyph.ch == '\u{2022}')
        .cloned()
        .collect();
    assert_eq!(bullets.len(), 2);
    let arabic: Vec<GlyphDraw> = rtl_items
        .iter()
        .filter(|glyph| is_arabic_glyph(glyph))
        .cloned()
        .collect();
    assert!(
        min_x(&bullets) > max_x(&arabic) + 1.0,
        "RTL bullets must be right of the text"
    );

    // LTR bullet list is the mirror image.
    let ltr_items = body_glyphs("\\begin{itemize}\n\\item First item\n\\end{itemize}");
    let bullet = ltr_items
        .iter()
        .find(|glyph| glyph.ch == '\u{2022}')
        .expect("bullet");
    let letters: Vec<GlyphDraw> = ltr_items
        .iter()
        .filter(|glyph| glyph.ch.is_ascii_alphabetic())
        .cloned()
        .collect();
    assert!(
        bullet.x < min_x(&letters) - 5.0,
        "LTR bullet must be left of the text"
    );

    // Description labels live in the right gutter in RTL and expand it.
    let desc = body_glyphs("\\begin{description}\n\\item[تعريف] النص\n\\end{description}");
    let label_x = x_of(&desc, 'ت');
    let body_x = x_of(&desc, 'ن');
    assert!(
        label_x > body_x + 10.0,
        "description label should sit right of the body"
    );
    assert!(!desc.iter().any(|glyph| glyph.ch == '\u{2022}'));

    // Nested enumerate starts further inside than the outer item.
    let nested = body_glyphs("\\begin{itemize}\n\\item Outer\n\\begin{enumerate}\n\\item Inner\n\\end{enumerate}\n\\end{itemize}");
    assert!(
        x_of(&nested, 'I') > x_of(&nested, 'O') + 12.0,
        "nested list should be indented"
    );

    // Quote narrows the frame on both sides.
    let quoted = body_glyphs("\\begin{quote}\nالنص المقتبس\n\\end{quote}");
    let quoted_arabic: Vec<GlyphDraw> = quoted
        .iter()
        .filter(|glyph| is_arabic_glyph(glyph))
        .cloned()
        .collect();
    let left_bound = super::layout::MARGIN_X + 24.0;
    let right_bound = super::layout::PAGE_WIDTH - super::layout::MARGIN_X - 24.0;
    assert!(min_x(&quoted_arabic) >= left_bound - 1.0);
    assert!(max_x(&quoted_arabic) <= right_bound + 1.0);
    let plain = body_glyphs("النص المقتبس");
    let plain_arabic: Vec<GlyphDraw> = plain
        .iter()
        .filter(|glyph| is_arabic_glyph(glyph))
        .cloned()
        .collect();
    assert!(
        max_x(&plain_arabic) > right_bound,
        "quote should visibly indent"
    );

    // Centered Arabic and English paragraphs sit around the page center.
    for source in [
        "\\begin{center}\nنص\n\\end{center}",
        "\\begin{center}\nHi\n\\end{center}",
    ] {
        let glyphs = body_glyphs(source);
        let letters: Vec<GlyphDraw> = glyphs
            .into_iter()
            .filter(|glyph| is_arabic_glyph(glyph) || glyph.ch.is_ascii_alphabetic())
            .collect();
        let center = (min_x(&letters) + max_x(&letters)) / 2.0;
        assert!(
            (center - super::layout::PAGE_WIDTH / 2.0).abs() < 25.0,
            "center environment is off-center: {center}"
        );
    }
}

#[test]
fn nested_blocks_and_optional_labels_compile_and_extract() {
    let source = r#"
\begin{itemize}
\item Outer
  \begin{enumerate}
  \item Inner one
  \item Inner two
  \end{enumerate}
\item[custom] Labeled
\end{itemize}
\begin{description}
\item[Term] Definition text.
\item[Second term] More text.
\end{description}
\begin{quote}
A quoted paragraph with $x^2$.
\end{quote}
\begin{center}
Centered line
\end{center}
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    let extracted = squash(&pdf_text(&bytes));
    for expected in [
        "Outer",
        "Innerone",
        "Innertwo",
        "custom",
        "Labeled",
        "Term",
        "Definitiontext.",
        "Secondterm",
        "Moretext.",
        "Aquotedparagraphwith",
        "Centeredline",
    ] {
        assert!(
            extracted.contains(expected),
            "missing {expected:?} in {extracted:?}"
        );
    }
}

#[test]
fn phase3_structures_reject_invalid_input_and_locations() {
    let cases: [(&str, LatexErrorCode); 8] = [
        (
            "\\begin{itemize} text \\end{itemize}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{itemize}\\end{itemize}",
            LatexErrorCode::UnexpectedToken,
        ),
        ("\\item stray", LatexErrorCode::UnexpectedToken),
        ("\\begin{quote}text", LatexErrorCode::UnbalancedGroup),
        (
            "\\begin{description}\\item[x\\end{description}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{itemize}\n\\item first\n\\item[second\n",
            LatexErrorCode::UnexpectedToken,
        ),
        ("$\\text{中文}$", LatexErrorCode::UnsupportedCharacter),
        (
            "\\begin{itemize}\n\\item $ب$\n\\end{itemize}",
            LatexErrorCode::UnsupportedCharacter,
        ),
    ];
    for (source, code) in cases {
        let error = compile_err(source);
        assert_eq!(error.code(), code, "{source:?} produced {error}");
    }
    let error = compile_err("\\begin{quote}\ntext\n");
    assert_eq!(error.code(), LatexErrorCode::UnbalancedGroup);
    assert!(error.line().is_some());

    let deep = format!(
        "{}x{}",
        "\\begin{quote}".repeat(80),
        "\\end{quote}".repeat(80)
    );
    assert_eq!(compile_err(&deep).code(), LatexErrorCode::TooDeep);
}

#[test]
fn long_arabic_document_paginates_stays_on_page_and_is_deterministic() {
    let mut source = String::from("\\section{مقال طويل}\n");
    for index in 0..45 {
        source.push_str(&format!(
            "فقرة {index}: {} مع $x^2 + \\frac{{1}}{{2}}$.\n\n",
            "هذا نص عربي طويل لاختبار تقسيم الصفحات والتفاف الأسطر داخل المستند ".repeat(2)
        ));
    }
    let bytes = compile_ok(&source);
    assert_eq!(
        bytes,
        compile_ok(&source),
        "Arabic output must be deterministic"
    );
    let pages = pdf_page_count(&bytes);
    assert!(pages >= 2, "document should paginate, got {pages} page(s)");
    assert_no_active_content(&bytes);
    let extracted = squash(&pdf_text(&bytes));
    assert!(
        extracted.contains(&format!("1/{pages}")),
        "missing first footer: {extracted:.120}"
    );
    assert!(
        extracted.contains(&format!("{pages}/{pages}")),
        "missing last footer: {extracted:.120}"
    );

    let layout = layout_pages(&source);
    assert_eq!(layout.len(), pages);
    for page in &layout {
        for op in &page.ops {
            match op {
                DrawOp::Glyph(glyph) => {
                    assert!(glyph.x.is_finite() && glyph.y.is_finite());
                    assert!(glyph.x >= -1.0 && glyph.x <= super::layout::PAGE_WIDTH + 1.0);
                    assert!(glyph.y >= 0.0 && glyph.y <= super::layout::PAGE_HEIGHT);
                }
                DrawOp::Rect { x, y, w, h } => {
                    assert!(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite());
                    assert!(*y >= 0.0 && y + h <= super::layout::PAGE_HEIGHT);
                }
                DrawOp::Stroke { points, width } => {
                    assert!(width.is_finite() && *width > 0.0);
                    for (px, py) in points {
                        assert!(px.is_finite() && py.is_finite());
                        assert!(*py >= 0.0 && *py <= super::layout::PAGE_HEIGHT);
                    }
                }
                DrawOp::FillPoly { points } => {
                    for (px, py) in points {
                        assert!(px.is_finite() && py.is_finite());
                    }
                }
            }
        }
    }
}

fn statistics_article_source() -> &'static str {
    r#"\documentclass[12pt,a4paper]{article}
\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{amsmath,amssymb}
\usepackage{graphicx}
\usepackage{geometry}
\usepackage{xcolor}
\usepackage{booktabs}
\usepackage{hyperref}
\geometry{margin=2.5cm}
\title{\textbf{Applied Statistics for Engineers}}
\author{Ahmed Hassan}
\date{\today}
\begin{document}
\maketitle
\tableofcontents
\newpage
\section{Introduction}
This article summarizes the key ideas of applied statistics. The sample mean is
$\bar{x} = \frac{1}{n}\sum_{i=1}^{n} x_i$ and the sample variance is
$s^2 = \frac{1}{n-1}\sum_{i=1}^{n}(x_i - \bar{x})^2$.

\section{Linear Models}
We estimate $\hat{\beta} = (X^{\top}X)^{-1}X^{\top}y$ and write the covariance
matrix as $\Sigma = \begin{pmatrix} \sigma_1^2 & 0 \\ 0 & \sigma_2^2 \end{pmatrix}$.
For two events $A \cap B \mid C$ the conditional probability applies. Let
$\alpha, \beta, \gamma, \delta$ be parameters, and note that
$\mathbf{a} \cdot \mathbf{b} = \sum_j a_j b_j$.

\subsection{Estimation}
The least squares estimator minimizes the residual sum of squares and is
consistent under standard assumptions. We also compare $\bar{x}$ and $\mu$.

\section{Results}
\begin{table}[h]
\centering
\caption{Descriptive Statistics}
\begin{tabular}{lccc}
\toprule
Variable & Mean & Std. Dev. & $N$ \\
\midrule
Height & 172.4 & 8.1 & 120 \\
Weight & 68.9 & 11.3 & 120 \\
Age & 34.2 & 9.7 & 120 \\
\bottomrule
\end{tabular}
\end{table}
The results in Table 1 show that all variables are approximately symmetric.

\section{Conclusion}
Applied statistics provides useful tools for engineers.
\end{document}
"#
}

#[test]
fn user_statistics_article_compiles_with_preamble_toc_and_table() {
    let source = statistics_article_source();
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    assert_eq!(bytes, compile_ok(source), "output must be deterministic");
    let pages = pdf_page_count(&bytes);
    assert!(pages >= 2, "article should span several pages, got {pages}");
    let extracted = squash(&pdf_text(&bytes));
    for needle in [
        "AppliedStatisticsforEngineers",
        "AhmedHassan",
        "Contents",
        "Introduction",
        "LinearModels",
        "Estimation",
        "Results",
        "Table1:DescriptiveStatistics",
        "Height",
        "172.4",
        "Conclusion",
    ] {
        assert!(
            extracted.contains(needle),
            "missing {needle:?} in extracted text: {extracted:.2000}"
        );
    }
}

#[test]
fn report_document_compiles_with_titlepage_abstract_lists_appendix_and_bibliography() {
    let source = r#"\documentclass[12pt,a4paper]{report}
\usepackage[utf8]{inputenc}
\usepackage[T1]{fontenc}
\usepackage{lmodern}
\usepackage{setspace}
\usepackage{amsmath,amssymb}
\usepackage{geometry}
\usepackage{booktabs}
\usepackage{array}
\usepackage{longtable}
\usepackage{float}
\usepackage{listings}
\usepackage{caption}
\usepackage{enumitem}
\usepackage{fancyhdr}
\usepackage{hyperref}
\geometry{margin=2.5cm}
\onehalfspacing
\hypersetup{colorlinks=true,linkcolor=blue}
\pagestyle{fancy}
\fancyhf{}
\fancyhead[L]{Short Header}
\fancyhead[R]{Statistical Report}
\fancyfoot[C]{\thepage}
\begin{document}
\begin{titlepage}
\centering
{\Large University of Science\par}
\vspace{1cm}
\vfill
{\Huge\bfseries Report Title\par}
\vfill
\begin{flushleft}
\textbf{Prepared by:} Student Name\\
\textbf{Supervisor:} Professor Name
\end{flushleft}
\end{titlepage}
\begin{abstract}
This report studies the topic.
\textbf{Keywords:} alpha, beta, gamma.
\end{abstract}
\tableofcontents
\listoftables
\listoffigures
\chapter{Introduction}
\section{Background}
Background paragraph.
\begin{table}[H]
\centering
\caption{Sample Values}
\begin{tabular}{lrr}
\toprule
Name & Value & Score\\
\midrule
Alpha & 1.5 & 10\\
Beta & 2.5 & 20\\
\bottomrule
\end{tabular}
\end{table}
\begin{equation}
\bar{x} = \frac{1}{n}\sum_{i=1}^{n} x_i
\end{equation}
\chapter{Methods}
\section{Data}
Method paragraph.
\chapter{Conclusion}
Final paragraph.
\appendix
\chapter{Extra Material}
Appendix paragraph.
\begin{thebibliography}{99}
\bibitem{ref1} Author, A. (2020). \textit{A Book}. Publisher.
\bibitem{ref2} Author, B. (2021). Another Book. Publisher.
\end{thebibliography}
\end{document}
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    assert_eq!(bytes, compile_ok(source), "output must be deterministic");
    let pages = pdf_page_texts(&bytes);
    let all = pages.join(" | ");
    for needle in [
        "UniversityofScience",
        "ReportTitle",
        "Preparedby:StudentName",
        "Supervisor:ProfessorName",
        "Abstract",
        "Keywords:alpha,beta,gamma.",
        "Contents",
        "1.Introduction",
        "1.1.Background",
        "2.Methods",
        "3.Conclusion",
        "A.ExtraMaterial",
        "ListofTables",
        "Table1:SampleValues",
        "References",
        "[1]Author,A.(2020).",
        "[2]Author,B.(2021).",
        "Appendixparagraph.",
    ] {
        assert!(
            all.contains(needle),
            "missing {needle:?} in extracted text: {all:.3000}"
        );
    }
    // Title page, abstract, contents, list of tables, one page per chapter,
    // the appendix chapter and a separate references page.
    assert_eq!(pages.len(), 9, "unexpected report pagination: {pages:#?}");
    assert!(pages[0].contains("ReportTitle"), "{}", pages[0]);
    assert!(pages[1].contains("Abstract"), "{}", pages[1]);
    let toc_page = &pages[2];
    assert!(toc_page.contains("Contents"), "{toc_page}");
    assert_eq!(toc_page_number(toc_page, "1.Introduction", 1), Some(5));
    assert_eq!(toc_page_number(toc_page, "1.1.Background", 1), Some(5));
    assert_eq!(toc_page_number(toc_page, "2.Methods", 1), Some(6));
    assert_eq!(toc_page_number(toc_page, "3.Conclusion", 1), Some(7));
    assert_eq!(toc_page_number(toc_page, "A.ExtraMaterial", 1), Some(8));
    let tables_page = &pages[3];
    assert!(tables_page.contains("ListofTables"), "{tables_page}");
    assert_eq!(
        toc_page_number(tables_page, "Table1:SampleValues", 1),
        Some(5)
    );
    assert!(pages[4].contains("1.Introduction"), "{}", pages[4]);
    assert!(pages[4].contains("Table1:SampleValues"), "{}", pages[4]);
    assert!(!pages[4].contains("2.Methods"), "{}", pages[4]);
    assert!(pages[5].contains("2.Methods"), "{}", pages[5]);
    assert!(pages[6].contains("3.Conclusion"), "{}", pages[6]);
    assert!(pages[7].contains("A.ExtraMaterial"), "{}", pages[7]);
    assert!(pages[7].contains("Appendixparagraph."), "{}", pages[7]);
    assert!(pages[8].contains("References"), "{}", pages[8]);
    assert!(pages[8].contains("[1]Author,A.(2020)."), "{}", pages[8]);
    assert!(pages[8].contains("[2]Author,B.(2021)."), "{}", pages[8]);
}

#[test]
fn preamble_options_control_font_size_and_margins() {
    let default_glyphs = body_glyphs("Hello world");
    assert!(default_glyphs
        .iter()
        .all(|glyph| (glyph.size - 11.0).abs() < 0.01));

    for (option, expected) in [("10pt", 10.0_f32), ("12pt", 12.0_f32)] {
        let source = format!(
            "\\documentclass[{option},a4paper]{{article}}\n\\begin{{document}}\nHello world\n\\end{{document}}"
        );
        let glyphs = body_glyphs(&source);
        assert!(!glyphs.is_empty());
        assert!(
            glyphs
                .iter()
                .all(|glyph| (glyph.size - expected).abs() < 0.01),
            "expected body size {expected} for {option}"
        );
    }

    let heading = body_glyphs(
        "\\documentclass[12pt]{article}\n\\begin{document}\n\\section{Scaled Heading}\n\\end{document}",
    );
    let expected_heading = 16.0 * 12.0 / 11.0;
    assert!(
        heading
            .iter()
            .any(|glyph| (glyph.size - expected_heading).abs() < 0.05),
        "section heading should scale with the 12pt base size"
    );

    let margin = 3.0 * 72.0 / 2.54;
    let margin_source = r#"\documentclass{article}
\usepackage[margin=3cm]{geometry}
\begin{document}
This paragraph is long enough to wrap over several lines so that both the left and right margins are visible in the glyph positions on the page. It keeps going with more words to be sure that wrapping happens inside the narrower text block created by the geometry settings.
\end{document}
"#;
    let glyphs = body_glyphs(margin_source);
    assert!(
        min_x(&glyphs) >= margin - 0.5,
        "left margin not applied: min x {}",
        min_x(&glyphs)
    );
    assert!(
        max_x(&glyphs) <= super::layout::PAGE_WIDTH - margin + 0.5,
        "right margin not applied: max x {}",
        max_x(&glyphs)
    );

    let asymmetric = r#"\documentclass{article}
\geometry{left=100pt,right=60pt,top=150pt,bottom=140pt}
\begin{document}
هذا نص عربي طويل بما يكفي ليلتف على عدة أسطر داخل المساحة المطبوعة الضيقة الناتجة عن إعدادات الهوامش المخصصة في المقدمة، مع بعض الكلمات الإنجليزية مثل offline لاختبار الاتجاهين.
\end{document}
"#;
    let glyphs = body_glyphs(asymmetric);
    assert!(
        min_x(&glyphs) >= 100.0 - 0.5,
        "asymmetric left margin: min x {}",
        min_x(&glyphs)
    );
    assert!(
        max_x(&glyphs) <= super::layout::PAGE_WIDTH - 60.0 + 0.5,
        "asymmetric right margin: max x {}",
        max_x(&glyphs)
    );
    let top_limit = super::layout::PAGE_HEIGHT - 150.0;
    assert!(
        glyphs.iter().all(|glyph| glyph.y <= top_limit + 0.01),
        "top margin not applied"
    );
    assert!(
        glyphs.iter().any(|glyph| glyph.y > top_limit - 30.0),
        "text should start near the configured top margin"
    );
}

#[test]
fn preamble_rejects_unknown_class_options_packages_and_geometry() {
    let cases: [(&str, LatexErrorCode); 9] = [
        (
            "\\documentclass{book}\nHello",
            LatexErrorCode::UnsupportedCommand,
        ),
        (
            "\\documentclass[landscape]{article}\nHello",
            LatexErrorCode::UnsupportedCommand,
        ),
        (
            "\\documentclass{article}\n\\documentclass{article}\nHello",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\usepackage{tikz}\nHello",
            LatexErrorCode::UnsupportedCommand,
        ),
        (
            "\\usepackage{amsmath,unknown}\nHello",
            LatexErrorCode::UnsupportedCommand,
        ),
        ("\\usepackage{}\nHello", LatexErrorCode::MissingArgument),
        (
            "\\geometry{margin=abc}\nHello",
            LatexErrorCode::UnexpectedToken,
        ),
        ("\\geometry{margin}\nHello", LatexErrorCode::UnexpectedToken),
        (
            "\\geometry{unknown=2cm}\nHello",
            LatexErrorCode::UnsupportedCommand,
        ),
    ];
    for (source, expected) in cases {
        let error = compile_err(source);
        assert_eq!(error.code(), expected, "{source:?} produced {error}");
        assert!(error.line().is_some(), "{source:?} should carry a location");
        assert!(
            error.column().is_some(),
            "{source:?} should carry a location"
        );
    }

    let error = compile_err(
        "\\documentclass{article}\n\\usepackage{tikz}\n\\begin{document}\nHello\n\\end{document}",
    );
    assert_eq!(error.code(), LatexErrorCode::UnsupportedCommand);
    assert_eq!(error.line(), Some(2));

    let error = compile_err("\\geometry{margin=8cm}\nHello");
    assert_eq!(error.code(), LatexErrorCode::UnexpectedToken);

    let error =
        compile_err("\\documentclass{article}\n\\title{}\n\\title{}\n\\documentclass{article}");
    assert_eq!(error.code(), LatexErrorCode::UnexpectedToken);
}

#[test]
fn today_expands_to_the_current_utc_date() {
    let expected = squash(&super::parser::today_text());
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    assert!(
        months.iter().any(|month| expected.starts_with(month)),
        "unexpected \\today text {expected:?}"
    );
    let year_part: String = expected
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let year: u32 = year_part.parse().expect("\\today should end with a year");
    assert!(year >= 2024, "unexpected \\today year in {expected:?}");
    assert!(
        expected.contains(','),
        "unexpected \\today text {expected:?}"
    );

    let bytes = compile_ok(
        "\\documentclass{article}\n\\date{\\today}\n\\begin{document}\n\\maketitle\nToday is \\today.\n\\end{document}",
    );
    let extracted = squash(&pdf_text(&bytes));
    assert!(
        extracted.contains(&expected),
        "expected {expected:?} in {extracted:?}"
    );
    let occurrences = extracted.matches(&expected).count();
    assert!(occurrences >= 2, "date should appear in title and body");
}

#[test]
fn table_of_contents_lists_numbered_headings_with_real_page_numbers() {
    let source = r#"\tableofcontents
\newpage
\section{Alpha}
Alpha body.
\subsection{Alpha Child}
Child body.
\newpage
\section{Beta}
Beta body.
\section*{Unnumbered Secret}
\paragraph{Deep Not Listed}
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    let pages = pdf_page_texts(&bytes);
    assert_eq!(pages.len(), 3, "expected TOC page plus two content pages");
    let toc_page = &pages[0];
    assert!(toc_page.contains("Contents"), "{toc_page}");
    assert!(toc_page.contains("Alpha"), "{toc_page}");
    assert!(toc_page.contains("AlphaChild"), "{toc_page}");
    assert!(toc_page.contains("Beta"), "{toc_page}");
    assert!(
        !toc_page.contains("UnnumberedSecret"),
        "unnumbered headings must not be listed: {toc_page}"
    );
    assert!(
        !toc_page.contains("DeepNotListed"),
        "level-4 headings must not be listed: {toc_page}"
    );
    assert_eq!(toc_page_number(toc_page, "1.Alpha", 1), Some(2));
    assert_eq!(toc_page_number(toc_page, "AlphaChild", 1), Some(2));
    assert_eq!(toc_page_number(toc_page, "2.Beta", 1), Some(3));
    assert!(pages[1].contains("1.Alpha"), "{}", pages[1]);
    assert!(pages[1].contains("1.1.AlphaChild"), "{}", pages[1]);
    assert!(!pages[1].contains("Beta"), "{}", pages[1]);
    assert!(pages[2].contains("2.Beta"), "{}", pages[2]);
}

#[test]
fn arabic_table_of_contents_uses_rtl_layout_and_real_page_numbers() {
    let source = r#"\tableofcontents
\newpage
\section{مقدمة}
نص.
\newpage
\section{النتائج}
نص.
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    let pages = pdf_page_texts(&bytes);
    assert_eq!(pages.len(), 3);
    let toc_page = &pages[0];
    assert!(toc_page.contains("المحتويات"), "{toc_page}");
    assert!(toc_page.contains("مقدمة"), "{toc_page}");
    assert!(toc_page.contains("النتائج"), "{toc_page}");
    assert_eq!(toc_page_number(toc_page, "مقدمة", 1), Some(2));
    assert_eq!(toc_page_number(toc_page, "النتائج", 1), Some(3));
    assert!(pages[1].contains("مقدمة"), "{}", pages[1]);
    assert!(pages[2].contains("النتائج"), "{}", pages[2]);

    let layout = layout_pages(source);
    let toc_glyphs: Vec<GlyphDraw> = layout[0]
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Glyph(glyph) if glyph.y > 60.0 => Some(glyph.clone()),
            _ => None,
        })
        .collect();
    let page_digits: Vec<f32> = toc_glyphs
        .iter()
        .filter(|glyph| (glyph.ch == '2' || glyph.ch == '3') && glyph.x < 200.0)
        .map(|glyph| glyph.x)
        .collect();
    assert!(
        !page_digits.is_empty() && page_digits.iter().all(|x| *x < 120.0),
        "RTL page numbers should sit on the left side: {page_digits:?}"
    );
    let section_digits = toc_glyphs
        .iter()
        .filter(|glyph| (glyph.ch == '2' || glyph.ch == '3') && glyph.x > 250.0)
        .count();
    assert!(
        section_digits >= 1,
        "RTL section numbers should sit on the right side"
    );
    let arabic_min_x = toc_glyphs
        .iter()
        .filter(|glyph| is_arabic_glyph(glyph))
        .map(|glyph| glyph.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        arabic_min_x > 250.0,
        "RTL entry text should be aligned to the right side: {arabic_min_x}"
    );
}

#[test]
fn tables_render_captions_rules_alignment_and_numbering() {
    let source = r#"\begin{document}
\begin{table}[htbp]
\centering
\caption{First Table}
\begin{tabular}{lcr}
\toprule
Left & Center & Right \\
\midrule
AAA & BBB & CCC \\
\bottomrule
\end{tabular}
\end{table}
\begin{table}
\caption{Second Table}
\begin{tabular}{cc}
1 & 2 \\
\end{tabular}
\end{table}
\end{document}
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    assert_eq!(
        bytes,
        compile_ok(source),
        "table output must be deterministic"
    );
    let extracted = squash(&pdf_text(&bytes));
    for needle in [
        "Table1:FirstTable",
        "Table2:SecondTable",
        "LeftCenterRight",
        "AAABBBCCC",
    ] {
        assert!(
            extracted.contains(needle),
            "missing {needle:?} in {extracted:?}"
        );
    }

    let glyphs = body_glyphs(source);
    let left_x = x_of(&glyphs, 'L');
    let center_x = x_of(&glyphs, 'C');
    let right_x = x_of(&glyphs, 'R');
    assert!(
        left_x < center_x && center_x < right_x,
        "l/c/r columns should be ordered left to right: {left_x}, {center_x}, {right_x}"
    );

    let rects: Vec<(f32, f32, f32, f32)> = layout_pages(source)
        .into_iter()
        .flat_map(|page| page.ops)
        .filter_map(|op| match op {
            DrawOp::Rect { x, y, w, h } => Some((x, y, w, h)),
            _ => None,
        })
        .collect();
    let mut heights: Vec<f32> = rects.iter().map(|(_, _, _, h)| *h).collect();
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    assert_eq!(rects.len(), 3, "expected top, mid and bottom rules");
    assert!((heights[0] - 0.5).abs() < 0.01, "{heights:?}");
    assert!((heights[1] - 0.8).abs() < 0.01, "{heights:?}");
    assert!((heights[2] - 0.8).abs() < 0.01, "{heights:?}");
    for (x, _, w, _) in &rects {
        assert!(*x >= 72.0 - 0.5, "rule starts outside the frame: {x}");
        assert!(
            *x + *w <= super::layout::PAGE_WIDTH - 72.0 + 0.5,
            "rule ends outside the frame"
        );
    }
}

#[test]
fn rtl_tables_mirror_columns_and_use_arabic_captions() {
    let source = r#"\begin{document}
\begin{table}[h]
\centering
\caption{ملخص}
\begin{tabular}{lcc}
\toprule
المتغير & المتوسط & الانحراف \\
\midrule
XYZ & ABC & 9 \\
\bottomrule
\end{tabular}
\end{table}
\end{document}
"#;
    let bytes = compile_ok(source);
    assert_no_active_content(&bytes);
    let extracted = squash(&pdf_text(&bytes));
    // RTL extraction lists the visual order of the caption words.
    assert!(extracted.contains("ملخص"), "{extracted:?}");
    assert!(extracted.contains("1:جدول"), "{extracted:?}");
    assert!(extracted.contains("المتغير"), "{extracted:?}");
    assert!(extracted.contains("XYZ"), "{extracted:?}");
    assert!(extracted.contains("ABC"), "{extracted:?}");

    let glyphs = body_glyphs(source);
    let first_col_x = x_of(&glyphs, 'X');
    let second_col_x = x_of(&glyphs, 'A');
    assert!(
        first_col_x > second_col_x,
        "the first logical column should be on the right in RTL tables: {first_col_x} vs {second_col_x}"
    );
}

#[test]
fn wide_tables_scale_to_fit_and_oversized_tables_are_rejected() {
    let cells = ["ColumnValue"; 8].join(" & ");
    let source = format!(
        "\\begin{{document}}\n\\begin{{table}}\n\\begin{{tabular}}{{llllllll}}\n{cells} \\\\\n\\end{{tabular}}\n\\end{{table}}\n\\end{{document}}"
    );
    let bytes = compile_ok(&source);
    assert_no_active_content(&bytes);
    assert_eq!(pdf_page_count(&bytes), 1);
    let extracted = squash(&pdf_text(&bytes));
    assert!(extracted.contains("ColumnValue"), "{extracted:?}");
    let glyphs = body_glyphs(&source);
    assert!(
        min_x(&glyphs) >= super::layout::MARGIN_X - 0.5,
        "scaled table starts outside the frame: {}",
        min_x(&glyphs)
    );
    assert!(
        max_x(&glyphs) <= super::layout::PAGE_WIDTH - super::layout::MARGIN_X + 0.5,
        "scaled table overflows the frame: {}",
        max_x(&glyphs)
    );
    let value_glyph = glyphs
        .iter()
        .find(|glyph| glyph.ch == 'V')
        .expect("table glyph V");
    assert!(
        value_glyph.size < 10.9 && value_glyph.size > 4.4,
        "wide table should shrink uniformly, got size {}",
        value_glyph.size
    );

    let too_wide = ["Supercalifragilistic"; 12].join(" & ");
    let source = format!(
        "\\begin{{document}}\n\\begin{{table}}\n\\begin{{tabular}}{{llllllllllll}}\n{too_wide} \\\\\n\\end{{tabular}}\n\\end{{table}}\n\\end{{document}}"
    );
    let error = compile_err(&source);
    assert_eq!(error.code(), LatexErrorCode::LayoutLimit, "{error}");

    let mut tall = String::from("\\begin{document}\n\\begin{table}\n\\begin{tabular}{l}\n");
    for index in 0..70 {
        tall.push_str(&format!("Row {index} \\\\\n"));
    }
    tall.push_str("\\end{tabular}\n\\end{table}\n\\end{document}");
    let error = compile_err(&tall);
    assert_eq!(error.code(), LatexErrorCode::LayoutLimit, "{error}");
}

#[test]
fn malformed_tables_are_rejected_with_clear_codes() {
    let cases: [(&str, LatexErrorCode); 11] = [
        (
            "\\begin{tabular}{l} a \\end{tabular}",
            LatexErrorCode::UnsupportedEnvironment,
        ),
        (
            "\\begin{table}\\begin{tabular}{l} a & b \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\begin{tabular}{|l|} a \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\begin{tabular}{p{2cm}} a \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\centering Hello\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\caption{Only caption}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\begin{tabular}{l}\\end{tabular}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\begin{tabular}{l} a \\\\ \\end{tabular}",
            LatexErrorCode::UnbalancedGroup,
        ),
        (
            "\\begin{table}\\caption{}\\begin{tabular}{l} a \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::MissingArgument,
        ),
        (
            "\\begin{table}[z]\\begin{tabular}{l} a \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::UnexpectedToken,
        ),
        (
            "\\begin{table}\\begin{tabular}{l} \\multicolumn{2}{c}{x} \\\\ \\end{tabular}\\end{table}",
            LatexErrorCode::UnsupportedCommand,
        ),
    ];
    for (source, expected) in cases {
        let error = compile_err(source);
        assert_eq!(error.code(), expected, "{source:?} produced {error}");
        assert!(error.line().is_some(), "{source:?} should carry a location");
    }

    let error = compile_err(
        "\\documentclass{article}\n\\begin{document}\n\\begin{table}\n\\centering\n\\caption{Bad}\n\\begin{tabular}{l}\na & b \\\\\n\\end{tabular}\n\\end{table}\n\\end{document}",
    );
    assert_eq!(error.code(), LatexErrorCode::UnexpectedToken);
    assert_eq!(error.line(), Some(7));
}

#[test]
fn phase4_cancellation_and_arabic_file_output_are_safe() {
    let cancelled = AtomicBool::new(true);
    let error = compile_to_pdf(statistics_article_source(), &cancelled).expect_err("cancelled");
    assert_eq!(error.code(), LatexErrorCode::Cancelled);

    let dir = TempDir::new("p4-arabic-files");
    let folder = dir.path().join("مجلد التقارير");
    fs::create_dir_all(&folder).expect("create arabic dir");
    let source_path = folder.join("تقرير الجدول.tex");
    let source = r#"\documentclass[12pt]{article}
\usepackage{booktabs}
\geometry{margin=2cm}
\tableofcontents
\newpage
\section{مقدمة}
هذا تقرير عربي مختصر.
\section{النتائج}
\begin{table}[h]
\centering
\caption{ملخص القياسات}
\begin{tabular}{lcc}
\toprule
المتغير & المتوسط & الانحراف \\
\midrule
الطول & 172.4 & 8.1 \\
\bottomrule
\end{tabular}
\end{table}
"#;
    fs::write(&source_path, source).expect("write source");
    let source_hash = fnv1a(&fs::read(&source_path).expect("read source"));

    let desired = folder.join("النتيجة.pdf");
    let output = compile_to_file(source, &desired, &no_cancel()).expect("compile to file");
    assert_eq!(
        output.file_name().and_then(|name| name.to_str()),
        Some("النتيجة.pdf")
    );
    assert_eq!(
        fnv1a(&fs::read(&source_path).expect("read source")),
        source_hash,
        "original Arabic source must not be modified"
    );
    let bytes = fs::read(&output).expect("read output");
    assert_no_active_content(&bytes);
    let extracted = squash(&pdf_text(&bytes));
    assert!(extracted.contains("المحتويات"), "{extracted:?}");
    assert!(extracted.contains("ملخص"), "{extracted:?}");
    assert!(extracted.contains("القياسات"), "{extracted:?}");
    assert!(extracted.contains("1:جدول"), "{extracted:?}");
    assert!(extracted.contains("الطول"), "{extracted:?}");
    assert!(extracted.contains("172.4"), "{extracted:?}");
    let names: Vec<String> = fs::read_dir(&folder)
        .expect("list dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names.len(),
        2,
        "folder should hold only source and output: {names:?}"
    );
}

#[test]
fn arabic_file_output_keeps_original_hash_and_unique_names() {
    let dir = TempDir::new("arabic-files");
    let arabic_dir = dir.path().join("مستندات عربية");
    fs::create_dir_all(&arabic_dir).expect("create arabic dir");
    let source_path = arabic_dir.join("مقال عن الرياضيات.tex");
    let source = "\\section{مقدمة}\nهذا مقال عربي يحتوي على رياضيات $x^2$ وقائمة:\n\\begin{itemize}\n\\item العنصر الأول\n\\end{itemize}\n";
    fs::write(&source_path, source).expect("write source");
    let source_hash = fnv1a(&fs::read(&source_path).expect("read source"));

    let desired = arabic_dir.join("النتيجة النهائية.pdf");
    fs::write(&desired, b"existing original file").expect("write sentinel");

    let first = compile_to_file(source, &desired, &no_cancel()).expect("first compile");
    let second = compile_to_file(source, &desired, &no_cancel()).expect("second compile");
    assert_eq!(
        first
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some("النتيجة النهائية_1.pdf".to_owned())
    );
    assert_eq!(
        second
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Some("النتيجة النهائية_2.pdf".to_owned())
    );
    assert_eq!(
        fs::read(&desired).expect("read sentinel"),
        b"existing original file",
        "existing file must not be overwritten"
    );
    assert_eq!(
        fnv1a(&fs::read(&source_path).expect("read source")),
        source_hash,
        "original Arabic source file must be unchanged"
    );
    for output in [&first, &second] {
        let bytes = fs::read(output).expect("read output");
        assert_eq!(load_pdf(&bytes).get_pages().len(), 1);
        assert_no_active_content(&bytes);
        let extracted = pdf_text(&bytes);
        assert!(extracted.contains("مقدمة"), "{extracted:?}");
        assert!(extracted.contains("العنصر"), "{extracted:?}");
    }

    let mut names: Vec<String> = fs::read_dir(&arabic_dir)
        .expect("list dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    let mut expected = vec![
        "مقال عن الرياضيات.tex".to_owned(),
        "النتيجة النهائية.pdf".to_owned(),
        "النتيجة النهائية_1.pdf".to_owned(),
        "النتيجة النهائية_2.pdf".to_owned(),
    ];
    expected.sort();
    assert_eq!(names, expected);
}

//! Vector PDF writer: embeds the bundled TrueType fonts as Type0/CIDFontType2
//! (Identity-H) and serializes pages of glyph, rectangle, and path operations.
//! The output contains no JavaScript, annotations, links, or actions.

use std::collections::BTreeMap;

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, ObjectId, Stream, StringFormat};

use super::fonts::{Font, FontKind, Fonts};
use super::layout::{DrawOp, GlyphDraw, Page, PAGE_HEIGHT, PAGE_WIDTH};
use super::{LatexError, LatexErrorCode};

/// Per-font glyph usage collected from the pages: GID -> Unicode scalar.
type GlyphMaps = BTreeMap<u16, char>;

fn pdf_error(message: impl Into<String>) -> LatexError {
    LatexError::plain(LatexErrorCode::Pdf, message)
}

fn lon(id: ObjectId) -> Object {
    Object::Reference(id)
}

fn real(value: f32) -> Object {
    Object::Real(f64::from(value))
}

pub(crate) fn build_pdf(pages: &[Page], fonts: &Fonts) -> Result<Vec<u8>, LatexError> {
    if pages.is_empty() {
        return Err(pdf_error("no pages to write"));
    }
    let mut text_glyphs: GlyphMaps = BTreeMap::new();
    let mut math_glyphs: GlyphMaps = BTreeMap::new();
    for page in pages {
        for op in &page.ops {
            if let DrawOp::Glyph(glyph) = op {
                match glyph.font {
                    FontKind::Text => {
                        text_glyphs.entry(glyph.glyph).or_insert(glyph.ch);
                    }
                    FontKind::Math => {
                        math_glyphs.entry(glyph.glyph).or_insert(glyph.ch);
                    }
                }
            }
        }
    }

    let mut document = Document::with_version("1.7");

    let pages_id = document
        .try_new_object_id()
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;
    let catalog_id = document
        .try_new_object_id()
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let mut font_refs: Vec<(FontKind, ObjectId)> = Vec::new();
    if !text_glyphs.is_empty() {
        let id = embed_font(&mut document, &fonts.text, &text_glyphs)?;
        font_refs.push((FontKind::Text, id));
    }
    if !math_glyphs.is_empty() {
        let id = embed_font(&mut document, &fonts.math, &math_glyphs)?;
        font_refs.push((FontKind::Math, id));
    }

    let mut font_resources = lopdf::Dictionary::new();
    for (kind, id) in &font_refs {
        font_resources.set(kind.resource_name(), lon(*id));
    }
    let resources_id = document
        .try_add_object(Object::Dictionary(dictionary! {
            "Font" => Object::Dictionary(font_resources),
            "ProcSet" => Object::Array(vec![
                Object::Name(b"PDF".to_vec()),
                Object::Name(b"Text".to_vec()),
            ]),
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(pages.len());
    for page in pages {
        let content = encode_page(page)?;
        let content_id = document
            .try_add_object(Object::Stream(Stream::new(
                lopdf::Dictionary::new(),
                content,
            )))
            .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;
        let page_id = document
            .try_add_object(Object::Dictionary(dictionary! {
                "Type" => Object::Name(b"Page".to_vec()),
                "Parent" => lon(pages_id),
                "MediaBox" => Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    real(PAGE_WIDTH),
                    real(PAGE_HEIGHT),
                ]),
                "Resources" => lon(resources_id),
                "Contents" => lon(content_id),
            }))
            .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;
        page_ids.push(page_id);
    }

    let count =
        i64::try_from(page_ids.len()).map_err(|_| pdf_error("page count exceeds the PDF limit"))?;
    let kids: Vec<Object> = page_ids.iter().map(|id| lon(*id)).collect();
    document.set_object(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => Object::Name(b"Pages".to_vec()),
            "Kids" => Object::Array(kids),
            "Count" => Object::Integer(count),
        }),
    );
    document.set_object(
        catalog_id,
        Object::Dictionary(dictionary! {
            "Type" => Object::Name(b"Catalog".to_vec()),
            "Pages" => lon(pages_id),
        }),
    );
    document.trailer.set("Root", lon(catalog_id));
    let info_id = document
        .try_add_object(Object::Dictionary(dictionary! {
            "Producer" => Object::String(b"PDF Toolkit (Freya) LaTeX engine".to_vec(), StringFormat::Literal),
            "Creator" => Object::String(b"Freya LaTeX engine".to_vec(), StringFormat::Literal),
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;
    document.trailer.set("Info", lon(info_id));

    document.compress();
    let mut bytes = Vec::new();
    document
        .save_to(&mut bytes)
        .map_err(|error| pdf_error(format!("failed to serialize PDF: {error}")))?;
    Ok(bytes)
}

fn embed_font(
    document: &mut Document,
    font: &Font,
    used: &GlyphMaps,
) -> Result<ObjectId, LatexError> {
    let base_name = font.ps_name().to_owned();
    let (x_min, y_min, x_max, y_max) = font.bbox_1000();
    let ascent = font.ascent_1000();
    let descent = font.descent_1000();
    let cap_height = (ascent as f32 * 0.7).round() as i64;

    let font_file_id = document
        .try_add_object(Object::Stream({
            let mut stream = Stream::new(
                dictionary! {
                    "Length1" => Object::Integer(font.bytes().len() as i64),
                },
                font.bytes().to_vec(),
            );
            stream.allows_compression = true;
            stream
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let descriptor_id = document
        .try_add_object(Object::Dictionary(dictionary! {
            "Type" => Object::Name(b"FontDescriptor".to_vec()),
            "FontName" => Object::Name(base_name.as_bytes().to_vec()),
            "Flags" => Object::Integer(4),
            "FontBBox" => Object::Array(vec![
                Object::Integer(x_min),
                Object::Integer(y_min),
                Object::Integer(x_max),
                Object::Integer(y_max),
            ]),
            "ItalicAngle" => Object::Integer(0),
            "Ascent" => Object::Integer(ascent),
            "Descent" => Object::Integer(descent),
            "CapHeight" => Object::Integer(cap_height),
            "StemV" => Object::Integer(80),
            "FontFile2" => lon(font_file_id),
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let glyph_count = font.glyph_count();
    let mut widths: Vec<Object> = Vec::with_capacity(glyph_count);
    for gid in 0..glyph_count {
        let gid_u16 =
            u16::try_from(gid).map_err(|_| pdf_error("font has more than 65535 glyphs"))?;
        widths.push(Object::Integer(font.width_1000(gid_u16)));
    }
    let w_array = Object::Array(vec![Object::Integer(0), Object::Array(widths)]);

    let cid_font_id = document
        .try_add_object(Object::Dictionary(dictionary! {
            "Type" => Object::Name(b"Font".to_vec()),
            "Subtype" => Object::Name(b"CIDFontType2".to_vec()),
            "BaseFont" => Object::Name(base_name.as_bytes().to_vec()),
            "CIDSystemInfo" => Object::Dictionary(dictionary! {
                "Registry" => Object::String(b"Adobe".to_vec(), StringFormat::Literal),
                "Ordering" => Object::String(b"Identity".to_vec(), StringFormat::Literal),
                "Supplement" => Object::Integer(0),
            }),
            "FontDescriptor" => lon(descriptor_id),
            "DW" => Object::Integer(1000),
            "W" => w_array,
            "CIDToGIDMap" => Object::Name(b"Identity".to_vec()),
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let cmap = build_to_unicode(used);
    let to_unicode_id = document
        .try_add_object(Object::Stream(Stream::new(
            lopdf::Dictionary::new(),
            cmap.into_bytes(),
        )))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;

    let type0_id = document
        .try_add_object(Object::Dictionary(dictionary! {
            "Type" => Object::Name(b"Font".to_vec()),
            "Subtype" => Object::Name(b"Type0".to_vec()),
            "BaseFont" => Object::Name(base_name.as_bytes().to_vec()),
            "Encoding" => Object::Name(b"Identity-H".to_vec()),
            "DescendantFonts" => Object::Array(vec![lon(cid_font_id)]),
            "ToUnicode" => lon(to_unicode_id),
        }))
        .map_err(|error| pdf_error(format!("could not allocate PDF object: {error}")))?;
    Ok(type0_id)
}

fn build_to_unicode(used: &GlyphMaps) -> String {
    let mut out = String::new();
    out.push_str("/CIDInit /ProcSet findresource begin\n");
    out.push_str("12 dict begin\nbegincmap\n");
    out.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    out.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    out.push_str("1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    let entries: Vec<(&u16, &char)> = used.iter().collect();
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, ch) in chunk {
            let mut utf16 = [0_u16; 2];
            let encoded = ch.encode_utf16(&mut utf16);
            let mut hex = String::new();
            for unit in encoded.iter() {
                hex.push_str(&format!("{unit:04X}"));
            }
            out.push_str(&format!("<{gid:04X}> <{hex}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\n");
    out.push_str("CMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

fn num(value: f32) -> String {
    // PDF reals with enough precision for sub-point placement.
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
        "0".to_owned()
    } else {
        let text = format!("{rounded:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn encode_glyph(glyph: &GlyphDraw, ops: &mut Vec<Operation>) {
    let shear = if glyph.italic { 0.21 } else { 0.0 };
    // The font size is applied by `Tf`; `Tm` only carries placement, the
    // synthetic oblique, and optional delimiter stretching.
    let a = glyph.xscale;
    let d = glyph.yscale;
    let c = shear;
    if glyph.bold {
        // Simulated bold: fill + stroke with a thin stroke width.
        ops.push(Operation::new(
            "w",
            vec![real((glyph.size * 0.032).max(0.25))],
        ));
    }
    ops.push(Operation::new(
        "Tr",
        vec![Object::Integer(if glyph.bold { 2 } else { 0 })],
    ));
    ops.push(Operation::new(
        "Tm",
        vec![
            real(a),
            real(0.0),
            real(c),
            real(d),
            real(glyph.x),
            real(glyph.y),
        ],
    ));
    let mut bytes = Vec::with_capacity(2);
    bytes.extend_from_slice(&glyph.glyph.to_be_bytes());
    ops.push(Operation::new(
        "Tj",
        vec![Object::String(bytes, StringFormat::Hexadecimal)],
    ));
}

fn encode_page(page: &Page) -> Result<Vec<u8>, LatexError> {
    // Default colors and stroke settings: pure black, round joins/caps.
    let mut ops: Vec<Operation> = vec![
        Operation::new("q", vec![]),
        Operation::new("g", vec![Object::Integer(0)]),
        Operation::new("G", vec![Object::Integer(0)]),
        Operation::new("J", vec![Object::Integer(1)]),
        Operation::new("j", vec![Object::Integer(1)]),
    ];

    let mut in_text = false;
    for op in &page.ops {
        match op {
            DrawOp::Glyph(glyph) => {
                if !in_text {
                    ops.push(Operation::new("BT", vec![]));
                    in_text = true;
                }
                // Font and size are set for every glyph: math and text runs
                // mix sizes (scripts, display operators, delimiters) freely.
                ops.push(Operation::new(
                    "Tf",
                    vec![
                        Object::Name(glyph.font.resource_name().as_bytes().to_vec()),
                        real(glyph.size),
                    ],
                ));
                encode_glyph(glyph, &mut ops);
            }
            DrawOp::Rect { x, y, w, h } => {
                if in_text {
                    ops.push(Operation::new("ET", vec![]));
                    in_text = false;
                }
                ops.push(Operation::new(
                    "re",
                    vec![real(*x), real(*y), real(*w), real(*h)],
                ));
                ops.push(Operation::new("f", vec![]));
            }
            DrawOp::Stroke { points, width } => {
                if in_text {
                    ops.push(Operation::new("ET", vec![]));
                    in_text = false;
                }
                if points.len() < 2 {
                    continue;
                }
                ops.push(Operation::new("w", vec![real(*width)]));
                let Some((first_x, first_y)) = points.first().copied() else {
                    continue;
                };
                ops.push(Operation::new("m", vec![real(first_x), real(first_y)]));
                for (px, py) in points.iter().skip(1) {
                    ops.push(Operation::new("l", vec![real(*px), real(*py)]));
                }
                ops.push(Operation::new("S", vec![]));
            }
            DrawOp::FillPoly { points } => {
                if in_text {
                    ops.push(Operation::new("ET", vec![]));
                    in_text = false;
                }
                if points.len() < 3 {
                    continue;
                }
                let Some((first_x, first_y)) = points.first().copied() else {
                    continue;
                };
                ops.push(Operation::new("m", vec![real(first_x), real(first_y)]));
                for (px, py) in points.iter().skip(1) {
                    ops.push(Operation::new("l", vec![real(*px), real(*py)]));
                }
                ops.push(Operation::new("h", vec![]));
                ops.push(Operation::new("f", vec![]));
            }
        }
    }
    if in_text {
        ops.push(Operation::new("ET", vec![]));
    }
    ops.push(Operation::new("Q", vec![]));
    let content = Content { operations: ops };
    content
        .encode()
        .map_err(|error| pdf_error(format!("failed to encode page content: {error}")))
}

/// Formats a number the same way as the content encoder for tests/debugging.
#[allow(dead_code)]
pub(crate) fn format_number(value: f32) -> String {
    num(value)
}

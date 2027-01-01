//! TeX-like math layout: atoms, spacing, fractions, scripts, radicals,
//! delimiters, matrices, accents, and display limits.

use std::sync::atomic::AtomicBool;

use super::{
    append_ops_translated, check_cancel, font_error, translate_op, DrawOp, GlyphDraw, MathBox,
};
use crate::latex::ast::{
    AccentKind, AtomClass, FracMode, MathNode, MathStyle, MatrixKind, StackKind, StyleLevel,
    TextStyle,
};
use crate::latex::bidi;
use crate::latex::fonts::{alphabet_char, FontKind, Fonts};
use crate::latex::LatexError;

const AXIS_RATIO: f32 = 0.25;

pub(crate) fn script_style(style: MathStyle) -> MathStyle {
    match style.level {
        StyleLevel::Display | StyleLevel::Text => MathStyle {
            level: StyleLevel::Script,
            size: style.size * 0.72,
            ..style
        },
        StyleLevel::Script => MathStyle {
            level: StyleLevel::ScriptScript,
            size: style.size * 0.6,
            ..style
        },
        StyleLevel::ScriptScript => style,
    }
}

fn text_style(style: MathStyle) -> MathStyle {
    MathStyle {
        level: StyleLevel::Text,
        ..style
    }
}

fn script_script_style(style: MathStyle) -> MathStyle {
    match style.level {
        StyleLevel::Display | StyleLevel::Text => MathStyle {
            level: StyleLevel::ScriptScript,
            size: style.size * 0.55,
            ..style
        },
        StyleLevel::Script | StyleLevel::ScriptScript => MathStyle {
            level: StyleLevel::ScriptScript,
            size: style.size * 0.75,
            ..style
        },
    }
}

/// Lays out a list of math atoms with TeX-style inter-atom spacing.
pub(crate) fn layout_math_list(
    fonts: &Fonts,
    nodes: &[MathNode],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let mut boxes: Vec<MathBox> = Vec::new();
    let mut spaces_before: Vec<f32> = Vec::new();
    let mut pending_space = 0.0_f32;
    let mut current_style = style;

    for node in nodes {
        check_cancel(cancel)?;
        match node {
            MathNode::StyleMark(level) => {
                current_style.level = *level;
                continue;
            }
            MathNode::Space(em) => {
                pending_space += *em * current_style.size;
                continue;
            }
            _ => {}
        }
        let bx = layout_node(fonts, node, current_style, cancel)?;
        spaces_before.push(pending_space);
        pending_space = 0.0;
        boxes.push(bx);
    }
    if boxes.is_empty() {
        return Ok(MathBox::empty());
    }

    let original: Vec<AtomClass> = boxes.iter().map(|b| b.class).collect();
    let mut effective = original.clone();
    for (index, class) in original.iter().enumerate() {
        if *class != AtomClass::Bin {
            continue;
        }
        // A binary operator with nothing suitable on either side is an
        // ordinary symbol (e.g. a leading minus in `-x`).
        let prev_bad = index == 0
            || effective.get(index.wrapping_sub(1)).is_none_or(|prev| {
                matches!(
                    prev,
                    AtomClass::Bin
                        | AtomClass::Op
                        | AtomClass::Rel
                        | AtomClass::Open
                        | AtomClass::Punct
                        | AtomClass::None
                )
            });
        let next_bad = original.get(index + 1).is_none_or(|next| {
            matches!(next, AtomClass::Rel | AtomClass::Close | AtomClass::Punct)
        });
        if prev_bad || next_bad {
            if let Some(slot) = effective.get_mut(index) {
                *slot = AtomClass::Ord;
            }
        }
    }

    let mut ops: Vec<DrawOp> = Vec::new();
    let mut x = 0.0_f32;
    let mut height = 0.0_f32;
    let mut depth = 0.0_f32;
    let mut prev_class: Option<AtomClass> = None;
    for (index, bx) in boxes.iter().enumerate() {
        let extra_space = spaces_before.get(index).copied().unwrap_or(0.0);
        let class = effective.get(index).copied().unwrap_or(AtomClass::Ord);
        if let Some(prev) = prev_class {
            if extra_space.abs() < 0.001 && class != AtomClass::None {
                x += spacing_em(prev, class, style.level) * style.size;
            }
        }
        x += extra_space;
        if class != AtomClass::None {
            append_ops_translated(&bx.ops, x, 0.0, &mut ops);
            height = height.max(bx.height);
            depth = depth.max(bx.depth);
        }
        x += bx.width;
        if class != AtomClass::None {
            prev_class = Some(class);
        }
    }

    let single = if boxes.len() == 1 {
        boxes.first()
    } else {
        None
    };
    let class = single.map_or(AtomClass::Ord, |bx| bx.class);
    let italic_corr = single.map_or(0.0, |bx| bx.italic_corr);
    Ok(MathBox {
        width: x,
        height,
        depth,
        ops,
        class,
        italic_corr,
    })
}

/// TeX inter-atom spacing in ems (18 mu per em).
fn spacing_em(left: AtomClass, right: AtomClass, level: StyleLevel) -> f32 {
    if matches!(level, StyleLevel::Script | StyleLevel::ScriptScript) {
        return 0.0;
    }
    use AtomClass::{Bin, Close, Inner, Op, Open, Ord, Punct, Rel};
    let thin = 3.0 / 18.0;
    let med = 4.0 / 18.0;
    let thick = 5.0 / 18.0;
    match (left, right) {
        (Ord, Bin) | (Ord, Rel) | (Ord, Inner) => thin,
        (Op, Ord) | (Op, Op) | (Op, Inner) => thin,
        (Op, Rel) => thick,
        (Bin, Ord) | (Bin, Op) | (Bin, Open) | (Bin, Inner) => med,
        (Rel, Ord) | (Rel, Op) | (Rel, Open) | (Rel, Inner) => thick,
        (Close, Op) | (Close, Bin) | (Close, Inner) => thin,
        (Close, Rel) => thick,
        (Punct, Ord)
        | (Punct, Op)
        | (Punct, Rel)
        | (Punct, Open)
        | (Punct, Close)
        | (Punct, Inner) => thin,
        (Inner, Ord)
        | (Inner, Op)
        | (Inner, Bin)
        | (Inner, Open)
        | (Inner, Close)
        | (Inner, Punct)
        | (Inner, Inner) => thin,
        (Inner, Rel) => thick,
        _ => 0.0,
    }
}

fn glyph_box(fonts: &Fonts, ch: char, size: f32, class: AtomClass) -> Result<MathBox, LatexError> {
    let font = &fonts.math;
    let gid = font
        .glyph_index(ch)
        .ok_or_else(|| font_error(format!("math font lacks U+{:04X}", ch as u32)))?;
    let advance = font.advance(gid, size);
    let (height, depth) = match font.glyph_bounds(gid, size) {
        Some(bounds) => (bounds.y_max.max(0.0), (-bounds.y_min).max(0.0)),
        None => (0.68 * size, 0.0),
    };
    Ok(MathBox {
        width: advance,
        height,
        depth,
        ops: vec![DrawOp::Glyph(GlyphDraw {
            font: FontKind::Math,
            glyph: gid,
            ch,
            size,
            x: 0.0,
            y: 0.0,
            bold: false,
            italic: false,
            xscale: 1.0,
            yscale: 1.0,
        })],
        class,
        italic_corr: 0.0,
    })
}

fn text_box(fonts: &Fonts, text: &str, size: f32, class: AtomClass) -> Result<MathBox, LatexError> {
    let font = &fonts.text;
    let layout = bidi::layout_plain_text(text, TextStyle::default(), fonts, size)?;
    let mut ops = Vec::new();
    let mut height = 0.0_f32;
    let mut depth = 0.0_f32;
    let mut any_bounds = false;
    for glyph in &layout.glyphs {
        if let Some(bounds) = font.glyph_bounds(glyph.glyph, size) {
            any_bounds = true;
            height = height.max(bounds.y_max);
            depth = depth.max(-bounds.y_min);
        }
        ops.push(DrawOp::Glyph(GlyphDraw {
            font: FontKind::Text,
            glyph: glyph.glyph,
            ch: glyph.ch,
            size,
            x: glyph.x,
            y: 0.0,
            bold: glyph.style.bold,
            italic: glyph.style.italic,
            xscale: 1.0,
            yscale: 1.0,
        }));
    }
    if !any_bounds {
        height = 0.68 * size;
    }
    Ok(MathBox {
        width: layout.width,
        height: height.max(0.0),
        depth: depth.max(0.0),
        ops,
        class,
        italic_corr: 0.0,
    })
}

fn layout_node(
    fonts: &Fonts,
    node: &MathNode,
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    check_cancel(cancel)?;
    let size = style.size;
    match node {
        MathNode::Ident(ch) => {
            let mapped = alphabet_char(*ch, style.alphabet);
            glyph_box(fonts, mapped, size, AtomClass::Ord)
        }
        MathNode::Digit(ch) => {
            let mapped = alphabet_char(*ch, style.alphabet);
            glyph_box(fonts, mapped, size, AtomClass::Ord)
        }
        MathNode::Symbol { ch, class } => glyph_box(fonts, *ch, size, *class),
        MathNode::Text { text, class } => text_box(fonts, text, size, *class),
        MathNode::Alphabet { alphabet, body } => {
            let inner = MathStyle {
                alphabet: *alphabet,
                ..style
            };
            layout_math_list(fonts, body, inner, cancel)
        }
        MathNode::Group(body) => layout_math_list(fonts, body, style, cancel),
        MathNode::StyleMark(_) | MathNode::Space(_) => Ok(MathBox::empty()),
        MathNode::Frac {
            mode,
            num,
            den,
            bar,
        } => layout_frac(fonts, *mode, num, den, *bar, style, cancel),
        MathNode::Sqrt { index, body } => layout_sqrt(fonts, index.as_deref(), body, style, cancel),
        MathNode::Script {
            base,
            sub,
            sup,
            limits,
        } => layout_script(
            fonts,
            base,
            sub.as_deref(),
            sup.as_deref(),
            *limits,
            style,
            cancel,
        ),
        MathNode::BigOp {
            ch,
            integral,
            limits: _,
        } => layout_bigop(fonts, *ch, *integral, style),
        MathNode::OpName { text, limits: _ } => {
            let mut bx = text_box(fonts, text, size, AtomClass::Op)?;
            let side = 0.05 * size;
            bx.shift(side, 0.0);
            bx.width += 2.0 * side;
            bx.height = bx.height.max(0.68 * size);
            Ok(bx)
        }
        MathNode::Delim { left, body, right } => {
            layout_delim(fonts, *left, body, *right, style, cancel)
        }
        MathNode::SizedDelim {
            delim,
            height_factor,
            class,
        } => {
            let desired = height_factor * 1.05 * size;
            let axis = AXIS_RATIO * size;
            let Some(ch) = delim else {
                return Ok(MathBox::empty());
            };
            let mut bx = make_delim(fonts, *ch, axis + desired / 2.0, axis - desired / 2.0, size)?;
            bx.class = *class;
            Ok(bx)
        }
        MathNode::Matrix { kind, rows } => layout_matrix(fonts, *kind, rows, style, cancel),
        MathNode::Accent { kind, body } => layout_accent(fonts, *kind, body, style, cancel),
        MathNode::Stack {
            kind,
            annotation,
            base,
        } => layout_stack(fonts, *kind, annotation, base, style, cancel),
        MathNode::Boxed(body) => layout_boxed(fonts, body, style, cancel),
    }
}

fn layout_frac(
    fonts: &Fonts,
    mode: FracMode,
    num: &[MathNode],
    den: &[MathNode],
    bar: bool,
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let display = match mode {
        FracMode::Auto => style.level == StyleLevel::Display,
        FracMode::Display => true,
        FracMode::Text => false,
    };
    let inner = if display {
        text_style(style)
    } else {
        script_style(style)
    };
    let num_box = layout_math_list(fonts, num, inner, cancel)?;
    let den_box = layout_math_list(fonts, den, inner, cancel)?;
    let axis = AXIS_RATIO * size;
    let rule = if display {
        (0.05 * size).max(0.45)
    } else {
        (0.04 * size).max(0.35)
    };
    let gap = if display { 0.16 * size } else { 0.10 * size };
    let pad = if display { 0.12 * size } else { 0.08 * size };
    let inner_w = num_box.width.max(den_box.width);
    let width = inner_w + 2.0 * pad;
    let mut ops = Vec::new();
    let num_y = axis + rule / 2.0 + gap + num_box.depth;
    let den_y = axis - rule / 2.0 - gap - den_box.height;
    append_ops_translated(&num_box.ops, (width - num_box.width) / 2.0, num_y, &mut ops);
    append_ops_translated(&den_box.ops, (width - den_box.width) / 2.0, den_y, &mut ops);
    if bar {
        ops.push(DrawOp::Rect {
            x: pad * 0.4,
            y: axis - rule / 2.0,
            w: width - pad * 0.8,
            h: rule,
        });
    }
    let height = (num_y + num_box.height).max(axis + rule / 2.0).max(0.0);
    // The box bottom is the lower of the denominator bottom (below the
    // baseline) and the fraction rule; empty denominators must not yield a
    // negative depth.
    let depth = (den_box.depth - den_y).max(rule / 2.0 - axis).max(0.0);
    Ok(MathBox {
        width,
        height,
        depth,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn layout_sqrt(
    fonts: &Fonts,
    index: Option<&[MathNode]>,
    body: &[MathNode],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let body_box = layout_math_list(fonts, body, style, cancel)?;
    let index_box = match index {
        Some(nodes) => {
            let bx = layout_math_list(fonts, nodes, script_script_style(style), cancel)?;
            if bx.width > 0.0 || bx.height > 0.0 || bx.depth > 0.0 {
                Some(bx)
            } else {
                None
            }
        }
        None => None,
    };
    let top = body_box.height + 0.14 * size;
    let bottom = -(body_box.depth + 0.08 * size);
    let span = (top - bottom).max(0.3 * size);
    let rad_w = (0.42 * size + 0.10 * span).clamp(0.45 * size, 0.95 * size);
    let thickness = (0.055 * size).max(0.5);
    let gap = 0.06 * size;

    let index_shift = index_box.as_ref().map_or(0.0, |bx| bx.width * 0.80);
    let rad_origin = index_shift;
    let body_x = rad_origin + rad_w + gap;
    let trailing = 0.08 * size;
    let width = body_x + body_box.width + trailing;

    let mut ops = Vec::new();
    if let Some(idx) = &index_box {
        let idx_y = (top - 0.50 * span).max(0.15 * size);
        append_ops_translated(&idx.ops, 0.0, idx_y, &mut ops);
    }
    let h = span;
    let radical_points = vec![
        (rad_origin, bottom + 0.62 * h),
        (rad_origin + 0.20 * rad_w, bottom + 0.50 * h),
        (rad_origin + 0.33 * rad_w, bottom),
        (rad_origin + rad_w, top),
    ];
    ops.push(DrawOp::Stroke {
        points: radical_points,
        width: thickness,
    });
    ops.push(DrawOp::Stroke {
        points: vec![
            (rad_origin + rad_w - thickness * 0.25, top),
            (body_x + body_box.width + 0.02 * size, top),
        ],
        width: thickness,
    });
    append_ops_translated(&body_box.ops, body_x, 0.0, &mut ops);
    let height = top + thickness * 0.5;
    let depth = -bottom + thickness * 0.5;
    Ok(MathBox {
        width,
        height,
        depth,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn make_delim(
    fonts: &Fonts,
    ch: char,
    top: f32,
    bottom: f32,
    size: f32,
) -> Result<MathBox, LatexError> {
    let font = &fonts.math;
    let gid = font.glyph_index(ch).ok_or_else(|| {
        font_error(format!(
            "the bundled math font has no delimiter U+{:04X}",
            ch as u32
        ))
    })?;
    let bounds = font.glyph_bounds(gid, size).ok_or_else(|| {
        font_error(format!(
            "the bundled math font has no outline for delimiter U+{:04X}",
            ch as u32
        ))
    })?;
    let natural = bounds.y_max - bounds.y_min;
    let desired = (top - bottom).max(0.0);
    let yscale = if natural > 0.01 {
        (desired / natural).clamp(1.0, 40.0)
    } else {
        1.0
    };
    let xscale = (1.0 + 0.06 * (yscale - 1.0)).min(1.6);
    let advance = font.advance(gid, size) * xscale;
    let axis = AXIS_RATIO * size;
    let center = (bounds.y_max + bounds.y_min) / 2.0 * yscale;
    let y = axis - center;
    let height = (bounds.y_max * yscale + y).max(0.0);
    let depth = (-(bounds.y_min * yscale + y)).max(0.0);
    Ok(MathBox {
        width: advance + 0.04 * size,
        height,
        depth,
        ops: vec![DrawOp::Glyph(GlyphDraw {
            font: FontKind::Math,
            glyph: gid,
            ch,
            size,
            x: 0.0,
            y,
            bold: false,
            italic: false,
            xscale,
            yscale,
        })],
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn layout_delim(
    fonts: &Fonts,
    left: Option<char>,
    body: &[MathNode],
    right: Option<char>,
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let body_box = layout_math_list(fonts, body, style, cancel)?;
    let axis = AXIS_RATIO * size;
    let pad = 0.05 * size;
    let half = (body_box.height - axis)
        .max(body_box.depth + axis)
        .max(0.12 * size)
        + pad;
    let top = axis + half;
    let bottom = axis - half;
    let gap = 0.05 * size;

    let left_box = match left {
        Some(ch) => Some(make_delim(fonts, ch, top, bottom, size)?),
        None => None,
    };
    let right_box = match right {
        Some(ch) => Some(make_delim(fonts, ch, top, bottom, size)?),
        None => None,
    };

    let mut ops = Vec::new();
    let mut x = 0.0_f32;
    let mut height = body_box.height;
    let mut depth = body_box.depth;
    if let Some(lb) = &left_box {
        append_ops_translated(&lb.ops, x, 0.0, &mut ops);
        height = height.max(lb.height);
        depth = depth.max(lb.depth);
        x += lb.width + gap;
    }
    append_ops_translated(&body_box.ops, x, 0.0, &mut ops);
    x += body_box.width;
    if let Some(rb) = &right_box {
        x += gap;
        append_ops_translated(&rb.ops, x, 0.0, &mut ops);
        height = height.max(rb.height);
        depth = depth.max(rb.depth);
        x += rb.width;
    }
    Ok(MathBox {
        width: x,
        height,
        depth,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn operator_info(node: &MathNode) -> Option<bool> {
    match node {
        MathNode::BigOp { limits, .. } => Some(*limits),
        MathNode::OpName { limits, .. } => Some(*limits),
        MathNode::Group(body) => match body.as_slice() {
            [single] => operator_info(single),
            _ => None,
        },
        _ => None,
    }
}

fn layout_script(
    fonts: &Fonts,
    base: &MathNode,
    sub: Option<&[MathNode]>,
    sup: Option<&[MathNode]>,
    limits_override: Option<bool>,
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let info = operator_info(base);
    let base_box = layout_node(fonts, base, style, cancel)?;
    let use_limits = match info {
        Some(default_limits) => {
            limits_override.unwrap_or(default_limits && style.level == StyleLevel::Display)
        }
        None => false,
    };
    let script_st = script_style(style);
    let sub_box = match sub {
        Some(nodes) => Some(layout_math_list(fonts, nodes, script_st, cancel)?),
        None => None,
    };
    let sup_box = match sup {
        Some(nodes) => Some(layout_math_list(fonts, nodes, script_st, cancel)?),
        None => None,
    };
    if sub_box.is_none() && sup_box.is_none() {
        return Ok(base_box);
    }
    let size = style.size;

    if use_limits {
        let mut width = base_box.width;
        if let Some(sup) = &sup_box {
            width = width.max(sup.width);
        }
        if let Some(sub) = &sub_box {
            width = width.max(sub.width);
        }
        let mut sup_y = 0.0_f32;
        let mut sub_y = 0.0_f32;
        if let Some(sup) = &sup_box {
            sup_y = base_box.height + 0.12 * size + sup.depth;
        }
        if let Some(sub) = &sub_box {
            sub_y = -(base_box.depth + 0.16 * size + sub.height);
        }
        let height = sup_box.as_ref().map_or(base_box.height, |sup| {
            (sup_y + sup.height).max(base_box.height)
        });
        let depth = sub_box.as_ref().map_or(base_box.depth, |sub| {
            (-sub_y + sub.depth).max(base_box.depth)
        });
        let mut ops = Vec::new();
        append_ops_translated(&base_box.ops, (width - base_box.width) / 2.0, 0.0, &mut ops);
        if let Some(sup) = &sup_box {
            append_ops_translated(&sup.ops, (width - sup.width) / 2.0, sup_y, &mut ops);
        }
        if let Some(sub) = &sub_box {
            append_ops_translated(&sub.ops, (width - sub.width) / 2.0, sub_y, &mut ops);
        }
        return Ok(MathBox {
            width,
            height,
            depth,
            ops,
            class: base_box.class,
            italic_corr: 0.0,
        });
    }

    let is_op = info.is_some();
    let script_x = base_box.width + base_box.italic_corr;
    let mut sup_shift = 0.0_f32;
    let mut sub_shift = 0.0_f32;
    if sup_box.is_some() {
        if is_op {
            let adj = if base_box.height > 1.2 * size {
                0.38 * script_st.size
            } else {
                0.25 * script_st.size
            };
            sup_shift = (base_box.height - adj).max(0.32 * size);
        } else {
            sup_shift = (base_box.height - 0.30 * script_st.size).max(0.42 * size);
        }
    }
    if sub_box.is_some() {
        if is_op {
            sub_shift = (base_box.depth - 0.40 * script_st.size).max(0.18 * size);
        } else {
            sub_shift = (base_box.depth - 0.22 * script_st.size).max(0.20 * size);
        }
    }
    if let (Some(sup), Some(sub)) = (&sup_box, &sub_box) {
        let sup_bottom = sup_shift - sup.depth;
        let sub_top = -sub_shift + sub.height;
        let min_gap = 0.08 * size;
        if sup_bottom < sub_top + min_gap {
            sup_shift += sub_top + min_gap - sup_bottom;
        }
    }

    let mut width = script_x;
    if let Some(sup) = &sup_box {
        width = width.max(script_x + sup.width);
    }
    if let Some(sub) = &sub_box {
        width = width.max(script_x + sub.width);
    }
    width += 0.02 * size;
    let mut height = base_box.height;
    let mut depth = base_box.depth;
    let mut ops = Vec::new();
    append_ops_translated(&base_box.ops, 0.0, 0.0, &mut ops);
    if let Some(sup) = &sup_box {
        height = height.max(sup_shift + sup.height);
        append_ops_translated(&sup.ops, script_x, sup_shift, &mut ops);
    }
    if let Some(sub) = &sub_box {
        depth = depth.max(sub_shift + sub.depth);
        append_ops_translated(&sub.ops, script_x, -sub_shift, &mut ops);
    }
    Ok(MathBox {
        width,
        height,
        depth,
        ops,
        class: base_box.class,
        italic_corr: 0.0,
    })
}

fn layout_bigop(
    fonts: &Fonts,
    ch: char,
    integral: bool,
    style: MathStyle,
) -> Result<MathBox, LatexError> {
    let font = &fonts.math;
    let gid = font
        .glyph_index(ch)
        .ok_or_else(|| font_error(format!("math font lacks big operator U+{:04X}", ch as u32)))?;
    let factor = if style.level == StyleLevel::Display {
        if integral {
            1.55
        } else {
            1.45
        }
    } else if integral {
        1.15
    } else {
        1.05
    };
    let size = style.size * factor;
    let advance = font.advance(gid, size);
    let axis = AXIS_RATIO * style.size;
    let (y_offset, glyph_height, glyph_depth) = match font.glyph_bounds(gid, size) {
        Some(bounds) => {
            let center = (bounds.y_max + bounds.y_min) / 2.0;
            let offset = axis - center;
            (
                offset,
                (bounds.y_max + offset).max(0.0),
                (-(bounds.y_min + offset)).max(0.0),
            )
        }
        None => (0.0, 0.8 * size, 0.2 * size),
    };
    let side = if integral {
        0.08 * style.size
    } else {
        0.10 * style.size
    };
    let width = advance + 2.0 * side;
    let ops = vec![DrawOp::Glyph(GlyphDraw {
        font: FontKind::Math,
        glyph: gid,
        ch,
        size,
        x: side,
        y: y_offset,
        bold: false,
        italic: false,
        xscale: 1.0,
        yscale: 1.0,
    })];
    Ok(MathBox {
        width,
        height: glyph_height,
        depth: glyph_depth,
        ops,
        class: AtomClass::Op,
        italic_corr: if integral { 0.12 * style.size } else { 0.0 },
    })
}

fn layout_matrix(
    fonts: &Fonts,
    kind: MatrixKind,
    rows: &[Vec<Vec<MathNode>>],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    if rows.is_empty() {
        return Ok(MathBox::empty());
    }
    let cell_style = if style.level == StyleLevel::Display {
        text_style(style)
    } else {
        style
    };
    let mut laid: Vec<Vec<MathBox>> = Vec::new();
    for row in rows {
        check_cancel(cancel)?;
        let mut cells = Vec::new();
        for cell in row {
            cells.push(layout_math_list(fonts, cell, cell_style, cancel)?);
        }
        laid.push(cells);
    }
    let ncols = laid.iter().map(Vec::len).max().unwrap_or(0);
    if ncols == 0 {
        return Ok(MathBox::empty());
    }
    let mut col_w = vec![0.0_f32; ncols];
    for row in &laid {
        for (col, cell) in row.iter().enumerate() {
            if let Some(slot) = col_w.get_mut(col) {
                *slot = slot.max(cell.width);
            }
        }
    }
    let gap_before = |col: usize| -> f32 {
        if col == 0 {
            0.0
        } else {
            match kind {
                MatrixKind::Cases => 1.0 * size,
                MatrixKind::Aligned => {
                    if col % 2 == 1 {
                        0.3 * size
                    } else {
                        1.6 * size
                    }
                }
                _ => 0.8 * size,
            }
        }
    };
    let mut col_x = vec![0.0_f32; ncols];
    let mut natural_w = 0.0_f32;
    for col in 0..ncols {
        natural_w += gap_before(col);
        if let Some(slot) = col_x.get_mut(col) {
            *slot = natural_w;
        }
        natural_w += col_w.get(col).copied().unwrap_or(0.0);
    }

    let nrows = laid.len();
    let mut row_h = vec![0.0_f32; nrows];
    let mut row_d = vec![0.0_f32; nrows];
    for (index, row) in laid.iter().enumerate() {
        for cell in row {
            if let Some(slot) = row_h.get_mut(index) {
                *slot = slot.max(cell.height);
            }
            if let Some(slot) = row_d.get_mut(index) {
                *slot = slot.max(cell.depth);
            }
        }
    }
    let row_gap = match kind {
        MatrixKind::Cases | MatrixKind::Aligned => 0.5 * size,
        _ => 0.42 * size,
    };
    let mut baselines = vec![0.0_f32; nrows];
    let mut y = 0.0_f32;
    for index in 0..nrows {
        if index > 0 {
            let prev_d = row_d.get(index - 1).copied().unwrap_or(0.0);
            let cur_h = row_h.get(index).copied().unwrap_or(0.0);
            y -= prev_d + row_gap + cur_h;
        }
        if let Some(slot) = baselines.get_mut(index) {
            *slot = y;
        }
    }
    let height = row_h.first().copied().unwrap_or(0.0);
    let last_baseline = baselines.last().copied().unwrap_or(0.0);
    let last_depth = row_d.last().copied().unwrap_or(0.0);
    let depth = -(last_baseline - last_depth);

    let mut matrix_ops = Vec::new();
    for (row_index, row) in laid.iter().enumerate() {
        let base_y = baselines.get(row_index).copied().unwrap_or(0.0);
        for (col, cell) in row.iter().enumerate() {
            let left = col_x.get(col).copied().unwrap_or(0.0);
            let cw = col_w.get(col).copied().unwrap_or(0.0);
            let offset = match kind {
                MatrixKind::Cases => 0.0,
                MatrixKind::Aligned => {
                    if col % 2 == 0 {
                        cw - cell.width
                    } else {
                        0.0
                    }
                }
                _ => (cw - cell.width) / 2.0,
            };
            append_ops_translated(&cell.ops, left + offset, base_y, &mut matrix_ops);
        }
    }

    // TeX centers matrix content on the math axis (`\vcenter`), so the
    // delimiters and relation signs on the same line line up with the middle
    // row rather than the top row.
    let axis = AXIS_RATIO * size;
    let shift = axis - (height - depth) / 2.0;
    if shift != 0.0 {
        for op in &mut matrix_ops {
            *op = translate_op(op, 0.0, shift);
        }
    }
    let height = height + shift;
    let depth = depth - shift;

    let (left_ch, right_ch) = match kind {
        MatrixKind::Matrix | MatrixKind::Aligned => (None, None),
        MatrixKind::Pmatrix => (Some('('), Some(')')),
        MatrixKind::Bmatrix => (Some('['), Some(']')),
        MatrixKind::BraceMatrix => (Some('{'), Some('}')),
        MatrixKind::Vmatrix => (Some('|'), Some('|')),
        MatrixKind::DoubleVmatrix => (Some('\u{2016}'), Some('\u{2016}')),
        MatrixKind::Cases => (Some('{'), None),
    };
    let half = (height - axis).max(depth + axis).max(0.12 * size) + 0.06 * size;
    let left_box = match left_ch {
        Some(ch) => Some(make_delim(fonts, ch, axis + half, axis - half, size)?),
        None => None,
    };
    let right_box = match right_ch {
        Some(ch) => Some(make_delim(fonts, ch, axis + half, axis - half, size)?),
        None => None,
    };
    let side_gap = 0.06 * size;
    let mut ops = Vec::new();
    let mut x = 0.0_f32;
    let mut final_height = height;
    let mut final_depth = depth;
    if let Some(lb) = &left_box {
        append_ops_translated(&lb.ops, x, 0.0, &mut ops);
        x += lb.width + side_gap;
        final_height = final_height.max(lb.height);
        final_depth = final_depth.max(lb.depth);
    }
    append_ops_translated(&matrix_ops, x, 0.0, &mut ops);
    x += natural_w;
    if let Some(rb) = &right_box {
        x += side_gap;
        append_ops_translated(&rb.ops, x, 0.0, &mut ops);
        x += rb.width;
        final_height = final_height.max(rb.height);
        final_depth = final_depth.max(rb.depth);
    }
    Ok(MathBox {
        width: x,
        height: final_height,
        depth: final_depth,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn circle_points(cx: f32, cy: f32, radius: f32) -> Vec<(f32, f32)> {
    let segments = 12;
    let mut points = Vec::with_capacity(segments);
    for index in 0..segments {
        let angle = std::f32::consts::TAU * index as f32 / segments as f32;
        points.push((cx + radius * angle.cos(), cy + radius * angle.sin()));
    }
    points
}

fn layout_accent(
    fonts: &Fonts,
    kind: AccentKind,
    body: &[MathNode],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let bx = layout_math_list(fonts, body, style, cancel)?;
    let w = bx.width;
    let thickness = (0.055 * size).max(0.5);
    let mut ops = bx.ops.clone();
    let mut height = bx.height;
    let mut depth = bx.depth;
    let wide_w = w + 0.06 * size;

    match kind {
        AccentKind::Overline => {
            let y = bx.height + 0.10 * size;
            ops.push(DrawOp::Rect {
                x: 0.0,
                y,
                w,
                h: thickness,
            });
            height = y + thickness;
        }
        AccentKind::Underline => {
            let y = -(bx.depth + 0.10 * size + thickness);
            ops.push(DrawOp::Rect {
                x: 0.0,
                y,
                w,
                h: thickness,
            });
            depth = -y;
        }
        AccentKind::Hat | AccentKind::WideHat => {
            let wide = kind == AccentKind::WideHat;
            let (aw, x0) = if wide {
                (wide_w, -0.03 * size)
            } else {
                let aw = (w * 0.8).clamp(0.3 * size, 0.55 * size);
                (aw, (w - aw) / 2.0)
            };
            let y0 = bx.height + 0.10 * size;
            let apex = y0 + if wide { 0.16 * size } else { 0.14 * size };
            ops.push(DrawOp::Stroke {
                points: vec![(x0, y0), (x0 + aw / 2.0, apex), (x0 + aw, y0)],
                width: thickness,
            });
            height = height.max(apex + thickness * 0.5);
        }
        AccentKind::Tilde | AccentKind::WideTilde => {
            let wide = kind == AccentKind::WideTilde;
            let (aw, x0) = if wide {
                (wide_w, -0.03 * size)
            } else {
                let aw = (w * 0.8).clamp(0.3 * size, 0.55 * size);
                (aw, (w - aw) / 2.0)
            };
            let y0 = bx.height + 0.14 * size;
            let amp = 0.07 * size;
            let mut points = Vec::new();
            for step in 0..=8 {
                let t = step as f32 / 8.0;
                let px = x0 + aw * t;
                let py = y0 + amp * (std::f32::consts::TAU * t).sin();
                points.push((px, py));
            }
            ops.push(DrawOp::Stroke {
                points,
                width: thickness,
            });
            height = height.max(y0 + amp + thickness * 0.5);
        }
        AccentKind::Bar => {
            let aw = w.clamp(0.25 * size, 0.6 * size);
            let x0 = (w - aw) / 2.0;
            let y = bx.height + 0.09 * size;
            ops.push(DrawOp::Rect {
                x: x0,
                y,
                w: aw,
                h: thickness,
            });
            height = height.max(y + thickness);
        }
        AccentKind::Vec => {
            let aw = w.clamp(0.35 * size, 0.6 * size);
            let x0 = (w - aw) / 2.0;
            let y = bx.height + 0.11 * size;
            let arrow = 0.09 * size;
            ops.push(DrawOp::Stroke {
                points: vec![(x0, y), (x0 + aw, y)],
                width: thickness,
            });
            ops.push(DrawOp::Stroke {
                points: vec![
                    (x0 + aw - arrow, y + arrow * 0.85),
                    (x0 + aw, y),
                    (x0 + aw - arrow, y - arrow * 0.85),
                ],
                width: thickness,
            });
            height = height.max(y + arrow * 0.85 + thickness * 0.5);
        }
        AccentKind::Dot | AccentKind::Ddot => {
            let radius = 0.065 * size;
            let cy = bx.height + 0.10 * size + radius;
            if kind == AccentKind::Dot {
                ops.push(DrawOp::FillPoly {
                    points: circle_points(w / 2.0, cy, radius),
                });
            } else {
                let offset = (w / 2.1).max(0.10 * size);
                ops.push(DrawOp::FillPoly {
                    points: circle_points((w / 2.0 - offset).max(radius), cy, radius),
                });
                ops.push(DrawOp::FillPoly {
                    points: circle_points(w / 2.0 + offset, cy, radius),
                });
            }
            height = height.max(cy + radius);
        }
        AccentKind::Check => {
            let aw = (w * 0.8).clamp(0.3 * size, 0.5 * size);
            let x0 = (w - aw) / 2.0;
            let y0 = bx.height + 0.11 * size;
            ops.push(DrawOp::Stroke {
                points: vec![
                    (x0, y0 + 0.09 * size),
                    (x0 + 0.35 * aw, y0),
                    (x0 + aw, y0 + 0.22 * size),
                ],
                width: thickness,
            });
            height = height.max(y0 + 0.22 * size + thickness * 0.5);
        }
        AccentKind::Breve => {
            let aw = (w * 0.8).clamp(0.3 * size, 0.5 * size);
            let x0 = (w - aw) / 2.0;
            let y0 = bx.height + 0.17 * size;
            let mut points = Vec::new();
            for step in 0..=6 {
                let t = step as f32 / 6.0;
                points.push((
                    x0 + aw * t,
                    y0 - 0.09 * size * (std::f32::consts::PI * t).sin(),
                ));
            }
            ops.push(DrawOp::Stroke {
                points,
                width: thickness,
            });
            height = height.max(y0 + thickness * 0.5);
        }
        AccentKind::Acute | AccentKind::Grave => {
            let y0 = bx.height + 0.10 * size;
            let left = w / 2.0 - 0.07 * size;
            let right = w / 2.0 + 0.09 * size;
            let top = y0 + 0.17 * size;
            let points = if kind == AccentKind::Acute {
                vec![(left, y0), (right, top)]
            } else {
                vec![(left, top), (right, y0)]
            };
            ops.push(DrawOp::Stroke {
                points,
                width: thickness,
            });
            height = height.max(top + thickness * 0.5);
        }
    }

    Ok(MathBox {
        width: w,
        height,
        depth,
        ops,
        class: bx.class,
        italic_corr: 0.0,
    })
}

fn layout_stack(
    fonts: &Fonts,
    kind: StackKind,
    annotation: &[MathNode],
    base: &[MathNode],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let base_box = layout_math_list(fonts, base, style, cancel)?;
    let ann_box = layout_math_list(fonts, annotation, script_style(style), cancel)?;
    let width = base_box.width.max(ann_box.width);
    let mut ops = Vec::new();
    let (height, depth) = match kind {
        StackKind::Over => {
            let ann_y = base_box.height + 0.10 * size + ann_box.depth;
            append_ops_translated(&base_box.ops, (width - base_box.width) / 2.0, 0.0, &mut ops);
            append_ops_translated(&ann_box.ops, (width - ann_box.width) / 2.0, ann_y, &mut ops);
            (ann_y + ann_box.height, base_box.depth)
        }
        StackKind::Under => {
            let ann_y = -(base_box.depth + 0.10 * size + ann_box.height);
            append_ops_translated(&base_box.ops, (width - base_box.width) / 2.0, 0.0, &mut ops);
            append_ops_translated(&ann_box.ops, (width - ann_box.width) / 2.0, ann_y, &mut ops);
            (base_box.height, -(ann_y - ann_box.depth))
        }
    };
    Ok(MathBox {
        width,
        height,
        depth,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

fn layout_boxed(
    fonts: &Fonts,
    body: &[MathNode],
    style: MathStyle,
    cancel: &AtomicBool,
) -> Result<MathBox, LatexError> {
    let size = style.size;
    let bx = layout_math_list(fonts, body, style, cancel)?;
    let pad = 0.18 * size;
    let thickness = (0.05 * size).max(0.5);
    let x0 = 0.0_f32;
    let x1 = bx.width + 2.0 * pad;
    let y0 = -(bx.depth + pad);
    let y1 = bx.height + pad;
    let mut ops = Vec::new();
    append_ops_translated(&bx.ops, pad, 0.0, &mut ops);
    ops.push(DrawOp::Stroke {
        points: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)],
        width: thickness,
    });
    Ok(MathBox {
        width: x1,
        height: y1 + thickness * 0.5,
        depth: -y0 + thickness * 0.5,
        ops,
        class: AtomClass::Ord,
        italic_corr: 0.0,
    })
}

//! Annotations: rendering them into the exported subtree and drawing them with the current tool.

use rune::{
    canvas, edit_access, el, row, text, text_input, Color, Cursor, Cx, Drag, El, Key, KeyEvent, LineCap, Path,
    Phase as DragPhase, Shape, TextStyle, Tx,
};

use crate::editor::geometry::pick;
use crate::model::{Annot, Grip, Phase, Rect, Shot, TextDraft, Tool};

/// Key of the subtree that actions capture into the final image.
pub const EXPORT_KEY: &str = "export";

/// Accent used for the selected annotation's outline and HUD.
const ACCENT: Color = Color { r: 0.04, g: 0.52, b: 1.0, a: 1.0 };
const HUD_BG: Color = Color { r: 0.10, g: 0.10, b: 0.12, a: 0.94 };
const HUD_H: f32 = 28.0;
const HUD_BTN: f32 = 22.0;
/// Padding between the annotation bounds and its selection outline.
const SEL_PAD: f32 = 4.0;

/// Highlighter opacity; the stroke itself is drawn opaque so joints don't darken twice.
const MARKER_ALPHA: f32 = 0.4;
/// Pixelate block size in points, grown for very large regions.
const PIXEL_BLOCK: f32 = 10.0;
/// Upper bound on pixelate blocks per annotation.
const MAX_BLOCKS: usize = 2000;

/// The selection-sized, clipped subtree holding the screenshot crop and every annotation.
pub fn export_layer(s: &Shot) -> El {
    let Some(sel) = s.selection else { return el() };
    if sel.w < 1.0 || sel.h < 1.0 {
        return el();
    }
    let mut root = el().key(EXPORT_KEY).absolute(sel.x, sel.y).size(sel.w, sel.h).clip_soft(0.0);
    if let Some(image) = &s.image {
        root = root
            .child(el().pixels(image).size(s.size.0, s.size.1).absolute(-sel.x, -sel.y));
    }
    for annot in s.items.iter().enumerate()
        .filter(|(i, _)| s.text.as_ref().and_then(|d| d.replaces) != Some(*i))
        .map(|(_, a)| a)
        .chain(s.draft.iter())
    {
        match annot {
            Annot::Text { at, text: body, color, size } => {
                let at = [at[0] - sel.x, at[1] - sel.y];
                root = root.child(
                    text(body.as_str())
                        .absolute(at[0], at[1])
                        .font(TextStyle::new(*size, 400.0))
                        .color(*color)
                        .text_shadow(0.0, 1.0, 2.0, Color::BLACK.alpha(0.65)),
                );
            }
            Annot::Pixelate { rect } => {
                let shape = pixelate_shape(s, *rect, sel);
                if !shape.is_empty() {
                    root = root.child(canvas(shape).absolute(0.0, 0.0).size(sel.w, sel.h));
                }
            }
            Annot::Marker { .. } => {
                if let Some(shape) = vector_shape(annot, sel) {
                    root = root
                        .child(canvas(shape).absolute(0.0, 0.0).size(sel.w, sel.h).opacity(MARKER_ALPHA));
                }
            }
            _ => {
                if let Some(shape) = vector_shape(annot, sel) {
                    root = root.child(canvas(shape).absolute(0.0, 0.0).size(sel.w, sel.h));
                }
            }
        }
    }
    root
}

/// Hit layer over the selection: draws with the current tool, and with `Tool::Move` picks,
/// moves and re-edits annotations (plus the selected annotation's outline and HUD).
pub fn draw_layer(s: &Shot, cx: &mut Cx<Shot>) -> El {
    let _ = cx;
    if s.phase != Phase::Editing {
        return el();
    }
    let Some(sel) = s.selection else { return el() };
    if sel.w < 1.0 || sel.h < 1.0 {
        return el();
    }
    let mut layer = el().key("annotate-layer").absolute(sel.x, sel.y).size(sel.w, sel.h).clip_soft(0.0);
    let cursor = match s.tool {
        Tool::Text => Cursor::Text,
        Tool::Move => Cursor::Default,
        _ => Cursor::Crosshair,
    };
    layer = layer.child(
        el().key("annotate-hit").size(sel.w, sel.h).hit().cursor(cursor).on_drag(on_drag)
            .on_double_press(|s: &mut Shot| {
                if let Some(i) = s.selected
                    && s.items.get(i).is_some_and(Annot::is_text)
                {
                    begin_edit(s, i);
                }
            }),
    );
    if s.text.is_some() {
        let (size, color) = draft_style(s);
        let draft = s.text.as_ref().expect("checked above");
        let at = [draft.at[0] - sel.x, draft.at[1] - sel.y];
        let width = (sel.w - at[0]).max(120.0);
        layer = layer.child(
            text_input(&draft.edit, TextStyle::new(size, 400.0))
                .key("text-draft")
                .label("Text annotation")
                .absolute(at[0], at[1])
                .min_w(120.0)
                .max_w(width)
                .color(color)
                .caret_color(color)
                .border(1.0, Color::WHITE.alpha(0.55))
                .border_dash(3.0, 3.0)
                .on_key_preview(|s: &mut Shot, ev: &KeyEvent, _: &mut Tx| {
                    if ev.key == Key::Escape {
                        commit_text(s);
                        true
                    } else {
                        false
                    }
                })
                .on_submit(|s: &mut Shot, _: &mut Tx| commit_text(s))
                .on_edit(edit_access(|s: &mut Shot| &mut s.text.as_mut().expect("text draft").edit)),
        );
    }
    if let Some(chrome) = selected_chrome(s, sel) {
        layer = layer.child(chrome);
    }
    layer
}

/// Size and colour of the text being typed: the re-edited item's own, else the tool's.
fn draft_style(s: &Shot) -> (f32, Color) {
    match s.text.as_ref().and_then(|d| d.replaces).and_then(|i| s.items.get(i)) {
        Some(Annot::Text { size, color, .. }) => (*size, *color),
        _ => (s.text_size, s.color),
    }
}

/// Start re-editing `items[i]`, caret at the end. The item stays in `items` (and out of the
/// export) until the draft commits.
pub fn begin_edit(s: &mut Shot, i: usize) {
    if s.text.is_some() {
        commit_text(s);
    }
    let Some(Annot::Text { at, text, .. }) = s.items.get(i) else { return };
    s.text = Some(TextDraft {
        at: *at,
        edit: rune::TextEdit::new(text.as_str()),
        replaces: Some(i),
    });
    s.selected = Some(i);
    s.moving = None;
    s.grip = None;
    s.draft = None;
}

/// Dashed outline and floating HUD (Edit/Delete) around the selected annotation.
fn selected_chrome(s: &Shot, sel: Rect) -> Option<El> {
    let i = s.selected.filter(|&i| i < s.items.len())?;
    let b = s.items[i].bounds();
    let (bx, by) = (b.x - sel.x, b.y - sel.y);
    let outline = el()
        .key("ann/outline")
        .absolute(bx - SEL_PAD, by - SEL_PAD)
        .size(b.w + 2.0 * SEL_PAD, b.h + 2.0 * SEL_PAD)
        .border(1.5, ACCENT)
        .border_dash(4.0, 3.0);

    let buttons = 1 + usize::from(s.items[i].is_text());
    let hud_w = 6.0 + buttons as f32 * HUD_BTN + (buttons - 1) as f32 * 2.0;
    let x = (bx + b.w * 0.5 - hud_w * 0.5).clamp(0.0, (sel.w - hud_w).max(0.0));
    let above = by - SEL_PAD - HUD_H - 4.0;
    let y = if above >= 0.0 { above } else { by + b.h + SEL_PAD + 4.0 };
    let y = y.clamp(0.0, (sel.h - HUD_H).max(0.0));

    let mut hud = row().key("ann/hud").absolute(x, y).size(hud_w, HUD_H)
        .padding(3.0).gap(2.0).center_y()
        .radius(6.0).fill(HUD_BG).border(1.0, Color::WHITE.alpha(0.12))
        .shadow(4.0, 10.0, Color::BLACK.alpha(0.35))
        .hit().on_press(|_: &mut Shot| {});
    if s.items[i].is_text() {
        let i = i;
        hud = hud.child(
            icon_button("ann/edit", "Edit text", "Edit text", pencil_shape())
                .on_press_tx(move |s: &mut Shot, tx| {
                    begin_edit(s, i);
                    tx.focus_when_shown("text-draft", false);
                }),
        );
    }
    hud = hud.child(
        icon_button("ann/delete", "Delete annotation", "Delete", trash_shape())
            .on_press(|s: &mut Shot| s.delete_selected()),
    );
    Some(el().key("ann/chrome").absolute(0.0, 0.0).size(sel.w, sel.h).child(outline).child(hud))
}

fn icon_button(key: &'static str, label: &'static str, help: &'static str, shape: Shape) -> El {
    el().key(key).size(HUD_BTN, HUD_BTN).radius(5.0).center()
        .fill(Color::TRANSPARENT)
        .hover_fill(Color::WHITE.alpha(0.14)).press_fill(Color::WHITE.alpha(0.22))
        .cursor(Cursor::Pointer).role("button").label(label).help(help)
        .hit()
        .child(canvas(shape).size(14.0, 14.0))
}

fn pencil_shape() -> Shape {
    Shape::new()
        .stroke_svg("M3.2 14.8 L4.1 11.2 L11.9 3.4 A1.9 1.9 0 0 1 14.6 6.1 L6.8 13.9 Z", 1.5, LineCap::Round, Color::WHITE)
        .stroke_svg("M10.6 4.7 L13.3 7.4", 1.5, LineCap::Round, Color::WHITE)
}

fn trash_shape() -> Shape {
    Shape::new()
        .stroke_svg("M4 5 H14", 1.5, LineCap::Round, Color::WHITE)
        .stroke_svg("M7 5 V3.5 H11 V5", 1.5, LineCap::Round, Color::WHITE)
        .stroke_svg("M5.5 5 L6.2 15 H11.8 L12.5 5", 1.5, LineCap::Round, Color::WHITE)
        .stroke_svg("M7.8 7.5 V12.5 M10.2 7.5 V12.5", 1.3, LineCap::Round, Color::WHITE)
}

/// Commit the annotation being typed: replace `replaces` when set, otherwise append. Empty text
/// removes a re-edited annotation and is ignored for a new one.
pub fn commit_text(s: &mut Shot) {
    let Some(draft) = s.text.take() else { return };
    let body = draft.edit.text.trim_end();
    let empty = body.is_empty();
    match draft.replaces {
        Some(i) if i < s.items.len() => {
            if empty {
                s.items.remove(i);
            } else {
                let (color, size) = match &s.items[i] {
                    Annot::Text { color, size, .. } => (*color, *size),
                    _ => (s.color, s.text_size),
                };
                s.items[i] = Annot::Text { at: draft.at, text: body.to_owned(), color, size };
            }
            s.redo.clear();
        }
        _ if !empty => s.push(Annot::Text { at: draft.at, text: body.to_owned(), color: s.color, size: s.text_size }),
        _ => {}
    }
}

fn on_drag(s: &mut Shot, d: &mut Drag, tx: &mut Tx) {
    let Some(sel) = s.selection else { return };
    let p = [sel.x + d.x, sel.y + d.y];
    let start = [sel.x + d.start_x, sel.y + d.start_y];
    match d.phase {
        DragPhase::Down => {
            if s.text.is_some() {
                commit_text(s);
            }
            match s.tool {
                Tool::Move => match pick(&s.items, p) {
                    Some(i) => {
                        s.selected = Some(i);
                        s.moving = Some((i, p, s.items[i].clone()));
                        s.draft = None;
                    }
                    None => {
                        s.selected = None;
                        s.moving = None;
                        s.grip = Some((Grip::Move, sel));
                    }
                },
                Tool::Text => match pick(&s.items, p) {
                    Some(i) if s.items[i].is_text() => {
                        begin_edit(s, i);
                        tx.focus_when_shown("text-draft", false);
                    }
                    _ => {
                        s.selected = None;
                        s.moving = None;
                        s.text = Some(TextDraft { at: p, edit: rune::TextEdit::new(""), replaces: None });
                        s.draft = None;
                        tx.focus_when_shown("text-draft", false);
                    }
                },
                _ => {
                    s.selected = None;
                    s.moving = None;
                    s.draft = new_draft(s.tool, p, s.color, s.width);
                }
            }
        }
        DragPhase::Move => {
            if let Some((i, start, original)) = &s.moving {
                if let Some(item) = s.items.get_mut(*i) {
                    *item = original.clone();
                    item.translate(p[0] - start[0], p[1] - start[1]);
                    tx.instant();
                }
            } else if let Some((Grip::Move, start)) = s.grip {
                s.selection = Some(Rect { x: start.x + d.dx, y: start.y + d.dy, ..start }.clamped(s.size));
            } else {
                update_draft(&mut s.draft, start, p, tx.mods().shift);
            }
        }
        DragPhase::Up => {
            if let Some((i, _, original)) = s.moving.take() {
                if d.cancelled()
                    && let Some(item) = s.items.get_mut(i)
                {
                    *item = original;
                }
                return;
            }
            if s.grip.take().is_some() {
                return;
            }
            if d.cancelled() {
                s.draft = None;
                return;
            }
            update_draft(&mut s.draft, start, p, tx.mods().shift);
            if let Some(draft) = s.draft.take() {
                if !degenerate(&draft) {
                    s.push(draft);
                }
            }
        }
    }
}

fn new_draft(tool: Tool, at: [f32; 2], color: Color, width: f32) -> Option<Annot> {
    Some(match tool {
        Tool::Pen => Annot::Pen { points: vec![at], color, width },
        Tool::Line => Annot::Line { a: at, b: at, color, width },
        Tool::Arrow => Annot::Arrow { a: at, b: at, color, width },
        Tool::Rect => Annot::Rect { rect: Rect::from_points(at, at), color, width },
        Tool::Ellipse => Annot::Ellipse { rect: Rect::from_points(at, at), color, width },
        Tool::Marker => Annot::Marker { points: vec![at], color, width: width * 4.0 },
        Tool::Pixelate => Annot::Pixelate { rect: Rect::from_points(at, at) },
        Tool::Move | Tool::Text => return None,
    })
}

fn update_draft(draft: &mut Option<Annot>, start: [f32; 2], to: [f32; 2], shift: bool) {
    let Some(draft) = draft else { return };
    match draft {
        Annot::Pen { points, .. } | Annot::Marker { points, .. } => {
            if points.last().is_none_or(|last| dist(*last, to) >= 1.5) {
                points.push(to);
            }
        }
        Annot::Line { b, .. } | Annot::Arrow { b, .. } => {
            *b = if shift { snap_45(start, to) } else { to };
        }
        Annot::Rect { rect, .. } | Annot::Ellipse { rect, .. } => {
            *rect = if shift { square(start, to) } else { Rect::from_points(start, to) };
        }
        Annot::Pixelate { rect } => *rect = Rect::from_points(start, to),
        Annot::Text { .. } => {}
    }
}

fn snap_45(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return b;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    [a[0] + len * angle.cos(), a[1] + len * angle.sin()]
}

fn square(a: [f32; 2], b: [f32; 2]) -> Rect {
    let side = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
    let sx = if b[0] < a[0] { -side } else { side };
    let sy = if b[1] < a[1] { -side } else { side };
    Rect::from_points(a, [a[0] + sx, a[1] + sy])
}

fn degenerate(annot: &Annot) -> bool {
    match annot {
        Annot::Pen { points, .. } | Annot::Marker { points, .. } => {
            points.len() < 2 || polyline_len(points) < 2.0
        }
        Annot::Line { a, b, .. } | Annot::Arrow { a, b, .. } => dist(*a, *b) < 2.0,
        Annot::Rect { rect, .. } | Annot::Ellipse { rect, .. } | Annot::Pixelate { rect } => {
            rect.w < 2.0 || rect.h < 2.0
        }
        Annot::Text { text, .. } => text.trim().is_empty(),
    }
}

fn polyline_len(points: &[[f32; 2]]) -> f32 {
    points.windows(2).map(|w| dist(w[0], w[1])).sum()
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

/// A shape annotation in selection-local coordinates.
fn vector_shape(annot: &Annot, sel: Rect) -> Option<Shape> {
    let local = |p: [f32; 2]| [p[0] - sel.x, p[1] - sel.y];
    match annot {
        Annot::Pen { points, color, width } | Annot::Marker { points, color, width } => {
            if points.len() < 2 {
                return None;
            }
            let points: Vec<[f32; 2]> = points.iter().map(|p| local(*p)).collect();
            Some(Shape::new().stroke(points, *width, *color))
        }
        Annot::Line { a, b, color, width } => {
            Some(Shape::new().line(local(*a), local(*b), *width, LineCap::Round, *color))
        }
        Annot::Arrow { a, b, color, width } => arrow_shape(local(*a), local(*b), *color, *width),
        Annot::Rect { rect, color, width } => {
            let (x, y, w, h) = (rect.x - sel.x, rect.y - sel.y, rect.w, rect.h);
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            Some(
                Shape::new()
                    .line([x, y], [x + w, y], *width, LineCap::Butt, *color)
                    .line([x + w, y], [x + w, y + h], *width, LineCap::Butt, *color)
                    .line([x + w, y + h], [x, y + h], *width, LineCap::Butt, *color)
                    .line([x, y + h], [x, y], *width, LineCap::Butt, *color),
            )
        }
        Annot::Ellipse { rect, color, width } => {
            let (rx, ry) = (rect.w * 0.5, rect.h * 0.5);
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            let cx = rect.x - sel.x + rx;
            let cy = rect.y - sel.y + ry;
            let (kx, ky) = (rx * 0.552_284_8, ry * 0.552_284_8);
            let path = Path::new()
                .move_to([cx + rx, cy])
                .cubic_to([cx + rx, cy + ky], [cx + kx, cy + ry], [cx, cy + ry])
                .cubic_to([cx - kx, cy + ry], [cx - rx, cy + ky], [cx - rx, cy])
                .cubic_to([cx - rx, cy - ky], [cx - kx, cy - ry], [cx, cy - ry])
                .cubic_to([cx + kx, cy - ry], [cx + rx, cy - ky], [cx + rx, cy])
                .close();
            Some(Shape::new().stroke_path(&path, *width, LineCap::Round, *color))
        }
        Annot::Text { .. } | Annot::Pixelate { .. } => None,
    }
}

fn arrow_shape(a: [f32; 2], b: [f32; 2], color: Color, width: f32) -> Option<Shape> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (width * 4.0).max(12.0).min(len * 0.9);
    let base = [b[0] - ux * head, b[1] - uy * head];
    let half = head * 0.45;
    let left = [base[0] - uy * half, base[1] + ux * half];
    let right = [base[0] + uy * half, base[1] - ux * half];
    Some(Shape::new().line(a, base, width, LineCap::Round, color).fill(vec![b, left, right], color))
}

/// Coarse blocks sampled from the screenshot, averaged per block.
fn pixelate_shape(s: &Shot, rect: Rect, sel: Rect) -> Shape {
    let Some(image) = &s.image else { return Shape::new() };
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return Shape::new();
    }
    let block = PIXEL_BLOCK.max((rect.w * rect.h / MAX_BLOCKS as f32).sqrt());
    let scale = s.scale().max(f32::MIN_POSITIVE);
    let cols = (rect.w / block).ceil() as usize;
    let rows = (rect.h / block).ceil() as usize;
    if cols == 0 || rows == 0 {
        return Shape::new();
    }
    image
        .with_rgba(|w, h, bytes| {
            let mut shape = Shape::new();
            for row in 0..rows {
                for col in 0..cols {
                    let lx = rect.x - sel.x + col as f32 * block;
                    let ly = rect.y - sel.y + row as f32 * block;
                    let bw = block.min(rect.w - col as f32 * block);
                    let bh = block.min(rect.h - row as f32 * block);
                    let x0 = ((rect.x + col as f32 * block) * scale).floor().clamp(0.0, (w - 1) as f32) as u32;
                    let y0 = ((rect.y + row as f32 * block) * scale).floor().clamp(0.0, (h - 1) as f32) as u32;
                    let x1 = ((rect.x + col as f32 * block + bw) * scale).ceil().clamp(1.0, w as f32) as u32;
                    let y1 = ((rect.y + row as f32 * block + bh) * scale).ceil().clamp(1.0, h as f32) as u32;
                    let (sx, sy) = (((x1 - x0) / 4).max(1), ((y1 - y0) / 4).max(1));
                    let (mut sr, mut sg, mut sb, mut n) = (0u64, 0u64, 0u64, 0u64);
                    let mut py = y0;
                    while py < y1 {
                        let mut px = x0;
                        while px < x1 {
                            let i = ((py * w + px) * 4) as usize;
                            sr += bytes[i] as u64;
                            sg += bytes[i + 1] as u64;
                            sb += bytes[i + 2] as u64;
                            n += 1;
                            px += sx;
                        }
                        py += sy;
                    }
                    if n == 0 {
                        continue;
                    }
                    let color = Color {
                        r: sr as f32 / n as f32 / 255.0,
                        g: sg as f32 / n as f32 / 255.0,
                        b: sb as f32 / n as f32 / 255.0,
                        a: 1.0,
                    };
                    shape = shape.rect([lx, ly, bw, bh], color);
                }
            }
            shape
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rune::{Cx, Env, Runtime};

    use super::*;
    use crate::model::PALETTE;

    fn view(s: &Shot, cx: &mut Cx<Shot>) -> El { draw_layer(s, cx) }

    fn shot(tool: Tool) -> Shot {
        let mut s = Shot::new(Arc::default(), Default::default(), (800.0, 600.0));
        s.phase = Phase::Editing;
        s.tool = tool;
        s.selection = Some(Rect::new(100.0, 100.0, 300.0, 200.0));
        s.items = vec![Annot::Text { at: [150.0, 150.0], text: "Hi".into(), color: PALETTE[0], size: 22.0 }];
        s
    }

    fn runtime(s: Shot) -> Runtime<Shot> {
        let mut rt = Runtime::new(s, view, (800.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    #[test]
    fn move_tool_selects_and_drags_an_item() {
        let mut rt = runtime(shot(Tool::Move));
        rt.pointer_down(160.0, 160.0);
        rt.pointer_move(200.0, 190.0);
        rt.pointer_up(200.0, 190.0);
        rt.frame(0.0);
        assert_eq!(rt.state.selected, Some(0));
        match &rt.state.items[0] {
            Annot::Text { at, .. } => {
                assert!((at[0] - 190.0).abs() < 0.01 && (at[1] - 180.0).abs() < 0.01, "at {at:?}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn delete_button_removes_the_selected_item() {
        let mut rt = runtime(shot(Tool::Move));
        rt.pointer_down(160.0, 160.0);
        rt.pointer_up(160.0, 160.0);
        rt.frame(0.0);
        assert_eq!(rt.state.selected, Some(0));
        let (x, y) = rt.find("ann/delete").expect("delete button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.items.is_empty());
        assert_eq!(rt.state.selected, None);
    }

    #[test]
    fn text_tool_click_re_edits_and_commit_replaces_in_place() {
        let mut s = shot(Tool::Text);
        if let Annot::Text { color, size, .. } = &mut s.items[0] {
            *color = PALETTE[4];
            *size = 32.0;
        }
        let mut rt = runtime(s);

        rt.pointer_down(160.0, 160.0);
        rt.pointer_up(160.0, 160.0);
        rt.frame(0.0);
        assert_eq!(rt.state.selected, Some(0));
        let draft = rt.state.text.as_ref().expect("re-edit draft");
        assert_eq!(draft.replaces, Some(0));
        assert_eq!(draft.edit.text, "Hi");
        assert_eq!(draft.edit.range().1, "Hi".len(), "caret at end");

        rt.state.text.as_mut().expect("draft").edit.replace_text("Changed");
        commit_text(&mut rt.state);
        match &rt.state.items[0] {
            Annot::Text { text, color, size, .. } => {
                assert_eq!(text, "Changed");
                assert_eq!(*color, PALETTE[4]);
                assert_eq!(*size, 32.0);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(rt.state.text.is_none());
    }
}

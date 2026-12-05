//! Lightshot-style toolbars around the selection: a vertical tool column (tools, colour, width or
//! text size, undo/redo) and a horizontal action bar (one button per configured macro, Copy, Save,
//! Close), plus the prompt popover of a macro that asks for one.

use rune::{
    Color, Cursor, Cx, El, Key, LineCap, Shape, TextStyle, canvas, col, el, row, spacer, text,
};

use crate::actions;
use crate::config::{self, Config};
use crate::model::{Annot, PALETTE, Phase, Shot, TEXT_SIZES, Tool, WIDTHS};

/// The vertical column: 32 pt buttons, 6 pt inset, 2 pt gap.
const TOOL_W: f32 = 44.0;
const TOOL_H: f32 = 478.0;
/// The action bar: 32 pt buttons, 6 pt inset, 5 pt gap.
const BAR_H: f32 = 44.0;
const BAR_PAD: f32 = 6.0;
const BAR_GAP: f32 = 5.0;
const COPY_W: f32 = 86.0;
const SAVE_W: f32 = 80.0;
const CLOSE_W: f32 = 36.0;
/// The Ask popover.
const ASK_W: f32 = 420.0;
const ASK_H: f32 = 150.0;
/// Gap between the selection and its chrome.
const GAP: f32 = 8.0;

const HUD: Color = Color { r: 0.12, g: 0.12, b: 0.14, a: 0.94 };
const BORDER: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.08 };

fn accent() -> Color { Color { r: 0.12, g: 0.50, b: 1.0, a: 1.0 } }
fn accent_hover() -> Color { Color { r: 0.22, g: 0.58, b: 1.0, a: 1.0 } }
fn accent_press() -> Color { Color { r: 0.08, g: 0.42, b: 0.92, a: 1.0 } }

fn panel_shadow() -> Color { Color { r: 0.0, g: 0.0, b: 0.0, a: 0.45 } }

pub fn toolbars(s: &Shot, cx: &mut Cx<Shot>) -> El {
    let _ = cx;
    if s.phase != Phase::Editing {
        return el().key("tb");
    }
    let Some(sel) = s.selection else { return el().key("tb") };
    let (sw, sh) = s.size;

    let mut root = el().key("tb").absolute(0.0, 0.0).size(sw, sh);
    let cfg = config::get(&s.config);

    // ── Vertical tool column, just right of the selection or inside/left when it doesn't fit.
    let mut tx = sel.right() + GAP;
    if tx + TOOL_W > sw {
        tx = if sel.x - GAP - TOOL_W >= 0.0 { sel.x - GAP - TOOL_W } else { (sel.right() - GAP - TOOL_W).max(0.0) };
    }
    let ty = sel.y.clamp(0.0, (sh - TOOL_H).max(0.0));
    root = root.child(tool_column(s, tx, ty));

    // ── Action bar below the selection (above, or inside the bottom, when there is no room).
    let bw = bar_width(&cfg);
    let mut ay = sel.bottom() + GAP;
    if ay + BAR_H > sh {
        ay = if sel.y - GAP - BAR_H >= 0.0 { sel.y - GAP - BAR_H } else { (sel.bottom() - GAP - BAR_H).max(0.0) };
    }
    let ax = (sel.right() - bw).clamp(0.0, (sw - bw).max(0.0));
    root = root.child(action_bar(&cfg, ax, ay));

    // ── Ask popover, anchored under the action bar (kept on screen).
    if s.ask.is_some() {
        let px = (ax + bw - ASK_W).clamp(0.0, (sw - ASK_W).max(0.0));
        let mut py = ay + BAR_H + GAP;
        if py + ASK_H > sh {
            py = if ay - GAP - ASK_H >= 0.0 { ay - GAP - ASK_H } else { (sh - ASK_H - GAP).max(0.0) };
        }
        root = root.child(ask_popover(s, px, py));
    }
    root
}

// ── Tool column ────────────────────────────────────────────────────────────────────────────────

fn tool_column(s: &Shot, x: f32, y: f32) -> El {
    let mut column = col().key("tb/tools").absolute(x, y).size(TOOL_W, TOOL_H)
        .padding(6.0).gap(2.0).center()
        .radius(10.0).fill(HUD).border(1.0, BORDER).shadow(8.0, 18.0, panel_shadow())
        .hit().on_press(|_: &mut Shot| {});
    for tool in Tool::ALL {
        column = column.child(tool_button(tool, s.tool == tool));
    }
    column
        .child(separator("tb/sep-tools"))
        .child(color_grid(s))
        .child(if text_active(s) { text_size_row(s) } else { width_row(s) })
        .child(separator("tb/sep-history"))
        .child(history_button("tb/undo", "Undo", undo_shape(), !s.items.is_empty(), false))
        .child(history_button("tb/redo", "Redo", redo_shape(), !s.redo.is_empty(), true))
}

fn tool_button(tool: Tool, selected: bool) -> El {
    let ink = if selected { Color::WHITE } else { Color::WHITE.alpha(0.92) };
    el().key(format!("tb/tool/{}", tool.shortcut()))
        .size(32.0, 32.0).radius(7.0).center()
        .fill(if selected { accent() } else { Color::TRANSPARENT })
        .hover_fill(if selected { accent_hover() } else { Color::WHITE.alpha(0.10) })
        .press_fill(if selected { accent_press() } else { Color::WHITE.alpha(0.16) })
        .role("button").label(tool.label()).help(tool.label()).cursor(Cursor::Pointer)
        .child(canvas(tool_shape(tool, ink)).size(18.0, 18.0))
        .on_press(move |s: &mut Shot| {
            crate::editor::annotate::commit_text(s);
            s.tool = tool;
        })
}

fn separator(key: &'static str) -> El {
    el().key(key).w_full().h(1.0).fill(Color::WHITE.alpha(0.10))
}

fn color_grid(s: &Shot) -> El {
    let mut grid = col().key("tb/colors").gap(2.0).center();
    for start in (0..PALETTE.len()).step_by(2) {
        let mut r = row().gap(2.0);
        for i in start..(start + 2).min(PALETTE.len()) {
            r = r.child(swatch(i, PALETTE[i] == s.color));
        }
        grid = grid.child(r);
    }
    grid
}

const COLOR_NAMES: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "White", "Black"];

fn swatch(i: usize, selected: bool) -> El {
    let tip = format!("{} stroke", COLOR_NAMES[i]);
    el().key(format!("tb/color/{i}")).size(14.0, 14.0).radius(7.0).fill(PALETTE[i])
        .border(if selected { 2.0 } else { 1.0 }, if selected { accent() } else { Color::WHITE.alpha(0.22) })
        .hover_brightness(1.12).cursor(Cursor::Pointer)
        .role("button").label(tip.clone()).help(tip)
        .on_press(move |s: &mut Shot| {
            s.color = PALETTE[i];
            apply_selected(s, |a| a.set_color(PALETTE[i]));
        })
}

fn width_row(s: &Shot) -> El {
    let mut r = row().key("tb/widths").size(32.0, 22.0).gap(1.0).center();
    for (i, w) in WIDTHS.iter().enumerate() {
        let selected = (s.width - *w).abs() < 0.1;
        let d = [4.0, 6.5, 9.0][i];
        let tip = format!("{} pt stroke", *w as i32);
        r = r.child(
            el().key(format!("tb/width/{i}")).size(10.0, 22.0).radius(5.0).center()
                .fill(if selected { Color::WHITE.alpha(0.16) } else { Color::TRANSPARENT })
                .hover_fill(Color::WHITE.alpha(0.10)).cursor(Cursor::Pointer)
                .role("button").label(tip.clone()).help(tip)
                .child(el().size(d, d).radius(d * 0.5).fill(if selected { Color::WHITE } else { Color::WHITE.alpha(0.5) }))
                .on_press(move |s: &mut Shot| {
                    s.width = WIDTHS[i];
                    apply_selected(s, |a| a.set_width(WIDTHS[i]));
                }),
        );
    }
    r
}

/// The text tool is active, or a text annotation is selected.
fn text_active(s: &Shot) -> bool {
    s.tool == Tool::Text || s.selected.and_then(|i| s.items.get(i)).is_some_and(|a| a.is_text())
}

/// Pick the font size for the draft (`s.text_size`) and for a selected text annotation.
fn text_size_row(s: &Shot) -> El {
    let current = s
        .selected
        .and_then(|i| s.items.get(i))
        .and_then(|a| match a {
            Annot::Text { size, .. } => Some(*size),
            _ => None,
        })
        .unwrap_or(s.text_size);
    let mut r = row().key("tb/text-sizes").size(32.0, 22.0).gap(1.0).center();
    for (i, size) in TEXT_SIZES.iter().enumerate() {
        let selected = (current - *size).abs() < 0.1;
        let tip = format!("{} pt text", *size as i32);
        r = r.child(
            el().key(format!("tb/text-size/{i}")).size(7.0, 22.0).radius(4.0).center()
                .fill(if selected { Color::WHITE.alpha(0.16) } else { Color::TRANSPARENT })
                .hover_fill(Color::WHITE.alpha(0.10)).cursor(Cursor::Pointer)
                .role("button").label(tip.clone()).help(tip)
                .child(text("A").font(TextStyle::new([9.0, 11.0, 13.0, 15.0][i], 700.0))
                    .color(if selected { Color::WHITE } else { Color::WHITE.alpha(0.55) }))
                .on_press(move |s: &mut Shot| {
                    s.text_size = TEXT_SIZES[i];
                    apply_selected(s, |a| a.set_text_size(TEXT_SIZES[i]));
                }),
        );
    }
    r
}

/// Apply a change (colour, width, size) to the selected annotation, if any.
fn apply_selected(s: &mut Shot, edit: impl FnOnce(&mut Annot)) {
    if let Some(a) = s.selected.and_then(|i| s.items.get_mut(i)) {
        edit(a);
    }
}

fn history_button(key: &'static str, tip: &'static str, shape: Shape, enabled: bool, redo: bool) -> El {
    let button = el().key(key).size(32.0, 32.0).radius(7.0).center()
        .fill(Color::TRANSPARENT)
        .hover_fill(Color::WHITE.alpha(0.10)).press_fill(Color::WHITE.alpha(0.16))
        .cursor(Cursor::Pointer)
        .role("button").label(tip).help(tip)
        .child(canvas(shape).size(18.0, 18.0));
    if !enabled {
        return button.opacity(0.35);
    }
    if redo { button.on_press(|s: &mut Shot| s.redo()) } else { button.on_press(|s: &mut Shot| s.undo()) }
}

// ── Action bar ─────────────────────────────────────────────────────────────────────────────────

fn macro_width(name: &str) -> f32 {
    (name.chars().count() as f32 * 7.0 + 46.0).clamp(84.0, 190.0)
}

fn bar_width(cfg: &Config) -> f32 {
    let macros: f32 = cfg.macros.iter().filter(|m| m.enabled).map(|m| macro_width(&m.name)).sum();
    let count = cfg.macros.iter().filter(|m| m.enabled).count();
    BAR_PAD * 2.0 + macros + COPY_W + SAVE_W + CLOSE_W + BAR_GAP * (count as f32 + 2.0)
}

fn action_bar(cfg: &Config, x: f32, y: f32) -> El {
    let mut bar = row().key("tb/actions").absolute(x, y).size(bar_width(cfg), BAR_H)
        .padding(BAR_PAD).gap(BAR_GAP).center_y()
        .radius(10.0).fill(HUD).border(1.0, BORDER).shadow(8.0, 18.0, panel_shadow())
        .hit().on_press(|_: &mut Shot| {});
    // `i` stays the index into `cfg.macros`, which the prompt popover and run_macro use.
    for (n, (i, m)) in cfg.macros.iter().enumerate().filter(|(_, m)| m.enabled).enumerate() {
        let accent = n == 0;
        bar = bar.child(
            action_button(
                format!("tb/macro/{i}"),
                m.name.clone(),
                format!("Run {}", m.name),
                macro_width(&m.name),
                if accent { sparkle_shape() } else { terminal_shape() },
                accent,
            )
            .on_press_tx(move |s: &mut Shot, tx| {
                let asks = config::get(&s.config).macros.get(i).is_some_and(|m| m.asks_prompt());
                if asks {
                    s.ask_macro = i;
                    s.ask = Some(rune::TextEdit::new(""));
                } else {
                    actions::run_macro(s, tx, i, None);
                }
            }),
        );
    }
    bar
        .child(
            action_button("tb/copy", "Copy", "Copy (⌘C)", COPY_W, copy_shape(), false)
                .on_press_tx(|s: &mut Shot, tx| actions::copy(s, tx)),
        )
        .child(
            action_button("tb/save", "Save", "Save (⌘S)", SAVE_W, save_shape(), false)
                .on_press_tx(|s: &mut Shot, tx| actions::save(s, tx)),
        )
        .child(close_button())
}

fn action_button(
    key: impl Into<String>,
    label: impl Into<String>,
    tip: impl Into<String>,
    width: f32,
    shape: Shape,
    is_accent: bool,
) -> El {
    let label = label.into();
    let tip = tip.into();
    el().key(key).size(width, 32.0).px(10.0).radius(7.0).center_y().gap(6.0)
        .fill(if is_accent { accent() } else { Color::TRANSPARENT })
        .hover_fill(if is_accent { accent_hover() } else { Color::WHITE.alpha(0.10) })
        .press_fill(if is_accent { accent_press() } else { Color::WHITE.alpha(0.16) })
        .cursor(Cursor::Pointer)
        .role("button").label(tip.clone()).help(tip)
        .child(canvas(shape).size(16.0, 16.0))
        .child(text(label).font(TextStyle::new(12.5, 600.0)).color(Color::WHITE))
}

fn close_button() -> El {
    el().key("tb/close").size(36.0, 32.0).radius(7.0).center()
        .fill(Color::TRANSPARENT)
        .hover_fill(Color { r: 1.0, g: 0.27, b: 0.27, a: 0.18 })
        .press_fill(Color { r: 1.0, g: 0.27, b: 0.27, a: 0.28 })
        .cursor(Cursor::Pointer)
        .role("button").label("Close (Esc)").help("Close (Esc)")
        .child(canvas(close_shape()).size(15.0, 15.0))
        .on_press(|s: &mut Shot| actions::close(s))
}

// ── Ask popover ───────────────────────────────────────────────────────────────────────────────

fn ask_popover(s: &Shot, x: f32, y: f32) -> El {
    let edit = s.ask.as_ref().expect("ask popover open");
    let name = config::get(&s.config).macros.get(s.ask_macro).map(|m| m.name.clone()).unwrap_or_else(|| "Macro".into());
    let field = text_input(edit)
        .key("tb/ask/input").label(format!("{name} prompt"))
        .placeholder("Type a prompt…", Color::WHITE.alpha(0.35))
        .w_full().h_full().color(Color::WHITE).caret_color(Color::WHITE)
        .autofocus()
        .on_edit(|s: &mut Shot| s.ask.as_mut().expect("ask popover open"))
        .on_input_key(|s: &mut Shot, ev, _tx| {
            if ev.key == Key::Escape { s.ask = None; true } else { false }
        })
        .on_submit(|s: &mut Shot, tx| actions::submit_ask(s, tx));

    let send = row().key("tb/ask/send").h(26.0).px(12.0).center().radius(7.0)
        .fill(accent()).hover_fill(accent_hover()).press_fill(accent_press())
        .cursor(Cursor::Pointer)
        .role("button").label("Send").help("Send (Enter)")
        .child(text("Send").font(TextStyle::new(12.0, 600.0)).color(Color::WHITE))
        .on_press_tx(|s: &mut Shot, tx| actions::submit_ask(s, tx));

    col().key("tb/ask/panel").absolute(x, y).size(ASK_W, ASK_H)
        .padding(14.0).gap(8.0)
        .radius(10.0).fill(HUD).border(1.0, BORDER).shadow(10.0, 24.0, panel_shadow())
        .hit().on_press(|_: &mut Shot| {})
        .on_escape(|s: &mut Shot, _tx| s.ask = None)
        .child(text(name)
            .font(TextStyle::new(13.0, 600.0)).color(Color::WHITE))
        .child(
            el().w_full().grow(1.0).min_h(56.0).radius(8.0)
                .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.34 })
                .border(1.0, Color::WHITE.alpha(0.14))
                .px(10.0).py(8.0).center_y()
                .child(field),
        )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text("Enter to send · Esc to cancel")
                    .font(TextStyle::new(11.0, 400.0)).color(Color::WHITE.alpha(0.45)))
                .child(spacer())
                .child(send),
        )
}

fn text_input(edit: &rune::TextEdit) -> El {
    rune::text_input(edit, TextStyle::new(13.0, 400.0))
}

// ── Icons (18 pt view box, SVG path data) ─────────────────────────────────────────────────────

fn tool_shape(tool: Tool, ink: Color) -> Shape {
    let stroke = |d: &str| Shape::new().stroke_svg(d, 1.7, LineCap::Round, ink);
    match tool {
        Tool::Move => Shape::new().fill_svg(
            "M9 1.5 L11.7 4.2 H10.2 V7.8 H13.8 V6.3 L16.5 9 L13.8 11.7 V10.2 H10.2 V13.8 H11.7 L9 16.5 L6.3 13.8 H7.8 V10.2 H4.2 V11.7 L1.5 9 L4.2 6.3 V7.8 H7.8 V4.2 H6.3 Z",
            ink,
        ),
        Tool::Pen => Shape::new()
            .stroke_svg("M3.2 14.8 L4.1 11.2 L11.9 3.4 A1.9 1.9 0 0 1 14.6 6.1 L6.8 13.9 Z", 1.5, LineCap::Round, ink)
            .stroke_svg("M10.6 4.7 L13.3 7.4", 1.5, LineCap::Round, ink),
        Tool::Line => Shape::new().line([3.5, 14.5], [14.5, 3.5], 1.9, LineCap::Round, ink),
        Tool::Arrow => Shape::new()
            .stroke_svg("M3.5 14.5 L14 4", 1.8, LineCap::Round, ink)
            .stroke_svg("M8.6 4 H14 V9.4", 1.8, LineCap::Round, ink),
        Tool::Rect => stroke("M5.2 3.6 H12.8 A1.6 1.6 0 0 1 14.4 5.2 V12.8 A1.6 1.6 0 0 1 12.8 14.4 H5.2 A1.6 1.6 0 0 1 3.6 12.8 V5.2 A1.6 1.6 0 0 1 5.2 3.6 Z"),
        Tool::Ellipse => stroke("M9 3.4 C12.9 3.4 15.6 5.9 15.6 9 C15.6 12.1 12.9 14.6 9 14.6 C5.1 14.6 2.4 12.1 2.4 9 C2.4 5.9 5.1 3.4 9 3.4 Z"),
        Tool::Marker => Shape::new()
            .stroke_svg("M4.4 13.6 L13.6 4.4", 4.4, LineCap::Round, ink)
            .stroke_svg("M12.1 2.9 L15.1 5.9", 1.3, LineCap::Round, ink),
        Tool::Text => stroke("M3.6 4 H14.4 M9 4 V14.6"),
        Tool::Pixelate => Shape::new().fill_svg(
            "M2.4 2.4 H6.6 V6.6 H2.4 Z M11.4 2.4 H15.6 V6.6 H11.4 Z M7 7 H11 V11 H7 Z M2.4 11.4 H6.6 V15.6 H2.4 Z M11.4 11.4 H15.6 V15.6 H11.4 Z",
            ink,
        ),
    }
}

fn undo_shape() -> Shape {
    let ink = Color::WHITE.alpha(0.92);
    Shape::new()
        .stroke_svg("M6 3.2 L2.6 6.6 L6 10", 1.7, LineCap::Round, ink)
        .stroke_svg("M2.6 6.6 H10.4 A4.4 4.4 0 0 1 10.4 15.4 H7.4", 1.7, LineCap::Round, ink)
}

fn redo_shape() -> Shape {
    let ink = Color::WHITE.alpha(0.92);
    Shape::new()
        .stroke_svg("M12 3.2 L15.4 6.6 L12 10", 1.7, LineCap::Round, ink)
        .stroke_svg("M15.4 6.6 H7.6 A4.4 4.4 0 0 0 7.6 15.4 H10.6", 1.7, LineCap::Round, ink)
}

fn sparkle_shape() -> Shape {
    Shape::new().fill_svg(
        "M9 1.8 L10.5 6.6 L15.3 8.1 L10.5 9.6 L9 14.4 L7.5 9.6 L2.7 8.1 L7.5 6.6 Z",
        Color::WHITE,
    )
}

fn terminal_shape() -> Shape {
    let ink = Color::WHITE.alpha(0.92);
    Shape::new()
        .stroke_svg("M3.4 5 L7.4 9 L3.4 13", 1.7, LineCap::Round, ink)
        .stroke_svg("M9.6 13 H14.6", 1.7, LineCap::Round, ink)
}

fn copy_shape() -> Shape {
    let ink = Color::WHITE.alpha(0.92);
    Shape::new()
        .stroke_svg("M3 3 H11 V11 H3 Z", 1.6, LineCap::Round, ink)
        .stroke_svg("M6.5 6.5 H15 V15 H6.5 Z", 1.6, LineCap::Round, ink)
}

fn save_shape() -> Shape {
    let ink = Color::WHITE.alpha(0.92);
    Shape::new().stroke_svg(
        "M9 2.4 V11.2 M5.6 7.8 L9 11.2 L12.4 7.8 M3.2 14.6 H14.8",
        1.7,
        LineCap::Round,
        ink,
    )
}

fn close_shape() -> Shape {
    Shape::new().stroke_svg(
        "M5 5 L13 13 M13 5 L5 13",
        1.7,
        LineCap::Round,
        Color::WHITE.alpha(0.92),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rune::{Env, KeyEvent, Runtime, TextEdit};

    use super::*;
    use crate::model::{Rect, TextDraft};

    fn view(s: &Shot, cx: &mut Cx<Shot>) -> El { toolbars(s, cx) }

    fn shot() -> Shot {
        let mut s = Shot::new(Arc::default(), Default::default(), (800.0, 600.0));
        s.phase = Phase::Editing;
        s.selection = Some(Rect::new(100.0, 100.0, 300.0, 200.0));
        s
    }

    fn tool_center(tool: Tool) -> (f32, f32) {
        let index = Tool::ALL.iter().position(|t| *t == tool).unwrap() as f32;
        (430.0, 100.0 + 6.0 + index * 34.0 + 16.0)
    }

    #[test]
    fn clicking_a_tool_commits_text_and_switches() {
        let mut s = shot();
        s.text = Some(TextDraft { at: [10.0, 10.0], edit: TextEdit::new("hi"), replaces: None });
        let mut rt = Runtime::new(s, view, (800.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = tool_center(Tool::Arrow);
        rt.pointer_move(x, y);
        assert_eq!(rt.cursor(), Cursor::Pointer);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.tool, Tool::Arrow);
        assert!(rt.state.text.is_none());
    }

    #[test]
    fn escape_closes_the_ask_popover() {
        let mut s = shot();
        s.ask = Some(TextEdit::new("What is wrong?"));
        let mut rt = Runtime::new(s, view, (800.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.0);
        assert!(rt.state.ask.is_none());
    }
}

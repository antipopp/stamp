//! Selection: drawing a new rectangle, moving it, resizing it from eight grips, and the chrome
//! around it (dimming outside, border, live size label, crosshair while selecting).

use rune::{Color, Cursor, El, Phase as DragPhase, el, text};

use crate::model::{Grip, Phase, Rect, Shot, Tool};

/// Full-screen hit layer: a drag anywhere outside the current selection draws a new one.
pub fn select_layer(s: &Shot) -> El {
    el()
        .key("sel/select")
        .size(s.size.0, s.size.1)
        .pin(Some(0.0), Some(0.0), None, None)
        .hit()
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(|s: &mut Shot, p, tx| {
            s.pointer.set([p.window_x, p.window_y]);
            tx.live_only();
        })
        .on_drag(|s: &mut Shot, d, tx| {
            tx.instant();
            match d.phase {
                DragPhase::Down => {
                    // In Move mode a press inside the selection drags it instead of starting a new one.
                    if s.tool == Tool::Move
                        && let Some(sel) = s.selection
                        && sel.contains([d.start_x, d.start_y])
                    {
                        s.grip = Some((Grip::Move, sel));
                        return;
                    }
                    s.grip = Some((Grip::New, s.selection.unwrap_or_default()));
                    s.selection = Some(Rect::from_points([d.start_x, d.start_y], [d.x, d.y]));
                }
                DragPhase::Move => match s.grip.map(|(g, _)| g) {
                    Some(Grip::Move) => {
                        let Some((_, start)) = s.grip else { return };
                        s.selection = Some(
                            Rect { x: start.x + d.dx, y: start.y + d.dy, ..start }.clamped(s.size),
                        );
                    }
                    Some(Grip::New) => {
                        s.selection = Some(Rect::from_points([d.start_x, d.start_y], [d.x, d.y]));
                    }
                    _ => {}
                },
                DragPhase::Up => {
                    let grip = s.grip.take();
                    let Some((grip, start)) = grip else { return };
                    if d.cancelled() {
                        s.selection = saved_selection(start);
                        return;
                    }
                    match grip {
                        Grip::New => {
                            let tiny = s.selection.is_none_or(|r| r.w < 4.0 && r.h < 4.0);
                            if tiny {
                                // A click while selecting clears; in editing it keeps the old box.
                                s.selection =
                                    if s.phase == Phase::Selecting { None } else { saved_selection(start) };
                            } else {
                                s.phase = Phase::Editing;
                            }
                        }
                        Grip::Move => {}
                        _ => {}
                    }
                }
            }
        })
}

/// Dimming outside the selection, selection border, size label and the eight resize grips.
pub fn chrome_layer(s: &Shot) -> El {
    let (w, h) = s.size;
    let scale = s.scale();
    let mut root = el().key("sel/chrome").size(w, h).pin(Some(0.0), Some(0.0), None, None);

    let Some(r) = s.selection else {
        root = root.child(dim(0.0, 0.0, w, h));
        if s.phase == Phase::Selecting {
            root = root.child(
                el().key("sel/hint-pill")
                    .pin(None, Some(24.0), None, None)
                    .w_full()
                    .center()
                    .child(pill().child(text("Drag to capture · Esc to cancel").color(Color::WHITE))),
            );
        }
        return root;
    };

    // Dim everything outside the selection, as four bands around it.
    let right = r.right();
    let bottom = r.bottom();
    root = root
        .child(dim(0.0, 0.0, w, r.y))
        .child(dim(0.0, bottom, w, h - bottom))
        .child(dim(0.0, r.y, r.x, r.h))
        .child(dim(right, r.y, w - right, r.h));

    // Solid inner border and a dashed dark line just outside it.
    root = root.child(
        el()
            .key("sel/outline")
            .pin(Some((r.x - 1.0).max(0.0)), Some((r.y - 1.0).max(0.0)), None, None)
            .size(r.w + 2.0, r.h + 2.0)
            .border(1.0, Color::BLACK.alpha(0.55))
            .border_dash(4.0, 3.0),
    );
    root = root.child(
        el()
            .key("sel/border")
            .pin(Some(r.x), Some(r.y), None, None)
            .size(r.w, r.h)
            .border(1.0, Color::WHITE.alpha(0.95)),
    );

    // Physical-pixel size label above the top-left corner (below when there is no room).
    let label = format!("{} × {}", (r.w * scale).round() as i32, (r.h * scale).round() as i32);
    let label_y = if r.y > 28.0 { r.y - 26.0 } else { bottom + 6.0 };
    root = root.child(
        el()
            .key("sel/size")
            .pin(Some(r.x), Some(label_y), None, None)
            .child(pill().child(text(label).color(Color::WHITE))),
    );

    if s.phase == Phase::Editing {
        for (grip, key, cursor) in GRIPS {
            let (x, y) = grip_position(r, grip);
            let g = grip;
            root = root.child(
                el()
                    .key(key)
                    .pin(Some(x), Some(y), None, None)
                    .size(8.0, 8.0)
                    .fill(Color::WHITE)
                    .border(1.0, Color::BLACK.alpha(0.75))
                    .hit()
                    .cursor(cursor)
                    .on_drag(move |s: &mut Shot, d, tx| {
                        tx.instant();
                        match d.phase {
                            DragPhase::Down => {
                                if let Some(sel) = s.selection {
                                    s.grip = Some((g, sel));
                                }
                            }
                            DragPhase::Move => {
                                if let Some((stored, start)) = s.grip
                                    && stored == g
                                {
                                    s.selection =
                                        Some(resize(start, g, d.dx, d.dy, s.size));
                                }
                            }
                            DragPhase::Up => {
                                if d.cancelled() {
                                    if let Some((_, start)) = s.grip {
                                        s.selection = Some(start);
                                    }
                                }
                                s.grip = None;
                            }
                        }
                    }),
            );
        }
    }

    root
}

fn dim(x: f32, y: f32, w: f32, h: f32) -> El {
    el().pin(Some(x), Some(y), None, None).size(w.max(0.0), h.max(0.0)).fill(Color::BLACK.alpha(0.45))
}

fn pill() -> El {
    el().px(8.0).py(4.0).radius(6.0).fill(Color { r: 0.08, g: 0.08, b: 0.1, a: 0.92 })
}

/// The last real selection saved in the drag's `grip` field; a zero-size rect means "still none".
fn saved_selection(start: Rect) -> Option<Rect> {
    if start.w > 0.0 || start.h > 0.0 { Some(start) } else { None }
}

/// New selection rect while dragging `grip` from the selection `start` that existed at press time.
fn resize(start: Rect, grip: Grip, dx: f32, dy: f32, screen: (f32, f32)) -> Rect {
    let (left, top, right, bottom) = (start.x, start.y, start.right(), start.bottom());
    let (moving, fixed) = match grip {
        Grip::NW => ([left + dx, top + dy], [right, bottom]),
        Grip::N => ([left, top + dy], [right, bottom]),
        Grip::NE => ([right + dx, top + dy], [left, bottom]),
        Grip::E => ([right + dx, top], [left, bottom]),
        Grip::SE => ([right + dx, bottom + dy], [left, top]),
        Grip::S => ([left, bottom + dy], [right, top]),
        Grip::SW => ([left + dx, bottom + dy], [right, top]),
        Grip::W => ([left + dx, top], [right, bottom]),
        Grip::New | Grip::Move => ([left, top], [right, bottom]),
    };
    let clamp = |p: [f32; 2]| [p[0].clamp(0.0, screen.0), p[1].clamp(0.0, screen.1)];
    let mut rect = Rect::from_points(clamp(moving), clamp(fixed));
    rect.w = rect.w.max(1.0);
    rect.h = rect.h.max(1.0);
    rect.clamped(screen)
}

/// Top-left of each 8×8 grip, centred on the selection's corners and edges.
fn grip_position(r: Rect, grip: Grip) -> (f32, f32) {
    const HALF: f32 = 4.0;
    let cx = r.x + r.w * 0.5 - HALF;
    let cy = r.y + r.h * 0.5 - HALF;
    let (x, y) = match grip {
        Grip::NW => (r.x, r.y),
        Grip::N => (cx, r.y),
        Grip::NE => (r.right(), r.y),
        Grip::E => (r.right(), cy),
        Grip::SE => (r.right(), r.bottom()),
        Grip::S => (cx, r.bottom()),
        Grip::SW => (r.x, r.bottom()),
        Grip::W => (r.x, cy),
        Grip::New | Grip::Move => return (0.0, 0.0),
    };
    (x - HALF, y - HALF)
}

const GRIPS: [(Grip, &str, Cursor); 8] = [
    (Grip::NW, "sel/grip-nw", Cursor::ResizeNwse),
    (Grip::N, "sel/grip-n", Cursor::ResizeNs),
    (Grip::NE, "sel/grip-ne", Cursor::ResizeNesw),
    (Grip::E, "sel/grip-e", Cursor::ResizeEw),
    (Grip::SE, "sel/grip-se", Cursor::ResizeNwse),
    (Grip::S, "sel/grip-s", Cursor::ResizeNs),
    (Grip::SW, "sel/grip-sw", Cursor::ResizeNesw),
    (Grip::W, "sel/grip-w", Cursor::ResizeEw),
];

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rune::{Cx, Env, Runtime};

    use super::*;

    fn view(s: &Shot, _: &mut Cx<Shot>) -> El {
        el().w_full().h_full().child(select_layer(s)).child(chrome_layer(s))
    }

    fn runtime(s: Shot) -> Runtime<Shot> {
        let mut rt = Runtime::new(s, view, (800.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    fn assert_rect(actual: Option<Rect>, expected: Rect) {
        let a = actual.expect("selection");
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(
            close(a.x, expected.x) && close(a.y, expected.y) && close(a.w, expected.w) && close(a.h, expected.h),
            "{a:?} != {expected:?}"
        );
    }

    #[test]
    fn drag_creates_a_selection_and_enters_editing() {
        let mut s = Shot::new(Arc::default(), Default::default(), (800.0, 600.0));
        s.phase = Phase::Selecting;
        let mut rt = runtime(s);
        rt.pointer_down(100.0, 100.0);
        rt.pointer_move(300.0, 250.0);
        rt.pointer_up(300.0, 250.0);
        rt.frame(0.0);
        assert_eq!(rt.state.phase, Phase::Editing);
        assert_rect(rt.state.selection, Rect::new(100.0, 100.0, 200.0, 150.0));
    }

    #[test]
    fn dragging_the_se_grip_resizes_and_flipping_past_the_opposite_edge_normalises() {
        let mut s = Shot::new(Arc::default(), Default::default(), (800.0, 600.0));
        s.phase = Phase::Editing;
        s.selection = Some(Rect::new(100.0, 100.0, 200.0, 150.0));
        let mut rt = runtime(s);

        let (x, y) = rt.find("sel/grip-se").expect("se grip");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 100.0, y + 60.0);
        rt.pointer_up(x + 100.0, y + 60.0);
        rt.frame(0.0);
        assert_rect(rt.state.selection, Rect::new(100.0, 100.0, 300.0, 210.0));

        let (x, y) = rt.find("sel/grip-nw").expect("nw grip");
        rt.pointer_down(x, y);
        // The NW corner crosses the fixed SE corner (400, 310) and the rect normalises.
        rt.pointer_move(x + 350.0, y + 260.0);
        rt.pointer_up(x + 350.0, y + 260.0);
        rt.frame(0.0);
        assert_rect(rt.state.selection, Rect::new(400.0, 310.0, 50.0, 50.0));
    }

    #[test]
    fn move_tool_drags_the_selection_inside_a_press() {
        let mut s = Shot::new(Arc::default(), Default::default(), (800.0, 600.0));
        s.phase = Phase::Editing;
        s.tool = Tool::Move;
        s.selection = Some(Rect::new(100.0, 100.0, 200.0, 150.0));
        let mut rt = runtime(s);
        rt.pointer_down(200.0, 200.0);
        rt.pointer_move(250.0, 230.0);
        rt.pointer_up(250.0, 230.0);
        rt.frame(0.0);
        assert_rect(rt.state.selection, Rect::new(150.0, 130.0, 200.0, 150.0));
    }
}

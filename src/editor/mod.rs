//! The full-screen overlay view: frozen screenshot, selection chrome, annotation layers and
//! toolbars. Layer order (later children paint on top and win hit tests):
//!
//! 1. the frozen screenshot, full display;
//! 2. `annotate::export_layer`: the keyed `"export"` subtree, cropped to the selection, holding
//!    the screenshot crop plus every annotation. Actions capture exactly this subtree;
//! 3. `selection::select_layer`: full-screen hit area that draws a new selection;
//! 4. `annotate::draw_layer`: hit area over the selection that draws with the current tool;
//! 5. `selection::chrome_layer`: dimming outside the selection, border, size label, resize grips;
//! 6. `toolbar::toolbars`: tool column, action bar, "Ask OpenCode" popover;
//! 7. the toast.

pub mod annotate;
pub mod geometry;
pub mod selection;
pub mod toolbar;

use rune::{Color, Cx, El, el, text};

use crate::model::{Phase, Shot};

pub fn view(s: &Shot, cx: &mut Cx<Shot>) -> El {
    let (w, h) = s.size;
    let mut root = el().key("stamp-root").w_full().h_full().fill(Color::BLACK);
    if s.phase == Phase::Hidden {
        return root;
    }
    if let Some(image) = &s.image {
        root = root.child(el().key("screenshot").pixels(image).size(w, h).pin(Some(0.0), Some(0.0), None, None));
    }
    root = root
        .child(annotate::export_layer(s))
        .child(selection::select_layer(s))
        .child(annotate::draw_layer(s, cx))
        .child(selection::chrome_layer(s))
        .child(toolbar::toolbars(s, cx));
    if let Some(msg) = &s.toast {
        root = root.child(
            el().key("toast").pin(None, Some(24.0), None, None).w_full().center()
                .child(el().px(14.0).py(8.0).radius(10.0).fill(Color { r: 0.1, g: 0.1, b: 0.12, a: 0.92 })
                    .child(text(msg.as_str()).color(Color::WHITE))),
        );
    }
    root
}

//! Geometry of annotations: bounds, hit testing, moving and restyling.

use rune::Color;

use crate::model::{Annot, Rect};

/// Extra slop around thin strokes so they are easy to click.
const HIT_SLOP: f32 = 6.0;

fn dist_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (cx, cy) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    (cx * cx + cy * cy).sqrt()
}

fn near_polyline(p: [f32; 2], points: &[[f32; 2]], tol: f32) -> bool {
    match points {
        [] => false,
        [only] => dist_to_segment(p, *only, *only) <= tol,
        _ => points.windows(2).any(|w| dist_to_segment(p, w[0], w[1]) <= tol),
    }
}

fn points_bounds(points: &[[f32; 2]], pad: f32) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in points {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    if x0 > x1 {
        return Rect::default();
    }
    Rect::new(x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad)
}

/// Approximate laid-out size of a text annotation (no font metrics needed for hit testing).
pub fn text_extent(text: &str, size: f32) -> (f32, f32) {
    let lines: Vec<&str> = text.split('\n').collect();
    let widest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
    ((widest * size * 0.56).max(size), lines.len() as f32 * size * 1.25)
}

impl Annot {
    /// Bounding box in display points, including stroke width.
    pub fn bounds(&self) -> Rect {
        match self {
            Annot::Pen { points, width, .. } | Annot::Marker { points, width, .. } => points_bounds(points, width / 2.0),
            Annot::Line { a, b, width, .. } => points_bounds(&[*a, *b], width / 2.0),
            Annot::Arrow { a, b, width, .. } => points_bounds(&[*a, *b], (width * 4.0).max(12.0) / 2.0),
            Annot::Rect { rect, width, .. } | Annot::Ellipse { rect, width, .. } => {
                Rect::new(rect.x - width / 2.0, rect.y - width / 2.0, rect.w + width, rect.h + width)
            }
            Annot::Text { at, text, size, .. } => {
                let (w, h) = text_extent(text, *size);
                Rect::new(at[0], at[1], w, h)
            }
            Annot::Pixelate { rect } => *rect,
        }
    }

    /// Whether a click at `p` lands on this annotation. Strokes and outlines are hit near the
    /// line; text and pixelated regions anywhere inside.
    pub fn hit(&self, p: [f32; 2]) -> bool {
        match self {
            Annot::Pen { points, width, .. } | Annot::Marker { points, width, .. } => near_polyline(p, points, width / 2.0 + HIT_SLOP),
            Annot::Line { a, b, width, .. } | Annot::Arrow { a, b, width, .. } => dist_to_segment(p, *a, *b) <= width / 2.0 + HIT_SLOP,
            Annot::Rect { rect, width, .. } => {
                let tol = width / 2.0 + HIT_SLOP;
                let outer = Rect::new(rect.x - tol, rect.y - tol, rect.w + 2.0 * tol, rect.h + 2.0 * tol);
                let inner = Rect::new(rect.x + tol, rect.y + tol, rect.w - 2.0 * tol, rect.h - 2.0 * tol);
                outer.contains(p) && !(inner.w > 0.0 && inner.h > 0.0 && inner.contains(p))
            }
            Annot::Ellipse { rect, width, .. } => {
                let (rx, ry) = (rect.w / 2.0, rect.h / 2.0);
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let (cx, cy) = (rect.x + rx, rect.y + ry);
                let (nx, ny) = ((p[0] - cx) / rx, (p[1] - cy) / ry);
                let r = (nx * nx + ny * ny).sqrt();
                // Radial distance from the outline, in points along the smaller radius.
                (r - 1.0).abs() * rx.min(ry) <= width / 2.0 + HIT_SLOP
            }
            Annot::Text { .. } | Annot::Pixelate { .. } => self.bounds().contains(p),
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let shift = |p: &mut [f32; 2]| {
            p[0] += dx;
            p[1] += dy;
        };
        match self {
            Annot::Pen { points, .. } | Annot::Marker { points, .. } => points.iter_mut().for_each(shift),
            Annot::Line { a, b, .. } | Annot::Arrow { a, b, .. } => {
                shift(a);
                shift(b);
            }
            Annot::Rect { rect, .. } | Annot::Ellipse { rect, .. } | Annot::Pixelate { rect } => {
                rect.x += dx;
                rect.y += dy;
            }
            Annot::Text { at, .. } => shift(at),
        }
    }

    pub fn set_color(&mut self, c: Color) {
        match self {
            Annot::Pen { color, .. }
            | Annot::Marker { color, .. }
            | Annot::Line { color, .. }
            | Annot::Arrow { color, .. }
            | Annot::Rect { color, .. }
            | Annot::Ellipse { color, .. }
            | Annot::Text { color, .. } => *color = c,
            Annot::Pixelate { .. } => {}
        }
    }

    /// Stroke width for shapes (markers take 4×, as when drawing). Text and pixelate ignore it.
    pub fn set_width(&mut self, w: f32) {
        match self {
            Annot::Marker { width, .. } => *width = w * 4.0,
            Annot::Pen { width, .. } | Annot::Line { width, .. } | Annot::Arrow { width, .. } | Annot::Rect { width, .. } | Annot::Ellipse { width, .. } => *width = w,
            Annot::Text { .. } | Annot::Pixelate { .. } => {}
        }
    }

    pub fn set_text_size(&mut self, s: f32) {
        if let Annot::Text { size, .. } = self {
            *size = s;
        }
    }

    pub fn is_text(&self) -> bool { matches!(self, Annot::Text { .. }) }
}

/// Topmost annotation under `p`, if any.
pub fn pick(items: &[Annot], p: [f32; 2]) -> Option<usize> { items.iter().rposition(|a| a.hit(p)) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PALETTE;

    #[test]
    fn hits_strokes_outlines_and_text() {
        let c = PALETTE[0];
        let items = vec![
            Annot::Rect { rect: Rect::new(10.0, 10.0, 100.0, 100.0), color: c, width: 4.0 },
            Annot::Line { a: [0.0, 200.0], b: [100.0, 200.0], color: c, width: 2.0 },
            Annot::Text { at: [300.0, 300.0], text: "Hello".into(), color: c, size: 20.0 },
        ];
        assert_eq!(pick(&items, [10.0, 50.0]), Some(0), "rect edge");
        assert_eq!(pick(&items, [60.0, 60.0]), None, "rect interior is see-through");
        assert_eq!(pick(&items, [50.0, 204.0]), Some(1), "near the line");
        assert_eq!(pick(&items, [310.0, 310.0]), Some(2), "inside text");
        let mut t = items[2].clone();
        t.translate(5.0, -5.0);
        assert_eq!(t.bounds().x, 305.0);
    }
}

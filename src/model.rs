//! Shared editor state. Every coordinate is in overlay points, origin at the top-left of the
//! display the overlay covers. Annotations stay in display space, so moving or resizing the
//! selection never moves them (as in Lightshot).

use std::sync::{Arc, Mutex};

use rune::{Color, OverlayHandle, Pixels, TextEdit};

use crate::config::SharedConfig;

/// Axis-aligned rectangle `[x, y, w, h]` with non-negative size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
    /// Normalised rectangle spanning two corners.
    pub fn from_points(a: [f32; 2], b: [f32; 2]) -> Rect {
        Rect { x: a[0].min(b[0]), y: a[1].min(b[1]), w: (a[0] - b[0]).abs(), h: (a[1] - b[1]).abs() }
    }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    pub fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] <= self.right() && p[1] >= self.y && p[1] <= self.bottom()
    }
    /// Clamp inside `[0, 0, bounds.0, bounds.1]`, keeping the size when possible.
    pub fn clamped(&self, bounds: (f32, f32)) -> Rect {
        let w = self.w.min(bounds.0);
        let h = self.h.min(bounds.1);
        Rect { x: self.x.clamp(0.0, bounds.0 - w), y: self.y.clamp(0.0, bounds.1 - h), w, h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// No drawing: drags inside the selection move it.
    Move,
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Marker,
    Text,
    Pixelate,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Move, Tool::Pen, Tool::Line, Tool::Arrow, Tool::Rect, Tool::Ellipse, Tool::Marker, Tool::Text, Tool::Pixelate,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Tool::Move => "Select & move (1 · V)",
            Tool::Pen => "Pen (2 · P)",
            Tool::Line => "Line (3 · L)",
            Tool::Arrow => "Arrow (4 · A)",
            Tool::Rect => "Rectangle (5 · R)",
            Tool::Ellipse => "Ellipse (6 · E)",
            Tool::Marker => "Marker (7 · M)",
            Tool::Text => "Text (8 · T)",
            Tool::Pixelate => "Pixelate (9 · X)",
        }
    }
    pub fn shortcut(self) -> char {
        match self {
            Tool::Move => 'v',
            Tool::Pen => 'p',
            Tool::Line => 'l',
            Tool::Arrow => 'a',
            Tool::Rect => 'r',
            Tool::Ellipse => 'e',
            Tool::Marker => 'm',
            Tool::Text => 't',
            Tool::Pixelate => 'x',
        }
    }
}

/// Palette offered in the toolbar. Index 0 is the default. Rune colours are linear sRGB, so
/// these are the linear values of the sRGB hex codes in the comments (what the export shows).
pub const PALETTE: [Color; 8] = [
    Color { r: 0.8689, g: 0.0331, b: 0.0397, a: 1.0 }, // red #F03338
    Color { r: 1.0, g: 0.2957, b: 0.0, a: 1.0 },       // orange #FF9400
    Color { r: 1.0, g: 0.6739, b: 0.0031, a: 1.0 },    // yellow #FFD60A
    Color { r: 0.0331, g: 0.5705, b: 0.1005, a: 1.0 }, // green #33C759
    Color { r: 0.0031, g: 0.233, b: 1.0, a: 1.0 },     // blue #0A85FF
    Color { r: 0.4339, g: 0.0835, b: 0.7293, a: 1.0 }, // purple #B052DE
    Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },          // white #FFFFFF
    Color { r: 0.0072, g: 0.0072, b: 0.0085, a: 1.0 }, // black #141417
];

/// Stroke widths offered in the toolbar, in points.
pub const WIDTHS: [f32; 3] = [2.0, 4.0, 8.0];

/// Text sizes offered in the toolbar, in points. Index 1 is the default.
pub const TEXT_SIZES: [f32; 4] = [16.0, 22.0, 32.0, 48.0];

#[derive(Clone, Debug, PartialEq)]
pub enum Annot {
    Pen { points: Vec<[f32; 2]>, color: Color, width: f32 },
    Line { a: [f32; 2], b: [f32; 2], color: Color, width: f32 },
    Arrow { a: [f32; 2], b: [f32; 2], color: Color, width: f32 },
    Rect { rect: Rect, color: Color, width: f32 },
    Ellipse { rect: Rect, color: Color, width: f32 },
    /// Translucent wide highlighter stroke.
    Marker { points: Vec<[f32; 2]>, color: Color, width: f32 },
    /// `at` is the top-left of the first line.
    Text { at: [f32; 2], text: String, color: Color, size: f32 },
    /// Region rendered as coarse blocks sampled from the screenshot.
    Pixelate { rect: Rect },
}

/// What a drag on the selection chrome is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// Drawing a brand-new selection.
    New,
    /// Moving the whole selection.
    Move,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Overlay hidden, nothing captured.
    Hidden,
    /// Screenshot frozen, no selection yet: crosshair, drag to select.
    Selecting,
    /// Selection made: toolbars visible, annotation tools active.
    Editing,
}

/// The text annotation being typed.
pub struct TextDraft {
    pub at: [f32; 2],
    pub edit: TextEdit,
    /// Index into `items` when re-editing an existing text annotation.
    pub replaces: Option<usize>,
}

/// Cross-overlay hub: lets one overlay hide all of them after an action.
#[derive(Default)]
pub struct Hub {
    pub overlays: Vec<OverlayHandle<Shot>>,
}

pub type SharedHub = Arc<Mutex<Hub>>;

/// State of one full-screen overlay (one per display).
pub struct Shot {
    pub phase: Phase,
    /// Display size in points.
    pub size: (f32, f32),
    /// Frozen screenshot of this display at its physical resolution.
    pub image: Option<Pixels>,
    /// Physical pixels of `image` (width, height).
    pub image_px: (u32, u32),
    /// Live pointer position for the crosshair/magnifier (points).
    pub pointer: rune::Live<[f32; 2]>,
    pub selection: Option<Rect>,
    /// Active selection drag: grip and the selection at drag start.
    pub grip: Option<(Grip, Rect)>,
    pub tool: Tool,
    pub color: Color,
    pub width: f32,
    pub items: Vec<Annot>,
    pub redo: Vec<Annot>,
    /// Annotation being drawn by the current drag.
    pub draft: Option<Annot>,
    pub text: Option<TextDraft>,
    /// Prompt popover of the macro at `ask_macro`, open when `Some`.
    pub ask: Option<TextEdit>,
    /// Index into `config.macros` of the macro the prompt popover runs.
    pub ask_macro: usize,
    /// Index into `items` of the annotation picked with the Move tool (or just re-edited).
    pub selected: Option<usize>,
    /// Active drag of the selected annotation: its index, pointer start and original shape.
    pub moving: Option<(usize, [f32; 2], Annot)>,
    /// Font size for new text annotations (points).
    pub text_size: f32,
    pub config: SharedConfig,
    /// Short status message ("Copied", "Saved to …", errors) and its expiry in seconds.
    pub toast: Option<String>,
    /// Bumped on every capture so stale async results can be ignored.
    pub generation: u64,
    pub hub: SharedHub,
}

impl Shot {
    pub fn new(hub: SharedHub, config: SharedConfig, size: (f32, f32)) -> Shot {
        Shot {
            phase: Phase::Hidden,
            size,
            image: None,
            image_px: (0, 0),
            pointer: rune::Live::new([-100.0, -100.0]),
            selection: None,
            grip: None,
            tool: Tool::Pen,
            color: PALETTE[0],
            width: WIDTHS[1],
            items: Vec::new(),
            redo: Vec::new(),
            draft: None,
            text: None,
            ask: None,
            ask_macro: 0,
            selected: None,
            moving: None,
            text_size: TEXT_SIZES[1],
            config,
            toast: None,
            generation: 0,
            hub,
        }
    }

    /// Fresh session over a new screenshot.
    pub fn begin(&mut self, image: Pixels, image_px: (u32, u32)) {
        self.phase = Phase::Selecting;
        self.image = Some(image);
        self.image_px = image_px;
        self.selection = None;
        self.grip = None;
        self.items.clear();
        self.redo.clear();
        self.draft = None;
        self.text = None;
        self.ask = None;
        self.selected = None;
        self.moving = None;
        self.toast = None;
        self.generation += 1;
    }

    /// Drop the session and free the screenshot.
    pub fn reset(&mut self) {
        self.phase = Phase::Hidden;
        self.image = None;
        self.selection = None;
        self.grip = None;
        self.items.clear();
        self.redo.clear();
        self.draft = None;
        self.text = None;
        self.ask = None;
        self.selected = None;
        self.moving = None;
        self.toast = None;
    }

    pub fn push(&mut self, annot: Annot) {
        self.items.push(annot);
        self.redo.clear();
    }
    pub fn undo(&mut self) {
        self.selected = None;
        if let Some(a) = self.items.pop() { self.redo.push(a); }
    }
    pub fn redo(&mut self) {
        self.selected = None;
        if let Some(a) = self.redo.pop() { self.items.push(a); }
    }
    /// Remove the selected annotation.
    pub fn delete_selected(&mut self) {
        if let Some(i) = self.selected.take().filter(|&i| i < self.items.len()) {
            self.items.remove(i);
            self.redo.clear();
        }
    }

    /// Points-to-pixels factor of the frozen screenshot.
    pub fn scale(&self) -> f32 {
        if self.size.0 > 0.0 { self.image_px.0 as f32 / self.size.0 } else { 1.0 }
    }
}

/// Hide every overlay and reset its state (Escape, or after an action finished).
pub fn close_all(hub: &SharedHub) {
    let overlays = hub.lock().map(|h| h.overlays.clone()).unwrap_or_default();
    for o in overlays {
        o.update(|s, _| s.reset());
        o.release_keys();
        o.hide();
    }
}

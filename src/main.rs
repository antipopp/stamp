//! Stamp: a Lightshot-style screenshot tool for macOS built with Rune.
//!
//! Runs as a menu-bar app. The global shortcut (default `Cmd+Shift+2`, override with
//! `STAMP_HOTKEY`) freezes every display into a full-screen overlay; drag a rectangle, annotate
//! it, then copy it, save it, or ask OpenCode about it.
//!
//! `cargo run -- --preview` opens the editor in a window over a synthetic screenshot,
//! `cargo run -- --settings` opens the Settings window, and
//! `cargo run -- --scene editing --snap target/editing.png` renders it headlessly.

mod actions;
mod capture;
mod config;
mod editor;
mod model;
mod settings;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{
    App, AppSpec, Cx, DisplayTarget, El, KeyEvent, KeyPolicy, NativeDisplayId, OverlayInput, OverlayLevel, OverlayOptions,
    OverlayPlacement, OverlaySpec, Pixels, RunOptions, Shortcut, ShortcutError, ShortcutId, Tray, TrayEvent, TrayIcon, TrayItem,
    TraySpec, Tx, WindowSpec,
};

use model::{Annot, Hub, Phase, Rect, SharedHub, Shot, Tool};

/// State of the invisible host app that owns the tray and the shortcut.
struct Host {
    hub: SharedHub,
    /// CGDirectDisplayID of each overlay, in overlay order.
    display_ids: Vec<u32>,
    busy: Arc<AtomicBool>,
    settings: settings::Settings,
}

fn host_view(s: &Host, cx: &mut Cx<Host>) -> El {
    settings::view(&s.settings, cx, |s: &mut Host| &mut s.settings)
}

fn host_on_key(s: &mut Host, ev: &KeyEvent, tx: &mut Tx) -> bool { settings::on_key(&mut s.settings, ev, tx) }

fn host_spec() -> AppSpec<Host> {
    AppSpec {
        title: "Stamp Settings",
        size: (620.0, 560.0),
        min_size: Some((520.0, 420.0)),
        init: || Host { hub: Arc::default(), display_ids: Vec::new(), busy: Arc::default(), settings: settings::Settings::default() },
        view: host_view,
        scenes: &[],
        fonts: &[],
        families: ("sans-serif", "monospace"),
        setup: None,
        poll: None,
        on_key: Some(host_on_key),
    }
}

fn on_hotkey(s: &mut Host, _: &mut Tx) { start_capture(s.hub.clone(), s.display_ids.clone(), s.busy.clone()); }

/// Freeze every display and show the overlays. Runs the capture off the UI thread.
fn start_capture(hub: SharedHub, ids: Vec<u32>, busy: Arc<AtomicBool>) {
    if busy.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let overlays = hub.lock().map(|h| h.overlays.clone()).unwrap_or_default();
        // A second press while overlays are up restarts the session on a fresh screenshot.
        for o in &overlays {
            o.hide();
        }
        if !capture::has_permission() {
            capture::request_permission();
            eprintln!("stamp: Screen Recording permission missing; grant it in System Settings › Privacy & Security");
            busy.store(false, Ordering::SeqCst);
            return;
        }
        match capture::capture(&ids) {
            Ok(shots) => {
                let focus = capture::pointer_display_index(&ids);
                for (i, (o, c)) in overlays.iter().zip(shots).enumerate() {
                    let px = (c.width, c.height);
                    let pixels = Pixels::from_rgba(c.width, c.height, c.rgba);
                    o.update(move |s, tx| {
                        tx.instant();
                        s.begin(pixels, px);
                    });
                    o.show();
                    if i == focus {
                        o.request_keys();
                    }
                }
            }
            Err(err) => eprintln!("stamp: capture failed: {err}"),
        }
        busy.store(false, Ordering::SeqCst);
    });
}

fn shot_spec() -> OverlaySpec<Shot> {
    OverlaySpec::new("Stamp", (1280.0, 800.0), editor::view)
}

fn overlay_options(target: DisplayTarget) -> OverlayOptions {
    OverlayOptions {
        display: target,
        placement: Some(OverlayPlacement::FullScreen),
        level: OverlayLevel::AboveStatus,
        input: OverlayInput::All,
        // `STAMP_CAPTURABLE=1` leaves the overlay visible to other screen recorders (for debugging).
        exclude_from_capture: std::env::var_os("STAMP_CAPTURABLE").is_none(),
        keys: KeyPolicy::OnDemand,
        prewarm: true,
        ..Default::default()
    }
}

/// Monochrome menu-bar glyph: a rounded viewfinder with a dot.
fn tray_icon() -> TrayIcon {
    const SIZE: u32 = 36;
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let c = (SIZE as f32 - 1.0) * 0.5;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = ((x as f32 - c).abs(), (y as f32 - c).abs());
            // Corner brackets of a 26 px square, 3 px thick, 9 px long.
            let edge = (dx - 13.0).abs() < 1.6 && dy > 4.0 && dy < 14.6 || (dy - 13.0).abs() < 1.6 && dx > 4.0 && dx < 14.6;
            let bracket = edge && (dx > 13.0 - 1.6 - 7.4 || dy > 13.0 - 1.6 - 7.4) && !(dx < 5.0 || dy < 5.0);
            let dot = (dx * dx + dy * dy).sqrt() < 4.2;
            if bracket || dot {
                let i = ((y * SIZE + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    TrayIcon::rgba(SIZE, SIZE, px).template(true)
}

/// Headless scenes, for `--scene` with `--window shot-0`.
fn demo(s: &mut Shot) {
    // A fake desktop: gradient wallpaper with a light app window full of "text" lines.
    let (w, h) = (s.size.0 as u32 * 2, s.size.1 as u32 * 2);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let (wx0, wy0, wx1, wy1) = (w / 6, h / 8, w * 5 / 6, h * 7 / 8);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let (tx, ty) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [(30.0 + 90.0 * tx) as u8, (40.0 + 60.0 * ty) as u8, (110.0 + 90.0 * (1.0 - tx)) as u8];
            if (wx0..wx1).contains(&x) && (wy0..wy1).contains(&y) {
                let (lx, ly) = (x - wx0, y - wy0);
                c = if ly < 56 {
                    let dot = |cx: u32, col: [u8; 3]| ((lx as i32 - cx as i32).pow(2) + (ly as i32 - 28).pow(2) < 100).then_some(col);
                    dot(32, [255, 95, 87]).or(dot(64, [254, 188, 46])).or(dot(96, [40, 200, 64])).unwrap_or([236, 236, 238])
                } else if lx < 360 {
                    if (ly / 48) % 6 == 1 { [214, 226, 250] } else { [244, 244, 246] }
                } else {
                    let line = (ly - 56) % 44;
                    let len = 400 + ((ly / 44) * 97 % 700);
                    if line > 14 && line < 28 && lx > 400 && lx < 400 + len { [120, 124, 132] } else { [255, 255, 255] }
                };
            }
            rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    s.begin(Pixels::from_rgba(w, h, rgba), (w, h));
}

fn scene_editing(s: &mut Shot) {
    demo(s);
    s.phase = Phase::Editing;
    s.selection = Some(Rect::new(320.0, 180.0, 560.0, 340.0));
    s.items = vec![
        Annot::Rect { rect: Rect::new(360.0, 220.0, 200.0, 120.0), color: model::PALETTE[0], width: 4.0 },
        Annot::Arrow { a: [700.0, 460.0], b: [580.0, 320.0], color: model::PALETTE[0], width: 4.0 },
        Annot::Text { at: [600.0, 230.0], text: "Look here".into(), color: model::PALETTE[2], size: 22.0 },
        Annot::Marker { points: vec![[360.0, 420.0], [520.0, 425.0], [640.0, 418.0]], color: model::PALETTE[2], width: 18.0 },
        Annot::Pen { points: vec![[720.0, 220.0], [760.0, 260.0], [800.0, 230.0], [840.0, 290.0]], color: model::PALETTE[4], width: 4.0 },
        Annot::Ellipse { rect: Rect::new(700.0, 380.0, 140.0, 90.0), color: model::PALETTE[3], width: 4.0 },
        Annot::Pixelate { rect: Rect::new(360.0, 450.0, 160.0, 50.0) },
    ];
    s.tool = Tool::Arrow;
}

const SCENES: &[(&str, fn(&mut Shot))] = &[
    ("selecting", demo),
    ("dragging", |s| {
        demo(s);
        s.selection = Some(Rect::new(300.0, 200.0, 420.0, 260.0));
        s.grip = Some((model::Grip::New, Rect::new(300.0, 200.0, 0.0, 0.0)));
    }),
    ("editing", scene_editing),
    ("ask", |s| {
        scene_editing(s);
        s.ask = Some(rune::TextEdit::new("What is wrong with this layout?"));
    }),
    ("text", |s| {
        scene_editing(s);
        s.tool = Tool::Text;
        s.text = Some(model::TextDraft { at: [400.0, 380.0], edit: rune::TextEdit::new("Typing…"), replaces: None });
    }),
];

/// Editor in an ordinary window over a synthetic screenshot: headless scenes
/// (`--snap out.png --scene editing`) and `--preview` for trying the UI without capturing.
fn preview_spec() -> AppSpec<Shot> {
    AppSpec {
        title: "Stamp preview",
        size: PREVIEW_SIZE,
        min_size: None,
        init: || {
            let mut s = Shot::new(Arc::default(), Default::default(), PREVIEW_SIZE);
            demo(&mut s);
            s
        },
        view: editor::view,
        scenes: SCENES,
        fonts: &[],
        families: ("sans-serif", "monospace"),
        setup: None,
        poll: None,
        on_key: Some(actions::on_key),
    }
}

const PREVIEW_SIZE: (f32, f32) = (1200.0, 760.0);

const HEADLESS_FLAGS: &[&str] = &["--snap", "--tree", "--script", "--list-scenes", "--strip", "--video", "--trace", "--scene"];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--settings") {
        rune::run(settings::spec());
        return;
    }
    if args.iter().any(|a| a == "--preview" || HEADLESS_FLAGS.contains(&a.as_str())) {
        rune::run(preview_spec());
        return;
    }
    rune::run_windows_with(RunOptions { accessory: true }, |displays| {
        let hub: SharedHub = Arc::new(Mutex::new(Hub::default()));
        let mut cfg = config::load();
        // `STAMP_HOTKEY` overrides the configured chord for this launch only.
        if let Ok(h) = std::env::var("STAMP_HOTKEY")
            && !h.trim().is_empty()
        {
            cfg.hotkey = h;
        }
        let hotkey = cfg.hotkey.clone();
        let shared = config::shared(cfg);
        let mut app = App::new(host_spec()).windowless().keep_running();
        let mut ids = Vec::new();
        for (i, display) in displays.iter().enumerate() {
            let size = ((display.size.0 as f64 / display.scale) as f32, (display.size.1 as f64 / display.scale) as f32);
            let cg = match display.native_id() {
                Some(NativeDisplayId::MacOS(id)) => id,
                _ => 0,
            };
            let target = display.id.clone().map_or(DisplayTarget::Primary, DisplayTarget::Id);
            let name: &'static str = Box::leak(format!("shot-{i}").into_boxed_str());
            let spec = OverlaySpec { name, ..shot_spec() }.options(overlay_options(target)).on_key(actions::on_key);
            let overlay = app.overlay(spec, Shot::new(hub.clone(), shared.clone(), size));
            hub.lock().unwrap().overlays.push(overlay);
            ids.push(cg);
        }

        let app_handle = app.handle();
        let slot: Arc<Mutex<Option<ShortcutId>>> = Arc::new(Mutex::new(None));
        let current: Arc<Mutex<String>> = Arc::new(Mutex::new(hotkey.clone()));

        // The app is not running yet, so a runtime registration starts as NotRunning; retry until
        // the first host (or overlay) attaches and accepts it.
        {
            let handle = app_handle.clone();
            let slot = slot.clone();
            let current = current.clone();
            let initial = hotkey.clone();
            std::thread::spawn(move || {
                let shortcut: Shortcut = match initial.parse() {
                    Ok(s) => s,
                    Err(e) => {
                        handle.update(move |s, _| s.settings.set_error(format!("Invalid capture shortcut: {e}")));
                        return;
                    }
                };
                loop {
                    match handle.register_shortcut(shortcut.clone(), on_hotkey) {
                        Ok(id) => {
                            eprintln!("stamp: shortcut {shortcut} registered");
                            if let Ok(mut g) = slot.lock() {
                                *g = Some(id);
                            }
                            if let Ok(mut g) = current.lock() {
                                *g = shortcut.to_string();
                            }
                            break;
                        }
                        Err(ShortcutError::NotRunning) => std::thread::sleep(Duration::from_millis(100)),
                        Err(e) => {
                            let message = format!("Could not register {}: {e}", shortcut);
                            eprintln!("stamp: {message}");
                            handle.update(move |s, _| s.settings.set_error(message));
                            break;
                        }
                    }
                }
            });
        }

        let mut settings_state = settings::Settings::new(shared.clone());
        {
            let handle = app_handle.clone();
            let slot = slot.clone();
            let current = current.clone();
            settings_state.set_rebind(move |accel| {
                let new: Shortcut = accel.parse::<Shortcut>().map_err(|e| e.to_string())?;
                let old = slot.lock().ok().and_then(|mut g| g.take());
                if let Some(id) = old {
                    let _ = handle.unregister_shortcut(id);
                }
                match handle.register_shortcut(new.clone(), on_hotkey) {
                    Ok(id) => {
                        if let Ok(mut g) = slot.lock() {
                            *g = Some(id);
                        }
                        if let Ok(mut g) = current.lock() {
                            *g = accel.to_string();
                        }
                        Ok(())
                    }
                    Err(e) => {
                        // Put the previous chord back so the recorder keeps working.
                        let previous = current.lock().map(|g| g.clone()).unwrap_or_default();
                        if let Ok(shortcut) = previous.parse::<Shortcut>()
                            && let Ok(id) = handle.register_shortcut(shortcut, on_hotkey)
                            && let Ok(mut g) = slot.lock()
                        {
                            *g = Some(id);
                        }
                        let owner = handle.shortcut_owner(&new).map(|o| format!(" by {o}")).unwrap_or_default();
                        match e {
                            ShortcutError::Conflict => Err(format!("{accel} is already used{owner}")),
                            _ => Err(e.to_string()),
                        }
                    }
                }
            });
        }

        let busy: Arc<AtomicBool> = Arc::default();
        let (h, i, b) = (hub.clone(), ids.clone(), busy.clone());
        app.handle().update(move |s, _| {
            s.hub = h;
            s.display_ids = i;
            s.busy = b;
            s.settings = settings_state;
        });

        {
            let menu = vec![
                TrayItem::action("capture", &format!("Capture area  ({hotkey})")),
                TrayItem::action("settings", "Settings…"),
                TrayItem::Separator,
                TrayItem::action("quit", "Quit Stamp"),
            ];
            let spec = TraySpec::new("dev.stamp", "Stamp", tray_icon()).tooltip("Stamp — screenshot").menu(menu);
            let handle = app.handle();
            let (hub, ids, busy) = (hub.clone(), ids.clone(), busy.clone());
            match Tray::new(spec, move |event| match event {
                TrayEvent::Menu(id) if id == "capture" => start_capture(hub.clone(), ids.clone(), busy.clone()),
                TrayEvent::Menu(id) if id == "settings" => handle.open(),
                TrayEvent::Menu(id) if id == "quit" => handle.quit(),
                _ => {}
            }) {
                Ok(tray) => std::mem::forget(tray),
                Err(err) => eprintln!("stamp: tray unavailable: {err}"),
            }
            eprintln!("stamp: running — press {hotkey} to capture");
        }
        vec![WindowSpec::from_app("host", app)]
    });
}

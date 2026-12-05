//! The Settings window: capture shortcut recorder and export macros.
//!
//! The same state and view back both the real app (the windowless host's window) and
//! `stamp --settings`, which `rune::run` renders so it can be snapped headlessly. Changes persist
//! to `config.json` immediately and into the shared config the overlays read.

use rune::tok::{self, radius, type_};
use rune::{AppSpec, Color, Cx, El, Key, KeyEvent, Shortcut, TextEdit, Tx, col, el, row, text, text_input};

use crate::config::{self, Config, Macro, SharedConfig};

pub struct Row {
    pub name: TextEdit,
    pub command: TextEdit,
    pub terminal: bool,
    pub enabled: bool,
}

impl Row {
    fn new(m: &Macro) -> Row {
        Row { name: TextEdit::new(m.name.clone()), command: TextEdit::new(m.command.clone()), terminal: m.terminal, enabled: m.enabled }
    }
    fn macro_of(&self) -> Macro {
        Macro { name: self.name.text.clone(), command: self.command.text.clone(), terminal: self.terminal, enabled: self.enabled }
    }
}

pub struct Settings {
    pub hotkey: String,
    pub rows: Vec<Row>,
    pub recording: bool,
    pub error: Option<String>,
    shared: SharedConfig,
    /// The host uses this to rebind its global shortcut; `--settings` runs without one.
    rebind: Option<Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>>,
}

impl Default for Settings {
    fn default() -> Settings { Settings::new(config::shared(Config::default())) }
}

impl Settings {
    pub fn new(shared: SharedConfig) -> Settings {
        let cfg = config::get(&shared);
        Settings {
            hotkey: cfg.hotkey,
            rows: cfg.macros.iter().map(Row::new).collect(),
            recording: false,
            error: None,
            shared,
            rebind: None,
        }
    }

    pub fn set_rebind(&mut self, f: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) {
        self.rebind = Some(Box::new(f));
    }

    pub fn set_error(&mut self, message: impl Into<String>) { self.error = Some(message.into()); }

    fn to_config(&self) -> Config {
        Config {
            hotkey: self.hotkey.clone(),
            macros: self.rows.iter().map(Row::macro_of).collect(),
            presets: config::get(&self.shared).presets,
        }
    }

    /// Write the current state through the shared config and to disk.
    pub fn persist(&mut self) {
        let cfg = self.to_config();
        if let Ok(mut w) = self.shared.write() {
            *w = cfg.clone();
        }
        if let Err(e) = config::save(&cfg) {
            self.error = Some(format!("Could not save settings: {e}"));
        }
    }

    pub fn start_recording(&mut self, tx: &mut Tx) {
        self.recording = true;
        self.error = None;
        // The recorder lives on the window root, so no text field can swallow the chord.
        tx.focus("settings-root", false);
    }

    pub fn cancel_recording(&mut self) { self.recording = false; }

    pub fn add_macro(&mut self) { self.insert_row(self.rows.len()); }
    fn insert_row(&mut self, at: usize) {
        self.rows.insert(at, Row::new(&Macro { name: "New macro".into(), command: "open {file}".into(), terminal: false, enabled: true }));
        self.persist();
    }

    pub fn remove_macro(&mut self, i: usize) {
        if i < self.rows.len() {
            self.rows.remove(i);
            self.persist();
        }
    }

    pub fn move_macro(&mut self, i: usize, up: bool) {
        let j = if up { i.checked_sub(1) } else { (i + 1 < self.rows.len()).then_some(i + 1) };
        if let Some(j) = j {
            self.rows.swap(i, j);
            self.persist();
        }
    }

    pub fn toggle_enabled(&mut self, i: usize) {
        if let Some(row) = self.rows.get_mut(i) {
            row.enabled = !row.enabled;
            self.persist();
        }
    }

    pub fn toggle_terminal(&mut self, i: usize) {
        if let Some(row) = self.rows.get_mut(i) {
            row.terminal = !row.terminal;
            self.persist();
        }
    }

    /// Rebind the global shortcut, then commit it. On failure the old chord is kept.
    pub fn apply_hotkey(&mut self, raw: &str) -> Result<(), String> {
        let canonical = raw.parse::<Shortcut>().map_err(|e| e.to_string())?.to_string();
        if canonical == self.hotkey {
            return Ok(());
        }
        if let Some(rebind) = &self.rebind {
            rebind(&canonical)?;
        }
        self.hotkey = canonical;
        self.error = None;
        self.persist();
        Ok(())
    }
}

/// The recorder's key handling. Escape cancels; a chord with a primary modifier becomes the
/// new shortcut; anything else is swallowed so it cannot reach the window.
pub fn on_key(s: &mut Settings, ev: &KeyEvent, _: &mut Tx) -> bool {
    if !s.recording {
        return false;
    }
    if ev.key == Key::Escape {
        s.recording = false;
        return true;
    }
    if let Some(accel) = accelerator(ev) {
        s.recording = false;
        if let Err(e) = s.apply_hotkey(&accel) {
            s.error = Some(e);
        }
    }
    true
}

fn accelerator(ev: &KeyEvent) -> Option<String> {
    let m = ev.mods;
    let cmd = m.cmd || m.logo;
    if !(cmd || m.ctrl || m.alt) {
        return None;
    }
    let key = key_name(&ev.key)?;
    let mut accel = String::new();
    if cmd {
        accel.push_str("cmd+");
    }
    if m.ctrl {
        accel.push_str("ctrl+");
    }
    if m.alt {
        accel.push_str("alt+");
    }
    if m.shift {
        accel.push_str("shift+");
    }
    accel.push_str(&key);
    // Round-trip through the parser so only accelerators it accepts are ever recorded.
    accel.parse::<Shortcut>().ok()?;
    Some(accel)
}

fn key_name(key: &Key) -> Option<String> {
    Some(match key {
        Key::Command(c) => char_name(*c)?,
        Key::Text(t) => text_name(t)?,
        Key::Function(n) => format!("f{n}"),
        Key::Enter => "enter".into(),
        Key::Backspace => "backspace".into(),
        Key::Delete => "delete".into(),
        Key::Tab => "tab".into(),
        Key::Left => "left".into(),
        Key::Right => "right".into(),
        Key::Up => "up".into(),
        Key::Down => "down".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        Key::PageUp => "pageup".into(),
        Key::PageDown => "pagedown".into(),
        Key::Insert => "insert".into(),
        Key::PrintScreen => "printscreen".into(),
        _ => return None,
    })
}

fn text_name(t: &str) -> Option<String> {
    let mut chars = t.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    match c {
        ' ' => Some("space".into()),
        _ => char_name(c),
    }
}

fn char_name(c: char) -> Option<String> {
    let shifted = match c {
        '!' => '1', '@' => '2', '#' => '3', '$' => '4', '%' => '5', '^' => '6', '&' => '7', '*' => '8',
        '(' => '9', ')' => '0', '_' => '-', '+' => '=', '{' => '[', '}' => ']', '|' => '\\', ':' => ';',
        '"' => '\'', '<' => ',', '>' => '.', '?' => '/', '~' => '`',
        c => c,
    };
    let name = match shifted {
        'a'..='z' | '0'..='9' => shifted.to_string(),
        '-' => "minus".into(),
        '=' => "equal".into(),
        '[' => "bracketleft".into(),
        ']' => "bracketright".into(),
        '\\' => "backslash".into(),
        ';' => "semicolon".into(),
        '\'' => "quote".into(),
        ',' => "comma".into(),
        '.' => "period".into(),
        '/' => "slash".into(),
        '`' => "backquote".into(),
        _ => return None,
    };
    Some(name)
}

fn keycaps(hotkey: &str) -> Vec<String> {
    let Ok(shortcut) = hotkey.parse::<Shortcut>() else { return vec![hotkey.to_string()] };
    shortcut
        .to_string()
        .split('+')
        .map(|part| match part {
            "ctrl" => "⌃".into(),
            "alt" => "⌥".into(),
            "shift" => "⇧".into(),
            "super" => "⌘".into(),
            "space" => "Space".into(),
            "enter" => "↩".into(),
            "escape" => "esc".into(),
            "tab" => "⇥".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            k if k.len() == 1 => k.to_uppercase(),
            k if k.starts_with('f') && k.len() > 1 => k.to_uppercase(),
            k => k.to_string(),
        })
        .collect()
}

pub fn spec() -> AppSpec<Settings> {
    AppSpec {
        title: "Stamp Settings",
        size: (620.0, 720.0),
        min_size: Some((520.0, 420.0)),
        init: || Settings::new(config::shared(config::load())),
        view: |s, cx| view(s, cx, |s: &mut Settings| s),
        scenes: &[
            ("default", |s| {
                s.rows = Config::default().macros.iter().map(Row::new).collect();
                s.hotkey = "cmd+shift+2".into();
                s.recording = false;
                s.error = None;
            }),
            ("recording", |s| s.recording = true),
            ("many-macros", |s| {
                for (name, command, terminal) in [
                    ("Copy path", "printf %s {file} | pbcopy", false),
                    ("Open in Terminal", "open -a Terminal {file}", true),
                    ("Upload", "curl -F file=@{file} https://example.com/upload", false),
                ] {
                    s.rows.push(Row::new(&Macro { name: name.into(), command: command.into(), terminal, enabled: true }));
                }
            }),
        ],
        fonts: &[],
        families: ("sans-serif", "monospace"),
        setup: None,
        poll: None,
        on_key: Some(on_key),
    }
}

pub fn view<S: 'static>(s: &Settings, cx: &mut Cx<S>, get: fn(&mut S) -> &mut Settings) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = tok::accent(0, dark);

    let caps = keycaps(&s.hotkey);
    let mut cap_row = row().gap(5.0);
    for cap in caps {
        cap_row = cap_row.child(
            row().h(26.0).px(8.0).center().radius(radius::SM).fill(t.bg).border(1.0, t.card_border)
                .child(text(cap).font(type_::LABEL).color(t.text)),
        );
    }
    if s.recording {
        cap_row = row().h(26.0).center().gap(6.0)
            .child(text("Press a key combination…").font(type_::BODY).color(t.text_secondary))
            .child(text("Esc to cancel").font(type_::LABEL).color(t.text_secondary));
    }

    let record_label = if s.recording { "Cancel" } else { "Record" };
    let record = button("record", record_label, !s.recording, t, accent, move |st: &mut S, tx: &mut Tx| {
        let st = get(st);
        if st.recording {
            st.cancel_recording();
        } else {
            st.start_recording(tx);
        }
    });

    let shortcut_card = row()
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(12.0)
        .center_y()
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(
            col().gap(6.0).grow(1.0)
                .child(text("Capture shortcut").font(type_::SECTION).color(t.text_secondary))
                .child(cap_row),
        )
        .child(record);

    let mut stack = col().key("settings-root").focusable(true).w_full().h_full().fill(t.bg).px(24.0).py(20.0).gap(16.0);

    stack = stack
        .child(
            col().gap(3.0)
                .child(text("Stamp").font(rune::TextStyle::new(20.0, 650.0)).color(t.text))
                .child(text("Global capture shortcut and export macros.").font(type_::BODY).color(t.text_secondary)),
        )
        .child(shortcut_card);

    if let Some(error) = &s.error {
        stack = stack.child(text(error.clone()).key("hotkey-error").font(type_::LABEL).color(rune::oklch(0.58, 0.19, 25.0)));
    }

    stack = stack
        .child(
            row().w_full().center_y().gap(8.0)
                .child(col().grow(1.0).gap(2.0)
                    .child(text("Macros").font(rune::TextStyle::new(15.0, 600.0)).color(t.text))
                    .child(text("{file} = screenshot PNG path, {prompt} = asks you for a prompt first").font(type_::LABEL).color(t.text_secondary)))
                .child(button("add-macro", "+ Add macro", true, t, accent, move |st: &mut S, _| get(st).add_macro())),
        );

    let mut list = col().key("macro-list").w_full().gap(10.0);
    for i in 0..s.rows.len() {
        list = list.child(macro_card(s, i, t, accent, get));
    }
    if s.rows.is_empty() {
        list = list.child(text("No macros yet.").font(type_::BODY).color(t.text_secondary));
    }

    stack.child(col().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec::default()).child(list))
}

fn macro_card<S: 'static>(s: &Settings, i: usize, t: tok::Theme, accent: Color, get: fn(&mut S) -> &mut Settings) -> El {
    let data = &s.rows[i];

    let name = text_input(&data.name, type_::BODY)
        .key(format!("macro-name-{i}"))
        .label("Macro name")
        .color(t.text)
        .on_edit(move |st: &mut S| &mut get(st).rows[i].name)
        .on_input_change(move |st: &mut S, _| get(st).persist());

    let command = text_input(&data.command, type_::BODY.mono())
        .key(format!("macro-command-{i}"))
        .label("Command")
        .color(t.text)
        .on_edit(move |st: &mut S| &mut get(st).rows[i].command)
        .on_input_change(move |st: &mut S, _| get(st).persist());

    let name_row = row().w_full().gap(6.0).center_y()
        .child(field(name, t).grow(1.0))
        .child(icon_button("macro-up", "↑", "Move up", t, i > 0, move |st: &mut S, _| get(st).move_macro(i, true)))
        .child(icon_button("macro-down", "↓", "Move down", t, i + 1 < s.rows.len(), move |st: &mut S, _| get(st).move_macro(i, false)))
        .child(icon_button("macro-delete", "✕", "Delete macro", t, true, move |st: &mut S, _| get(st).remove_macro(i)));

    let switch = |key: String, label: &'static str, on: bool, toggle: fn(&mut Settings, usize)| {
        row().center_y().gap(8.0)
            .child(text(label).font(type_::LABEL).color(t.text_secondary))
            .child(
                row().key(key).role("switch").label(label).checked(on).h(22.0).w(40.0).radius(11.0)
                    .fill(if on { accent } else { t.control_off })
                    .px(2.0).center_y()
                    .on_press_tx(move |st: &mut S, _| toggle(get(st), i))
                    .child(el().w(if on { 18.0 } else { 0.0 }).h(1.0))
                    .child(el().size(18.0, 18.0).radius(9.0).fill(t.knob)),
            )
    };
    let footer = row().w_full().gap(24.0)
        .child(switch(format!("macro-enabled-{i}"), "Show in editor", data.enabled, Settings::toggle_enabled))
        .child(switch(format!("macro-terminal-{i}"), "Open in Terminal", data.terminal, Settings::toggle_terminal));

    col().key(format!("macro-{i}")).w_full().gap(8.0).px(14.0).py(12.0).radius(radius::LG).fill(t.card).border(1.0, t.card_border)
        .child(name_row)
        .child(field(command, t))
        .child(footer)
}

fn field(child: El, t: tok::Theme) -> El {
    el().w_full().h(30.0).px(8.0).center_y().radius(radius::SM).fill(t.bg).border(1.0, t.card_border).child(child)
}

fn button<S: 'static>(key: &'static str, label: &'static str, primary: bool, t: tok::Theme, accent: Color, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    let (fill, fg, border) = if primary { (accent, Color::WHITE, accent) } else { (t.card, t.text, t.card_border) };
    row().key(key).role("button").label(label).h(26.0).px(11.0).center().radius(radius::SM)
        .fill(fill).border(1.0, border).hover(t.hover).on_press_tx(f)
        .child(text(label).font(type_::LABEL).color(fg))
}

fn icon_button<S: 'static>(key: &'static str, glyph: &'static str, label: &'static str, t: tok::Theme, enabled: bool, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    let mut b = row().key(key).role("button").label(label).h(24.0).w(24.0).center().radius(radius::SM)
        .fill(t.card).border(1.0, t.card_border)
        .child(text(glyph).font(type_::LABEL).color(if enabled { t.text_secondary } else { t.card_border }));
    if enabled {
        b = b.hover(t.hover).on_press_tx(f);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn recorded_chords_round_trip_and_need_a_modifier() {
        let chord = KeyEvent { key: Key::Command('2'), mods: Mods { cmd: true, shift: true, ..Mods::default() } };
        assert_eq!(accelerator(&chord).as_deref(), Some("cmd+shift+2"));
        assert_eq!(keycaps("cmd+shift+2"), ["⇧", "⌘", "2"]);

        let text = KeyEvent { key: Key::Text("a".into()), mods: Mods { alt: true, ..Mods::default() } };
        assert_eq!(accelerator(&text).as_deref(), Some("alt+a"));

        let bare = KeyEvent { key: Key::Text("a".into()), mods: Mods::default() };
        assert_eq!(accelerator(&bare), None);
    }
}

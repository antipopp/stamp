//! What happens to the annotated selection: copy to clipboard, save to disk, run a configured
//! macro, plus the overlay's keyboard shortcuts.

use std::path::{Path, PathBuf};
use std::process::Command;

use rune::{ClipboardContent, ClipboardImage, Key, KeyEvent, Pixels, TextEdit, Tx};

use crate::config::Macro;
use crate::editor::annotate::EXPORT_KEY;
use crate::model::{close_all, Phase, Shot, Tool};

const DEFAULT_PROMPT: &str = "What do you see in this screenshot?";
const TOAST_SECS: f64 = 1.6;
const DEFAULT_SCREENSHOT_DIR: &str = "~/Desktop";

/// Encoded export: PNG bytes plus the pixel size they encode.
struct Png {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

pub fn copy(s: &mut Shot, tx: &mut Tx) {
    export(s, tx, |s, result, tx| match result {
        Ok(png) => match copy_png(tx, &png) {
            Ok(()) => {
                toast(s, tx, "Copied");
                close_all(&s.hub);
            }
            Err(err) => toast(s, tx, format!("Copy failed: {err}")),
        },
        Err(err) => toast(s, tx, format!("Copy failed: {err}")),
    });
}

pub fn save(s: &mut Shot, tx: &mut Tx) {
    export(s, tx, |s, result, tx| match result {
        Ok(png) => match save_png(&png) {
            Ok(path) => {
                toast(s, tx, format!("Saved to {}", path.display()));
                close_all(&s.hub);
            }
            Err(err) => toast(s, tx, format!("Save failed: {err}")),
        },
        Err(err) => toast(s, tx, format!("Save failed: {err}")),
    });
}

/// Send the screenshot and the typed prompt to the macro that opened the popover.
pub fn submit_ask(s: &mut Shot, tx: &mut Tx) {
    let prompt = s.ask.take().map(|e| e.text.clone()).unwrap_or_default();
    run_macro(s, tx, s.ask_macro, Some(prompt));
}

/// Export the selection, then run macro `index` with `{file}` and `{prompt}` substituted. The
/// image also lands on the clipboard. Terminal macros open a Terminal window; the others run
/// detached and append to `~/Library/Logs/Stamp/macros.log`.
pub fn run_macro(s: &mut Shot, tx: &mut Tx, index: usize, prompt: Option<String>) {
    let Some(macro_) = crate::config::get(&s.config).macros.get(index).cloned() else {
        toast(s, tx, "Macro not found");
        return;
    };
    let prompt = prompt.unwrap_or_default();
    export(s, tx, move |s, result, tx| match result {
        Ok(png) => {
            // Bonus: the image is also on the clipboard, ready to paste anywhere.
            let _ = copy_png(tx, &png);
            match cache_png(&png).and_then(|path| run_command(&macro_, &path, &prompt)) {
                Ok(()) => {
                    toast(s, tx, format!("Ran {}", macro_.name));
                    close_all(&s.hub);
                }
                Err(err) => toast(s, tx, format!("{} failed: {err}", macro_.name)),
            }
        }
        Err(err) => toast(s, tx, format!("{} failed: {err}", macro_.name)),
    });
}

/// Cancel the session and hide every overlay.
pub fn close(s: &mut Shot) { crate::model::close_all(&s.hub.clone()); }

/// Overlay key handler (`OverlaySpec::on_key`). Returns true when consumed.
pub fn on_key(s: &mut Shot, event: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(event.key, Key::Escape) {
        if s.ask.take().is_some() {
            return true;
        }
        if s.text.is_some() {
            crate::editor::annotate::commit_text(s);
            return true;
        }
        if s.selected.is_some() {
            s.selected = None;
            return true;
        }
        if s.phase == Phase::Editing {
            close(s);
            return true;
        }
        return false;
    }

    if s.phase != Phase::Editing {
        return false;
    }

    if matches!(event.key, Key::Delete | Key::Backspace)
        && !tx.text_focused()
        && s.text.is_none()
        && s.ask.is_none()
        && s.selected.is_some()
    {
        s.delete_selected();
        return true;
    }

    if event.is_command('c') {
        copy(s, tx);
        return true;
    }
    if event.is_command('s') {
        save(s, tx);
        return true;
    }
    if event.is_command('z') {
        if event.mods.shift {
            s.redo();
        } else {
            s.undo();
        }
        return true;
    }
    if matches!(event.key, Key::Enter) && s.text.is_none() && s.ask.is_none() {
        copy(s, tx);
        return true;
    }

    // Tool digits (1–9, toolbar order) and letters, but never while a text field takes the
    // keystroke or with Cmd held.
    if !tx.text_focused() && !event.mods.cmd && !event.mods.ctrl && !event.mods.alt {
        if let Key::Text(text) = &event.key {
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                let c = c.to_ascii_lowercase();
                let by_digit = c.to_digit(10).filter(|&d| d >= 1).and_then(|d| Tool::ALL.get(d as usize - 1).copied());
                if let Some(tool) = by_digit.or_else(|| Tool::ALL.iter().copied().find(|t| t.shortcut() == c)) {
                    crate::editor::annotate::commit_text(s);
                    s.tool = tool;
                    return true;
                }
            }
        }
    }
    false
}

/// Capture the keyed export subtree, encode it to PNG, and hand the result to `then` on the UI
/// thread. Encoding runs inline in the capture callback; screenshots are small enough in practice.
fn export(s: &mut Shot, tx: &mut Tx, then: impl FnOnce(&mut Shot, Result<Png, String>, &mut Tx) + 'static) {
    crate::editor::annotate::commit_text(s);
    tx.capture_subtree(EXPORT_KEY, move |s: &mut Shot, result, tx| {
        let out = result.map_err(|err| err).and_then(|pixels| encode_png(&pixels));
        then(s, out, tx);
    });
}

fn encode_png(pixels: &Pixels) -> Result<Png, String> {
    let (width, height) = pixels.size();
    if width == 0 || height == 0 {
        return Err("empty capture".into());
    }
    let rgba = pixels.rgba();
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("capture buffer size mismatch".into());
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("PNG header: {e}"))?;
        writer.write_image_data(&rgba).map_err(|e| format!("PNG data: {e}"))?;
    }
    Ok(Png { bytes, width, height })
}

fn copy_png(tx: &mut Tx, png: &Png) -> Result<(), String> {
    if let Some(image) = ClipboardImage::from_png(png.bytes.clone()) {
        tx.copy_rich(ClipboardContent::default().with_image(image));
        return Ok(());
    }
    // The bytes came from our own encoder, so this is only a belt-and-braces fallback.
    let path = std::env::temp_dir().join(format!("stamp-clipboard-{}.png", now_millis()));
    std::fs::write(&path, &png.bytes).map_err(|e| format!("temp PNG: {e}"))?;
    let script = format!(
        "set the clipboard to (read (POSIX file {}) as «class PNGf»)",
        apple_script_string(&path.to_string_lossy())
    );
    run_osascript(&script)
}

fn save_png(png: &Png) -> Result<PathBuf, String> {
    let dir = screenshot_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(filename(&now_timestamp()));
    std::fs::write(&path, &png.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn cache_png(png: &Png) -> Result<PathBuf, String> {
    let dir = home_dir().join("Library/Caches/stamp");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("stamp-{}.png", now_millis()));
    std::fs::write(&path, &png.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// `Stamp YYYY-MM-DD at HH.MM.SS.png`.
fn filename(timestamp: &str) -> String { format!("Stamp {timestamp}.png") }

/// Local wall-clock time from `date`, so no extra crate is needed.
fn now_timestamp() -> String {
    let out = Command::new("date").arg("+%Y-%m-%d at %H.%M.%S").output();
    match out {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if text.is_empty() { "unknown-date".into() } else { text }
        }
        _ => "unknown-date".into(),
    }
}

fn screenshot_dir() -> PathBuf {
    if let Ok(out) = Command::new("defaults").args(["read", "com.apple.screencapture", "location"]).output() {
        if out.status.success() {
            let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let raw = raw.trim_matches('"');
            if !raw.is_empty() {
                return expand_home(raw);
            }
        }
    }
    expand_home(DEFAULT_SCREENSHOT_DIR)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home_dir().join(rest)
    } else if path == "~" {
        home_dir()
    } else {
        PathBuf::from(path)
    }
}

/// Run the macro: in a new Terminal window when `terminal`, else detached in the background.
fn run_command(macro_: &Macro, path: &Path, prompt: &str) -> Result<(), String> {
    let prompt = if prompt.trim().is_empty() { DEFAULT_PROMPT } else { prompt };
    let cmd = macro_command(&macro_.command, path, prompt);
    if macro_.terminal {
        run_osascript(&terminal_script(&cmd))
    } else {
        spawn_background(&cmd)
    }
}

/// Substitute the shell-quoted PNG path and prompt into the macro's command template.
fn macro_command(template: &str, path: &Path, prompt: &str) -> String {
    template
        .replace("{file}", &shell_quote(&path.to_string_lossy()))
        .replace("{prompt}", &shell_quote(prompt))
}

/// Run `cmd` with the shell in the background, appending its output to the macros log.
fn spawn_background(cmd: &str) -> Result<(), String> {
    let dir = home_dir().join("Library/Logs/Stamp");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("macros.log"))
        .map_err(|e| format!("log: {e}"))?;
    let err = log.try_clone().map_err(|e| format!("log: {e}"))?;
    Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(home_dir())
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(err)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("spawn: {e}"))
}

fn terminal_script(cmd: &str) -> String {
    format!("tell application \"Terminal\"\n  do script {}\n  activate\nend tell", apple_script_string(cmd))
}

fn run_osascript(script: &str) -> Result<(), String> {
    let out = Command::new("osascript").arg("-e").arg(script).output().map_err(|e| format!("osascript: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "osascript failed".into() } else { err })
    }
}

/// POSIX shell single-quoting: wrap in `'`, and close/reopen around every `'`.
fn shell_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if c == '\'' { out.push_str("'\\''"); } else { out.push(c); }
    }
    out.push('\'');
    out
}

/// AppleScript string literal, escaping the characters AppleScript treats specially.
fn apple_script_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn now_millis() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Show a status message and clear it after [`TOAST_SECS`] when any overlay is mounted.
fn toast(s: &mut Shot, _tx: &mut Tx, msg: impl Into<String>) {
    let msg = msg.into();
    s.toast = Some(msg.clone());
    let overlays = s.hub.lock().map(|h| h.overlays.clone()).unwrap_or_default();
    if overlays.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(TOAST_SECS));
        for overlay in overlays {
            let msg = msg.clone();
            overlay.update(move |s, tx| {
                if s.toast.as_deref() == Some(msg.as_str()) {
                    s.toast = None;
                    tx.instant();
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn tool_letters_select_tools_but_not_with_cmd() {
        let mut s = Shot::new(Default::default(), Default::default(), (100.0, 100.0));
        s.phase = Phase::Editing;
        let mut tx = Tx::default();
        let key = |key, mods| KeyEvent { key, mods };
        assert!(on_key(&mut s, &key(Key::Text("r".into()), Mods::default()), &mut tx));
        assert_eq!(s.tool, Tool::Rect);
        assert!(!on_key(&mut s, &key(Key::Command('r'), Mods { cmd: true, ..Mods::default() }), &mut tx));
        assert_eq!(s.tool, Tool::Rect);
    }

    #[test]
    fn digits_pick_tools_in_toolbar_order_unless_typing() {
        let mut s = Shot::new(Default::default(), Default::default(), (100.0, 100.0));
        s.phase = Phase::Editing;
        let mut tx = Tx::default();
        let key = |c: &str| KeyEvent { key: Key::Text(c.into()), mods: Mods::default() };
        assert!(on_key(&mut s, &key("1"), &mut tx));
        assert_eq!(s.tool, Tool::Move);
        assert!(on_key(&mut s, &key("4"), &mut tx));
        assert_eq!(s.tool, Tool::Arrow);
        assert!(on_key(&mut s, &key("9"), &mut tx));
        assert_eq!(s.tool, Tool::Pixelate);
        assert!(!on_key(&mut s, &key("0"), &mut tx));
        assert_eq!(s.tool, Tool::Pixelate);
    }

    #[test]
    fn escape_commits_text_then_closes_editing() {
        let mut s = Shot::new(Default::default(), Default::default(), (100.0, 100.0));
        s.phase = Phase::Editing;
        s.text = Some(crate::model::TextDraft { at: [0.0, 0.0], edit: TextEdit::new("hi"), replaces: None });
        let mut tx = Tx::default();
        assert!(on_key(&mut s, &KeyEvent { key: Key::Escape, mods: Mods::default() }, &mut tx));
        assert!(s.text.is_none());
    }

    #[test]
    fn filename_is_stamp_with_timestamp() {
        assert_eq!(filename("2026-12-05 at 10.30.00"), "Stamp 2026-12-05 at 10.30.00.png");
    }

    #[test]
    fn agent_presets_pass_prompt_and_file_as_the_shell_expects() {
        // Swap the agent binary for printf to see the argv the shell builds.
        let argv = |template: &str, agent: &str| {
            let cmd = macro_command(template, Path::new("/tmp/a b.png"), "what's this?").replace(&format!("&& {agent} "), "&& printf '[%s]' ");
            let out = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let cfg = crate::config::Config::default();
        assert_eq!(argv(&cfg.macros[1].command, "codex"), "[what's this?][-i][/tmp/a b.png]");
        assert_eq!(argv(&cfg.macros[2].command, "claude"), "[what's this? (screenshot: /tmp/a b.png)]");
    }

    #[test]
    fn shell_quote_wraps_and_escapes_single_quotes() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("two words"), "'two words'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn apple_script_string_escapes_special_characters() {
        assert_eq!(apple_script_string("plain"), "\"plain\"");
        assert_eq!(apple_script_string("a\"b"), "\"a\\\"b\"");
        assert_eq!(apple_script_string("a\\b"), "\"a\\\\b\"");
        assert_eq!(apple_script_string("a\nb\tc"), "\"a\\nb\\tc\"");
    }

    #[test]
    fn terminal_script_escapes_the_command() {
        let script = terminal_script("echo \"hi\"");
        assert!(script.starts_with("tell application \"Terminal\""));
        assert!(script.contains("do script \"echo \\\"hi\\\"\""));
        assert!(script.ends_with("activate\nend tell"));
    }

    #[test]
    fn macro_command_quotes_file_and_prompt() {
        let cmd = macro_command(
            "my-tool --image {file} --ask {prompt}",
            Path::new("/tmp/a b/c.png"),
            "what's up?",
        );
        assert_eq!(cmd, "my-tool --image '/tmp/a b/c.png' --ask 'what'\\''s up?'");
    }

    #[test]
    fn macro_command_leaves_other_text_alone() {
        assert_eq!(macro_command("open {file}", Path::new("/tmp/x.png"), "ignored"), "open '/tmp/x.png'");
        assert_eq!(macro_command("echo hi", Path::new("/tmp/x.png"), "ignored"), "echo hi");
    }

    #[test]
    fn delete_removes_the_selected_annotation() {
        let mut s = Shot::new(Default::default(), Default::default(), (100.0, 100.0));
        s.phase = Phase::Editing;
        s.items.push(crate::model::Annot::Rect {
            rect: crate::model::Rect::new(0.0, 0.0, 10.0, 10.0),
            color: crate::model::PALETTE[0],
            width: 2.0,
        });
        s.selected = Some(0);
        let mut tx = Tx::default();
        assert!(on_key(&mut s, &KeyEvent { key: Key::Backspace, mods: Mods::default() }, &mut tx));
        assert!(s.items.is_empty());
        assert_eq!(s.selected, None);
    }

    #[test]
    fn escape_deselects_before_closing() {
        let mut s = Shot::new(Default::default(), Default::default(), (100.0, 100.0));
        s.phase = Phase::Editing;
        s.items.push(crate::model::Annot::Rect {
            rect: crate::model::Rect::new(0.0, 0.0, 10.0, 10.0),
            color: crate::model::PALETTE[0],
            width: 2.0,
        });
        s.selected = Some(0);
        let mut tx = Tx::default();
        assert!(on_key(&mut s, &KeyEvent { key: Key::Escape, mods: Mods::default() }, &mut tx));
        assert_eq!(s.selected, None);
        assert_eq!(s.phase, Phase::Editing);
    }
}

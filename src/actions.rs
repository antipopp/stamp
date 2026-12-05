//! What happens to the annotated selection: copy to clipboard, save to disk, hand it to OpenCode,
//! plus the overlay's keyboard shortcuts.

use std::path::{Path, PathBuf};
use std::process::Command;

use rune::{ClipboardContent, ClipboardImage, Key, KeyEvent, Pixels, TextEdit, Tx};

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

/// Open the "Ask OpenCode" prompt popover.
pub fn open_ask(s: &mut Shot) { s.ask = Some(TextEdit::new("")); }

/// Send the screenshot and the typed prompt to OpenCode.
pub fn submit_ask(s: &mut Shot, tx: &mut Tx) {
    let prompt = s.ask.take().map(|e| e.text.clone()).unwrap_or_default();
    let prompt = if prompt.trim().is_empty() { DEFAULT_PROMPT.to_string() } else { prompt };
    export(s, tx, move |s, result, tx| match result {
        Ok(png) => {
            // Bonus: the image is also on the clipboard, ready to paste anywhere.
            let _ = copy_png(tx, &png);
            match cache_png(&png).and_then(|path| launch_opencode(&path, &prompt)) {
                Ok(()) => {
                    toast(s, tx, "Sent to OpenCode");
                    close_all(&s.hub);
                }
                Err(err) => toast(s, tx, format!("OpenCode launch failed: {err}")),
            }
        }
        Err(err) => toast(s, tx, format!("Ask failed: {err}")),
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
        if s.phase == Phase::Editing {
            close(s);
            return true;
        }
        return false;
    }

    if s.phase != Phase::Editing {
        return false;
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

    // Tool letters, but never while a text field takes the keystroke or with Cmd held.
    if !tx.text_focused() && !event.mods.cmd && !event.mods.ctrl && !event.mods.alt {
        if let Key::Text(text) = &event.key {
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                let c = c.to_ascii_lowercase();
                if let Some(tool) = Tool::ALL.iter().copied().find(|t| t.shortcut() == c) {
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

fn launch_opencode(path: &Path, prompt: &str) -> Result<(), String> {
    let cmd = opencode_cmd(path, prompt);
    run_osascript(&terminal_script(&cmd))
}

/// The shell command Terminal runs: the `STAMP_OPENCODE_CMD` template when set, else OpenCode's
/// one-shot `run` followed by a resumable session.
fn opencode_cmd(path: &Path, prompt: &str) -> String {
    let template = std::env::var("STAMP_OPENCODE_CMD").ok().filter(|t| !t.is_empty());
    let dir = std::env::var("STAMP_OPENCODE_DIR").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| {
        std::env::var("HOME").unwrap_or_else(|_| ".".into())
    });
    opencode_cmd_with(&dir, path, prompt, template.as_deref())
}

fn opencode_cmd_with(dir: &str, path: &Path, prompt: &str, template: Option<&str>) -> String {
    let file = shell_quote(&path.to_string_lossy());
    let prompt = shell_quote(prompt);
    match template {
        Some(template) => template.replace("{file}", &file).replace("{prompt}", &prompt),
        None => format!(
            "cd {} && opencode run --title {} -f {} {} ; opencode -c",
            shell_quote(dir),
            shell_quote("Stamp screenshot"),
            file,
            prompt
        ),
    }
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
    fn opencode_cmd_quotes_every_part() {
        let cmd = opencode_cmd_with("/tmp/My Dir", Path::new("/tmp/a b/c.png"), "what's up?", None);
        assert_eq!(
            cmd,
            "cd '/tmp/My Dir' && opencode run --title 'Stamp screenshot' -f '/tmp/a b/c.png' 'what'\\''s up?' ; opencode -c"
        );
    }

    #[test]
    fn opencode_cmd_template_substitutes_quoted_placeholders() {
        let template = "my-tool --image {file} --ask {prompt}";
        let cmd = opencode_cmd_with("ignored", Path::new("/tmp/x.png"), "it's", Some(template));
        assert_eq!(cmd, "my-tool --image '/tmp/x.png' --ask 'it'\\''s'");
    }
}

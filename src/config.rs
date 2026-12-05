//! User settings, persisted as JSON in `~/Library/Application Support/Stamp/config.json`.
//!
//! Macros are the configurable buttons in the action bar. A macro's `command` is a shell
//! command template: `{file}` becomes the shell-quoted path of the exported PNG and `{prompt}`
//! the shell-quoted text the user types. A command containing `{prompt}` opens a prompt popover
//! before running.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Global shortcut accelerator, e.g. `cmd+shift+2`.
    pub hotkey: String,
    pub macros: Vec<Macro>,
    /// Version of the built-in presets this config has seen; older configs get new presets
    /// appended once (disabled) on load. Missing in old files, hence 0.
    #[serde(default)]
    pub presets: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Macro {
    /// Button label.
    pub name: String,
    /// Shell command template with `{file}` and optional `{prompt}`.
    pub command: String,
    /// Run in a new Terminal window (true) or silently in the background (false).
    pub terminal: bool,
    /// Shown as a button in the editor's action bar.
    pub enabled: bool,
}

impl Default for Macro {
    fn default() -> Macro {
        Macro { name: "New macro".into(), command: "open {file}".into(), terminal: false, enabled: true }
    }
}

impl Macro {
    pub fn asks_prompt(&self) -> bool { self.command.contains("{prompt}") }
}

/// Bump when `presets()` gains entries, so existing configs pick them up.
const PRESETS_VERSION: u32 = 1;

/// Built-in macros: OpenCode on, the other agents ready to switch on in Settings.
fn presets() -> Vec<Macro> {
    let agent = |name: &str, command: &str, enabled: bool| Macro { name: name.into(), command: command.into(), terminal: true, enabled };
    vec![
        agent("Ask OpenCode", "cd ~ && opencode run --title 'Stamp screenshot' -f {file} {prompt}; opencode -c", true),
        // `-i` takes several files, so the prompt goes first.
        agent("Ask Codex", "cd ~ && codex {prompt} -i {file}", false),
        // Claude Code has no image flag; it reads the image from the path in the prompt.
        agent("Ask Claude", "cd ~ && claude {prompt}' (screenshot: '{file}')'", false),
    ]
}

impl Default for Config {
    fn default() -> Config {
        Config { hotkey: "cmd+shift+2".into(), macros: presets(), presets: PRESETS_VERSION }
    }
}

impl Config {
    /// Append presets this config predates (skipping names it already has), disabled so the
    /// action bar doesn't change under the user. Returns whether anything changed.
    fn add_new_presets(&mut self) -> bool {
        if self.presets >= PRESETS_VERSION {
            return false;
        }
        for mut p in presets() {
            if !self.macros.iter().any(|m| m.name == p.name) {
                p.enabled = false;
                self.macros.push(p);
            }
        }
        self.presets = PRESETS_VERSION;
        true
    }
}

pub type SharedConfig = Arc<RwLock<Config>>;

pub fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Library/Application Support/Stamp/config.json")
}

/// Load the config, falling back to defaults when missing or unreadable.
pub fn load() -> Config {
    let Some(mut config) = std::fs::read_to_string(path()).ok().and_then(|text| serde_json::from_str::<Config>(&text).ok()) else {
        return Config::default();
    };
    if config.add_new_presets() {
        let _ = save(&config);
    }
    config
}

pub fn save(config: &Config) -> Result<(), String> {
    let path = path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

pub fn shared(config: Config) -> SharedConfig { Arc::new(RwLock::new(config)) }

/// Snapshot of the current config (cheap enough: a few strings).
pub fn get(shared: &SharedConfig) -> Config { shared.read().map(|c| c.clone()).unwrap_or_default() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let c = Config::default();
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), c);
        let partial: Config = serde_json::from_str(r#"{"hotkey":"cmd+shift+9"}"#).unwrap();
        assert_eq!(partial.hotkey, "cmd+shift+9");
        assert_eq!(partial.macros, Config::default().macros);
        assert!(partial.macros[0].asks_prompt());
    }

    #[test]
    fn readme_agent_install_config_parses_as_the_defaults() {
        // The README's agent prompt spells out this file; keep it in sync with the presets.
        let readme = include_str!("../README.md");
        let start = readme.find("   {\n     \"hotkey\"").unwrap();
        let end = start + readme[start..].find("\n   }\n").unwrap() + 5;
        let parsed: Config = serde_json::from_str(&readme[start..end]).unwrap();
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn old_configs_gain_disabled_presets_once() {
        let mut old: Config = serde_json::from_str(r#"{"hotkey":"cmd+shift+4","macros":[{"name":"Ask OpenCode","command":"x","terminal":true}]}"#).unwrap();
        assert_eq!(old.presets, 0);
        assert!(old.macros[0].enabled, "existing macros stay visible");
        assert!(old.add_new_presets());
        let names: Vec<_> = old.macros.iter().map(|m| (m.name.as_str(), m.enabled)).collect();
        assert_eq!(names, [("Ask OpenCode", true), ("Ask Codex", false), ("Ask Claude", false)]);
        assert_eq!(old.macros[0].command, "x", "user edits are kept");
        assert!(!old.add_new_presets());
        let fresh = Config::default();
        assert_eq!(fresh.macros.iter().filter(|m| m.enabled).count(), 1);
    }
}

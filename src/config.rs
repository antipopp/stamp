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
}

impl Default for Macro {
    fn default() -> Macro {
        Macro { name: "New macro".into(), command: "open {file}".into(), terminal: false }
    }
}

impl Macro {
    pub fn asks_prompt(&self) -> bool { self.command.contains("{prompt}") }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            hotkey: "cmd+shift+2".into(),
            macros: vec![Macro {
                name: "Ask OpenCode".into(),
                command: "cd ~ && opencode run --title 'Stamp screenshot' -f {file} {prompt}; opencode -c".into(),
                terminal: true,
            }],
        }
    }
}

pub type SharedConfig = Arc<RwLock<Config>>;

pub fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Library/Application Support/Stamp/config.json")
}

/// Load the config, falling back to defaults when missing or unreadable.
pub fn load() -> Config {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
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
}

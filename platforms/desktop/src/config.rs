//! Desktop persistence for [`emu_core::config::Settings`].
//!
//! A portable `crabbox.toml` next to the executable takes precedence when it
//! already exists; otherwise the user config directory is used
//! (`%APPDATA%\CrabBoy\config.toml` on Windows, `~/.config/CrabBoy/config.toml`
//! elsewhere). The file uses the `key=value` text format of `Settings`.

use emu_core::config::Settings;
use std::path::PathBuf;

fn config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join("crabbox.toml");
            if portable.exists() {
                return portable;
            }
        }
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("CrabBoy").join("config.toml")
}

/// Load settings, returning defaults when the file is missing or unreadable.
pub fn load() -> Settings {
    match std::fs::read_to_string(config_path()) {
        Ok(text) => Settings::from_text(&text),
        Err(_) => Settings::default(),
    }
}

/// Persist settings, creating the parent directory if needed.
pub fn save(settings: &Settings) {
    let path = config_path();
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("failed to create config directory {}: {e}", dir.display());
            return;
        }
    }
    if let Err(e) = std::fs::write(&path, settings.to_text()) {
        eprintln!("failed to write config {}: {e}", path.display());
    }
}

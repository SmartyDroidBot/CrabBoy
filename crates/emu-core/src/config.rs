//! Portable user settings shared by frontends.
//!
//! This module is pure data and text (de)serialization: the cores and this
//! crate never touch the filesystem. Frontends decide where to store the
//! returned text (for example `config.toml`-style `key=value` lines) and how
//! to map key/gamepad names to platform events.

use crate::Button;

/// Number of numbered save-state slots frontends expose.
pub const STATE_SLOTS: usize = 10;

/// Fully resolved user settings with safe defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Master output volume in percent (`0..=100`).
    pub master_volume: u8,
    pub muted: bool,
    /// Multiplier applied while fast-forward is held/toggled (`1..=8`).
    pub fast_forward_multiplier: u8,
    /// Drop frames when queued audio exceeds this many milliseconds.
    pub frame_skip_threshold_ms: u16,
    /// Render and replay screen with integer scaling when possible.
    pub integer_scaling: bool,
    /// Use linear (smooth) texture filtering instead of nearest-neighbour.
    pub linear_filter: bool,
    pub fullscreen: bool,
    /// Enable periodic snapshots for hold-to-rewind.
    pub rewind_enabled: bool,
    /// Maximum rewind history in seconds.
    pub rewind_seconds: u16,
    /// Frames between rewind snapshots.
    pub rewind_interval_frames: u8,
    /// Optional override paths (empty/None uses the frontend default).
    pub save_dir: Option<String>,
    pub screenshot_dir: Option<String>,
    pub bios_path: Option<String>,
    pub boot_rom_path: Option<String>,
    /// Most recently opened ROMs, newest first.
    pub recent_roms: Vec<String>,
    /// Button -> keyboard key name, in stable [`Button::ALL`] order.
    pub keyboard: Vec<(Button, String)>,
    /// Button -> gamepad button/axis name.
    pub gamepad: Vec<(Button, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            master_volume: 100,
            muted: false,
            fast_forward_multiplier: 4,
            frame_skip_threshold_ms: 120,
            integer_scaling: false,
            linear_filter: false,
            fullscreen: false,
            rewind_enabled: true,
            rewind_seconds: 30,
            rewind_interval_frames: 4,
            save_dir: None,
            screenshot_dir: None,
            bios_path: None,
            boot_rom_path: None,
            recent_roms: Vec::new(),
            keyboard: default_keyboard(),
            gamepad: default_gamepad(),
        }
    }
}

/// Default desktop keyboard layout.
pub fn default_keyboard() -> Vec<(Button, String)> {
    let mut v = Vec::new();
    for b in Button::ALL {
        let key = match b {
            Button::Up => "ArrowUp",
            Button::Down => "ArrowDown",
            Button::Left => "ArrowLeft",
            Button::Right => "ArrowRight",
            Button::A => "Z",
            Button::B => "X",
            Button::Start => "Enter",
            Button::Select => "Backspace",
            Button::L => "A",
            Button::R => "S",
            Button::X => "C",
            Button::Y => "V",
        };
        v.push((b, key.to_string()));
    }
    v
}

/// Default gamepad layout (standard mapping names).
pub fn default_gamepad() -> Vec<(Button, String)> {
    let mut v = Vec::new();
    for b in Button::ALL {
        let name = match b {
            Button::Up => "DPadUp",
            Button::Down => "DPadDown",
            Button::Left => "DPadLeft",
            Button::Right => "DPadRight",
            Button::A => "South",
            Button::B => "East",
            Button::Start => "Start",
            Button::Select => "Select",
            Button::L => "LeftShoulder",
            Button::R => "RightShoulder",
            Button::X => "West",
            Button::Y => "North",
        };
        v.push((b, name.to_string()));
    }
    v
}

fn button_name(b: Button) -> &'static str {
    match b {
        Button::A => "A",
        Button::B => "B",
        Button::X => "X",
        Button::Y => "Y",
        Button::L => "L",
        Button::R => "R",
        Button::Start => "Start",
        Button::Select => "Select",
        Button::Up => "Up",
        Button::Down => "Down",
        Button::Left => "Left",
        Button::Right => "Right",
    }
}

fn button_from_name(s: &str) -> Option<Button> {
    Button::ALL.into_iter().find(|&b| button_name(b) == s)
}

impl Settings {
    /// Clamp every field into its valid range and repair missing bindings.
    /// Unknown or duplicate bindings are replaced by defaults.
    pub fn clamp(&mut self) {
        self.master_volume = self.master_volume.min(100);
        self.fast_forward_multiplier = self.fast_forward_multiplier.clamp(1, 8);
        self.rewind_seconds = self.rewind_seconds.clamp(0, 300);
        self.rewind_interval_frames = self.rewind_interval_frames.clamp(1, 60);
        self.recent_roms.truncate(10);
        repair_bindings(&mut self.keyboard, default_keyboard());
        repair_bindings(&mut self.gamepad, default_gamepad());
        for p in [
            &mut self.save_dir,
            &mut self.screenshot_dir,
            &mut self.bios_path,
            &mut self.boot_rom_path,
        ] {
            if p.as_deref().is_some_and(str::is_empty) {
                *p = None;
            }
        }
    }

    /// Serialize as `key=value` lines. Bindings are `keyboard.A=Z` and
    /// `gamepad.A=South`; recent ROMs are numbered `recent.0=...`.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let mut push = |k: &str, v: String| {
            out.push_str(k);
            out.push('=');
            out.push_str(&v.replace('\n', " "));
            out.push('\n');
        };
        push("volume", self.master_volume.to_string());
        push("muted", self.muted.to_string());
        push(
            "fast_forward_multiplier",
            self.fast_forward_multiplier.to_string(),
        );
        push(
            "frame_skip_threshold_ms",
            self.frame_skip_threshold_ms.to_string(),
        );
        push("integer_scaling", self.integer_scaling.to_string());
        push("linear_filter", self.linear_filter.to_string());
        push("fullscreen", self.fullscreen.to_string());
        push("rewind_enabled", self.rewind_enabled.to_string());
        push("rewind_seconds", self.rewind_seconds.to_string());
        push(
            "rewind_interval_frames",
            self.rewind_interval_frames.to_string(),
        );
        if let Some(p) = &self.save_dir {
            push("save_dir", p.clone());
        }
        if let Some(p) = &self.screenshot_dir {
            push("screenshot_dir", p.clone());
        }
        if let Some(p) = &self.bios_path {
            push("bios_path", p.clone());
        }
        if let Some(p) = &self.boot_rom_path {
            push("boot_rom_path", p.clone());
        }
        for (i, rom) in self.recent_roms.iter().enumerate() {
            push(&format!("recent.{i}"), rom.clone());
        }
        for (b, k) in &self.keyboard {
            push(&format!("keyboard.{}", button_name(*b)), k.clone());
        }
        for (b, k) in &self.gamepad {
            push(&format!("gamepad.{}", button_name(*b)), k.clone());
        }
        out
    }

    /// Parse text produced by [`Settings::to_text`]. Unknown keys are ignored
    /// and missing or malformed values keep their defaults.
    pub fn from_text(text: &str) -> Settings {
        let mut s = Settings::default();
        s.keyboard.clear();
        s.gamepad.clear();
        let mut recent: Vec<(usize, String)> = Vec::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().to_string();
            let parse_bool = |v: &str| matches!(v, "true" | "1" | "yes");
            match key.trim() {
                "volume" => {
                    if let Ok(v) = value.parse::<u8>() {
                        s.master_volume = v.min(100);
                    }
                }
                "muted" => s.muted = parse_bool(&value),
                "fast_forward_multiplier" => {
                    if let Ok(v) = value.parse::<u8>() {
                        s.fast_forward_multiplier = v.clamp(1, 8);
                    }
                }
                "frame_skip_threshold_ms" => {
                    if let Ok(v) = value.parse::<u16>() {
                        s.frame_skip_threshold_ms = v;
                    }
                }
                "integer_scaling" => s.integer_scaling = parse_bool(&value),
                "linear_filter" => s.linear_filter = parse_bool(&value),
                "fullscreen" => s.fullscreen = parse_bool(&value),
                "rewind_enabled" => s.rewind_enabled = parse_bool(&value),
                "rewind_seconds" => {
                    if let Ok(v) = value.parse::<u16>() {
                        s.rewind_seconds = v.clamp(0, 300);
                    }
                }
                "rewind_interval_frames" => {
                    if let Ok(v) = value.parse::<u8>() {
                        s.rewind_interval_frames = v.clamp(1, 60);
                    }
                }
                "save_dir" if !value.is_empty() => s.save_dir = Some(value),
                "screenshot_dir" if !value.is_empty() => s.screenshot_dir = Some(value),
                "bios_path" if !value.is_empty() => s.bios_path = Some(value),
                "boot_rom_path" if !value.is_empty() => s.boot_rom_path = Some(value),
                _ => {
                    if let Some(n) = key.trim().strip_prefix("recent.") {
                        if let Ok(i) = n.parse::<usize>() {
                            recent.push((i, value));
                        }
                    } else if let Some(b) = key.trim().strip_prefix("keyboard.") {
                        if let Some(btn) = button_from_name(b) {
                            s.keyboard.push((btn, value));
                        }
                    } else if let Some(b) = key.trim().strip_prefix("gamepad.") {
                        if let Some(btn) = button_from_name(b) {
                            s.gamepad.push((btn, value));
                        }
                    }
                }
            }
        }
        recent.sort_by_key(|(i, _)| *i);
        s.recent_roms = recent.into_iter().map(|(_, v)| v).collect();
        s.clamp();
        s
    }
}

fn repair_bindings(list: &mut Vec<(Button, String)>, defaults: Vec<(Button, String)>) {
    // Keep the first binding for each button, drop empty/unknown entries and
    // fill missing buttons from the defaults.
    let mut kept: Vec<(Button, String)> = Vec::new();
    for (b, name) in list.drain(..) {
        if !name.trim().is_empty() && !kept.iter().any(|(kb, _)| *kb == b) {
            kept.push((b, name));
        }
    }
    for (b, name) in defaults {
        if !kept.iter().any(|(kb, _)| *kb == b) {
            kept.push((b, name));
        }
    }
    *list = kept;
}

/// Stable per-ROM key for per-game settings: 64-bit FNV-1a over the first
/// 16 KiB of the ROM (header included), formatted as 16 hex digits.
pub fn per_rom_key(rom: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &rom[..rom.len().min(0x4000)] {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_every_button_once() {
        let s = Settings::default();
        assert_eq!(s.keyboard.len(), Button::ALL.len());
        assert_eq!(s.gamepad.len(), Button::ALL.len());
        for b in Button::ALL {
            assert_eq!(s.keyboard.iter().filter(|(kb, _)| *kb == b).count(), 1);
            assert_eq!(s.gamepad.iter().filter(|(kb, _)| *kb == b).count(), 1);
        }
    }

    #[test]
    fn round_trips_through_text() {
        let mut s = Settings {
            master_volume: 42,
            muted: true,
            fast_forward_multiplier: 8,
            integer_scaling: true,
            rewind_enabled: false,
            rewind_seconds: 90,
            save_dir: Some("C:/saves".to_string()),
            recent_roms: vec!["a.gb".to_string(), "b.gba".to_string()],
            ..Settings::default()
        };
        s.keyboard[0].1 = "Q".to_string();
        let text = s.to_text();
        let back = Settings::from_text(&text);
        assert_eq!(back, s);
    }

    #[test]
    fn repairs_bad_and_clamps_out_of_range_values() {
        let s = Settings::from_text(
            "volume=250\nfast_forward_multiplier=0\nrewind_seconds=9999\n\
             keyboard.A=\nkeyboard.A=Q\nkeyboard.A=P\nsave_dir=\nunknown=1\n",
        );
        assert_eq!(s.master_volume, 100);
        assert_eq!(s.fast_forward_multiplier, 1);
        assert_eq!(s.rewind_seconds, 300);
        assert_eq!(s.save_dir, None);
        let key_a: Vec<&String> = s
            .keyboard
            .iter()
            .filter(|(b, _)| *b == Button::A)
            .map(|(_, k)| k)
            .collect();
        assert_eq!(key_a, ["Q"]);
        assert_eq!(s.gamepad.len(), Button::ALL.len());
    }

    #[test]
    fn per_rom_key_is_stable_and_content_dependent() {
        let a = vec![0u8; 0x8000];
        let mut b = a.clone();
        b[0x134] = b'X';
        assert_eq!(per_rom_key(&a), per_rom_key(&a.clone()));
        assert_ne!(per_rom_key(&a), per_rom_key(&b));
        assert_eq!(per_rom_key(&a).len(), 16);
    }
}

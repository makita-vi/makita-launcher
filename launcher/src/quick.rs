//! The game's quick settings (`quick.ini` in its data folder): the ones its
//! Win+R menu changes too. Same format as the game's
//! (`victory_gpu::quick`): `[graphics]` applies at once in a running game,
//! `[game]` at its next start.

use std::path::{Path, PathBuf};

use crate::game::Dirs;

pub const SHORTCUT_ENV: &str = "VICTORY_QUICK_SHORTCUT";
pub const CONTROLS_ENV: &str = "VICTORY_CUSTOM_CONTROLS";

#[derive(Default)]
pub struct Overlay {
    pub available: bool,
    pub picture: bool,
    pub configurable_shortcut: bool,
    pub configurable_controls: bool,
}

impl Overlay {
    /// Detect the Makita overlay in installed executables, including legacy builds.
    pub fn detect(exe: &Path) -> Self {
        let Ok(binary) = std::fs::read(exe) else { return Self::default() };
        let has = |marker: &[u8]| binary.windows(marker.len()).any(|bytes| bytes == marker);
        let picture = has(b"Makita quick settings:") && has(b"QUICK SETTINGS");
        let available = picture || has(b"MAKITA CONTROL SETTINGS");
        Self {
            available,
            picture,
            configurable_shortcut: available && has(SHORTCUT_ENV.as_bytes()),
            configurable_controls: has(CONTROLS_ENV.as_bytes()),
        }
    }
}

/// The only output size the game's built-in AMD FSR 4 runs at (any other
/// ends the game: "maxUpscaleSize must be 1920x1080").
pub const FSR4_OUTPUT: (u32, u32) = (1920, 1080);

/// The game's output sizes (its own mode list).
pub const OUTPUTS: [(u32, u32); 5] = [(3840, 2160), (2560, 1440), (1920, 1080), (1664, 936), (1280, 720)];
/// Render scales of the game's own upscaler, as AMD names its ratios.
pub const SCALES: [(f32, &str); 5] = [
    (0.5, "50% Performance"),
    (0.59, "59% Balanced"),
    (0.67, "67% Quality"),
    (0.77, "77% Ultra Quality"),
    (1.0, "100% Native"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Quick {
    /// AMD FSR 1 on the presented picture.
    pub fsr: bool,
    /// RCAS sharpening, percent; 0 is off.
    pub sharpness: u32,
    /// The game's output size; `None` is its own (3840x2160).
    pub output: Option<(u32, u32)>,
    /// 6 the game's own temporal upscaler, 7 its built-in AMD FidelityFX.
    pub upscaler: Option<u32>,
    /// The game's own upscaler's render scale; `None` is its 67 %.
    pub render_scale: Option<f32>,
    /// AMD frame generation from the game's FSR 4 inputs (needs upscaler 7).
    pub framegen: bool,
}

impl Default for Quick {
    fn default() -> Self {
        Quick { fsr: false, sharpness: 80, output: None, upscaler: None, render_scale: None, framegen: false }
    }
}

pub fn path(dirs: &Dirs) -> PathBuf {
    dirs.data.join("quick.ini")
}

pub fn parse_output(value: &str) -> Option<(u32, u32)> {
    crate::tune::parse_size(value).filter(|size| OUTPUTS.contains(size))
}

impl Quick {
    pub fn uses_game_fsr(&self) -> bool {
        self.framegen || self.upscaler == Some(7)
    }

    pub fn parse(text: &str) -> Quick {
        let mut q = Quick::default();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            match (section.as_str(), key.as_str()) {
                ("graphics", "fsr") => q.fsr = matches!(value.to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes"),
                ("graphics", "sharpness") => q.sharpness = value.parse::<u32>().map_or(q.sharpness, |v| v.min(100)),
                ("game", "output") => q.output = parse_output(value),
                ("game", "upscaler") => q.upscaler = value.parse().ok().filter(|k| matches!(k, 6 | 7)),
                ("game", "framegen") => q.framegen = matches!(value.to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes"),
                ("game", "render_scale") => {
                    q.render_scale = value.parse().ok().filter(|s: &f32| (0.5..=1.0).contains(s));
                }
                _ => {}
            }
        }
        q
    }

    pub fn text(&self) -> String {
        let mut text = String::from(
            "# Makita quick settings: press F6 in the game to change them.\n\
             # [graphics] applies at once; [game] at the next start (and replaces\n\
             # VICTORY_OUTPUT, VICTORY_UPSCALER and VICTORY_RENDER_SCALE).\n\n[graphics]\n",
        );
        text += &format!("fsr = {}\nsharpness = {}\n\n[game]\n", if self.fsr { "on" } else { "off" }, self.sharpness);
        if let Some((w, h)) = self.output {
            text += &format!("output = {w}x{h}\n");
        }
        if let Some(k) = self.upscaler {
            text += &format!("upscaler = {k}\n");
        }
        if let Some(s) = self.render_scale {
            text += &format!("render_scale = {s}\n");
        }
        if self.framegen {
            text += "framegen = on\n";
        }
        text
    }

    /// The file's settings; the defaults if there is none.
    pub fn load(path: &Path) -> Quick {
        std::fs::read_to_string(path).map(|t| Quick::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, dirs: &Dirs) -> Result<(), String> {
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(&dirs.lock)
            .map_err(|e| format!("{}: {e}", dirs.lock.display()))?;
        lock.try_lock().map_err(|_| "Press F6 in the game to change quick settings while it is running.")?;
        let path = path(dirs);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("ini.tmp");
        std::fs::write(&tmp, self.text())
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_back_and_match_the_games_format() {
        let q = Quick { fsr: true, sharpness: 60, output: Some((1920, 1080)), upscaler: Some(7), render_scale: Some(0.59), framegen: true };
        assert_eq!(Quick::parse(&q.text()), q);
        assert_eq!(Quick::parse(&Quick::default().text()), Quick::default());
        // What the game itself writes.
        let game = "[graphics]\nfsr = on\nsharpness = 70\n\n[game]\noutput = 2560x1440\nrender_scale = 0.5\n";
        let q = Quick::parse(game);
        assert!(q.fsr && q.sharpness == 70 && q.output == Some((2560, 1440)) && q.render_scale == Some(0.5));
        assert_eq!(Quick::parse("[game]\noutput = 1000x1000\n").output, None);
    }
}

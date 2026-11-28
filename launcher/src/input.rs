//! Edit the game's input.ini without rewriting unrelated settings or comments.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::game::Dirs;

const DEFAULT: &str = include_str!("input-default.ini");

pub const BINDINGS: &[(&str, &str)] = &[
    ("LeftUp", "Left stick up"),
    ("LeftDown", "Left stick down"),
    ("LeftLeft", "Left stick left"),
    ("LeftRight", "Left stick right"),
    ("Walk", "Walk modifier"),
    ("RightUp", "Camera up"),
    ("RightDown", "Camera down"),
    ("RightLeft", "Camera left"),
    ("RightRight", "Camera right"),
    ("A", "A"),
    ("B", "B"),
    ("X", "X"),
    ("Y", "Y"),
    ("LB", "Left bumper"),
    ("RB", "Right bumper"),
    ("LT", "Left trigger"),
    ("RT", "Right trigger"),
    ("LS", "Left stick click"),
    ("RS", "Right stick click"),
    ("Up", "D-pad up"),
    ("Down", "D-pad down"),
    ("Left", "D-pad left"),
    ("Right", "D-pad right"),
    ("Menu", "Menu"),
    ("View", "View"),
];
pub const HOTKEYS: &[(&str, &str)] = &[
    ("release_mouse", "Release cursor"),
    ("vehicle_layout", "Switch vehicle layout"),
    ("vehicle_layout_auto", "Switch on key tap"),
];

const KEY_NAMES: &str = "Backspace Tab Enter Pause CapsLock Esc Escape Space PageUp PageDown End Home Left Up Right Down Insert Delete Num0 Num1 Num2 Num3 Num4 Num5 Num6 Num7 Num8 Num9 NumMul NumAdd NumSub NumDecimal NumDiv LShift RShift LCtrl RCtrl LAlt RAlt Semicolon Equals Comma Minus Period Slash Grave LBracket Backslash RBracket Quote";
const MOUSE_NAMES: &str = "Mouse1 Mouse2 Mouse3 Mouse4 Mouse5 WheelUp WheelDown";
type Values = BTreeMap<(&'static str, &'static str), Option<String>>;

/// The `[mouse]` settings and the control scheme.
#[derive(Clone, Debug, PartialEq)]
pub struct Mouse {
    pub sensitivity: f32,
    pub invert_y: bool,
    pub smoothing_ms: f32,
    pub deadzone: f32,
    pub curve: f32,
    pub capture: bool,
    /// `[options] scheme = classic`.
    pub classic: bool,
}

impl Mouse {
    fn read(text: &str) -> Mouse {
        let number = |key: &str, default: f32| {
            value(text, "mouse", key).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(default)
        };
        let flag = |key: &str, default: bool| match value(text, "mouse", key).map(str::to_ascii_lowercase).as_deref() {
            Some("true" | "yes" | "on" | "1") => true,
            Some("false" | "no" | "off" | "0") => false,
            _ => default,
        };
        Mouse {
            sensitivity: number("sensitivity", 1.0),
            invert_y: flag("invert_y", false),
            smoothing_ms: number("smoothing_ms", 35.0),
            deadzone: number("deadzone", 0.2).min(0.95),
            curve: number("curve", 1.0).max(0.1),
            capture: flag("capture", true),
            classic: value(text, "options", "scheme").is_some_and(|v| v.eq_ignore_ascii_case("classic")),
        }
    }

    /// The lines that changed from `was`: section, key, value.
    fn changes(&self, was: &Mouse) -> Vec<(&'static str, &'static str, String)> {
        let mut out = Vec::new();
        let mut put = |differs: bool, section, key, value: String| {
            if differs {
                out.push((section, key, value));
            }
        };
        put(self.sensitivity != was.sensitivity, "mouse", "sensitivity", format!("{}", self.sensitivity));
        put(self.invert_y != was.invert_y, "mouse", "invert_y", self.invert_y.to_string());
        put(self.smoothing_ms != was.smoothing_ms, "mouse", "smoothing_ms", format!("{}", self.smoothing_ms.round()));
        put(self.deadzone != was.deadzone, "mouse", "deadzone", format!("{:.2}", self.deadzone));
        put(self.curve != was.curve, "mouse", "curve", format!("{:.1}", self.curve));
        put(self.capture != was.capture, "mouse", "capture", self.capture.to_string());
        put(self.classic != was.classic, "options", "scheme", if self.classic { "classic" } else { "default" }.into());
        out
    }
}

pub struct Editor {
    pub path: PathBuf,
    pub section: &'static str,
    pub values: Values,
    pub mouse: Mouse,
    source: Option<String>,
    original_values: Values,
    original_mouse: Mouse,
}

impl Editor {
    pub fn load(dirs: &Dirs) -> Result<Self, String> {
        let path = input_path(dirs)?;
        Self::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn read(path: &Path) -> io::Result<Self> {
        let source = read_optional(path)?;
        let text = source.as_deref().unwrap_or(DEFAULT);
        let mut values = Values::new();
        for (section, bindings) in [
            ("foot", BINDINGS),
            ("vehicle", BINDINGS),
            ("classic", BINDINGS),
            ("options", HOTKEYS),
        ] {
            for &(key, _) in bindings {
                values.insert((section, key), value(text, section, key).map(str::to_owned));
            }
        }
        let mouse = Mouse::read(text);
        Ok(Self {
            path: path.to_owned(),
            section: "foot",
            original_values: values.clone(),
            values,
            original_mouse: mouse.clone(),
            mouse,
            source,
        })
    }

    pub fn dirty(&self) -> bool {
        self.original_values != self.values || self.original_mouse != self.mouse
    }

    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty() {
            return Ok(());
        }
        let mut text = self.source.as_deref().unwrap_or(DEFAULT).to_owned();
        for (&(section, key), new) in &self.values {
            if self.original_values.get(&(section, key)) == Some(new) {
                continue;
            }
            if let Some(new) = new {
                validate(section, key, new)?;
            }
            replace(&mut text, section, key, new.as_deref().map(str::trim));
        }
        if !self.mouse.sensitivity.is_finite() || self.mouse.sensitivity < 0.01 {
            return Err("Mouse sensitivity must be at least 0.01.".into());
        }
        for (section, key, value) in self.mouse.changes(&self.original_mouse) {
            replace(&mut text, section, key, Some(&value));
        }
        if read_optional(&self.path).map_err(|e| e.to_string())? != self.source {
            return Err("input.ini changed on disk. Reload before saving.".into());
        }
        write_atomic(&self.path, &text).map_err(|e| format!("{}: {e}", self.path.display()))?;
        self.source = Some(text);
        self.original_values.clone_from(&self.values);
        self.original_mouse = self.mouse.clone();
        Ok(())
    }
}

pub fn input_path(dirs: &Dirs) -> Result<PathBuf, String> {
    let settings = read_optional(&dirs.settings_ini()).map_err(|e| e.to_string())?;
    let mut overrides = Vec::new();
    crate::tune::apply(
        &mut overrides,
        crate::tune::user_settings(settings.as_deref().unwrap_or("")),
    );
    let path = |name| {
        overrides
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if let Some(value) = path("VICTORY_INPUT") {
        return host_path(dirs, value);
    }
    let data = match path("VICTORY_DATA_DIR") {
        Some(value) => host_path(dirs, value)?,
        None => dirs.data.clone(),
    };
    Ok(data.join("input.ini"))
}

/// Primary on-foot keys used by the generated prompt artwork.
pub fn prompt_bindings(dirs: &Dirs) -> Result<String, String> {
    let path = input_path(dirs)?;
    let source = read_optional(&path).map_err(|e| format!("Reading the controls: {e}"))?;
    Ok(primary_foot_keys(source.as_deref().unwrap_or(DEFAULT)))
}

fn primary_foot_keys(text: &str) -> String {
    let classic = value(text, "options", "scheme").is_some_and(|s| s.eq_ignore_ascii_case("classic"));
    BINDINGS
        .iter()
        .filter_map(|&(button, _)| {
            let keys = if classic { value(text, "classic", button) } else { None }
                .or_else(|| value(text, "foot", button))?;
            let primary = keys.split(',').map(str::trim)
                .find(|key| !key.is_empty() && validate("foot", button, key).is_ok())?;
            Some(format!("{button}\t{}\n", primary.to_ascii_uppercase()))
        })
        .collect()
}

fn host_path(dirs: &Dirs, value: &str) -> Result<PathBuf, String> {
    if cfg!(windows) {
        return Ok(dirs.data.join(value));
    }
    let value = value.replace('\\', "/");
    if value.starts_with("//") {
        return Err("The input file is on a Wine UNC path. Edit it from that location.".into());
    }
    if let Some((drive, rest)) = value.split_once(':') {
        let Some(rest) = rest.strip_prefix('/') else {
            return Err("Use an absolute Wine drive path for the input file.".into());
        };
        if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
            return Err("The input file has an invalid Wine drive path.".into());
        }
        let drive = drive.to_ascii_lowercase();
        let root = dirs.prefix.join("dosdevices").join(format!("{drive}:"));
        return match root.canonicalize() {
            Ok(root) => Ok(root.join(rest)),
            Err(e) if e.kind() == io::ErrorKind::NotFound && drive == "z" => {
                Ok(Path::new("/").join(rest))
            }
            Err(e) => Err(format!("{}: {e}", root.display())),
        };
    }
    Ok(dirs.bin.join(value))
}

fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    // Resolve existing links so saving through a custom path keeps the link.
    let resolved = path.canonicalize();
    let path = match &resolved {
        Ok(path) => path.as_path(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => path,
        Err(e) => return Err(io::Error::new(e.kind(), e.to_string())),
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), stamp.as_nanos()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

struct Entry {
    line: Range<usize>,
    value: Range<usize>,
    comment: Option<usize>,
}

fn entries(text: &str, section: &str, key: &str) -> (Vec<Entry>, Option<usize>) {
    let mut found = Vec::new();
    let (mut inside, mut end, mut offset) = (false, None, 0);
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let code = line.split('#').next().unwrap_or_default();
        if let Some(name) = code
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            inside = name.trim().eq_ignore_ascii_case(section);
        }
        if !inside {
            continue;
        }
        end = Some(offset);
        let Some((name, rhs)) = code.split_once('=') else {
            continue;
        };
        let rhs_start = start + name.len() + 1;
        let name = name.trim();
        let name = match name.to_ascii_lowercase().as_str() {
            "start" if matches!(section, "foot" | "vehicle" | "classic") => "Menu",
            "back" if matches!(section, "foot" | "vehicle" | "classic") => "View",
            _ => name,
        };
        if name.eq_ignore_ascii_case(key) {
            let first = if rhs.trim().is_empty() {
                rhs_start
            } else {
                rhs_start + rhs.len() - rhs.trim_start().len()
            };
            found.push(Entry {
                line: start..offset,
                value: first..first + rhs.trim().len(),
                comment: line.find('#').map(|at| start + at),
            });
        }
    }
    (found, end)
}

fn value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    entries(text, section, key)
        .0
        .last()
        .map(|e| &text[e.value.clone()])
}

fn replace(text: &mut String, section: &str, key: &str, new: Option<&str>) {
    let (entries, end) = entries(text, section, key);
    match new {
        Some(new) if !entries.is_empty() => {
            let range = entries.last().unwrap().value.clone();
            let needs_space = !new.is_empty() && text.as_bytes()[range.start - 1] == b'=';
            if needs_space {
                text.replace_range(range, &format!(" {new}"));
            } else {
                text.replace_range(range, new);
            }
        }
        Some(new) => {
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let at = end.unwrap_or(text.len());
            let prefix = if at == 0 || text[..at].ends_with('\n') {
                ""
            } else {
                nl
            };
            let heading = if end.is_some() {
                String::new()
            } else {
                format!("{nl}[{section}]{nl}")
            };
            text.insert_str(at, &format!("{prefix}{heading}{key} = {new}{nl}"));
        }
        None => {
            for entry in entries.into_iter().rev() {
                let end = entry.comment.unwrap_or(entry.line.end);
                text.replace_range(entry.line.start..end, "");
            }
        }
    }
}

fn validate(section: &str, key: &str, new: &str) -> Result<(), String> {
    if new.contains(['\n', '\r']) {
        return Err(format!("Use one line for {key}."));
    }
    if section == "options" && new.contains(',') {
        return Err(format!("Use one key for {key}."));
    }
    let valid_key = |name: &str| {
        name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric()
            || name
                .strip_prefix(['F', 'f'])
                .and_then(|n| n.parse::<u8>().ok())
                .is_some_and(|n| (1..=24).contains(&n))
            || KEY_NAMES
                .split_whitespace()
                .any(|k| k.eq_ignore_ascii_case(name))
            || (section != "options"
                && MOUSE_NAMES
                    .split_whitespace()
                    .any(|k| k.eq_ignore_ascii_case(name)))
    };
    for name in new.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        if !valid_key(name) {
            return Err(format!("Unknown or unsupported key {name:?} for {key}."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_use_primary_foot_keys_and_the_selected_classic_overrides() {
        let standard = primary_foot_keys(DEFAULT);
        assert!(standard.contains("A\tSPACE\n"));
        assert!(standard.contains("View\tM\n"));
        assert!(standard.contains("RT\tMOUSE1\n"));
        let classic = primary_foot_keys(&DEFAULT.replace("scheme = default", "scheme = classic"));
        assert!(classic.contains("A\tLSHIFT\n"));
        assert!(classic.contains("RT\tMOUSE1\n"));
        let overrides = primary_foot_keys("[foot]\nA=Unknown, E, Enter\nView=M\n[classic]\nView=\n[options]\nscheme=classic\n");
        assert_eq!(overrides, "A\tE\n");
    }

    #[test]
    fn edits_the_effective_binding_and_preserves_the_rest() {
        let original = "# My layout\r\n[foot]\r\nMenu = Esc\r\nStart = P  # pause\r\n[custom]\r\nfoo = bar\r\n";
        let mut text = original.to_owned();
        assert_eq!(value(&text, "foot", "Menu"), Some("P"));
        replace(&mut text, "foot", "Menu", Some("Enter, P"));
        assert_eq!(text, original.replace("Start = P", "Start = Enter, P"));
        replace(&mut text, "mouse", "sensitivity", Some("0.75"));
        assert!(text.ends_with("\r\n[mouse]\r\nsensitivity = 0.75\r\n"));
        assert_eq!(value(&text, "mouse", "sensitivity"), Some("0.75"));
    }

    #[test]
    fn empty_bindings_and_inherited_bindings_are_distinct() {
        let mut text =
            "[foot]\nMenu = Esc\n[vehicle]\nMenu = P\n[vehicle]\nStart =   # deliberate\n"
                .to_owned();
        assert_eq!(value(&text, "vehicle", "Menu"), Some(""));
        replace(&mut text, "vehicle", "Menu", Some("Enter"));
        assert!(text.contains("Start = Enter   # deliberate"));
        replace(&mut text, "vehicle", "Menu", None);
        assert_eq!(value(&text, "vehicle", "Menu"), None);
        assert_eq!(value(&text, "foot", "Menu"), Some("Esc"));
        assert!(text.contains("# deliberate\n"));
    }

    #[test]
    fn saves_first_run_controls_and_checks_for_external_edits() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "victory-controls-test-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("input.ini");
        let mut editor = Editor::read(&path).unwrap();
        assert!(!editor.dirty());
        editor
            .values
            .insert(("foot", "LeftUp"), Some("Q, Up".into()));
        editor.mouse.sensitivity = 0.7;
        editor.save().unwrap();
        assert!(!editor.dirty());
        let mut text = fs::read_to_string(&path).unwrap();
        assert_eq!(value(&text, "foot", "LeftUp"), Some("Q, Up"));
        assert_eq!(value(&text, "mouse", "sensitivity"), Some("0.7"));
        assert_eq!(value(&text, "foot", "LeftDown"), Some("S"));
        editor.mouse.sensitivity = 0.8;
        text.push_str("# external edit\n");
        fs::write(&path, &text).unwrap();
        assert!(editor.save().unwrap_err().contains("changed on disk"));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn validates_keys_and_distinguishes_hotkeys_from_bindings() {
        assert!(validate("foot", "RT", "Mouse1, k, WheelUp").is_ok());
        assert!(validate("options", "release_mouse", "F24").is_ok());
        assert!(validate("options", "release_mouse", "").is_ok());
        assert!(validate("options", "release_mouse", "F2, F3").is_err());
        assert!(validate("options", "vehicle_layout", "Mouse1").is_err());
        assert!(validate("foot", "RT", "F25").is_err());
    }

    #[test]
    fn mouse_settings_are_written_only_when_changed() {
        let text = "[mouse]\nsensitivity = 1.0\ninvert_y = false   # flip\n[options]\nscheme = default\n";
        let was = Mouse::read(text);
        assert!(!was.invert_y && !was.classic && was.capture && was.smoothing_ms == 35.0);
        let mut now = was.clone();
        now.invert_y = true;
        now.classic = true;
        let mut out = text.to_owned();
        for (section, key, value) in now.changes(&was) {
            replace(&mut out, section, key, Some(&value));
        }
        assert_eq!(out, "[mouse]\nsensitivity = 1.0\ninvert_y = true   # flip\n[options]\nscheme = classic\n");
        assert_eq!(Mouse::read(&out), now);
    }
}

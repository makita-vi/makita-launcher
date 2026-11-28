//! Engine launch variables and their per-engine overrides.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc::Receiver};

pub const CATALOG_FILE: &str = "victory-settings.txt";
const CATALOG: &str = include_str!("victory-settings.tsv");
const PREFIX: &str = "VICTORY_";

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Bool,
    Integer,
    Decimal,
    Size,
    Output,
    Choices(&'static str),
    Folder,
    Path,
    Text,
}

impl Kind {
    pub fn choices(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let values = match self {
            Self::Choices(values) => values,
            _ => "",
        };
        values
            .split('|')
            .filter_map(|choice| choice.split_once('='))
    }

    pub fn initial(self) -> String {
        match self {
            Self::Bool | Self::Integer | Self::Decimal => "0".into(),
            Self::Size | Self::Output => "1920x1080".into(),
            Self::Choices(_) => self.choices().next().map_or("", |(value, _)| value).into(),
            _ => String::new(),
        }
    }

    pub fn accepts(self, value: &str) -> bool {
        match self {
            Self::Bool => matches!(value, "0" | "1"),
            Self::Integer => value.parse::<i64>().is_ok() || value.parse::<u64>().is_ok(),
            Self::Decimal => value.parse::<f64>().is_ok_and(f64::is_finite),
            Self::Size => crate::tune::parse_size(value).is_some(),
            Self::Output => crate::quick::parse_output(value).is_some(),
            Self::Choices(_) => self.choices().any(|(candidate, _)| candidate == value),
            _ => true,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Field {
    pub kind: Kind,
    pub help: &'static str,
}

fn known_fields() -> &'static BTreeMap<&'static str, Field> {
    static FIELDS: OnceLock<BTreeMap<&'static str, Field>> = OnceLock::new();
    FIELDS.get_or_init(|| {
        CATALOG
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let name = parts.next().filter(|name| valid_name(name))?;
                let kind = match parts.next() {
                    Some("bool") => Kind::Bool,
                    Some("integer") => Kind::Integer,
                    Some("decimal") => Kind::Decimal,
                    Some("size") => Kind::Size,
                    Some("size-list") => Kind::Output,
                    Some("folder") => Kind::Folder,
                    Some("path") => Kind::Path,
                    Some(values) if values.contains('=') => Kind::Choices(values),
                    _ => Kind::Text,
                };
                Some((
                    name,
                    Field {
                        kind,
                        help: parts.next().unwrap_or_default(),
                    },
                ))
            })
            .collect()
    })
}

pub fn field(name: &str) -> Field {
    known_fields().get(name).copied().unwrap_or(Field {
        kind: Kind::Text,
        help: "",
    })
}

pub fn valid_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
}

pub fn catalog(engine_dir: &Path, presets: &[crate::engine::Preset]) -> BTreeSet<String> {
    let mut names: BTreeSet<_> = known_fields()
        .keys()
        .map(|name| (*name).to_owned())
        .collect();
    if let Ok(text) = fs::read_to_string(engine_dir.join(CATALOG_FILE)) {
        names.extend(
            text.lines()
                .filter(|name| valid_name(name))
                .map(str::to_owned),
        );
    }
    names.extend(
        presets
            .iter()
            .flat_map(|preset| preset.settings.iter())
            .filter(|(name, _)| valid_name(name))
            .map(|(name, _)| name.clone()),
    );
    names
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Override {
    #[default]
    Inherit,
    Set(String),
    Unset,
}

pub fn overrides(path: &Path) -> io::Result<BTreeMap<String, Override>> {
    read(path).map(|text| {
        crate::tune::user_settings(&text)
            .into_iter()
            .map(|(name, value)| (name, value.map_or(Override::Unset, Override::Set)))
            .collect()
    })
}

fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

fn assignment(line: &str) -> Option<&str> {
    let (name, _) = line.trim().split_once('=')?;
    Some(name.trim())
}

fn edited(text: &str, name: &str, value: &Override) -> String {
    let body = text.trim_start_matches('\u{feff}');
    let newline = if body.lines().next().is_some()
        && body
            .split_inclusive('\n')
            .next()
            .is_some_and(|s| s.ends_with("\r\n"))
    {
        "\r\n"
    } else {
        "\n"
    };
    let same = |line: &str| assignment(line).is_some_and(|key| key.eq_ignore_ascii_case(name));
    let last = body
        .split_inclusive('\n')
        .enumerate()
        .filter(|(_, line)| same(line))
        .map(|(index, _)| index)
        .last();
    let set = match value {
        Override::Set(value) => Some(value.as_str()),
        Override::Unset => Some(""),
        Override::Inherit => None,
    };
    let mut result = text[..text.len() - body.len()].to_owned();
    for (index, line) in body.split_inclusive('\n').enumerate() {
        if same(line) {
            if Some(index) == last
                && let Some(value) = set
            {
                result.push_str(&format!("{name}={value}{newline}"));
            }
        } else {
            result.push_str(line);
        }
    }
    if last.is_none()
        && let Some(value) = set
    {
        if result.len() > text.len() - body.len() && !result.ends_with('\n') {
            result.push_str(newline);
        }
        result.push_str(&format!("{name}={value}{newline}"));
    }
    result
}

pub fn save(path: &Path, name: &str, original: &Override, value: &Override) -> Result<(), String> {
    if !valid_name(name) {
        return Err("Use a VICTORY_ name with letters, numbers, and underscores.".into());
    }
    if let Override::Set(value) = value
        && (value.trim().is_empty() || value.contains(['\n', '\r', '\0']))
    {
        return Err("Enter a value on one line, or choose Unset.".into());
    }
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|error| error.to_string())?;
    lock.try_lock()
        .map_err(|error| format!("Another launcher is saving these settings. {error}"))?;
    let text = read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let saved = crate::tune::user_settings(&text)
        .into_iter()
        .rev()
        .find(|(key, _)| key == name)
        .map_or(Override::Inherit, |(_, value)| {
            value.map_or(Override::Unset, Override::Set)
        });
    if &saved != original {
        return Err("This variable changed on disk. Select it again to reload its value.".into());
    }
    crate::input::write_atomic(path, &edited(&text, name, value))
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Inherit,
    Set,
    Unset,
}

pub struct Draft {
    pub name: String,
    pub original: Override,
    pub mode: Mode,
    pub value: String,
    pub raw: bool,
}

impl Draft {
    pub fn new(name: String, original: Override, effective: Option<&str>) -> Self {
        let kind = field(&name).kind;
        let (mode, value) = match &original {
            Override::Set(value) => (Mode::Set, value.clone()),
            Override::Unset => (Mode::Unset, kind.initial()),
            Override::Inherit => (
                Mode::Inherit,
                effective.map_or_else(|| kind.initial(), str::to_owned),
            ),
        };
        let raw = !kind.accepts(&value);
        Self {
            name,
            original,
            mode,
            value,
            raw,
        }
    }

    pub fn value(&self) -> Override {
        match self.mode {
            Mode::Inherit => Override::Inherit,
            Mode::Set => Override::Set(self.value.trim().to_owned()),
            Mode::Unset => Override::Unset,
        }
    }
}

#[derive(Default)]
pub struct Editor {
    pub open: bool,
    pub names: Option<BTreeSet<String>>,
    pub search: String,
    pub only_overrides: bool,
    pub draft: Option<Draft>,
    pub notice: Option<(crate::tune::Level, String)>,
    pub folder_picker: Option<Receiver<Option<PathBuf>>>,
}

impl Editor {
    pub fn switched_engine(&mut self) {
        self.names = None;
        self.draft = None;
        self.notice = None;
        self.folder_picker = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_only_the_selected_key_and_uses_the_last_assignment() {
        let before = "\u{feff}# settings\r\nVICTORY_X=1\r\n# keep\r\nvictory_x = 2\r\nVICTORY_Y=7";
        assert_eq!(
            edited(before, "VICTORY_X", &Override::Unset),
            "\u{feff}# settings\r\n# keep\r\nVICTORY_X=\r\nVICTORY_Y=7"
        );
        assert_eq!(
            edited(before, "VICTORY_X", &Override::Inherit),
            "\u{feff}# settings\r\n# keep\r\nVICTORY_Y=7"
        );
        assert_eq!(
            edited(before, "VICTORY_Z", &Override::Set("3".into())),
            format!("{before}\r\nVICTORY_Z=3\r\n")
        );
    }

    #[test]
    fn known_options_have_typed_values_and_unknown_names_are_editable() {
        assert!(field("VICTORY_FIDELITYFX_FRAMEGEN").kind.accepts("4"));
        assert!(!field("VICTORY_FIDELITYFX_FRAMEGEN").kind.accepts("5"));
        assert!(field("VICTORY_OUTPUT").kind.accepts("1920x1080"));
        assert!(!field("VICTORY_OUTPUT").kind.accepts("1200x750"));
        assert!(field("VICTORY_FORK_ONLY").kind.accepts("custom"));
        assert!(!valid_name("VICTORY_"));
        assert!(!valid_name("VICTORY_FOO=7"));
    }

    #[test]
    fn saving_preserves_other_variables_and_rejects_a_stale_edit() {
        let dir = std::env::temp_dir().join(format!("makita-advanced-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.ini");
        fs::write(&path, "# keep\nVICTORY_FORK_ONLY=original\n").unwrap();
        let key = "VICTORY_THIN_THREADS";
        let inherited = Override::Inherit;
        let set = Override::Set("5".into());
        save(&path, key, &inherited, &set).unwrap();
        assert_eq!(overrides(&path).unwrap().get(key), Some(&set));
        assert!(save(&path, key, &inherited, &Override::Unset).is_err());
        save(&path, key, &set, &Override::Unset).unwrap();

        let mut launch = vec![(key.to_owned(), "4".into())];
        crate::tune::apply(
            &mut launch,
            crate::tune::user_settings(&fs::read_to_string(&path).unwrap()),
        );
        assert_eq!(
            launch,
            [("VICTORY_FORK_ONLY".to_owned(), "original".into())]
        );
        save(&path, key, &Override::Unset, &inherited).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# keep\nVICTORY_FORK_ONLY=original\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

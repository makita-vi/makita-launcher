//! Engine identities and compatibility with existing RAZDA4A presets.

use std::fs;
use std::path::{Path, PathBuf};

use crate::tune::{self, WindowLimit};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Makita,
    Razda4a,
    Fork(u64),
}

impl Engine {
    pub const ALL: [Engine; 2] = [Engine::Makita, Engine::Razda4a];

    pub fn id(self) -> String {
        match self {
            Engine::Makita => "makita".into(),
            Engine::Razda4a => "razda4a".into(),
            Engine::Fork(id) => format!("fork-{id:016x}"),
        }
    }

    pub fn parse(id: &str) -> Option<Engine> {
        let id = id.trim();
        if let Some(hex) = id.strip_prefix("fork-").filter(|hex| hex.len() == 16) {
            return u64::from_str_radix(hex, 16).ok().map(Engine::Fork);
        }
        Engine::ALL.into_iter().find(|e| e.id().eq_ignore_ascii_case(id))
    }

    pub fn name(self) -> &'static str {
        match self {
            Engine::Makita => "Makita (legacy)",
            Engine::Razda4a => "RAZDA4A XEN (legacy)",
            Engine::Fork(_) => "Victory fork",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Engine::Makita => "Previously installed build with the Win+R menu and Makita presets.",
            Engine::Razda4a => "Previously installed build with RAZDA4A presets.",
            Engine::Fork(_) => "Built from a Git repository.",
        }
    }
}

/// The fork's start script, the default preset.
pub const MAIN_BAT: &str = "RAZDA4A XEN.bat";

/// One of the fork's start scripts.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// Its id, as `launcher.ini` keeps it: a profile (`safe`) or a file name.
    pub file: String,
    pub title: String,
    pub text: String,
    pub settings: Vec<(String, String)>,
    /// `run --console <model>`.
    pub console: Option<String>,
}

impl Preset {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.settings.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn on(&self, name: &str) -> bool {
        self.get(name).is_some_and(|v| v == "1")
    }

    pub fn is_safe(&self) -> bool {
        self.file.to_ascii_lowercase().contains("safe")
    }
}

/// Settings the launcher gives itself (folders, log) or replaces
/// (`KBM_PC`: Makita's input layer stands in for the fork's).
const OURS: &[&str] = &[
    "VICTORY_GAME_DIR",
    "VICTORY_CACHE_DIR",
    "VICTORY_DATA_DIR",
    "VICTORY_FIDELITYFX_DIR",
    "VICTORY_LOG",
    "VICTORY_KBM_PC",
];

/// What a start script leaves set: its `VICTORY_*` settings (in the order
/// it first set them) and the `--console` its `run` line names.
#[derive(Debug, Default, PartialEq)]
pub struct BatRun {
    pub settings: Vec<(String, String)>,
    pub console: Option<String>,
}

/// Runs a start script the way cmd.exe would, for the part it uses: `set`,
/// `%VAR%`, `if [/I] [not] "a"=="b"`, `if exist` / `errorlevel` (false: no
/// file of ours is there and nothing ran), `( ... ) else ( ... )` blocks.
/// `pinned` variables keep the given value whatever the script sets (the
/// choice its own PowerShell dialog would write). Everything else (echo,
/// call, powershell, start) is not run.
pub fn run_bat(text: &str, pinned: &[(&str, &str)]) -> BatRun {
    let mut vars: Vec<(String, String)> = pinned.iter().map(|(k, v)| (k.to_ascii_uppercase(), (*v).to_owned())).collect();
    let is_pinned = |name: &str| pinned.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let mut console = None;
    // (parent running, this branch's condition)
    let mut blocks: Vec<(bool, bool)> = Vec::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let running = blocks.last().is_none_or(|&(p, c)| p && c);
        if let Some(rest) = line.strip_prefix(')') {
            let rest = rest.trim();
            if rest.to_ascii_lowercase().starts_with("else") && rest.ends_with('(') {
                if let Some(top) = blocks.last_mut() {
                    top.1 = !top.1;
                }
            } else {
                blocks.pop();
            }
            continue;
        }
        let line = expand(line, &vars);
        let mut rest = line.trim();
        let mut cond = true;
        while starts_word(rest, "if") {
            let (c, after) = condition(rest[2..].trim_start());
            cond &= c;
            rest = after.trim();
        }
        if rest == "(" {
            blocks.push((running, cond));
            continue;
        }
        if !running || !cond {
            if rest.ends_with('(') {
                blocks.push((false, false));
            }
            continue;
        }
        if rest.ends_with('(') {
            // Another block opener (for ... do ( ): kept balanced, not run.
            blocks.push((false, false));
            continue;
        }
        if starts_word(rest, "set") {
            let body = rest[3..].trim();
            let body = body.strip_prefix('"').map_or(body, |b| b.strip_suffix('"').unwrap_or(b));
            if let Some((name, value)) = body.split_once('=') {
                let name = name.trim().to_ascii_uppercase();
                if name.is_empty() || name.starts_with('/') || is_pinned(&name) {
                    continue;
                }
                if value.is_empty() {
                    // `set "X="` clears it.
                    vars.retain(|(k, _)| *k != name);
                } else if let Some(v) = vars.iter_mut().find(|(k, _)| *k == name) {
                    v.1 = value.to_owned();
                } else {
                    vars.push((name, value.to_owned()));
                }
            }
        } else if console.is_none() && rest.to_ascii_lowercase().contains(".exe\" run") {
            let mut words = rest.split_whitespace();
            while let Some(w) = words.next() {
                if w == "--console" {
                    console = words.next().map(|m| m.trim_matches('"').to_owned());
                }
            }
        }
    }
    let settings = vars
        .into_iter()
        .filter(|(k, _)| k.starts_with("VICTORY_") && !OURS.contains(&k.as_str()))
        .collect();
    BatRun { settings, console }
}

fn starts_word(s: &str, word: &str) -> bool {
    s.len() > word.len()
        && s[..word.len()].eq_ignore_ascii_case(word)
        && s[word.len()..].starts_with(char::is_whitespace)
}

/// `%NAME%` as the variables have it (missing: empty, as in a script);
/// `%~1`, `%~dp0` and the like (arguments, the script's folder): empty.
fn expand(line: &str, vars: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(arg) = after.strip_prefix('~').or_else(|| after.starts_with(|c: char| c.is_ascii_digit()).then_some(after)) {
            let n = arg.find(|c: char| c.is_ascii_digit()).map_or(arg.len(), |i| i + 1);
            rest = &arg[n..];
        } else if let Some(r) = after.strip_prefix('%') {
            out.push('%');
            rest = r;
        } else if let Some(end) = after.find('%') {
            let name = after[..end].to_ascii_uppercase();
            if let Some((_, v)) = vars.iter().find(|(k, _)| *k == name) {
                out.push_str(v);
            }
            rest = &after[end + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// One `if` condition (after the word `if`) and what follows it.
fn condition(s: &str) -> (bool, &str) {
    let mut s = s;
    let mut fold = false;
    let mut not = false;
    loop {
        if starts_word(s, "/i") {
            fold = true;
            s = s[2..].trim_start();
        } else if starts_word(s, "not") {
            not = !not;
            s = s[3..].trim_start();
        } else {
            break;
        }
    }
    let result = |c: bool, rest| (c != not, rest);
    if starts_word(s, "exist") || starts_word(s, "errorlevel") || starts_word(s, "defined") {
        let s = s.split_once(char::is_whitespace).map_or("", |(_, r)| r).trim_start();
        let (_, rest) = token(s);
        return result(false, rest);
    }
    let (lhs, s) = token(s);
    let Some(s) = s.trim_start().strip_prefix("==") else { return result(false, s) };
    let (rhs, rest) = token(s.trim_start());
    let same = if fold { lhs.eq_ignore_ascii_case(&rhs) } else { lhs == rhs };
    result(same, rest)
}

/// A quoted or bare word, without its quotes.
fn token(s: &str) -> (String, &str) {
    if let Some(q) = s.strip_prefix('"') {
        match q.find('"') {
            Some(end) => (q[..end].to_owned(), &q[end + 1..]),
            None => (q.to_owned(), ""),
        }
    } else {
        let end = s.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(s.len());
        (s[..end].to_owned(), &s[end..])
    }
}

/// Names of the fork's launcher profiles (its launcher_ui.ps1).
fn profile_text(key: &str) -> (String, String) {
    let (t, x) = match key {
        "balanced" => ("Balanced (Default, Auto-VRAM)", "The fork's default: auto VRAM budgets for 8-24 GB cards, FSR upscaling, frame generation."),
        "low_commit" => ("Low-Commit NVMe (16 GB RAM)", "For 16 GB of RAM with a tight page file: file-backed physical pages on the NVMe drive."),
        "cbv_exp" => ("Max FPS Experimental (PORT_CBV)", "Balanced plus in-place constant buffer reads: less CPU time per frame on 6-core processors. Experimental."),
        "safe" => ("Safe Mode (8-12 GB VRAM)", "Strictest memory budgets, full descriptor scans, VSync on: for 8-12 GB cards or after crashes."),
        other => (other, ""),
    };
    (t.to_owned(), x.to_owned())
}

/// A flat preset file (presets/*.bat, older main scripts): its `REM
/// PRESET n: title` header and the lines under it.
pub fn parse_bat(file: &str, text: &str) -> Preset {
    let mut title = None;
    let mut about = Vec::new();
    let mut in_header = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        let Some(rem) = line.get(..3).filter(|p| p.eq_ignore_ascii_case("rem")).map(|_| line[3..].trim()) else { continue };
        if rem.starts_with("====") {
            if title.is_some() {
                in_header = false;
            }
            continue;
        }
        if let Some(rest) = rem.strip_prefix("PRESET").and_then(|r| r.split_once(':')) {
            title = Some(rest.1.trim().to_owned());
            in_header = true;
        } else if in_header && !rem.is_empty() {
            about.push(rem.to_owned());
        }
    }
    let run = run_bat(text, &[]);
    let main = file.eq_ignore_ascii_case(MAIN_BAT);
    Preset {
        file: file.to_owned(),
        title: if main { "Balanced (the fork's default)".into() } else { title.unwrap_or_else(|| file.trim_end_matches(".bat").replace('_', " ")) },
        text: if main { "RAZDA4A XEN.bat: FSR upscaling, frame generation, auto VRAM budgets for 8-24 GB cards.".into() } else { about.join(" ") },
        settings: run.settings,
        console: run.console,
    }
}

/// The profiles a main script offers through `XEN_PROFILE` (its default
/// first), in the order it names them.
fn profiles(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for line in text.lines() {
        let lower = line.trim().to_ascii_lowercase();
        let key = if let Some(v) = lower.strip_prefix("set \"xen_profile=").filter(|_| keys.is_empty()) {
            // The default, set once before anything can change it.
            v.trim_end_matches('"').to_owned()
        } else if let Some(at) = lower.find("\"%xen_profile%\"==\"") {
            lower[at + 18..].split('"').next().unwrap_or("").to_owned()
        } else {
            continue;
        };
        if !key.is_empty() && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// The engine's folder in the package.
pub fn dir(app: &Path) -> PathBuf {
    app.join("razda4a")
}

/// A fork commit a build is made from, as `razda4a/build.txt` gives it
/// (ship/build.sh).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commit {
    pub id: String,
    /// Unix seconds of the commit.
    pub time: u64,
    pub subject: String,
}

/// The RAZDA4A XEN repository (credited on the Donate page).
pub const RAZDA4A_URL: &str = "https://github.com/crossducking/RAZDA4A-XEN";

impl Commit {
    pub fn short(&self) -> &str {
        &self.id[..self.id.len().min(8)]
    }

    pub fn url(&self) -> String {
        format!("{RAZDA4A_URL}/commit/{}", self.id)
    }
}

/// What the installed RAZDA4A build is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Build {
    /// The fork's `dev` commit the exe is built on.
    pub fork: Option<Commit>,
    /// The fork's `main` commit its presets come from.
    pub presets: Option<Commit>,
    /// Built without the fork's diagnostics (no benchmark frames).
    pub no_diagnostics: bool,
}

pub fn parse_build(text: &str) -> Build {
    let mut b = Build::default();
    let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ').map(|v| v.trim().to_owned()));
    let commit = |prefix: &str| {
        let id = field(&format!("{prefix}-commit"))?;
        Some(Commit {
            time: field(&format!("{prefix}-time")).and_then(|t| t.parse().ok()).unwrap_or(0),
            subject: field(&format!("{prefix}-subject")).unwrap_or_default(),
            id,
        })
    };
    b.fork = commit("fork");
    b.presets = commit("presets");
    b.no_diagnostics = text.lines().any(|l| l.trim() == "diagnostics off");
    b
}

pub fn build(app: &Path) -> Build {
    parse_build(&fs::read_to_string(dir(app).join("build.txt")).unwrap_or_default())
}

/// "5 minutes ago", "3 hours ago", "2 days ago".
pub fn ago(time: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if time == 0 {
        return "date unknown".into();
    }
    let s = now.saturating_sub(time);
    let (n, unit) = match s {
        0..60 => return "just now".into(),
        60..3600 => (s / 60, "minute"),
        3600..86400 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// The fork's choices. A main script with profiles (`XEN_PROFILE`, since
/// wave 4) gives one preset per profile; else `RAZDA4A XEN.bat` and then
/// `presets/*.bat`.
pub fn presets(app: &Path) -> Vec<Preset> {
    presets_in(&dir(app))
}

pub fn presets_in(dir: &Path) -> Vec<Preset> {
    let main = fs::read(dir.join(MAIN_BAT)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let keys = profiles(&main);
    if !keys.is_empty() {
        return keys
            .into_iter()
            .filter_map(|key| {
                let run = run_bat(&main, &[("XEN_PROFILE", &key)]);
                let (title, text) = profile_text(&key);
                (!run.settings.is_empty()).then_some(Preset { file: key, title, text, settings: run.settings, console: run.console })
            })
            .collect();
    }
    let mut files: Vec<(String, PathBuf)> = vec![(MAIN_BAT.into(), dir.join(MAIN_BAT))];
    if let Ok(entries) = fs::read_dir(dir.join("presets")) {
        let mut more: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".bat"))
            .collect();
        more.sort();
        files.extend(more);
    }
    files
        .into_iter()
        .filter_map(|(name, path)| {
            let bytes = fs::read(&path).ok()?;
            let p = parse_bat(&name, &String::from_utf8_lossy(&bytes));
            (!p.settings.is_empty()).then_some(p)
        })
        .collect()
}

/// What the player chose on top of a preset (`None`: the preset's own).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    /// A preset's file; empty is automatic.
    pub preset: String,
    pub window_limit: WindowLimit,
    /// The game's output size. The preset is used when unset.
    pub output: Option<(u32, u32)>,
    /// `VICTORY_FSR_PC`: AMD FSR upscaling of the game's picture.
    pub fsr: Option<bool>,
    /// The runtime's explicit Series X 4K FSR profile.
    pub fsr_4k: Option<Fsr4k>,
    /// `VICTORY_FIDELITYFX_FRAMEGEN`: AMD frame generation.
    pub framegen: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fsr4k {
    Quality,
    Balanced,
    Performance,
}

impl Fsr4k {
    pub const ALL: [Self; 3] = [Self::Quality, Self::Balanced, Self::Performance];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.setting().eq_ignore_ascii_case(name.trim()))
    }

    pub fn setting(self) -> &'static str {
        match self {
            Self::Quality => "quality",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Quality => "4K Quality",
            Self::Balanced => "4K Balanced",
            Self::Performance => "4K Performance",
        }
    }
}

impl Choices {
    pub fn pc_fsr(&self, preset: &Preset) -> bool {
        self.fsr.unwrap_or(preset.on("VICTORY_FSR_PC"))
    }

    pub fn active_fsr_4k(&self, preset: &Preset) -> Option<Fsr4k> {
        self.fsr_4k.filter(|_| self.pc_fsr(preset))
    }
}

/// Auto uses Safe Mode for cards under 14 GiB and Balanced otherwise.
pub fn pick<'a>(presets: &'a [Preset], chosen: &str, vram: u64) -> Option<&'a Preset> {
    if let Some(p) = presets.iter().find(|p| !chosen.is_empty() && p.file == chosen) {
        return Some(p);
    }
    let small = vram > 0 && vram < 14 * crate::hw::GB;
    if small {
        if let Some(p) = presets.iter().find(|p| p.is_safe()) {
            return Some(p);
        }
    }
    presets.iter().find(|p| p.file == "balanced" || p.file == MAIN_BAT).or_else(|| presets.first())
}

/// Windows presets can use a temporary file to reduce pagefile commit.
/// Under Proton this puts the title's working set on the prefix filesystem.
pub fn apply_platform_settings(engine: Engine, os: crate::tune::Os, settings: &mut Vec<(String, String)>) {
    if engine == Engine::Razda4a && os == crate::tune::Os::Linux {
        crate::tune::apply(settings, vec![("VICTORY_FILE_PHYSICAL".into(), Some("0".into()))]);
    }
}

/// The `VICTORY_*` settings of a RAZDA4A start: the preset and the FSR and
/// frame generation switches over it, nothing of Makita's own tuning
/// (`settings-razda4a.ini` goes over these).
pub fn settings(p: &Preset, c: &Choices) -> Vec<(String, String)> {
    let mut s = p.settings.clone();
    c.window_limit.apply(&mut s);
    let mut set = |name: &str, value: Option<String>| {
        tune::apply(&mut s, vec![(name.to_owned(), value)]);
    };
    let flag = |on| Some(if on { "1" } else { "0" }.to_owned());
    if let Some(fsr) = c.fsr {
        set("VICTORY_FSR_PC", flag(fsr));
    }
    if let Some(fg) = c.framegen {
        set("VICTORY_FIDELITYFX_FRAMEGEN", flag(fg));
    }
    if c.fsr == Some(false) {
        set("VICTORY_UPSCALER", Some("6".into()));
        set("VICTORY_FSR_4K", None);
        set("VICTORY_FIDELITYFX_FRAMEGEN", flag(false));
    }
    if let Some(mode) = c.active_fsr_4k(p) {
        set("VICTORY_FSR_4K", Some(mode.setting().into()));
    }
    if let Some(size) = c.output {
        set("VICTORY_OUTPUT", Some(tune::size_text(size)));
    }
    s
}

/// The runtime requires Series X whenever the effective 4K profile is enabled.
pub fn razda_console(preset: Option<String>, settings: &mut Vec<(String, String)>) -> Option<String> {
    if settings.iter().any(|(name, value)| name == "VICTORY_FSR_4K" && Fsr4k::parse(value).is_some()) {
        // The 4K profile sets these inside the runtime and skips the ordinary resolution overrides.
        settings.retain(|(key, _)| !matches!(key.as_str(), "VICTORY_OUTPUT" | "VICTORY_UPSCALER" | "VICTORY_RENDER_SCALE" | "VICTORY_FFX_SCALE"));
        Some("series-x".into())
    } else {
        preset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAT: &str = "\u{feff}@echo off\r\nREM ====\r\nREM  PRESET 3: Native No-FG (Zero Input Latency)\r\n\
        REM  FSR 4.1.2 ML + Tearing,\r\nREM  with Frame Generation disabled.\r\nREM ====\r\n\
        set \"VICTORY_GAME_DIR=%GAME_DIR%\"\r\nset \"VICTORY_FSR_PC=1\"\r\nREM set \"VICTORY_PORT_CONSTANTS=1\"\r\n\
        set \"VICTORY_FIDELITYFX_FRAMEGEN=0\"\r\nset \"VICTORY_KBM_PC=1\"\r\nset \"VICTORY_PANEL_POS=top-right\"\r\n\
        start \"\" /WAIT /B /ABOVENORMAL \"%ROOT%\\RAZDA4A_XEN.exe\" run --console series-s \"%GAME_EXE%\" --execute\r\n";

    const WAVE4: &str = "@echo off\r\nset \"XEN_FRAMEGEN=1\"\r\nset \"XEN_PROFILE=balanced\"\r\n\
        if exist \"%ROOT%\\launcher_prefs.bat\" call \"%ROOT%\\launcher_prefs.bat\"\r\n\
        if /I not \"%~1\"==\"--no-gui\" (\r\n    if exist \"%ROOT%\\launcher_ui.ps1\" (\r\n        set \"XEN_PROFILE=gui\"\r\n    )\r\n)\r\n\
        for /f \"delims==\" %%V in ('set VICTORY_ 2^>nul') do set \"%%V=\"\r\n\
        set \"VICTORY_GAME_DIR=%GAME_DIR%\"\r\nset \"VICTORY_FIDELITYFX_FRAMEGEN=%XEN_FRAMEGEN%\"\r\nset \"VICTORY_VSYNC=0\"\r\n\
        if /I \"%XEN_PROFILE%\"==\"cbv_exp\" (\r\n    set \"VICTORY_PORT_CBV=1\"\r\n)\r\n\
        if /I \"%XEN_PROFILE%\"==\"safe\" (\r\n    set \"VICTORY_VSYNC=1\"\r\n) else (\r\n    set \"VICTORY_TEARING=1\"\r\n)\r\n\
        set \"FG_LABEL=ON\"\r\nif \"%XEN_FRAMEGEN%\"==\"0\" set \"FG_LABEL=OFF\"\r\n\
        start \"\" /WAIT /B \"%ROOT%\\RAZDA4A_XEN.exe\" run --console series-s \"%GAME_EXE%\" --execute\r\n";

    #[test]
    fn build_txt_is_read() {
        let b = parse_build("snapshot  x\ncontent   abc\nfork-commit 4e6f7ed2e27149dad97cabbe92c7c2d3289079f6\nfork-time 1795815337\n\
            fork-subject perf(gpu): wave 5\npresets-commit e0f19ff6baf836ce9776fa6f59823515b964d333\npresets-time 1795815000\n\
            presets-subject release: Wave 5\ndiagnostics off\n");
        let f = b.fork.unwrap();
        assert_eq!((f.short(), f.time, f.subject.as_str()), ("4e6f7ed2", 1795815337, "perf(gpu): wave 5"));
        assert!(f.url().ends_with("/commit/4e6f7ed2e27149dad97cabbe92c7c2d3289079f6"));
        assert_eq!(b.presets.unwrap().subject, "release: Wave 5");
        assert!(b.no_diagnostics);
        assert_eq!(parse_build("snapshot x\n"), Build::default());
        assert_eq!(ago(0), "date unknown");
    }

    #[test]
    fn a_wave4_script_runs_per_profile() {
        assert_eq!(profiles(WAVE4), ["balanced", "cbv_exp", "safe"]);
        let get = |r: &BatRun, n: &str| r.settings.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let balanced = run_bat(WAVE4, &[("XEN_PROFILE", "balanced")]);
        assert_eq!(get(&balanced, "VICTORY_FIDELITYFX_FRAMEGEN").as_deref(), Some("1"));
        assert_eq!(get(&balanced, "VICTORY_VSYNC").as_deref(), Some("0"));
        assert_eq!(get(&balanced, "VICTORY_TEARING").as_deref(), Some("1"));
        assert_eq!(get(&balanced, "VICTORY_PORT_CBV"), None);
        assert_eq!(get(&balanced, "VICTORY_GAME_DIR"), None);
        assert_eq!(balanced.console.as_deref(), Some("series-s"));
        let safe = run_bat(WAVE4, &[("XEN_PROFILE", "safe"), ("XEN_FRAMEGEN", "0")]);
        assert_eq!(get(&safe, "VICTORY_VSYNC").as_deref(), Some("1"));
        assert_eq!(get(&safe, "VICTORY_TEARING"), None);
        assert_eq!(get(&safe, "VICTORY_FIDELITYFX_FRAMEGEN").as_deref(), Some("0"));
        let cbv = run_bat(WAVE4, &[("XEN_PROFILE", "CBV_EXP")]);
        assert_eq!(get(&cbv, "VICTORY_PORT_CBV").as_deref(), Some("1"));
    }

    #[test]
    fn a_preset_is_read() {
        let p = parse_bat("3_Native_No_FG_Zero_Latency.bat", BAT);
        assert_eq!(p.title, "Native No-FG (Zero Input Latency)");
        assert_eq!(p.text, "FSR 4.1.2 ML + Tearing, with Frame Generation disabled.");
        assert_eq!(
            p.settings,
            [("VICTORY_FSR_PC", "1"), ("VICTORY_FIDELITYFX_FRAMEGEN", "0"), ("VICTORY_PANEL_POS", "top-right")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
        );
        assert_eq!(p.console.as_deref(), Some("series-s"));
        assert!(!p.is_safe());
    }

    #[test]
    fn only_the_preset_and_its_switches() {
        let p = parse_bat("x.bat", BAT);
        let get = |s: &[(String, String)], n: &str| s.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let same = settings(&p, &Choices::default());
        assert_eq!(same, p.settings);
        let c = Choices { fsr: Some(true), framegen: Some(true), ..Default::default() };
        let s = settings(&p, &c);
        assert_eq!(get(&s, "VICTORY_FSR_PC").as_deref(), Some("1"));
        assert_eq!(get(&s, "VICTORY_FIDELITYFX_FRAMEGEN").as_deref(), Some("1"));
        assert_eq!(s.len(), p.settings.len());
    }

    #[test]
    fn resolution_and_fsr_follow_the_effective_launch_mode() {
        let p = parse_bat("x.bat", BAT);
        let mut choices = Choices {
            window_limit: WindowLimit::Size((1600, 900)),
            output: Some((1280, 720)),
            fsr_4k: Some(Fsr4k::Performance),
            framegen: Some(true),
            ..Default::default()
        };
        let get = |s: &[(String, String)], name: &str| {
            s.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
        };
        let mut launch = settings(&p, &choices);
        assert_eq!(get(&launch, "VICTORY_WINDOW_MAX").as_deref(), Some("1600x900"));
        assert_eq!(get(&launch, "VICTORY_FSR_4K").as_deref(), Some("performance"));
        assert_eq!(razda_console(p.console.clone(), &mut launch).as_deref(), Some("series-x"));
        assert_eq!(get(&launch, "VICTORY_OUTPUT"), None);

        let mut launch = settings(&p, &choices);
        tune::apply(&mut launch, tune::user_settings("VICTORY_FSR_4K=0\n"));
        assert_eq!(razda_console(p.console.clone(), &mut launch).as_deref(), Some("series-s"));
        assert_eq!(get(&launch, "VICTORY_OUTPUT").as_deref(), Some("1280x720"));

        choices.fsr = Some(false);
        let mut launch = settings(&p, &choices);
        assert_eq!(razda_console(p.console.clone(), &mut launch).as_deref(), Some("series-s"));
        assert_eq!(get(&launch, "VICTORY_FSR_PC").as_deref(), Some("0"));
        assert_eq!(get(&launch, "VICTORY_FIDELITYFX_FRAMEGEN").as_deref(), Some("0"));
        assert_eq!(get(&launch, "VICTORY_UPSCALER").as_deref(), Some("6"));
        assert_eq!(get(&launch, "VICTORY_OUTPUT").as_deref(), Some("1280x720"));
    }

    #[test]
    fn auto_uses_vram_and_respects_explicit_presets() {
        let mk = |f: &str| Preset { file: f.into(), title: f.into(), text: String::new(), settings: vec![("VICTORY_A".into(), "1".into())], console: None };
        let all = [mk(MAIN_BAT), mk("2_Max.bat"), mk("4_Safe_Mode.bat")];
        let gb = crate::hw::GB;
        assert_eq!(pick(&all, "", 16 * gb).unwrap().file, MAIN_BAT);
        assert_eq!(pick(&all, "", 8 * gb).unwrap().file, "4_Safe_Mode.bat");
        assert_eq!(pick(&all, "2_Max.bat", 8 * gb).unwrap().file, "2_Max.bat");
        assert_eq!(pick(&all, "4_Safe_Mode.bat", 24 * gb).unwrap().file, "4_Safe_Mode.bat");
        assert_eq!(pick(&all, "", 24 * gb).unwrap().file, MAIN_BAT);
        assert_eq!(pick(&all, "gone.bat", 0).unwrap().file, MAIN_BAT);
    }

    /// The fork's scripts in the tree being shipped (`RAZDA4A_BATS=<dir>`,
    /// set by ship/build.sh): each is read, with the console model.
    #[test]
    fn shipped_bats_parse() {
        let Ok(dir) = std::env::var("RAZDA4A_BATS") else { return };
        let tmp = std::env::temp_dir().join(format!("razda4a-bats-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("razda4a")).unwrap();
        copy_dir(Path::new(&dir), &tmp.join("razda4a"));
        let all = presets(&tmp);
        let _ = fs::remove_dir_all(&tmp);
        assert!(all.len() >= 2, "{all:?}");
        for p in &all {
            assert_eq!(p.console.as_deref(), Some("series-s"), "{}", p.file);
            assert!(p.get("VICTORY_KBM_PC").is_none() && p.get("VICTORY_GAME_DIR").is_none());
            assert!(p.get("VICTORY_FSR_PC").is_some(), "{} sets no VICTORY_FSR_PC", p.file);
            assert!(p.settings.len() > 40, "{}: {} settings", p.file, p.settings.len());
            assert!(p.settings.iter().all(|(_, v)| !v.contains('%')), "{}: an unexpanded variable", p.file);
            assert!(matches!(p.get("VICTORY_FIDELITYFX_FRAMEGEN"), Some("0" | "1")), "{}", p.file);
        }
        let safe = all.iter().find(|p| p.is_safe()).expect("a safe preset");
        assert_eq!(safe.get("VICTORY_VSYNC"), Some("1"));
        let balanced = pick(&all, "", 24 * crate::hw::GB).unwrap();
        assert_eq!(balanced.get("VICTORY_SUBMIT_FRAMES"), Some("2"));
        assert_eq!(balanced.get("VICTORY_ALLOW_TEARING"), Some("1"));
        assert_eq!(pick(&all, "", 8 * crate::hw::GB), Some(safe));
        // Profile blocks apply only to their own profile.
        assert!(all[0].get("VICTORY_PORT_CBV").is_none(), "{} has PORT_CBV", all[0].file);
    }

    #[test]
    fn only_linux_razda_disables_file_backing_after_user_overrides() {
        use crate::tune::{self, Os};
        let preset = parse_bat("4_Safe_Mode.bat", "set \"VICTORY_FILE_PHYSICAL=auto\"\nset \"VICTORY_SUBMIT_FRAMES=1\"");
        let mut settings = settings(&preset, &Choices::default());
        tune::apply(&mut settings, tune::user_settings("victory_file_physical=1\n"));
        for (engine, os, file_physical) in [(Engine::Makita, Os::Linux, "1"), (Engine::Razda4a, Os::Windows, "1"), (Engine::Razda4a, Os::Linux, "0")] {
            let mut effective = settings.clone();
            apply_platform_settings(engine, os, &mut effective);
            assert_eq!(effective.into_iter().collect::<std::collections::BTreeMap<_, _>>(), [
                ("VICTORY_FILE_PHYSICAL".into(), file_physical.into()),
                ("VICTORY_SUBMIT_FRAMES".into(), "1".into()),
            ].into_iter().collect());
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        for e in fs::read_dir(from).unwrap().filter_map(Result::ok) {
            let dst = to.join(e.file_name());
            if e.path().is_dir() {
                fs::create_dir_all(&dst).unwrap();
                copy_dir(&e.path(), &dst);
            } else {
                fs::copy(e.path(), dst).unwrap();
            }
        }
    }
}

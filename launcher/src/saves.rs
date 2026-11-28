//! Game saves. Every Victory fork keeps them the same way under its data
//! folder (`VICTORY_DATA_DIR`):
//!
//! `<data>/<TITLE>/saves/<XUID>/<config>/<name>~<hash>/v<N>/{manifest,0,1,…}`
//!
//! so the launcher can list them, back them up, and bring in or send saves
//! between its own folder (shared by every engine it runs) and the data
//! folders of forks run on their own: a fork folder's `data/`, Victory's
//! default `%LOCALAPPDATA%\victory\data` (also inside Wine prefixes), or a
//! `victory.toml` `data_dir`. Containers are matched by exact name and the
//! newer one wins; whatever is replaced is backed up first.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

/// Readable part of a container's folder name (as the engine cuts it).
#[cfg(test)]
const READABLE: usize = 100;
/// Where imports are staged before one rename puts them in place; the
/// engine only looks inside the user folders next to it.
const STAGING: &str = ".makita-staging";
/// Automatic backups kept before each play.
const KEEP_AUTOMATIC: usize = 10;
/// Folders visited at most by one search, so a huge disk cannot hang it.
const SEARCH_BUDGET: usize = 40_000;

/// One save container, as the engine sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// The container's folder, relative to the data folder.
    pub rel: PathBuf,
    /// The container's exact name.
    pub name: String,
    /// What the game wrote in the save's header ("(Autosave) Prologue"), else the name.
    pub label: String,
    /// Unix seconds: the header's time if it has one, else the files'.
    pub time: u64,
    pub bytes: u64,
    /// The engine's old one-file-per-blob layout (no version folders).
    pub legacy: bool,
}

impl Save {
    pub fn kind(&self) -> &'static str {
        let n = self.name.to_ascii_lowercase();
        if n.starts_with("player") {
            "Player profile"
        } else if n.contains("settings") {
            "Game settings"
        } else {
            "Game save"
        }
    }

    /// Profiles and settings travel with saves but are not progress.
    pub fn is_progress(&self) -> bool {
        self.kind() == "Game save"
    }
}

/// A data folder with saves (or one chosen to receive them).
#[derive(Clone, Debug)]
pub struct Place {
    pub label: String,
    pub data: PathBuf,
    pub saves: Vec<Save>,
    /// Added by the user rather than found.
    pub custom: bool,
}

impl Place {
    pub fn newest(&self) -> u64 {
        self.saves.iter().map(|s| s.time).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub dir: PathBuf,
    pub reason: String,
    pub time: u64,
    pub saves: usize,
    pub automatic: bool,
    /// The data folder it was taken from.
    pub origin: PathBuf,
    fingerprint: String,
}

/// What a merge did.
#[derive(Debug, Default, PartialEq)]
pub struct Merge {
    pub added: usize,
    pub replaced: usize,
    /// The destination's copy was as new or newer.
    pub kept: usize,
}

impl Merge {
    pub fn text(&self) -> String {
        let n = |n: usize| if n == 1 { "1 save".to_owned() } else { format!("{n} saves") };
        let mut parts = Vec::new();
        if self.added > 0 {
            parts.push(format!("{} added", n(self.added)));
        }
        if self.replaced > 0 {
            parts.push(format!("{} replaced by newer copies", n(self.replaced)));
        }
        if self.kept > 0 {
            parts.push(format!("{} already up to date", n(self.kept)));
        }
        if parts.is_empty() { "Nothing to copy.".into() } else { parts.join(", ") + "." }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn mtime(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn is_title(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn dirs_in(path: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    out.sort();
    out
}

/// The engine's file name for `name`: letters, digits, `-`, `_` stay, other bytes `%XX`.
fn file_name(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(file: &str) -> Option<String> {
    if file.contains('.') {
        return None;
    }
    let mut out = Vec::new();
    let mut bytes = file.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The engine's folder name for container `name` (64-bit FNV-1a of the exact name).
#[cfg(test)]
fn container_folder(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut readable = file_name(name);
    readable.truncate(READABLE);
    format!("{readable}~{hash:016x}")
}

fn parse_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        out.push(String::from_utf8(tail.get(..len)?.to_vec()).ok()?);
        rest = &tail[len..];
    }
    (out.len() >= 2).then_some(out)
}

/// The game's save header: a time (unix seconds) at 16 and a UTF-16 title
/// at 36. Only used when both look sane; other games just show names.
fn header(bytes: &[u8]) -> (Option<String>, Option<u64>) {
    let time = bytes
        .get(16..24)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .filter(|&t| (1_577_836_800..4_102_444_800).contains(&t)); // 2020..2100
    let text = bytes.get(36..).map(|b| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&u| u != 0).take(128).collect();
        String::from_utf16_lossy(&units)
    });
    let text = text.filter(|t| !t.trim().is_empty() && t.chars().all(|c| !c.is_control() && c != '\u{fffd}'));
    (text.map(|t| t.trim().to_owned()), time)
}

fn describe(rel: PathBuf, name: String, files: &Path, header_file: Option<PathBuf>, legacy: bool) -> Save {
    let mut bytes = 0;
    let mut newest = 0;
    for entry in fs::read_dir(files).into_iter().flatten().flatten() {
        if let Ok(m) = entry.metadata()
            && m.is_file()
        {
            bytes += m.len();
            newest = newest.max(mtime(&entry.path()));
        }
    }
    let (text, time) = header_file.and_then(|f| fs::read(f).ok()).map_or((None, None), |b| header(&b));
    Save { rel, label: text.unwrap_or_else(|| name.clone()), name, time: time.unwrap_or(newest), bytes, legacy }
}

/// A container folder, if it holds a readable save.
fn container(data: &Path, dir: &Path) -> Option<Save> {
    let rel = dir.strip_prefix(data).ok()?.to_path_buf();
    let folder = dir.file_name()?.to_string_lossy().into_owned();
    if folder.ends_with(".gone") || folder.starts_with('.') {
        return None;
    }
    if folder.contains('~') {
        // The newest version with a readable manifest is the container.
        let mut versions: Vec<(u64, PathBuf)> = dirs_in(dir)
            .into_iter()
            .filter_map(|(f, p)| {
                let n = f.strip_prefix('v')?.parse::<u64>().ok()?;
                (n > 0 && format!("v{n}") == f).then_some((n, p))
            })
            .collect();
        versions.sort_by_key(|v| std::cmp::Reverse(v.0));
        versions.into_iter().find_map(|(_, version)| {
            let names = parse_manifest(&fs::read(version.join("manifest")).ok()?)?;
            let header = names.iter().skip(2).position(|b| b == "Save Game Header").map(|i| version.join(i.to_string()));
            Some(describe(rel.clone(), names[0].clone(), &version, header, false))
        })
    } else {
        let name = decode(&folder)?;
        let header = Some(dir.join(file_name("Save Game Header"))).filter(|p| p.is_file());
        Some(describe(rel, name, dir, header, true))
    }
}

/// Every save under a data folder, newest first.
pub fn scan(data: &Path) -> Vec<Save> {
    let mut out = Vec::new();
    for (title, title_dir) in dirs_in(data) {
        if !is_title(&title) {
            continue;
        }
        for (user, user_dir) in dirs_in(&title_dir.join("saves")) {
            if user.starts_with('.') {
                continue;
            }
            for (_, config_dir) in dirs_in(&user_dir) {
                out.extend(dirs_in(&config_dir).iter().filter_map(|(_, dir)| container(data, dir)));
            }
        }
    }
    // Progress first, then the profile and settings, newest first in each.
    out.sort_by(|a, b| b.is_progress().cmp(&a.is_progress()).then(b.time.cmp(&a.time)).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Whether `dir` is a data folder: it has `<TITLE>/saves`.
pub fn is_data(dir: &Path) -> bool {
    dirs_in(dir).iter().any(|(name, path)| is_title(name) && path.join("saves").is_dir())
}

/// The data folder a picked folder means: itself, its `data/`, the data
/// folder above a title or `saves` folder, or (for an empty fork folder)
/// the `data/` it will make next to its exe.
pub fn data_for(picked: &Path) -> PathBuf {
    if is_data(picked) {
        return picked.to_path_buf();
    }
    if is_data(&picked.join("data")) {
        return picked.join("data");
    }
    let name = picked.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name == "saves"
        && let Some(data) = picked.parent().and_then(Path::parent)
    {
        return data.to_path_buf();
    }
    if is_title(&name) && picked.join("saves").is_dir() {
        return picked.parent().unwrap_or(picked).to_path_buf();
    }
    let fork = fs::read_dir(picked).into_iter().flatten().flatten().any(|e| {
        let f = e.file_name().to_string_lossy().to_ascii_lowercase();
        f.ends_with(".exe") || f.ends_with(".bat") || f == "victory.toml" || f == "data"
    });
    if fork { picked.join("data") } else { picked.to_path_buf() }
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == STAGING {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &to.join(&name))?;
        } else if kind.is_file() {
            fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    (2..).map(|n| PathBuf::from(format!("{}-{n}", path.display()))).find(|p| !p.exists()).unwrap()
}

/// Puts `from` at `to`: staged in the title's saves folder, then swapped in.
fn replace_dir(from: &Path, to: &Path, staging: &Path) -> io::Result<()> {
    fs::create_dir_all(staging)?;
    let staged = unique(staging.join(to.file_name().unwrap_or_default()));
    let result = copy_dir(from, &staged).and_then(|()| {
        if to.exists() {
            fs::remove_dir_all(to)?;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&staged, to)
    });
    let _ = fs::remove_dir_all(&staged);
    let _ = fs::remove_dir(staging);
    result
}

/// Copies saves from one data folder to another; the newer copy of each
/// container wins. Nothing is deleted from either side except containers
/// replaced by newer ones.
pub fn merge(from: &Path, to: &Path) -> io::Result<Merge> {
    let mut done = Merge::default();
    let existing = scan(to);
    for save in scan(from) {
        let theirs = existing.iter().find(|s| s.name == save.name && s.rel.parent() == save.rel.parent());
        if let Some(theirs) = theirs {
            if theirs.time >= save.time {
                done.kept += 1;
                continue;
            }
            // A container in the other layout would shadow or be dropped for this one.
            let other = to.join(&theirs.rel);
            if theirs.rel != save.rel && other.exists() {
                fs::remove_dir_all(&other)?;
            }
            done.replaced += 1;
        } else {
            done.added += 1;
        }
        let title = save.rel.components().next().map(|c| c.as_os_str().to_owned()).unwrap_or_default();
        let staging = to.join(&title).join("saves").join(STAGING);
        replace_dir(&from.join(&save.rel), &to.join(&save.rel), &staging)?;
    }
    Ok(done)
}

/// What a backup holds of a title: its saves and persistent storage
/// (not temporary files or crash dumps).
const KEPT: [&str; 2] = ["saves", "storage"];

/// Size and time of every kept file, to skip backups identical to the last.
fn fingerprint(data: &Path) -> String {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for (name, path) in dirs_in(dir) {
            if name != STAGING {
                walk(&path, base, out);
            }
        }
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if let Ok(m) = entry.metadata()
                && m.is_file()
            {
                let rel = entry.path().strip_prefix(base).map(|p| p.display().to_string()).unwrap_or_default();
                out.push(format!("{rel}:{}:{}", m.len(), mtime(&entry.path())));
            }
        }
    }
    let mut files = Vec::new();
    for (title, dir) in dirs_in(data) {
        if is_title(&title) {
            for kept in KEPT {
                walk(&dir.join(kept), data, &mut files);
            }
        }
    }
    files.sort();
    let hash = files.join("\n").bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{:016x}-{}", hash, files.len())
}

/// `2026-11-28_15-04-05` (UTC) for folder names.
fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub fn backups(root: &Path) -> Vec<Backup> {
    let mut out: Vec<Backup> = dirs_in(root)
        .into_iter()
        .filter_map(|(_, dir)| {
            let text = fs::read_to_string(dir.join("backup.txt")).ok()?;
            let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).map(str::trim).map(str::to_owned));
            Some(Backup {
                reason: field("reason=").unwrap_or_default(),
                time: field("time=").and_then(|t| t.parse().ok()).unwrap_or_else(|| mtime(&dir)),
                automatic: field("automatic=").as_deref() == Some("1"),
                fingerprint: field("fingerprint=").unwrap_or_default(),
                origin: field("data=").map(PathBuf::from).unwrap_or_default(),
                saves: scan(&dir).len(),
                dir,
            })
        })
        .collect();
    out.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.dir.cmp(&a.dir)));
    out
}

/// Copies the saves (and storage) of `data` into a new backup. `None` when
/// there is nothing to keep, or an automatic backup would repeat the last.
pub fn back_up(data: &Path, root: &Path, reason: &str, automatic: bool) -> io::Result<Option<Backup>> {
    if scan(data).is_empty() {
        return Ok(None);
    }
    let print = fingerprint(data);
    let all = backups(root);
    if automatic && all.iter().find(|b| b.origin == data).is_some_and(|b| b.fingerprint == print) {
        return Ok(None);
    }
    let time = now();
    let dir = unique(root.join(stamp(time)));
    let result = (|| {
        for (title, title_dir) in dirs_in(data) {
            if !is_title(&title) {
                continue;
            }
            for kept in KEPT {
                if title_dir.join(kept).is_dir() {
                    copy_dir(&title_dir.join(kept), &dir.join(&title).join(kept))?;
                }
            }
        }
        let reason = reason.replace('\n', " ");
        fs::write(dir.join("backup.txt"), format!("reason={reason}\ntime={time}\nautomatic={}\nfingerprint={print}\ndata={}\n", u8::from(automatic), data.display()))
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&dir);
        return Err(e);
    }
    if automatic {
        for old in backups(root).into_iter().filter(|b| b.automatic).skip(KEEP_AUTOMATIC) {
            let _ = fs::remove_dir_all(old.dir);
        }
    }
    Ok(backups(root).into_iter().find(|b| b.dir == dir))
}

/// Puts a backup's saves and storage back in place of the current ones.
pub fn restore(backup: &Backup, data: &Path) -> io::Result<()> {
    for (title, title_dir) in dirs_in(&backup.dir) {
        if !is_title(&title) {
            continue;
        }
        let staging = data.join(&title).join(STAGING);
        for kept in KEPT {
            let from = title_dir.join(kept);
            let to = data.join(&title).join(kept);
            if from.is_dir() {
                replace_dir(&from, &to, &staging)?;
            } else if to.exists() {
                fs::remove_dir_all(&to)?;
            }
        }
    }
    Ok(())
}

pub fn delete(save: &Save, data: &Path) -> io::Result<()> {
    fs::remove_dir_all(data.join(&save.rel))
}

/// `Z:\home\…` as Linux sees it; other Windows drives have no Linux path.
fn from_wine(path: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        return Some(PathBuf::from(path));
    }
    if let Some(rest) = path.strip_prefix("Z:").or_else(|| path.strip_prefix("z:")) {
        return Some(PathBuf::from(rest.replace('\\', "/")));
    }
    // Other drive letters have no Linux path; relative paths stay relative.
    let drive = path.as_bytes().get(1) == Some(&b':');
    (!drive).then(|| PathBuf::from(path.replace('\\', "/")))
}

/// `[paths] data_dir = '…'` from a `victory.toml`.
fn toml_data_dir(file: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(file).ok()?;
    let line = text.lines().map(str::trim).find(|l| l.starts_with("data_dir"))?;
    let value = line.split_once('=')?.1.trim().trim_matches(|c| c == '\'' || c == '"');
    let path = from_wine(value)?;
    Some(if path.is_absolute() { path } else { file.parent()?.join(path) })
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Victory's default data folder, inside every Wine prefix's users.
fn wine_defaults(prefix: &Path, out: &mut Vec<(String, PathBuf)>) {
    for (user, dir) in dirs_in(&prefix.join("drive_c/users")) {
        let data = dir.join("AppData/Local/victory/data");
        if data.is_dir() {
            out.push((format!("Victory default folder (Wine, {user})"), data));
        }
    }
}

/// Folders a search looks through for forks' `data/` folders and their
/// `victory.toml`. Caches, build output and game dumps are skipped.
fn search_roots() -> Vec<(PathBuf, usize)> {
    let mut roots = Vec::new();
    if let Some(home) = home() {
        for sub in ["Downloads", "Desktop", "Documents", "Games", "games", "Programs"] {
            roots.push((home.join(sub), 5));
        }
        roots.push((home.clone(), 2));
        if cfg!(not(windows)) {
            roots.push((home.join(".local/share"), 2));
        }
    }
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push((PathBuf::from(local), 2));
        }
        for drive in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", drive as char));
            if root.is_dir() {
                roots.push((root, 3));
            }
        }
    }
    roots
}

fn skipped(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.')
        || n.starts_with('$')
        || matches!(
            n.as_str(),
            "target" | "node_modules" | "cache" | "content" | "windows" | "program files" | "program files (x86)" | "programdata"
                | "appdata" | "pfx" | "drive_c" | "steamapps" | "proc" | "sys" | "dev" | "snap" | "flatpak"
        )
}

/// Data folders with saves on this PC, other than the launcher's own.
pub fn find(own: &Path, state: &Path, prefix: &Path, custom: &[PathBuf]) -> Vec<Place> {
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            found.push(("Victory default folder".into(), PathBuf::from(local).join("victory").join("data")));
        }
    } else {
        let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".cache")));
        if let Some(cache) = cache {
            found.push(("Victory default folder".into(), cache.join("victory/data")));
        }
        let mut prefixes = vec![prefix.to_path_buf()];
        prefixes.extend(std::env::var_os("WINEPREFIX").map(PathBuf::from));
        prefixes.extend(home().map(|h| h.join(".wine")));
        for p in prefixes {
            wine_defaults(&p, &mut found);
        }
    }
    let mut budget = SEARCH_BUDGET;
    for (root, depth) in search_roots() {
        let mut stack = vec![(root, 0)];
        while let Some((dir, level)) = stack.pop() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let entries = dirs_in(&dir);
            if entries.iter().any(|(n, p)| is_title(n) && p.join("saves").is_dir()) {
                let label = data_label(&dir);
                found.push((label, dir));
                continue;
            }
            if dir.join("victory.toml").is_file()
                && let Some(data) = toml_data_dir(&dir.join("victory.toml"))
            {
                found.push((format!("victory.toml in {}", short(&dir)), data));
            }
            if level < depth {
                stack.extend(entries.into_iter().filter(|(n, _)| !skipped(n)).map(|(_, p)| (p, level + 1)));
            }
        }
    }
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (own, state) = (canon(own), canon(state));
    let mut places: Vec<Place> = Vec::new();
    for (label, data, custom) in found.into_iter().map(|(l, d)| (l, d, false)).chain(custom.iter().map(|d| (data_label(d), d.clone(), true))) {
        let key = canon(&data);
        // The launcher's own folders (its data, backups, benchmark runs) are not other forks.
        if key == own || (key.starts_with(&state) && !custom) || places.iter().any(|p| canon(&p.data) == key) {
            continue;
        }
        let saves = scan(&data);
        if saves.is_empty() && !custom {
            continue;
        }
        places.push(Place { label, data, saves, custom });
    }
    places.sort_by(|a, b| b.custom.cmp(&a.custom).then(b.newest().cmp(&a.newest())));
    places
}

fn short(dir: &Path) -> String {
    let home = home();
    match home.as_deref().and_then(|h| dir.strip_prefix(h).ok()) {
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => dir.display().to_string(),
    }
}

/// "RAZDA4A_XEN" for `…/RAZDA4A_XEN/data`, else the folder itself.
fn data_label(data: &Path) -> String {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match data.parent() {
        Some(parent) if name(data).eq_ignore_ascii_case("data") && !name(parent).is_empty() => name(parent),
        _ => short(data),
    }
}

/// The page's state: the launcher's saves, its backups and other places.
#[derive(Default)]
pub struct Manager {
    pub saves: Vec<Save>,
    pub backups: Vec<Backup>,
    /// `None` until searched.
    pub places: Option<Vec<Place>>,
    search: Option<Receiver<Vec<Place>>>,
    pub picker: Option<Receiver<Option<PathBuf>>>,
    pub loaded: bool,
}

impl Manager {
    pub fn root(state: &Path) -> PathBuf {
        state.join("save-backups")
    }

    fn custom_file(state: &Path) -> PathBuf {
        state.join("save-folders.txt")
    }

    pub fn custom(state: &Path) -> Vec<PathBuf> {
        fs::read_to_string(Self::custom_file(state)).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect()
    }

    pub fn add_custom(state: &Path, data: &Path) {
        let mut all = Self::custom(state);
        if !all.iter().any(|d| d == data) {
            all.push(data.to_path_buf());
        }
        let text: String = all.iter().map(|d| format!("{}\n", d.display())).collect();
        let _ = fs::write(Self::custom_file(state), text);
    }

    pub fn remove_custom(state: &Path, data: &Path) {
        let text: String = Self::custom(state).iter().filter(|d| *d != data).map(|d| format!("{}\n", d.display())).collect();
        let _ = fs::write(Self::custom_file(state), text);
    }

    pub fn refresh(&mut self, data: &Path, state: &Path) {
        self.saves = scan(data);
        self.backups = backups(&Self::root(state));
        if let Some(places) = &mut self.places {
            for place in places.iter_mut() {
                place.saves = scan(&place.data);
            }
        }
        self.loaded = true;
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub fn search(&mut self, own: &Path, state: &Path, prefix: &Path) {
        let (tx, rx) = mpsc::channel();
        let (own, state, prefix) = (own.to_path_buf(), state.to_path_buf(), prefix.to_path_buf());
        let custom = Self::custom(&state);
        std::thread::spawn(move || {
            let _ = tx.send(find(&own, &state, &prefix, &custom));
        });
        self.search = Some(rx);
    }

    /// True when a search or folder pick finished this frame.
    pub fn poll(&mut self) -> Option<PathBuf> {
        if let Some(rx) = &self.search
            && let Ok(places) = rx.try_recv()
        {
            self.places = Some(places);
            self.search = None;
        }
        if let Some(rx) = &self.picker
            && let Ok(picked) = rx.try_recv()
        {
            self.picker = None;
            return picked;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("makita-saves-{name}-{}-{}", std::process::id(), now()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn manifest(name: &str, blobs: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for s in [name, name].into_iter().chain(blobs.iter().copied()) {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        out
    }

    fn head(time: u64, text: &str) -> Vec<u8> {
        let mut b = vec![0u8; 296];
        b[..4].copy_from_slice(&6u32.to_le_bytes());
        b[16..24].copy_from_slice(&time.to_le_bytes());
        for (i, u) in text.encode_utf16().enumerate() {
            b[36 + i * 2..38 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }

    fn write_save(data: &Path, name: &str, version: u64, time: u64, text: &str) -> PathBuf {
        let dir = data.join("7952987A/saves/0009000000000001/00000000-0000-0000-0000-00007952987a").join(container_folder(name)).join(format!("v{version}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest"), manifest(name, &["Save Game Data", "Save Game Header"])).unwrap();
        fs::write(dir.join("0"), format!("data of {name} v{version}")).unwrap();
        fs::write(dir.join("1"), head(time, text)).unwrap();
        dir
    }

    #[test]
    fn folder_names_match_the_engine() {
        assert_eq!(container_folder("Player"), "Player~333dc56ddffd8ea0");
        assert_eq!(container_folder("SARC0015"), "SARC0015~f3ad35e1a05a7da0");
        assert_eq!(container_folder("SettingsProfileSettings"), "SettingsProfileSettings~0b4e25fca06268d0");
    }

    #[test]
    fn scans_labels_and_times_from_headers() {
        let data = temp("scan");
        write_save(&data, "SARC0015", 1, 1_795_652_573, "(Autosave) Prologue");
        write_save(&data, "Player", 33, 1_795_825_514, "Player");
        let saves = scan(&data);
        assert_eq!(saves.len(), 2);
        assert_eq!(saves[0].label, "(Autosave) Prologue", "progress before the newer profile");
        assert_eq!(saves[0].time, 1_795_652_573);
        assert_eq!(saves[1].name, "Player");
        assert!(saves[0].is_progress() && !saves[1].is_progress());
        assert!(is_data(&data));
        assert_eq!(data_for(&data.join("7952987A/saves")), data);
        let _ = fs::remove_dir_all(data);
    }

    #[test]
    fn merge_keeps_the_newer_copy() {
        let (a, b) = (temp("merge-a"), temp("merge-b"));
        write_save(&a, "SARC0015", 4, 2_000_000_000, "newer");
        write_save(&a, "Player", 2, 1_700_000_000, "old player");
        write_save(&b, "SARC0015", 9, 1_900_000_000, "older");
        write_save(&b, "Player", 40, 1_800_000_000, "new player");
        let done = merge(&a, &b).unwrap();
        assert_eq!(done, Merge { added: 0, replaced: 1, kept: 1 });
        let saves = scan(&b);
        let sarc = saves.iter().find(|s| s.name == "SARC0015").unwrap();
        assert_eq!(sarc.label, "newer");
        // The replaced container has only the imported version, so v9 cannot shadow it.
        assert!(!b.join(&sarc.rel).join("v9").exists());
        assert_eq!(saves.iter().find(|s| s.name == "Player").unwrap().label, "new player");
        let fresh = temp("merge-c");
        assert_eq!(merge(&a, &fresh).unwrap().added, 2);
        for d in [a, b, fresh] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn backups_restore_and_skip_repeats() {
        let (data, state) = (temp("bk-data"), temp("bk-state"));
        let root = Manager::root(&state);
        write_save(&data, "SARC0015", 1, 1_900_000_000, "first");
        let first = back_up(&data, &root, "test", true).unwrap().unwrap();
        assert!(back_up(&data, &root, "again", true).unwrap().is_none(), "identical automatic backup skipped");
        assert_eq!(first.saves, 1);
        write_save(&data, "SARC0015", 2, 1_950_000_000, "second");
        write_save(&data, "SARC0016", 1, 1_950_000_000, "extra");
        restore(&first, &data).unwrap();
        let saves = scan(&data);
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].label, "first");
        let _ = fs::remove_dir_all(data);
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn reads_toml_and_stamps() {
        let dir = temp("toml");
        fs::write(dir.join("victory.toml"), "[paths]\ndata_dir = 'saves-here'\n").unwrap();
        assert_eq!(toml_data_dir(&dir.join("victory.toml")).unwrap(), dir.join("saves-here"));
        assert_eq!(stamp(1_795_825_514), "2026-11-28_00-25-14");
        let _ = fs::remove_dir_all(dir);
    }
}

//! Explicit, local source builds. A failed rebuild leaves the installed engine usable.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::engine::{self, Engine};

const TARGET: &str = "x86_64-pc-windows-msvc";

#[path = "tools.rs"]
mod tools;
pub const RUNTIME_DLLS: [&str; 3] = [
    "amd_fidelityfx_loader_dx12.dll",
    "amd_fidelityfx_framegeneration_dx12.dll",
    "amd_fidelityfx_upscaler_dx12.dll",
];

/// The fork a fresh install builds on its first start: RAZDA4A XEN's
/// source branch (its `main` branch only carries release binaries).
pub const DEFAULT_URL: &str = "https://github.com/crossducking/RAZDA4A-XEN.git";
pub const DEFAULT_BRANCH: &str = "dev";
pub const DEFAULT_NAME: &str = "RAZDA4A XEN";

pub fn default_source() -> Source {
    Source::parse(DEFAULT_URL, DEFAULT_BRANCH).expect("the default fork URL is valid")
}

#[derive(Clone, Debug)]
pub struct Source {
    pub url: String,
    pub branch: String,
}

impl Source {
    pub fn parse(url: &str, branch: &str) -> Result<Self, String> {
        let url = url::Url::parse(url.trim()).map_err(|_| "Enter an HTTPS Git repository URL.")?;
        if url.scheme() != "https"
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Enter an HTTPS clone URL without credentials, a query, or a fragment.".into());
        }
        let path = url.path().trim_end_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let relative = path.trim_start_matches('/');
        let valid_path = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c));
        if relative.split('/').count() < 2
            || !relative.split('/').all(valid_path)
            || (url.host_str() == Some("github.com") && relative.split('/').count() != 2)
            || relative.split('/').any(|part| part == "-")
        {
            return Err("Use the repository clone URL, for example https://github.com/owner/project.git.".into());
        }
        let branch = branch.trim();
        if branch.starts_with('-') || branch.starts_with("refs/") || branch.chars().any(char::is_whitespace) {
            return Err("Enter a branch name such as main or feature/update.".into());
        }
        let url = format!("{}/{relative}.git", &url[..url::Position::BeforePath]);
        Ok(Self {
            url,
            branch: branch.into(),
        })
    }

    pub fn name(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or(&self.url).trim_end_matches(".git")
    }

    pub(crate) fn id(&self) -> Engine {
        let mut hash = Sha256::new();
        hash.update(self.url.as_bytes());
        hash.update([0]);
        hash.update(self.branch.as_bytes());
        let hash = hash.finalize();
        Engine::Fork(u64::from_be_bytes(hash[..8].try_into().unwrap()))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    pub window: crate::tune::WindowLimit,
    pub output: Option<(u32, u32)>,
    pub preset: String,
}

#[derive(Clone, Debug, Default)]
pub struct Features {
    pub controls: bool,
    pub window: bool,
    pub output: bool,
    pub shaders: bool,
    pub pipelines: bool,
    pub fidelityfx: bool,
}

impl Features {
    fn scan(source: &Path) -> Self {
        let cli = fs::read_to_string(source.join("apps/victory/src/main.rs")).unwrap_or_default();
        let tracked = git()
            .args([
                "grep",
                "-I",
                "-o",
                "-h",
                "-E",
                r"input\.ini|VICTORY_WINDOW_MAX|VICTORY_OUTPUT|VICTORY_FIDELITYFX_DIR",
                "--",
                ":(glob)crates/**/src/**/*.rs",
                ":(glob)apps/**/src/**/*.rs",
            ])
            .current_dir(source)
            .output()
            .ok();
        let markers = tracked
            .as_ref()
            .map(|o| String::from_utf8_lossy(&o.stdout))
            .unwrap_or_default();
        let has = |key: &str| markers.lines().any(|line| line == key);
        let command = |name: &str| {
            cli.split_once(&format!("    {name} {{"))
                .and_then(|(_, body)| body.split_once("\n    },"))
                .map_or("", |(body, _)| body)
        };
        Self {
            controls: has("input.ini"),
            window: has("VICTORY_WINDOW_MAX"),
            output: has("VICTORY_OUTPUT"),
            shaders: command("Shaders").contains("jobs:"),
            pipelines: command("Warm").contains("jobs:") && command("Warm").contains("used:"),
            fidelityfx: has("VICTORY_FIDELITYFX_DIR"),
        }
    }

    fn keys(&self) -> String {
        [
            ("controls", self.controls),
            ("window", self.window),
            ("output", self.output),
            ("shaders", self.shaders),
            ("pipelines", self.pipelines),
            ("fidelityfx", self.fidelityfx),
        ]
        .into_iter()
        .filter_map(|(key, on)| on.then_some(key))
        .collect::<Vec<_>>()
        .join(" ")
    }

    fn parse(keys: &str) -> Self {
        let has = |key| keys.split_ascii_whitespace().any(|value| value == key);
        Self {
            controls: has("controls"),
            window: has("window"),
            output: has("output"),
            shaders: has("shaders"),
            pipelines: has("pipelines"),
            fidelityfx: has("fidelityfx"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub engine: Engine,
    pub source: Source,
    pub commit: String,
    pub commit_time: Option<u64>,
    pub commit_subject: Option<String>,
    pub features: Features,
}

impl Installed {
    pub fn read(state: &Path, id: Engine) -> Option<Self> {
        let dir = install_dir(state, id);
        if !dir.join("victory.exe").is_file() {
            return None;
        }
        let text = fs::read_to_string(dir.join("build.txt")).ok()?;
        let field = |key| {
            text.lines().find_map(|line| {
                let (name, value) = line.split_once(' ')?;
                (name == key).then_some(value)
            })
        };
        let source = Source::parse(field("repository")?, field("branch")?).ok()?;
        if source.id() != id {
            return None;
        }
        let commit = field("commit")?.to_owned();
        let commit_details = fs::read_to_string(dir.join("commit.txt")).unwrap_or_default();
        let mut details = commit_details.lines();
        Some(Self {
            engine: id,
            source,
            commit,
            commit_time: details.next().and_then(|time| time.parse().ok()).filter(|&time| time != 0),
            commit_subject: details.next().filter(|subject| !subject.is_empty()).map(str::to_owned),
            features: Features::parse(field("features").unwrap_or("")),
        })
    }
}

pub fn install_dir(state: &Path, id: Engine) -> PathBuf {
    let root = state.join("forks").join(id.id());
    let current = root.join("current");
    if current.is_dir() { current } else { root.join("previous") }
}

pub fn list(state: &Path) -> Vec<Installed> {
    let Ok(entries) = fs::read_dir(state.join("forks")) else {
        return Vec::new();
    };
    let mut builds: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let id = Engine::parse(e.file_name().to_str()?)?;
            matches!(id, Engine::Fork(_)).then(|| Installed::read(state, id)).flatten()
        })
        .collect();
    builds.sort_by(|a, b| (&a.source.url, &a.source.branch).cmp(&(&b.source.url, &b.source.branch)));
    builds
}

pub enum Message {
    Phase(&'static str),
    Done(Result<Engine, String>),
}

pub struct Job {
    pub rx: Receiver<Message>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start(source: Source, dirs: crate::game::Dirs) -> Job {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    std::thread::spawn(move || {
        let result = (|| {
            let lock = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&dirs.lock)
                .map_err(|e| e.to_string())?;
            lock.try_lock()
                .map_err(|_| "Close other launcher work or the game before building a fork.")?;
            let root = dirs.state.join("forks");
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            let temp = root.join(".building");
            remove_dir(&temp).map_err(|e| e.to_string())?;
            fs::create_dir(&temp).map_err(|e| e.to_string())?;
            let result = (|| {
                let log = File::create(log_path(&dirs)).map_err(|e| e.to_string())?;
                Build {
                    log,
                    cancel: worker_cancel,
                    tx: &tx,
                }
                .run(source, &root, &temp)
            })();
            let _ = remove_dir(&temp);
            result
        })();
        let _ = tx.send(Message::Done(result));
    });
    Job { rx, cancel }
}

pub fn log_path(dirs: &crate::game::Dirs) -> PathBuf {
    dirs.logs.join("fork-build.log")
}

struct Build<'a> {
    log: File,
    cancel: Arc<AtomicBool>,
    tx: &'a Sender<Message>,
}

impl Build<'_> {
    fn phase(&mut self, text: &'static str) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("Build cancelled.".into());
        }
        let _ = self.tx.send(Message::Phase(text));
        writeln!(self.log, "\n{text}").map_err(|e| e.to_string())
    }

    fn command(&self, cmd: &mut Command, tool: &str) -> Result<(), String> {
        let output = || self.log.try_clone().map(Stdio::from).map_err(|e| e.to_string());
        cmd.stdin(Stdio::null()).stdout(output()?).stderr(output()?);
        crate::sys::no_window(cmd);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("Could not start {tool}. {e}"))?;
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("{tool} failed ({status}). See the build log."))
                };
            }
            if self.cancel.load(Ordering::Relaxed) {
                #[cfg(unix)]
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .status();
                #[cfg(windows)]
                crate::sys::kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err("Build cancelled.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn apply_patch(&mut self, tree: &Path, patch: &Path, text: &str, label: &str) -> Result<bool, String> {
        fs::write(patch, text).map_err(|e| e.to_string())?;
        let mut check = git();
        check.current_dir(tree).args(["apply", "--check"]).arg(patch);
        crate::sys::no_window(&mut check);
        let check = check.output().map_err(|e| format!("Checking {label}: {e}"))?;
        if !check.status.success() {
            writeln!(self.log, "Skipped {label}\n{}", String::from_utf8_lossy(&check.stderr)).map_err(|e| e.to_string())?;
            return Ok(false);
        }
        self.command(git().current_dir(tree).arg("apply").arg(patch), label)?;
        writeln!(self.log, "Applied {label}").map_err(|e| e.to_string())?;
        Ok(true)
    }

    fn run(&mut self, mut source: Source, root: &Path, work: &Path) -> Result<Engine, String> {
        let tree = work.join("victory");
        let target_dir = work.join("target");
        let artifact = target_dir.join(TARGET).join("release");
        let staged = work.join("install");
        tools::ensure(self)?;
        if !source.branch.is_empty() {
            let valid = git()
                .args(["check-ref-format", "--branch", &source.branch])
                .output()
                .map_err(|e| format!("Could not start Git. {e}"))?;
            if !valid.status.success() || source.branch.contains("@{") {
                return Err("Enter a valid Git branch name.".into());
            }
        }

        self.phase("Cloning repository")?;
        let mut clone = git();
        clone.args(["clone", "--progress", "--single-branch", "--recurse-submodules"]);
        if !source.branch.is_empty() {
            clone.arg(format!("--branch={}", source.branch));
        }
        clone.arg("--").arg(&source.url).arg(&tree);
        self.command(&mut clone, "Git clone")?;
        source.branch = git_value(&tree, &["symbolic-ref", "--short", "HEAD"])
            .map_err(|_| "The repository did not check out a branch. Enter a branch name instead of a tag.")?;
        let revision = git_value(&tree, &["show", "-s", "--format=%H%n%ct%n%s", "HEAD", "--"])?;
        let (commit, commit_details) = revision.split_once('\n').ok_or("Could not read the checked-out commit.")?;
        let id = source.id();
        writeln!(self.log, "{}\n{} · {}", source.url, source.branch, commit).map_err(|e| e.to_string())?;
        if let Some(subject) = commit_details.lines().nth(1) {
            writeln!(self.log, "{subject}").map_err(|e| e.to_string())?;
        }
        if !tree.join("Cargo.toml").is_file() {
            return Err("This repository has no Cargo.toml at its root. Choose a branch containing Victory's source.".into());
        }
        let mut features = Features::scan(&tree);
        let quick = tree.join("crates/victory-gpu/src/quick.rs");
        let overlay_patch = if tree.join("crates/victory-hle/src/modules/gameinput/layout.rs").is_file() {
            concat!(include_str!("victory-settings-overlay.patch"), include_str!("razda-controls-native.patch"))
        } else {
            concat!(include_str!("victory-settings-overlay.patch"), include_str!("razda-controls.patch"))
        };
        let added_overlay = !quick.is_file()
            && self.apply_patch(
                &tree, &work.join("makita-controls.patch"), overlay_patch, "Makita controls and settings overlay",
            )?;
        if added_overlay {
            features.controls = true;
        } else if quick.is_file() && !contains(&quick, crate::quick::SHORTCUT_ENV) {
            self.apply_patch(&tree, &work.join("quick-shortcut.patch"), include_str!("quick-shortcut.patch"), "in-game shortcut preference")?;
        }
        // Newer branches moved the builder switch into `bvh_builder_enabled`.
        let graphics_patch = if contains(&tree.join("crates/victory-gpu/src/pipeline.rs"), "fn bvh_builder_enabled") {
            concat!(include_str!("razda-graphics.patch"), include_str!("razda-graphics-builder-enabled.patch"))
        } else {
            concat!(include_str!("razda-graphics.patch"), include_str!("razda-graphics-builder.patch"))
        };
        if features.fidelityfx
            && tree.join("crates/victory-hle/src/modules/gameinput/menu.rs").is_file()
            && !contains(&tree.join("crates/victory-hle/src/modules/fidelityfx/graphics.rs"), "VICTORY_GRAPHICS_SETTINGS")
            && !self.apply_patch(
                &tree, &work.join("razda-graphics.patch"), graphics_patch, "in-game FidelityFX settings",
            )?
            && added_overlay
        {
            self.apply_patch(
                &tree, &work.join("razda-fsr-sharpness.patch"), include_str!("razda-fsr-sharpness.patch"), "live FSR sharpness",
            )?;
        }
        let framegen = tree.join("crates/victory-gpu/src/framegen.rs");
        if features.fidelityfx && contains(&framegen, "static REQUESTED: AtomicBool") {
            self.apply_patch(
                &tree, &work.join("razda-framegen-idle.patch"), include_str!("razda-framegen-idle.patch"),
                "FidelityFX frame generation work gating",
            )?;
        }
        if features.controls {
            let menu = tree.join("crates/victory-hle/src/modules/gameinput/menu.rs");
            let (file, patch) = if menu.is_file() {
                (menu, include_str!("controls-preference.patch"))
            } else {
                (tree.join("crates/victory-hle/src/modules/gameinput.rs"), include_str!("controls-preference-native.patch"))
            };
            if !contains(&file, crate::quick::CONTROLS_ENV) {
                self.apply_patch(&tree, &work.join("controls-preference.patch"), patch, "keyboard and mouse preference")?;
            }
        }
        if cfg!(not(windows)) {
            for (file, place, text, label) in linux_patches(&tree) {
                self.apply_patch(&tree, &work.join(file), text, label)?;
                if !contains(&tree.join(place.file), place.marker) {
                    writeln!(self.log, "WARNING: building without {label}").map_err(|e| e.to_string())?;
                }
            }
        }
        tools::toolchain(self, &tree)?;
        // RAZDA4A keeps its launch presets and the FidelityFX runtime on its release branch.
        let release = if source.url == DEFAULT_URL { self.release_files(&source.url, &tree, work)? } else { None };

        // RAZDA4A enables its Agility SDK exports when the runtime is in place at build time.
        if cfg!(windows) && tree.join("xtask/src/agility.rs").is_file() {
            self.phase("Preparing the Direct3D 12 Agility SDK")?;
            let mut agility = tools::cmd("cargo");
            agility
                .current_dir(&tree)
                .args(["run", "-p", "xtask", "--target-dir"])
                .arg(work.join("host"))
                .args(["--", "agility", "--target-dir"])
                .arg(target_dir.join(TARGET));
            self.command(&mut agility, "Agility SDK setup")?;
        }

        self.phase("Compiling Victory")?;
        let mut cargo = tools::cmd("cargo");
        cargo.current_dir(&tree);
        if cfg!(not(windows)) && !installed_sdk(&mut cargo) {
            cargo.arg("xwin").env("XWIN_ARCH", "x86_64").env(
                "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
                "-C target-feature=+crt-static",
            );
        }
        cargo
            .args(["build", "--release", "--target", TARGET, "--bin", "victory", "--target-dir"])
            .arg(&target_dir);
        if tree.join("Cargo.lock").is_file() {
            cargo.arg("--locked");
        }
        self.command(&mut cargo, "Cargo build")?;

        self.phase("Installing build")?;
        let exe = artifact.join("victory.exe");
        let mut header = [0; 2];
        if File::open(&exe).and_then(|mut file| file.read_exact(&mut header)).is_err() || header != *b"MZ" {
            return Err("Cargo did not produce a Windows victory.exe. See the build log.".into());
        }
        fs::create_dir(&staged).map_err(|e| e.to_string())?;
        fs::rename(exe, staged.join("victory.exe")).map_err(|e| e.to_string())?;
        copy_runtime(&tree, &artifact, &staged).map_err(|e| format!("Staging engine files: {e}"))?;
        for name in ["launch", "."] {
            let from = tree.join(name);
            if from.join(engine::MAIN_BAT).is_file() {
                copy_presets(&from, &staged).map_err(|e| format!("Staging presets: {e}"))?;
                break;
            }
        }
        fs::write(
            staged.join("build.txt"),
            format!(
                "repository {}\nbranch {}\ncommit {}\nfeatures {}\ndiagnostics off\n{}",
                source.url,
                source.branch,
                commit,
                features.keys(),
                release.map(|c| format!("presets-commit {c}\n")).unwrap_or_default(),
            ),
        )
        .map_err(|e| e.to_string())?;
        // Keep display metadata separate from build.txt, which keys warm-up.
        fs::write(staged.join("commit.txt"), commit_details).map_err(|e| e.to_string())?;
        let variables = git().current_dir(&tree).args([
            "grep", "--untracked", "-I", "-h", "-o", "-E", "\"VICTORY_[A-Z0-9_]+\"", "--",
            ":(glob)crates/**/src/**/*.rs", ":(glob)apps/**/src/**/*.rs",
        ]).output().map_err(|error| format!("Reading Victory settings: {error}"))?;
        if variables.status.success() {
            let text = String::from_utf8_lossy(&variables.stdout);
            let names: std::collections::BTreeSet<_> = text.lines().map(|line| line.trim_matches('"'))
                .filter(|name| crate::advanced::valid_name(name)).collect();
            fs::write(staged.join(crate::advanced::CATALOG_FILE), names.into_iter().collect::<Vec<_>>().join("\n"))
                .map_err(|error| format!("Staging Victory settings: {error}"))?;
        } else if variables.status.code() != Some(1) {
            writeln!(self.log, "Could not read Victory settings: {}", String::from_utf8_lossy(&variables.stderr))
                .map_err(|error| error.to_string())?;
        }
        publish(&root.join(id.id()), &staged).map_err(|e| format!("Installing the build: {e}"))?;
        Ok(id)
    }
}

impl Build<'_> {
    /// `RAZDA4A XEN.bat`, `presets/` and `fidelityfx/` from the fork's `main`
    /// branch, put into the source tree where staging finds them. Files the
    /// source branch has itself are kept. Without them the engine still runs,
    /// only without presets and FSR, so a failed fetch is logged, not fatal.
    fn release_files(&mut self, url: &str, tree: &Path, work: &Path) -> Result<Option<String>, String> {
        self.phase("Fetching presets and FidelityFX from the release branch")?;
        let release = work.join("release");
        let fetched = (|| {
            let mut clone = git();
            clone.args(["clone", "--progress", "--depth=1", "--branch=main", "--single-branch", "--filter=blob:none", "--no-checkout", "--"]);
            clone.arg(url).arg(&release);
            self.command(&mut clone, "Git clone (release files)")?;
            let mut sparse = git();
            sparse.current_dir(&release).args(["sparse-checkout", "set", "--no-cone", &format!("/{}", engine::MAIN_BAT), "/presets/", "/fidelityfx/"]);
            self.command(&mut sparse, "Git sparse checkout")?;
            let mut checkout = git();
            checkout.current_dir(&release).args(["checkout", "main"]);
            self.command(&mut checkout, "Git checkout (release files)")?;
            let commit = git_value(&release, &["rev-parse", "HEAD"])?;
            let copy = |from: &Path, to: &Path| -> Result<(), String> {
                if from.is_file() && !to.exists() {
                    fs::copy(from, to).map_err(|e| format!("{}: {e}", to.display()))?;
                }
                Ok(())
            };
            copy(&release.join(engine::MAIN_BAT), &tree.join(engine::MAIN_BAT))?;
            for dir in ["presets", "fidelityfx"] {
                let Ok(entries) = fs::read_dir(release.join(dir)) else { continue };
                fs::create_dir_all(tree.join(dir)).map_err(|e| e.to_string())?;
                for entry in entries.filter_map(Result::ok) {
                    copy(&entry.path(), &tree.join(dir).join(entry.file_name()))?;
                }
            }
            Ok::<_, String>(commit)
        })();
        let _ = remove_dir(&release);
        match fetched {
            Ok(commit) => {
                writeln!(self.log, "release files: main · {commit}").map_err(|e| e.to_string())?;
                Ok(Some(commit))
            }
            Err(e) if self.cancel.load(Ordering::Relaxed) => Err(e),
            Err(e) => {
                writeln!(self.log, "release files skipped: {e}").map_err(|e| e.to_string())?;
                Ok(None)
            }
        }
    }
}

fn git() -> Command {
    let mut cmd = tools::cmd("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "Never");
    crate::sys::no_window(&mut cmd);
    cmd
}

/// Where a patch goes, and what is in that file once it is there.
struct Place {
    file: &'static str,
    marker: &'static str,
}

/// Engine changes for Linux that this branch has a place for and does not have yet.
fn linux_patches(tree: &Path) -> Vec<(&'static str, Place, &'static str, &'static str)> {
    let thin = Place { file: "crates/victory-gpu/src/list/thin.rs", marker: "VICTORY_THIN_WANTED_FIRST" };
    let awake = Place { file: "crates/victory-gpu/src/host/awake.rs", marker: "fn left_out" };
    [
        ("linux-thin-wanted-first.patch", thin, include_str!("linux-thin-wanted-first.patch"), "submitted lists first (Linux)"),
        ("linux-card-awake.patch", awake, include_str!("linux-card-awake.patch"), "no card-awake queue under Wine on AMD (Linux)"),
    ]
    .into_iter()
    .filter(|(_, place, _, _)| {
        let file = tree.join(place.file);
        file.is_file() && !contains(&file, place.marker)
    })
    .collect()
}

fn contains(path: &Path, marker: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.contains(marker))
}

fn git_value(tree: &Path, args: &[&str]) -> Result<String, String> {
    let output = git().args(args).current_dir(tree).output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}

// Reuse the same SDK layout as the existing VIctory Linux build script when available.
fn installed_sdk(cargo: &mut Command) -> bool {
    let sdk = std::env::var_os("VICTORY_XWIN_SDK").map(PathBuf::from).or_else(|| {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
            .map(|dir| dir.join("xwin-sdk"))
    });
    let latest = |path: PathBuf| {
        fs::read_dir(path)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .max_by_key(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .split('.')
                    .map(|part| part.parse::<u32>().unwrap_or(0))
                    .collect::<Vec<_>>()
            })
    };
    let Some(sdk) = sdk.and_then(|path| path.canonicalize().ok()) else {
        return false;
    };
    let Some(msvc) = latest(sdk.join("VC/Tools/MSVC")) else {
        return false;
    };
    let Some(headers) = latest(sdk.join("Windows Kits/10/Include")) else {
        return false;
    };
    let includes = [
        msvc.join("include"),
        headers.join("ucrt"),
        headers.join("um"),
        headers.join("shared"),
    ];
    if !includes.iter().all(|p| p.is_dir()) {
        return false;
    }
    let flags = includes
        .iter()
        .map(|p| format!("-imsvc\"{}\"", p.display()))
        .collect::<Vec<_>>()
        .join(" ");
    cargo
        .env("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", "lld-link")
        .env("CC_x86_64_pc_windows_msvc", "clang-cl")
        .env("AR_x86_64_pc_windows_msvc", "llvm-lib")
        .env("CC_SHELL_ESCAPED_FLAGS", "1")
        .env("CFLAGS_x86_64_pc_windows_msvc", &flags)
        .env("CXXFLAGS_x86_64_pc_windows_msvc", flags)
        .env(
            "CARGO_ENCODED_RUSTFLAGS",
            format!("-Ctarget-feature=+crt-static\x1f-Clink-arg=/winsysroot:{}", sdk.display()),
        );
    true
}

fn copy_runtime(tree: &Path, artifact: &Path, staged: &Path) -> io::Result<()> {
    for from in [artifact.to_owned(), tree.join("fidelityfx"), tree.to_owned()] {
        for name in RUNTIME_DLLS {
            let to = staged.join(name);
            if !to.exists() && from.join(name).is_file() {
                fs::copy(from.join(name), to)?;
            }
        }
    }
    for from in [artifact.join("D3D12"), tree.join("D3D12")] {
        for name in ["D3D12Core.dll", "d3d12SDKLayers.dll"] {
            let to = staged.join("D3D12").join(name);
            if !to.exists() && from.join(name).is_file() {
                fs::create_dir_all(staged.join("D3D12"))?;
                fs::copy(from.join(name), to)?;
            }
        }
    }
    Ok(())
}

fn copy_presets(from: &Path, dest: &Path) -> io::Result<()> {
    fs::copy(from.join(engine::MAIN_BAT), dest.join(engine::MAIN_BAT))?;
    if let Ok(entries) = fs::read_dir(from.join("presets")) {
        fs::create_dir_all(dest.join("presets"))?;
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bat")) {
                fs::copy(entry.path(), dest.join("presets").join(entry.file_name()))?;
            }
        }
    }
    Ok(())
}

fn remove_dir(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn publish(root: &Path, staged: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let current = root.join("current");
    let previous = root.join("previous");
    if current.exists() {
        remove_dir(&previous)?;
        fs::rename(&current, &previous)?;
    }
    if let Err(error) = fs::rename(staged, &current) {
        if previous.exists() {
            let _ = fs::rename(previous, current);
        }
        return Err(error);
    }
    let _ = remove_dir(&previous);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_url_and_branch_define_the_install() {
        let main = Source::parse("https://github.com/owner/victory", "main").unwrap();
        let same = Source::parse("https://github.com/owner/victory.git/", "main").unwrap();
        let dev = Source::parse(&main.url, "feature/new-renderer").unwrap();
        assert_eq!(main.id(), same.id());
        assert_ne!(main.id(), dev.id());
        assert_eq!(Engine::parse(&dev.id().id()), Some(dev.id()));
        assert!(Source::parse("https://gitlab.com/group/subgroup/victory.git", "").is_ok());
        for url in [
            "https://github.com",
            "https://github.com/owner/victory/tree/main",
            "https://gitlab.com/group/victory/-/tree/main",
            "https://token@github.com/owner/victory",
            "http://github.com/owner/victory",
        ] {
            assert!(Source::parse(url, "main").is_err(), "{url}");
        }
        assert!(Source::parse(&main.url, "--upload-pack=wrong").is_err());
    }

    #[test]
    fn installed_builds_read_commit_details_when_present() {
        let state = std::env::temp_dir().join(format!("makita-fork-commit-test-{}", std::process::id()));
        let source = default_source();
        let id = source.id();
        let dir = state.join("forks").join(id.id()).join("current");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("victory.exe"), "").unwrap();
        fs::write(dir.join("build.txt"), format!("repository {}\nbranch {}\ncommit abc123\n", source.url, source.branch)).unwrap();

        let old = Installed::read(&state, id).unwrap();
        assert_eq!(old.commit, "abc123");
        assert_eq!(old.commit_time, None);
        assert_eq!(old.commit_subject, None);

        fs::write(dir.join("commit.txt"), "1795856313\nFix renderer startup\n").unwrap();
        let new = Installed::read(&state, id).unwrap();
        assert_eq!(new.commit, old.commit);
        assert_eq!(new.commit_time, Some(1795856313));
        assert_eq!(new.commit_subject.as_deref(), Some("Fix renderer startup"));
        fs::remove_dir_all(state).unwrap();
    }

    /// The Linux patches go onto a checkout (`RAZDA4A_TREE=<dir>`), are there
    /// after, and are not tried again.
    #[test]
    fn linux_patches_apply_once() {
        let empty = std::env::temp_dir().join(format!("makita-no-tree-{}", std::process::id()));
        assert!(linux_patches(&empty).is_empty());
        let Ok(from) = std::env::var("RAZDA4A_TREE") else { return };
        let tree = std::env::temp_dir().join(format!("makita-linux-patches-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tree);
        let patches = linux_patches(Path::new(&from));
        assert_eq!(patches.len(), 2);
        for (_, place, _, _) in &patches {
            let to = tree.join(place.file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(Path::new(&from).join(place.file), to).unwrap();
        }
        for (file, place, text, label) in patches {
            let patch = tree.join(file);
            fs::write(&patch, text).unwrap();
            let out = git().current_dir(&tree).arg("apply").arg(&patch).output().unwrap();
            assert!(out.status.success(), "{label}: {}", String::from_utf8_lossy(&out.stderr));
            assert!(contains(&tree.join(place.file), place.marker), "{label}");
        }
        assert!(linux_patches(&tree).is_empty());
        fs::remove_dir_all(tree).unwrap();
    }

    #[test]
    fn failed_publish_preserves_the_previous_executable() {
        let temp = std::env::temp_dir().join(format!("makita-fork-publish-test-{}", std::process::id()));
        let root = temp.join("engine");
        let current = root.join("current");
        let staged = temp.join("install");
        fs::create_dir_all(&current).unwrap();
        fs::write(current.join("victory.exe"), "old").unwrap();
        assert!(publish(&root, &staged).is_err());
        assert_eq!(fs::read_to_string(current.join("victory.exe")).unwrap(), "old");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("victory.exe"), "new").unwrap();
        publish(&root, &staged).unwrap();
        assert_eq!(fs::read_to_string(current.join("victory.exe")).unwrap(), "new");
        fs::remove_dir_all(temp).unwrap();
    }
}

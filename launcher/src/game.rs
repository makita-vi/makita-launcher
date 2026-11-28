//! The game's files, the launcher's folders and saved choices, and the
//! `victory.exe` commands (directly on Windows, through Proton on Linux).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::engine::Engine;
use crate::forks;
use crate::hw::Proton;
use crate::tune::{self, Tuning, WindowLimit};

pub const APP: &str = "VIctory-7900XTX";
pub const TITLE_EXE: &str = "game_scarlett_master.exe";
pub const MANIFEST: &str = "MicrosoftGame.Config";
pub const SHADERS: &str = "shaders.rpf";
const D3D_COMPILER: &str = "d3dcompiler_47.dll";
pub const REQUIRED: [&str; 4] = [TITLE_EXE, MANIFEST, SHADERS, "common.rpf"];
/// The title version the fork's measurements and fixes are for.
pub const TESTED_VERSION: &str = "1.0.2.1";

pub const SETTINGS_TEMPLATE: &str = "\
# Extra Makita Launcher settings, one NAME=value per line, read at every start.\n\
# They replace the launcher's own; an empty value removes one.\n\
# Lines starting with # are ignored. Examples:\n\
#\n\
# VICTORY_PANEL=1\n\
# VICTORY_AMBIENT=0.6\n";

/// RAZDA4A's own file: only its start reads it, over its preset.
pub const RAZDA4A_SETTINGS_TEMPLATE: &str = "\
# Extra RAZDA4A XEN settings, one NAME=value per line, read at every RAZDA4A start\n\
# (Makita's own build reads settings.ini instead). They replace the preset's;\n\
# an empty value removes one. Lines starting with # are ignored. Examples:\n\
#\n\
# VICTORY_VSYNC=1\n\
# VICTORY_PANEL_POS=top-left\n";

/// A file of `dir`, whatever the letters' case (a dump copied through
/// another system may differ).
pub fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    fs::read_dir(dir).ok()?.filter_map(Result::ok).find_map(|e| {
        (e.file_name().to_str()?.eq_ignore_ascii_case(name) && e.path().is_file()).then(|| e.path())
    })
}

/// The folder that holds the title: `dir` itself, or its `Content` folder.
pub fn find_dump(dir: &Path) -> Result<PathBuf, String> {
    let here = [dir.to_path_buf(), dir.join("Content")]
        .into_iter()
        .find(|d| file_in(d, TITLE_EXE).is_some())
        .ok_or_else(|| format!("{TITLE_EXE} is not in {}", dir.display()))?;
    let missing: Vec<&str> = REQUIRED.into_iter().filter(|f| file_in(&here, f).is_none()).collect();
    if missing.is_empty() {
        Ok(here)
    } else {
        Err(format!("{} is incomplete, missing: {}", here.display(), missing.join(", ")))
    }
}

/// `<Identity ... Version="1.0.2.1" />` of the package manifest.
pub fn manifest_version(text: &str) -> Option<&str> {
    let identity = &text[text.find("<Identity")?..];
    let identity = &identity[..identity.find('>')?];
    let value = &identity[identity.find("Version=\"")? + 9..];
    value.split('"').next()
}

pub fn dump_version(dump: &Path) -> Option<String> {
    let bytes = fs::read(file_in(dump, MANIFEST)?).ok()?;
    manifest_version(&String::from_utf8_lossy(&bytes)).map(str::to_owned)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Linux: this launcher's Proton copy with the patched wineserver (the
/// same folder run/build_wineserver_views.sh makes).
pub fn fast_proton_dir() -> PathBuf {
    linux_state().join("proton-11.0-views")
}

fn linux_state() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("victory-7900xtx")
}

fn linux_cache() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cache")).join("victory-7900xtx")
}

/// Where everything is. On Linux these are the folders scripts/play-linux.sh
/// uses, so caches warmed by either are shared.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// The launcher's own folder, which may also contain legacy engines.
    pub app: PathBuf,
    /// settings.ini, launcher.ini.
    pub state: PathBuf,
    /// VICTORY_CACHE_DIR: shaders, pipelines.
    pub cache: PathBuf,
    /// VICTORY_DATA_DIR: saves, input.ini.
    pub data: PathBuf,
    pub logs: PathBuf,
    /// The machine-wide launch lock (one game on the GPU at a time).
    pub lock: PathBuf,
    /// Linux: where victory.exe and its DLLs are copied to run.
    pub bin: PathBuf,
    pub prefix: PathBuf,
    pub mesa: PathBuf,
    /// Which engine `cache`, `bin` and the exe are for. Saves, controls,
    /// logs and the Wine prefix are shared.
    pub engine: Engine,
}

impl Dirs {
    pub fn app_dir() -> Result<PathBuf, String> {
        std::env::current_exe()
            .and_then(fs::canonicalize)
            .map_err(|e| e.to_string())?
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "the launcher has no folder".into())
    }

    pub fn new() -> Result<Self, String> {
        let app = Self::app_dir()?;
        let d = if cfg!(windows) {
            let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("LOCALAPPDATA is not set")?.join(APP);
            Dirs {
                app,
                cache: local.join("cache"),
                data: local.join("data"),
                logs: local.join("logs"),
                lock: local.join(".launch.lock"),
                bin: PathBuf::new(),
                prefix: PathBuf::new(),
                mesa: PathBuf::new(),
                engine: Engine::Makita,
                state: local,
            }
        } else {
            let (state, cache) = (linux_state(), linux_cache());
            Dirs {
                app,
                data: state.join("data"),
                logs: state.join("logs"),
                prefix: state.join("pfx"),
                cache: cache.join("game"),
                bin: cache.join("bin"),
                mesa: cache.join("mesa"),
                lock: cache.join(".launch.lock"),
                engine: Engine::Makita,
                state,
            }
        };
        for dir in [&d.state, &d.cache, &d.data, &d.logs] {
            fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        let ini = d.state.join("settings.ini");
        if !ini.exists() {
            let _ = fs::write(&ini, SETTINGS_TEMPLATE);
        }
        Ok(d)
    }

    /// The same folders for `engine`: its own shader and pipeline caches
    /// (their contents differ between the engines).
    pub fn with_engine(&self, engine: Engine) -> Dirs {
        let mut d = self.clone();
        d.engine = engine;
        let sub = (engine != Engine::Makita).then(|| engine.id());
        if cfg!(windows) {
            d.cache = self.state.join(sub.as_ref().map_or("cache".to_owned(), |s| format!("cache-{s}")));
        } else {
            let root = sub.map_or_else(linux_cache, |s| linux_cache().join(s));
            d.cache = root.join("game");
            d.bin = root.join("bin");
        }
        let _ = fs::create_dir_all(&d.cache);
        if engine == Engine::Razda4a && !d.settings_ini().exists() {
            let _ = fs::write(d.settings_ini(), RAZDA4A_SETTINGS_TEMPLATE);
        }
        if matches!(engine, Engine::Fork(_)) && !d.settings_ini().exists() {
            let _ = fs::write(d.settings_ini(), "# Extra VICTORY_NAME=value settings for this fork. An empty value clears a preset value.\n");
        }
        d
    }

    /// The engine's own runtime folder.
    pub fn engine_dir(&self) -> PathBuf {
        match self.engine {
            Engine::Makita => self.app.clone(),
            Engine::Razda4a => self.app.join("razda4a"),
            id @ Engine::Fork(_) => forks::install_dir(&self.state, id),
        }
    }

    /// The `victory.exe` to run: in the engine's folder, or
    /// `VICTORY_LINUX_EXE` / `VICTORY_LINUX_RAZDA4A_EXE` (development builds).
    pub fn victory_exe(&self) -> PathBuf {
        let var = match self.engine {
            Engine::Makita => Some("VICTORY_LINUX_EXE"),
            Engine::Razda4a => Some("VICTORY_LINUX_RAZDA4A_EXE"),
            Engine::Fork(_) => None,
        };
        if let Some(p) = var.and_then(std::env::var_os).filter(|_| cfg!(not(windows))) {
            return p.into();
        }
        self.engine_dir().join("victory.exe")
    }

    /// Whether the package holds this engine.
    pub fn has(&self, engine: Engine) -> bool {
        if matches!(engine, Engine::Fork(_)) {
            return forks::Installed::read(&self.state, engine).is_some();
        }
        self.with_engine_exe(engine).is_file()
    }

    fn with_engine_exe(&self, engine: Engine) -> PathBuf {
        let mut d = self.clone();
        d.engine = engine;
        d.victory_exe()
    }

    pub fn build_id(&self) -> String {
        // Each engine's folder has its own (ship/build.sh).
        let text = fs::read_to_string(self.engine_dir().join("build.txt")).unwrap_or_default();
        let id = text.trim().to_owned();
        if id.is_empty() {
            // A development build: its size and time stand for it.
            let m = fs::metadata(self.victory_exe()).ok();
            let dev = format!("dev {:?} {:?}", m.as_ref().map(|m| m.len()), m.and_then(|m| m.modified().ok()));
            if self.engine == Engine::Makita { dev } else { format!("{dev} {}", self.engine.id()) }
        } else {
            id
        }
    }

    pub fn version(&self) -> String {
        crate::update::installed_version(&self.app)
    }

    pub fn pipelines(&self) -> PathBuf {
        self.cache.join("pipelines")
    }

    /// The player's extra settings: one file per engine, so neither's
    /// lines reach the other.
    pub fn settings_ini(&self) -> PathBuf {
        match self.engine {
            Engine::Makita => self.state.join("settings.ini"),
            Engine::Razda4a => self.state.join("settings-razda4a.ini"),
            id @ Engine::Fork(_) => self.state.join(format!("settings-{}.ini", id.id())),
        }
    }

    pub fn launch_paths(&self, dump: Option<&Path>, fidelityfx: bool) -> Vec<(&'static str, OsString)> {
        let mut vars = vec![("VICTORY_CACHE_DIR", launch_path(&self.cache)), ("VICTORY_DATA_DIR", launch_path(&self.data))];
        if let Some(dump) = dump {
            vars.push(("VICTORY_GAME_DIR", launch_path(dump)));
        }
        if fidelityfx {
            // The Windows DLLs live beside the engine, or beside the staged exe under Wine.
            let runtime = if cfg!(not(windows)) {
                self.bin.clone()
            } else if self.engine == Engine::Razda4a {
                self.app.clone()
            } else {
                self.engine_dir()
            };
            let graphics = self.state.join(format!("graphics-{}.ini", self.engine.id()));
            vars.push(("VICTORY_FIDELITYFX_DIR", launch_path(&runtime)));
            vars.push(("VICTORY_GRAPHICS_SETTINGS", launch_path(&graphics)));
        }
        vars
    }

    /// Linux: shipped vkd3d-proton (newer than Proton's; builds the title's
    /// pipelines Proton 11's copy crashes on), else Proton's.
    pub fn vkd3d(&self, proton: &Proton) -> PathBuf {
        if let Some(dir) = std::env::var_os("VICTORY_VKD3D_DIR") {
            return dir.into();
        }
        let ours = self.app.join("vkd3d");
        if !proton.bundled && ours.join("d3d12core.dll").is_file() {
            ours
        } else {
            proton.dir.join("files/lib/wine/vkd3d-proton/x86_64-windows")
        }
    }

    /// Linux: the patched wineserver shipped for this Proton version.
    pub fn shipped_wineserver(&self) -> PathBuf {
        self.app.join("wine").join("wineserver")
    }
}

/// The launcher's own choices (`launcher.ini`).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub dump: Option<PathBuf>,
    /// Settings chosen from the hardware at every start.
    pub auto: bool,
    /// Hardware defaults when a fork's preset is set to Auto.
    pub auto_fork_tuning: bool,
    pub tuning: Tuning,
    /// Run the warm-up steps that are due before each start.
    pub warm_before_play: bool,
    /// Every known pipeline, not only those earlier sessions drew with.
    pub full_warm: bool,
    pub auto_update: bool,
    /// Linux: a chosen Proton folder.
    pub proton: Option<PathBuf>,
    pub gamescope: bool,
    pub makita_window_limit: WindowLimit,
    makita_failed: bool,
    razda4a_failed: bool,
    pub close_when_started: bool,
    pub pc_prompts: bool,
    pub custom_controls: bool,
    pub quick_shortcut: bool,
    /// Copy the saves aside before each play (repeats skipped, last 10 kept).
    pub backup_before_play: bool,
    /// The first start has begun building the default fork (RAZDA4A XEN).
    pub default_fork_started: bool,
    pub engine: Engine,
    /// RAZDA4A: the preset and the toggles over it.
    pub razda4a: crate::engine::Choices,
    pub forks: BTreeMap<u64, forks::Choices>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dump: None,
            auto: true,
            auto_fork_tuning: true,
            tuning: Tuning::default(),
            warm_before_play: true,
            full_warm: false,
            auto_update: true,
            proton: None,
            gamescope: false,
            makita_window_limit: WindowLimit::Default,
            makita_failed: false,
            razda4a_failed: false,
            close_when_started: false,
            pc_prompts: false,
            custom_controls: true,
            quick_shortcut: true,
            backup_before_play: true,
            default_fork_started: false,
            engine: Engine::Makita,
            razda4a: crate::engine::Choices::default(),
            forks: BTreeMap::new(),
        }
    }
}

impl Config {
    fn path(dirs: &Dirs) -> PathBuf {
        dirs.state.join("launcher.ini")
    }

    pub fn load(dirs: &Dirs) -> Self {
        let mut c = Config::default();
        if let Ok(text) = fs::read_to_string(Self::path(dirs)) {
            c.parse(&text);
        }
        if c.dump.is_none() {
            // The Windows setup writes the folder chosen there.
            c.dump = crate::sys::saved_dump();
        }
        c
    }

    pub fn save(&self, dirs: &Dirs) {
        let _ = fs::write(Self::path(dirs), self.text());
        if let Some(d) = &self.dump {
            crate::sys::save_dump(d);
        }
    }

    pub fn last_failed(&self, engine: Engine) -> bool {
        match engine {
            Engine::Makita => self.makita_failed,
            Engine::Razda4a => self.razda4a_failed,
            Engine::Fork(_) => false,
        }
    }

    /// A cancelled warm-up or early stop says nothing about the engine.
    pub fn remember_game_exit(&mut self, engine: Engine, code: Option<i32>, stopped: bool, presented: bool) -> bool {
        let failed = match (stopped, presented, code) {
            (true, true, _) => false,
            (false, _, Some(code)) => code != 0,
            _ => return false,
        };
        let last = match engine {
            Engine::Makita => &mut self.makita_failed,
            Engine::Razda4a => &mut self.razda4a_failed,
            Engine::Fork(_) => return false,
        };
        std::mem::replace(last, failed) != failed
    }

    fn parse(&mut self, text: &str) {
        let t = &mut self.tuning;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let b = v == "1" || v == "true";
            let n = v.parse::<u32>().ok();
            match k {
                "dump" if !v.is_empty() => self.dump = Some(v.into()),
                "auto" => self.auto = b,
                "auto_fork_tuning" => self.auto_fork_tuning = b,
                "warm_before_play" => self.warm_before_play = b,
                "full_warm" => self.full_warm = b,
                "auto_update" => self.auto_update = b,
                "proton" if !v.is_empty() => self.proton = Some(v.into()),
                "gamescope" => self.gamescope = b,
                "makita_window_limit" => self.makita_window_limit = WindowLimit::parse(v),
                // The older shared flag has no reliable engine attribution.
                "makita_failed" => self.makita_failed = b,
                "razda4a_failed" => self.razda4a_failed = b,
                "close_when_started" => self.close_when_started = b,
                "pc_prompts" => self.pc_prompts = b,
                "custom_controls" => self.custom_controls = b,
                "quick_shortcut" => self.quick_shortcut = b,
                "backup_before_play" => self.backup_before_play = b,
                "default_fork_started" => self.default_fork_started = b,
                "engine" => self.engine = Engine::parse(v).unwrap_or_default(),
                "razda4a_preset" => self.razda4a.preset = v.to_owned(),
                "razda4a_window_limit" => self.razda4a.window_limit = WindowLimit::parse(v),
                "razda4a_output" => self.razda4a.output = crate::quick::parse_output(v),
                "razda4a_fsr" => self.razda4a.fsr = (!v.is_empty()).then_some(b),
                "razda4a_fsr_4k" => self.razda4a.fsr_4k = crate::engine::Fsr4k::parse(v),
                "razda4a_framegen" => self.razda4a.framegen = (!v.is_empty()).then_some(b),
                "safe" => t.safe = b,
                "ray_tracing" => t.ray_tracing = b,
                "show_fps" => t.show_fps = b,
                "window_max" => {
                    t.window_max = tune::parse_size(v);
                }
                "bar_mb" => t.bar_mb = n.unwrap_or(0),
                "card_buffers_min_kb" => t.card_buffers_min_kb = n.unwrap_or(0),
                "preload_pipelines" => t.preload_pipelines = b,
                "preload_limit" => t.preload_limit = n.unwrap_or(2048),
                "texture_preload_ms" => t.texture_preload_ms = n.unwrap_or(0),
                "menus_60" => t.menus_60 = b,
                "offline" => t.offline = b,
                _ => {
                    if let Some((kind, id)) = k.rsplit_once('_')
                        && let Some(Engine::Fork(id)) = Engine::parse(id)
                    {
                        let choice = self.forks.entry(id).or_default();
                        match kind {
                            "window" => choice.window = WindowLimit::parse(v),
                            "output" => choice.output = tune::parse_size(v),
                            "preset" => choice.preset = v.to_owned(),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn text(&self) -> String {
        let t = &self.tuning;
        let b = |v: bool| if v { "1" } else { "0" };
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let maybe = |v: Option<bool>| v.map(b).unwrap_or_default();
        let mut text = format!(
            "# Makita Launcher choices (written by the launcher)\n\
             dump={}\nauto={}\nwarm_before_play={}\nfull_warm={}\nauto_update={}\nproton={}\ngamescope={}\n\
             makita_failed={}\nrazda4a_failed={}\nclose_when_started={}\nsafe={}\nray_tracing={}\nshow_fps={}\nwindow_max={}\nbar_mb={}\n\
             card_buffers_min_kb={}\npreload_pipelines={}\npreload_limit={}\ntexture_preload_ms={}\nmenus_60={}\noffline={}\npc_prompts={}\n\
             engine={}\nmakita_window_limit={}\nrazda4a_preset={}\nrazda4a_window_limit={}\nrazda4a_output={}\n\
             razda4a_fsr={}\nrazda4a_fsr_4k={}\nrazda4a_framegen={}\ndefault_fork_started={}\n",
            path(&self.dump),
            b(self.auto),
            b(self.warm_before_play),
            b(self.full_warm),
            b(self.auto_update),
            path(&self.proton),
            b(self.gamescope),
            b(self.makita_failed),
            b(self.razda4a_failed),
            b(self.close_when_started),
            b(t.safe),
            b(t.ray_tracing),
            b(t.show_fps),
            t.window_max.map(|(w, h)| format!("{w}x{h}")).unwrap_or_default(),
            t.bar_mb,
            t.card_buffers_min_kb,
            b(t.preload_pipelines),
            t.preload_limit,
            t.texture_preload_ms,
            b(t.menus_60),
            b(t.offline),
            b(self.pc_prompts),
            self.engine.id(),
            self.makita_window_limit.setting(),
            self.razda4a.preset,
            self.razda4a.window_limit.setting(),
            self.razda4a.output.map(tune::size_text).unwrap_or_default(),
            maybe(self.razda4a.fsr),
            self.razda4a.fsr_4k.map_or("", crate::engine::Fsr4k::setting),
            maybe(self.razda4a.framegen),
            b(self.default_fork_started),
        );
        text.push_str(&format!(
            "custom_controls={}\nquick_shortcut={}\nbackup_before_play={}\nauto_fork_tuning={}\n",
            b(self.custom_controls), b(self.quick_shortcut), b(self.backup_before_play), b(self.auto_fork_tuning),
        ));
        for (&id, choice) in &self.forks {
            let key = Engine::Fork(id).id();
            let output = choice.output.map(tune::size_text).unwrap_or_default();
            use std::fmt::Write as _;
            let _ = write!(text, "window_{key}={}\noutput_{key}={output}\npreset_{key}={}\n", choice.window.setting(), choice.preset);
        }
        text
    }
}

/// `Z:\path\as\wine\sees\it` (Wine's Z: drive is the Linux root).
pub fn wine_path(p: &Path) -> OsString {
    let mut s = OsString::from("Z:");
    s.push(p.as_os_str().to_string_lossy().replace('/', "\\"));
    s
}

pub fn launch_path(path: &Path) -> OsString {
    if cfg!(windows) { path.as_os_str().to_owned() } else { wine_path(path) }
}

/// What a `victory.exe` command runs with.
#[derive(Clone, Debug)]
pub struct Launch {
    pub dirs: Dirs,
    pub dump: PathBuf,
    pub settings: Vec<(String, String)>,
    pub preset: String,
    pub proton: Option<Proton>,
    pub offline: bool,
    pub gamescope: bool,
    /// The launcher's display size for Gamescope's Fit to display option.
    pub gamescope_display: Option<(u32, u32)>,
    /// `run --console <model>` (RAZDA4A's presets name one).
    pub console: Option<String>,
}

/// Linux: can the game be started without network (unprivileged user
/// namespaces)?
fn unshare_works() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        Command::new("unshare")
            .args(["--user", "--map-current-user", "--net", "true"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

impl Launch {
    pub fn fork_features(&self) -> Option<forks::Features> {
        match self.dirs.engine {
            id @ Engine::Fork(_) => Some(forks::Installed::read(&self.dirs.state, id).map(|b| b.features).unwrap_or_default()),
            _ => None,
        }
    }

    pub fn gamescope_status(&self) -> Option<PathBuf> {
        (cfg!(not(windows)) && self.gamescope).then(|| self.dirs.logs.join(".gamescope-exit"))
    }

    pub fn wine(&self) -> Option<PathBuf> {
        self.proton.as_ref().map(|p| p.dir.join("files/bin/wine"))
    }

    pub fn wineserver(&self) -> Option<PathBuf> {
        self.proton.as_ref().map(|p| p.dir.join("files/bin/wineserver"))
    }

    /// Linux: the environment every Wine process of ours gets.
    pub fn wine_env(&self, c: &mut Command) {
        let d = &self.dirs;
        c.env("WINEPREFIX", &d.prefix);
        if let Some(proton) = self.proton.as_ref().filter(|p| p.bundled) {
            c.env("WINESERVER", proton.dir.join("files/bin/wineserver"));
        }
        let mut overrides = String::from("d3d12,d3d12core,dxgi=n;mscoree,mshtml=");
        if d.bin.join(D3D_COMPILER).is_file() {
            overrides.push_str(";d3dcompiler_47=n");
        }
        c.env("WINEDLLOVERRIDES", overrides);
        c.env("WINEDEBUG", std::env::var("WINEDEBUG").unwrap_or_else(|_| "-all,err+all".into()));
    }

    /// Linux: victory.exe and the DLLs it runs with, copied where Wine
    /// starts it (as scripts/play-linux.sh).
    fn stage_linux(&self, proton: &Proton) -> Result<(), String> {
        let d = &self.dirs;
        fs::create_dir_all(&d.bin).map_err(|e| e.to_string())?;
        fs::create_dir_all(&d.mesa).map_err(|e| e.to_string())?;
        let vkd3d = d.vkd3d(proton);
        let lib = proton.dir.join("files/lib");
        let mut files: Vec<(PathBuf, &str)> = vec![
            (d.victory_exe(), "victory.exe"),
            (lib.join("wine/dxvk/x86_64-windows/dxgi.dll"), "dxgi.dll"),
            (vkd3d.join("d3d12.dll"), "d3d12.dll"),
            (vkd3d.join("d3d12core.dll"), "d3d12core.dll"),
        ];
        // Wine's compiler can omit the root signature Victory needs to
        // compose the menu and HUD over the game's image.
        let compiler = [d.state.join("runtime"), d.app.join("proton")]
            .into_iter()
            .map(|dir| dir.join(D3D_COMPILER))
            .find(|path| path.is_file());
        if let Some(from) = compiler {
            files.push((from, D3D_COMPILER));
        } else if let Err(e) = fs::remove_file(d.bin.join(D3D_COMPILER))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("removing stale {D3D_COMPILER}: {e}"));
        }
        for name in ["libvkd3d-1.dll", "libvkd3d-shader-1.dll", "libvkd3d-utils-1.dll"] {
            files.push((lib.join("vkd3d/x86_64-windows").join(name), name));
        }
        // AMD's frame generation (and RAZDA4A's FSR upscaler), beside
        // victory.exe when the package has them.
        let runtime = if matches!(d.engine, Engine::Fork(_)) { d.engine_dir() } else { d.app.clone() };
        for name in forks::RUNTIME_DLLS {
            let from = runtime.join(name);
            if from.is_file() {
                files.push((from, name));
            } else {
                let _ = fs::remove_file(d.bin.join(name));
            }
        }
        for (from, name) in files {
            let to = d.bin.join(name);
            let same = match (fs::metadata(&from), fs::metadata(&to)) {
                (Ok(a), Ok(b)) if a.len() == b.len() && a.modified().ok() <= b.modified().ok() => {
                    // Older or rebuilt binaries can have the same size and an older timestamp.
                    !matches!(name, "victory.exe" | D3D_COMPILER | "dxgi.dll" | "d3d12.dll" | "d3d12core.dll" | "libvkd3d-1.dll" | "libvkd3d-shader-1.dll" | "libvkd3d-utils-1.dll")
                        || matches!((fs::read(&from), fs::read(&to)), (Ok(a), Ok(b)) if a == b)
                }
                (Err(e), _) => return Err(format!("{} is missing ({e})", from.display())),
                _ => false,
            };
            if !same {
                // A new file, never written into one Wine may still map.
                let tmp = d.bin.join(format!("{name}.new"));
                fs::copy(&from, &tmp).and_then(|_| fs::rename(&tmp, &to)).map_err(|e| format!("copying {name}: {e}"))?;
            }
        }
        Ok(())
    }

    /// `victory.exe <args>` with exactly this launch's settings; `quiet`
    /// for the warm-up tools (warnings only).
    pub fn victory(&self, args: &[OsString], quiet: bool) -> Result<Command, String> {
        let d = &self.dirs;
        let exe = d.victory_exe();
        if !exe.is_file() {
            return Err(format!("{} is missing. Select an installed engine on the Forks page.", exe.display()));
        }
        let mut c = if cfg!(windows) {
            let mut c = Command::new(&exe);
            c.current_dir(&d.data);
            c
        } else {
            let proton = self.proton.as_ref().ok_or("no Proton is chosen")?;
            self.stage_linux(proton)?;
            let wine = proton.dir.join("files/bin/wine");
            let offline = self.offline && !quiet && unshare_works();
            let gamescope_status = self.gamescope_status().filter(|_| !quiet);
            let mut c = if let Some(status) = gamescope_status {
                let (width, height) = self.settings.iter()
                    .find(|(name, _)| name == "VICTORY_WINDOW_MAX")
                    .and_then(|(_, size)| tune::parse_size(size))
                    .or(self.gamescope_display)
                    .unwrap_or((1920, 1080));
                let (width, height) = (width.to_string(), height.to_string());
                let mut c = Command::new("gamescope");
                c.args(["--fullscreen", "--force-grab-cursor", "-w", &width, "-h", &height, "-W", &width, "-H", &height, "--"]);
                // Gamescope can exit successfully even when its child fails.
                c.args(["sh", "-c", r#"status_file=$1; shift; "$@"; code=$?; printf '%s\n' "$code" > "$status_file"; exit "$code""#, "sh"])
                    .arg(status);
                if offline {
                    c.args(["unshare", "--user", "--map-current-user", "--net"]);
                }
                c.arg(wine);
                c
            } else if offline {
                let mut c = Command::new("unshare");
                c.args(["--user", "--map-current-user", "--net"]).arg(wine);
                c
            } else {
                Command::new(wine)
            };
            c.arg(d.bin.join("victory.exe"));
            c.current_dir(&d.bin);
            self.wine_env(&mut c);
            c.env("VKD3D_CONFIG", "no_upload_hvv")
                .env("VKD3D_DEBUG", if quiet { "err" } else { "warn" })
                .env("MESA_SHADER_CACHE_DIR", &d.mesa)
                // Mesa's 1 GB default is near one full warm-up, and the engines
                // share the folder: past the limit it drops warmed pipelines.
                .env("MESA_SHADER_CACHE_MAX_SIZE", "4G")
                .env("MALLOC_ARENA_MAX", "4");
            c
        };
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().to_ascii_uppercase().starts_with("VICTORY_") {
                c.env_remove(name);
            }
        }
        let fidelityfx = d.engine == Engine::Razda4a || self.fork_features().is_some_and(|features| features.fidelityfx);
        c.envs(d.launch_paths(Some(&self.dump), fidelityfx));
        for (name, value) in &self.settings {
            c.env(name, value);
        }
        if quiet {
            c.env("VICTORY_LOG", "warn");
        }
        c.env("NO_COLOR", "1");
        c.args(args);
        crate::sys::no_window(&mut c);
        Ok(c)
    }

    /// A path of the dump as victory.exe is given it.
    pub fn game_path(&self, name: &str) -> OsString {
        let p = file_in(&self.dump, name).unwrap_or_else(|| self.dump.join(name));
        if cfg!(windows) { p.into_os_string() } else { wine_path(&p) }
    }
}

pub fn os(s: &str) -> OsString {
    OsStr::new(s).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip() {
        let mut c = Config::default();
        c.dump = Some("/games/my dump".into());
        c.auto = false;
        c.auto_fork_tuning = false;
        c.tuning.window_max = Some((1600, 900));
        c.tuning.bar_mb = 4096;
        c.tuning.ray_tracing = true;
        c.gamescope = true;
        c.makita_window_limit = WindowLimit::Display;
        c.pc_prompts = true;
        c.custom_controls = false;
        c.quick_shortcut = false;
        c.engine = Engine::Razda4a;
        c.makita_failed = true;
        c.razda4a = crate::engine::Choices {
            preset: "presets/4_Safe.bat".into(),
            window_limit: WindowLimit::Size((1600, 900)),
            output: Some((1664, 936)),
            fsr: Some(true),
            fsr_4k: Some(crate::engine::Fsr4k::Quality),
            framegen: None,
        };
        let mut back = Config::default();
        back.parse(&c.text());
        assert_eq!(back, c);
    }

    #[test]
    fn failure_history_follows_the_engine_that_ran() {
        let mut c = Config::default();
        c.parse("engine=razda4a\nlast_failed=1\nrazda4a_preset=cbv_exp\n");
        assert_eq!(c.razda4a.preset, "cbv_exp");
        assert!(!c.last_failed(Engine::Razda4a));
        assert!(!c.last_failed(Engine::Makita));
        assert!(c.remember_game_exit(Engine::Makita, Some(1), false, false));
        assert!(!c.remember_game_exit(Engine::Razda4a, Some(0), false, false));
        assert!(!c.remember_game_exit(Engine::Makita, None, true, false));
        assert!(c.last_failed(Engine::Makita));
        assert!(!c.last_failed(Engine::Razda4a));
        assert!(c.remember_game_exit(Engine::Razda4a, Some(1), false, true));
        assert!(c.remember_game_exit(Engine::Makita, None, true, true));
        assert!(!c.last_failed(Engine::Makita));
        assert!(c.last_failed(Engine::Razda4a));
    }

    #[test]
    fn version_is_the_identitys() {
        let text = "<?xml version=\"1.0\"?><Game configVersion=\"1\">\n<Identity Name=\"a\" Version=\"1.0.2.1\" />";
        assert_eq!(manifest_version(text), Some("1.0.2.1"));
        assert_eq!(manifest_version("<Game/>"), None);
    }

    #[test]
    fn wine_paths() {
        assert_eq!(wine_path(Path::new("/home/a b/x.rpf")), OsString::from("Z:\\home\\a b\\x.rpf"));
    }

    #[test]
    fn dump_folder_and_its_content_folder() {
        let root = std::env::temp_dir().join(format!("victory-launcher-test-{}", std::process::id()));
        let content = root.join("Content");
        fs::create_dir_all(&content).unwrap();
        assert!(find_dump(&root).unwrap_err().contains("is not in"));
        fs::write(content.join(TITLE_EXE), b"").unwrap();
        assert!(find_dump(&root).unwrap_err().contains("missing"));
        for f in ["microsoftgame.config", SHADERS, "common.rpf"] {
            fs::write(content.join(f), b"").unwrap();
        }
        assert_eq!(find_dump(&root).unwrap(), content);
        assert_eq!(find_dump(&content).unwrap(), content);
        fs::remove_dir_all(root).unwrap();
    }
}

//! Warm-up steps and the game itself, run on a worker thread; the window
//! reads their output and progress from a channel.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::{os::fd::AsRawFd, os::unix::process::CommandExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::diagnostics::{self, Capture, Mode, TimedCapture};
use crate::engine::Engine;
use crate::forks;
use crate::game::{Dirs, Launch, os};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    /// The dump's files are there and readable.
    CheckFiles,
    /// Linux: a Proton 11.0-3 copy with the indexed-view wineserver.
    FastWine,
    /// Linux: the Wine prefix made before the first start.
    Prefix,
    /// `victory shaders`: every shader translated into the cache.
    Shaders,
    /// `victory warm`: host pipelines made into the driver's cache.
    Pipelines,
    Startup,
    Play,
}

impl Task {
    pub fn name(self) -> &'static str {
        match self {
            Task::CheckFiles => "Check game files",
            Task::FastWine => "Faster wineserver",
            Task::Prefix => "Prepare Wine prefix",
            Task::Shaders => "Translate shaders",
            Task::Pipelines => "Build pipelines",
            Task::Startup => "Measure startup",
            Task::Play => "Game",
        }
    }
}

pub enum Msg {
    Line(String),
    Progress { label: String, done: usize, total: usize },
    Start(Task),
    End(Task, Result<(), String>, Duration),
    FirstFrame(Duration),
    Recording(Capture),
    /// The whole list is done; `Some(code)` if the game ran.
    Finished { ok: bool, game: Option<i32>, presented: bool },
}

/// Settings of the warm-up.
#[derive(Clone, Debug)]
pub struct Plan {
    pub launch: Launch,
    pub tasks: Vec<Task>,
    pub shader_jobs: usize,
    pub warm_jobs: usize,
    pub full_warm: bool,
    pub mode: Mode,
    pub prompt_mirror: Option<PathBuf>,
}

pub struct Job {
    pub rx: Receiver<Msg>,
    pub engine: Engine,
    pub mode: Mode,
    cancel: Arc<AtomicBool>,
    frames: Arc<Mutex<Frames>>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn record(&self) -> Option<Instant> {
        let mut frames = self.frames.lock().ok()?;
        if !frames.presented || frames.capture.is_some() {
            return None;
        }
        let begins = Instant::now() + diagnostics::RECORD_DELAY;
        frames.capture = Some(TimedCapture::new(begins));
        Some(begins)
    }
}

#[derive(Default)]
struct Frames {
    presented: bool,
    capture: Option<TimedCapture>,
}

/// What is ready and what the warm-up still has to do.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub shaders_supported: bool,
    pub pipelines_supported: bool,
    pub shaders_ready: bool,
    /// Pipelines earlier sessions drew with (`early-pipelines.txt`).
    pub recorded: usize,
    /// All pipelines ever seen (`known-pipelines.bin`) exist.
    pub known: bool,
    /// The selected scope includes the full catalog.
    pub full_pipelines: bool,
    /// The selected set was prepared for this build.
    pub pipelines_ready: bool,
    /// The shader step will bring pipelines over from another build's cache.
    pub seed_pipelines: bool,
    /// Linux only.
    pub fast_wine: Option<bool>,
    pub fast_wine_possible: bool,
    pub prefix_ready: bool,
}

impl Status {
    pub fn has_pipelines(&self) -> bool {
        self.full_pipelines || self.recorded > 0
    }
}

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()))
}

fn warm_build(l: &Launch) -> String {
    // Forks can be rebuilt from the same commit with different launcher patches.
    format!("{}\nexe={:?}", l.dirs.build_id(), file_stamp(&l.dirs.victory_exe()))
}

fn shader_marker(l: &Launch) -> String {
    let archive = crate::game::file_in(&l.dump, crate::game::SHADERS).and_then(|path| file_stamp(&path));
    format!("{}\n{}\narchive={archive:?}\n", warm_build(l), l.dump.display())
}

fn pipeline_marker(l: &Launch, full: bool) -> String {
    let pipelines = l.dirs.pipelines();
    let known = file_stamp(&pipelines.join("known-pipelines.bin"));
    let early = if full { None } else { file_stamp(&pipelines.join("early-pipelines.txt")) };
    let runtime = l.proton.as_ref().map(|p| (&p.dir, &p.version, file_stamp(&l.dirs.vkd3d(p).join("d3d12core.dll"))));
    format!("{}\nruntime={runtime:?}\nknown={known:?}\nearly={early:?}\nfull={full}\n", warm_build(l))
}

/// What a new build takes from another's `pipelines` folder: the title's
/// pipelines and what was learned about them. Not the lists of those already
/// made or refused (`warm-done.txt`, `warm-bad.txt`): the new engine finds
/// that out itself.
const SEEDED_PIPELINES: [&str; 5] =
    ["known-pipelines.bin", "known-shaders.bin", "early-pipelines.txt", "static-samplers.txt", "slow-pipelines.txt"];

fn empty_dir(path: &Path) -> bool {
    fs::read_dir(path).map_or(true, |mut entries| entries.next().is_none())
}

/// Another engine's cache folder, laid out as `Dirs::with_engine` does.
fn cache_of(d: &Dirs, engine: Engine) -> Option<PathBuf> {
    if cfg!(windows) {
        Some(d.state.join(format!("cache-{}", engine.id())))
    } else {
        Some(d.cache.parent()?.parent()?.join(engine.id()).join("game"))
    }
}

/// A fork with no cache yet starts from another one's of a repository with the
/// same name (RAZDA4A's branches and personal copies): the same repository
/// first, then the one used last. The shader step that copies it then
/// translates again whatever came from a different translator.
fn cache_donor(l: &Launch) -> Option<(forks::Installed, PathBuf)> {
    let d = &l.dirs;
    if !matches!(d.engine, Engine::Fork(_)) || !empty_dir(&d.cache.join("shaders")) || d.pipelines().join("known-pipelines.bin").exists() {
        return None;
    }
    let name = |url: &str| url.trim_end_matches('/').trim_end_matches(".git").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    let own = forks::Installed::read(&d.state, d.engine)?.source;
    forks::list(&d.state)
        .into_iter()
        .filter(|other| other.engine != d.engine && name(&other.source.url) == name(&own.url))
        .filter_map(|other| cache_of(d, other.engine).map(|cache| (other, cache)))
        .filter(|(_, cache)| !empty_dir(&cache.join("shaders")))
        .max_by_key(|(other, cache)| {
            let used = ["prepared-shaders.txt", "pipelines/known-pipelines.bin"]
                .into_iter()
                .filter_map(|file| file_stamp(&cache.join(file))?.1)
                .max();
            (other.source.url == own.url, used)
        })
}

fn copy_tree(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let fail = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    fs::create_dir_all(to).map_err(|e| fail(to, e))?;
    for entry in fs::read_dir(from).map_err(|e| fail(from, e))? {
        if cancel.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let entry = entry.map_err(|e| fail(from, e))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().map_err(|e| fail(&source, e))?.is_dir() {
            copy_tree(&source, &target, cancel)?;
        } else {
            // On btrfs and XFS the copy shares the data until either side changes it.
            fs::copy(&source, &target).map_err(|e| fail(&source, e))?;
        }
    }
    Ok(())
}

/// Copies one cache's shaders and pipeline lists into an empty one. All of it
/// is copied aside first, so a stopped copy leaves the cache empty.
fn seed_cache(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let staging = to.join("seeding");
    let _ = fs::remove_dir_all(&staging);
    let result = (|| {
        copy_tree(&from.join("shaders"), &staging.join("shaders"), cancel)?;
        let pipelines = to.join("pipelines");
        fs::create_dir_all(staging.join("pipelines")).map_err(|e| e.to_string())?;
        fs::create_dir_all(&pipelines).map_err(|e| e.to_string())?;
        let mut copied = Vec::new();
        for name in SEEDED_PIPELINES {
            let source = from.join("pipelines").join(name);
            if source.is_file() {
                fs::copy(&source, staging.join("pipelines").join(name)).map_err(|e| format!("{name}: {e}"))?;
                copied.push(name);
            }
        }
        for name in copied {
            fs::rename(staging.join("pipelines").join(name), pipelines.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
        // Windows does not rename onto a folder, even an empty one.
        let _ = fs::remove_dir(to.join("shaders"));
        fs::rename(staging.join("shaders"), to.join("shaders")).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

pub fn status(l: &Launch, full: bool) -> Status {
    let d = &l.dirs;
    let read = |name: &str| fs::read_to_string(d.cache.join(name)).unwrap_or_default();
    let early = fs::read_to_string(d.pipelines().join("early-pipelines.txt")).unwrap_or_default();
    let known = d.pipelines().join("known-pipelines.bin").is_file();
    let full_pipelines = full && known;
    let pipeline_preparation = read("prepared-pipelines.txt");
    let linux = cfg!(not(windows));
    let fast = l.proton.as_ref().is_some_and(|p| p.fast);
    let can_patch = linux && !fast && shipped_wineserver_runs(&d.shipped_wineserver());
    let installed = can_patch && same_file(&crate::game::fast_proton_dir().join("files/bin/wineserver"), &d.shipped_wineserver());
    let features = l.fork_features();
    let seed_pipelines = cache_donor(l).is_some_and(|(_, cache)| {
        let pipelines = cache.join("pipelines");
        (full && pipelines.join("known-pipelines.bin").is_file()) || file_stamp(&pipelines.join("early-pipelines.txt")).is_some_and(|f| f.0 > 0)
    });
    Status {
        seed_pipelines,
        shaders_supported: features.as_ref().is_none_or(|f| f.shaders),
        pipelines_supported: features.as_ref().is_none_or(|f| f.pipelines),
        shaders_ready: read("prepared-shaders.txt") == shader_marker(l),
        recorded: early.lines().filter(|l| !l.trim().is_empty()).count(),
        known,
        full_pipelines,
        pipelines_ready: (known && pipeline_preparation == pipeline_marker(l, true))
            || (!full_pipelines && pipeline_preparation == pipeline_marker(l, false)),
        fast_wine: linux.then_some(fast),
        fast_wine_possible: can_patch && !installed && source_proton(l).is_some(),
        prefix_ready: !linux || d.prefix.join("system.reg").is_file(),
    }
}

/// The bundled wineserver was built on a new system (glibc 2.38); an older
/// one cannot run it, and then the stock wineserver stays.
fn shipped_wineserver_runs(server: &Path) -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        server.is_file()
            && Command::new(server).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// The stock Proton the patched wineserver was built for (same protocol).
fn source_proton(l: &Launch) -> Option<PathBuf> {
    let want = fs::read_to_string(l.dirs.app.join("wine/proton-version")).unwrap_or_else(|_| "proton-11.0-3".into());
    let want = want.trim();
    crate::hw::find_protons(&l.dirs.app).into_iter().find(|p| !p.fast && p.version.starts_with(want)).map(|p| p.dir)
}

/// The steps due now: what "warm up before playing" runs.
pub fn due(s: &Status) -> Vec<Task> {
    let mut t = vec![Task::CheckFiles];
    if s.fast_wine == Some(false) && s.fast_wine_possible {
        t.push(Task::FastWine);
    }
    if !s.prefix_ready {
        t.push(Task::Prefix);
    }
    if s.shaders_supported && !s.shaders_ready {
        t.push(Task::Shaders);
    }
    let seeded = s.seed_pipelines && t.contains(&Task::Shaders);
    if s.pipelines_supported && !s.pipelines_ready && (s.has_pipelines() || seeded) {
        t.push(Task::Pipelines);
    }
    t
}

pub fn start(plan: Plan) -> Job {
    let engine = plan.launch.dirs.engine;
    let mode = plan.mode;
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let frames = Arc::new(Mutex::new(Frames::default()));
    let worker_frames = frames.clone();
    std::thread::spawn(move || {
        let w = Worker { tx: tx.clone(), cancel: flag, plan, frames: worker_frames };
        let mut ok = true;
        let mut game = None;
        let warmup_only = mode == Mode::Play && !w.plan.tasks.contains(&Task::Play);
        for &task in &w.plan.tasks {
            if w.cancel.load(Ordering::Relaxed) {
                ok = false;
                break;
            }
            let _ = tx.send(Msg::Start(task));
            let began = Instant::now();
            let result = w.run(task, &mut game);
            let failed = result.is_err();
            let _ = tx.send(Msg::End(task, result, began.elapsed()));
            if failed && warmup_only {
                ok = false;
            }
            // A warm-up step that fails is not a reason not to play.
            if failed && (w.plan.mode == Mode::Quick || task == Task::Play || task == Task::CheckFiles || w.cancel.load(Ordering::Relaxed)) {
                ok = false;
                break;
            }
        }
        let presented = w.frames.lock().unwrap().presented;
        let _ = tx.send(Msg::Finished { ok: ok && game.is_none_or(|c| c == 0), game, presented });
    });
    Job { rx, engine, mode, cancel, frames }
}

struct Worker {
    tx: Sender<Msg>,
    cancel: Arc<AtomicBool>,
    plan: Plan,
    frames: Arc<Mutex<Frames>>,
}

enum CommandEnd {
    Exited(i32),
    FirstFrame,
    Stopped,
}

impl Worker {
    fn say(&self, text: impl Into<String>) {
        let _ = self.tx.send(Msg::Line(text.into()));
    }

    fn run(&self, task: Task, game: &mut Option<i32>) -> Result<(), String> {
        let l = &self.plan.launch;
        let d = &l.dirs;
        match task {
            Task::CheckFiles => {
                let mut total = 0u64;
                for name in crate::game::REQUIRED {
                    let p = crate::game::file_in(&l.dump, name).ok_or(format!("{name} is missing"))?;
                    let m = fs::metadata(&p).map_err(|e| format!("{name}: {e}"))?;
                    if m.len() == 0 {
                        return Err(format!("{name} is empty"));
                    }
                    // A first block read: the drive is there and readable.
                    let mut f = fs::File::open(&p).map_err(|e| format!("{name}: {e}"))?;
                    // (Up to 4 KiB: the manifest is smaller.)
                    let _ = f.read(&mut [0u8; 4096]).map_err(|e| format!("{name}: {e}"))?;
                    total += m.len();
                }
                self.say(format!("game files present ({:.1} GB checked)", total as f64 / 1e9));
                Ok(())
            }
            Task::FastWine => {
                let src = source_proton(l).ok_or("Proton 11.0-3 was not found")?;
                let dst = crate::game::fast_proton_dir();
                if !dst.join("files/bin/wine").is_file() {
                    self.say(format!("copying {} (shares data on btrfs/xfs)", src.display()));
                    let tmp = dst.with_extension("new");
                    let _ = fs::remove_dir_all(&tmp);
                    self.command(Command::new("cp").args(["-a", "--reflink=auto"]).arg(&src).arg(&tmp), None)?;
                    fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
                }
                let server = dst.join("files/bin/wineserver");
                let tmp = server.with_extension("new");
                fs::copy(d.shipped_wineserver(), &tmp).and_then(|_| fs::rename(&tmp, &server)).map_err(|e| e.to_string())?;
                self.say(format!("installed the patched wineserver in {}", dst.display()));
                Ok(())
            }
            Task::Prefix => {
                let wine = l.wine().ok_or("no Proton is chosen")?;
                let mut c = Command::new(wine);
                c.args(["wineboot", "-u"]);
                l.wine_env(&mut c);
                self.command(&mut c, None)?;
                if let Some(server) = l.wineserver() {
                    let mut c = Command::new(server);
                    c.arg("-w");
                    l.wine_env(&mut c);
                    let _ = c.status();
                }
                Ok(())
            }
            Task::Shaders => {
                if let Some((other, cache)) = cache_donor(l) {
                    self.say(format!("copying the shader cache of {} ({})", other.source.url, other.source.branch));
                    match seed_cache(&cache, &d.cache, &self.cancel) {
                        Ok(()) => self.say("shader cache copied"),
                        Err(e) if self.cancel.load(Ordering::Relaxed) => return Err(e),
                        Err(e) => self.say(format!("could not copy it, so this starts empty: {e}")),
                    }
                }
                let mut args = vec![os("shaders"), os("--jobs"), self.plan.shader_jobs.to_string().into()];
                args.push(l.game_path(crate::game::SHADERS));
                let marker = shader_marker(l);
                self.command(&mut l.victory(&args, true)?, Some(&d.logs.join("warm-up-shaders.log")))?;
                fs::write(d.cache.join("prepared-shaders.txt"), marker)
                    .map_err(|e| format!("Saving the shader warm-up status: {e}"))?;
                Ok(())
            }
            Task::Pipelines => {
                let mut args: Vec<OsString> = vec![os("warm"), os("--jobs"), self.plan.warm_jobs.to_string().into()];
                let s = status(l, self.plan.full_warm);
                if !s.has_pipelines() {
                    self.say("no pipelines recorded yet: they are written down while you play");
                    return Ok(());
                }
                if !s.full_pipelines {
                    args.push(os("--used"));
                }
                let marker = pipeline_marker(l, s.full_pipelines);
                self.command(&mut l.victory(&args, true)?, Some(&d.logs.join("warm-up-pipelines.log")))?;
                fs::write(d.cache.join("prepared-pipelines.txt"), marker)
                    .map_err(|e| format!("Saving the pipeline warm-up status: {e}"))?;
                Ok(())
            }
            Task::Play | Task::Startup => {
                let patched = self.plan.prompt_mirror.as_ref().map(|folder| {
                    let mut launch = l.clone();
                    launch.dump = folder.clone();
                    launch.settings.retain(|(name, _)| name != "VICTORY_GAME_DIR");
                    launch
                });
                let l = patched.as_ref().unwrap_or(l);
                let quick = task == Task::Startup;
                let log = d.logs.join(if quick { "benchmark-startup.log" } else { "last-run.log" });
                if !quick {
                    let _ = fs::rename(&log, d.logs.join("previous-run.log"));
                }
                self.say(format!("log: {}", log.display()));
                let title = l.game_path(crate::game::TITLE_EXE);
                let mut args = vec![os("run")];
                if let Some(model) = &l.console {
                    args.extend([os("--console"), os(model)]);
                }
                args.extend([title, os("--execute")]);
                let mut command = l.victory(&args, false)?;
                let trace = self.plan.mode != Mode::Play;
                if trace {
                    command.env("VICTORY_LOG", "info,victory_gpu::frame=debug");
                }
                if quick {
                    let data = d.state.join("benchmark-data");
                    fs::create_dir_all(&data).map_err(|e| format!("creating the benchmark data folder: {e}"))?;
                    if cfg!(windows) {
                        command.current_dir(&data).env("VICTORY_DATA_DIR", &data);
                    } else {
                        command.env("VICTORY_DATA_DIR", crate::game::wine_path(&data));
                    }
                }
                let status = l.gamescope_status();
                if let Some(path) = &status {
                    // Clear the previous play's status before Gamescope starts.
                    fs::write(path, "").map_err(|e| format!("creating {}: {e}", path.display()))?;
                }
                let result = self.command_end(&mut command, Some(&log), trace, true, status.as_deref());
                if !quick && matches!(result, Ok(CommandEnd::Stopped)) && log_has_present(&log) {
                    self.frames.lock().unwrap().presented = true;
                }
                let used_gamescope = status.is_some();
                let child_code = status.and_then(|path| {
                    let code = gamescope_exit_code(&path);
                    let _ = fs::remove_file(path);
                    code
                });
                let code = match result? {
                    CommandEnd::Exited(code) => code,
                    CommandEnd::FirstFrame => return Ok(()),
                    CommandEnd::Stopped => return Err("stopped".into()),
                };
                let code = match (code, child_code) {
                    (_, Some(code)) => code,
                    (0, None) if used_gamescope => return Err("Gamescope closed before the game reported its exit status.".into()),
                    (code, None) => code,
                };
                *game = Some(code);
                if quick && code == 0 && !self.frames.lock().unwrap().presented {
                    return Err("The game exited before its first successful present.".into());
                }
                if code == 0 { Ok(()) } else { Err(format!("the game ended with code {code}")) }
            }
        }
    }

    fn command(&self, c: &mut Command, log: Option<&Path>) -> Result<(), String> {
        match self.command_end(c, log, false, false, None)? {
            CommandEnd::Exited(0) | CommandEnd::FirstFrame => Ok(()),
            CommandEnd::Exited(code) => Err(format!("ended with code {code}")),
            CommandEnd::Stopped => Err("stopped".into()),
        }
    }

    fn stop_child(&self, child: &mut std::process::Child) {
        #[cfg(target_os = "linux")]
        // SAFETY: this command was started in its own process group.
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
        #[cfg(not(target_os = "linux"))]
        crate::sys::kill_tree(child.id());
        let _ = child.kill();
        let _ = child.wait();
    }

    fn stop_wine(&self) {
        let Some(server) = self.plan.launch.wineserver() else { return };
        let mut command = Command::new(server);
        command.arg("-k").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        self.plan.launch.wine_env(&mut command);
        let Ok(mut child) = command.spawn() else { return };
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    fn finish_capture(&self, now: Instant, force: bool) {
        let mut frames = self.frames.lock().unwrap();
        if frames.capture.as_ref().is_some_and(|capture| force || capture.due(now))
            && let Some(capture) = frames.capture.take()
        {
            let _ = self.tx.send(Msg::Recording(capture.finish(now)));
        }
    }

    /// Runs `c` with its output sent to the window (and `log`), until it
    /// ends or the job is cancelled.
    fn command_end(&self, c: &mut Command, log: Option<&Path>, trace: bool, playing: bool, gamescope_exit: Option<&Path>) -> Result<CommandEnd, String> {
        let file = match log {
            Some(p) => Some(Arc::new(Mutex::new(fs::File::create(p).map_err(|e| e.to_string())?))),
            None => None,
        };
        let began = Instant::now();
        #[cfg(target_os = "linux")]
        c.process_group(0);
        let mut child = c
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start {:?}: {e}", c.get_program()))?;
        #[cfg(target_os = "linux")]
        for fd in [child.stdout.as_ref().unwrap().as_raw_fd(), child.stderr.as_ref().unwrap().as_raw_fd()] {
            if let Err(error) = nonblocking(fd) {
                self.stop_child(&mut child);
                self.stop_wine();
                return Err(format!("Reading command output: {error}"));
            }
        }
        let pipes: [Option<Box<dyn Read + Send>>; 2] =
            [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
        let finished = Arc::new(AtomicBool::new(false));
        let readers: Vec<_> = pipes
            .into_iter()
            .flatten()
            .map(|pipe| {
                let (tx, file) = (self.tx.clone(), file.clone());
                let frames = trace.then(|| self.frames.clone());
                let finished = finished.clone();
                std::thread::spawn(move || read_lines(pipe, &tx, file.as_deref(), frames.as_deref(), began, &finished))
            })
            .collect();
        let mut game_exited_at = None;
        let result = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(CommandEnd::Exited(status.code().unwrap_or(-1))),
                Ok(None) => {}
                Err(error) => {
                    self.stop_child(&mut child);
                    break Err(error.to_string());
                }
            }
            if let Some(code) = gamescope_exit.and_then(gamescope_exit_code)
                && game_exited_at.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(1)
            {
                self.stop_child(&mut child);
                break Ok(CommandEnd::Exited(code));
            }
            if self.cancel.load(Ordering::Relaxed) {
                self.say("stopping...");
                self.stop_child(&mut child);
                break Ok(CommandEnd::Stopped);
            }
            if trace && self.plan.mode == Mode::Quick {
                if self.frames.lock().unwrap().presented {
                    self.stop_child(&mut child);
                    break Ok(CommandEnd::FirstFrame);
                }
                if began.elapsed() >= diagnostics::STARTUP_TIMEOUT {
                    self.stop_child(&mut child);
                    break Err("Timed out waiting five minutes for the first successful present.".into());
                }
            }
            if trace && self.plan.mode == Mode::Gameplay {
                self.finish_capture(Instant::now(), false);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let stopped = Instant::now();
        if playing || !matches!(result, Ok(CommandEnd::Exited(_))) {
            self.stop_wine();
        }
        finished.store(true, Ordering::Release);
        for r in readers {
            let _ = r.join();
        }
        if trace && self.plan.mode == Mode::Gameplay {
            self.finish_capture(stopped, true);
        }
        self.say(format!("({:.0} s)", began.elapsed().as_secs_f64()));
        result
    }
}

fn gamescope_exit_code(path: &Path) -> Option<i32> {
    let text = fs::read_to_string(path).ok()?;
    text.strip_suffix('\n')?.trim().parse().ok()
}

#[cfg(target_os = "linux")]
fn nonblocking(fd: std::os::fd::RawFd) -> std::io::Result<()> {
    // SAFETY: the child pipe owns this open descriptor.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Normal play writes periodic frame summaries instead of per-frame trace events.
fn log_has_present(path: &Path) -> bool {
    let Ok(log) = fs::File::open(path) else { return false };
    BufReader::new(log).lines().map_while(Result::ok).any(|line| frame_summary(&line))
}

fn frame_summary(line: &str) -> bool {
    line.split_once(" INFO victory_gpu::host: ")
        .and_then(|(_, event)| event.split_once(" fps, "))
        .is_some_and(|(fps, rest)| fps.parse::<f64>().is_ok_and(|fps| fps.is_finite() && fps > 0.0) && rest.contains(" ms/frame ("))
}

/// Lines end at `\n` or `\r` (the progress bars redraw with `\r`).
fn read_lines(mut pipe: Box<dyn Read + Send>, tx: &Sender<Msg>, file: Option<&Mutex<fs::File>>, frames: Option<&Mutex<Frames>>, began: Instant, finished: &AtomicBool) {
    let mut buffer = [0u8; 8192];
    let mut line = Vec::new();
    let mut drain_deadline = None;
    loop {
        // Wine helpers can inherit the pipes and keep them open after the game exits.
        let done = finished.load(Ordering::Acquire);
        if done && Instant::now() >= *drain_deadline.get_or_insert_with(|| Instant::now() + Duration::from_millis(250)) {
            break;
        }
        let n = match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && !done => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(_) => break,
        };
        if frames.is_none() && let Some(f) = file
            && let Ok(mut f) = f.lock()
        {
            let _ = f.write_all(&buffer[..n]);
        }
        for &b in &buffer[..n] {
            if b == b'\n' || b == b'\r' {
                if !line.is_empty() {
                    output_line(tx, &line, file, frames, began);
                    line.clear();
                }
            } else {
                line.push(b);
            }
        }
    }
    if !line.is_empty() {
        output_line(tx, &line, file, frames, began);
    }
}

fn output_line(tx: &Sender<Msg>, bytes: &[u8], file: Option<&Mutex<fs::File>>, frames: Option<&Mutex<Frames>>, began: Instant) {
    let line = String::from_utf8_lossy(bytes);
    if let Some(frames) = frames {
        if let Some(timestamp) = diagnostics::frame_timestamp(&line) {
            let now = Instant::now();
            let mut frames = frames.lock().unwrap();
            if !frames.presented {
                frames.presented = true;
                let _ = tx.send(Msg::FirstFrame(now - began));
            }
            if let Some(capture) = frames.capture.as_mut() {
                capture.frame(now, timestamp);
            }
            return;
        }
        if let Some(file) = file && let Ok(mut file) = file.lock() {
            let _ = file.write_all(bytes).and_then(|_| file.write_all(b"\n"));
        }
    }
    send_line(tx, &line);
}

fn send_line(tx: &Sender<Msg>, line: &str) {
    if let Some((label, done, total)) = progress(line) {
        let _ = tx.send(Msg::Progress { label, done, total });
    } else {
        // The total comes in a line the log keeps; show the bar from the start.
        if let Some(total) = warm_total(line) {
            let _ = tx.send(Msg::Progress { label: WARM_LABEL.into(), done: 0, total });
        }
        let _ = tx.send(Msg::Line(line.to_owned()));
    }
}

const WARM_LABEL: &str = "Host pipelines";

/// `83556 pipelines known, ... ; 68236 to make, 1 processes` (`victory warm`).
fn warm_total(line: &str) -> Option<usize> {
    let (before, _) = line.split_once(" to make, ")?;
    let (known, total) = before.rsplit_once("; ")?;
    known.contains(" pipelines known, ").then(|| total.parse().ok())?
}

/// `1000 of 68236, 65 s`: forks whose `victory warm` draws no bar.
fn warm_count(line: &str) -> Option<(String, usize, usize)> {
    let (count, seconds) = line.trim().strip_suffix(" s")?.split_once(", ")?;
    let (done, total) = count.split_once(" of ")?;
    let (done, total, seconds): (usize, usize, u64) = (done.parse().ok()?, total.parse().ok()?, seconds.parse().ok()?);
    let mut label = WARM_LABEL.to_owned();
    if done > 0 && done < total {
        // At the average rate so far.
        let minutes = (seconds * (total - done) as u64).div_ceil(done as u64 * 60);
        label = format!("{label}, about {minutes} min left");
    }
    Some((label, done, total))
}

/// `Host pipelines [######------]    120/1498` (apps/victory/src/progress.rs).
pub fn progress(line: &str) -> Option<(String, usize, usize)> {
    if let Some(count) = warm_count(line) {
        return Some(count);
    }
    let open = line.find(" [")?;
    let close = line[open..].find(']')? + open;
    let (done, total) = line[close + 1..].trim().split_once('/')?;
    let bar = &line[open + 2..close];
    if !bar.chars().all(|c| c == '#' || c == '-') {
        return None;
    }
    Some((line[..open].trim().to_owned(), done.trim().parse().ok()?, total.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        assert_eq!(
            progress("Host pipelines [######------------------]    120/1498"),
            Some(("Host pipelines".into(), 120, 1498))
        );
        assert_eq!(progress("Shaders [------------------------]      0/25689"), Some(("Shaders".into(), 0, 25689)));
        assert_eq!(progress("warn [x] 1/2"), None);
        assert_eq!(progress("plain text"), None);
    }

    #[test]
    fn warm_up_counts_are_progress() {
        let (tx, rx) = mpsc::channel();
        send_line(&tx, "83556 pipelines known, 15320 made before (a7ed9d827ade596c), 0 bad; 68236 to make, 1 processes");
        assert!(matches!(rx.try_recv(), Ok(Msg::Progress { done: 0, total: 68236, .. })));
        assert!(matches!(rx.try_recv(), Ok(Msg::Line(_))));
        assert_eq!(progress("17000 of 68236, 716 s"), Some(("Host pipelines, about 36 min left".into(), 17000, 68236)));
        assert_eq!(progress("2000 of 2000, 60 s"), Some(("Host pipelines".into(), 2000, 2000)));
        assert_eq!(progress("68236 made in 2400 s (0 have no host pipeline)"), None);
        assert_eq!(progress("1 of 2 files, 3 s"), None);
    }

    #[test]
    fn due_steps() {
        let fresh = Status { shaders_supported: true, fast_wine: Some(false), fast_wine_possible: true, ..Default::default() };
        assert_eq!(due(&fresh), [Task::CheckFiles, Task::FastWine, Task::Prefix, Task::Shaders]);
        let played = Status { shaders_ready: true, pipelines_supported: true, recorded: 10, prefix_ready: true, ..Default::default() };
        assert_eq!(due(&played), [Task::CheckFiles, Task::Pipelines]);
        let ready = Status { pipelines_ready: true, ..played };
        assert_eq!(due(&ready), [Task::CheckFiles]);
    }

    #[test]
    fn preparation_follows_the_selected_scope_and_executable() {
        let root = std::env::temp_dir().join(format!("makita-warmup-test-{}", std::process::id()));
        let d = crate::game::Dirs {
            engine: Engine::Fork(1),
            app: root.join("app"),
            state: root.join("state"),
            cache: root.join("cache"),
            data: root.join("data"),
            logs: root.join("logs"),
            lock: root.join(".lock"),
            bin: root.join("bin"),
            prefix: root.join("pfx"),
            mesa: root.join("mesa"),
        };
        fs::create_dir_all(d.engine_dir()).unwrap();
        fs::create_dir_all(d.pipelines()).unwrap();
        let exe = d.victory_exe();
        fs::write(&exe, "original").unwrap();
        fs::write(d.engine_dir().join("build.txt"), "same upstream commit").unwrap();
        let known = d.pipelines().join("known-pipelines.bin");
        fs::write(&known, "old catalog").unwrap();
        let launch = Launch {
            dump: root.join("dump"),
            dirs: d,
            settings: Vec::new(),
            preset: String::new(),
            proton: None,
            offline: false,
            gamescope: false,
            gamescope_display: None,
            console: None,
        };
        let pipeline = launch.dirs.cache.join("prepared-pipelines.txt");
        let shader = launch.dirs.cache.join("prepared-shaders.txt");
        fs::write(&pipeline, pipeline_marker(&launch, false)).unwrap();
        fs::write(&shader, shader_marker(&launch)).unwrap();
        assert!(status(&launch, false).pipelines_ready);
        assert!(!status(&launch, true).pipelines_ready);
        assert!(status(&launch, true).has_pipelines());

        fs::write(&pipeline, pipeline_marker(&launch, true)).unwrap();
        assert!(status(&launch, true).pipelines_ready);
        assert!(status(&launch, false).pipelines_ready);
        fs::write(known, "a new pipeline catalog").unwrap();
        assert!(!status(&launch, true).pipelines_ready);

        fs::write(&pipeline, pipeline_marker(&launch, true)).unwrap();
        assert!(status(&launch, true).shaders_ready);
        fs::write(exe, "rebuilt at the same upstream commit").unwrap();
        let updated = status(&launch, true);
        assert!(!updated.shaders_ready);
        assert!(!updated.pipelines_ready);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_fork_starts_from_a_related_cache() {
        let root = std::env::temp_dir().join(format!("makita-seed-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let state = root.join("state");
        // A fork's id comes from its address and branch, so read it back from the build.
        let install = |url: &str, branch: &str| {
            let source = forks::Source::parse(url, branch).unwrap();
            let engine = source.id();
            let dir = state.join("forks").join(engine.id()).join("current");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("victory.exe"), "MZ").unwrap();
            fs::write(dir.join("build.txt"), format!("repository {}\nbranch {}\ncommit abc\nfeatures shaders pipelines\n", source.url, source.branch)).unwrap();
            engine
        };
        let old = install("https://github.com/one/RAZDA4A-XEN.git", "dev");
        let new = install("https://github.com/two/RAZDA4A-XEN.git", "fix");
        let unrelated = install("https://github.com/one/Other.git", "dev");
        let cache = |engine: Engine| if cfg!(windows) { state.join(format!("cache-{}", engine.id())) } else { root.join(engine.id()).join("game") };
        for engine in [old, unrelated] {
            fs::create_dir_all(cache(engine).join("shaders/00")).unwrap();
            fs::create_dir_all(cache(engine).join("pipelines")).unwrap();
            fs::write(cache(engine).join("shaders/00/entry"), engine.id()).unwrap();
            for file in ["known-pipelines.bin", "known-shaders.bin", "warm-done.txt", "warm-bad.txt"] {
                fs::write(cache(engine).join("pipelines").join(file), file).unwrap();
            }
        }
        fs::create_dir_all(cache(new).join("shaders")).unwrap();
        let launch = Launch {
            dump: root.join("dump"),
            dirs: Dirs {
                engine: new,
                app: root.join("app"),
                state: state.clone(),
                cache: cache(new),
                data: root.join("data"),
                logs: root.join("logs"),
                lock: root.join(".lock"),
                bin: root.join("bin"),
                prefix: root.join("pfx"),
                mesa: root.join("mesa"),
            },
            settings: Vec::new(),
            preset: String::new(),
            proton: None,
            offline: false,
            gamescope: false,
            gamescope_display: None,
            console: None,
        };
        let planned = due(&status(&launch, true));
        assert!(planned.contains(&Task::Shaders) && planned.contains(&Task::Pipelines));
        let (donor, from) = cache_donor(&launch).unwrap();
        assert_eq!(donor.engine, old);

        assert!(seed_cache(&from, &cache(new), &AtomicBool::new(true)).is_err());
        assert!(cache_donor(&launch).is_some(), "a stopped copy leaves the cache empty");

        seed_cache(&from, &cache(new), &AtomicBool::new(false)).unwrap();
        assert_eq!(fs::read_to_string(cache(new).join("shaders/00/entry")).unwrap(), old.id());
        assert!(cache(new).join("pipelines/known-shaders.bin").is_file());
        assert!(!cache(new).join("pipelines/warm-done.txt").exists());
        assert!(!cache(new).join("pipelines/warm-bad.txt").exists());
        assert!(!cache(new).join("seeding").exists());
        assert!(cache_donor(&launch).is_none(), "a cache with content is never replaced");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn trace_reports_startup_once_and_keeps_frame_events_out_of_the_launcher_log() {
        let input = b"2026-11-26T01:02:03Z DEBUG victory_gpu::frame: present token=1\r\n\
                      2026-11-26T01:02:04Z DEBUG victory_gpu::frame: present token=2\n\
                      VK_ERROR_DEVICE_LOST\n";
        let (tx, rx) = mpsc::channel();
        let frames = Mutex::new(Frames::default());
        read_lines(Box::new(std::io::Cursor::new(input)), &tx, None, Some(&frames), Instant::now(), &AtomicBool::new(true));
        assert!(frames.lock().unwrap().presented);
        assert!(matches!(rx.try_recv(), Ok(Msg::FirstFrame(_))));
        assert!(matches!(rx.try_recv(), Ok(Msg::Line(line)) if line == "VK_ERROR_DEVICE_LOST"));
        assert!(rx.try_recv().is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn log_drain_finishes_when_a_descendant_keeps_the_pipe_open() {
        use std::os::unix::net::UnixStream;

        let (pipe, mut inherited_writer) = UnixStream::pair().unwrap();
        nonblocking(pipe.as_raw_fd()).unwrap();
        inherited_writer.write_all(b"last line\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let began = Instant::now();
        read_lines(Box::new(pipe), &tx, None, None, began, &AtomicBool::new(true));
        assert!(began.elapsed() < Duration::from_secs(1));
        assert!(matches!(rx.try_recv(), Ok(Msg::Line(line)) if line == "last line"));
        drop(inherited_writer);
    }

    #[test]
    fn only_a_frame_summary_confirms_normal_play_rendered() {
        assert!(frame_summary("2026-11-28T00:32:59Z  INFO victory_gpu::host: 2.2 fps, 457.1 ms/frame (24.1 preparing: copies)"));
        assert!(!frame_summary("2026-11-28T00:32:59Z  INFO victory_gpu::host: presenting to a window width=1920 height=1080"));
        assert!(!frame_summary("2026-11-28T00:32:59Z  WARN victory_gpu::host: swap chain did not present the frame"));
    }
}

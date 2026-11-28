//! VIctory launcher: a small window that finds the player's dump, reads
//! what the PC is, picks the fork's settings for it, warms the shader and
//! pipeline caches, keeps itself up to date, and starts the game.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod diagnostics;
mod engine;
mod forks;
#[cfg(target_os = "linux")]
mod glibc_compat;
mod advanced;
mod game;
mod hw;
mod input;
mod jobs;
mod paint;
mod prompts;
mod quick;
mod saves;
mod sys;
mod tune;
mod ui;
mod update;

use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;

use diagnostics::{Mode, Report};
use game::{Config, Dirs, Launch};
use hw::Hardware;
use jobs::{Job, Msg, Status, Task};
use tune::{Level, OS, Recommendation, Tuning};

const RECHECK: Duration = Duration::from_secs(6 * 3600);
const LOG_LINES: usize = 600;

#[derive(Default, Debug)]
struct Args {
    safe: bool,
    ray_tracing: bool,
    choose_dump: bool,
    precompile: bool,
    play: bool,
    warmup: bool,
    page: Option<String>,
    engine: Option<String>,
}

fn main() -> std::process::ExitCode {
    update::remember_exe();
    let mut args = Args::default();
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        let mut next = || it.next().map(PathBuf::from).unwrap_or_default();
        match a.to_string_lossy().as_ref() {
            "--safe" => args.safe = true,
            "--ray-tracing" => args.ray_tracing = true,
            "--choose-dump" => args.choose_dump = true,
            "--precompile" => args.precompile = true,
            "--play" => args.play = true,
            "--warmup" => args.warmup = true,
            "--page" => args.page = it.next().map(|p| p.to_string_lossy().into_owned()),
            // Legacy engine name or the ID of a locally built fork.
            "--engine" => args.engine = it.next().map(|p| p.to_string_lossy().into_owned()),
            "--version" => {
                let dirs = Dirs::new().ok();
                println!("{}", dirs.map(|d| d.version()).unwrap_or_default());
                return 0.into();
            }
            // What the window would show, for scripts and tests.
            "--detect" => {
                let hw = hw::detect(&Dirs::app_dir().unwrap_or_default());
                let rec = tune::recommend(&hw, OS, false);
                println!("{hw:#?}\ntier {:?}\n{:#?}", rec.tier, rec.tuning);
                for n in &rec.notes {
                    println!("{:?}: {}", n.level, n.text);
                }
                let mut settings = tune::settings(&rec.tuning, OS);
                tune::linux_defaults(&hw, OS, rec.tuning.safe, &mut settings);
                for (k, v) in settings {
                    println!("{k}={v}");
                }
                println!("Fork auto tuning: {:#?}", tune::recommend_fork(&hw));
                return 0.into();
            }
            // Release tools (ship/build.sh); the key is not in any package.
            "--public-key" => {
                return match update::public_key(&next()) {
                    Ok(k) => {
                        println!("{k}");
                        0.into()
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        1.into()
                    }
                };
            }
            "--sign" => {
                let (seed, file) = (next(), next());
                return match update::sign(&seed, &file) {
                    Ok(()) => 0.into(),
                    Err(e) => {
                        eprintln!("{e}");
                        1.into()
                    }
                };
            }
            // Check and install an update without a window (scripts, tests).
            "--update-now" => {
                let run = || -> Result<String, String> {
                    let dirs = Dirs::new()?;
                    let (url, key) = update::channel().ok_or("no update channel is built in")?;
                    let lock = File::options().create(true).truncate(false).write(true).open(&dirs.lock).map_err(|e| e.to_string())?;
                    lock.try_lock().map_err(|_| "Makita Launcher is running; try again after it ends")?;
                    match update::check(&dirs.app, url, key)? {
                        None => Ok(format!("up to date ({})", dirs.version())),
                        Some(m) => update::install(&dirs.app, url, &m, &|s| println!("{s}")).map(|_| format!("updated to {}", m.version)),
                    }
                };
                return match run() {
                    Ok(s) => {
                        println!("{s}");
                        0.into()
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        1.into()
                    }
                };
            }
            // RAZDA4A's presets as this package reads them (checks, tests).
            "--presets" => {
                let Ok(dirs) = Dirs::new() else { return 1.into() };
                let all = engine::presets(&dirs.app);
                for p in &all {
                    println!("{}\t{}\t{} settings\tconsole {:?}", p.file, p.title, p.settings.len(), p.console);
                    for (k, v) in &p.settings {
                        println!("  {k}={v}");
                    }
                }
                return if all.is_empty() { 1.into() } else { 0.into() };
            }
            // The launcher's saves and those of forks found on this PC.
            "--saves" => {
                let Ok(dirs) = Dirs::new() else { return 1.into() };
                let show = |saves: &[saves::Save]| {
                    for s in saves {
                        println!("  {}\t{}\t{}\t{} bytes\t{}", s.kind(), s.label, engine::ago(s.time), s.bytes, s.rel.display());
                    }
                };
                println!("{} (this launcher)", dirs.data.display());
                show(&saves::scan(&dirs.data));
                let started = Instant::now();
                let places = saves::find(&dirs.data, &dirs.state, &dirs.prefix, &saves::Manager::custom(&dirs.state));
                for place in &places {
                    println!("{}: {}", place.label, place.data.display());
                    show(&place.saves);
                }
                println!("{} other places, searched in {:.1}s", places.len(), started.elapsed().as_secs_f32());
                return 0.into();
            }
            "--sha256" => {
                println!("{}", update::sha256_file(&next()).unwrap_or_default());
                return 0.into();
            }
            other => {
                eprintln!("unknown option: {other}");
                return 2.into();
            }
        }
    }
    let dirs = match Dirs::new() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return 1.into();
        }
    };
    update::clean(&dirs.app);
    sys::migrate_names();
    let wayland = cfg!(target_os = "linux")
        && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .into_iter()
            .any(|name| std::env::var(name).is_ok_and(|value| !value.is_empty()));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Makita Launcher")
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([820.0, 560.0]),
        // EGL's synchronized swap can block the event loop when a fullscreen
        // game covers the launcher, leaving Wayland pings unanswered.
        vsync: !wayland,
        ..Default::default()
    };
    let r = eframe::run_native("Makita Launcher", options, Box::new(move |cc| Ok(Box::new(App::new(cc, dirs, args)))));
    if let Err(e) = r {
        eprintln!("the window could not open: {e}");
        return 1.into();
    }
    0.into()
}

#[derive(Default)]
enum Updater {
    #[default]
    Idle,
    Checking(Receiver<Result<Option<update::Manifest>, String>>),
    Available(update::Manifest),
    Installing(Receiver<Result<(), String>>),
    Off,
}

enum StartupAction {
    Play,
    WarmUp,
}

struct LaunchSettings {
    vars: Vec<(String, String)>,
    console: Option<String>,
    preset: String,
    window_limit: tune::WindowLimit,
}

struct App {
    dirs: Dirs,
    cfg: Config,
    hw: Hardware,
    rec: Recommendation,
    startup_action: Option<StartupAction>,
    dump_text: String,
    dump: Result<PathBuf, String>,
    dump_version: Option<String>,
    status: Status,
    job: Option<Job>,
    reports: diagnostics::Reports,
    recording: Option<Instant>,
    exported_report: Option<PathBuf>,
    export_error: Option<String>,
    prompts_job: Option<Receiver<prompts::Message>>,
    prompts_notice: Option<(Level, String)>,
    lock: Option<File>,
    current: Option<Task>,
    results: Vec<(Task, Result<(), String>)>,
    progress: Option<(String, usize, usize)>,
    log: VecDeque<String>,
    message: Option<(Level, String)>,
    picker: Option<Receiver<Option<PathBuf>>>,
    updater: Updater,
    update_note: String,
    last_check: Option<Instant>,
    page: ui::Page,
    advanced: advanced::Editor,
    controls: Option<Result<input::Editor, String>>,
    controls_notice: Option<(Level, String)>,
    quick_notice: Option<(Level, String)>,
    quick_overlay: quick::Overlay,
    quick_menu_open: bool,
    /// RAZDA4A's presets, read from its folder at start.
    presets: Vec<engine::Preset>,
    /// What the installed RAZDA4A build is made from (its build.txt).
    razda_build: engine::Build,
    forks: Vec<forks::Installed>,
    fork_presets: Vec<engine::Preset>,
    fork_url: String,
    fork_branch: String,
    fork_job: Option<forks::Job>,
    fork_notice: Option<(Level, String)>,
    saves: saves::Manager,
    save_notice: Option<(Level, String)>,
}

impl App {
    fn new(cc: &eframe::CreationContext, dirs: Dirs, args: Args) -> Self {
        ui::style(&cc.egui_ctx);
        let mut cfg = Config::load(&dirs);
        if let Some(e) = args.engine.as_deref().and_then(engine::Engine::parse).filter(|e| dirs.has(*e)) {
            cfg.engine = e;
            cfg.save(&dirs);
        }
        let forks = forks::list(&dirs.state);
        if !dirs.has(cfg.engine) {
            cfg.engine = engine::Engine::ALL.into_iter().find(|&e| dirs.has(e))
                .or_else(|| forks.first().map(|f| f.engine)).unwrap_or_default();
        }
        let hw = hw::detect(&dirs.app);
        let rec = tune::recommend(&hw, OS, cfg.engine == engine::Engine::Makita && cfg.last_failed(cfg.engine));
        if args.safe || args.ray_tracing {
            // The Start menu's shortcuts: this start only, as custom.
            if cfg.auto {
                cfg.tuning = rec.tuning.clone();
                cfg.auto = false;
            }
            cfg.tuning.safe |= args.safe;
            cfg.tuning.ray_tracing |= args.ray_tracing;
        }
        if args.choose_dump {
            cfg.dump = None;
        }
        let dump_text = cfg.dump.as_ref().map(|d| d.display().to_string()).unwrap_or_default();
        let presets = engine::presets(&dirs.app);
        let dirs = dirs.with_engine(cfg.engine);
        let fork_presets = if matches!(cfg.engine, engine::Engine::Fork(_)) {
            engine::presets_in(&dirs.engine_dir())
        } else {
            Vec::new()
        };
        let razda_build = engine::build(&dirs.app);
        let quick_overlay = quick::Overlay::detect(&dirs.victory_exe());
        let mut app = App {
            razda_build,
            presets,
            forks,
            fork_presets,
            fork_url: String::new(),
            fork_branch: String::new(),
            fork_job: None,
            fork_notice: None,
            dirs,
            cfg,
            hw,
            rec,
            startup_action: if args.warmup || args.precompile {
                Some(StartupAction::WarmUp)
            } else if args.play {
                Some(StartupAction::Play)
            } else {
                None
            },
            dump_text,
            dump: Err(String::new()),
            dump_version: None,
            status: Status::default(),
            job: None,
            reports: diagnostics::Reports::default(),
            recording: None,
            exported_report: None,
            export_error: None,
            prompts_job: None,
            prompts_notice: None,
            lock: None,
            current: None,
            results: Vec::new(),
            progress: None,
            log: VecDeque::new(),
            message: None,
            picker: None,
            updater: Updater::Idle,
            update_note: String::new(),
            last_check: None,
            page: ui::Page::default(),
            advanced: advanced::Editor::default(),
            controls: None,
            controls_notice: None,
            quick_notice: None,
            quick_overlay,
            quick_menu_open: false,
            saves: saves::Manager::default(),
            save_notice: None,
        };
        app.set_dump();
        if let Some(p) = &args.page {
            app.page = ui::Page::named(p);
            app.advanced.open = p.eq_ignore_ascii_case("advanced");
        }
        if args.precompile {
            let _ = std::fs::remove_file(app.dirs.cache.join("prepared-shaders.txt"));
            let _ = std::fs::remove_file(app.dirs.cache.join("prepared-pipelines.txt"));
            app.refresh();
        }
        if args.choose_dump && app.dump.is_err() {
            app.browse();
        }
        // A fresh install has no engine: build RAZDA4A XEN from source once.
        // Later starts leave it to the Play page, which offers a retry.
        let fresh = !app.dirs.has(engine::Engine::Makita) && !app.dirs.has(engine::Engine::Razda4a) && app.forks.is_empty();
        let scripted = args.play || args.warmup || args.precompile || std::env::var_os("VICTORY_LAUNCHER_SHOT").is_some();
        if fresh && !app.cfg.default_fork_started && !scripted {
            app.cfg.default_fork_started = true;
            app.cfg.save(&app.dirs);
            app.build_fork(forks::default_source());
        }
        app
    }

    fn tuning(&self) -> Tuning {
        if self.cfg.auto { self.rec.tuning.clone() } else { self.cfg.tuning.clone() }
    }

    fn refresh_recommendation(&mut self) {
        let e = self.cfg.engine;
        self.rec = tune::recommend(&self.hw, OS, e == engine::Engine::Makita && self.cfg.last_failed(e));
    }

    fn proton(&self) -> Option<hw::Proton> {
        if let Some(chosen) = &self.cfg.proton
            && let Some(p) = self.hw.protons.iter().find(|p| &p.dir == chosen)
        {
            return Some(p.clone());
        }
        self.hw.protons.first().cloned()
    }

    /// RAZDA4A: the preset this start uses.
    fn razda4a_preset(&self) -> Option<&engine::Preset> {
        self.pick_preset(&self.presets, &self.cfg.razda4a.preset)
    }

    fn auto_fork_tuning(&self, preset: &str) -> Option<tune::ForkTuning> {
        (self.cfg.auto_fork_tuning && preset.is_empty()).then(|| tune::recommend_fork(&self.hw))
    }

    fn pick_preset<'a>(&self, presets: &'a [engine::Preset], chosen: &str) -> Option<&'a engine::Preset> {
        let prefer_safe = self.auto_fork_tuning(chosen).map_or_else(
            || self.hw.gpu().is_some_and(|gpu| (1..14 * hw::GB).contains(&gpu.vram)),
            |auto| auto.prefer_safe || self.cfg.last_failed(self.cfg.engine),
        );
        engine::pick(presets, chosen, prefer_safe)
    }

    fn set_engine(&mut self, e: engine::Engine) {
        if self.job.is_some() || !self.dirs.has(e) {
            return;
        }
        self.cfg.engine = e;
        self.cfg.save(&self.dirs);
        self.dirs = self.dirs.with_engine(e);
        self.advanced.switched_engine();
        self.quick_overlay = quick::Overlay::detect(&self.dirs.victory_exe());
        self.quick_menu_open = false;
        self.quick_notice = None;
        self.fork_presets = if matches!(e, engine::Engine::Fork(_)) {
            engine::presets_in(&self.dirs.engine_dir())
        } else {
            Vec::new()
        };
        self.message = None;
        self.refresh_recommendation();
        self.refresh();
    }

    fn selected_fork(&self) -> Option<&forks::Installed> {
        self.forks.iter().find(|f| f.engine == self.cfg.engine)
    }

    fn in_game_shortcut(&self) -> bool {
        self.quick_overlay.available && (!self.quick_overlay.configurable_shortcut || self.cfg.quick_shortcut)
    }

    fn build_fork(&mut self, source: forks::Source) {
        if self.job.is_some() || self.fork_job.is_some() || matches!(self.updater, Updater::Installing(_)) {
            return;
        }
        self.fork_notice = Some((Level::Info, "Starting build…".into()));
        self.fork_job = Some(forks::start(source, self.dirs.clone()));
    }

    fn poll_fork(&mut self) {
        let Some(job) = &self.fork_job else { return };
        let result = loop {
            match job.rx.try_recv() {
                Ok(forks::Message::Phase(text)) => self.fork_notice = Some((Level::Info, text.into())),
                Ok(forks::Message::Done(result)) => break result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => break Err("The fork builder stopped. See the build log.".into()),
            }
        };
        self.fork_job = None;
        self.fork_notice = Some(match result {
            Ok(id) => {
                self.forks = forks::list(&self.dirs.state);
                self.set_engine(id);
                let name = self.selected_fork().map(|fork| fork.source.name()).unwrap_or("Victory");
                let unavailable = [
                    (!self.quick_overlay.configurable_controls, "saved-controls switch"),
                    (!self.quick_overlay.configurable_shortcut, "in-game shortcut switch"),
                ]
                .into_iter()
                .filter_map(|(missing, feature)| missing.then_some(feature))
                .collect::<Vec<_>>();
                if unavailable.is_empty() {
                    (Level::Good, format!("{name} is built and selected."))
                } else {
                    (Level::Warn, format!("{name} is built and selected. This branch does not support: {}. See the build log.", unavailable.join(", ")))
                }
            }
            Err(error) => (Level::Warn, error),
        });
    }

    fn launch(&self) -> Option<Launch> {
        let dump = self.dump.as_ref().ok()?.clone();
        let plan = self.launch_settings()?;
        Some(Launch {
            dirs: self.dirs.clone(),
            dump,
            settings: plan.vars,
            preset: plan.preset,
            proton: self.proton(),
            offline: self.tuning().offline,
            gamescope: self.cfg.gamescope,
            gamescope_display: self.hw.monitor.filter(|_| plan.window_limit == tune::WindowLimit::Display),
            console: plan.console,
        })
    }

    fn launch_settings(&self) -> Option<LaunchSettings> {
        if !self.dirs.has(self.cfg.engine) {
            return None;
        }
        let t = self.tuning();
        let defaults = forks::Choices::default();
        let window_limit = match self.cfg.engine {
            engine::Engine::Makita => self.cfg.makita_window_limit,
            engine::Engine::Razda4a => self.cfg.razda4a.window_limit,
            engine::Engine::Fork(id) => self.cfg.forks.get(&id).unwrap_or(&defaults).window,
        };
        let (mut settings, console, preset, safe) = match self.cfg.engine {
            engine::Engine::Makita => {
                let mut settings = tune::settings(&t, OS);
                window_limit.apply(&mut settings);
                (settings, None, if t.safe { "Safe Mode" } else { "Fast" }.to_owned(), t.safe)
            }
            engine::Engine::Razda4a => {
                let p = self.razda4a_preset()?;
                let auto = self.auto_fork_tuning(&self.cfg.razda4a.preset);
                (engine::settings(p, &self.cfg.razda4a, auto), p.console.clone(), p.title.clone(), p.is_safe())
            }
            engine::Engine::Fork(id) => {
                let choice = self.cfg.forks.get(&id).unwrap_or(&defaults);
                let f = &self.selected_fork()?.features;
                let preset = self.pick_preset(&self.fork_presets, &choice.preset);
                let mut settings = preset.map(|p| p.settings.clone()).unwrap_or_default();
                let safe = preset.is_some_and(|p| p.is_safe());
                if let Some(auto) = self.auto_fork_tuning(&choice.preset) {
                    auto.apply(&mut settings, f.window, f.output, safe);
                }
                if f.pipelines {
                    tune::apply(&mut settings, vec![("VICTORY_PIPELINE_BOOK".into(), Some("1".into()))]);
                }
                if f.window {
                    window_limit.apply(&mut settings);
                }
                if let Some(output) = choice.output.filter(|_| f.output) {
                    tune::apply(&mut settings, vec![("VICTORY_OUTPUT".into(), Some(tune::size_text(output)))]);
                }
                (settings, preset.and_then(|p| p.console.clone()), preset.map_or("Branch defaults", |p| &p.title).to_owned(), safe)
            }
        };
        tune::linux_defaults(&self.hw, OS, safe, &mut settings);
        if let Ok(text) = std::fs::read_to_string(self.dirs.settings_ini()) {
            tune::apply(&mut settings, tune::user_settings(&text));
        }
        if self.quick_overlay.configurable_shortcut {
            let value = if self.cfg.quick_shortcut { "1" } else { "0" };
            tune::apply(&mut settings, vec![(quick::SHORTCUT_ENV.into(), Some(value.into()))]);
        }
        if self.quick_overlay.configurable_controls {
            let value = if self.cfg.custom_controls { "1" } else { "0" };
            tune::apply(&mut settings, vec![(quick::CONTROLS_ENV.into(), Some(value.into()))]);
        }
        let razda_presets = self.cfg.engine == engine::Engine::Razda4a
            || matches!(self.cfg.engine, engine::Engine::Fork(_)) && !self.fork_presets.is_empty();
        let console = if razda_presets {
            engine::apply_platform_settings(engine::Engine::Razda4a, OS, &mut settings);
            engine::razda_console(console, &mut settings)
        } else {
            console
        };
        Some(LaunchSettings { vars: settings, console, preset, window_limit })
    }

    fn refresh(&mut self) {
        self.status = self.launch().as_ref().map(|launch| jobs::status(launch, self.cfg.full_warm)).unwrap_or_default();
    }

    fn set_dump(&mut self) {
        let text = self.dump_text.trim();
        self.dump = if text.is_empty() { Err("Choose the folder of your game dump.".into()) } else { game::find_dump(text.as_ref()) };
        self.dump_version = self.dump.as_ref().ok().and_then(|d| game::dump_version(d));
        if let Ok(d) = &self.dump
            && self.cfg.dump.as_ref() != Some(d)
        {
            self.cfg.dump = Some(d.clone());
            self.cfg.save(&self.dirs);
        }
        self.refresh();
    }

    fn browse(&mut self) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(sys::pick_folder("Choose the folder of your game dump (it holds game_scarlett_master.exe)"));
        });
        self.picker = Some(rx);
    }

    fn say(&mut self, line: String) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    fn take_lock(&mut self) -> bool {
        let file = File::options().create(true).truncate(false).write(true).open(&self.dirs.lock);
        match file.map(|f| f.try_lock().map(|_| f)) {
            Ok(Ok(f)) => {
                self.lock = Some(f);
                true
            }
            Ok(Err(_)) => {
                self.message = Some((Level::Warn, "The game is already running (another launch holds the GPU). Close it first.".into()));
                false
            }
            Err(e) => {
                self.message = Some((Level::Warn, format!("{}: {e}", self.dirs.lock.display())));
                false
            }
        }
    }

    fn report_system(&self, launch: Option<&Launch>) -> String {
        diagnostics::system(&self.dirs, &self.hw, launch, self.dump_version.as_deref(), &self.status)
    }

    fn export_report(&mut self) {
        let launch = self.launch();
        match self.reports.export(&self.dirs.logs, &self.report_system(launch.as_ref())) {
            Ok(path) => {
                self.exported_report = Some(path);
                self.export_error = None;
            }
            Err(error) => self.export_error = Some(format!("Could not save the report. {error}")),
        }
    }

    fn report_blocked(&mut self, reason: &'static str) {
        if let Some(report) = &mut self.reports.active {
            report.outcome = Some(reason);
            self.reports.finish(&self.dirs.logs);
        }
    }

    fn prompts_plan(&self) -> Result<prompts::Plan, String> {
        let dump = self.dump.as_ref().map_err(|_| "Choose a valid dump on the Play page first.")?;
        prompts::Plan::new(&self.dirs, dump)
    }

    fn apply_prompts(&mut self) {
        if self.prompts_job.is_some() || matches!(self.updater, Updater::Installing(_)) {
            return;
        }
        match self.prompts_plan() {
            Ok(plan) if plan.ready().is_some() => self.enable_prompts(),
            Ok(plan) => {
                self.prompts_job = Some(plan.start());
                self.prompts_notice = Some((Level::Info, "Preparing the prompt patch…".into()));
            }
            Err(error) => self.prompts_notice = Some((Level::Warn, error)),
        }
    }

    fn enable_prompts(&mut self) {
        self.cfg.pc_prompts = true;
        self.cfg.save(&self.dirs);
        self.prompts_notice = None;
    }

    fn revert_prompts(&mut self) {
        self.cfg.pc_prompts = false;
        self.cfg.save(&self.dirs);
        self.prompts_notice = None;
    }

    fn poll_prompts(&mut self) {
        let Some(job) = &self.prompts_job else { return };
        loop {
            match job.try_recv() {
                Ok(prompts::Message::Progress(text)) => self.prompts_notice = Some((Level::Info, text.into())),
                Ok(prompts::Message::Finished(result)) => {
                    self.prompts_job = None;
                    match result {
                        Ok(path) if self.prompts_plan().ok().and_then(|plan| plan.ready()) == Some(path.clone()) => self.enable_prompts(),
                        Ok(_) => self.prompts_notice = Some((Level::Warn, "The dump or bindings changed. Apply again for the current setup.".into())),
                        Err(error) => self.prompts_notice = Some((Level::Warn, error)),
                    }
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prompts_job = None;
                    self.prompts_notice = Some((Level::Warn, "The prompt patch stopped before finishing. Apply again to retry.".into()));
                    break;
                }
            }
        }
    }

    fn begin(&mut self, tasks: Vec<Task>, mode: Mode) {
        if self.job.is_some() || self.fork_job.is_some() || matches!(self.updater, Updater::Installing(_)) {
            return;
        }
        if !self.dirs.has(self.cfg.engine) {
            self.message = Some((Level::Info, "Build a Victory fork on the Forks page first.".into()));
            return;
        }
        let launch = self.launch();
        let starts_game = tasks.contains(&Task::Play) || mode == Mode::Quick;
        let prompt_mirror = if starts_game && self.cfg.pc_prompts {
            self.prompts_plan().ok().and_then(|plan| plan.ready())
        } else {
            None
        };
        if starts_game {
            let mut snapshot = self.report_system(launch.as_ref());
            snapshot.push_str(if prompt_mirror.is_some() { "Button prompts: PC (on-foot keys)\n" } else { "Button prompts: Xbox\n" });
            self.reports.active = Some(Report::new(mode, snapshot));
        }
        if mode != Mode::Play && !self.hw.cpu.avx2 {
            self.report_blocked("CPU lacks AVX2");
            self.message = Some((Level::Stop, "This processor lacks AVX2, which the game requires.".into()));
            return;
        }
        if mode != Mode::Play && cfg!(target_os = "linux") && self.hw.gpus.is_empty() {
            self.report_blocked("No Vulkan graphics adapter detected");
            self.message = Some((Level::Stop, "Vulkan did not report a hardware graphics adapter.".into()));
            return;
        }
        let Some(launch) = launch else {
            if self.dump.is_ok() && self.cfg.engine == engine::Engine::Razda4a {
                self.report_blocked("RAZDA4A presets missing");
                self.message = Some((Level::Stop, "RAZDA4A XEN's start presets are missing from razda4a/. Reinstall, or choose Makita on the Play page.".into()));
                return;
            }
            self.report_blocked("Game folder missing or incomplete");
            self.message = Some((Level::Warn, "Choose your dump folder first.".into()));
            return;
        };
        if cfg!(not(windows)) && launch.proton.is_none() {
            self.report_blocked("Proton unavailable");
            self.message = Some((Level::Stop, "No usable Proton runtime. Reinstall the Linux package or select a compatible Steam Proton installation.".into()));
            return;
        }
        if !self.take_lock() {
            self.report_blocked("Could not acquire the game's launch lock");
            return;
        }
        self.message = None;
        self.results.clear();
        self.progress = None;
        self.recording = None;
        if starts_game && self.cfg.pc_prompts && prompt_mirror.is_none() {
            self.say("Using Xbox prompts. Open Tweaks to build PC prompts for the current dump and bindings.".into());
        }
        if tasks.contains(&Task::Play) && self.in_game_shortcut() {
            self.say("Press F6 in the game to open quick settings.".into());
        }
        self.cfg.save(&self.dirs);
        if tasks.contains(&Task::Play) && mode == Mode::Play && self.cfg.backup_before_play {
            // Small (a few MB at most), and skipped when nothing changed since the last one.
            match saves::back_up(&self.dirs.data, &saves::Manager::root(&self.dirs.state), "Before playing", true) {
                Ok(Some(_)) => self.say("Saves backed up before playing.".into()),
                Ok(None) => {}
                Err(error) => self.say(format!("Could not back up saves before playing: {error}")),
            }
            self.saves.loaded = false;
        }
        let plan = jobs::Plan {
            launch,
            tasks,
            shader_jobs: self.rec.shader_jobs,
            warm_jobs: self.rec.warm_jobs,
            full_warm: self.cfg.full_warm,
            mode,
            prompt_mirror,
        };
        self.job = Some(jobs::start(plan));
    }

    fn warm_up(&mut self, all: bool) {
        self.refresh();
        let mut tasks = jobs::due(&self.status);
        if all {
            for (t, available) in [
                (Task::Shaders, self.status.shaders_supported),
                (Task::Pipelines, self.status.pipelines_supported && self.status.has_pipelines()),
            ] {
                if available && !tasks.contains(&t) {
                    tasks.push(t);
                }
            }
        }
        self.begin(tasks, Mode::Play);
    }

    fn play(&mut self) {
        self.refresh();
        let mut tasks = if self.cfg.warm_before_play { jobs::due(&self.status) } else { vec![Task::CheckFiles] };
        tasks.push(Task::Play);
        self.begin(tasks, Mode::Play);
    }

    fn benchmark(&mut self, mode: Mode) {
        // ship/build.sh marks a RAZDA4A build made without its diagnostics:
        // it logs no frames, so a benchmark would only wait for them.
        if self.dirs.build_id().lines().any(|l| l.trim() == "diagnostics off") {
            self.message = Some((Level::Warn, "Benchmarks require a build with frame diagnostics.".into()));
            return;
        }
        self.refresh();
        let mut tasks = jobs::due(&self.status);
        tasks.push(if mode == Mode::Quick { Task::Startup } else { Task::Play });
        self.begin(tasks, mode);
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let mut finished = None;
        let mut lines = Vec::new();
        while let Ok(msg) = job.rx.try_recv() {
            match msg {
                Msg::Line(l) => {
                    if let Some(report) = &mut self.reports.active {
                        report.line(&l);
                    }
                    lines.push(l);
                }
                Msg::Progress { label, done, total } => self.progress = Some((label, done, total)),
                Msg::Start(t) => {
                    self.current = Some(t);
                    self.progress = None;
                    lines.push(format!("== {}", t.name()));
                    if t == Task::Play && self.cfg.close_when_started {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                }
                Msg::End(t, r, elapsed) => {
                    if let Some(report) = &mut self.reports.active {
                        report.steps.push((t, elapsed, r.is_ok()));
                        if let Err(error) = &r {
                            report.line(error);
                        }
                    }
                    if let Err(e) = &r {
                        lines.push(format!("{}: {e}", t.name()));
                    }
                    self.results.push((t, r));
                }
                Msg::FirstFrame(elapsed) => {
                    if let Some(report) = &mut self.reports.active {
                        report.first_frame = Some(elapsed);
                    }
                }
                Msg::Recording(capture) => {
                    self.recording = None;
                    if let Some(report) = &mut self.reports.active {
                        report.capture = Some(capture);
                        diagnostics::Reports::save(&self.dirs.logs, report);
                    }
                }
                Msg::Finished { ok, game, presented } => finished = Some((ok, game, presented)),
            }
        }
        let cancelled = job.cancelled();
        let engine = job.engine;
        let quick = job.mode == Mode::Quick;
        for l in lines {
            self.say(l);
        }
        if let Some((ok, game, presented)) = finished {
            if let Some(report) = &mut self.reports.active {
                report.exit_code = game;
                report.outcome = Some(match (ok, cancelled, quick) {
                    (_, true, _) => "Stopped by the player",
                    (true, _, true) => "First frame confirmed",
                    (true, _, false) if report.steps.iter().any(|(_, _, passed)| !passed) => "Game exited normally after a warm-up step failed",
                    (true, _, false) => "Game exited normally",
                    _ => "Failed",
                });
                self.reports.finish(&self.dirs.logs);
            }
            self.job = None;
            self.lock = None;
            self.current = None;
            self.progress = None;
            if game.is_some() && self.controls.as_ref().is_some_and(|editor| editor.as_ref().is_ok_and(|editor| !editor.dirty())) {
                self.controls = None;
            }
            if !quick && self.cfg.remember_game_exit(engine, game, cancelled, presented) {
                self.cfg.save(&self.dirs);
                self.refresh_recommendation();
            }
            if self.results.iter().any(|(t, _)| *t == Task::FastWine) {
                self.hw.protons = hw::find_protons(&self.dirs.app);
            }
            self.message = Some(match (ok, cancelled, game) {
                (_, true, _) => (Level::Info, "Stopped.".into()),
                (true, _, _) if quick => (Level::Good, "Quick benchmark complete.".into()),
                (false, _, _) if quick => (Level::Warn, "Quick benchmark ended early. See Benchmarks or Log for details.".into()),
                (true, _, Some(_)) => (Level::Good, "The game ended normally.".into()),
                (true, _, None) if self.results.iter().all(|(task, _)| *task == Task::CheckFiles) =>
                    (Level::Good, "No warm-up steps are due.".into()),
                (true, _, None) => (Level::Good, "Warm-up done.".into()),
                (false, _, Some(_)) => {
                    let recovery = if engine == engine::Engine::Makita && self.cfg.auto {
                        " Safe Mode will be used for the next Makita start."
                    } else {
                        ""
                    };
                    (Level::Warn, format!("The game ended with an error.{recovery} Log: {}", self.dirs.logs.join("last-run.log").display()))
                }
                (false, _, None) => (Level::Warn, "A step failed. See Log for details.".into()),
            });
            self.refresh();
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
    }

    fn poll_update(&mut self) {
        let channel = update::channel();
        match std::mem::take(&mut self.updater) {
            Updater::Idle | Updater::Off => {
                let due = self.last_check.is_none_or(|t| t.elapsed() > RECHECK);
                self.updater = match channel {
                    None => Updater::Off,
                    Some(_) if !due => Updater::Idle,
                    Some((url, key)) => {
                        self.last_check = Some(Instant::now());
                        let app = self.dirs.app.clone();
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = tx.send(update::check(&app, url, key));
                        });
                        Updater::Checking(rx)
                    }
                };
            }
            Updater::Checking(rx) => {
                self.updater = match rx.try_recv() {
                    Ok(Ok(Some(m))) => Updater::Available(m),
                    Ok(Ok(None)) => {
                        self.update_note = format!("Up to date ({}).", self.dirs.version());
                        Updater::Idle
                    }
                    Ok(Err(e)) => {
                        self.update_note = format!("Update check failed: {e}");
                        Updater::Idle
                    }
                    Err(mpsc::TryRecvError::Empty) => Updater::Checking(rx),
                    Err(_) => Updater::Idle,
                };
            }
            Updater::Available(m) => {
                if self.cfg.auto_update && self.job.is_none() && self.prompts_job.is_none() && self.fork_job.is_none() {
                    self.updater = Updater::Available(m);
                    self.install_update();
                } else {
                    self.updater = Updater::Available(m);
                }
            }
            Updater::Installing(rx) => match rx.try_recv() {
                Ok(Ok(())) => {
                    self.cfg.save(&self.dirs);
                    update::restart();
                }
                Ok(Err(e)) => {
                    self.update_note = format!("Update failed: {e}");
                    self.last_check = Some(Instant::now());
                    self.updater = Updater::Idle;
                }
                Err(mpsc::TryRecvError::Empty) => self.updater = Updater::Installing(rx),
                Err(_) => self.updater = Updater::Idle,
            },
        }
    }

    fn install_update(&mut self) {
        let Updater::Available(m) = &self.updater else { return };
        let m = m.clone();
        let Some((url, _)) = update::channel() else { return };
        if self.job.is_some() || self.prompts_job.is_some() || self.fork_job.is_some() || !self.take_lock() {
            return;
        }
        let app = self.dirs.app.clone();
        let lock = self.lock.take();
        self.update_note = format!("Installing {}...", m.version);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _lock = lock;
            let _ = tx.send(update::install(&app, url, &m, &|_| {}));
        });
        self.updater = Updater::Installing(rx);
    }
}

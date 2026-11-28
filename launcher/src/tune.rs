//! The settings the game is started with, and the ones this PC should get.
//!
//! Legacy Makita uses the measured launch profiles. Source forks keep their
//! own presets, with hardware-based defaults for supported settings.

use crate::hw::{GB, Hardware};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
}

pub const OS: Os = if cfg!(windows) { Os::Windows } else { Os::Linux };

/// A launcher override of the window cap supplied by Auto or the engine preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowLimit {
    #[default]
    Default,
    Display,
    Size((u32, u32)),
}

impl WindowLimit {
    pub fn parse(value: &str) -> Self {
        if value == "display" {
            Self::Display
        } else {
            parse_size(value).map_or(Self::Default, Self::Size)
        }
    }

    pub fn setting(self) -> String {
        match self {
            Self::Default => String::new(),
            Self::Display => "display".to_owned(),
            Self::Size(size) => size_text(size),
        }
    }

    pub fn apply(self, settings: &mut Vec<(String, String)>) {
        let value = match self {
            Self::Default => return,
            Self::Display => None,
            Self::Size(size) => Some(size_text(size)),
        };
        apply(settings, vec![("VICTORY_WINDOW_MAX".into(), value)]);
    }
}

pub fn parse_size(value: &str) -> Option<(u32, u32)> {
    let (w, h) = value.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<i32>().ok()?, h.trim().parse::<i32>().ok()?);
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

pub fn size_text((w, h): (u32, u32)) -> String {
    format!("{w}x{h}")
}

/// What the player can change. `Default` is the plain `play.ps1` start.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    /// `play.ps1 -Safe`: without the newer, faster ways.
    pub safe: bool,
    /// The title's ray-traced indirect light (about a third slower).
    pub ray_tracing: bool,
    pub show_fps: bool,
    /// `VICTORY_WINDOW_MAX`; `None` = the monitor.
    pub window_max: Option<(u32, u32)>,
    /// `VICTORY_WINDOWS_BAR_MB`: title windows in card memory the CPU maps.
    pub bar_mb: u32,
    /// `VICTORY_CARD_BUFFERS_MIN_KB`: 0 = the build's own (1 MiB).
    pub card_buffers_min_kb: u32,
    /// `VICTORY_PIPELINE_PRELOAD`: warmed pipelines made before the title starts.
    pub preload_pipelines: bool,
    pub preload_limit: u32,
    /// `VICTORY_TEXTURE_PRELOAD_MS`: extra upload time for early texture queues.
    pub texture_preload_ms: u32,
    /// `VICTORY_FRAME_INTERVAL_US=16667`: menus at 60 instead of 30.
    /// Whatever the title ties to its interval runs faster too.
    pub menus_60: bool,
    /// Linux: the game without network (as the fork's Linux script).
    pub offline: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            safe: false,
            ray_tracing: false,
            show_fps: true,
            window_max: None,
            bar_mb: 0,
            card_buffers_min_kb: 0,
            preload_pipelines: false,
            preload_limit: 2048,
            texture_preload_ms: 0,
            menus_60: false,
            offline: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Good,
    Info,
    Warn,
    /// The game cannot run like this.
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub level: Level,
    pub text: String,
}

fn note(notes: &mut Vec<Note>, level: Level, text: impl Into<String>) {
    notes.push(Note { level, text: text.into() });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    High,
    Medium,
    Low,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::High => "High",
            Tier::Medium => "Medium",
            Tier::Low => "Low",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Recommendation {
    pub tier: Tier,
    pub tuning: Tuning,
    pub notes: Vec<Note>,
    /// Workers for `victory shaders` and `victory warm`.
    pub shader_jobs: usize,
    pub warm_jobs: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForkTuning {
    pub prefer_safe: bool,
    output: Option<(u32, u32)>,
    window: Option<(u32, u32)>,
    pipeline_workers: Option<usize>,
}

pub fn recommend_fork(hw: &Hardware) -> ForkTuning {
    let ram = hw.memory.ram;
    let commit = ram.saturating_add(hw.memory.swap);
    let threads = hw.cpu.threads.max(1);
    let memory_constrained = ram > 0 && (ram < 24 * GB || commit < 48 * GB);
    let prefer_safe = memory_constrained || hw.gpu().is_some_and(|gpu| {
        !gpu.discrete || !gpu.mesh_shaders || gpu.vram < 14 * GB
    });
    let cap = hw.gpu().map(|gpu| {
        if prefer_safe || threads < 8 {
            (1280, 720)
        } else if gpu.vram < 16 * GB || threads < 12 {
            (1664, 936)
        } else {
            (1920, 1080)
        }
    });
    let monitor = hw.monitor.filter(|&(w, h)| w > 0 && h > 0);
    let window = cap.map(|(w, h)| monitor.map_or((w, h), |(mw, mh)| (w.min(mw), h.min(mh))));
    let output = window.and_then(|(w, h)| crate::quick::OUTPUTS.into_iter().find(|&(ow, oh)| ow <= w && oh <= h));
    let pipeline_workers = (ram > 0).then(|| (threads / 4).min((ram / (6 * GB)) as usize).clamp(1, 8));
    ForkTuning { prefer_safe, output, window, pipeline_workers }
}

impl ForkTuning {
    pub fn apply(self, settings: &mut Vec<(String, String)>, window_supported: bool, output_supported: bool, safe_preset: bool) {
        let get = |key| settings.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str());
        let mut changes = Vec::new();
        let mut set = |key: &str, value: String| changes.push((key.to_owned(), Some(value)));
        if let Some(window) = self.window.filter(|_| window_supported) {
            set("VICTORY_WINDOW_MAX", size_text(window));
        }
        // The game's FidelityFX path is verified at 1080p. The 4K profile
        // owns its output and console choice. Scale the window independently.
        if let Some(output) = self.output.filter(|_| output_supported)
            && !get("VICTORY_FSR_4K").is_some_and(|value| crate::engine::Fsr4k::parse(value).is_some())
        {
            let pc_fsr = get("VICTORY_FSR_PC") == Some("1") && get("VICTORY_UPSCALER") != Some("6");
            set("VICTORY_OUTPUT", size_text(if pc_fsr { crate::quick::FSR4_OUTPUT } else { output }));
        }
        if let Some(workers) = self.pipeline_workers
            && let Some(preset) = get("VICTORY_PIPELINE_WORKERS").and_then(|value| value.parse::<usize>().ok())
        {
            let workers = if safe_preset { preset.clamp(1, workers) } else { workers };
            set("VICTORY_PIPELINE_WORKERS", workers.to_string());
        }
        // Hardware alone does not establish enough sustained render FPS for
        // interpolation. Saved graphics settings still take precedence.
        for key in ["VICTORY_FIDELITYFX_FRAMEGEN", "VICTORY_BVH_BUILDER"] {
            if get(key).is_some() {
                set(key, "0".into());
            }
        }
        apply(settings, changes);
    }
}

/// The cap on the window by card class; never above the monitor.
fn window_for(tier: Tier, monitor: Option<(u32, u32)>) -> (u32, u32) {
    let cap = match tier {
        // The 7900 XTX is GPU-bound at 1080p already (HANDOFF: ~118 ms busy).
        Tier::High => (1920, 1080),
        Tier::Medium => (1600, 900),
        Tier::Low => (1280, 720),
    };
    match monitor {
        Some((w, h)) if w > 0 && h > 0 && (w < cap.0 || h < cap.1) => (w.min(cap.0), h.min(cap.1)),
        _ => cap,
    }
}

pub fn recommend(hw: &Hardware, os: Os, last_run_failed: bool) -> Recommendation {
    let mut notes = Vec::new();
    let mut t = Tuning::default();
    let ram_gb = hw.memory.ram / GB;
    let total_gb = (hw.memory.ram + hw.memory.swap) / GB;

    if !hw.cpu.avx2 {
        note(&mut notes, Level::Stop, "This processor has no AVX2, which the game needs.");
    }
    // Measured: 40-46 GB of private memory in 3D.
    if total_gb < 52 {
        let fix = match os {
            Os::Windows => "let Windows manage a page file of 32 GB or more",
            Os::Linux => "add swap so memory + swap is 64 GB or more",
        };
        note(
            &mut notes,
            Level::Warn,
            format!("The game has used 40-46 GB of memory; this PC has {ram_gb} GB + {} GB {}. Close other programs and {fix}.",
                hw.memory.swap / GB, if os == Os::Windows { "page file" } else { "swap" }),
        );
    } else if ram_gb < 48 {
        note(&mut notes, Level::Info, format!("{ram_gb} GB of memory: the game will use swap/page file. 64 GB is recommended."));
    } else {
        note(&mut notes, Level::Good, format!("{ram_gb} GB of memory."));
    }

    let tier = match hw.gpu() {
        None => {
            note(
                &mut notes,
                Level::Warn,
                format!("No graphics card could be read ({}). Using medium settings.",
                    hw.gpu_problem.as_deref().unwrap_or("unknown")),
            );
            Tier::Medium
        }
        Some(g) => {
            let vram_gb = (g.vram + GB / 2) / GB;
            if !g.mesh_shaders {
                note(&mut notes, Level::Warn,
                    format!("{} has no mesh shaders (VK_EXT_mesh_shader); the game draws with them. Update the driver, or the card is too old.", g.name));
            }
            if !g.discrete {
                note(&mut notes, Level::Warn, format!("{} is an integrated graphics chip; the game needs a discrete card.", g.name));
            }
            if g.vendor != 0x1002 {
                note(&mut notes, Level::Info, format!("Tuned on a Radeon RX 7900 XTX; {} cards are not measured yet.", g.vendor_name()));
            }
            if vram_gb >= 16 {
                Tier::High
            } else if vram_gb >= 10 {
                Tier::Medium
            } else {
                note(&mut notes, Level::Warn, format!("{vram_gb} GB of graphics memory; 12 GB or more is recommended."));
                Tier::Low
            }
        }
    };
    t.window_max = Some(window_for(tier, hw.monitor));

    if let Some(g) = hw.gpu() {
        // Linux, measured on the 7900 XTX: steady scene 8.4 -> 9.7 fps.
        // Needs card memory the CPU maps (Resizable BAR) and room for it.
        if g.resizable_bar() && tier != Tier::Low {
            if os == Os::Linux {
                // A quarter of the card, in whole GB (24 GB -> the measured 6144).
                let quarter_mb = ((g.vram + GB / 2) / GB * 256) as u32;
                t.bar_mb = quarter_mb.min(6144).min((g.bar >> 20) as u32 / 2);
                t.card_buffers_min_kb = 64;
            }
            note(&mut notes, Level::Good, "Resizable BAR is on.");
        } else if !g.resizable_bar() {
            note(&mut notes, Level::Warn,
                "Resizable BAR (Smart Access Memory) is off: turn it on in the BIOS (Above 4G decoding + Re-Size BAR). Every frame moves hundreds of MB over the bus.");
        }
        if g.ray_tracing {
            note(&mut notes, Level::Info, "Ray tracing is available (lit interiors, about a third slower). Off by default.");
        }
    }

    if let Some(link) = hw.link {
        let text = format!("Graphics card link: PCIe {}.0 x{} ({:.1} GB/s).", link.generation(), link.width, link.gbps());
        if link.gbps() < 10.0 {
            note(&mut notes, Level::Warn,
                format!("{text} The fork moves ~300 MB per frame; put the card in the top (processor) x16 slot."));
        } else {
            note(&mut notes, Level::Good, text);
        }
    }

    // Startup: pipelines warmed earlier made before the first frame, and
    // early texture queues given more time. Fewer missing draws at the start;
    // no change in steady FPS was measured. They need memory to spare.
    t.preload_pipelines = tier != Tier::Low;
    t.preload_limit = if ram_gb >= 48 { 4096 } else { 2048 };
    t.texture_preload_ms = match (tier, ram_gb >= 24) {
        (Tier::High, true) => 12000,
        (Tier::Medium, true) => 6000,
        _ => 0,
    };

    if os == Os::Linux {
        match hw.protons.first() {
            None => note(&mut notes, Level::Stop, "No Proton found. Install \"Proton 11.0\" from Steam (Library > Tools)."),
            Some(p) if p.fast => note(&mut notes, Level::Good, format!("Proton: {} with the faster wineserver.", p.version)),
            Some(p) => note(&mut notes, Level::Info, format!(
                "Proton: {}. Warm-up can set up the faster wineserver (pages map ~20x faster: less pop-in).", p.version)),
        }
    }

    if last_run_failed {
        t.safe = true;
        note(&mut notes, Level::Warn, "The last session ended with an error, so Safe mode is on. Turn it off once it runs.");
    }

    let threads = hw.cpu.threads.max(1);
    let shader_jobs = threads.min((ram_gb as usize / 3).max(1)).min(if os == Os::Linux { 8 } else { threads }).max(1);
    let warm_jobs = match os {
        // Several workers lose most of vkd3d-proton's own cache (a little more
        // work in the game), but Mesa's keeps what they make: 8 took a fifth
        // of one worker's time.
        Os::Linux => (threads / 2).min(ram_gb as usize / 3).clamp(1, 8),
        Os::Windows => (threads * 2 / 3).min((ram_gb.saturating_sub(16) / 3) as usize).max(1),
    };
    notes.sort_by(|a, b| b.level.cmp(&a.level));
    Recommendation { tier, tuning: t, notes, shader_jobs, warm_jobs }
}

/// `scripts/play.ps1`: what every start sets.
pub const BASE: &[(&str, &str)] = &[
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    ("VICTORY_INDIRECT_BATCH", "2"),
    ("VICTORY_MAP_THREADS", "1"),
    ("VICTORY_TITLE_PRIORITIES", "0"),
    ("VICTORY_CARD_AWAKE", "1"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_AMBIENT", "0.8"),
    ("VICTORY_D3D12_DRED", "light"),
];
/// `play.ps1` without `-Safe`.
pub const FAST: &[(&str, &str)] = &[("VICTORY_THIN", "1"), ("VICTORY_JOIN_PARTS", "8"), ("VICTORY_UPLOAD_AHEAD", "1")];
/// `play.ps1 -Safe`.
pub const SAFE: &[(&str, &str)] = &[("VICTORY_UNDER_WIDE", "0"), ("VICTORY_LAND_ECHO", "0")];
/// `play.ps1 -RayTracing`.
pub const RAY_TRACING: &[(&str, &str)] = &[("VICTORY_BVH_BUILDER", "1")];

/// The `VICTORY_*` settings of a start.
pub fn settings(t: &Tuning, os: Os) -> Vec<(String, String)> {
    let mut all: Vec<(&str, String)> = BASE
        .iter()
        .filter(|(k, _)| os == Os::Windows || *k != "VICTORY_D3D12_DRED")
        .map(|(k, v)| (*k, v.to_string()))
        .collect();
    let mut add = |list: &[(&'static str, &str)]| all.extend(list.iter().map(|(k, v)| (*k, v.to_string())));
    add(if t.safe { SAFE } else { FAST });
    if t.ray_tracing {
        add(RAY_TRACING);
    }
    // Written down while playing, so that `warm --used` can make them ahead.
    all.push(("VICTORY_PIPELINE_BOOK", "1".into()));
    if os == Os::Linux {
        // Wine's memory query (run/play_victory_7900xtx.sh).
        all.push(("VICTORY_COMMITTED_QUERY", "1".into()));
    }
    if t.show_fps {
        all.push(("VICTORY_FPS", "1".into()));
    }
    if let Some((w, h)) = t.window_max {
        all.push(("VICTORY_WINDOW_MAX", format!("{w}x{h}")));
    }
    if t.bar_mb > 0 {
        all.push(("VICTORY_WINDOWS_BAR_MB", t.bar_mb.to_string()));
    }
    if t.card_buffers_min_kb > 0 {
        all.push(("VICTORY_CARD_BUFFERS_MIN_KB", t.card_buffers_min_kb.to_string()));
    }
    if t.preload_pipelines {
        all.push(("VICTORY_PIPELINE_PRELOAD", "1".into()));
        all.push(("VICTORY_PIPELINE_PRELOAD_LIMIT", t.preload_limit.clamp(1, 8192).to_string()));
    }
    if t.texture_preload_ms > 0 {
        all.push(("VICTORY_TEXTURE_PRELOAD_MS", t.texture_preload_ms.min(30000).to_string()));
    }
    if t.menus_60 {
        all.push(("VICTORY_FRAME_INTERVAL_US", "16667".into()));
    }
    all.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// What Linux starts with instead of a preset's Windows values. The player's
/// own settings go over these, so this comes before them.
pub fn linux_defaults(hw: &Hardware, os: Os, safe: bool, settings: &mut Vec<(String, String)>) {
    if os != Os::Linux {
        return;
    }
    let value = |name: &str| settings.iter().find(|(n, _)| n == name).map(|(_, v)| v.trim().to_owned());
    let mut changes = Vec::new();
    // RADV has no queue for transfers alone: vkd3d-proton gives D3D12's copy
    // queues the few compute queues this keeps busy. The compute queue faults
    // seen on Navi 31 came with it on (not shown to be its doing).
    if hw.gpu().is_some_and(|g| g.vendor == 0x1002) && value("VICTORY_CARD_AWAKE").is_some_and(|v| v != "0") {
        changes.push(("VICTORY_CARD_AWAKE".to_owned(), Some("0".to_owned())));
    }
    // The presets' 4 to 6 threads are for 6 cores; 4 were busy all frame on 16.
    // Only raised, and left alone where the build chooses. Wine's memory guards
    // slow down with more threads, hence the limit.
    let threads = (hw.cpu.threads * 5 / 16).min(10);
    if !safe
        && value("VICTORY_THIN").as_deref() == Some("1")
        && value("VICTORY_THIN_THREADS").and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n < threads)
    {
        changes.push(("VICTORY_THIN_THREADS".to_owned(), Some(threads.to_string())));
    }
    apply(settings, changes);
}

/// `settings.ini`: `VICTORY_NAME=value` lines. `None` removes a setting.
pub fn user_settings(text: &str) -> Vec<(String, Option<String>)> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let (name, value) = line.split_once('=')?;
            let (name, value) = (name.trim().to_ascii_uppercase(), value.trim());
            name.starts_with("VICTORY_").then(|| (name, (!value.is_empty()).then(|| value.to_owned())))
        })
        .collect()
}

pub fn apply(settings: &mut Vec<(String, String)>, changes: Vec<(String, Option<String>)>) {
    for (name, value) in changes {
        settings.retain(|(n, _)| *n != name);
        if let Some(value) = value {
            settings.push((name, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{Cpu, Gpu, Link, Memory, Proton};

    fn get<'a>(s: &'a [(String, String)], name: &str) -> Option<&'a str> {
        s.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn window_limit_overrides_the_cap_without_changing_the_render_output() {
        let mut settings = vec![("VICTORY_WINDOW_MAX".into(), "1920x1080".into()), ("VICTORY_OUTPUT".into(), "1280x720".into())];
        WindowLimit::Default.apply(&mut settings);
        assert_eq!(get(&settings, "VICTORY_WINDOW_MAX"), Some("1920x1080"));
        WindowLimit::parse("1600X900").apply(&mut settings);
        assert_eq!(get(&settings, "VICTORY_WINDOW_MAX"), Some("1600x900"));
        WindowLimit::Display.apply(&mut settings);
        assert_eq!(get(&settings, "VICTORY_WINDOW_MAX"), None);
        assert_eq!(get(&settings, "VICTORY_OUTPUT"), Some("1280x720"));
        assert_eq!(WindowLimit::parse("0x900"), WindowLimit::Default);
    }

    fn pc(vram_gb: u64, bar_gb: u64, ram_gb: u64, swap_gb: u64) -> Hardware {
        Hardware {
            cpu: Cpu { name: "x".into(), threads: 32, avx2: true },
            memory: Memory { ram: ram_gb * GB, swap: swap_gb * GB, available: ram_gb * GB / 2 },
            gpus: vec![Gpu {
                name: "Radeon".into(),
                vendor: 0x1002,
                device: 0x744c,
                discrete: true,
                vram: vram_gb * GB,
                bar: bar_gb * GB,
                mesh_shaders: true,
                ray_tracing: true,
                ..Default::default()
            }],
            monitor: Some((2560, 1440)),
            protons: vec![Proton { dir: "/p".into(), version: "proton-11.0-3".into(), fast: true, bundled: false }],
            ..Default::default()
        }
    }

    #[test]
    fn the_measured_card_gets_the_measured_linux_settings() {
        let r = recommend(&pc(24, 24, 64, 0), Os::Linux, false);
        assert_eq!(r.tier, Tier::High);
        assert_eq!(r.tuning.bar_mb, 6144);
        assert_eq!(r.tuning.card_buffers_min_kb, 64);
        assert_eq!(r.tuning.window_max, Some((1920, 1080)));
        assert!(r.tuning.preload_pipelines && !r.tuning.safe && !r.tuning.ray_tracing);
        assert_eq!(r.warm_jobs, 8);
        assert!(r.notes.iter().all(|n| n.level < Level::Warn), "{:?}", r.notes);
    }

    #[test]
    fn linux_warm_up_workers_follow_threads_and_memory() {
        let mut hw = pc(24, 24, 12, 64);
        assert_eq!(recommend(&hw, Os::Linux, false).warm_jobs, 4);
        hw.cpu.threads = 4;
        assert_eq!(recommend(&hw, Os::Linux, false).warm_jobs, 2);
        hw.cpu.threads = 1;
        assert_eq!(recommend(&hw, Os::Linux, false).warm_jobs, 1);
    }

    #[test]
    fn fork_tuning_uses_vram_commit_threads_and_display() {
        let mut hw = pc(24, 24, 32, 32);
        let auto = recommend_fork(&hw);
        assert!(!auto.prefer_safe);
        assert_eq!(auto.output, Some((1920, 1080)));
        assert_eq!(auto.pipeline_workers, Some(5));

        hw.monitor = Some((1366, 768));
        let auto = recommend_fork(&hw);
        assert_eq!(auto.output, Some((1280, 720)));
        assert_eq!(auto.window, Some((1366, 768)));

        hw.monitor = None;
        hw.gpus[0].vram = 15 * GB;
        assert_eq!(recommend_fork(&hw).output, Some((1664, 936)));
        hw.gpus[0].vram = 12 * GB;
        assert!(recommend_fork(&hw).prefer_safe);

        hw.gpus[0].vram = 24 * GB;
        hw.cpu.threads = 8;
        hw.memory.swap = 0;
        let auto = recommend_fork(&hw);
        assert!(auto.prefer_safe);
        assert_eq!(auto.output, Some((1280, 720)));
        assert_eq!(auto.pipeline_workers, Some(2));
        hw.gpus.clear();
        assert_eq!(recommend_fork(&hw).output, None);
    }

    #[test]
    fn fork_tuning_respects_supported_options_and_explicit_overrides() {
        let mut hw = pc(8, 0, 16, 48);
        hw.cpu.threads = 8;
        let auto = recommend_fork(&hw);
        let mut settings = Vec::new();
        auto.apply(&mut settings, false, false, true);
        assert!(settings.is_empty());
        apply(&mut settings, user_settings(
            "VICTORY_FSR_PC=1\nVICTORY_FIDELITYFX_FRAMEGEN=1\nVICTORY_BVH_BUILDER=1\nVICTORY_PIPELINE_WORKERS=4\n",
        ));
        auto.apply(&mut settings, true, true, true);
        assert_eq!(get(&settings, "VICTORY_OUTPUT"), Some("1920x1080"));
        assert_eq!(get(&settings, "VICTORY_WINDOW_MAX"), Some("1280x720"));
        assert_eq!(get(&settings, "VICTORY_PIPELINE_WORKERS"), Some("2"));
        assert_eq!(get(&settings, "VICTORY_FIDELITYFX_FRAMEGEN"), Some("0"));
        assert_eq!(get(&settings, "VICTORY_BVH_BUILDER"), Some("0"));
        apply(&mut settings, user_settings("VICTORY_OUTPUT=2560x1440\nVICTORY_FIDELITYFX_FRAMEGEN=1\n"));
        assert_eq!(get(&settings, "VICTORY_OUTPUT"), Some("2560x1440"));
        assert_eq!(get(&settings, "VICTORY_FIDELITYFX_FRAMEGEN"), Some("1"));
        apply(&mut settings, user_settings("VICTORY_FSR_4K=balanced\n"));
        auto.apply(&mut settings, true, true, true);
        assert_eq!(get(&settings, "VICTORY_OUTPUT"), Some("2560x1440"));
    }

    #[test]
    fn windows_keeps_play_ps1_bus_settings() {
        let r = recommend(&pc(24, 24, 64, 0), Os::Windows, false);
        assert_eq!((r.tuning.bar_mb, r.tuning.card_buffers_min_kb), (0, 0));
        assert!(r.warm_jobs > 1);
    }

    #[test]
    fn small_cards_and_no_bar_scale_down() {
        let r = recommend(&pc(8, 0, 32, 32), Os::Linux, false);
        assert_eq!(r.tier, Tier::Low);
        assert_eq!(r.tuning.window_max, Some((1280, 720)));
        assert_eq!(r.tuning.bar_mb, 0);
        assert!(!r.tuning.preload_pipelines);
        assert!(r.notes.iter().any(|n| n.text.contains("Resizable BAR")));
        let mut small_screen = pc(16, 16, 64, 0);
        small_screen.monitor = Some((1366, 768));
        assert_eq!(recommend(&small_screen, Os::Linux, false).tuning.window_max, Some((1366, 768)));
    }

    #[test]
    fn memory_slow_links_and_missing_pieces_are_told() {
        let mut hw = pc(16, 16, 32, 8);
        hw.link = Some(Link { width: 4, max_width: 16, speed: 8.0, max_speed: 16.0 });
        hw.protons.clear();
        hw.cpu.avx2 = false;
        let r = recommend(&hw, Os::Linux, true);
        assert!(r.tuning.safe);
        let text: Vec<_> = r.notes.iter().map(|n| (n.level, n.text.as_str())).collect();
        assert_eq!(r.notes[0].level, Level::Stop);
        assert!(text.iter().any(|(_, t)| t.contains("x4")));
        assert!(text.iter().any(|(_, t)| t.contains("40-46 GB")));
        assert!(text.iter().any(|(_, t)| t.contains("No Proton")));
    }

    #[test]
    fn settings_follow_the_tuning() {
        let mut t = Tuning::default();
        let s = settings(&t, Os::Windows);
        assert_eq!(get(&s, "VICTORY_THIN"), Some("1"));
        assert_eq!(get(&s, "VICTORY_D3D12_DRED"), Some("light"));
        assert_eq!(get(&s, "VICTORY_PIPELINE_PRELOAD"), None);
        t.safe = true;
        t.ray_tracing = true;
        t.window_max = Some((1600, 900));
        t.preload_pipelines = true;
        let s = settings(&t, Os::Linux);
        assert_eq!(get(&s, "VICTORY_THIN"), None);
        assert_eq!(get(&s, "VICTORY_UNDER_WIDE"), Some("0"));
        assert_eq!(get(&s, "VICTORY_BVH_BUILDER"), Some("1"));
        assert_eq!(get(&s, "VICTORY_WINDOW_MAX"), Some("1600x900"));
        assert_eq!(get(&s, "VICTORY_D3D12_DRED"), None);
        assert_eq!(get(&s, "VICTORY_COMMITTED_QUERY"), Some("1"));
        assert_eq!(get(&s, "VICTORY_PIPELINE_PRELOAD_LIMIT"), Some("2048"));
    }

    #[test]
    fn linux_defaults_replace_preset_values_but_not_the_players() {
        let preset = || {
            user_settings("VICTORY_CARD_AWAKE=1\nVICTORY_THIN=1\nVICTORY_THIN_THREADS=4\n")
                .into_iter()
                .filter_map(|(n, v)| Some((n, v?)))
                .collect::<Vec<_>>()
        };
        let run = |hw: &Hardware, os, safe, mut s: Vec<(String, String)>| {
            linux_defaults(hw, os, safe, &mut s);
            s
        };
        let mut hw = pc(24, 24, 32, 32);
        let s = run(&hw, Os::Linux, false, preset());
        assert_eq!(get(&s, "VICTORY_CARD_AWAKE"), Some("0"));
        assert_eq!(get(&s, "VICTORY_THIN_THREADS"), Some("10"));
        assert_eq!(s.len(), 3);
        // The player's file comes after.
        let mut mine = s;
        apply(&mut mine, user_settings("VICTORY_CARD_AWAKE=1\nVICTORY_THIN_THREADS=6\n"));
        assert_eq!((get(&mine, "VICTORY_CARD_AWAKE"), get(&mine, "VICTORY_THIN_THREADS")), (Some("1"), Some("6")));
        // Windows as it was; Safe keeps its threads.
        assert_eq!(run(&hw, Os::Windows, false, preset()), preset());
        let s = run(&hw, Os::Linux, true, preset());
        assert_eq!((get(&s, "VICTORY_CARD_AWAKE"), get(&s, "VICTORY_THIN_THREADS")), (Some("0"), Some("4")));
        // Nothing is added, and more threads are not taken away.
        assert!(run(&hw, Os::Linux, false, Vec::new()).is_empty());
        let mut more = preset();
        apply(&mut more, vec![("VICTORY_THIN_THREADS".into(), Some("14".into()))]);
        assert_eq!(get(&run(&hw, Os::Linux, false, more), "VICTORY_THIN_THREADS"), Some("14"));
        let mut off = preset();
        apply(&mut off, vec![("VICTORY_THIN".into(), Some("0".into()))]);
        assert_eq!(get(&run(&hw, Os::Linux, false, off), "VICTORY_THIN_THREADS"), Some("4"));
        for (threads, want) in [(8, "4"), (12, "4"), (16, "5"), (24, "7"), (64, "10")] {
            hw.cpu.threads = threads;
            assert_eq!(get(&run(&hw, Os::Linux, false, preset()), "VICTORY_THIN_THREADS"), Some(want), "{threads}");
        }
        // Only AMD was looked at.
        hw.gpus[0].vendor = 0x10de;
        assert_eq!(get(&run(&hw, Os::Linux, false, preset()), "VICTORY_CARD_AWAKE"), Some("1"));
    }

    #[test]
    fn user_settings_replace_and_remove() {
        let mut s = settings(&Tuning::default(), Os::Windows);
        apply(&mut s, user_settings("\u{feff}# VICTORY_THIN=7\r\nvictory_ambient = 0.5\r\nVICTORY_THIN=\r\nPATH=x\r\n"));
        assert_eq!(get(&s, "VICTORY_AMBIENT"), Some("0.5"));
        assert_eq!(get(&s, "VICTORY_THIN"), None);
        assert_eq!(get(&s, "PATH"), None);
    }

    /// The settings of `scripts/play.ps1` in the tree being shipped
    /// (`PLAY_PS1=...`, set by ship/build.sh).
    #[test]
    fn settings_match_play_ps1() {
        let Ok(path) = std::env::var("PLAY_PS1") else { return };
        let script = std::fs::read_to_string(path).unwrap();
        for (name, value) in BASE.iter().chain(FAST).chain(SAFE).chain(RAY_TRACING) {
            assert!(script.contains(&format!("{name} = '{value}'")), "play.ps1 does not set {name}={value}");
        }
        let ours = BASE.len() + FAST.len() + SAFE.len() + RAY_TRACING.len();
        let parts: Vec<&str> = script.split(" = '").collect();
        let theirs = parts[..parts.len() - 1]
            .iter()
            .filter(|before| before.rsplit([' ', '.', '{', '\n']).next().is_some_and(|n| n.starts_with("VICTORY_")))
            .count();
        assert_eq!(theirs, ours, "play.ps1 sets something the launcher does not know");
    }
}

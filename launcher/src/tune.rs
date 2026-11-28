//! The settings the game is started with, and the ones this PC should get.
//!
//! Every value here is one the fork was measured with (scripts/play.ps1,
//! run/play_victory_7900xtx.sh and the HANDOFF notes); the launcher only
//! chooses between them by what the hardware is.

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

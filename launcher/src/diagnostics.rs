//! Benchmark measurements and the shareable report. Raw game output stays local.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::game::{Dirs, Launch};
use crate::hw::{GB, Hardware};
use crate::jobs::{Status, Task};
use crate::tune;

pub const RECORD_DELAY: Duration = Duration::from_secs(5);
pub const RECORD_DURATION: Duration = Duration::from_secs(60);
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Quick,
    Gameplay,
    Play,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Quick => "Quick benchmark",
            Self::Gameplay => "Gameplay recording",
            Self::Play => "Play session",
        }
    }

    fn cache_name(self) -> &'static str {
        match self {
            Self::Quick => ".latest-quick-report.txt",
            Self::Gameplay => ".latest-gameplay-report.txt",
            Self::Play => ".latest-play-report.txt",
        }
    }
}

/// The shipped diagnostics runtime logs this event only after a successful Present.
/// Use its UTC timestamp for intervals so pipe buffering cannot create false stutters.
pub fn frame_timestamp(line: &str) -> Option<f64> {
    let (time, event) = line.split_once(' ')?;
    let event = event
        .trim_start()
        .strip_prefix("DEBUG victory_gpu::frame: present token=")?;
    event.trim().parse::<u64>().ok()?;
    let (_, clock) = time.split_once('T')?;
    let mut parts = clock.strip_suffix('Z')?.split(':');
    let hours: u8 = parts.next()?.parse().ok()?;
    let minutes: u8 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    (parts.next().is_none() && hours < 24 && minutes < 60 && (0.0..60.0).contains(&seconds))
        .then_some(f64::from(hours) * 3600.0 + f64::from(minutes) * 60.0 + seconds)
}

#[derive(Debug)]
pub struct TimedCapture {
    start: Instant,
    previous: Option<f64>,
    frames: usize,
    intervals: Vec<f64>,
}

impl TimedCapture {
    pub fn new(start: Instant) -> Self {
        Self {
            start,
            previous: None,
            frames: 0,
            intervals: Vec::new(),
        }
    }

    pub fn frame(&mut self, now: Instant, timestamp: f64) {
        if now < self.start || self.due(now) {
            return;
        }
        self.frames += 1;
        if let Some(previous) = self.previous.replace(timestamp) {
            let mut seconds = timestamp - previous;
            if seconds < -43200.0 {
                seconds += 86400.0;
            }
            if seconds > 0.0 && seconds <= RECORD_DURATION.as_secs_f64() {
                self.intervals.push(seconds * 1000.0);
            }
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        now >= self.start + RECORD_DURATION
    }

    pub fn finish(mut self, now: Instant) -> Capture {
        let elapsed = now.saturating_duration_since(self.start).min(RECORD_DURATION);
        self.intervals.sort_by(f64::total_cmp);
        let samples = self.intervals.len();
        let frame_times = (samples > 0).then(|| {
            let p95 = self.intervals[(samples * 95).div_ceil(100) - 1];
            let median = (self.intervals[(samples - 1) / 2] + self.intervals[samples / 2]) / 2.0;
            let stutters = self
                .intervals
                .iter()
                .filter(|&&ms| ms >= 50.0 && ms >= median * 2.0)
                .count();
            (p95, stutters)
        });
        Capture {
            elapsed,
            frames: self.frames,
            samples,
            frame_times,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub elapsed: Duration,
    pub frames: usize,
    samples: usize,
    frame_times: Option<(f64, usize)>,
}

impl Capture {
    pub fn summary(&self) -> String {
        let seconds = self.elapsed.as_secs_f64();
        if self.elapsed.is_zero() {
            return "Recording ended during the countdown.".into();
        }
        let state = if self.elapsed < RECORD_DURATION {
            "partial recording"
        } else {
            "recorded"
        };
        let mut text = format!(
            "{seconds:.1} s {state} · {} frames · {:.2} average FPS",
            self.frames,
            self.frames as f64 / seconds
        );
        if let Some((p95, stutters)) = self.frame_times {
            let _ = write!(text, " · {p95:.2} ms p95 · {stutters} stutters");
        }
        text
    }
}

pub struct Report {
    mode: Mode,
    system: String,
    pub first_frame: Option<Duration>,
    pub capture: Option<Capture>,
    pub steps: Vec<(Task, Duration, bool)>,
    pub outcome: Option<&'static str>,
    pub exit_code: Option<i32>,
    diagnostics: BTreeSet<&'static str>,
}

impl Report {
    pub fn new(mode: Mode, system: String) -> Self {
        Self {
            mode,
            system,
            first_frame: None,
            capture: None,
            steps: Vec::new(),
            outcome: None,
            exit_code: None,
            diagnostics: BTreeSet::new(),
        }
    }

    pub fn line(&mut self, line: &str) {
        classify(&mut self.diagnostics, line);
    }

    fn write(&self, text: &mut String) {
        let _ = writeln!(text, "\n[{}]\n{}", self.mode.name(), self.system.trim_end());
        let _ = writeln!(text, "Outcome: {}", self.outcome.unwrap_or("In progress"));
        if let Some(code) = self.exit_code {
            let _ = writeln!(text, "Game exit code: {code}");
        }
        for (task, duration, ok) in &self.steps {
            let result = if *ok { "passed" } else { "failed or interrupted" };
            let _ = writeln!(text, "{}: {result} ({:.2} s)", task.name(), duration.as_secs_f64());
        }
        if let Some(first) = self.first_frame {
            let _ = writeln!(
                text,
                "Time from process start to first successful present: {:.2} s",
                first.as_secs_f64()
            );
        }
        if let Some(capture) = &self.capture {
            let _ = writeln!(text, "{}\nFrame-time samples: {}", capture.summary(), capture.samples);
            let _ = writeln!(
                text,
                "Stutter threshold: at least 50 ms and at least twice the median frame time."
            );
        }
        for diagnostic in &self.diagnostics {
            let _ = writeln!(text, "Diagnostic: {diagnostic}");
        }
    }
}

#[derive(Default)]
pub struct Reports {
    pub active: Option<Report>,
    pub quick: Option<Report>,
    pub gameplay: Option<Report>,
    play: Option<Report>,
}

impl Reports {
    pub fn finish(&mut self, logs: &Path) {
        if let Some(report) = self.active.take() {
            Self::save(logs, &report);
            let recent = match report.mode {
                Mode::Quick => &mut self.quick,
                Mode::Gameplay => &mut self.gameplay,
                Mode::Play => &mut self.play,
            };
            *recent = Some(report);
        }
    }

    pub fn save(logs: &Path, report: &Report) {
        let mut text = String::new();
        report.write(&mut text);
        let path = logs.join(report.mode.cache_name());
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        if fs::write(&temporary, text)
            .and_then(|_| fs::rename(&temporary, path))
            .is_err()
        {
            let _ = fs::remove_file(temporary);
        }
    }

    pub fn active_mode(&self) -> Option<Mode> {
        self.active.as_ref().map(|report| report.mode)
    }

    pub fn export(&self, logs: &Path, current: &str) -> std::io::Result<PathBuf> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut text = format!(
            "Makita Launcher diagnostics (format 1)\nExport time (Unix seconds): {}\n",
            now.as_secs()
        );
        let mut has_play_report = false;
        for (mode, last) in [
            (Mode::Quick, &self.quick),
            (Mode::Gameplay, &self.gameplay),
            (Mode::Play, &self.play),
        ] {
            if let Some(report) = self
                .active
                .as_ref()
                .filter(|report| report.mode == mode)
                .or(last.as_ref())
            {
                report.write(&mut text);
                has_play_report |= mode != Mode::Quick;
            } else if let Ok(saved) = fs::read_to_string(logs.join(mode.cache_name())) {
                text.push_str(&saved);
                has_play_report |= mode != Mode::Quick;
            }
        }
        if !has_play_report {
            let mut diagnostics = BTreeSet::new();
            if let Ok(mut file) = File::open(logs.join("last-run.log")) {
                const LIMIT: u64 = 192 * 1024;
                let mut bytes = Vec::new();
                if file
                    .metadata()
                    .and_then(|metadata| file.seek(SeekFrom::Start(metadata.len().saturating_sub(LIMIT))))
                    .is_ok()
                    && file.take(LIMIT).read_to_end(&mut bytes).is_ok()
                {
                    for line in String::from_utf8_lossy(&bytes).lines() {
                        classify(&mut diagnostics, line);
                    }
                }
            }
            if !diagnostics.is_empty() {
                text.push_str("\n[Diagnostics from last-run.log]\n");
                for diagnostic in diagnostics {
                    let _ = writeln!(text, "Diagnostic: {diagnostic}");
                }
            }
        }
        let _ = write!(text, "\n[Current launcher and system]\n{current}");
        fs::create_dir_all(logs)?;
        let path = logs.join(format!(
            "victory-report-{}-{:09}-{}.log",
            now.as_secs(),
            now.subsec_nanos(),
            std::process::id()
        ));
        let mut file = File::options().create_new(true).write(true).open(&path)?;
        if let Err(error) = file.write_all(text.as_bytes()) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok(path)
    }
}

fn classify(diagnostics: &mut BTreeSet<&'static str>, line: &str) {
    let line = line.to_ascii_lowercase();
    for (pattern, label) in [
        ("dxgi_error_device_removed", "DXGI device removed"),
        ("0x887a0005", "DXGI device removed"),
        ("dxgi_error_device_hung", "DXGI device hung"),
        ("0x887a0006", "DXGI device hung"),
        ("vk_error_device_lost", "Vulkan device lost"),
        ("out of memory", "Out of memory"),
        ("vk_error_out_of_device_memory", "Out of GPU memory"),
        ("vk_error_out_of_host_memory", "Out of host memory"),
        ("access violation", "Access violation"),
        ("0xc0000005", "Access violation"),
        ("failed to create pipeline", "Pipeline creation failed"),
        ("shader compilation failed", "Shader compilation failed"),
        ("swap chain did not present", "Swap chain did not present a frame"),
        ("cannot start", "Could not start the process"),
        ("reinstall", "Launcher could not find a required runtime file"),
        (
            "gamescope closed before",
            "Gamescope closed before receiving a game exit code",
        ),
        (
            "first successful present",
            "Startup stopped before a successful frame was confirmed",
        ),
    ] {
        if line.contains(pattern) {
            diagnostics.insert(label);
        }
    }
    for (name, label) in [
        (
            "game_scarlett_master.exe",
            "Game executable missing, empty or unreadable",
        ),
        ("microsoftgame.config", "Game manifest missing, empty or unreadable"),
        ("shaders.rpf", "Shader archive missing, empty or unreadable"),
        ("common.rpf", "Common archive missing, empty or unreadable"),
    ] {
        if line.split_once(name).is_some_and(|(_, suffix)| {
            suffix.starts_with(" is missing") || suffix.starts_with(" is empty") || suffix.starts_with(':')
        }) {
            diagnostics.insert(label);
        }
    }
}

pub fn system(
    dirs: &Dirs,
    hw: &Hardware,
    launch: Option<&Launch>,
    dump_version: Option<&str>,
    status: &Status,
) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "OS: {} {}\nLauncher: {}\nRelease: {}\nEngine: {}\nRuntime build: {}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        env!("CARGO_PKG_VERSION"),
        safe_field(&dirs.version()),
        dirs.engine.name(),
        runtime_build(&dirs.build_id())
    );
    let _ = writeln!(
        text,
        "Title build: {}\nCPU: {} ({} threads, AVX2 {})\nRAM: {:.1} GiB, {:.1} GiB available; swap/page file {:.1} GiB",
        safe_field(dump_version.unwrap_or("unknown")),
        safe_field(&hw.cpu.name),
        hw.cpu.threads,
        hw.cpu.avx2,
        gib(hw.memory.ram),
        gib(hw.memory.available),
        gib(hw.memory.swap)
    );
    let _ = writeln!(text, "Vulkan graphics adapters detected: {}", hw.gpus.len());
    if let Some(problem) = &hw.gpu_problem {
        let reason = if problem.starts_with("no Vulkan driver found") {
            "Vulkan loader unavailable"
        } else if problem.starts_with("Vulkan did not start") {
            "Vulkan instance creation failed"
        } else {
            "No hardware Vulkan adapter reported"
        };
        let _ = writeln!(text, "Vulkan probe: {reason}");
    }
    for gpu in &hw.gpus {
        let _ = writeln!(
            text,
            "  {} ({:04x}:{:04x}), {:.1} GiB VRAM, driver {}, mesh shaders {}, ray tracing {}, ReBAR {}",
            safe_field(&gpu.name),
            gpu.vendor,
            gpu.device,
            gib(gpu.vram),
            safe_field(&gpu.driver),
            gpu.mesh_shaders,
            gpu.ray_tracing,
            gpu.resizable_bar()
        );
    }
    if let Some((w, h)) = hw.monitor {
        let _ = writeln!(text, "Monitor: {w}x{h}");
    }
    if let Some(link) = hw.link {
        let _ = writeln!(
            text,
            "PCIe: Gen {} x{} ({:.1} GB/s)",
            link.generation(),
            link.width,
            link.gbps()
        );
    }
    if let Some(launch) = launch {
        let _ = writeln!(
            text,
            "Proton: {}\nGamescope: {}\nOffline setting: {}\nPreset: {}\nConsole: {}",
            launch
                .proton
                .as_ref()
                .map(|p| safe_field(&p.version))
                .unwrap_or_else(|| "none".into()),
            launch.gamescope,
            launch.offline,
            safe_field(&launch.preset),
            launch.console.as_deref().map_or("default".into(), safe_field),
        );
        let _ = writeln!(
            text,
            "Warm-up markers: shader ready {}, pipeline ready {}, recorded pipelines {}",
            status.shaders_ready, status.pipelines_ready, status.recorded
        );
        text.push_str("Shareable launch settings:\n");
        let settings: BTreeSet<_> = launch
            .settings
            .iter()
            .filter(|(name, value)| share_setting(name, value))
            .collect();
        let hidden = launch.settings.len() - settings.len();
        for (name, value) in settings {
            let _ = writeln!(text, "  {name}={value}");
        }
        let _ = writeln!(text, "Other overrides omitted: {hidden}");
    }
    text
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / GB as f64
}

fn safe_field(value: &str) -> String {
    // The structured fields are machine capabilities and version strings. Reject path-like
    // values outright, and keep arbitrary control characters out of the report.
    if value.trim().is_empty() || value.contains(['/', '\\', '@', '\r', '\n']) {
        return "unavailable".into();
    }
    value.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn runtime_build(build: &str) -> String {
    let fingerprint = |key, length| {
        build.lines().find_map(|line| {
            let (name, rest) = line.split_once(' ')?;
            let hash = rest.split_whitespace().next()?;
            (name == key && hash.len() == length && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
        })
    };
    match (fingerprint("content", 16), fingerprint("commit", 40)) {
        (Some(content), Some(commit)) => format!("{content} (commit {commit})"),
        (Some(content), None) => content.into(),
        (None, Some(commit)) => commit.into(),
        (None, None) => safe_field(build),
    }
}

fn share_setting(name: &str, value: &str) -> bool {
    let known = [tune::BASE, tune::FAST, tune::SAFE, tune::RAY_TRACING]
        .iter()
        .any(|group| group.iter().any(|(key, _)| *key == name))
        || matches!(
            name,
            "VICTORY_PIPELINE_BOOK"
                | "VICTORY_COMMITTED_QUERY"
                | "VICTORY_FPS"
                | "VICTORY_WINDOW_MAX"
                | "VICTORY_WINDOWS_BAR_MB"
                | "VICTORY_CARD_BUFFERS_MIN_KB"
                | "VICTORY_PIPELINE_PRELOAD"
                | "VICTORY_PIPELINE_PRELOAD_LIMIT"
                | "VICTORY_TEXTURE_PRELOAD_MS"
                | "VICTORY_FRAME_INTERVAL_US"
                | "VICTORY_FRAME_INTERVAL_MS"
                | "VICTORY_FILE_PHYSICAL"
                | "VICTORY_ALLOW_TEARING"
                | "VICTORY_VSYNC"
                | "VICTORY_SUBMIT_FRAMES"
                | "VICTORY_FSR_PC"
                | "VICTORY_FSR_4K"
                | "VICTORY_OUTPUT"
                | "VICTORY_FIDELITYFX_FRAMEGEN"
                | "VICTORY_FRAMEGEN_HUDLESS"
                | "VICTORY_VRAM_MODE"
        );
    known
        && value.len() <= 24
        && (value.parse::<f64>().is_ok_and(f64::is_finite)
            || (matches!(name, "VICTORY_WINDOW_MAX" | "VICTORY_OUTPUT") && tune::parse_size(value).is_some())
            || (name == "VICTORY_D3D12_DRED" && matches!(value, "off" | "light" | "full"))
            || (name == "VICTORY_FILE_PHYSICAL" && value == "auto")
            || (name == "VICTORY_FSR_4K" && crate::engine::Fsr4k::parse(value).is_some())
            || (name == "VICTORY_VRAM_MODE" && matches!(value, "auto" | "legacy" | "8gb" | "12gb" | "16gb" | "24gb"))
            || matches!(value, "true" | "false" | "on" | "off"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_includes_razda_pacing_and_memory_modes_without_paths() {
        assert!(share_setting("VICTORY_FILE_PHYSICAL", "0"));
        assert!(share_setting("VICTORY_FILE_PHYSICAL", "auto"));
        assert!(!share_setting("VICTORY_FILE_PHYSICAL_DIR", "/home/person"));
        assert!(share_setting("VICTORY_ALLOW_TEARING", "1"));
        assert!(share_setting("VICTORY_FRAME_INTERVAL_MS", "16.667"));
    }

    #[test]
    fn only_successful_present_traces_are_frame_samples() {
        assert_eq!(
            frame_timestamp("2026-11-26T01:02:03.500000Z DEBUG victory_gpu::frame: present token=42"),
            Some(3723.5)
        );
        assert_eq!(
            frame_timestamp("2026-11-26T01:02:03Z  WARN victory_gpu::host: swap chain did not present the frame"),
            None
        );
        assert_eq!(
            frame_timestamp("2026-11-26T01:02:99Z DEBUG victory_gpu::frame: present token=42"),
            None
        );
        assert_eq!(
            frame_timestamp("2026-11-26T01:02:03Z DEBUG victory_gpu::frame: present token=invalid"),
            None
        );
    }

    #[test]
    fn capture_uses_event_timing_counts_stutters_and_handles_midnight() {
        let start = Instant::now() + RECORD_DELAY;
        let mut capture = TimedCapture::new(start);
        capture.frame(start - Duration::from_secs(1), 0.0);
        for (arrival_ms, trace) in [(1, 86399.99), (2, 0.01), (3, 0.03), (4, 0.13)] {
            capture.frame(start + Duration::from_millis(arrival_ms), trace);
        }
        capture.frame(start + RECORD_DURATION, 1.0);
        let result = capture.finish(start + RECORD_DURATION + Duration::from_secs(2));
        assert_eq!(result.elapsed, RECORD_DURATION);
        assert_eq!((result.frames, result.samples), (4, 3));
        let (p95, stutters) = result.frame_times.unwrap();
        assert!((p95 - 100.0).abs() < 0.001);
        assert_eq!(stutters, 1);
        assert!(TimedCapture::new(start).finish(start).summary().contains("countdown"));
        assert!(
            TimedCapture::new(start)
                .finish(start + Duration::from_secs(3))
                .summary()
                .contains("partial recording")
        );
    }

    #[test]
    fn report_contains_results_and_classifies_errors_without_exporting_raw_output() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let logs = std::env::temp_dir().join(format!("victory-report-test-{}-{now}", std::process::id()));
        fs::create_dir(&logs).unwrap();
        let raw = r"VK_ERROR_DEVICE_LOST at C:\Users\PrivateUser\game";
        fs::write(logs.join("last-run.log"), raw).unwrap();
        let mut report = Report::new(Mode::Quick, "Release: example".into());
        report.line("cannot start /home/privateuser/game");
        report.steps.push((Task::Startup, Duration::from_secs(1), false));
        report.outcome = Some("Failed");
        let mut reports = Reports {
            active: Some(report),
            ..Reports::default()
        };
        reports.finish(&logs);
        let path = Reports::default().export(&logs, "OS: test\n").unwrap();
        let result = fs::read_to_string(path).unwrap();
        fs::remove_dir_all(logs).unwrap();
        assert!(result.contains("Measure startup: failed or interrupted (1.00 s)"));
        assert!(result.contains("Vulkan device lost"));
        assert!(result.contains("Could not start the process"));
        assert!(!result.to_ascii_lowercase().contains("privateuser"));
        assert!(!share_setting("VICTORY_SHOW_AFTER", "/home/privateuser/game"));
        assert!(!share_setting("VICTORY_CUSTOM", "123"));
        assert!(share_setting("VICTORY_WINDOW_MAX", "1600x900"));
        assert_eq!(
            runtime_build("tree Example\ncontent   abcdef0123456789\n"),
            "abcdef0123456789"
        );
    }
}

//! What this PC is: processor, memory, graphics card (asked through
//! Vulkan, the same driver the game ends up on under Proton), and on Linux
//! the card's PCIe link and the Proton installations found.

use std::path::{Path, PathBuf};

pub const GB: u64 = 1 << 30;

#[derive(Clone, Debug, Default)]
pub struct Hardware {
    pub cpu: Cpu,
    pub memory: Memory,
    /// Best card first (discrete, then most memory).
    pub gpus: Vec<Gpu>,
    /// Why there is no card, when there is none.
    pub gpu_problem: Option<String>,
    /// The narrowest link between the card and the processor (Linux).
    pub link: Option<Link>,
    /// Logical pixels of the monitor the launcher is on.
    pub monitor: Option<(u32, u32)>,
    pub protons: Vec<Proton>,
}

impl Hardware {
    pub fn gpu(&self) -> Option<&Gpu> {
        self.gpus.first()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub name: String,
    pub threads: usize,
    pub avx2: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    pub ram: u64,
    /// Swap (Linux) or what the page file adds (Windows).
    pub swap: u64,
    pub available: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub discrete: bool,
    /// Largest heap in the card's own memory.
    pub vram: u64,
    /// Largest card memory the processor can map: about all of it with
    /// Resizable BAR / Smart Access Memory, 256 MiB without.
    pub bar: u64,
    pub driver: String,
    pub mesh_shaders: bool,
    pub ray_tracing: bool,
}

impl Gpu {
    pub fn vendor_name(&self) -> &'static str {
        match self.vendor {
            0x1002 => "AMD",
            0x10de => "NVIDIA",
            0x8086 => "Intel",
            _ => "other",
        }
    }
    pub fn resizable_bar(&self) -> bool {
        self.bar > GB
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub width: u32,
    pub max_width: u32,
    /// GT/s per lane.
    pub speed: f32,
    pub max_speed: f32,
}

impl Link {
    /// Usable GB/s one way (128b/130b coding from 8 GT/s on).
    pub fn gbps(&self) -> f32 {
        let per_lane = if self.speed >= 8.0 { self.speed * 128.0 / 130.0 } else { self.speed * 0.8 };
        per_lane * self.width as f32 / 8.0
    }
    pub fn generation(&self) -> u32 {
        match self.speed {
            s if s >= 63.0 => 6,
            s if s >= 31.0 => 5,
            s if s >= 15.0 => 4,
            s if s >= 7.0 => 3,
            s if s >= 4.0 => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Proton {
    pub dir: PathBuf,
    /// The `version` file's second word, e.g. `proton-11.0-3-x86_64`.
    pub version: String,
    /// This launcher's copy with the faster wineserver.
    pub fast: bool,
    pub bundled: bool,
}

impl Proton {
    pub fn label(&self) -> String {
        if self.bundled {
            format!("Makita Proton · {} (bundled)", self.version)
        } else if self.fast {
            format!("{} (faster wineserver)", self.version)
        } else {
            self.version.clone()
        }
    }
}

pub fn detect(app: &Path) -> Hardware {
    let (gpus, gpu_problem) = match vulkan_gpus() {
        Ok(g) if g.is_empty() => (g, Some("Vulkan found no graphics card".to_owned())),
        Ok(g) => (g, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let link = gpus.first().and_then(|g| pcie_link(g.vendor, g.device));
    Hardware {
        cpu: Cpu {
            name: cpu_name(),
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            avx2: avx2(),
        },
        memory: crate::sys::memory().unwrap_or_default(),
        gpus,
        gpu_problem,
        link,
        monitor: None,
        protons: find_protons(app),
    }
}

fn avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    return std::arch::is_x86_feature_detected!("avx2");
    #[allow(unreachable_code)]
    false
}

fn cpu_name() -> String {
    #[cfg(target_arch = "x86_64")]
    #[allow(unused_unsafe)]
    {
        use std::arch::x86_64::__cpuid;
        // SAFETY: cpuid exists on every x86_64 processor.
        let highest = unsafe { __cpuid(0x8000_0000) }.eax;
        if highest >= 0x8000_0004 {
            let mut bytes = Vec::with_capacity(48);
            for leaf in 0x8000_0002u32..=0x8000_0004 {
                // SAFETY: as above, a leaf the processor says it has.
                let r = unsafe { __cpuid(leaf) };
                for v in [r.eax, r.ebx, r.ecx, r.edx] {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            let name = String::from_utf8_lossy(&bytes);
            let name = name.trim_matches(char::from(0)).split_whitespace().collect::<Vec<_>>().join(" ");
            if !name.is_empty() {
                return name;
            }
        }
    }
    "unknown processor".to_owned()
}

fn cstr(bytes: Result<&std::ffi::CStr, std::ffi::FromBytesUntilNulError>) -> String {
    bytes.map(|c| c.to_string_lossy().into_owned()).unwrap_or_default()
}

fn vulkan_gpus() -> Result<Vec<Gpu>, String> {
    use ash::vk;
    // SAFETY: loads the system's Vulkan loader; nothing of it is kept
    // after the instance is destroyed below.
    let entry = unsafe { ash::Entry::load() }.map_err(|e| format!("no Vulkan driver found ({e})"))?;
    let app = vk::ApplicationInfo::default()
        .application_name(c"Makita Launcher")
        .api_version(vk::make_api_version(0, 1, 1, 0));
    let info = vk::InstanceCreateInfo::default().application_info(&app);
    // SAFETY: a valid create info; destroyed before returning.
    let instance = unsafe { entry.create_instance(&info, None) }.map_err(|e| format!("Vulkan did not start ({e})"))?;
    let mut gpus = Vec::new();
    // SAFETY: the instance is alive for every call in here.
    unsafe {
        for device in instance.enumerate_physical_devices().unwrap_or_default() {
            let props = instance.get_physical_device_properties(device);
            if props.device_type == vk::PhysicalDeviceType::CPU {
                continue;
            }
            let memory = instance.get_physical_device_memory_properties(device);
            let heaps = memory.memory_heaps_as_slice();
            let vram = heaps
                .iter()
                .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                .map(|h| h.size)
                .max()
                .unwrap_or(0);
            let mapped = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE;
            let bar = memory
                .memory_types_as_slice()
                .iter()
                .filter(|t| t.property_flags.contains(mapped))
                .filter_map(|t| heaps.get(t.heap_index as usize))
                .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                .map(|h| h.size)
                .max()
                .unwrap_or(0);
            let extensions: Vec<String> = instance
                .enumerate_device_extension_properties(device)
                .unwrap_or_default()
                .iter()
                .map(|e| cstr(e.extension_name_as_c_str()))
                .collect();
            let has = |name: &str| extensions.iter().any(|e| e == name);
            let api = (vk::api_version_major(props.api_version), vk::api_version_minor(props.api_version));
            let mut driver = String::new();
            if api >= (1, 2) {
                let mut d = vk::PhysicalDeviceDriverProperties::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut d);
                instance.get_physical_device_properties2(device, &mut p2);
                driver = format!("{} {}", cstr(d.driver_name_as_c_str()), cstr(d.driver_info_as_c_str()));
            }
            gpus.push(Gpu {
                name: cstr(props.device_name_as_c_str()),
                vendor: props.vendor_id,
                device: props.device_id,
                discrete: props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU,
                vram,
                bar,
                driver: driver.trim().to_owned(),
                mesh_shaders: has("VK_EXT_mesh_shader"),
                ray_tracing: has("VK_KHR_ray_query") && has("VK_KHR_acceleration_structure"),
            });
        }
        instance.destroy_instance(None);
    }
    gpus.sort_by_key(|g| (!g.discrete, std::cmp::Reverse(g.vram)));
    // The same card seen through two drivers (e.g. RADV and AMDVLK).
    gpus.dedup_by(|a, b| a.vendor == b.vendor && a.device == b.device);
    Ok(gpus)
}

/// The narrowest link from the card up to the processor. AMD cards report
/// their own internal switch at full speed; the slot is further up.
fn pcie_link(vendor: u32, device: u32) -> Option<Link> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let hex = |p: &Path| -> Option<u32> {
        let t = std::fs::read_to_string(p).ok()?;
        u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok()
    };
    let card = std::fs::read_dir("/sys/class/drm").ok()?.filter_map(Result::ok).find_map(|e| {
        let dev = e.path().join("device");
        (hex(&dev.join("vendor")) == Some(vendor) && hex(&dev.join("device")) == Some(device))
            .then(|| std::fs::canonicalize(dev).ok())
            .flatten()
    })?;
    let read = |p: &Path, f: &str| std::fs::read_to_string(p.join(f)).ok();
    let speed = |s: Option<String>| -> Option<f32> { s?.split_whitespace().next()?.parse().ok() };
    let mut best: Option<Link> = None;
    let mut at = card.as_path();
    while at.to_string_lossy().starts_with("/sys/devices/pci") {
        if let (Some(w), Some(s)) = (read(at, "current_link_width"), speed(read(at, "current_link_speed"))) {
            let width: u32 = w.trim().parse().unwrap_or(0);
            if width > 0 {
                let link = Link {
                    width,
                    max_width: read(at, "max_link_width").and_then(|v| v.trim().parse().ok()).unwrap_or(width),
                    speed: s,
                    max_speed: speed(read(at, "max_link_speed")).unwrap_or(s),
                };
                if best.is_none_or(|b| link.gbps() < b.gbps()) {
                    best = Some(link);
                }
            }
        }
        at = at.parent()?;
    }
    best
}

/// The release runtime, then legacy and Steam installations as alternatives.
pub fn find_protons(app: &Path) -> Vec<Proton> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let bundled = std::fs::canonicalize(app.join("proton")).ok();
    let fast = std::fs::canonicalize(crate::game::fast_proton_dir()).ok();
    let mut roots: Vec<PathBuf> = bundled.iter().chain(&fast).cloned().collect();
    for steam in [
        data.join("Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
    ] {
        roots.push(steam.join("steamapps/common"));
        roots.push(steam.join("compatibilitytools.d"));
    }
    let mut found: Vec<Proton> = Vec::new();
    let mut look = |dir: PathBuf| {
        if !dir.join("files/bin/wine").is_file() {
            return;
        }
        let Ok(real) = std::fs::canonicalize(&dir) else { return };
        if found.iter().any(|p| p.dir == real) {
            return;
        }
        let version = std::fs::read_to_string(real.join("version"))
            .ok()
            .and_then(|v| v.split_whitespace().nth(1).map(str::to_owned))
            .unwrap_or_else(|| real.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let bundled = bundled.as_ref() == Some(&real);
        if bundled && !["wine", "wineserver"].into_iter().all(|bin| {
            std::process::Command::new(real.join("files/bin").join(bin))
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        }) {
            return;
        }
        let fast = bundled || fast.as_ref() == Some(&real);
        found.push(Proton { dir: real, version, fast, bundled });
    };
    for root in roots {
        look(root.clone());
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut dirs: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
            dirs.sort();
            for d in dirs {
                look(d);
            }
        }
    }
    found.sort_by_key(proton_order);
    found
}

fn proton_order(p: &Proton) -> (bool, bool, bool, std::cmp::Reverse<Vec<u32>>) {
    (!p.bundled, !p.fast, !p.version.starts_with("proton-"), std::cmp::Reverse(version_key(&p.version)))
}

/// `proton-11.0-3-x86_64` -> [11, 0, 3]; experimental and GE builds sort by
/// their numbers too.
pub fn version_key(v: &str) -> Vec<u32> {
    v.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).take(3).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_bandwidth() {
        let x4_gen3 = Link { width: 4, max_width: 16, speed: 8.0, max_speed: 16.0 };
        assert!((x4_gen3.gbps() - 3.94).abs() < 0.05);
        assert_eq!(x4_gen3.generation(), 3);
        let x16_gen4 = Link { width: 16, max_width: 16, speed: 16.0, max_speed: 16.0 };
        assert!(x16_gen4.gbps() > 31.0);
    }

    #[test]
    fn proton_versions_sort_by_number() {
        assert!(version_key("proton-11.0-3-x86_64") > version_key("proton-10.0-4"));
        assert_eq!(version_key("GE-Proton9-20"), vec![9, 20]);
        let p = |v: &str, fast, bundled| Proton { dir: v.into(), version: v.into(), fast, bundled };
        let mut all = [p("experimental-11.0-20261112", false, false), p("proton-12.0-1", false, false),
            p("proton-11.0-3", true, true), p("proton-11.0-3", true, false), p("GE-Proton11-1", false, false)];
        all.sort_by_key(proton_order);
        assert!(all[0].bundled);
        assert!(all[1].fast);
        assert_eq!(all[2].version, "proton-12.0-1");
    }

    /// Runs on this machine: prints what is found, fails only on a crash.
    #[test]
    fn detect_does_not_fail() {
        let hw = detect(Path::new("."));
        assert!(hw.cpu.threads >= 1);
        eprintln!("{hw:#?}");
    }
}

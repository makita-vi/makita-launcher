//! What differs between Windows and Linux.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::hw::Memory;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;

    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::UI::Shell::{
        BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW, SHGetPathFromIDListW,
    };

    /// Where the setup writes the chosen folder.
    const KEY: &str = "Software\\VIctory-7900XTX";
    const VALUE: &str = "DumpDir";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    fn path_of(buffer: &[u16]) -> PathBuf {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        OsString::from_wide(&buffer[..end]).into()
    }

    pub fn saved_dump() -> Option<PathBuf> {
        let mut buffer = vec![0u16; 32768];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: NUL-terminated names and a buffer of `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(KEY).as_ptr(),
                wide(VALUE).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        (status == 0).then(|| path_of(&buffer)).filter(|p| !p.as_os_str().is_empty())
    }

    pub fn save_dump(dir: &Path) {
        let value = wide(dir);
        // SAFETY: NUL-terminated names and value; the size counts bytes.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(KEY).as_ptr(),
                wide(VALUE).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            );
        }
    }

    pub fn pick_folder(title: &str) -> Option<PathBuf> {
        let title = wide(title);
        let mut name = [0u16; 260];
        let mut path = [0u16; 260];
        // SAFETY: the structure points at live buffers of the sizes the calls
        // ask for; the returned list is freed.
        unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut info: BROWSEINFOW = std::mem::zeroed();
            info.pszDisplayName = name.as_mut_ptr();
            info.lpszTitle = title.as_ptr();
            info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
            let list = SHBrowseForFolderW(&info);
            if list.is_null() {
                return None;
            }
            let ok = SHGetPathFromIDListW(list, path.as_mut_ptr());
            CoTaskMemFree(list.cast());
            (ok != 0).then(|| path_of(&path))
        }
    }

    pub fn memory() -> Option<Memory> {
        // SAFETY: plain data, with its size set as the call asks.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut m) != 0).then(|| Memory {
                ram: m.ullTotalPhys,
                swap: m.ullTotalPageFile.saturating_sub(m.ullTotalPhys),
                available: m.ullAvailPhys,
            })
        }
    }

    pub fn no_window(c: &mut Command) {
        c.creation_flags(CREATE_NO_WINDOW);
    }

    /// The tools Windows 10 1803+ has (curl, bsdtar), not ones on PATH.
    pub fn system_tool(name: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        root.join("System32").join(format!("{name}.exe"))
    }

    pub fn kill_tree(pid: u32) {
        let mut c = Command::new(system_tool("taskkill"));
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        no_window(&mut c);
        let _ = c.status();
    }

    fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
        use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
        let mut out: windows_sys::core::PWSTR = std::ptr::null_mut();
        // SAFETY: a known folder id; the returned string is read up to its NUL and freed.
        unsafe {
            let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut out);
            if hr != 0 || out.is_null() {
                return None;
            }
            let len = (0..).take_while(|&i| *out.add(i) != 0).count();
            let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(out, len)));
            CoTaskMemFree(out.cast());
            Some(path)
        }
    }

    /// Releases from before the rename made shortcuts with the old name
    /// (ending in `OLD_SUFFIX`); updates do not run the setup again, so the
    /// launcher renames them itself, with the Apps list entry.
    pub fn migrate_names() {
        use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs};
        let is_old = |name: &std::ffi::OsStr, tail: &str| name.to_string_lossy().ends_with(tail);
        if let Some(desktop) = known_folder(&FOLDERID_Desktop)
            && let Ok(entries) = std::fs::read_dir(&desktop)
        {
            for e in entries.filter_map(Result::ok) {
                if is_old(&e.file_name(), &format!("{}.lnk", super::OLD_SUFFIX)) {
                    let new = desktop.join(format!("{}.lnk", super::NAME));
                    let _ = if new.exists() { std::fs::remove_file(e.path()) } else { std::fs::rename(e.path(), new) };
                }
            }
        }
        if let Some(programs) = known_folder(&FOLDERID_Programs)
            && let Ok(entries) = std::fs::read_dir(&programs)
        {
            for e in entries.filter_map(Result::ok) {
                if !e.path().is_dir() || !is_old(&e.file_name(), super::OLD_SUFFIX) {
                    continue;
                }
                let old_link = e.path().join(format!("{}.lnk", e.file_name().to_string_lossy()));
                let _ = std::fs::rename(&old_link, e.path().join(format!("{}.lnk", super::NAME)));
                let new = programs.join(super::NAME);
                let _ = if new.exists() { std::fs::remove_dir_all(e.path()) } else { std::fs::rename(e.path(), new) };
            }
        }
        // The Apps list (Settings > Apps): only an entry the setup made.
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VIctory-7900XTX");
        let mut buffer = vec![0u16; 512];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: NUL-terminated names and a buffer of `bytes` bytes.
        let status = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("DisplayName").as_ptr(), RRF_RT_REG_SZ,
                std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if status == 0 && path_of(&buffer).to_string_lossy() != super::NAME {
            let value = wide(super::NAME);
            // SAFETY: NUL-terminated names and value; the size counts bytes.
            unsafe {
                RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("DisplayName").as_ptr(), REG_SZ,
                    value.as_ptr().cast(), (value.len() * 2) as u32);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn saved_dump() -> Option<PathBuf> {
        None
    }

    pub fn save_dump(_: &Path) {}

    /// The desktop's own folder dialog, if one of the usual tools is there.
    pub fn pick_folder(title: &str) -> Option<PathBuf> {
        let tries: [(&str, Vec<&str>); 3] = [
            ("zenity", vec!["--file-selection", "--directory", "--title", title]),
            ("kdialog", vec!["--getexistingdirectory", ".", "--title", title]),
            ("qarma", vec!["--file-selection", "--directory", "--title", title]),
        ];
        for (tool, args) in tries {
            match Command::new(tool).args(&args).output() {
                Ok(out) if out.status.success() => {
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                    return (!path.is_empty()).then(|| path.into());
                }
                Ok(_) => return None, // cancelled
                Err(_) => continue,   // not installed
            }
        }
        None
    }

    pub fn memory() -> Option<Memory> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kb = |key: &str| -> u64 {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.trim().split_whitespace().next()?.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        Some(Memory { ram: kb("MemTotal:"), swap: kb("SwapTotal:"), available: kb("MemAvailable:") })
    }

    pub fn no_window(_: &mut Command) {}

    pub fn system_tool(name: &str) -> PathBuf {
        name.into()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn kill_tree(pid: u32) {
        let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    }

    /// The menu entry install.sh wrote before the rename.
    pub fn migrate_names() {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
        let Some(path) = data.map(|d| d.join("applications/victory-launcher.desktop")) else { return };
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        if !text.lines().any(|l| l.starts_with("Name=") && l.ends_with(super::OLD_SUFFIX)) {
            return;
        }
        let new: String = text
            .lines()
            .map(|l| {
                if l.starts_with("Name=") {
                    format!("Name={}", super::NAME)
                } else if l.starts_with("Comment=") {
                    "Comment=Your own Xbox Series game dump, VIctory 7900XTX fork".to_owned()
                } else {
                    l.to_owned()
                }
            })
            .map(|l| l + "\n")
            .collect();
        let _ = std::fs::write(&path, new);
    }
}

pub use imp::*;

/// The app's shown name.
pub const NAME: &str = "Makita Launcher";
/// How the name before it ended (its first word is left out on purpose).
pub const OLD_SUFFIX: &str = "6 Makita";

/// Opens a folder or file in the desktop's file manager / editor.
pub fn open(path: &Path) {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("explorer");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    let _ = c.spawn();
}

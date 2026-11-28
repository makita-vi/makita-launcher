//! Installs what building a fork needs when it is missing, as the first step
//! of a fork build: Git, Rust (rustup) and a C toolchain for Windows targets.
//!
//! Windows: winget (Git, Rustup, Visual Studio Build Tools with the C++
//! workload; Windows asks for administrator approval where an installer needs it).
//! Linux: rustup and cargo-xwin go into the user's home without a password;
//! Git, Clang, LLD and LLVM come from the distribution through `pkexec`,
//! which shows the desktop's password prompt.
//!
//! Tools installed while the launcher runs are not on its PATH yet, so every
//! build command goes through [`cmd`], which looks in their usual folders first.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Build;

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Where installed tools live, ahead of the launcher's own PATH.
fn dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(cargo) = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".cargo"))) {
        dirs.push(cargo.join("bin"));
    }
    if cfg!(windows) {
        for var in ["ProgramW6432", "ProgramFiles"] {
            if let Some(p) = std::env::var_os(var) {
                dirs.push(PathBuf::from(p).join("Git").join("cmd"));
            }
        }
    } else {
        // Debian and Ubuntu keep clang-cl, lld-link and llvm-lib in versioned folders.
        let mut llvm: Vec<PathBuf> = std::fs::read_dir("/usr/lib")
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("llvm-")))
            .map(|p| p.join("bin"))
            .collect();
        llvm.sort();
        dirs.extend(llvm.into_iter().rev());
    }
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    dirs
}

/// PATH for build commands.
pub(super) fn path() -> OsString {
    std::env::join_paths(dirs()).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// The program's full path, if it is installed.
fn find(program: &str) -> Option<PathBuf> {
    let name = if cfg!(windows) { format!("{program}.exe") } else { program.to_owned() };
    dirs().into_iter().map(|d| d.join(&name)).find(|p| p.is_file())
}

/// A command for a build tool, found even when it was installed after the launcher started.
pub(super) fn cmd(program: &str) -> Command {
    let mut c = Command::new(find(program).unwrap_or_else(|| program.into()));
    c.env("PATH", path());
    crate::sys::no_window(&mut c);
    c
}

fn missing(programs: &[&'static str]) -> Vec<&'static str> {
    programs.iter().copied().filter(|p| find(p).is_none()).collect()
}

#[cfg(windows)]
fn msvc_installed() -> bool {
    let Some(x86) = std::env::var_os("ProgramFiles(x86)") else { return false };
    let vswhere = PathBuf::from(x86).join("Microsoft Visual Studio/Installer/vswhere.exe");
    let mut c = Command::new(vswhere);
    c.args(["-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"]);
    crate::sys::no_window(&mut c);
    c.output().is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
}

#[cfg(windows)]
fn winget(b: &mut Build, id: &str, extra: &[&str]) -> Result<(), String> {
    let exe = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("Microsoft/WindowsApps/winget.exe"))
        .filter(|p| p.is_file())
        .ok_or("Installing build tools needs winget (App Installer from the Microsoft Store).")?;
    let mut c = Command::new(exe);
    c.args(["install", "--exact", "--id", id, "--source", "winget", "--silent", "--accept-source-agreements", "--accept-package-agreements", "--disable-interactivity"]);
    c.args(extra);
    // winget exits non-zero when the package is already there; the checks after it decide.
    let _ = b.command(&mut c, &format!("winget ({id})"));
    Ok(())
}

#[cfg(windows)]
pub(super) fn ensure(b: &mut Build) -> Result<(), String> {
    let need_git = find("git").is_none();
    let need_rust = find("cargo").is_none() || find("rustup").is_none();
    let need_msvc = !msvc_installed();
    if !(need_git || need_rust || need_msvc) {
        return Ok(());
    }
    b.phase("Installing build tools (Git, Rust, Visual Studio Build Tools)")?;
    if need_git {
        winget(b, "Git.Git", &[])?;
    }
    if need_msvc {
        winget(
            b,
            "Microsoft.VisualStudio.2022.BuildTools",
            &["--override", "--wait --quiet --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"],
        )?;
    }
    if need_rust {
        winget(b, "Rustlang.Rustup", &[])?;
    }
    let mut still = missing(&["git", "cargo", "rustup"]);
    if !msvc_installed() {
        still.push("Visual Studio Build Tools (C++)");
    }
    if still.is_empty() {
        Ok(())
    } else {
        Err(format!("Could not install {}. See the build log, or install them yourself and try again.", still.join(", ")))
    }
}

#[cfg(not(windows))]
pub(super) fn ensure(b: &mut Build) -> Result<(), String> {
    let system = missing(&["git", "clang-cl", "lld-link", "llvm-lib"]);
    let need_rust = find("cargo").is_none() || find("rustup").is_none();
    if system.is_empty() && !need_rust && find("cargo-xwin").is_some() {
        return Ok(());
    }
    b.phase("Installing build tools (Git, LLVM, Rust, cargo-xwin)")?;
    if !system.is_empty() {
        let install = [
            ("pacman", "pacman -S --needed --noconfirm git clang lld llvm"),
            ("apt-get", "apt-get update && apt-get install -y git clang lld llvm"),
            ("dnf", "dnf install -y git clang lld llvm"),
            ("zypper", "zypper --non-interactive install git clang lld llvm"),
        ]
        .into_iter()
        .find(|(pm, _)| Path::new("/usr/bin").join(pm).is_file());
        let pkexec = find("pkexec");
        match (install, pkexec) {
            (Some((_, script)), Some(pkexec)) => {
                let mut c = Command::new(pkexec);
                c.args(["sh", "-c", script]);
                b.command(&mut c, "the system package install")?;
            }
            _ => {
                return Err(format!(
                    "Install {} with your system's package manager (packages: git clang lld llvm), then try again.",
                    system.join(", ")
                ));
            }
        }
    }
    if need_rust {
        // Into ~/.cargo, no password; the fork's rust-toolchain file picks its own version later.
        let mut c = cmd("sh");
        c.args([
            "-c",
            "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable",
        ]);
        b.command(&mut c, "the Rust installer")?;
    }
    if find("cargo-xwin").is_none() {
        let mut c = cmd("cargo");
        c.args(["install", "--locked", "cargo-xwin"]);
        b.command(&mut c, "cargo install cargo-xwin")?;
    }
    let still = missing(&["git", "clang-cl", "lld-link", "llvm-lib", "cargo", "rustup", "cargo-xwin"]);
    if still.is_empty() {
        Ok(())
    } else {
        Err(format!("Still missing after the install: {}. See the build log.", still.join(", ")))
    }
}

/// The Rust version the fork asks for (rust-toolchain.toml), with its Windows target.
pub(super) fn toolchain(b: &mut Build, tree: &Path) -> Result<(), String> {
    if !tree.join("rust-toolchain.toml").is_file() && !tree.join("rust-toolchain").is_file() {
        return Ok(());
    }
    b.phase("Installing the fork's Rust toolchain")?;
    // Older rustup installs it on first use instead, so a failure here is not fatal.
    let mut c = cmd("rustup");
    c.current_dir(tree).args(["toolchain", "install"]);
    let _ = b.command(&mut c, "rustup toolchain install");
    let mut c = cmd("rustup");
    c.current_dir(tree).args(["target", "add", super::TARGET]);
    let _ = b.command(&mut c, "rustup target add");
    Ok(())
}

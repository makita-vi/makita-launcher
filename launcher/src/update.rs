//! Signed launcher updates from GitHub Releases.
//!
//! The channel is a folder holding `latest.txt` (version, notes, one line
//! per platform: sha256, size, file) and `latest.txt.sig` (ed25519 over
//! `latest.txt`, hex). The public key is built into the launcher; the
//! private one never leaves the machine that builds releases, so a host
//! that is broken into cannot hand players anything else.
//!
//! Downloads use the `curl` and `tar` Windows 10 1803+ and every Linux
//! desktop have: no TLS library in here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

const GITHUB_UPDATE_URL: &str = "https://github.com/makita-vi/makita-launcher/releases/latest/download/latest.txt";
/// Override for local updater tests. Release builds use the GitHub endpoint.
pub const BUILT_URL: Option<&str> = option_env!("VICTORY_UPDATE_URL");
pub const BUILT_KEY: Option<&str> = option_env!("VICTORY_UPDATE_KEY");

pub const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };

pub fn installed_version(app: &Path) -> String {
    fs::read_to_string(app.join("version.txt")).map(|v| v.trim().to_owned()).unwrap_or_else(|_| "dev".into())
}

/// `2026.11.26.1130` > `2026.11.25.2210`; `dev` is older than all.
pub fn newer(candidate: &str, installed: &str) -> bool {
    let key = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    installed == "dev" && candidate != "dev" || key(candidate) > key(installed)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub sha256: String,
    pub size: u64,
    /// Absolute URL, or a file name next to `latest.txt`.
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub notes: Vec<String>,
    pub package: Option<Package>,
}

pub fn parse(text: &str, platform: &str) -> Result<Manifest, String> {
    let mut m = Manifest { version: String::new(), notes: Vec::new(), package: None };
    for line in text.lines() {
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "version" => m.version = rest.trim().to_owned(),
            "notes" => m.notes.push(rest.trim().to_owned()),
            k if k == platform => {
                let mut f = rest.split_whitespace();
                let (Some(sha256), Some(size), Some(file)) = (f.next(), f.next(), f.next()) else {
                    return Err(format!("bad {platform} line"));
                };
                m.package = Some(Package {
                    sha256: sha256.to_ascii_lowercase(),
                    size: size.parse().map_err(|_| "bad size")?,
                    file: file.to_owned(),
                });
            }
            _ => {}
        }
    }
    if m.version.is_empty() {
        return Err("no version in the manifest".into());
    }
    Ok(m)
}

fn unhex(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return Err("odd hex".into());
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| e.to_string())).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn verify(text: &[u8], signature_hex: &str, key_hex: &str) -> Result<(), String> {
    let key: [u8; 32] = unhex(key_hex)?.try_into().map_err(|_| "the built-in key is not 32 bytes")?;
    let key = VerifyingKey::from_bytes(&key).map_err(|e| e.to_string())?;
    let sig: [u8; 64] = unhex(signature_hex)?.try_into().map_err(|_| "the signature is not 64 bytes")?;
    key.verify(text, &Signature::from_bytes(&sig)).map_err(|_| "the update's signature does not match".into())
}

fn signing_key(seed_file: &Path) -> Result<SigningKey, String> {
    let seed: [u8; 32] = fs::read(seed_file)
        .map_err(|e| format!("{}: {e}", seed_file.display()))?
        .try_into()
        .map_err(|_| "the seed file must hold 32 bytes")?;
    Ok(SigningKey::from_bytes(&seed))
}

/// `--public-key <seed>`: the hex key to build in.
pub fn public_key(seed_file: &Path) -> Result<String, String> {
    Ok(hex(signing_key(seed_file)?.verifying_key().as_bytes()))
}

/// `--sign <seed> <file>`: writes `<file>.sig`.
pub fn sign(seed_file: &Path, file: &Path) -> Result<(), String> {
    let text = fs::read(file).map_err(|e| e.to_string())?;
    let sig = signing_key(seed_file)?.sign(&text);
    let mut out = file.as_os_str().to_owned();
    out.push(".sig");
    fs::write(PathBuf::from(out), hex(&sig.to_bytes()) + "\n").map_err(|e| e.to_string())
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let mut f = fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| e.to_string())?;
    Ok(hex(&h.finalize()))
}

/// The channel this launcher follows; `None` = updates are off.
pub fn channel() -> Option<(&'static str, &'static str)> {
    let url = BUILT_URL.unwrap_or(GITHUB_UPDATE_URL);
    let key = BUILT_KEY.filter(|k| k.len() == 64)?;
    (!url.is_empty()).then_some((url, key))
}

/// `file` next to the manifest at `url`.
pub fn resolve(url: &str, file: &str) -> String {
    if file.contains("://") {
        return file.to_owned();
    }
    match url.rfind('/') {
        Some(i) => format!("{}/{file}", &url[..i]),
        None => file.to_owned(),
    }
}

fn curl(url: &str, out: &Path) -> Result<(), String> {
    let mut c = Command::new(crate::sys::system_tool("curl"));
    c.args(["-fsSL", "--retry", "3", "--connect-timeout", "20", "-o"]).arg(out).arg(url);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    crate::sys::no_window(&mut c);
    let o = c.output().map_err(|e| format!("curl: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("download failed: {}", String::from_utf8_lossy(&o.stderr).trim()))
    }
}

fn work_dir(app: &Path) -> PathBuf {
    app.join(".update")
}

/// The newest signed release, if it is newer than this one.
pub fn check(app: &Path, url: &str, key: &str) -> Result<Option<Manifest>, String> {
    let work = work_dir(app);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let (text_file, sig_file) = (work.join("latest.txt"), work.join("latest.txt.sig"));
    curl(url, &text_file)?;
    curl(&format!("{url}.sig"), &sig_file)?;
    let text = fs::read(&text_file).map_err(|e| e.to_string())?;
    verify(&text, &fs::read_to_string(&sig_file).unwrap_or_default(), key)?;
    let m = parse(&String::from_utf8_lossy(&text), PLATFORM)?;
    Ok((newer(&m.version, &installed_version(app)) && m.package.is_some()).then_some(m))
}

/// Downloads, checks and puts the release in place of the installed
/// files. The running launcher is moved aside (Windows allows renaming a
/// running program), so the caller restarts afterwards.
pub fn install(app: &Path, url: &str, m: &Manifest, say: &dyn Fn(String)) -> Result<(), String> {
    let p = m.package.as_ref().ok_or("no package for this system")?;
    let work = work_dir(app);
    let archive = work.join("package.tar.gz");
    let new = work.join("new");
    let old = work.join("old");
    for dir in [&new, &old] {
        let _ = fs::remove_dir_all(dir);
    }
    fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    say(format!("downloading {} ({:.0} MB)", m.version, p.size as f64 / 1e6));
    curl(&resolve(url, &p.file), &archive)?;
    let size = fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
    if size != p.size || sha256_file(&archive)? != p.sha256 {
        let _ = fs::remove_file(&archive);
        return Err("the download does not match the signed manifest".into());
    }
    say("unpacking".into());
    let mut c = Command::new(crate::sys::system_tool("tar"));
    c.arg("-xzf").arg(&archive).arg("-C").arg(&new);
    crate::sys::no_window(&mut c);
    if !c.status().is_ok_and(|s| s.success()) {
        return Err("unpacking failed".into());
    }
    // The Linux download has one folder at the top.
    let mut root = new.clone();
    let entries: Vec<_> = fs::read_dir(&new).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    if entries.len() == 1 && entries[0].path().is_dir() {
        root = entries[0].path();
    }
    let launcher = if cfg!(windows) { "VIctoryLauncher.exe" } else { "victory-launcher" };
    if installed_version(&root) != m.version || !root.join(launcher).is_file() {
        return Err("the package is not the release the manifest names".into());
    }
    // Swap, file by file at the top level; put back on any failure.
    fs::create_dir_all(&old).map_err(|e| e.to_string())?;
    let items: Vec<_> = fs::read_dir(&root).map_err(|e| e.to_string())?.filter_map(Result::ok).map(|e| e.file_name()).collect();
    let mut backed_up = Vec::new();
    let mut installed = Vec::new();
    let result = (|| -> Result<(), String> {
        for name in &items {
            let (dst, from) = (app.join(name), root.join(name));
            if dst.exists() {
                fs::rename(&dst, old.join(name)).map_err(|e| format!("{}: {e}", dst.display()))?;
                backed_up.push(name);
            }
            fs::rename(&from, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
            installed.push(name);
        }
        Ok(())
    })();
    if let Err(e) = result {
        for name in installed.into_iter().rev() {
            let dst = app.join(name);
            let _ = fs::remove_dir_all(&dst).or_else(|_| fs::remove_file(&dst));
        }
        for name in backed_up.into_iter().rev() {
            let _ = fs::rename(old.join(name), app.join(name));
        }
        return Err(format!("installing failed, the old version is kept: {e}"));
    }
    let _ = fs::remove_file(&archive);
    say(format!("installed {}", m.version));
    Ok(())
}

/// What an earlier update left (the old launcher can only go once it
/// stopped running).
pub fn clean(app: &Path) {
    let work = work_dir(app);
    for d in ["old", "new"] {
        let _ = fs::remove_dir_all(work.join(d));
    }
}

static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// The launcher's path, taken before an update moves the running file
/// away (after that the system names the moved file).
pub fn remember_exe() {
    EXE.get_or_init(|| std::env::current_exe().ok());
}

/// Starts the (new) launcher and ends this one.
pub fn restart() -> ! {
    if let Some(Some(exe)) = EXE.get() {
        let _ = Command::new(exe).args(std::env::args_os().skip(1)).spawn();
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("2026.11.26.1130", "2026.11.25.2210"));
        assert!(newer("2026.12.1.5", "2026.11.30.2359"));
        assert!(!newer("2026.11.26.1130", "2026.11.26.1130"));
        assert!(newer("2026.11.26.1130", "dev"));
    }

    #[test]
    fn manifest_and_signature() {
        let dir = std::env::temp_dir().join(format!("victory-update-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let seed = dir.join("seed");
        fs::write(&seed, [7u8; 32]).unwrap();
        let text = "version 2026.11.26.1130\nnotes Faster loading\nwindows ab12 100 W.tar.gz\nlinux CD34 200 https://h/x/L.tar.gz\n";
        let file = dir.join("latest.txt");
        fs::write(&file, text).unwrap();
        sign(&seed, &file).unwrap();
        let sig = fs::read_to_string(dir.join("latest.txt.sig")).unwrap();
        let key = public_key(&seed).unwrap();
        verify(text.as_bytes(), &sig, &key).unwrap();
        assert!(verify(text.replace("1130", "1131").as_bytes(), &sig, &key).is_err());
        let m = parse(text, "linux").unwrap();
        assert_eq!(m.version, "2026.11.26.1130");
        assert_eq!(m.notes, ["Faster loading"]);
        assert_eq!(m.package, Some(Package { sha256: "cd34".into(), size: 200, file: "https://h/x/L.tar.gz".into() }));
        assert_eq!(resolve("https://h/ch/latest.txt", "W.tar.gz"), "https://h/ch/W.tar.gz");
        fs::remove_dir_all(dir).unwrap();
    }
}

//! Build an optional game-folder mirror with a locally generated prompt archive.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::{game, input, sys};

pub const PACK_URL: &str = "https://github.com/neverresetbr/iconicpink-blue";
const PACK_REVISION: &str = "2cee0d19668995517e1bf000ffbb7170dd147223";
const PACK_TOOLS: &[(&str, &str)] = &[
    (
        "preparar.py",
        "d64cd02b7d02ff9974715efc7a5a9d9556d8e4e9af399fa5310f6eed81c4b17e",
    ),
    (
        "rpf9_garimpo.py",
        "af11f9765590f8ec629329a5eee0101c6073c89567b210337598f9311d8d7412",
    ),
    (
        "gfx_svg.py",
        "e61fe5ba3a2b59a6d220a450c9821f02d62dd7134df31d2c156efd5c00135971",
    ),
    (
        "teclas_pc.py",
        "c8b5bd1ded5cccf8a4647d7dfa22de6031faae667724fa64d9aeec198a55a5db",
    ),
    (
        "fonte_jogo.py",
        "f803fd3664e11961d0049c910dc677ce20b1cfc939041e174ed402e20299c718",
    ),
    (
        "gfx_build.py",
        "d45529cdf6f777f35dc66fd8d8ac5570215d48ca5a54445e570980838dc44f4f",
    ),
    (
        "rpf_patch.py",
        "74d8f4deae76ea44f1d1e5fa9df82195a2130c26938d655665ee28b9433569ef",
    ),
];
const BUILDER: &str = include_str!("pc-prompts.py");
const ARCHIVE: &str = "data.rpf";
const READY_MARKER: &str = ".prompts-ready";
const SUPPORTED_VERSION: &str = "1.0.2.1";

pub enum Message {
    Progress(&'static str),
    Finished(Result<PathBuf, String>),
}

pub struct Plan {
    dump: PathBuf,
    archive: PathBuf,
    bytes: u64,
    modified: SystemTime,
    bindings: String,
    destination: PathBuf,
}

impl Plan {
    pub fn new(dirs: &game::Dirs, dump: &Path) -> Result<Self, String> {
        if game::dump_version(dump).as_deref() != Some(SUPPORTED_VERSION) {
            return Err(format!("This icon pack supports the Xbox Series {SUPPORTED_VERSION} dump."));
        }
        let dump = std::path::absolute(dump).map_err(|e| e.to_string())?;
        if dump.join(READY_MARKER).is_file() {
            return Err("Choose the original dump on the Play page before applying the icon patch.".into());
        }
        let archive = game::file_in(&dump, ARCHIVE).ok_or("The selected dump is missing data.rpf.")?;
        let metadata = file_metadata(&archive)?;
        let bindings = input::prompt_bindings(dirs)?;
        let root = if cfg!(windows) {
            // The mirror's files can hard-link to an original on the same volume.
            dump.parent().unwrap_or(&dirs.cache).join(".victory-pc-prompts")
        } else {
            dirs.cache.join("pc-prompts")
        };
        let root = std::path::absolute(root).map_err(|e| e.to_string())?;
        let real_dump = dump
            .canonicalize()
            .map_err(|e| format!("Reading the dump location: {e}"))?;
        if root
            .ancestors()
            .find_map(|parent| parent.canonicalize().ok())
            .is_some_and(|parent| parent.starts_with(&real_dump))
        {
            return Err("The prompt cache needs to be outside the game dump.".into());
        }
        let bytes = metadata.len();
        let modified = metadata
            .modified()
            .map_err(|e| format!("Reading the archive timestamp: {e}"))?;
        let signature = format!("{archive:?}\n{bytes}\n{modified:?}\n{bindings}\n{PACK_REVISION}\n{BUILDER}");
        let destination = root.join(format!("{:x}", Sha256::digest(signature)));
        Ok(Self {
            dump,
            archive,
            bytes,
            modified,
            bindings,
            destination,
        })
    }

    pub fn ready(&self) -> Option<PathBuf> {
        let archive = self.destination.join(self.archive.file_name()?);
        let metadata = fs::symlink_metadata(archive).ok()?;
        (metadata.is_file()
            && metadata.len() == self.bytes
            && fs::read_to_string(self.destination.join(READY_MARKER)).is_ok_and(|revision| revision == PACK_REVISION)
            && game::REQUIRED
                .iter()
                .all(|name| game::file_in(&self.destination, name).is_some()))
        .then(|| self.destination.clone())
    }

    pub fn start(self) -> Receiver<Message> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = self.build(&|step| {
                let _ = tx.send(Message::Progress(step));
            });
            let _ = tx.send(Message::Finished(result));
        });
        rx
    }

    fn build(&self, progress: &dyn Fn(&'static str)) -> Result<PathBuf, String> {
        if let Some(ready) = self.ready() {
            return Ok(ready);
        }
        let python = find_python().ok_or("Install Python 3.9 or newer and make it available on PATH.")?;
        let root = self.destination.parent().unwrap();
        fs::create_dir_all(root).map_err(|e| format!("Creating the prompt cache at {}: {e}", root.display()))?;
        let stage = Staging::new(root).map_err(|e| format!("Creating the staging folder: {e}"))?;

        progress("Downloading verified icon pack tools…");
        let tools = stage.0.join("tools");
        fs::create_dir(&tools).map_err(|e| e.to_string())?;
        for &(name, digest) in PACK_TOOLS {
            download_tool(name, digest, &tools.join(name))?;
        }

        progress("Building and checking the patched archive…");
        let script = stage.0.join("build.py");
        let bindings = stage.0.join("bindings.tsv");
        let mirror = stage.0.join("mirror");
        fs::write(&script, BUILDER)
            .and_then(|_| fs::write(&bindings, &self.bindings))
            .and_then(|_| fs::create_dir(&mirror))
            .map_err(|e| e.to_string())?;
        let patch = mirror.join(self.archive.file_name().unwrap());
        let mut process = python.command();
        process
            .args(["-I", "-B"])
            .arg(&script)
            .arg(&tools)
            .arg(&self.archive)
            .arg(&bindings)
            .arg(&stage.0)
            .arg(&patch);
        run(&mut process, "The icon patch failed")?;
        let source = file_metadata(&self.archive)?;
        if source.len() != self.bytes || source.modified().ok() != Some(self.modified) {
            return Err("data.rpf changed while the patch was being built. Apply again for the current dump.".into());
        }
        if file_metadata(&patch)?.len() != self.bytes {
            return Err("The patched archive has an unexpected size.".into());
        }

        progress("Preparing the linked game folder…");
        self.link_dump(&mirror)
            .map_err(|e| format!("Linking the game folder: {e}"))?;
        fs::write(mirror.join(READY_MARKER), PACK_REVISION).map_err(|e| e.to_string())?;
        if let Err(error) = fs::rename(&mirror, &self.destination) {
            return self
                .ready()
                .ok_or_else(|| format!("Saving the patched game folder: {error}"));
        }
        Ok(self.destination.clone())
    }

    fn link_dump(&self, mirror: &Path) -> io::Result<()> {
        for entry in fs::read_dir(&self.dump)? {
            let entry = entry?;
            let original = entry.path();
            let name = entry.file_name();
            if original != self.archive && !name.eq_ignore_ascii_case(READY_MARKER) {
                link(&original, &mirror.join(name))?;
            }
        }
        Ok(())
    }
}

fn file_metadata(path: &Path) -> Result<fs::Metadata, String> {
    fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() > 0)
        .ok_or_else(|| format!("Cannot read {}", path.display()))
}

#[cfg(windows)]
fn link(original: &Path, target: &Path) -> io::Result<()> {
    if original.is_dir() {
        junction::create(original, target)
    } else {
        fs::hard_link(original, target).or_else(|_| std::os::windows::fs::symlink_file(original, target))
    }
}

#[cfg(unix)]
fn link(original: &Path, target: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(original, target)
}

struct Staging(PathBuf);

impl Staging {
    fn new(parent: &Path) -> io::Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let path = parent.join(format!(".build-{}-{}", std::process::id(), now.as_nanos()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Python(&'static str, &'static [&'static str]);

impl Python {
    fn command(&self) -> Command {
        let mut command = Command::new(self.0);
        command.args(self.1);
        command
    }
}

fn find_python() -> Option<Python> {
    let choices: &[(&str, &[&str])] = if cfg!(windows) {
        &[("py", &["-3"]), ("python", &[])]
    } else {
        &[("python3", &[])]
    };
    choices.iter().find_map(|&(exe, args)| {
        let python = Python(exe, args);
        run(
            python
                .command()
                .args(["-I", "-c", "import sys; sys.exit(sys.version_info < (3, 9))"]),
            "Python 3.9+",
        )
        .is_ok()
        .then_some(python)
    })
}

fn download_tool(name: &str, digest: &str, target: &Path) -> Result<(), String> {
    let url = format!("https://raw.githubusercontent.com/neverresetbr/iconicpink-blue/{PACK_REVISION}/tools/{name}");
    let mut command = Command::new(sys::system_tool("curl"));
    command
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "45",
            "--retry",
            "2",
            "--max-filesize",
            "262144",
            "-o",
        ])
        .arg(target)
        .arg(&url);
    run(&mut command, "Could not download the iconicpink-blue tools")?;
    let bytes = fs::read(target).map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(bytes)) != digest {
        return Err(format!("Icon pack verification failed for {name}."));
    }
    Ok(())
}

fn run(command: &mut Command, failure: &str) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    sys::no_window(command);
    let output = command.output().map_err(|e| format!("{failure}. {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = if output.stderr.is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    let detail = String::from_utf8_lossy(detail);
    let message = detail
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    Err(format!("{failure}. {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_uses_the_generated_archive_and_links_other_dump_files() {
        let workspace = Staging::new(&std::env::temp_dir()).unwrap();
        let dump = workspace.0.join("original");
        let mirror = workspace.0.join("patched");
        fs::create_dir(&dump).unwrap();
        fs::create_dir(&mirror).unwrap();
        for name in game::REQUIRED {
            fs::write(dump.join(name), b"game file").unwrap();
        }
        fs::create_dir(dump.join("data")).unwrap();
        fs::write(dump.join("data/payload"), b"unchanged").unwrap();
        let archive = dump.join(ARCHIVE);
        fs::write(&archive, b"Xbox").unwrap();
        fs::write(mirror.join(ARCHIVE), b"keys").unwrap();
        let plan = Plan {
            dump,
            archive: archive.clone(),
            bytes: 4,
            modified: fs::metadata(&archive).unwrap().modified().unwrap(),
            bindings: "A\tSPACE\n".into(),
            destination: mirror.clone(),
        };
        plan.link_dump(&mirror).unwrap();
        assert!(plan.ready().is_none());
        fs::write(mirror.join(READY_MARKER), PACK_REVISION).unwrap();
        assert_eq!(plan.ready().as_deref(), Some(mirror.as_path()));
        assert_eq!(fs::read(archive).unwrap(), b"Xbox");
        assert_eq!(fs::read(mirror.join(ARCHIVE)).unwrap(), b"keys");
        assert_eq!(fs::read(mirror.join("data/payload")).unwrap(), b"unchanged");
    }
}

//! Asks the person for a file with a window of Varco Files, as a program of its own: the app that
//! asks needs no file browser and waits on a worker thread.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub enum Choice<'a> {
    File,
    Files,
    Folder,
    /// Where to save, starting from this name. The person has agreed if the file exists.
    Save(&'a str),
}

/// What to say of a file that was saved: "Report.pdf is in Downloads."
pub fn landed(path: &Path) -> String {
    let folder = path.parent().unwrap_or(path);
    let shown = match folder.file_name() {
        _ if std::env::home_dir().is_some_and(|home| home == folder) => "Home".into(),
        Some(name) => name.to_string_lossy(),
        None => folder.to_string_lossy(),
    };
    format!("{} is in {shown}.", path.file_name().unwrap_or_default().to_string_lossy())
}

/// A Varco program: the one installed beside this, else the one in PATH.
pub fn program(name: &str) -> Command {
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name(name)).filter(|exe| exe.is_file());
    Command::new(beside.unwrap_or_else(|| name.into()))
}

/// Waits for the answer. Nothing chosen is an empty list.
pub fn choose(what: Choice, start: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let mut command = program("varco-files");
    match what {
        Choice::File => command.arg("--choose-file"),
        Choice::Files => command.arg("--choose-files"),
        Choice::Folder => command.arg("--choose-folder"),
        Choice::Save(name) => command.arg("--choose-save").arg(name),
    };
    let answer = command.arg("--").args(start).stdin(Stdio::null()).stderr(Stdio::inherit()).output()
        .map_err(|e| io::Error::new(e.kind(), format!("Varco Files did not open. {e}")))?;
    if !answer.status.success() && answer.stdout.is_empty() {
        return Err(io::Error::other("Varco Files stopped before an answer."));
    }
    // Names may hold anything but a NUL.
    Ok(answer.stdout.split(|b| *b == 0).filter(|path| !path.is_empty()).map(|path| OsString::from_vec(path.to_vec()).into()).collect())
}

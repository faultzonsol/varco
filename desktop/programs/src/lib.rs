//! The programs a person installed, whatever brought them: what there is, what is newer, and how to change
//! it. The system stays as it is. Every call waits for the disk or the network: make them away from the
//! thread that draws.
#![cfg(target_os = "linux")]

pub mod appimage;
pub mod bring;
pub mod flatpak;
mod news;
mod web;

use std::{collections::HashMap, ffi::OsStr, io, path::{Path, PathBuf}, process::Command, sync::{LazyLock, Mutex, PoisonError}, thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Flatpak, AppImage }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Nobody asked yet.
    #[default]
    Unchecked,
    Current,
    /// There is a newer one. What it is called, as far as its maker says.
    Available(String),
    /// Nobody can tell, and why: a sentence to show as it is.
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// For `update` and `remove`. An update of an AppImage gives it another one.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Empty when the program does not say it.
    pub version: String,
    pub state: State,
    /// What is new in the version that is available, in words or as a link.
    pub notes: Option<String>,
    pub picture: Option<PathBuf>,
    pub bytes: u64,
}

/// What `check` found last, by program.
type Seen = HashMap<String, (State, Option<String>)>;
static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Mutex::default);

fn seen() -> std::sync::MutexGuard<'static, Seen> { SEEN.lock().unwrap_or_else(PoisonError::into_inner) }

fn flat(id: &str) -> String { format!("flatpak:{id}") }

fn image(id: &str) -> String { format!("appimage:{id}") }

/// What is installed now, by name, with what the last `check` said of it. Asks no network.
pub fn list() -> Vec<Program> {
    let mut all: Vec<_> = flatpak::list().into_iter().map(|app| Program {
        id: flat(&app.id), picture: flatpak::picture(&app.id), name: app.name, kind: Kind::Flatpak, version: app.version, state: State::Unchecked, notes: None, bytes: app.bytes,
    }).collect();
    let store = appimage::Store::user();
    all.extend(store.and_then(|store| store.list()).unwrap_or_default().into_iter().map(|app| Program {
        id: image(&app.id), version: news::version(&app.name), name: app.name, kind: Kind::AppImage, state: State::Unchecked, notes: None, picture: None, bytes: app.bytes,
    }));
    let seen = seen();
    // What the apps share has no name of its own: it is there only when it is old.
    if let Some((state @ State::Available(_), notes)) = seen.get(&flat("")) {
        all.push(Program { id: flat(""), name: "What Flatpak apps share".into(), kind: Kind::Flatpak, version: String::new(), state: state.clone(), notes: notes.clone(), picture: None, bytes: 0 });
    }
    for program in &mut all {
        if let Some((state, notes)) = seen.get(&program.id) { (program.state, program.notes) = (state.clone(), notes.clone()); }
    }
    all.sort_by_cached_key(|program| program.name.to_lowercase());
    all
}

/// Asks the network for what is newer, and gives the list with the answers.
pub fn check() -> Vec<Program> {
    let all = list();
    let mut found = Seen::new();
    thread::scope(|scope| {
        let flat = scope.spawn(|| news::flatpaks(&all));
        let images: Vec<_> = all.iter().filter(|program| program.kind == Kind::AppImage).map(|program| {
            (program.id.clone(), scope.spawn(|| news::appimage(program.id.trim_start_matches("appimage:"))))
        }).collect();
        found.extend(flat.join().unwrap_or_default());
        found.extend(images.into_iter().filter_map(|(id, asked)| Some((id, asked.join().ok()?))));
    });
    *seen() = found;
    list()
}

/// Starts a program of somebody else, and says so if it stops at once.
pub(crate) fn start(program: &OsStr, args: &[&str], fault: &str) -> io::Result<()> {
    let mut command = if std::env::var_os("VARCO_APP_GROUPS").is_some() {
        let mut command = varco_documents::choose::program("varco-shell");
        command.arg("--launch").arg(program);
        command
    } else { Command::new(program) };
    let mut child = command.args(args).spawn()?;
    for _ in 0..10 {
        thread::sleep(std::time::Duration::from_millis(50));
        if let Some(status) = child.try_wait()? { return if status.success() { Ok(()) } else { Err(io::Error::other(fault)) } }
    }
    thread::spawn(move || child.wait());
    Ok(())
}

pub fn open(id: &str) -> io::Result<()> {
    match id.split_once(':') {
        Some(("flatpak", app)) => flatpak::open(app),
        Some(("appimage", app)) => appimage::Store::user()?.launch(app),
        _ => Err(io::Error::other("There is no such program.")),
    }
}

/// Takes a program away. What it wrote of its own stays.
pub fn remove(id: &str) -> io::Result<()> {
    match id.split_once(':') {
        Some(("flatpak", app)) => flatpak::remove(app)?,
        Some(("appimage", app)) => {
            let store = appimage::Store::user()?;
            let app = store.list()?.into_iter().find(|known| known.id == app).ok_or(io::ErrorKind::NotFound)?;
            store.remove(&app)?;
        }
        _ => return Err(io::Error::other("There is no such program.")),
    }
    seen().remove(id);
    Ok(())
}

/// A program as it comes from its maker: an installer, or a tool of one file.
pub fn executable(path: &Path) -> bool {
    let mut head = [0; 20];
    path.is_file() && std::fs::File::open(path).and_then(|mut file| io::Read::read_exact(&mut file, &mut head)).is_ok()
        // ELF, to run or a library that runs, for this processor.
        && head.starts_with(b"\x7fELF\x02\x01") && matches!(head[16], 2 | 3) && head[18] == if cfg!(target_arch = "aarch64") { 183 } else { 62 }
        && !path.file_name().is_some_and(|name| name.to_string_lossy().contains(".so"))
}

/// Starts a file the person chose and agreed to, which a download is not yet allowed to do.
pub fn start_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut allowed = path.metadata()?.permissions();
    allowed.set_mode(allowed.mode() | 0o100);
    std::fs::set_permissions(path, allowed)?;
    start(path.as_os_str(), &[], "The program stopped as it opened. It may need something that is not on this computer.")
}

/// Brings one program to its newest version, also while it is open: what runs stays as it is until it is
/// opened again. `progress` hears from 0 to 1.
pub fn update(id: &str, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    match id.split_once(':') {
        Some(("flatpak", app)) => flatpak::update(app, progress)?,
        Some(("appimage", app)) => news::replace(app, progress)?,
        _ => return Err(io::Error::other("There is no such program.")),
    }
    seen().remove(id);
    Ok(())
}

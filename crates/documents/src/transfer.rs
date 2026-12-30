//! Copies and moves that never leave half an item under its final name.
//!
//! An item is built in a hidden folder beside its destination and takes its name in one step, which
//! fails if the name is taken. The source of a move goes only once the copy is on the disk, file by
//! file, and only while it is still what was copied. Links are copied as links, never followed.

use crate::trash::{Bin, Trashed};
use std::collections::HashSet;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, FileTimes, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// What to do with a name that is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    KeepBoth,
    /// What was there goes to the trash.
    Replace,
    Skip,
    /// Two folders with one name become one. In it a file takes the place of the one with its name, which
    /// goes to the trash. A file and a folder are both kept.
    Merge,
}

/// Shared with the window that shows it. Only ever read there, except `cancel`.
#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub name: Mutex<String>,
}

impl Progress {
    pub(crate) fn check(&self) -> io::Result<()> {
        if self.cancel.load(Relaxed) { Err(io::Error::from(io::ErrorKind::Interrupted)) } else { Ok(()) }
    }

    pub(crate) fn show(&self, path: &Path) {
        *self.name.lock().unwrap_or_else(|e| e.into_inner()) = display_name(path);
    }

    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Relaxed);
        if total == 0 { 0. } else { (self.done.load(Relaxed) as f32 / total as f32).min(1.) }
    }
}

#[derive(Debug, Clone)]
pub struct Done {
    pub from: PathBuf,
    pub to: PathBuf,
    /// What had this name before, now in the trash.
    pub replaced: Option<Trashed>,
    /// The folder went into one that was there: `to` holds other things too.
    pub joined: Option<Joined>,
}

#[derive(Debug, Clone)]
pub struct Joined {
    /// What came in, item by item.
    pub inside: Vec<Done>,
    /// The permissions and the time of the folder it left, which is there no more.
    gone: Option<(u32, Option<std::time::SystemTime>)>,
}

#[derive(Default, Debug)]
pub struct Outcome {
    pub done: Vec<Done>,
    pub failed: Vec<(PathBuf, String)>,
    pub skipped: usize,
    pub cancelled: bool,
}

pub fn display_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().replace(['\n', '\r', '\t'], "\u{fffd}")
}

/// A folder as a person names it: without the way to their own.
pub fn display_place(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "Home".into(),
        Some(rest) => rest.display().to_string(),
        None => path.display().to_string(),
    }
}

/// The path with its folder resolved and its own name as it is: a link stays the link.
pub fn settled(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| io::Error::other("This folder cannot be moved or changed"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(parent.canonicalize()?.join(name))
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// One name for a file or folder: no path, nothing that has a meaning of its own.
pub fn valid_name(name: &str) -> io::Result<()> {
    if name.trim().is_empty() || name.contains(['/', '\0']) || matches!(name, "." | "..") {
        return Err(io::Error::other("Enter a name without a slash"));
    }
    if name.len() > 255 {
        return Err(io::Error::other("This name is too long"));
    }
    Ok(())
}

/// `a.txt`, `a (2).txt`, `a (3).txt`: the first one that is free in `dir`.
pub fn free_name(dir: &Path, name: &OsStr, folder: bool) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) { return first }
    let bytes = name.as_bytes();
    let split = if folder { bytes.len() } else {
        let dot = |end: usize| bytes[..end].iter().rposition(|b| *b == b'.').filter(|at| *at > 0);
        match dot(bytes.len()) {
            Some(at) => dot(at).filter(|inner| bytes[*inner..at].eq_ignore_ascii_case(b".tar")).unwrap_or(at),
            None => bytes.len(),
        }
    };
    let (stem, end) = bytes.split_at(split);
    // `a (2)` is followed by `a (3)`, not by `a (2) (2)`.
    let stem = stem.strip_suffix(b")").and_then(|s| {
        let at = s.iter().rposition(|b| *b == b'(')?;
        (at > 1 && s[at - 1] == b' ' && at + 1 < s.len() && s[at + 1..].iter().all(u8::is_ascii_digit)).then(|| &s[..at - 1])
    }).unwrap_or(stem);
    (2u64..).map(|n| {
        let mark = format!(" ({n})");
        let room = 255usize.saturating_sub(mark.len() + end.len());
        let mut cut = stem.len().min(room);
        while cut > 0 && cut < stem.len() && stem[cut] & 0xc0 == 0x80 { cut -= 1 }
        dir.join(OsString::from_vec([&stem[..cut], mark.as_bytes(), end].concat()))
    }).find(|path| !exists(path)).expect("a free name")
}

fn c(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

/// Gives `from` the name `to` in one step, or fails and changes nothing if `to` exists.
pub fn place(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (c(from)?, c(to)?);
    // SAFETY: both are NUL-terminated and live until the call returns.
    let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    if result == 0 { return Ok(()) }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) { return Err(error) }
    reserve_and_rename(from, to)
}

/// For file systems without that call: take the name with something empty, then rename over it.
fn reserve_and_rename(from: &Path, to: &Path) -> io::Result<()> {
    let folder = from.symlink_metadata()?.is_dir();
    if folder { fs::create_dir(to)? } else { OpenOptions::new().write(true).create_new(true).open(to)?; }
    fs::rename(from, to).inspect_err(|_| {
        if folder { let _ = fs::remove_dir(to); }
        else if to.symlink_metadata().is_ok_and(|meta| meta.is_file() && meta.len() == 0) { let _ = fs::remove_file(to); }
    })
}

/// A new name in the same folder. Never takes a name that is in use.
pub fn rename(path: &Path, name: &str) -> io::Result<PathBuf> {
    valid_name(name)?;
    let path = settled(path)?;
    let to = path.with_file_name(name);
    if to == path { return Ok(to) }
    match place(&path, &to) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            // Some file systems take `photo` and `Photo` for the same name.
            let (old, new) = (path.symlink_metadata()?, to.symlink_metadata()?);
            let one = (old.dev(), old.ino()) == (new.dev(), new.ino()) && (old.is_dir() || old.nlink() == 1);
            if !one { return Err(io::Error::new(e.kind(), format!("{name} already exists here"))) }
            fs::rename(&path, &to)?;
        }
        result => result?,
    }
    Ok(to)
}

/// The sources whose name is taken in `dir` by something else.
pub fn clashes(sources: &[PathBuf], dir: &Path) -> Vec<PathBuf> {
    let Ok(dir) = dir.canonicalize() else { return Vec::new() };
    sources.iter().filter(|source| {
        let Ok(source) = settled(source) else { return false };
        let to = dir.join(source.file_name().unwrap_or_default());
        to != source && exists(&to)
    }).cloned().collect()
}

/// Held while its program works in it, so that one left behind by a crash can be told apart.
pub(crate) struct Stage(pub(crate) PathBuf, #[allow(dead_code)] Option<File>);

impl Stage {
    pub(crate) fn new(dir: &Path) -> io::Result<Self> {
        let path = tempfile::Builder::new().prefix(".varco-").suffix(".part").tempdir_in(dir)?.keep();
        // Not every file system can hold a folder: the work goes on all the same.
        let held = File::open(&path).ok().filter(|folder| folder.try_lock().is_ok());
        Ok(Self(path, held))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = remove(&self.0);
    }
}

/// Whether this is where a copy or an archive is being made: `Some(true)` while it is, `Some(false)`
/// if its program ended halfway. Nothing is ever only in there: it can be deleted.
pub fn unfinished(path: &Path) -> Option<bool> {
    let name = path.file_name()?.as_bytes();
    if !(name.starts_with(b".varco-") && name.ends_with(b".part") && path.symlink_metadata().ok()?.is_dir()) { return None }
    Some(File::open(path).is_ok_and(|folder| matches!(folder.try_lock(), Err(fs::TryLockError::WouldBlock))))
}

/// Removes for good. A link is removed, never what it points to.
pub fn remove(path: &Path) -> io::Result<()> {
    if !path.symlink_metadata()?.is_dir() { return fs::remove_file(path) }
    unlock(path);
    fs::remove_dir_all(path)
}

/// A folder that its owner may not write cannot be emptied either.
fn unlock(dir: &Path) {
    let Ok(meta) = dir.symlink_metadata() else { return };
    if !meta.is_dir() { return }
    if meta.mode() & 0o700 != 0o700 { let _ = fs::set_permissions(dir, Permissions::from_mode(meta.mode() & 0o7777 | 0o700)); }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) { unlock(&entry.path()) }
    }
}

/// What was read of the source, to know it again before it is removed.
struct Original {
    path: PathBuf,
    folder: bool,
    stamp: (u64, u64, u64, i64, i64),
}

fn stamp(meta: &Metadata) -> (u64, u64, u64, i64, i64) {
    (meta.dev(), meta.ino(), meta.size(), meta.mtime(), meta.mtime_nsec())
}

pub(crate) fn size_of(path: &Path, progress: &Progress) -> io::Result<u64> {
    progress.check()?;
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() { return Ok(if meta.is_file() { meta.len() } else { 0 }) }
    let mut sum = 0;
    for entry in fs::read_dir(path)? { sum += size_of(&entry?.path(), progress)? }
    Ok(sum)
}

/// What the person may still write on the disk of `dir`.
pub fn free_space(dir: &Path) -> Option<u64> {
    let path = c(dir).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path is NUL-terminated and `stat` is as large as the call expects.
    (unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } == 0).then(|| {
        let stat = unsafe { stat.assume_init() };
        stat.f_bavail as u64 * stat.f_frsize as u64
    })
}

fn copy_attributes(from: &File, to: &File) {
    // SAFETY: the buffers are as long as said, and names are the kernel's own, each NUL-terminated.
    unsafe {
        let size = libc::flistxattr(from.as_raw_fd(), std::ptr::null_mut(), 0);
        if size <= 0 { return }
        let mut names = vec![0u8; size as usize];
        let size = libc::flistxattr(from.as_raw_fd(), names.as_mut_ptr().cast(), names.len());
        if size <= 0 { return }
        names.truncate(size as usize);
        for name in names.split_inclusive(|b| *b == 0).filter(|name| name.starts_with(b"user.") && name.ends_with(&[0])) {
            let size = libc::fgetxattr(from.as_raw_fd(), name.as_ptr().cast(), std::ptr::null_mut(), 0);
            if size < 0 { continue }
            let mut value = vec![0u8; size as usize];
            let size = libc::fgetxattr(from.as_raw_fd(), name.as_ptr().cast(), value.as_mut_ptr().cast(), value.len());
            if size >= 0 { libc::fsetxattr(to.as_raw_fd(), name.as_ptr().cast(), value.as_ptr().cast(), size as usize, 0); }
        }
    }
}

fn copy_file(from: &Path, to: &Path, progress: &Progress) -> io::Result<Metadata> {
    // A pipe put in the file's place must not stop the copy, nor a link lead it elsewhere.
    let mut source = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(from)?;
    let meta = source.metadata()?;
    if !meta.is_file() { return Err(io::Error::other("Only files, folders and links can be copied")) }
    let mut target = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
    // SAFETY: both descriptors are open. File systems that cannot share blocks refuse.
    if unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } == 0 {
        progress.done.fetch_add(meta.len(), Relaxed);
    } else {
        let mut buffer = vec![0; 1 << 20];
        loop {
            progress.check()?;
            let n = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            target.write_all(&buffer[..n])?;
            progress.done.fetch_add(n as u64, Relaxed);
        }
    }
    copy_attributes(&source, &target);
    target.set_permissions(Permissions::from_mode(meta.mode() & 0o777))?;
    // A file system may not keep times: the content is what counts.
    let _ = target.set_times(times(&meta));
    Ok(meta)
}

fn times(meta: &Metadata) -> FileTimes {
    let mut times = FileTimes::new();
    if let Ok(at) = meta.modified() { times = times.set_modified(at) }
    if let Ok(at) = meta.accessed() { times = times.set_accessed(at) }
    times
}

fn finish_folder(path: &Path, meta: &Metadata) {
    if let Ok(dir) = File::open(path) { let _ = dir.set_times(times(meta)); }
    let _ = fs::set_permissions(path, Permissions::from_mode(meta.mode() & 0o777));
}

/// `top` keeps the item's own folder writable until it has its final name: to move a folder, one must
/// be allowed to write in it.
fn copy_tree(from: &Path, to: &Path, stage: (u64, u64), top: bool, progress: &Progress, read: &mut Vec<Original>) -> io::Result<()> {
    progress.check()?;
    progress.show(from);
    let meta = from.symlink_metadata()?;
    // One folder can be seen at two paths, and the copy would then read what it writes.
    if (meta.dev(), meta.ino()) == stage { return Err(io::Error::other("a folder cannot go inside itself")) }
    if meta.is_symlink() {
        symlink(fs::read_link(from)?, to)?;
        read.push(Original { path: from.to_owned(), folder: false, stamp: stamp(&meta) });
    } else if meta.is_dir() {
        fs::create_dir(to)?;
        read.push(Original { path: from.to_owned(), folder: true, stamp: stamp(&meta) });
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), stage, false, progress, read)?;
        }
        if !top { finish_folder(to, &meta) }
    } else {
        let meta = copy_file(from, to, progress).map_err(|e| named(from, e))?;
        read.push(Original { path: from.to_owned(), folder: false, stamp: stamp(&meta) });
    }
    Ok(())
}

pub(crate) fn named(path: &Path, error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::Interrupted { return error }
    io::Error::new(error.kind(), format!("{}: {}", display_name(path), plain(&error)))
}

/// Errors in the words of who uses the computer, without a number.
pub fn plain(error: &io::Error) -> String {
    use io::ErrorKind::*;
    match error.kind() {
        // An error with words of its own keeps them.
        _ if error.raw_os_error().is_none() && error.get_ref().is_some() => error.to_string(),
        PermissionDenied => "you do not have permission".into(),
        StorageFull | QuotaExceeded => "there is no space left on the disk".into(),
        ReadOnlyFilesystem => "this disk is read-only".into(),
        NotFound => "it is no longer there".into(),
        AlreadyExists => "the name is already in use".into(),
        FileTooLarge => "the file is too large for this disk".into(),
        ResourceBusy => "it is in use".into(),
        InvalidFilename => "the name is too long or not allowed here".into(),
        _ => {
            let text = error.to_string();
            text.split(" (os error").next().unwrap_or(&text).to_owned()
        }
    }
}

/// The folder a source would join in `dir`: one of its name, and neither of the two a link or within the other.
fn pair(source: &Path, dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let source = settled(source).ok()?;
    let to = dir.canonicalize().ok()?.join(source.file_name()?);
    let (a, b) = (source.symlink_metadata().ok()?, to.symlink_metadata().ok()?);
    let one = (a.dev(), a.ino()) == (b.dev(), b.ino());
    (a.is_dir() && b.is_dir() && !one && !to.starts_with(&source) && !source.starts_with(&to)).then_some((source, to))
}

/// Whether `Clash::Merge` has two folders to make one of.
pub fn joins(source: &Path, dir: &Path) -> bool {
    pair(source, dir).is_some()
}

struct Job<'a> {
    bin: &'a Bin,
    progress: &'a Progress,
    clash: Clash,
}

impl Job<'_> {
    /// Gives a finished item its name. `Ok(None)`: skipped.
    fn land(&self, item: &Path, dir: &Path, name: &OsStr) -> io::Result<Option<(PathBuf, Option<Trashed>)>> {
        let folder = item.symlink_metadata()?.is_dir();
        let mut to = dir.join(name);
        let clash = match self.clash {
            Clash::Merge if folder || to.symlink_metadata().is_ok_and(|meta| meta.is_dir()) => Clash::KeepBoth,
            Clash::Merge => Clash::Replace,
            other => other,
        };
        for _ in 0..64 {
            match place(item, &to) {
                Ok(()) => return Ok(Some((to, None))),
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                Err(_) => match clash {
                    Clash::Skip => return Ok(None),
                    Clash::KeepBoth => to = free_name(dir, name, folder),
                    Clash::Replace | Clash::Merge => {
                        let old = self.bin.put(&to)?;
                        return match place(item, &to) {
                            Ok(()) => Ok(Some((to, Some(old)))),
                            Err(e) => {
                                self.bin.restore(&old)?;
                                Err(e)
                            }
                        };
                    }
                },
            }
        }
        Err(io::Error::other("the folder keeps changing"))
    }

    fn one(&self, source: &Path, dir: &Path, keep: bool) -> io::Result<Option<Done>> {
        self.progress.check()?;
        let source = settled(source)?;
        let meta = source.symlink_metadata()?;
        let name = source.file_name().unwrap_or_default();
        let to = dir.join(name);
        if meta.is_dir() && dir.starts_with(&source) {
            return Err(io::Error::other("a folder cannot go inside itself"));
        }
        if to == source && !keep { return Ok(None) }
        if matches!(self.clash, Clash::Replace | Clash::Merge) && source != to && source.starts_with(&to) {
            return Err(io::Error::other("it would replace the folder it is in"));
        }
        // A copy beside the original always gets a name of its own.
        let own = Job { clash: if to == source { Clash::KeepBoth } else { self.clash }, ..*self };
        if own.clash == Clash::Skip && exists(&to) { return Ok(None) }

        if !keep {
            match own.land(&source, dir, name) {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                result => return Ok(result?.map(|(to, replaced)| Done { from: source, to, replaced, joined: None })),
            }
        }
        let stage = Stage::new(dir)?;
        let item = stage.0.join("item");
        let mut read = Vec::new();
        let own_folder = stage.0.symlink_metadata()?;
        copy_tree(&source, &item, (own_folder.dev(), own_folder.ino()), true, self.progress, &mut read)?;
        if !keep {
            let folder = File::open(&stage.0)?;
            // SAFETY: the descriptor is open. On the disk before the only other copy goes.
            if unsafe { libc::syncfs(folder.as_raw_fd()) } != 0 { return Err(io::Error::last_os_error()) }
            self.progress.check()?;
        }
        let Some((to, replaced)) = own.land(&item, dir, name)? else { return Ok(None) };
        if meta.is_dir() { finish_folder(&to, &meta) }
        let done = Done { from: source, to, replaced, joined: None };
        // The name must be on the disk too, or a power cut could take both.
        if !keep && !(File::open(dir).and_then(|dir| dir.sync_all()).is_ok() && clear(&read)) {
            return Err(Left(done).into());
        }
        Ok(Some(done))
    }

    /// What is in one folder goes into the other, item by item: each has the promises of a single one, and
    /// what stops halfway leaves every file whole in one of the two.
    fn join(&self, source: PathBuf, to: PathBuf, keep: bool, outcome: &mut Outcome) -> io::Result<Option<Done>> {
        self.progress.check()?;
        // Listed first: one folder may be seen at two paths.
        let names = fs::read_dir(&source)?.map(|entry| Ok(entry?.file_name())).collect::<io::Result<Vec<_>>>()?;
        let failed = outcome.failed.len();
        let mut joined = Joined { inside: Vec::new(), gone: None };
        for name in names {
            if outcome.cancelled { break }
            joined.inside.extend(self.each(&source.join(name), &to, keep, outcome));
        }
        if !keep && !outcome.cancelled {
            let meta = source.symlink_metadata()?;
            match fs::remove_dir(&source) {
                Ok(()) => joined.gone = Some((meta.mode() & 0o777, meta.modified().ok())),
                // Something in it has said already why it stays.
                Err(_) if outcome.failed.len() > failed => {}
                Err(e) => outcome.failed.push((source.clone(), plain(&e))),
            }
        }
        let nothing = joined.inside.is_empty() && joined.gone.is_none() && (outcome.cancelled || outcome.failed.len() > failed);
        Ok((!nothing).then_some(Done { from: source, to, replaced: None, joined: Some(joined) }))
    }

    /// One source; whatever is not done is said in the outcome.
    fn each(&self, source: &Path, dir: &Path, keep: bool, outcome: &mut Outcome) -> Option<Done> {
        let folders = if self.clash == Clash::Merge { pair(source, dir) } else { None };
        let result = match folders {
            Some((source, to)) => self.join(source, to, keep, outcome),
            None => self.one(source, dir, keep).inspect(|done| if done.is_none() { outcome.skipped += 1 }),
        };
        match result {
            Ok(done) => done,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                outcome.cancelled = true;
                None
            }
            Err(e) => {
                let left = e.get_ref().and_then(|e| e.downcast_ref::<Left>()).map(|left| left.0.clone());
                outcome.failed.push((source.to_owned(), if left.is_some() { e.to_string() } else { plain(&e) }));
                left
            }
        }
    }

    fn all(&self, sources: &[PathBuf], dir: &Path, keep: bool) -> Outcome {
        let mut outcome = Outcome::default();
        let dir = match dir.canonicalize() {
            Ok(dir) => dir,
            Err(e) => {
                outcome.failed.push((dir.to_owned(), plain(&e)));
                return outcome;
            }
        };
        // Count first what has to be read, so that the bar and the space are known from the start.
        let device = fs::metadata(&dir).map(|meta| meta.dev()).unwrap_or_default();
        let apart = |path: &PathBuf| path.symlink_metadata().is_ok_and(|meta| meta.dev() != device);
        let total: u64 = sources.iter().filter(|path| keep || apart(path)).map(|path| size_of(path, self.progress).unwrap_or_default()).sum();
        self.progress.total.store(total, Relaxed);
        if sources.iter().any(apart) && free_space(&dir).is_some_and(|free| free < total) {
            outcome.failed.push((dir, "there is not enough space on the disk".into()));
            return outcome;
        }
        let mut seen = HashSet::new();
        for source in sources.iter().filter(|source| seen.insert(source.as_path())) {
            if outcome.cancelled { break }
            let done = self.each(source, &dir, keep, &mut outcome);
            outcome.done.extend(done);
        }
        outcome
    }
}

/// The copy is whole, but not everything could be taken away from where it was.
#[derive(Debug)]
struct Left(Done);

impl std::fmt::Display for Left {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("copied, but part of the original changed or could not be removed and is still there")
    }
}

impl std::error::Error for Left {}

impl From<Left> for io::Error {
    fn from(left: Left) -> Self {
        io::Error::other(left)
    }
}

/// Removes what was copied and nothing else. False if something had to stay.
fn clear(read: &[Original]) -> bool {
    let mut whole = true;
    for item in read.iter().rev() {
        whole &= if item.folder {
            fs::remove_dir(&item.path).is_ok()
        } else {
            item.path.symlink_metadata().is_ok_and(|meta| stamp(&meta) == item.stamp) && fs::remove_file(&item.path).is_ok()
        };
    }
    whole
}

pub fn copy_into(sources: &[PathBuf], dir: &Path, clash: Clash, bin: &Bin, progress: &Progress) -> Outcome {
    Job { bin, progress, clash }.all(sources, dir, true)
}

pub fn move_into(sources: &[PathBuf], dir: &Path, clash: Clash, bin: &Bin, progress: &Progress) -> Outcome {
    Job { bin, progress, clash }.all(sources, dir, false)
}

/// Every item, the last one first, whatever happens to the others. Then the first thing that went wrong.
fn each_back(inside: &[Done], back: impl Fn(&Done) -> io::Result<()>) -> io::Result<()> {
    inside.iter().rev().map(|done| back(done).map_err(|e| named(&done.to, e))).fold(Ok(()), |all, one| all.and(one))
}

/// Takes a copy away, into the trash since it may have been changed, and brings back what it replaced.
pub fn copy_back(done: &Done, bin: &Bin) -> io::Result<()> {
    if let Some(joined) = &done.joined { return each_back(&joined.inside, |done| copy_back(done, bin)) }
    bin.put(&done.to)?;
    if let Some(old) = &done.replaced { bin.restore(old)?; }
    Ok(())
}

/// Back to where it was, also from another disk. The place must be free.
pub fn move_back(done: &Done, bin: &Bin, progress: &Progress) -> io::Result<()> {
    if let Some(joined) = &done.joined {
        if joined.gone.is_some() && !done.from.is_dir() { fs::create_dir(&done.from)? }
        let result = each_back(&joined.inside, |done| move_back(done, bin, progress));
        if let Some((mode, time)) = joined.gone {
            if let (Ok(dir), Some(time)) = (File::open(&done.from), time) { let _ = dir.set_modified(time); }
            let _ = fs::set_permissions(&done.from, Permissions::from_mode(mode));
        }
        return result;
    }
    match place(&done.to, &done.from) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            if exists(&done.from) { return Err(io::ErrorKind::AlreadyExists.into()) }
            let dir = done.from.parent().ok_or(io::ErrorKind::NotFound)?;
            let moved = move_into(std::slice::from_ref(&done.to), dir, Clash::Skip, bin, progress);
            if let Some((_, why)) = moved.failed.into_iter().next() { return Err(io::Error::other(why)) }
            let landed = moved.done.into_iter().next().ok_or(io::ErrorKind::AlreadyExists)?.to;
            if landed != done.from { place(&landed, &done.from)? }
        }
        result => result?,
    }
    if let Some(old) = &done.replaced { bin.restore(old)?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_is_in_use_until_its_program_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let mut stage = Stage::new(tmp.path()).unwrap();
        assert_eq!(unfinished(&stage.0), Some(true));
        // As when the program is gone.
        stage.1 = None;
        assert_eq!(unfinished(&stage.0), Some(false));
        let path = stage.0.clone();
        drop(stage);
        assert_eq!((path.exists(), unfinished(&path), unfinished(tmp.path())), (false, None, None));
    }

    #[test]
    fn only_what_was_copied_is_taken_away() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dir");
        fs::create_dir(&dir).unwrap();
        for name in ["same", "changed"] { fs::write(dir.join(name), "one").unwrap() }
        let mut read = Vec::new();
        copy_tree(&dir, &tmp.path().join("copy"), (0, 0), true, &Progress::default(), &mut read).unwrap();
        fs::write(dir.join("changed"), "longer").unwrap();
        fs::write(dir.join("added"), "new").unwrap();
        assert!(!clear(&read));
        assert!(!dir.join("same").exists());
        assert_eq!(fs::read_to_string(dir.join("changed")).unwrap(), "longer");
        assert_eq!(fs::read_to_string(dir.join("added")).unwrap(), "new");
    }

    #[test]
    fn a_folder_seen_at_two_paths_does_not_copy_its_own_copy() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("stage")).unwrap();
        let stage = tmp.path().join("stage").metadata().unwrap();
        let copy = copy_tree(tmp.path(), &tmp.path().join("stage/item"), (stage.dev(), stage.ino()), true, &Progress::default(), &mut Vec::new());
        assert!(copy.is_err());
    }

    #[test]
    fn a_name_is_reserved_where_the_kernel_cannot_refuse_it() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |name: &str| tmp.path().join(name);
        fs::write(at("file"), "file").unwrap();
        fs::write(at("taken"), "taken").unwrap();
        fs::create_dir(at("dir")).unwrap();
        fs::write(at("dir/in"), "in").unwrap();
        for from in ["file", "dir"] {
            assert_eq!(reserve_and_rename(&at(from), &at("taken")).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        }
        reserve_and_rename(&at("file"), &at("moved")).unwrap();
        reserve_and_rename(&at("dir"), &at("moved dir")).unwrap();
        assert!(reserve_and_rename(&at("moved dir"), &at("moved dir/inside")).is_err());
        assert_eq!(fs::read_to_string(at("moved")).unwrap(), "file");
        assert_eq!(fs::read_to_string(at("moved dir/in")).unwrap(), "in");
        assert_eq!(fs::read_to_string(at("taken")).unwrap(), "taken");
        assert_eq!(fs::read_dir(at("moved dir")).unwrap().count(), 1);
    }
}

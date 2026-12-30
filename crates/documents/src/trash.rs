//! The trash that Linux desktops share, by the freedesktop.org specification: what one of them throws
//! away, another can put back.

use crate::transfer::{free_name, place, remove, settled};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The user's trash. Each disk has a part of it, so that throwing away never copies.
#[derive(Clone, Debug)]
pub struct Bin {
    home: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Where it is now.
    pub path: PathBuf,
    /// Where it was.
    pub original: PathBuf,
    /// Local time, `2026-12-30T10:20:30`.
    pub deleted: String,
    info: PathBuf,
    /// Where its disk begins, for one that is not in the trash of the home folder.
    top: Option<PathBuf>,
}

fn uid() -> u32 {
    // SAFETY: it has no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

fn now() -> String {
    let mut time = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: `time` is written by localtime_r, which reads the seconds given.
    let t = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        libc::localtime_r(&seconds, time.as_mut_ptr());
        time.assume_init()
    };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec)
}

/// As in the address of a file.
pub fn encode(path: &Path) -> String {
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

pub fn decode(text: &str) -> PathBuf {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = (bytes[at] == b'%').then(|| bytes.get(at + 1..at + 3)).flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(byte.unwrap_or(bytes[at]));
        at += if byte.is_some() { 3 } else { 1 };
    }
    OsString::from_vec(out).into()
}

/// A folder of ours that nobody else can read, and not a link to elsewhere.
fn private(dir: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = dir.symlink_metadata()?;
    if meta.is_dir() && meta.uid() == uid() { Ok(()) } else { Err(io::Error::other("the trash of this disk cannot be used")) }
}

/// Where the disk that has this folder begins.
fn top(dir: &Path) -> io::Result<PathBuf> {
    let device = fs::metadata(dir)?.dev();
    let mut top = dir;
    while let Some(parent) = top.parent() {
        if fs::metadata(parent)?.dev() != device { break }
        top = parent;
    }
    Ok(top.to_owned())
}

/// `dir` without the links that lead to it. One on a disk from elsewhere must not lead outside the disk.
fn within(top: &Path, dir: &Path) -> io::Result<PathBuf> {
    // What is not there yet is made in the nearest folder that is.
    let there = dir.ancestors().find(|dir| dir.symlink_metadata().is_ok()).ok_or(io::ErrorKind::NotFound)?;
    let real = there.canonicalize()?;
    if !real.starts_with(top.canonicalize()?) { return Err(io::Error::other("its folder is now a link to another disk")) }
    Ok(real.join(dir.strip_prefix(there).map_err(io::Error::other)?))
}

/// Every place where a disk is, from the kernel's list.
pub fn mounts() -> Vec<PathBuf> {
    let list = fs::read("/proc/self/mountinfo").unwrap_or_default();
    list.split(|b| *b == b'\n').filter_map(|line| {
        // Reading an automatic mount would connect it.
        if line.windows(10).any(|part| part == b" - autofs ") { return None }
        let field = line.split(|b| *b == b' ').nth(4)?;
        let mut path = Vec::new();
        let mut at = 0;
        while at < field.len() {
            let octal = (field[at] == b'\\').then(|| field.get(at + 1..at + 4)).flatten()
                .and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok());
            path.push(octal.unwrap_or(field[at]));
            at += if octal.is_some() { 4 } else { 1 };
        }
        Some(PathBuf::from(OsString::from_vec(path)))
    }).collect()
}

impl Bin {
    pub fn user() -> io::Result<Self> {
        Ok(Self::at(crate::data_dir().ok_or_else(|| io::Error::other("No data folder"))?.join("Trash")))
    }

    /// A trash of one's own, as for a test.
    pub fn at(home: PathBuf) -> Self {
        Self { home }
    }

    /// Nothing is copied and nothing is overwritten: the item is renamed within its disk.
    pub fn put(&self, path: &Path) -> io::Result<Trashed> {
        let path = settled(path)?;
        let device = path.symlink_metadata()?.dev();
        if self.home.canonicalize().is_ok_and(|home| home.starts_with(&path) || path.starts_with(&home))
            || std::env::home_dir().and_then(|home| home.canonicalize().ok()).is_some_and(|home| home.starts_with(&path))
        {
            return Err(io::Error::other("this folder is needed and cannot go to the trash"));
        }
        fs::create_dir_all(self.home.parent().unwrap_or(&self.home))?;
        private(&self.home)?;
        if fs::metadata(&self.home)?.dev() == device {
            match self.put_in(&self.home, &path, path.clone(), None) {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                result => return result,
            }
        }
        let top = top(path.parent().unwrap_or(Path::new("/")))?;
        let inside = path.strip_prefix(&top).map_err(io::Error::other)?.to_owned();
        let shared = top.join(".Trash");
        let usable = shared.symlink_metadata().is_ok_and(|meta| meta.is_dir() && meta.mode() & 0o1000 != 0);
        let mut trash = shared.join(uid().to_string());
        if !usable || private(&trash).is_err() {
            trash = top.join(format!(".Trash-{}", uid()));
            private(&trash).map_err(|_| io::Error::other("this disk has no trash. Press Shift+Delete to delete it for good"))?;
        }
        let mut item = self.put_in(&trash, &path, inside, Some(top))?;
        item.original = path;
        Ok(item)
    }

    fn put_in(&self, trash: &Path, path: &Path, original: PathBuf, top: Option<PathBuf>) -> io::Result<Trashed> {
        let (files, infos) = (trash.join("files"), trash.join("info"));
        private(&files)?;
        private(&infos)?;
        // Its name in here is for nobody to read: it only has to be free, with room for the ending.
        let name = path.file_name().unwrap_or_default().as_bytes();
        let name = &name[..name.len().min(230)];
        let deleted = now();
        for n in 1..=u32::MAX {
            let mut name = name.to_vec();
            if n > 1 { name.extend(format!(".{n}").bytes()) }
            let target = files.join(OsStr::from_bytes(&name));
            if target.symlink_metadata().is_ok() { continue }
            name.extend(b".trashinfo");
            let info = infos.join(OsStr::from_bytes(&name));
            // The note of where it was comes first: nothing is ever in here without one.
            let mut file = match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                file => file?,
            };
            let written = write!(file, "[Trash Info]\nPath={}\nDeletionDate={deleted}\n", encode(&original)).and_then(|()| file.sync_all());
            match written.and_then(|()| place(path, &target)) {
                Ok(()) => return Ok(Trashed { path: target, original, deleted, info, top }),
                Err(e) => {
                    let _ = fs::remove_file(&info);
                    if e.kind() != io::ErrorKind::AlreadyExists { return Err(e) }
                }
            }
        }
        Err(io::Error::other("the trash is full"))
    }

    fn list_in(trash: &Path, top: Option<&Path>, out: &mut Vec<Trashed>) {
        // Nor may it pass off files that are elsewhere as thrown away: emptying the trash deletes them.
        let real = |dir: &Path| dir.symlink_metadata().is_ok_and(|meta| meta.is_dir());
        if top.is_some() && !["files", "info"].iter().all(|name| real(&trash.join(name))) { return }
        for entry in fs::read_dir(trash.join("info")).into_iter().flatten().flatten() {
            let info = entry.path();
            let Some(name) = info.file_name().and_then(|name| name.as_bytes().strip_suffix(b".trashinfo")) else { continue };
            let path = trash.join("files").join(OsStr::from_bytes(name));
            if path.symlink_metadata().is_err() { continue }
            let Ok(text) = fs::read_to_string(&info) else { continue };
            let value = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
            let Some(original) = value("Path").map(decode) else { continue };
            let original = match top {
                // A disk from elsewhere must not choose places outside itself.
                Some(top) if original.components().all(|part| matches!(part, std::path::Component::Normal(_))) => top.join(original),
                None if original.is_absolute() => original,
                _ => continue,
            };
            out.push(Trashed { path, original, deleted: value("DeletionDate").unwrap_or_default().to_owned(), info, top: top.map(Path::to_owned) });
        }
    }

    /// Everything thrown away, on all disks, the latest first.
    pub fn list(&self) -> Vec<Trashed> {
        let mut out = Vec::new();
        Self::list_in(&self.home, None, &mut out);
        let mut mounts = mounts();
        mounts.sort();
        mounts.dedup();
        for top in mounts {
            let shared = top.join(".Trash");
            let linked = shared.symlink_metadata().is_ok_and(|meta| meta.is_symlink());
            for trash in [top.join(format!(".Trash-{}", uid())), shared.join(uid().to_string())] {
                if linked && trash.starts_with(&shared) { continue }
                if trash.symlink_metadata().is_ok_and(|meta| meta.is_dir() && meta.uid() == uid()) {
                    Self::list_in(&trash, Some(&top), &mut out);
                }
            }
        }
        out.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| a.path.cmp(&b.path)));
        out.dedup_by(|a, b| a.path == b.path);
        out
    }

    /// Gives the finished `part`, in the same folder, the name the person chose. A file that has it goes
    /// to the trash, and comes back if the name cannot be given. If this fails, `part` is removed.
    pub fn land(&self, part: &Path, path: &Path) -> io::Result<()> {
        let landed = match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => place(part, path),
            Err(e) => Err(e),
            Ok(meta) if meta.is_dir() => Err(io::ErrorKind::IsADirectory.into()),
            Ok(_) => self.put(path).and_then(|old| {
                place(part, path).inspect_err(|_| {
                    let _ = self.restore(&old);
                })
            }),
        };
        landed.inspect_err(|_| {
            let _ = fs::remove_file(part);
        })
    }

    /// Back where it was, beside whatever has its name now.
    pub fn restore(&self, item: &Trashed) -> io::Result<PathBuf> {
        let folder = item.path.symlink_metadata()?.is_dir();
        let dir = item.original.parent().ok_or(io::ErrorKind::NotFound)?;
        let dir = &match &item.top { Some(top) => within(top, dir)?, None => dir.to_owned() };
        fs::create_dir_all(dir)?;
        let name = item.original.file_name().ok_or(io::ErrorKind::NotFound)?;
        loop {
            let to = free_name(dir, name, folder);
            match place(&item.path, &to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                result => result?,
            }
            let _ = fs::remove_file(&item.info);
            return Ok(to);
        }
    }

    /// For good.
    pub fn purge(&self, item: &Trashed) -> io::Result<()> {
        remove(&item.path)?;
        fs::remove_file(&item.info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_disk_reaches_nothing_outside_itself_through_its_links() {
        let tmp = tempfile::tempdir().unwrap();
        let (disk, home) = (tmp.path().join("disk"), tmp.path().join("home"));
        let trash = disk.join(".Trash-1000");
        for dir in [&home, &trash.join("files"), &trash.join("info")] { fs::create_dir_all(dir).unwrap() }
        symlink(&home, disk.join("Holiday")).unwrap();
        symlink(home.join("new"), disk.join("Later")).unwrap();
        let list = || {
            let mut found = Vec::new();
            Bin::list_in(&trash, Some(&disk), &mut found);
            found
        };
        let bin = Bin::at(tmp.path().join("bin"));
        for (place, stays) in [("Holiday/.bash_aliases", true), ("Holiday/a/b", true), ("Later/b", true), ("Work/2026/b", false), ("b", false)] {
            fs::write(trash.join("files/photo"), "from the disk").unwrap();
            fs::write(trash.join("info/photo.trashinfo"), format!("[Trash Info]\nPath={place}\nDeletionDate=2026-12-01T10:00:00\n")).unwrap();
            assert_eq!(bin.restore(&list()[0]).is_err(), stays, "{place}");
            assert_eq!((trash.join("files/photo").exists(), disk.join(place).exists()), (stays, !stays), "{place}");
        }
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);

        // A trash that is itself a link would have the person's own files deleted with it.
        fs::write(home.join("photo"), "the person's").unwrap();
        fs::remove_dir_all(trash.join("files")).unwrap();
        symlink(&home, trash.join("files")).unwrap();
        fs::write(trash.join("info/photo.trashinfo"), "[Trash Info]\nPath=photo\n").unwrap();
        assert!(list().is_empty());
    }
}

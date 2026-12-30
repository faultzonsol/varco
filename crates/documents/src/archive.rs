//! Compressed archives: what is in one, taking it out, and making one.
//!
//! An archive comes from anywhere and nothing it says is believed. Everything is written in a new, hidden
//! folder, where files are only ever created. A name with `..` is left out. Links are made last, when
//! nothing more is written, and only those that stay inside what is taken out. The result gets a free name
//! in one step, or nothing appears at all.

use crate::transfer::{Progress, Stage, display_name, free_name, free_space, named, place, settled, size_of};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileTimes, OpenOptions, Permissions};
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ENDINGS: [&str; 15] = [
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst", ".zip", ".tar", ".gz", ".bz2", ".xz", ".zst",
];
const MOST_ITEMS: usize = 1_000_000;
const MOST_DEEP: usize = 128;
/// What the headers of one item may take, long names and all.
const MOST_HEAD: u64 = 4 << 20;

/// The name without the ending of an archive. `None`: not one that can be read here.
fn stem(name: &str) -> Option<&str> {
    ENDINGS.iter().find_map(|end| {
        let at = name.len().checked_sub(end.len())?;
        (at > 0 && name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(end)).then(|| &name[..at])
    })
}

/// Whether a file of this name is an archive that can be read here.
pub fn reads(name: &str) -> bool {
    stem(name).is_some()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub folder: bool,
    /// Not known before it is taken out, for a single file that was compressed.
    pub bytes: Option<u64>,
}

#[derive(Debug, Default)]
pub struct Contents {
    pub entries: Vec<Entry>,
    /// There are more than were asked for.
    pub more: bool,
}

#[derive(Debug)]
pub struct Extracted {
    pub to: PathBuf,
    /// Items that would have gone outside the folder, or are neither files, folders nor links.
    pub left_out: usize,
}

enum What {
    Folder,
    File,
    Link(PathBuf),
    /// Another name of a file that came before.
    Same(PathBuf),
    Other,
}

struct Head {
    path: PathBuf,
    what: What,
    bytes: Option<u64>,
    mode: u32,
    time: Option<SystemTime>,
}

fn broken(error: io::Error) -> io::Error {
    if error.raw_os_error().is_some() || error.kind() == io::ErrorKind::Interrupted { return error }
    io::Error::other("the archive is damaged, or of a kind that cannot be read here")
}

fn zip_error(error: zip::result::ZipError) -> io::Error {
    use zip::result::ZipError::*;
    match error {
        Io(error) => broken(error),
        InvalidPassword => io::Error::other("the archive is locked with a password"),
        UnsupportedArchive(why) if why.to_ascii_lowercase().contains("password") => io::Error::other("the archive is locked with a password"),
        error => broken(io::Error::other(error.to_string())),
    }
}

/// The file of the archive. It counts what is read of it, and stops when it is told to.
struct Source<'a> {
    file: File,
    stop: &'a AtomicBool,
    read: &'a AtomicU64,
}

impl Read for Source<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // Not `Interrupted`, after which readers try again.
        if self.stop.load(Relaxed) { return Err(io::Error::other("stopped")) }
        let n = self.file.read(buffer)?;
        self.read.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// Lets through only so much between two items: a header of ten gigabytes must not fill the memory.
struct Gate<'a, R> {
    inner: R,
    left: &'a AtomicU64,
    stop: &'a AtomicBool,
}

impl<R: Read> Read for Gate<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.left.load(Relaxed);
        if left == 0 || self.stop.load(Relaxed) { return Err(io::ErrorKind::InvalidData.into()) }
        let most = buffer.len().min(left.min(1 << 20) as usize);
        let n = self.inner.read(&mut buffer[..most])?;
        self.left.store(left - n as u64, Relaxed);
        Ok(n)
    }
}

fn fill(source: &mut impl Read, most: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(most as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The sum that the first block of a tar has of itself, or an empty one.
fn is_tar(block: &[u8]) -> bool {
    if block.len() < 512 { return false }
    if block.iter().all(|byte| *byte == 0) { return true }
    let sum: u32 = block.iter().enumerate().map(|(at, byte)| if (148..156).contains(&at) { 32 } else { u32::from(*byte) }).sum();
    let said: String = block[148..156].iter().map(|byte| *byte as char).filter(|c| c.is_digit(8)).collect();
    u32::from_str_radix(&said, 8) == Ok(sum)
}

type Visit<'v> = &'v mut dyn FnMut(Head, &mut dyn Read) -> io::Result<bool>;

/// Every item in its order, until `visit` says it is enough.
fn each(file: &Path, stop: &AtomicBool, read: &AtomicU64, visit: Visit) -> io::Result<()> {
    walk(file, stop, read, visit).map_err(|e| if stop.load(Relaxed) { io::ErrorKind::Interrupted.into() } else { e })
}

fn walk(path: &Path, stop: &AtomicBool, read: &AtomicU64, visit: Visit) -> io::Result<()> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() { return Err(io::Error::other("it is not a regular file")) }
    let mut source = Source { file, stop, read };
    let magic = fill(&mut source, 6)?;
    source.seek(SeekFrom::Start(0))?;
    let source = BufReader::with_capacity(1 << 16, source);
    let mut packed = true;
    let mut inner: Box<dyn Read + '_> = match &magic[..] {
        [b'P', b'K', ..] => return walk_zip(source, visit),
        [0x1f, 0x8b, ..] => Box::new(flate2::bufread::MultiGzDecoder::new(source)),
        [b'B', b'Z', b'h', ..] => Box::new(bzip2::bufread::MultiBzDecoder::new(source)),
        // Kilobytes: what the strongest setting of `xz` needs, and some more.
        [0xfd, b'7', b'z', b'X', b'Z', 0] => Box::new(lzma_rust2::XzReader::new_mem_limit(source, true, 256 << 10)),
        [0x28, 0xb5, 0x2f, 0xfd, ..] => Box::new(zstd::stream::read::Decoder::with_buffer(source)?),
        _ => { packed = false; Box::new(source) }
    };
    let first = fill(&mut inner, 512).map_err(broken)?;
    if is_tar(&first) { return walk_tar(Cursor::new(first).chain(inner), stop, visit) }
    if !packed { return Err(broken(io::ErrorKind::InvalidData.into())) }
    // One file, compressed by itself.
    let name = display_name(path);
    let head = Head { path: stem(&name).unwrap_or(&name).into(), what: What::File, bytes: None, mode: 0o644, time: meta.modified().ok() };
    visit(head, &mut Cursor::new(first).chain(inner)).map(drop)
}

fn walk_zip(source: impl Read + Seek, visit: Visit) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(source).map_err(zip_error)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(zip_error)?;
        // Many write UTF-8 without saying so.
        let mut name = match std::str::from_utf8(entry.name_raw()) {
            Ok(name) => name.to_owned(),
            Err(_) => entry.name().map_err(zip_error)?.into_owned(),
        };
        if !name.contains('/') { name = name.replace('\\', "/") }
        let what = if entry.is_symlink() { What::Link(OsString::from_vec(fill(&mut entry, 4096).map_err(broken)?).into()) }
            else if entry.is_dir() || name.ends_with('/') { What::Folder }
            else { What::File };
        let usual = if matches!(what, What::Folder) { 0o755 } else { 0o644 };
        let head = Head {
            path: name.into(), what, bytes: Some(entry.size()), time: entry.last_modified().and_then(|time| from_clock(&time)),
            mode: entry.unix_mode().map(|mode| mode & 0o777).filter(|mode| *mode != 0).unwrap_or(usual),
        };
        if !visit(head, &mut entry)? { break }
    }
    Ok(())
}

fn walk_tar(source: impl Read, stop: &AtomicBool, visit: Visit) -> io::Result<()> {
    let left = AtomicU64::new(MOST_HEAD);
    let mut tar = tar::Archive::new(Gate { inner: source, left: &left, stop });
    for entry in tar.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let bytes = |path: &[u8]| PathBuf::from(OsStr::from_bytes(path));
        let link = entry.link_name_bytes().map(|path| bytes(&path));
        let kind = entry.header().entry_type();
        let path = bytes(&entry.path_bytes());
        let what = match link {
            Some(to) if kind.is_symlink() => What::Link(to),
            Some(to) if kind.is_hard_link() => What::Same(to),
            _ if kind.is_dir() || kind.is_file() && path.as_os_str().as_bytes().ends_with(b"/") => What::Folder,
            _ if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() => What::File,
            // Said about the whole archive.
            _ if kind.is_pax_global_extensions() => continue,
            _ => What::Other,
        };
        let head = Head {
            path, what, bytes: Some(entry.size()), mode: entry.header().mode().unwrap_or(0o644) & 0o777,
            time: entry.header().mtime().ok().and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at))),
        };
        // A file with holes says its full size, and takes less here.
        let here = if kind.is_gnu_sparse() { entry.header().entry_size().unwrap_or(0) } else { entry.size() };
        left.store(here.saturating_add(MOST_HEAD), Relaxed);
        if !visit(head, &mut entry)? { break }
    }
    Ok(())
}

/// The time on the clock of whoever made the archive, taken as one of here: a zip does not say more.
fn from_clock(time: &zip::DateTime) -> Option<SystemTime> {
    // SAFETY: all zeros is a valid `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday) = (i32::from(time.year()) - 1900, i32::from(time.month()) - 1, i32::from(time.day()));
    (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (time.hour().into(), time.minute().into(), time.second().into(), -1);
    // SAFETY: it is written and lives until the call returns.
    let at = unsafe { libc::mktime(&mut tm) };
    UNIX_EPOCH.checked_add(Duration::from_secs(at.try_into().ok()?))
}

fn to_clock(meta: &fs::Metadata) -> zip::DateTime {
    let at: libc::time_t = meta.mtime();
    // SAFETY: as above, for both.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&at, &mut tm) }.is_null() { return zip::DateTime::default() }
    zip::DateTime::from_date_and_time((tm.tm_year + 1900) as u16, tm.tm_mon as u8 + 1, tm.tm_mday as u8, tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec as u8).unwrap_or_default()
}

/// The way of an item from the folder it is taken out to, or `None` if it would leave it.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut way = PathBuf::new();
    let mut deep = 0;
    for part in path.components() {
        match part {
            Component::Normal(name) if !name.as_bytes().contains(&0) => { way.push(name); deep += 1 }
            Component::RootDir | Component::CurDir => {}
            _ => return None,
        }
    }
    (deep <= MOST_DEEP).then_some(way)
}

/// Whether a link stays in the folder that is `base` steps down. Its own folder is a real one, so each `..` it
/// begins with is one step up. After a name there may be none: the name can be another link.
fn stays(way: &Path, to: &Path, base: usize) -> bool {
    let Some(room) = way.components().count().checked_sub(base + 1) else { return false };
    let up = to.components().take_while(|part| *part == Component::ParentDir).count();
    let rest = to.components().skip(up).all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    !to.as_os_str().is_empty() && to.as_os_str().len() < 4096 && up <= room && rest
}

/// What is in the archive, up to `most` items.
pub fn list(file: &Path, most: usize, stop: &AtomicBool) -> io::Result<Contents> {
    let mut contents = Contents::default();
    each(file, stop, &AtomicU64::new(0), &mut |head, _| {
        let Some(path) = inside(&head.path).filter(|path| !path.as_os_str().is_empty()) else { return Ok(true) };
        contents.more = contents.entries.len() == most;
        if !contents.more { contents.entries.push(Entry { path, folder: matches!(head.what, What::Folder), bytes: if matches!(head.what, What::File) { head.bytes } else { None } }) }
        Ok(!contents.more)
    })?;
    Ok(contents)
}

struct Unpack<'a> {
    root: PathBuf,
    progress: &'a Progress,
    /// What the disk has left for it.
    room: u64,
    items: usize,
    left_out: usize,
    folders: Vec<(PathBuf, u32, Option<SystemTime>)>,
    links: Vec<(PathBuf, PathBuf)>,
}

/// What only this one item is to blame for.
fn odd(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory | io::ErrorKind::InvalidFilename | io::ErrorKind::InvalidInput)
        || matches!(error.raw_os_error(), Some(libc::ENAMETOOLONG | libc::EINVAL | libc::EILSEQ))
}

impl Unpack<'_> {
    /// Makes the folders on the way. Never goes through a link, nor over a file.
    fn folder(&self, way: &Path) -> io::Result<PathBuf> {
        let mut at = self.root.clone();
        for part in way.components() {
            at.push(part);
            match fs::create_dir(&at) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && at.symlink_metadata()?.is_dir() => {}
                result => result?,
            }
        }
        Ok(at)
    }

    fn write(&mut self, way: &Path, head: &Head, content: &mut dyn Read) -> io::Result<()> {
        let parent = self.folder(way.parent().unwrap_or(Path::new("")))?;
        let name = way.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        // Two of one name are both kept.
        let to = free_name(&parent, name, false);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&to)?;
        let mut buffer = vec![0; 1 << 18];
        loop {
            self.progress.check()?;
            let n = match content.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(broken(e)),
            };
            self.room = self.room.checked_sub(n as u64).ok_or(io::ErrorKind::StorageFull)?;
            file.write_all(&buffer[..n])?;
        }
        // Never open to others for writing, nor closed to its owner.
        file.set_permissions(Permissions::from_mode(head.mode & 0o755 | 0o600))?;
        if let Some(time) = head.time { let _ = file.set_times(FileTimes::new().set_modified(time)); }
        Ok(())
    }

    fn one(&mut self, head: Head, content: &mut dyn Read) -> io::Result<bool> {
        self.progress.check()?;
        self.progress.show(&head.path);
        self.items += 1;
        if self.items > MOST_ITEMS { return Err(io::Error::other("there are too many files in it")) }
        // Names take room too.
        self.room = self.room.checked_sub(4096).ok_or(io::ErrorKind::StorageFull)?;
        let Some(way) = inside(&head.path) else { self.left_out += 1; return Ok(true) };
        if way.as_os_str().is_empty() { return Ok(true) }
        let made = match &head.what {
            What::Folder => self.folder(&way).map(|_| self.folders.push((way, head.mode, head.time))),
            What::File => self.write(&way, &head, content),
            What::Link(to) => { self.links.push((way, to.clone())); Ok(()) }
            What::Same(to) => inside(to).ok_or(io::ErrorKind::InvalidInput.into()).and_then(|to| {
                // There are no links in the way yet.
                let to = self.root.join(to);
                if !to.symlink_metadata().is_ok_and(|meta| meta.is_file()) { return Err(io::ErrorKind::InvalidInput.into()) }
                let parent = self.folder(way.parent().unwrap_or(Path::new("")))?;
                fs::hard_link(to, free_name(&parent, way.file_name().unwrap_or_default(), false))
            }),
            What::Other => Err(io::ErrorKind::InvalidInput.into()),
        };
        match made {
            Ok(()) => {}
            Err(e) if odd(&e) => self.left_out += 1,
            Err(e) => return Err(named(&head.path, e)),
        }
        Ok(true)
    }

    /// The links, the permissions and the times. Gives the one item at the top, if there is only one.
    fn finish(&mut self) -> io::Result<Option<OsString>> {
        let mut tops = fs::read_dir(&self.root)?.map(|entry| Ok(entry?.file_name())).collect::<io::Result<HashSet<_>>>()?;
        let made = tops.len();
        tops.extend(self.links.iter().filter_map(|(way, _)| Some(way.iter().next()?.to_owned())));
        let alone = if made == 1 && tops.len() == 1 { tops.into_iter().next() } else { None };
        // A link must stay in what lands: in that one folder, if it is all there is.
        let base = usize::from(alone.as_ref().is_some_and(|top| self.root.join(top).is_dir()));
        for (way, to) in std::mem::take(&mut self.links) {
            self.progress.check()?;
            let made = if stays(&way, &to, base) {
                self.folder(way.parent().unwrap_or(Path::new(""))).and_then(|dir| symlink(&to, dir.join(way.file_name().unwrap_or_default())))
            } else { Err(io::ErrorKind::InvalidInput.into()) };
            match made {
                Err(e) if odd(&e) => self.left_out += 1,
                result => result?,
            }
        }
        // The inner ones first: a time changes with what is made inside.
        self.folders.sort_by_key(|(way, ..)| std::cmp::Reverse(way.components().count()));
        for (way, mode, time) in &self.folders {
            let Ok(dir) = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(self.root.join(way)) else { continue };
            if let Some(time) = time { let _ = dir.set_modified(*time); }
            let _ = dir.set_permissions(Permissions::from_mode(mode & 0o755 | 0o700));
        }
        Ok(alone)
    }
}

/// Takes everything out beside what is in `dir`: one folder, or the one item there is. It never takes a name
/// that is in use, and what fails or is stopped leaves nothing.
pub fn extract(file: &Path, dir: &Path, progress: &Progress) -> io::Result<Extracted> {
    let dir = dir.canonicalize()?;
    progress.total.store(file.metadata()?.len(), Relaxed);
    progress.done.store(0, Relaxed);
    let stage = Stage::new(&dir)?;
    let root = stage.0.join("item");
    fs::create_dir(&root)?;
    // An archive of a few bytes can hold more than any disk: it must not fill this one to the last.
    let room = free_space(&dir).map_or(u64::MAX, |free| free - free / 20);
    let mut unpack = Unpack { root, progress, room, items: 0, left_out: 0, folders: vec![], links: vec![] };
    each(file, &progress.cancel, &progress.done, &mut |head, content| unpack.one(head, content))?;
    let alone = unpack.finish()?;
    if fs::read_dir(&unpack.root)?.next().is_none() {
        return Err(io::Error::other(if unpack.left_out > 0 { "nothing in it can be taken out safely" } else { "there is nothing in it" }));
    }
    let own = display_name(file);
    let (item, name) = match alone {
        Some(top) => (unpack.root.join(&top), top),
        None => (unpack.root.clone(), OsString::from(stem(&own).unwrap_or(&own))),
    };
    Ok(Extracted { to: land(&item, &dir, &name)?, left_out: unpack.left_out })
}

fn land(item: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
    let folder = item.symlink_metadata()?.is_dir();
    for _ in 0..64 {
        let to = free_name(dir, name, folder);
        match place(item, &to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => return result.map(|()| to),
        }
    }
    Err(io::Error::other("the folder keeps changing"))
}

struct Pack<'a> {
    zip: zip::ZipWriter<File>,
    stage: (u64, u64),
    progress: &'a Progress,
}

impl Pack<'_> {
    fn add(&mut self, path: &Path, name: &str) -> io::Result<()> {
        self.progress.check()?;
        self.progress.show(path);
        let meta = path.symlink_metadata()?;
        if (meta.dev(), meta.ino()) == self.stage { return Ok(()) }
        let options = zip::write::SimpleFileOptions::default().unix_permissions(meta.mode() & 0o777).last_modified_time(to_clock(&meta));
        let text = |name: &OsStr| name.to_str().map(str::to_owned).ok_or_else(|| io::Error::other("a zip cannot hold this name"));
        if meta.is_symlink() {
            self.zip.add_symlink(name, text(fs::read_link(path)?.as_os_str())?, options)?;
        } else if meta.is_dir() {
            self.zip.add_directory(format!("{name}/"), options)?;
            let mut inside = fs::read_dir(path)?.map(|entry| Ok(entry?.file_name())).collect::<io::Result<Vec<_>>>()?;
            inside.sort();
            for one in inside {
                let path = path.join(&one);
                let one = text(&one).map_err(|e| named(&path, e))?;
                self.add(&path, &format!("{name}/{one}"))?;
            }
        } else {
            self.file(path, name, options).map_err(|e| named(path, e))?;
        }
        Ok(())
    }

    fn file(&mut self, path: &Path, name: &str, options: zip::write::SimpleFileOptions) -> io::Result<()> {
        let mut source = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        let meta = source.metadata()?;
        if !meta.is_file() { return Err(io::Error::other("only files, folders and links can be compressed")) }
        self.zip.start_file(name, options.large_file(meta.len() > 3 << 30))?;
        let mut buffer = vec![0; 1 << 18];
        loop {
            self.progress.check()?;
            let n = match source.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            self.zip.write_all(&buffer[..n])?;
            self.progress.done.fetch_add(n as u64, Relaxed);
        }
    }
}

/// A new zip in `dir` with everything in `sources`. It never takes a name that is in use, and what fails or is
/// stopped leaves nothing. The sources stay as they are.
pub fn compress(sources: &[PathBuf], dir: &Path, name: &str, progress: &Progress) -> io::Result<PathBuf> {
    let dir = dir.canonicalize()?;
    progress.total.store(sources.iter().map(|path| size_of(path, progress).unwrap_or_default()).sum(), Relaxed);
    let stage = Stage::new(&dir)?;
    let item = stage.0.join("item");
    let own = stage.0.symlink_metadata()?;
    let mut pack = Pack { zip: zip::ZipWriter::new(File::create_new(&item)?), stage: (own.dev(), own.ino()), progress };
    let mut used = HashSet::new();
    for source in sources {
        let source = settled(source)?;
        let whole = source.file_name().and_then(OsStr::to_str).ok_or_else(|| named(&source, io::Error::other("a zip cannot hold this name")))?;
        // Items found in many folders may share a name.
        let (before, end) = match whole.rfind('.') { Some(at) if at > 0 => whole.split_at(at), _ => (whole, "") };
        let name = std::iter::once(whole.to_owned()).chain((2..).map(|n| format!("{before} ({n}){end}"))).find(|name| !used.contains(name)).unwrap_or_default();
        pack.add(&source, &name)?;
        used.insert(name);
    }
    pack.zip.finish()?.sync_all()?;
    land(&item, &dir, OsStr::new(&format!("{name}.zip")))
}

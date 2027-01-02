//! What is in a folder, in the trash, or found below a folder. Read off the window thread.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::SystemTime;
use varco_documents::transfer::{display_name, display_place, settled, unfinished};
use varco_documents::trash::{Bin, Trashed};
use varco_documents::{Kind, archive, formats::{by_name, kind_of}};

/// More than anyone reads. The search says when it stops here.
pub const FOUND: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    Folder(PathBuf),
    Trash,
}

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub link: bool,
    pub bytes: Option<u64>,
    pub modified: Option<SystemTime>,
    /// For what is not in the folder on show: where it is, or where it was.
    pub place: Option<String>,
    pub trashed: Option<Trashed>,
}

impl Item {
    /// Broken links and names that are not text stay in the list: the path is never made from the name.
    pub fn read(path: PathBuf) -> Self {
        let own = path.symlink_metadata().ok();
        let link = own.as_ref().is_some_and(|meta| meta.is_symlink());
        let meta = if link { fs::metadata(&path).ok() } else { own };
        Self {
            name: display_name(&path),
            folder: meta.as_ref().is_some_and(|meta| meta.is_dir()),
            link,
            bytes: meta.as_ref().filter(|meta| meta.is_file()).map(|meta| meta.len()),
            modified: meta.and_then(|meta| meta.modified().ok()),
            path,
            place: None,
            trashed: None,
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        if self.folder { None } else { kind_of(&self.name) }
    }

    /// Whether what is in it can be taken out here.
    pub fn archive(&self) -> bool {
        !self.folder && self.bytes.is_some() && archive::reads(&self.name)
    }

    /// In words, for the list.
    pub fn kind_name(&self) -> String {
        if self.folder { return "Folder".into() }
        if crate::appimage::matches(&self.path) { return "AppImage".into() }
        match self.kind() {
            Some(Kind::Markdown) => "Markdown".into(),
            Some(Kind::Table(_)) => "Table".into(),
            Some(Kind::Notebook) => "Notebook".into(),
            Some(Kind::Html) => "Web page".into(),
            Some(Kind::Image) => "Picture".into(),
            Some(Kind::Video) => "Video".into(),
            Some(Kind::Audio) => "Audio".into(),
            Some(Kind::Pdf) => "PDF".into(),
            Some(Kind::External(word)) => word[..1].to_uppercase() + &word[1..],
            None => match self.name.rsplit_once('.') {
                Some((name, end)) if !name.is_empty() && !end.is_empty() && end.len() <= 8 => format!("{} file", end.to_uppercase()),
                _ => "File".into(),
            },
        }
    }

    pub fn glyph(&self) -> &'static str {
        if self.folder { "folder-filled" } else { glyph_of(&self.name) }
    }
}

pub fn glyph_of(name: &str) -> &'static str {
    if crate::appimage::matches(Path::new(name)) { return "package" }
    match kind_of(name) {
        Some(Kind::Image) => "image",
        Some(Kind::Video) => "film",
        Some(Kind::Audio) => "music",
        Some(Kind::Pdf) => "book-open",
        Some(Kind::Html) => "globe",
        Some(Kind::External("archive")) => "file-archive",
        Some(Kind::Markdown | Kind::Notebook) => "notebook-pen",
        Some(Kind::External("document")) => "file-text",
        Some(Kind::Table(_) | Kind::External("spreadsheet")) => "table",
        _ if name.ends_with(".txt") || name.ends_with(".log") => "file-text",
        _ => "file",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    #[default]
    Name,
    Modified,
    Size,
    Kind,
}

impl Sort {
    pub const ALL: [(Sort, &str); 4] = [(Sort::Name, "Name"), (Sort::Modified, "Modified"), (Sort::Size, "Size"), (Sort::Kind, "Kind")];
}

/// Folders first, whatever the order.
pub fn arrange(items: &mut [Item], sort: Sort, down: bool) {
    items.sort_by(|a, b| {
        let order = match sort {
            Sort::Name => by_name(&a.name, &b.name),
            // The latest and the largest are what one looks for: they come first.
            Sort::Modified => b.modified.cmp(&a.modified),
            Sort::Size => b.bytes.cmp(&a.bytes),
            Sort::Kind => a.kind_name().cmp(&b.kind_name()),
        };
        b.folder.cmp(&a.folder).then(if down { order.reverse() } else { order }).then_with(|| by_name(&a.name, &b.name))
    });
}

#[derive(Default)]
pub struct Listing {
    pub items: Vec<Item>,
    /// Left out because their name begins with a dot.
    pub hidden: usize,
}

pub fn list(at: &At, hidden: bool, bin: &Bin) -> io::Result<Listing> {
    let At::Folder(dir) = at else {
        let items = bin.list().into_iter().map(|trashed| Item {
            name: display_name(&trashed.original),
            place: trashed.original.parent().map(display_place),
            trashed: Some(trashed.clone()),
            ..Item::read(trashed.path)
        }).collect();
        return Ok(Listing { items, hidden: 0 });
    };
    let mut listing = Listing::default();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        match unfinished(&entry.path()) {
            Some(true) => continue,
            // Its program ended halfway. It takes room and nobody else will remove it: it is always shown.
            Some(false) => {
                listing.items.push(Item { name: "Unfinished copy".into(), ..Item::read(entry.path()) });
                continue;
            }
            None => {}
        }
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if !hidden && name.starts_with(b".") {
            listing.hidden += 1;
            continue;
        }
        listing.items.push(Item::read(entry.path()));
    }
    Ok(listing)
}

/// Changes when something is added, removed or renamed in the folder.
pub fn stamp(at: &At, bin_changes: u64) -> Option<(u64, i64, i64)> {
    match at {
        At::Folder(dir) => fs::metadata(dir).ok().map(|meta| (meta.ino(), meta.mtime(), meta.mtime_nsec())),
        At::Trash => Some((bin_changes, 0, 0)),
    }
}

/// The names with all of the words, at any depth, given as they are found. False: there are more.
pub fn search(root: &Path, words: &str, hidden: bool, stop: &AtomicBool, mut found: impl FnMut(Item)) -> bool {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let mut folders = std::collections::VecDeque::from([root.to_owned()]);
    let mut left = FOUND;
    // Near ones first: what one looks for is seldom at the bottom.
    while let Some(dir) = folders.pop_front() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stop.load(Relaxed) { return true }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !hidden && name.starts_with('.') { continue }
            let path = entry.path();
            // Links are named but not entered, and the kernel's own trees are no files of anyone.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && !["/proc", "/sys", "/dev"].iter().any(|tree| path == Path::new(tree)) {
                folders.push_back(path.clone());
            }
            if words.iter().all(|word| name.contains(word)) {
                if left == 0 { return false }
                left -= 1;
                let place = dir.strip_prefix(root).ok().filter(|dir| !dir.as_os_str().is_empty()).map(|dir| dir.display().to_string());
                found(Item { place: Some(place.unwrap_or_default()), ..Item::read(path) });
            }
        }
    }
    true
}

/// The size of everything in it, links not followed.
pub fn weigh(path: &Path, stop: &AtomicBool) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut left = vec![path.to_owned()];
    while let Some(path) = left.pop() {
        if stop.load(Relaxed) { break }
        let Ok(meta) = path.symlink_metadata() else { continue };
        if meta.is_dir() {
            left.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|entry| entry.path()));
        } else {
            bytes += meta.len();
            files += 1;
        }
    }
    (bytes, files)
}

/// What a person writes in the path field.
pub fn location(value: &str, current: &Path, home: &Path) -> PathBuf {
    let value = value.trim();
    let path = match value.strip_prefix("file://") {
        Some(address) => varco_documents::trash::decode(address),
        None => PathBuf::from(value),
    };
    match path.strip_prefix("~") {
        Ok(relative) => home.join(relative),
        Err(_) => current.join(path),
    }
}

/// A folder to show, and the file to select in it when the path is a file's.
pub fn resolve(path: PathBuf) -> io::Result<(PathBuf, Option<PathBuf>)> {
    let path = if path.components().any(|part| matches!(part, Component::CurDir | Component::ParentDir)) { path.canonicalize()? } else { path };
    if fs::metadata(&path)?.is_dir() { return Ok((path, None)) }
    let path = settled(&path)?;
    Ok((path.parent().unwrap_or(Path::new("/")).to_owned(), Some(path)))
}

pub fn display_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if value < 1000. { break }
        value /= 1000.;
        unit = next;
    }
    if unit == "B" { format!("{bytes} B") } else if value < 9.95 { format!("{value:.1} {unit}").replace(".0 ", " ") } else { format!("{value:.0} {unit}") }
}

pub fn items_of(count: usize) -> String {
    if count == 1 { "1 item".into() } else { format!("{count} items") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use tempfile::tempdir;

    #[test]
    fn folders_come_first_and_numbers_in_their_order() {
        let tmp = tempdir().unwrap();
        for name in ["photo 10.png", "Photo 9.png", "photo 009.png", "alpha", ".hidden", ".varco-ab.part"] { fs::write(tmp.path().join(name), name).unwrap() }
        fs::create_dir(tmp.path().join("work")).unwrap();
        let at = At::Folder(tmp.path().to_owned());
        let bin = Bin::at(tmp.path().join("work/Trash"));
        let mut listing = list(&at, false, &bin).unwrap();
        assert_eq!(listing.hidden, 2);
        arrange(&mut listing.items, Sort::Name, false);
        let names = |items: &[Item]| items.iter().map(|item| item.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&listing.items), ["work", "alpha", "Photo 9.png", "photo 009.png", "photo 10.png"]);
        arrange(&mut listing.items, Sort::Size, false);
        assert_eq!(names(&listing.items)[..2], ["work", "photo 009.png"]);
        arrange(&mut listing.items, Sort::Name, true);
        assert_eq!(names(&listing.items)[..2], ["work", "photo 10.png"]);
        assert_eq!(list(&at, true, &bin).unwrap().items.len(), 7);
    }

    #[test]
    fn a_copy_that_a_crash_left_halfway_is_shown() {
        let tmp = tempdir().unwrap();
        let part = tmp.path().join(".varco-ab.part");
        fs::create_dir(&part).unwrap();
        let names = || {
            let listing = list(&At::Folder(tmp.path().to_owned()), false, &Bin::at(tmp.path().join("Trash"))).unwrap();
            listing.items.into_iter().map(|item| (item.name, item.path)).collect::<Vec<_>>()
        };
        let held = fs::File::open(&part).unwrap();
        held.lock().unwrap();
        assert_eq!(names(), []);
        drop(held);
        assert_eq!(names(), [("Unfinished copy".to_owned(), part.clone())]);
    }

    #[test]
    fn odd_names_and_broken_links_stay_in_the_list() {
        let tmp = tempdir().unwrap();
        let odd = tmp.path().join(std::ffi::OsStr::from_bytes(b"bad\xff\n"));
        fs::write(&odd, "x").unwrap();
        std::os::unix::fs::symlink("nowhere", tmp.path().join("broken")).unwrap();
        let bin = Bin::at(tmp.path().join("Trash"));
        let items = list(&At::Folder(tmp.path().to_owned()), false, &bin).unwrap().items;
        assert!(items.iter().any(|item| item.path == odd && item.name == "bad\u{fffd}\u{fffd}"));
        assert!(items.iter().any(|item| item.link && item.bytes.is_none()));
        bin.put(&odd).unwrap();
        let mut trash = list(&At::Trash, false, &bin).unwrap().items;
        // The other disks of this machine have a trash too.
        trash.retain(|item| item.trashed.as_ref().is_some_and(|item| item.original.starts_with(tmp.path())));
        assert_eq!((trash.len(), &*trash[0].name), (1, "bad\u{fffd}\u{fffd}"));
    }

    #[test]
    fn the_search_goes_down_and_stops() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("a/b/.git")).unwrap();
        for name in ["a/Summer photo.png", "a/b/photo of summer", "a/b/.git/summer photo", "winter photo"] { fs::write(tmp.path().join(name), "").unwrap() }
        std::os::unix::fs::symlink(tmp.path(), tmp.path().join("a/loop")).unwrap();
        let stop = AtomicBool::new(false);
        let mut found = Vec::new();
        assert!(search(tmp.path(), " PHOTO summer", false, &stop, |item| found.push((item.name, item.place.unwrap()))));
        assert_eq!(found, [("Summer photo.png".into(), "a".into()), ("photo of summer".into(), "a/b".into())]);
        stop.store(true, Relaxed);
        search(tmp.path(), "photo", false, &stop, |_| panic!("stopped"));
        assert_eq!(weigh(tmp.path(), &AtomicBool::new(false)).1, 5);
    }

    #[test]
    fn a_typed_path_may_be_short() {
        let (here, home) = (Path::new("/tmp"), Path::new("/home/me"));
        assert_eq!(location("~/a", here, home), Path::new("/home/me/a"));
        assert_eq!(location(" b ", here, home), Path::new("/tmp/b"));
        assert_eq!(location("file:///a%20b", here, home), Path::new("/a b"));
        let tmp = tempdir().unwrap();
        let file = tmp.path().canonicalize().unwrap().join("x");
        fs::write(&file, "").unwrap();
        assert_eq!(resolve(file.clone()).unwrap(), (file.parent().unwrap().to_owned(), Some(file)));
        assert!(resolve(tmp.path().join("none")).is_err());
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!([999, 1500, 25_400_000].map(display_size), ["999 B", "1.5 KB", "25 MB"]);
    }
}

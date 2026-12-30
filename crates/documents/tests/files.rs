#![cfg(target_os = "linux")]
//! What is asked of everything that touches people's files: whatever goes wrong, nothing is lost.

use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use tempfile::{TempDir, tempdir, tempdir_in};
use varco_documents::{Document, transfer::*, trash::{Bin, Trashed}};

struct Place {
    tmp: TempDir,
    bin: Bin,
}

impl Place {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        for dir in ["from", "to"] { fs::create_dir(tmp.path().join(dir)).unwrap() }
        let bin = Bin::at(tmp.path().join("Trash"));
        Self { tmp, bin }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.tmp.path().join(path)
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// What is in this trash. The list also has those of the other disks, where other tests are at work.
    fn trashed(&self) -> Vec<Trashed> {
        self.bin.list().into_iter().filter(|item| item.path.starts_with(self.tmp.path())).collect()
    }

    fn copy(&self, from: &[PathBuf], clash: Clash) -> Outcome {
        copy_into(from, &self.at("to"), clash, &self.bin, &Progress::default())
    }

    fn shift(&self, from: &[PathBuf], clash: Clash) -> Outcome {
        move_into(from, &self.at("to"), clash, &self.bin, &Progress::default())
    }
}

/// Every path under `dir` with what it holds.
fn tree(dir: &Path) -> Vec<(PathBuf, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = path.symlink_metadata().unwrap();
            let what = if meta.is_symlink() { format!("link {}", fs::read_link(&path).unwrap().display()) }
                else if meta.is_dir() { walk(root, &path, out); "folder".into() }
                else if meta.is_file() { fs::read_to_string(&path).unwrap() }
                else { "special".into() };
            out.push((path.strip_prefix(root).unwrap().to_owned(), format!("{:o} {what}", meta.mode() & 0o777)));
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn pipe(path: &Path) {
    assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
}

/// A folder on a disk other than the one of the temporary files, where there is one.
fn other_disk(place: &Place) -> Option<TempDir> {
    let other = tempdir_in("/dev/shm").ok()?;
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    (device(other.path()) != device(place.tmp.path())).then_some(other)
}

/// A folder with what usually goes wrong: links, a folder nobody may write, an empty one.
fn varied(root: &Path) {
    fs::create_dir_all(root.join("locked")).unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("a.txt"), "caffè").unwrap();
    fs::write(root.join("locked/b"), "b").unwrap();
    symlink("a.txt", root.join("link")).unwrap();
    symlink("nowhere", root.join("broken")).unwrap();
    symlink("..", root.join("up")).unwrap();
    fs::set_permissions(root.join("a.txt"), Permissions::from_mode(0o640)).unwrap();
    fs::set_permissions(root.join("locked"), Permissions::from_mode(0o555)).unwrap();
}

#[test]
fn a_copy_is_the_same_and_leaves_the_original() {
    let place = Place::new();
    let source = place.at("from/album");
    varied(&source);
    let before = tree(&place.at("from"));
    let outcome = place.copy(&[source.clone()], Clash::Skip);
    assert!(outcome.failed.is_empty(), "{outcome:?}");
    assert_eq!(outcome.done.len(), 1);
    assert_eq!(tree(&place.at("to")), before);
    assert_eq!(tree(&place.at("from")), before);
    let time = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    assert_eq!(time(&source.join("a.txt")), time(&place.at("to/album/a.txt")));
    assert_eq!(time(&source), time(&place.at("to/album")));
}

#[test]
fn a_name_that_exists_is_never_overwritten() {
    for keep in [true, false] {
        let place = Place::new();
        let run = |sources: &[PathBuf], clash| if keep { place.copy(sources, clash) } else { place.shift(sources, clash) };
        let source = place.write("from/a.txt", "new");
        place.write("to/a.txt", "old");
        assert_eq!(clashes(&[source.clone()], &place.at("to")), [source.clone()]);

        assert_eq!(run(&[source.clone()], Clash::Skip).skipped, 1);
        assert_eq!(fs::read_to_string(&source).unwrap(), "new");
        let both = run(&[source.clone()], Clash::KeepBoth);
        assert_eq!(both.done[0].to, place.at("to/a (2).txt").canonicalize().unwrap());
        assert_eq!(fs::read_to_string(place.at("to/a.txt")).unwrap(), "old");

        place.write("from/a.txt", "newer");
        let replaced = run(&[source.clone()], Clash::Replace);
        assert_eq!(fs::read_to_string(place.at("to/a.txt")).unwrap(), "newer");
        let trashed = place.trashed();
        assert_eq!(trashed.len(), 1);
        assert_eq!(fs::read_to_string(&trashed[0].path).unwrap(), "old");
        assert_eq!(replaced.done[0].replaced.as_ref(), Some(&trashed[0]));
        if !keep {
            move_back(&replaced.done[0], &place.bin, &Progress::default()).unwrap();
            assert_eq!(fs::read_to_string(&source).unwrap(), "newer");
            assert_eq!(fs::read_to_string(place.at("to/a.txt")).unwrap(), "old");
            assert!(place.trashed().is_empty());
        }
    }
}

#[test]
fn a_copy_that_fails_or_is_stopped_leaves_no_trace() {
    let place = Place::new();
    let source = place.at("from/album");
    varied(&source);
    pipe(&source.join("pipe"));
    let before = tree(&place.at("from"));
    let good = place.write("from/z.txt", "z");
    let outcome = place.copy(&[source.clone(), good.clone()], Clash::Replace);
    assert_eq!(outcome.failed.len(), 1, "{outcome:?}");
    assert_eq!(tree(&place.at("to")).len(), 1, "the good one is there, of the other nothing");
    fs::remove_file(&good).unwrap();
    assert_eq!(tree(&place.at("from")), before);

    let progress = Progress::default();
    progress.cancel.store(true, Relaxed);
    let outcome = copy_into(&[source], &place.at("to"), Clash::KeepBoth, &place.bin, &progress);
    assert!(outcome.cancelled && outcome.done.is_empty());
    assert_eq!(tree(&place.at("to")).len(), 1);
}

#[test]
fn a_failed_replacement_keeps_what_was_there() {
    let place = Place::new();
    let source = place.at("from/album");
    fs::create_dir(&source).unwrap();
    pipe(&source.join("pipe"));
    place.write("to/album/old", "old");
    let before = tree(&place.at("to"));
    assert_eq!(place.copy(&[source], Clash::Replace).failed.len(), 1);
    assert_eq!(tree(&place.at("to")), before);
    assert!(place.trashed().is_empty());
}

#[test]
fn a_folder_never_goes_inside_itself_nor_over_the_one_it_is_in() {
    let place = Place::new();
    place.write("to/one/two/one/deep", "deep");
    symlink(place.at("to/one/two"), place.at("from/alias")).unwrap();
    let before = tree(&place.at("to"));
    for dir in [place.at("to/one"), place.at("to/one/two"), place.at("from/alias")] {
        for run in [copy_into, move_into] {
            let outcome = run(&[place.at("to/one")], &dir, Clash::Replace, &place.bin, &Progress::default());
            assert_eq!(outcome.failed.len(), 1, "{outcome:?}");
        }
    }
    // to/one/two/one would replace to/one, which holds it.
    for run in [copy_into, move_into] {
        assert_eq!(run(&[place.at("to/one/two/one")], &place.at("to"), Clash::Replace, &place.bin, &Progress::default()).failed.len(), 1);
    }
    assert_eq!(tree(&place.at("to")), before);
}

#[test]
fn the_same_folder_copies_beside_and_moves_nothing() {
    let place = Place::new();
    let file = place.write("to/a.txt", "a");
    for clash in [Clash::Replace, Clash::Skip, Clash::KeepBoth] {
        assert_eq!(place.shift(&[file.clone()], clash).skipped, 1);
        assert_eq!(place.copy(&[file.clone()], clash).done.len(), 1);
    }
    assert!(clashes(&[file], &place.at("to")).is_empty());
    let names: Vec<_> = tree(&place.at("to")).into_iter().map(|(path, _)| path).collect();
    assert_eq!(names, ["a (2).txt", "a (3).txt", "a (4).txt", "a.txt"].map(PathBuf::from));
    assert!(place.trashed().is_empty());
}

#[test]
fn links_move_as_links() {
    let place = Place::new();
    let target = place.write("from/target/file", "safe");
    symlink(place.at("from/target"), place.at("from/link")).unwrap();
    assert_eq!(place.shift(&[place.at("from/link")], Clash::Skip).done.len(), 1);
    assert_eq!(fs::read_link(place.at("to/link")).unwrap(), place.at("from/target"));
    let trashed = place.bin.put(&place.at("to/link")).unwrap();
    place.bin.purge(&trashed).unwrap();
    symlink(place.at("from/target"), place.at("to/link")).unwrap();
    remove(&place.at("to/link")).unwrap();
    assert_eq!(fs::read_to_string(target).unwrap(), "safe");
}

#[test]
fn between_disks_the_original_goes_last() {
    let place = Place::new();
    let Some(other) = other_disk(&place) else { return };
    let source = other.path().join("album");
    varied(&source);
    let before = tree(other.path());
    let outcome = place.shift(&[source.clone()], Clash::Skip);
    // The locked folder does not let its file go: both are kept, and it is said.
    assert_eq!((outcome.done.len(), outcome.failed.len()), (1, 1), "{outcome:?}");
    assert_eq!(tree(&place.at("to")), before);
    assert_eq!(fs::read_to_string(source.join("locked/b")).unwrap(), "b");
    remove(&source).unwrap();

    fs::create_dir(&source).unwrap();
    fs::write(source.join("a"), "a").unwrap();
    symlink("a", source.join("link")).unwrap();
    let outcome = place.shift(&[source.clone()], Clash::KeepBoth);
    assert!(outcome.failed.is_empty(), "{outcome:?}");
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(place.at("to/album (2)/link")).unwrap(), "a");
    move_back(&outcome.done[0], &place.bin, &Progress::default()).unwrap();
    assert_eq!(fs::read_to_string(source.join("a")).unwrap(), "a");
    assert!(!place.at("to/album (2)").exists());

    pipe(&source.join("pipe"));
    let before = tree(other.path());
    assert_eq!(place.shift(&[source], Clash::KeepBoth).failed.len(), 1);
    assert_eq!(tree(other.path()), before);
}

/// Run by hand on a small disk: `VARCO_SMALL_DISK=/mnt/small cargo test -p varco-documents -- --ignored`.
#[test]
#[ignore]
fn a_full_disk_loses_nothing() {
    let small = tempdir_in(std::env::var_os("VARCO_SMALL_DISK").unwrap()).unwrap();
    let place = Place::new();
    let file = place.write("from/big", &"x".repeat(8 << 20));
    let sum = |dir: &Path| tree(dir).len();
    for run in [copy_into, move_into] {
        let outcome = run(&[file.clone()], small.path(), Clash::Replace, &place.bin, &Progress::default());
        assert!(outcome.failed[0].1.contains("space"), "{outcome:?}");
        assert_eq!((sum(small.path()), fs::metadata(&file).unwrap().len()), (0, 8 << 20));
    }
    // Copies within the disk are not counted beforehand: the disk fills on the way.
    fs::write(small.path().join("half"), vec![b'x'; 600 << 10]).unwrap();
    let outcome = copy_into(&[small.path().join("half")], small.path(), Clash::KeepBoth, &place.bin, &Progress::default());
    assert!(outcome.failed[0].1.contains("space"), "{outcome:?}");
    assert_eq!(sum(small.path()), 1);
    let mut document = Document::open(&place.write("from/note", "note")).unwrap();
    document.save("changed").unwrap();
    let note = small.path().join("note");
    fs::write(&note, "short").unwrap();
    let mut document = Document::open(&note).unwrap();
    assert!(document.save(&"y".repeat(900 << 10)).is_err());
    assert_eq!(fs::read_to_string(&note).unwrap(), "short");
}

#[test]
fn new_names_are_free_and_keep_their_ending() {
    let place = Place::new();
    let dir = place.at("to");
    let next = |name: &[u8], folder| {
        fs::write(dir.join(OsStr::from_bytes(name)), "").unwrap();
        free_name(&dir, OsStr::from_bytes(name), folder).file_name().unwrap().as_bytes().to_owned()
    };
    assert_eq!(next(b"a.txt", false), b"a (2).txt");
    assert_eq!(next(b"a (2).txt", false), b"a (3).txt");
    assert_eq!(next(b"b.tar.gz", false), b"b (2).tar.gz");
    assert_eq!(next(b".profile", false), b".profile (2)");
    assert_eq!(next(b"v1.5", true), b"v1.5 (2)");
    assert_eq!(next(b"(2)", false), b"(2) (2)");
    assert_eq!(next(b"\xff.txt", false), b"\xff (2).txt");
    let long = "è".repeat(125) + ".txt";
    let name = next(long.as_bytes(), false);
    assert!(name.len() <= 255 && std::str::from_utf8(&name).unwrap().ends_with("è (2).txt"));
}

#[test]
fn renaming_refuses_a_taken_name_and_a_path() {
    let place = Place::new();
    let file = place.write("to/a.txt", "a");
    place.write("to/b.txt", "b");
    for name in ["b.txt", "", " ", ".", "..", "../x", "to/x", "x\0"] {
        assert!(rename(&file, name).is_err(), "{name:?}");
    }
    assert_eq!(fs::read_to_string(place.at("to/b.txt")).unwrap(), "b");
    let renamed = rename(&file, "A.txt").unwrap();
    assert_eq!(fs::read_to_string(renamed).unwrap(), "a");
    assert!(!file.exists());
}

#[test]
fn the_trash_gives_everything_back() {
    let place = Place::new();
    let odd = place.at("from").join(OsStr::from_bytes(b"100% \xff\nname"));
    fs::write(&odd, "odd").unwrap();
    let first = place.write("from/a.txt", "first");
    place.bin.put(&first).unwrap();
    place.write("from/a.txt", "second");
    place.bin.put(&first).unwrap();
    place.bin.put(&odd).unwrap();
    varied(&place.at("from/album"));
    let album = tree(&place.at("from"));
    place.bin.put(&place.at("from/album")).unwrap();
    assert!(tree(&place.at("from")).is_empty());

    let list = place.trashed();
    assert_eq!(list.len(), 4);
    assert!(list.iter().all(|item| item.deleted.len() == 19));
    let find = |path: &Path| list.iter().filter(|item| item.original == path.parent().unwrap().canonicalize().unwrap().join(path.file_name().unwrap())).collect::<Vec<_>>();
    place.bin.restore(find(&odd)[0]).unwrap();
    assert_eq!(fs::read_to_string(&odd).unwrap(), "odd");
    fs::remove_file(&odd).unwrap();
    place.bin.restore(find(&place.at("from/album"))[0]).unwrap();
    assert_eq!(tree(&place.at("from")), album);

    // Its folder is gone, and then the name is taken.
    remove(&place.at("from")).unwrap();
    let both: Vec<_> = list.iter().filter(|item| item.original.ends_with("a.txt")).map(|item| place.bin.restore(item).unwrap()).collect();
    assert!(both[0].ends_with("a.txt") && both[1].ends_with("a (2).txt"));
    let mut texts = both.iter().map(|path| fs::read_to_string(path).unwrap()).collect::<Vec<_>>();
    texts.sort();
    assert_eq!(texts, ["first", "second"]);
    assert!(place.trashed().is_empty());

    let gone = place.bin.put(&both[0]).unwrap();
    place.bin.purge(&gone).unwrap();
    assert!(tree(&place.at("Trash/files")).is_empty() && tree(&place.at("Trash/info")).is_empty());
}

#[test]
fn the_trash_refuses_itself_and_says_why_it_cannot() {
    let place = Place::new();
    let file = place.write("from/a", "a");
    place.bin.put(&file).unwrap();
    for path in [place.at("Trash"), place.at("Trash/files"), place.tmp.path().to_owned(), PathBuf::from("/")] {
        assert!(place.bin.put(&path).is_err());
    }
    let file = place.write("from/a", "a");
    fs::set_permissions(place.at("from"), Permissions::from_mode(0o555)).unwrap();
    // Root may do it all the same.
    if place.bin.put(&file).is_err() {
        assert_eq!(fs::read_to_string(&file).unwrap(), "a");
        assert_eq!(tree(&place.at("Trash/info")).len(), 1);
    }
    fs::set_permissions(place.at("from"), Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn another_disk_has_its_own_trash() {
    let place = Place::new();
    let Some(other) = other_disk(&place) else { return };
    let file = other.path().join("a b.txt");
    fs::write(&file, "there").unwrap();
    let item = place.bin.put(&file).unwrap();
    assert!(!file.exists() && item.path.starts_with("/dev/shm"));
    assert!(place.bin.list().contains(&item));
    assert_eq!(place.bin.restore(&item).unwrap(), file);
    assert_eq!(fs::read_to_string(&file).unwrap(), "there");
}

#[test]
fn a_document_replaced_on_purpose_keeps_the_other_in_the_trash() {
    let place = Place::new();
    let path = place.write("from/note.txt", "one\r\n");
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    let mut document = Document::open(&path).unwrap();
    assert!(!document.changed());
    fs::write(&path, "theirs").unwrap();
    assert!(document.changed());
    assert!(document.save("mine\n").is_err());
    document.replace("mine\n", &place.bin).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine\r\n");
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&place.trashed()[0].path).unwrap(), "theirs");
    assert!(!document.changed());
    document.save("again").unwrap();
    symlink(&path, place.at("from/link")).unwrap();
    let mut saved_as = Document::new(place.at("from/link"));
    saved_as.replace("through the link", &place.bin).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "through the link");
}

#[test]
fn two_folders_become_one_and_undo_parts_them() {
    for (keep, apart) in [(true, false), (false, false), (true, true), (false, true)] {
        let place = Place::new();
        let other = if apart { let Some(other) = other_disk(&place) else { continue }; Some(other) } else { None };
        let to = other.as_ref().map_or(place.at("to"), |dir| dir.path().to_owned());
        let put = |path: &str, text: &str| {
            fs::create_dir_all(to.join(path).parent().unwrap()).unwrap();
            fs::write(to.join(path), text).unwrap();
        };
        let source = place.at("from/album");
        place.write("from/album/same.txt", "new");
        place.write("from/album/only new.txt", "new");
        place.write("from/album/deep/er/same.txt", "new deep");
        place.write("from/album/whole/in.txt", "in");
        place.write("from/album/file or folder", "a file");
        symlink("same.txt", source.join("link")).unwrap();
        fs::create_dir(place.at("outside")).unwrap();
        // A link to a folder is not a folder to go into.
        place.write("from/album/elsewhere/x", "x");
        put("album/same.txt", "old");
        put("album/only old.txt", "old");
        put("album/deep/er/same.txt", "old deep");
        put("album/file or folder/in", "a folder");
        symlink(place.at("outside"), to.join("album/elsewhere")).unwrap();
        fs::set_permissions(&source, Permissions::from_mode(0o750)).unwrap();
        let (before, there) = (tree(&place.at("from")), tree(&to));

        assert!(joins(&source, &to));
        let run = if keep { copy_into } else { move_into };
        let outcome = run(&[source.clone()], &to, Clash::Merge, &place.bin, &Progress::default());
        assert!(outcome.failed.is_empty() && !outcome.cancelled, "{outcome:?}");
        let read = |path: &str| fs::read_to_string(to.join("album").join(path)).unwrap();
        assert_eq!((read("same.txt"), read("only old.txt"), read("only new.txt")), ("new".into(), "old".into(), "new".into()));
        assert_eq!((read("deep/er/same.txt"), read("whole/in.txt")), ("new deep".into(), "in".into()));
        assert_eq!((read("file or folder/in"), read("file or folder (2)")), ("a folder".into(), "a file".into()));
        assert!(to.join("album/link").is_symlink() && to.join("album/elsewhere").is_symlink());
        assert_eq!((read("elsewhere (2)/x"), fs::read_dir(place.at("outside")).unwrap().count()), ("x".into(), 0));
        if keep { assert_eq!(tree(&place.at("from")), before) } else { assert!(!source.exists()) }

        let back = outcome.done.iter().map(|done| if keep { copy_back(done, &place.bin) } else { move_back(done, &place.bin, &Progress::default()) });
        for result in back { result.unwrap() }
        assert_eq!(tree(&place.at("from")), before, "copied: {keep}, on another disk: {apart}");
        assert_eq!(tree(&to), there, "copied: {keep}, on another disk: {apart}");
        // What undoing a copy put in the trash of the other disk.
        for item in place.bin.list() { if item.original.starts_with(&to) { place.bin.purge(&item).unwrap() } }
    }
}

#[test]
fn a_merge_that_fails_or_stops_leaves_every_file_in_one_place() {
    let place = Place::new();
    for name in ["a", "b", "c"] { place.write(&format!("from/album/{name}"), "new"); }
    place.write("to/album/b", "old");
    pipe(&place.at("from/album/pipe"));
    let outcome = place.copy(&[place.at("from/album")], Clash::Merge);
    assert_eq!((outcome.failed.len(), outcome.done.len()), (1, 1), "{outcome:?}");
    copy_back(&outcome.done[0], &place.bin).unwrap();
    assert_eq!(fs::read_to_string(place.at("to/album/b")).unwrap(), "old");
    assert_eq!(fs::read_dir(place.at("to/album")).unwrap().count(), 1);

    let progress = Progress::default();
    progress.cancel.store(true, Relaxed);
    let outcome = move_into(&[place.at("from/album")], &place.at("to"), Clash::Merge, &place.bin, &progress);
    assert!(outcome.cancelled && outcome.done.is_empty());
    assert_eq!(fs::read_dir(place.at("from/album")).unwrap().count(), 4);

    // A folder is not merged with itself, nor with one that holds it.
    place.write("to/one/two/one/deep", "deep");
    for (source, dir) in [("to/one", "to"), ("to/one/two/one", "to"), ("to/one", "to/one/two")] { assert!(!joins(&place.at(source), &place.at(dir))) }
    let before = tree(&place.at("to"));
    assert_eq!(move_into(&[place.at("to/one/two/one")], &place.at("to"), Clash::Merge, &place.bin, &Progress::default()).failed.len(), 1);
    assert_eq!(tree(&place.at("to")), before);
}

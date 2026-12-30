//! Archives that mean harm, and what is taken out of them. On temporary folders.
#![cfg(all(target_os = "linux", feature = "archive"))]

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use varco_documents::archive::{Extracted, compress, extract, list, reads};
use varco_documents::transfer::Progress;

/// What is in a folder: a file with its text, a link with where it points, a folder with nothing.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, at: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            let kind = path.symlink_metadata().unwrap();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_owned();
            if kind.is_symlink() { found.insert(name, format!("-> {}", fs::read_link(&path).unwrap().display())); }
            else if kind.is_dir() { found.insert(name, "/".into()); walk(root, &path, found) }
            else { found.insert(name, String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned()); }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

fn is(root: &Path, expected: &[(&str, &str)]) {
    assert_eq!(tree(root), expected.iter().map(|(name, what)| (name.to_string(), what.to_string())).collect());
}

/// A tar as anyone could write it by hand, with no check on its names.
fn tar(items: &[(&str, u8, &str)]) -> Vec<u8> {
    let mut bytes = vec![];
    for (name, kind, content) in items {
        let link = matches!(kind, b'1' | b'2');
        let mut head = [0u8; 512];
        head[..name.len()].copy_from_slice(name.as_bytes());
        head[100..107].copy_from_slice(b"0004777");
        head[124..135].copy_from_slice(format!("{:011o}", if link { 0 } else { content.len() }).as_bytes());
        head[136..147].copy_from_slice(b"14000000000");
        head[156] = *kind;
        if link { head[157..157 + content.len()].copy_from_slice(content.as_bytes()); }
        head[257..265].copy_from_slice(b"ustar\x0000");
        head[148..156].fill(b' ');
        let sum: u32 = head.iter().map(|byte| u32::from(*byte)).sum();
        head[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        bytes.extend(head);
        if !link { bytes.extend(content.as_bytes()); bytes.resize(bytes.len().next_multiple_of(512), 0); }
    }
    bytes.resize(bytes.len() + 1024, 0);
    bytes
}

struct Place {
    tmp: tempfile::TempDir,
}

impl Place {
    /// Beside the folder where things are taken out there is a file that must stay as it is.
    fn new() -> Self {
        let place = Self { tmp: tempfile::tempdir().unwrap() };
        fs::create_dir(place.at("out")).unwrap();
        fs::write(place.at("evil"), "mine").unwrap();
        place
    }

    fn at(&self, path: &str) -> PathBuf {
        self.tmp.path().join(path)
    }

    fn out(&self, name: &str, bytes: &[u8]) -> io::Result<Extracted> {
        fs::write(self.at(name), bytes).unwrap();
        let done = extract(&self.at(name), &self.at("out"), &Progress::default());
        assert_eq!(fs::read_to_string(self.at("evil")).unwrap(), "mine");
        assert!(!self.at("new").exists());
        done
    }
}

#[test]
fn nothing_in_a_tar_lands_outside() {
    let place = Place::new();
    let outside = place.at("evil");
    let done = place.out("a.tar", &tar(&[
        ("../evil", b'0', "bad"),
        ("x/../../evil", b'0', "bad"),
        (outside.to_str().unwrap(), b'0', "kept inside"),
        ("../new", b'5', ""),
        ("up", b'2', ".."),
        ("up/evil", b'0', "bad"),
        ("away", b'2', outside.to_str().unwrap()),
        ("hard", b'1', "../evil"),
        ("hard2", b'1', outside.to_str().unwrap()),
        ("through", b'1', "up/../../evil"),
        ("pipe", b'6', ""),
        ("disk", b'4', ""),
        ("good", b'0', "good"),
    ])).unwrap();
    assert_eq!(done.to, place.at("out/a"));
    let own = outside.strip_prefix("/").unwrap().to_str().unwrap();
    let mut expected = vec![("good", "good"), (own, "kept inside"), ("hard2", "kept inside"), ("up", "/"), ("up/evil", "bad")];
    expected.extend(Path::new(own).ancestors().skip(1).map(|path| path.to_str().unwrap()).filter(|path| !path.is_empty()).map(|path| (path, "/")));
    is(&done.to, &expected);
    assert_eq!(done.left_out, 9);
}

#[test]
fn links_stay_in_what_is_taken_out() {
    let place = Place::new();
    let done = place.out("a.tar", &tar(&[
        ("top/", b'5', ""),
        ("top/in/", b'5', ""),
        ("top/file", b'0', "text"),
        ("top/in/good", b'2', "../file"),
        ("top/first", b'2', "in"),
        ("top/out", b'2', "../evil"),
        // Each looks harmless alone, and together they climb.
        ("top/first/second", b'2', "../.."),
        ("top/third", b'2', "first/../../evil"),
        ("top/in/fourth", b'2', "../../evil"),
        ("top/same", b'1', "top/file"),
    ])).unwrap();
    assert_eq!(done.to, place.at("out/top"));
    is(&done.to, &[("file", "text"), ("first", "-> in"), ("in", "/"), ("in/good", "-> ../file"), ("same", "text")]);
    assert_eq!(done.left_out, 4);
    // Nor is anything open to everybody, whatever the archive says.
    assert_eq!(done.to.join("file").metadata().unwrap().mode() & 0o7777, 0o755);
}

#[test]
fn a_zip_cannot_climb_either() {
    let place = Place::new();
    fs::write(place.at("source"), "bad").unwrap();
    let mut zip = zip::ZipWriter::new(io::Cursor::new(vec![]));
    let options = zip::write::SimpleFileOptions::default();
    for name in ["xx/evil", "yynew", "good"] { zip.start_file(name, options).unwrap(); zip.write_all(b"text").unwrap(); }
    zip.add_symlink("zz", "/etc/passwd", options).unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    for (from, to) in [(&b"xx/evil"[..], &b"../evil"[..]), (b"yynew", b"..\\ne")] {
        for at in 0..bytes.len() - from.len() {
            if &bytes[at..at + from.len()] == from { bytes[at..at + from.len()].copy_from_slice(to); }
        }
    }
    let done = place.out("a.zip", &bytes).unwrap();
    is(&place.at("out"), &[("a", "/"), ("a/good", "text")]);
    assert_eq!(done.left_out, 3);
}

#[test]
fn what_is_there_is_never_replaced() {
    let place = Place::new();
    fs::write(place.at("out/note.txt"), "mine").unwrap();
    symlink(place.at("evil"), place.at("out/a")).unwrap();
    assert_eq!(place.out("n.tar", &tar(&[("note.txt", b'0', "theirs")])).unwrap().to, place.at("out/note (2).txt"));
    // Two of one name in the archive, and a folder with the name of a file.
    let done = place.out("a.tar", &tar(&[("b.txt", b'0', "1"), ("b.txt", b'0', "2"), ("b.txt/c", b'0', "3")])).unwrap();
    assert_eq!((done.to, done.left_out), (place.at("out/a (2)"), 1));
    is(&place.at("out"), &[("a", &format!("-> {}", place.at("evil").display())), ("a (2)", "/"), ("a (2)/b.txt", "1"), ("a (2)/b (2).txt", "2"), ("note.txt", "mine"), ("note (2).txt", "theirs")]);
}

#[test]
fn a_damaged_archive_leaves_nothing() {
    let place = Place::new();
    let whole = tar(&[("d/one", b'0', "1"), ("d/two", b'0', &"2".repeat(4000))]);
    let mut gz = flate2::write::GzEncoder::new(vec![], Default::default());
    gz.write_all(&whole).unwrap();
    let gz = gz.finish().unwrap();
    for (name, bytes) in [("a.tar", &whole[..2000]), ("a.tgz", &gz[..gz.len() - 12]), ("a.zip", b"PK\x03\x04 no more"), ("b.tar", b"just a text"), ("c.gz", b"")] {
        assert!(place.out(name, bytes).is_err(), "{name}");
    }
    is(&place.at("out"), &[]);
    assert_eq!(place.out("a.tgz", &gz).unwrap().to, place.at("out/d"));
}

#[test]
fn a_header_without_an_end_is_refused() {
    let place = Place::new();
    // A long name of 64 MB, which compresses to nothing.
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gz.write_all(&tar(&[("././@LongLink", b'L', &"n".repeat(64 << 20)), ("x", b'0', "")])).unwrap();
    assert!(place.out("a.tgz", &gz.finish().unwrap()).is_err());
    is(&place.at("out"), &[]);
}

#[test]
fn what_is_compressed_comes_back() {
    let place = Place::new();
    let from = place.at("from");
    fs::create_dir_all(from.join("Trip/empty")).unwrap();
    fs::create_dir_all(from.join("other")).unwrap();
    for (name, text) in [("Trip/è un nome.txt", "one"), ("Trip/run.sh", "#!/bin/sh"), ("a.txt", "a"), ("other/a.txt", "another")] { fs::write(from.join(name), text).unwrap(); }
    fs::set_permissions(from.join("Trip/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("run.sh", from.join("Trip/link")).unwrap();
    let progress = Progress::default();
    let zip = compress(&[from.join("Trip")], &from, "Trip", &progress).unwrap();
    assert_eq!((zip.clone(), progress.done.load(Relaxed)), (from.join("Trip.zip"), progress.total.load(Relaxed)));
    // The folder is still there, so it comes back beside it.
    let back = extract(&zip, &from, &Progress::default()).unwrap();
    assert_eq!((back.to.clone(), back.left_out), (from.join("Trip (2)"), 0));
    assert_eq!(tree(&back.to), tree(&from.join("Trip")));
    let (old, new) = (from.join("Trip/run.sh").metadata().unwrap(), back.to.join("run.sh").metadata().unwrap());
    assert!(old.mode() == new.mode() && (old.mtime() - new.mtime()).abs() < 2);

    // Two with one name, from two folders. The first zip stays.
    let many = [from.join("a.txt"), from.join("other/a.txt")];
    fs::write(from.join("Archive.zip"), "mine").unwrap();
    let zip = compress(&many, &from, "Archive", &Progress::default()).unwrap();
    assert_eq!(zip, from.join("Archive (2).zip"));
    let found = list(&zip, 10, &AtomicBool::new(false)).unwrap();
    assert_eq!(found.entries.iter().map(|entry| (entry.path.to_str().unwrap(), entry.bytes)).collect::<Vec<_>>(), [("a.txt", Some(1)), ("a (2).txt", Some(7))]);
    assert!(!found.more && list(&zip, 1, &AtomicBool::new(false)).unwrap().more);
}

#[test]
fn a_stop_leaves_nothing() {
    let place = Place::new();
    fs::write(place.at("a.tar"), tar(&[("one", b'0', "1")])).unwrap();
    let progress = Progress::default();
    progress.cancel.store(true, Relaxed);
    let stopped = |error: io::Error| assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    stopped(extract(&place.at("a.tar"), &place.at("out"), &progress).unwrap_err());
    stopped(compress(&[place.at("a.tar")], &place.at("out"), "a", &progress).unwrap_err());
    stopped(list(&place.at("a.tar"), 10, &progress.cancel).unwrap_err());
    is(&place.at("out"), &[]);
}

#[test]
fn a_file_compressed_alone_and_the_names() {
    let place = Place::new();
    let mut gz = flate2::write::GzEncoder::new(vec![], Default::default());
    gz.write_all(b"text").unwrap();
    assert_eq!(place.out("notes.txt.gz", &gz.finish().unwrap()).unwrap().to, place.at("out/notes.txt"));
    let packed = [zstd::encode_all(&tar(&[("z", b'0', "z")])[..], 0).unwrap()];
    assert_eq!(place.out("z.tar.zst", &packed[0]).unwrap().to, place.at("out/z"));
    is(&place.at("out"), &[("notes.txt", "text"), ("z", "z")]);
    for name in ["a.zip", "A.TAR.GZ", "b.tgz", "c.tar.xz"] { assert!(reads(name), "{name}"); }
    for name in ["zip", ".zip", "a.rar", "a.txt", "é"] { assert!(!reads(name), "{name}"); }
}

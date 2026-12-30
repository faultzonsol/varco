//! Bookmarks and history out of the other browsers of this computer: Firefox, Chrome, Edge and
//! Chromium. They may be open: their files are copied and the copies read, never the files
//! themselves. Passwords and cookies are left where they are.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;

use crate::store::{Bookmark, Visit, home};

/// The visits taken at most, the last ones.
const MOST: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Firefox,
    Chromium,
}

/// A person's profile in another browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    family: Family,
    dir: PathBuf,
}

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub bookmarks: Vec<Bookmark>,
    /// Oldest first.
    pub visits: Vec<Visit>,
    /// The bookmarks are there, encrypted: they are left alone.
    pub locked: bool,
}

/// Those there are, one for each profile that has something.
pub fn sources() -> Vec<Source> {
    let mut all = Vec::new();
    for (family, name, dir) in places() {
        let mut found: Vec<Source> = profiles(family, &dir)
            .into_iter()
            .filter(|(_, dir)| kept_in(family).iter().any(|file| dir.join(file).is_file()))
            .map(|(profile, dir)| Source { name: profile, family, dir })
            .collect();
        let one = found.len() == 1;
        for source in &mut found {
            source.name = if one || source.name.is_empty() { name.to_owned() } else { format!("{name} ({})", source.name) };
        }
        all.append(&mut found);
    }
    all
}

/// The files with the bookmarks and the history.
fn kept_in(family: Family) -> &'static [&'static str] {
    match family {
        Family::Firefox => &["places.sqlite"],
        Family::Chromium => &["Bookmarks", "History"],
    }
}

/// Where each browser keeps its profiles, also when it came as a Snap or a Flatpak.
fn places() -> Vec<(Family, &'static str, PathBuf)> {
    let var = |name: &str| std::env::var_os(name).filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let mut places = Vec::new();
    if cfg!(windows) {
        if let Some(dir) = var("APPDATA") {
            places.push((Family::Firefox, "Firefox", dir.join("Mozilla/Firefox")));
        }
        if let Some(dir) = var("LOCALAPPDATA") {
            // From Microsoft's store.
            places.push((Family::Firefox, "Firefox", dir.join("Packages/Mozilla.Firefox_n80bbvh6b1yt2/LocalCache/Roaming/Mozilla/Firefox")));
            places.push((Family::Chromium, "Chrome", dir.join("Google/Chrome/User Data")));
            places.push((Family::Chromium, "Edge", dir.join("Microsoft/Edge/User Data")));
            places.push((Family::Chromium, "Chromium", dir.join("Chromium/User Data")));
        }
    } else if cfg!(target_os = "macos") {
        let dir = home().join("Library/Application Support");
        places.push((Family::Firefox, "Firefox", dir.join("Firefox")));
        places.push((Family::Chromium, "Chrome", dir.join("Google/Chrome")));
        places.push((Family::Chromium, "Edge", dir.join("Microsoft Edge")));
        places.push((Family::Chromium, "Chromium", dir.join("Chromium")));
    } else {
        let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config"));
        let (snap, flatpak) = (home().join("snap"), home().join(".var/app"));
        for dir in [
            home().join(".mozilla/firefox"),
            config.join("mozilla/firefox"),
            snap.join("firefox/common/.mozilla/firefox"),
            flatpak.join("org.mozilla.firefox/.mozilla/firefox"),
            flatpak.join("org.mozilla.firefox/config/mozilla/firefox"),
        ] {
            places.push((Family::Firefox, "Firefox", dir));
        }
        for (name, dir) in [
            ("Chrome", config.join("google-chrome")),
            ("Chrome", flatpak.join("com.google.Chrome/config/google-chrome")),
            ("Edge", config.join("microsoft-edge")),
            ("Edge", flatpak.join("com.microsoft.Edge/config/microsoft-edge")),
            ("Chromium", config.join("chromium")),
            ("Chromium", snap.join("chromium/common/chromium")),
            ("Chromium", flatpak.join("org.chromium.Chromium/config/chromium")),
        ] {
            places.push((Family::Chromium, name, dir));
        }
    }
    places
}

/// The profiles of a browser, each with the name the person gave it.
fn profiles(family: Family, dir: &Path) -> Vec<(String, PathBuf)> {
    match family {
        Family::Firefox => firefox_profiles(&fs::read_to_string(dir.join("profiles.ini")).unwrap_or_default(), dir),
        Family::Chromium => {
            let state: Value = fs::read(dir.join("Local State")).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
            let known = state["profile"]["info_cache"].as_object();
            known.into_iter().flatten().map(|(folder, about)| (about["name"].as_str().unwrap_or(folder).to_owned(), dir.join(folder))).collect()
        }
    }
}

fn firefox_profiles(ini: &str, dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for section in ini.split("\n[").filter(|section| section.trim_start_matches('[').starts_with("Profile")) {
        let get = |key: &str| section.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).map(str::trim);
        if let Some(path) = get("Path") {
            // (An absolute path takes the place of `dir`.)
            found.push((get("Name").unwrap_or_default().to_owned(), dir.join(path)));
        }
    }
    found
}

/// What `source` has. The copies are made in `scratch`, which only the person can read, and are
/// gone at the end.
pub fn read(source: &Source, scratch: &Path) -> io::Result<Found> {
    let copies = tempfile::Builder::new().prefix("import-").tempdir_in(scratch)?;
    let copy = |name: &str| -> io::Result<Option<PathBuf>> {
        let to = copies.path().join(name);
        match fs::copy(source.dir.join(name), &to) {
            Ok(_) => {}
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(why),
        }
        // What an open browser has written and not yet put in its place.
        for more in ["-wal", "-journal"] {
            let _ = fs::copy(source.dir.join(format!("{name}{more}")), copies.path().join(format!("{name}{more}")));
        }
        Ok(Some(to))
    };
    let mut found = Found::default();
    match source.family {
        Family::Firefox => {
            if let Some(file) = copy("places.sqlite")? {
                firefox(&Connection::open(file).map_err(io::Error::other)?, &mut found).map_err(io::Error::other)?;
            }
        }
        Family::Chromium => {
            if let Some(file) = copy("Bookmarks")? {
                chromium_bookmarks(&serde_json::from_slice(&fs::read(file)?)?, &mut found.bookmarks);
            } else {
                // Chrome is on its way to keep this one alone.
                found.locked = source.dir.join("EncryptedBookmarks2").is_file();
            }
            if let Some(file) = copy("History")? {
                chromium_history(&Connection::open(file).map_err(io::Error::other)?, &mut found.visits).map_err(io::Error::other)?;
            }
        }
    }
    found.bookmarks.retain(|bookmark| opens(&bookmark.url));
    found.visits.retain(|visit| opens(&visit.url));
    found.visits.reverse();
    Ok(found)
}

/// Not the other browser's own pages, nor scripts kept as bookmarks.
fn opens(url: &str) -> bool {
    ["http://", "https://", "file://"].iter().any(|scheme| url.starts_with(scheme))
}

fn firefox(places: &Connection, found: &mut Found) -> rusqlite::Result<()> {
    // The bar, the menu, the others and the phone's, each in its order.
    let mut bookmarks = places.prepare(
        "WITH RECURSIVE tree(id, type, fk, title, folder, path) AS (
            SELECT id, type, fk, title, '', CASE guid WHEN 'toolbar_____' THEN '0' WHEN 'menu________' THEN '1' WHEN 'unfiled_____' THEN '2' ELSE '3' END
            FROM moz_bookmarks WHERE guid IN ('toolbar_____', 'menu________', 'unfiled_____', 'mobile______')
            UNION ALL
            SELECT b.id, b.type, b.fk, b.title,
                CASE WHEN b.type <> 2 THEN tree.folder WHEN tree.folder = '' THEN coalesce(b.title, '') ELSE tree.folder || ' / ' || coalesce(b.title, '') END,
                tree.path || printf('/%08d', b.position) FROM moz_bookmarks b JOIN tree ON b.parent = tree.id
        )
        SELECT p.url, coalesce(tree.title, p.title, ''), tree.folder FROM tree JOIN moz_places p ON p.id = tree.fk WHERE tree.type = 1 ORDER BY tree.path",
    )?;
    found.bookmarks = bookmarks.query_map([], |row| Ok(Bookmark { url: row.get(0)?, title: row.get(1)?, folder: row.get(2)? }))?.collect::<Result<_, _>>()?;
    // Not what was inside a page (4, 8), nor files (7).
    found.visits = visits(
        places,
        "SELECT p.url, coalesce(p.title, ''), v.visit_date / 1000000 FROM moz_historyvisits v JOIN moz_places p ON p.id = v.place_id
        WHERE p.hidden = 0 AND v.visit_type NOT IN (4, 7, 8) ORDER BY v.visit_date DESC LIMIT ?1",
    )?;
    Ok(())
}

/// The seconds from 1601, where Chromium's time begins, to 1970 are 11644473600.
fn chromium_history(history: &Connection, found: &mut Vec<Visit>) -> rusqlite::Result<()> {
    // Not what was inside a page (3, 4), nor the steps of a redirect: only where it ended.
    *found = visits(
        history,
        "SELECT u.url, coalesce(u.title, ''), v.visit_time / 1000000 - 11644473600 FROM visits v JOIN urls u ON u.id = v.url
        WHERE u.hidden = 0 AND (v.transition & 255) NOT IN (3, 4) AND (v.transition & 0x20000000) != 0 ORDER BY v.visit_time DESC LIMIT ?1",
    )?;
    Ok(())
}

fn visits(from: &Connection, query: &str) -> rusqlite::Result<Vec<Visit>> {
    from.prepare(query)?.query_map([MOST as i64], |row| Ok(Visit { url: row.get(0)?, title: row.get(1)?, at: row.get(2)? }))?.collect()
}

fn chromium_bookmarks(file: &Value, found: &mut Vec<Bookmark>) {
    /// `folder`: the one the node is in. A folder in a folder is one named after both.
    fn walk(node: &Value, folder: &str, found: &mut Vec<Bookmark>) {
        let name = node["name"].as_str().unwrap_or_default();
        if let Some(url) = node["url"].as_str() {
            return found.push(Bookmark { url: url.to_owned(), title: name.to_owned(), folder: folder.to_owned() });
        }
        let inside = if folder.is_empty() { name.to_owned() } else { format!("{folder} / {name}") };
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, &inside, found);
        }
    }
    for root in ["bookmark_bar", "other", "synced"] {
        for node in file["roots"][root]["children"].as_array().into_iter().flatten() {
            walk(node, "", found);
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn names(found: &Found) -> (Vec<&str>, Vec<(&str, i64)>) {
        (found.bookmarks.iter().map(|b| b.title.as_str()).collect(), found.visits.iter().map(|v| (v.title.as_str(), v.at)).collect())
    }

    /// Both browsers as they are when open: what is new only in the files beside.
    #[test]
    fn what_an_open_browser_has() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();

        let places = Connection::open(at.join("places.sqlite")).unwrap();
        places
            .execute_batch(
                "PRAGMA journal_mode = wal; PRAGMA wal_autocheckpoint = 0;
                CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url TEXT, title TEXT, hidden INTEGER DEFAULT 0);
                CREATE TABLE moz_historyvisits(id INTEGER PRIMARY KEY, place_id INTEGER, visit_date INTEGER, visit_type INTEGER);
                CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT, guid TEXT);
                INSERT INTO moz_places VALUES (1, 'https://a.test/', 'A', 0), (2, 'https://b.test/', NULL, 0), (3, 'https://frame.test/', 'frame', 1), (4, 'place:sort=8', 'own', 0);
                INSERT INTO moz_historyvisits VALUES (1, 2, 1700000002000000, 1), (2, 1, 1700000001000000, 2), (3, 3, 1700000003000000, 1), (4, 1, 1700000004000000, 7);
                INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, 0, '', 'root________'), (2, 2, NULL, 1, 0, 'menu', 'menu________'), (3, 2, NULL, 1, 1, 'toolbar', 'toolbar_____'),
                    (4, 2, NULL, 1, 2, 'tags', 'tags________'), (5, 1, 2, 2, 0, 'in the menu', 'x5'), (6, 2, NULL, 3, 0, 'folder', 'x6'), (7, 1, 1, 6, 0, NULL, 'x7'),
                    (8, 1, 4, 3, 1, 'own', 'x8'), (9, 1, 1, 4, 0, 'a tag', 'x9'), (10, 1, 2, 3, 2, 'last of the bar', 'y1');",
            )
            .unwrap();
        let firefox = Source { name: "Firefox".into(), family: Family::Firefox, dir: at.to_owned() };
        let before = fs::read(at.join("places.sqlite")).unwrap();
        let found = read(&firefox, at).unwrap();
        assert_eq!(names(&found), (vec!["A", "last of the bar", "in the menu"], vec![("A", 1700000001), ("", 1700000002)]));
        assert_eq!(found.bookmarks.iter().map(|b| b.folder.as_str()).collect::<Vec<_>>(), ["folder", "", ""]);
        assert_eq!(fs::read(at.join("places.sqlite")).unwrap(), before);

        let history = Connection::open(at.join("History")).unwrap();
        history
            .execute_batch(
                "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, hidden INTEGER);
                CREATE TABLE visits(id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER, transition INTEGER);
                INSERT INTO urls VALUES (1, 'https://a.test/', 'A', 0), (2, 'chrome://settings/', 'own', 0), (3, 'https://step.test/', 'step', 0);
                INSERT INTO visits VALUES (1, 1, 13344473600000000, 805306369), (2, 2, 13344473601000000, 805306369), (3, 1, 13344473602000000, 805306371), (4, 3, 13344473603000000, 268435457);",
            )
            .unwrap();
        fs::write(
            at.join("Bookmarks"),
            r#"{"roots": {"other": {"children": [{"name": "B", "type": "url", "url": "https://b.test/"}]},
                "bookmark_bar": {"children": [{"name": "folder", "children": [{"name": "A", "url": "https://a.test/"}]}, {"name": "script", "url": "javascript:1"}]}}}"#,
        )
        .unwrap();
        let chrome = Source { name: "Chrome".into(), family: Family::Chromium, dir: at.to_owned() };
        let found = read(&chrome, at).unwrap();
        assert_eq!(names(&found), (vec!["A", "B"], vec![("A", 1700000000)]));
        assert_eq!(found.bookmarks.iter().map(|b| b.folder.as_str()).collect::<Vec<_>>(), ["folder", ""]);

        let left: Vec<_> = fs::read_dir(at).unwrap().flatten().filter(|file| file.file_name().to_string_lossy().starts_with("import-")).collect();
        assert!(left.is_empty());
    }

    #[test]
    fn the_profiles_of_firefox() {
        let ini = "[Install4F96D1932A9F858E]\nDefault=ab.default\n\n[Profile1]\nName=work\nIsRelative=0\nPath=/else/where\n\n[Profile0]\nName=default\nIsRelative=1\nPath=ab.default\n\n[General]\nVersion=2\n";
        assert_eq!(firefox_profiles(ini, Path::new("/ff")), [("work".to_owned(), PathBuf::from("/else/where")), ("default".to_owned(), PathBuf::from("/ff/ab.default"))]);
    }
}

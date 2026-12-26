//! What the browser keeps between runs, in files of its own on this computer: settings,
//! bookmarks, history, sites' icons and answers, the tabs open. Nothing of it is sent anywhere.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity, Global, RenderImage};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use varco_view::DownloadProgress;
use varco_view::api::{AskId, DownloadState, PermissionKind, TabId};

use crate::{address, brand};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub search: String,
    /// Open the last tabs again at the start.
    pub restore: bool,
    pub bookmarks_bar: bool,
    pub downloads: Option<PathBuf>,
    /// Ask where to keep each file.
    pub ask_where: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::System,
            search: address::SEARCH[0].0.to_owned(),
            restore: true,
            bookmarks_bar: false,
            downloads: None,
            ask_where: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    /// Seconds since 1970.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
}

/// A tab as it is opened again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<Saved>,
    pub active: usize,
}

pub struct Download {
    pub id: AskId,
    /// The page that began it, for the engine.
    pub tab: TabId,
    pub url: String,
    pub path: PathBuf,
    pub received: u64,
    pub total: Option<u64>,
    pub state: DownloadState,
}

/// A page the person knows: what the address field suggests from.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last: i64,
    pub bookmark: bool,
}

pub struct Store {
    dir: PathBuf,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    /// Oldest first.
    pub history: Vec<Visit>,
    pub known: HashMap<String, Known>,
    /// Newest first; of this run.
    pub downloads: Vec<Download>,
    /// By origin, what the person answered.
    pub permissions: BTreeMap<String, BTreeMap<String, bool>>,
    /// By site.
    pub zooms: BTreeMap<String, f32>,
    icons: HashMap<String, Arc<RenderImage>>,
}

struct TheStore(Entity<Store>);

impl Global for TheStore {}

pub fn store(cx: &App) -> Entity<Store> {
    cx.global::<TheStore>().0.clone()
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn read<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = fs::read(path) else { return T::default() };
    serde_json::from_slice(&text).unwrap_or_else(|why| {
        // Kept aside, so that what the person had is not written over.
        eprintln!("{} is not readable ({why}): kept as .broken", path.display());
        let _ = fs::rename(path, path.with_extension("broken"));
        T::default()
    })
}

impl Store {
    pub fn open(dir: PathBuf, cx: &mut App) {
        let _ = fs::create_dir_all(dir.join("icons"));
        let mut store = Store {
            settings: read(&dir.join("settings.json")),
            bookmarks: read(&dir.join("bookmarks.json")),
            permissions: read(&dir.join("permissions.json")),
            zooms: read(&dir.join("zooms.json")),
            history: Vec::new(),
            known: HashMap::new(),
            downloads: Vec::new(),
            icons: HashMap::new(),
            dir,
        };
        // A line that a crash cut short is left out.
        let history = fs::read_to_string(store.dir.join("history.jsonl")).unwrap_or_default();
        store.history = history.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        store.index();
        let store = cx.new(|_| store);
        cx.set_global(TheStore(store));
    }

    fn write(&self, name: &str, what: &impl Serialize) {
        let path = self.dir.join(name);
        let new = path.with_extension("new");
        let written = serde_json::to_vec_pretty(what)
            .map_err(std::io::Error::other)
            .and_then(|text| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &path));
        if let Err(why) = written {
            eprintln!("{} was not saved: {why}", path.display());
        }
    }

    pub fn save_settings(&self) {
        self.write("settings.json", &self.settings);
    }

    pub fn load_session(&self) -> Session {
        read(&self.dir.join("session.json"))
    }

    pub fn save_session(&self, session: &Session) {
        self.write("session.json", session);
    }

    fn index(&mut self) {
        self.known.clear();
        for i in 0..self.history.len() {
            let visit = self.history[i].clone();
            self.know(&visit);
        }
        for bookmark in &self.bookmarks {
            let known = self.known.entry(bookmark.url.clone()).or_insert_with(|| Known {
                url: bookmark.url.clone(),
                title: bookmark.title.clone(),
                visits: 0,
                last: 0,
                bookmark: true,
            });
            known.bookmark = true;
        }
    }

    fn know(&mut self, visit: &Visit) {
        let known = self.known.entry(visit.url.clone()).or_insert_with(|| Known {
            url: visit.url.clone(),
            title: String::new(),
            visits: 0,
            last: 0,
            bookmark: false,
        });
        known.visits += 1;
        known.last = visit.at;
        if !visit.title.is_empty() {
            known.title = visit.title.clone();
        }
    }

    pub fn visited(&mut self, url: &str, title: &str) {
        let visit = Visit { url: url.to_owned(), title: title.to_owned(), at: now() };
        self.know(&visit);
        let line = serde_json::to_string(&visit).unwrap_or_default();
        let file = fs::OpenOptions::new().create(true).append(true).open(self.dir.join("history.jsonl"));
        if let Err(why) = file.and_then(|mut file| writeln!(file, "{line}")) {
            eprintln!("the history was not saved: {why}");
        }
        self.history.push(visit);
    }

    /// Forget the visits `gone` says.
    pub fn forget(&mut self, gone: impl Fn(&Visit) -> bool) {
        self.history.retain(|visit| !gone(visit));
        self.index();
        let lines: Vec<String> = self.history.iter().filter_map(|visit| serde_json::to_string(visit).ok()).collect();
        let text = if lines.is_empty() { String::new() } else { lines.join("\n") + "\n" };
        if let Err(why) = fs::write(self.dir.join("history.jsonl"), text) {
            eprintln!("the history was not saved: {why}");
        }
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Keep the page, or not any more.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str) {
        if self.is_bookmarked(url) {
            self.bookmarks.retain(|b| b.url != url);
        } else {
            let title = if title.is_empty() { address::short(url) } else { title.to_owned() };
            self.bookmarks.push(Bookmark { url: url.to_owned(), title });
        }
        self.write("bookmarks.json", &self.bookmarks);
        self.index();
    }

    pub fn permission(&self, origin: &str, kind: PermissionKind) -> Option<bool> {
        self.permissions.get(origin)?.get(&format!("{kind:?}")).copied()
    }

    /// Keep the answer for a site; `None` asks again the next time.
    pub fn permit(&mut self, origin: &str, kind: &str, allow: Option<bool>) {
        let site = self.permissions.entry(origin.to_owned()).or_default();
        match allow {
            Some(allow) => site.insert(kind.to_owned(), allow),
            None => site.remove(kind),
        };
        self.permissions.retain(|_, kinds| !kinds.is_empty());
        self.write("permissions.json", &self.permissions);
    }

    pub fn zoom(&self, url: &str) -> f32 {
        self.zooms.get(&address::host(url)).copied().unwrap_or(1.0)
    }

    pub fn set_zoom(&mut self, url: &str, zoom: f32) {
        let host = address::host(url);
        if zoom == 1.0 {
            self.zooms.remove(&host);
        } else {
            self.zooms.insert(host, zoom);
        }
        self.write("zooms.json", &self.zooms);
    }

    fn icon_file(&self, host: &str) -> PathBuf {
        self.dir.join("icons").join(format!("{}.png", host.replace(['/', '\\', ':'], "_")))
    }

    /// A site's icon, as last seen.
    pub fn icon(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.icons.get(&address::host(url)).cloned()
    }

    /// Read the icons kept of the sites in sight: the bookmarks and the most visited.
    pub fn load_icons(&mut self, urls: impl IntoIterator<Item = String>) {
        for url in urls {
            let host = address::host(&url);
            if host.is_empty() || self.icons.contains_key(&host) {
                continue;
            }
            if let Ok(png) = fs::read(self.icon_file(&host))
                && let Ok(icon) = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            {
                let mut icon = icon.to_rgba8();
                icon.chunks_exact_mut(4).for_each(|px| px.swap(0, 2));
                self.icons.insert(host, Arc::new(RenderImage::new(vec![image::Frame::new(icon)])));
            }
        }
    }

    pub fn keep_icon(&mut self, url: &str, icon: Arc<RenderImage>) {
        let host = address::host(url);
        if host.is_empty() || self.icons.get(&host).is_some_and(|old| old.as_bytes(0) == icon.as_bytes(0)) {
            return;
        }
        let size = icon.size(0);
        if let Some(bytes) = icon.as_bytes(0) {
            let mut rgba = bytes.to_vec();
            rgba.chunks_exact_mut(4).for_each(|px| px.swap(0, 2));
            if let Some(png) = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, rgba) {
                let _ = png.save(self.icon_file(&host));
            }
        }
        self.icons.insert(host, icon);
    }

    /// Where a file goes: the folder chosen, or the system's for downloads.
    pub fn downloads_dir(&self) -> PathBuf {
        self.settings.downloads.clone().unwrap_or_else(system_downloads)
    }

    pub fn downloading(&self) -> bool {
        self.downloads.iter().any(|d| d.state == DownloadState::Running)
    }

    pub fn progress(&mut self, now: DownloadProgress, cx: &mut Context<Self>) {
        let DownloadProgress { id, received, total, state } = now;
        if let Some(download) = self.downloads.iter_mut().find(|d| d.id == id) {
            (download.received, download.total, download.state) = (received, total, state);
            cx.notify();
        }
    }
}

/// A name in `dir` that nothing has: `a.pdf`, then `a (1).pdf`.
pub fn free_name(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    // Never a path: a server's name for a file stays in the folder.
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim().trim_start_matches('.');
    let name = if name.is_empty() { "download" } else { name };
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(stem, ext)| (stem, format!(".{ext}")));
    let mut path = dir.join(name);
    let mut n = 1;
    while taken(&path) {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

fn system_downloads() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        // As `xdg-user-dir DOWNLOAD` reads it.
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
        let dirs = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        let set = dirs.lines().find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="));
        if let Some(dir) = set {
            return PathBuf::from(dir.trim_matches('"').replace("$HOME", &home().to_string_lossy()));
        }
    }
    home().join("Downloads")
}

/// Where the browser keeps its files.
pub fn data_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("VARCO_PROFILE") {
        return dir;
    }
    if cfg!(windows) {
        var("LOCALAPPDATA").unwrap_or_else(home).join(brand::NAME)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support").join(brand::NAME)
    } else {
        var("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share")).join(brand::ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_never_leaves_its_folder_nor_takes_the_place_of_another() {
        let dir = Path::new("/d");
        let none = |_: &Path| false;
        assert_eq!(free_name(dir, "report.pdf", none), Path::new("/d/report.pdf"));
        assert_eq!(free_name(dir, "../../etc/passwd", none), Path::new("/d/passwd"));
        assert_eq!(free_name(dir, "..", none), Path::new("/d/download"));
        assert_eq!(free_name(dir, "C:\\x\\.bashrc", none), Path::new("/d/bashrc"));
        let taken = |p: &Path| p == Path::new("/d/a.zip") || p == Path::new("/d/a (1).zip");
        assert_eq!(free_name(dir, "a.zip", taken), Path::new("/d/a (2).zip"));
    }

    #[test]
    fn a_page_is_known_by_its_visits_and_its_bookmark() {
        let dir = std::env::temp_dir().join(format!("varco-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store {
            dir: dir.clone(),
            settings: Settings::default(),
            bookmarks: Vec::new(),
            history: Vec::new(),
            known: HashMap::new(),
            downloads: Vec::new(),
            permissions: BTreeMap::new(),
            zooms: BTreeMap::new(),
            icons: HashMap::new(),
        };
        store.visited("https://a.org/", "A");
        store.visited("https://a.org/", "");
        store.visited("https://b.org/", "B");
        store.toggle_bookmark("https://a.org/", "A");
        let known = &store.known["https://a.org/"];
        assert_eq!((known.visits, known.title.as_str(), known.bookmark), (2, "A", true));
        store.forget(|visit| visit.url.contains("a.org"));
        assert_eq!(store.known["https://a.org/"].visits, 0);
        assert_eq!(fs::read_to_string(dir.join("history.jsonl")).unwrap().lines().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}

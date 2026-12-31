//! What the browser keeps between runs, in files of its own on this computer: settings,
//! bookmarks, history, sites' icons and answers, the tabs open. Nothing of it is sent anywhere.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, Entity, Global, RenderImage, WeakEntity};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use varco_view::DownloadProgress;
use varco_view::api::{AskId, DownloadState, PermissionKind, TabId};

use crate::shell::Shell;
use crate::update::{Looked, Looking};
use crate::address::Engine;
use crate::{address, brand, import, notes};

/// The width the expanded sidebar begins with.
pub const SIDEBAR: f32 = 232.0;
/// The downloads kept for the next run.
const DOWNLOADS_MOST: usize = 500;

/// How often what a page makes the browser do is done: written on the disk, or taken for a click.
pub const ONCE_IN: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabLayout {
    #[default]
    Compact,
    Expanded,
    Horizontal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Choices keyed by extension ID, shared by all windows.
    pub extensions: BTreeMap<String, bool>,
    pub volume: varco_extensions::volume::Settings,
    pub reading: crate::reading::Reading,
    pub appearance: Appearance,
    pub tab_layout: TabLayout,
    /// How wide the expanded sidebar is.
    pub sidebar: f32,
    /// The name of the engine words are searched with.
    pub search: String,
    /// The person's own engines, beside [`address::SEARCH`].
    pub engines: Vec<Engine>,
    /// Open the last tabs again at the start.
    pub restore: bool,
    pub bookmarks_bar: bool,
    /// What a new tab shows under its field.
    pub start_sites: bool,
    pub start_closed: bool,
    /// The zoom of the sites that have none of their own.
    pub zoom: f32,
    /// Keep the pages visited.
    pub keep_history: bool,
    pub downloads: Option<PathBuf>,
    /// Ask where to keep each file.
    pub ask_where: bool,
    /// Look for newer versions; `None` until the person has said.
    pub updates: Option<bool>,
    /// What other browsers have was offered: at the first start, never again.
    pub import_offered: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            extensions: BTreeMap::new(),
            volume: Default::default(),
            reading: Default::default(),
            appearance: Appearance::System,
            tab_layout: TabLayout::default(),
            sidebar: SIDEBAR,
            search: address::SEARCH[0].0.to_owned(),
            engines: Vec::new(),
            restore: true,
            bookmarks_bar: false,
            start_sites: true,
            start_closed: true,
            zoom: 1.0,
            keep_history: true,
            downloads: None,
            ask_where: false,
            updates: None,
            import_offered: false,
        }
    }
}

impl Settings {
    /// The engine words are searched with.
    pub fn engine(&self) -> Engine {
        let mut all = address::engines(&self.engines);
        let at = all.iter().position(|engine| engine.name == self.search).unwrap_or(0);
        all.swap_remove(at)
    }
}

/// What a new tab shows besides the sites gone to most.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    /// The person's own shortcuts, before the others.
    pub pinned: Vec<Bookmark>,
    /// Sites not to be offered.
    pub hidden: Vec<String>,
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
    /// The folder it is in; "" for none. A folder is there as long as something is in it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

/// A tab as it is opened again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
}

/// A window as it is opened again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<Saved>,
    pub active: usize,
    /// Its width and height.
    #[serde(default)]
    pub size: Option<(f32, f32)>,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Sessions {
    windows: Vec<Session>,
}

/// The windows open, each under a number of its own, private ones left out.
#[derive(Default)]
pub struct Windows {
    open: BTreeMap<u64, Session>,
    next: u64,
    /// The last one, closed: kept, as it is what one finds again, until another opens.
    closed: Option<u64>,
}

impl Windows {
    pub fn add(&mut self) -> u64 {
        if let Some(gone) = self.closed.take() {
            self.open.remove(&gone);
        }
        self.next += 1;
        self.next
    }

    pub fn put(&mut self, window: u64, session: Session) {
        self.open.insert(window, session);
    }

    pub fn close(&mut self, window: u64) {
        if self.open.len() > 1 {
            self.open.remove(&window);
        } else {
            self.closed = Some(window);
        }
    }
}

/// A download that is over, as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    url: String,
    path: PathBuf,
    size: u64,
    at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
}

pub struct Download {
    /// It ended, and the person has not looked yet.
    pub fresh: bool,
    /// Of an earlier run: the engine knows nothing of it.
    pub old: bool,
    /// From a private window: not kept on the disk.
    pub private: bool,
    /// When it began, in seconds since 1970.
    pub at: i64,
    pub id: AskId,
    /// The page that began it, for the engine.
    pub tab: TabId,
    pub url: String,
    pub path: PathBuf,
    pub received: u64,
    pub total: Option<u64>,
    pub state: DownloadState,
    pub since: Instant,
    /// When it ended, or began: its row says something else from then on.
    pub changed: Instant,
}

impl Download {
    /// The seconds left, at the pace held so far.
    pub fn left(&self) -> Option<u64> {
        let took = self.since.elapsed().as_secs_f64();
        let rest = self.total?.checked_sub(self.received)?;
        (took > 1.0 && self.received > 0).then(|| (rest as f64 * took / self.received as f64).ceil() as u64)
    }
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
    pub extensions: Vec<varco_extensions::Extension>,
    pub ad_style: crate::extensions::AdStyle,
    pub bookmarks: Vec<Bookmark>,
    /// Oldest first.
    pub history: Vec<Visit>,
    /// Changes when the history does.
    pub history_count: u64,
    pub known: HashMap<String, Known>,
    pub start: Start,
    /// The windows of the last time, when they were not opened again.
    pub last: Vec<Session>,
    /// Newest first.
    pub downloads: Vec<Download>,
    /// By origin, what the person answered.
    pub permissions: BTreeMap<String, BTreeMap<String, bool>>,
    /// Those about notifications, for the engine.
    pub choices: notes::Choices,
    /// By site.
    pub zooms: BTreeMap<String, f32>,
    pub windows: Windows,
    /// The browser is on its way out: the windows that close now are all to be found again.
    pub quitting: bool,
    windows_due: bool,
    icons_kept: HashMap<String, Instant>,
    /// The window used last, not a private one.
    pub front: Option<(WeakEntity<Shell>, AnyWindowHandle)>,
    /// All of them.
    pub shells: Vec<(WeakEntity<Shell>, AnyWindowHandle)>,
    icons: HashMap<String, Arc<RenderImage>>,
    pub looked: Looked,
    pub looking: Looking,
    /// Whether links of other programs open here, once it is known.
    pub is_default: Option<bool>,
    /// The other browsers found, and the one being read.
    pub others: Vec<import::Source>,
    /// What they have is offered now; out of those not read yet.
    pub offer_import: bool,
    pub imported: Vec<String>,
    pub importing: Option<String>,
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
        eprintln!("{} could not be read ({why}); it was kept as .broken", path.display());
        let _ = fs::rename(path, path.with_extension("broken"));
        T::default()
    })
}

impl Store {
    pub fn open(dir: PathBuf, cx: &mut App) {
        let _ = fs::create_dir_all(dir.join("icons"));
        // The history is nobody else's to read.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if let Err(why) = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)) {
                eprintln!("{} could not be made private: {why}", dir.display());
            }
        }
        let store = Store::load(dir);
        store.apply_extensions();
        store.choices.set(&store.permissions);
        let store = cx.new(|_| store);
        cx.set_global(TheStore(store));
    }

    fn load(dir: PathBuf) -> Self {
        let mut store = Store {
            settings: read(&dir.join("settings.json")),
            extensions: varco_extensions::load(&dir, varco_extensions::network::RULES),
            ad_style: crate::extensions::AdStyle::default(),
            bookmarks: read(&dir.join("bookmarks.json")),
            permissions: read(&dir.join("permissions.json")),
            choices: notes::Choices::default(),
            zooms: read(&dir.join("zooms.json")),
            history: Vec::new(),
            history_count: 0,
            known: HashMap::new(),
            start: read(&dir.join("start.json")),
            last: Vec::new(),
            downloads: kept_downloads(read(&dir.join("downloads.json"))),
            windows: Windows::default(),
            quitting: false,
            windows_due: false,
            icons_kept: HashMap::new(),
            front: None,
            shells: Vec::new(),
            icons: HashMap::new(),
            looked: read(&dir.join("updates.json")),
            looking: Looking::No,
            is_default: None,
            others: Vec::new(),
            offer_import: false,
            imported: Vec::new(),
            importing: None,
            dir,
        };
        // A line that a crash cut short is left out.
        let history = fs::read_to_string(store.dir.join("history.jsonl")).unwrap_or_default();
        store.history = history.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        store.index();
        store
    }

    fn write(&self, name: &str, what: &impl Serialize) {
        let path = self.dir.join(name);
        let new = path.with_extension("new");
        let written = serde_json::to_vec_pretty(what)
            .map_err(std::io::Error::other)
            .and_then(|text| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &path));
        if let Err(why) = written {
            eprintln!("{} could not be saved: {why}", path.display());
        }
    }

    pub fn save_settings(&self) {
        self.write("settings.json", &self.settings);
    }

    fn apply_extensions(&self) {
        self.ad_style.set(varco_extensions::network::enabled(&self.settings.extensions, varco_extensions::ADBLOCK));
        #[cfg(feature = "engine")]
        varco_engine::set_resource_filter(varco_extensions::network::compile(&self.extensions, &self.settings.extensions));
    }

    pub fn toggle_extension(&mut self, id: &str) {
        let enabled = varco_extensions::network::enabled(&self.settings.extensions, id);
        self.settings.extensions.insert(id.to_owned(), !enabled);
        self.apply_extensions();
        self.save_settings();
    }

    pub fn reload_extensions(&mut self) {
        self.extensions = varco_extensions::load(&self.dir, varco_extensions::network::RULES);
        self.apply_extensions();
    }

    pub fn save_looked(&self) {
        self.write("updates.json", &self.looked);
    }

    /// Which other browsers there are, looked up again.
    pub fn find_others(&self, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async { import::sources() });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if !found.is_empty() && !this.settings.import_offered {
                    this.offer_import = true;
                    this.settings.import_offered = true;
                    this.save_settings();
                }
                if this.others != found {
                    this.others = found;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Bookmarks and history of another browser, beside those there are; what came of it is told
    /// to the person by `tell`.
    pub fn import(&mut self, from: import::Source, tell: impl FnOnce(String, &mut App) + 'static, cx: &mut Context<Self>) {
        if self.importing.is_some() {
            return;
        }
        self.importing = Some(from.name.clone());
        cx.notify();
        let (name, dir) = (from.name.clone(), self.dir.clone());
        let read = cx.background_executor().spawn(async move { import::read(&from, &dir) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.importing = None;
                let words = match read {
                    Ok(found) => {
                        this.imported.push(name.clone());
                        this.offer_import &= this.others.iter().any(|other| !this.imported.contains(&other.name));
                        let locked = found.locked;
                        let (bookmarks, visits) = this.take_in(found);
                        let words = added(bookmarks, visits, &name);
                        if locked { format!("{words} It keeps its bookmarks encrypted, so they could not be read.") } else { words }
                    }
                    Err(why) => format!("{name} could not be read: {why}"),
                };
                tell(words, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// How many bookmarks and visits were not there yet.
    fn take_in(&mut self, found: import::Found) -> (usize, usize) {
        let mut kept: HashSet<String> = self.bookmarks.iter().map(|b| b.url.clone()).collect();
        let before = (self.bookmarks.len(), self.history.len());
        self.bookmarks.extend(found.bookmarks.into_iter().filter(|b| kept.insert(b.url.clone())).map(|mut b| {
            if b.title.is_empty() {
                b.title = address::short(&b.url);
            }
            b
        }));
        self.write("bookmarks.json", &self.bookmarks);
        let been: HashSet<(String, i64)> = self.history.iter().map(|v| (v.url.clone(), v.at)).collect();
        self.history.extend(found.visits.into_iter().filter(|v| !been.contains(&(v.url.clone(), v.at))));
        self.history.sort_by_key(|visit| visit.at);
        self.write_history();
        self.index();
        (self.bookmarks.len() - before.0, self.history.len() - before.1)
    }

    /// The windows of the last time.
    pub fn load_windows(&self) -> Vec<Session> {
        read::<Sessions>(&self.dir.join("session.json")).windows.into_iter().filter(|session| !session.tabs.is_empty()).collect()
    }

    /// Soon, and once for many changes: a page can change its address without end.
    pub fn save_windows_soon(&mut self, cx: &mut Context<Self>) {
        if self.windows_due {
            return;
        }
        self.windows_due = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ONCE_IN).await;
            let _ = this.update(cx, |this, _| this.save_windows_due());
        })
        .detach();
    }

    pub fn save_windows_due(&mut self) {
        if std::mem::take(&mut self.windows_due) {
            self.save_windows();
        }
    }

    pub fn save_windows(&self) {
        let windows = self.windows.open.values().filter(|session| !session.tabs.is_empty()).cloned().collect();
        self.write("session.json", &Sessions { windows });
    }

    pub fn close_window(&mut self, window: u64) {
        if !self.quitting {
            self.windows.close(window);
            self.save_windows();
        }
    }

    fn index(&mut self) {
        self.history_count += 1;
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
        self.history_count += 1;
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
        if !self.settings.keep_history {
            return;
        }
        let visit = Visit { url: url.to_owned(), title: title.to_owned(), at: now() };
        self.know(&visit);
        let line = serde_json::to_string(&visit).unwrap_or_default();
        let file = fs::OpenOptions::new().create(true).append(true).open(self.dir.join("history.jsonl"));
        if let Err(why) = file.and_then(|mut file| writeln!(file, "{line}")) {
            eprintln!("history could not be saved: {why}");
        }
        self.history.push(visit);
    }

    /// Forget the visits `gone` says, and what else names a site none are left of.
    pub fn forget(&mut self, gone: impl Fn(&Visit) -> bool) {
        let (gone, left) = std::mem::take(&mut self.history).into_iter().partition::<Vec<_>, _>(|visit| gone(visit));
        self.history = left;
        self.index();
        self.write_history();
        let sites = gone.iter().map(|visit| address::host(&visit.url)).collect();
        self.forget_sites(Some(sites));
    }

    /// Forget every visit, and all that names a site but for what the person keeps on purpose:
    /// bookmarks, shortcuts, permissions, and the list of downloads, which is asked about apart.
    pub fn forget_all(&mut self) {
        self.history.clear();
        self.index();
        self.write_history();
        self.last.clear();
        self.forget_sites(None);
        for name in ["session", "settings", "start", "zooms"] {
            let _ = fs::remove_file(self.dir.join(name).with_extension("broken"));
        }
    }

    /// The icon, the zoom, the volume and the place among the hidden shortcuts of `sites`, or of
    /// all, go: not those of a site still in the history, the bookmarks or the shortcuts.
    fn forget_sites(&mut self, sites: Option<HashSet<String>>) {
        let named = self.history.iter().map(|v| &v.url).chain(self.bookmarks.iter().chain(&self.start.pinned).map(|b| &b.url));
        let named: HashSet<String> = named.map(|url| address::host(url)).collect();
        let stays = |host: &str| named.contains(host) || sites.as_ref().is_some_and(|sites| !sites.contains(host));

        let files = |hosts: &HashSet<String>| hosts.iter().map(|host| self.icon_file(host)).collect::<HashSet<_>>();
        let (named_files, gone_files) = (files(&named), sites.as_ref().map(files));
        for file in fs::read_dir(self.dir.join("icons")).into_iter().flatten().flatten().map(|file| file.path()) {
            if !named_files.contains(&file) && gone_files.as_ref().is_none_or(|gone| gone.contains(&file)) {
                let _ = fs::remove_file(file);
            }
        }
        // Those of the open tabs stay in memory, or the page would write them again.
        let open: HashSet<String> = self.windows.open.values().flat_map(|session| &session.tabs).map(|tab| address::host(&tab.url)).collect();
        self.icons.retain(|host, _| stays(host) || open.contains(host));
        self.icons_kept.retain(|host, _| stays(host) || open.contains(host));

        self.zooms.retain(|host, _| stays(host));
        self.settings.volume.sites.retain(|origin, _| stays(&address::host(origin)));
        self.start.hidden.retain(|host| stays(host));
        self.write("zooms.json", &self.zooms);
        self.save_settings();
        self.save_start();
    }

    fn write_history(&self) {
        let lines: Vec<String> = self.history.iter().filter_map(|visit| serde_json::to_string(visit).ok()).collect();
        let text = if lines.is_empty() { String::new() } else { lines.join("\n") + "\n" };
        let (path, new) = (self.dir.join("history.jsonl"), self.dir.join("history.new"));
        if let Err(why) = fs::write(&new, text).and_then(|()| fs::rename(&new, &path)) {
            eprintln!("history could not be saved: {why}");
        }
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    fn save_bookmarks(&mut self) {
        self.write("bookmarks.json", &self.bookmarks);
        self.index();
    }

    /// Keep the page, last of its folder.
    pub fn add_bookmark(&mut self, url: &str, title: &str, folder: &str) {
        if !self.is_bookmarked(url) {
            let title = if title.is_empty() { address::short(url) } else { title.to_owned() };
            self.bookmarks.push(Bookmark { url: url.to_owned(), title, folder: folder.trim().to_owned() });
            self.save_bookmarks();
        }
    }

    /// Those `gone` says go away; each comes back with [`Store::put_back`].
    pub fn remove_bookmarks(&mut self, gone: impl Fn(&Bookmark) -> bool) -> Vec<(usize, Bookmark)> {
        let mut removed = Vec::new();
        for (n, bookmark) in std::mem::take(&mut self.bookmarks).into_iter().enumerate() {
            if gone(&bookmark) { removed.push((n, bookmark)) } else { self.bookmarks.push(bookmark) }
        }
        self.save_bookmarks();
        removed
    }

    pub fn put_back(&mut self, removed: Vec<(usize, Bookmark)>) {
        for (n, bookmark) in removed {
            if !self.is_bookmarked(&bookmark.url) {
                self.bookmarks.insert(n.min(self.bookmarks.len()), bookmark);
            }
        }
        self.save_bookmarks();
    }

    /// The bookmark of `url` becomes `new`.
    pub fn edit_bookmark(&mut self, url: &str, new: Bookmark) {
        if new.url != url && self.is_bookmarked(&new.url) {
            self.bookmarks.retain(|b| b.url != url);
        } else if let Some(bookmark) = self.bookmarks.iter_mut().find(|b| b.url == url) {
            *bookmark = new;
        }
        self.save_bookmarks();
    }

    /// Puts the bookmark of `url` at the place of `there`'s, in its folder too.
    pub fn move_bookmark(&mut self, url: &str, there: &str) {
        let at = |list: &[Bookmark], url: &str| list.iter().position(|b| b.url == url);
        let (Some(from), Some(to)) = (at(&self.bookmarks, url), at(&self.bookmarks, there)) else { return };
        if from != to {
            let mut bookmark = self.bookmarks.remove(from);
            bookmark.folder = self.bookmarks[at(&self.bookmarks, there).unwrap_or(0)].folder.clone();
            self.bookmarks.insert(to, bookmark);
            self.save_bookmarks();
        }
    }

    pub fn rename_folder(&mut self, folder: &str, name: &str) {
        for bookmark in self.bookmarks.iter_mut().filter(|b| b.folder == folder) {
            bookmark.folder = name.trim().to_owned();
        }
        self.save_bookmarks();
    }

    /// The folders, in the order of their first bookmarks.
    pub fn folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        for bookmark in self.bookmarks.iter().filter(|b| !b.folder.is_empty()) {
            if !folders.contains(&bookmark.folder) {
                folders.push(bookmark.folder.clone());
            }
        }
        folders
    }

    /// The bookmarks of a file, beside those there are; how many were new.
    pub fn take_bookmarks(&mut self, found: Vec<Bookmark>) -> usize {
        self.take_in(import::Found { bookmarks: found, ..Default::default() }).0
    }

    pub fn save_start(&self) {
        self.write("start.json", &self.start);
    }

    /// The downloads that are over, for the next run.
    pub fn save_downloads(&self) {
        let kept: Vec<Kept> = self
            .downloads
            .iter()
            .filter(|d| !d.private && d.state != DownloadState::Running)
            .take(DOWNLOADS_MOST)
            .map(|d| Kept {
                url: d.url.clone(),
                path: d.path.clone(),
                size: d.received,
                at: d.at,
                failed: if let DownloadState::Failed(why) = &d.state { Some(why.clone()) } else { None },
            })
            .collect();
        self.write("downloads.json", &kept);
    }

    /// Takes the downloads that are over off the list; the files stay.
    pub fn forget_downloads(&mut self, gone: impl Fn(&Download) -> bool) {
        self.downloads.retain(|d| d.state == DownloadState::Running || !gone(d));
        self.save_downloads();
        if self.downloads.is_empty() {
            let _ = fs::remove_file(self.dir.join("downloads.broken"));
        }
    }

    pub fn permission(&self, origin: &str, kind: PermissionKind) -> Option<bool> {
        self.permissions.get(origin)?.get(&format!("{kind:?}")).copied()
    }

    /// Keep the answer for a site; `None` asks again the next time.
    pub fn permit(&mut self, origin: &str, kind: &str, allow: Option<bool>) {
        // Pages that are of no site all say this one.
        if matches!(origin, "" | "null") {
            return;
        }
        let site = self.permissions.entry(origin.to_owned()).or_default();
        match allow {
            Some(allow) => site.insert(kind.to_owned(), allow),
            None => site.remove(kind),
        };
        self.permissions.retain(|_, kinds| !kinds.is_empty());
        self.write("permissions.json", &self.permissions);
        if kind == notes::KIND {
            self.choices.set(&self.permissions);
        }
    }

    pub fn zoom(&self, url: &str) -> f32 {
        self.zooms.get(&address::host(url)).copied().unwrap_or(self.settings.zoom)
    }

    pub fn set_zoom(&mut self, url: &str, zoom: f32) {
        let host = address::host(url);
        if zoom == self.settings.zoom {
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
                swap_red_blue(&mut icon);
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
        // One that moves is written now and then.
        let due = self.icons_kept.get(&host).is_none_or(|last| last.elapsed() > Duration::from_secs(60));
        if let Some(bytes) = icon.as_bytes(0).filter(|_| due) {
            self.icons_kept.insert(host.clone(), Instant::now());
            let mut rgba = bytes.to_vec();
            swap_red_blue(&mut rgba);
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

    /// The places of the downloads a window shows: those of private windows only in one.
    pub fn downloads_in(&self, private: bool) -> impl Iterator<Item = usize> + '_ {
        self.downloads.iter().enumerate().filter(move |(_, d)| private || !d.private).map(|(n, _)| n)
    }

    /// The person has seen how they ended.
    pub fn downloads_seen(&mut self) {
        self.downloads.iter_mut().for_each(|download| download.fresh = false);
    }

    pub fn downloading(&self) -> bool {
        self.downloads.iter().any(|d| d.state == DownloadState::Running)
    }

    pub fn progress(&mut self, now: DownloadProgress, cx: &mut Context<Self>) {
        let DownloadProgress { id, received, total, state } = now;
        if let Some(download) = self.downloads.iter_mut().find(|d| d.id == id && !d.old) {
            let over = download.state != state;
            if over {
                download.changed = Instant::now();
                download.fresh = true;
            }
            (download.received, download.total, download.state) = (received, total, state);
            if over {
                self.save_downloads();
            }
            cx.notify();
        }
    }
}

fn kept_downloads(kept: Vec<Kept>) -> Vec<Download> {
    kept.into_iter()
        .map(|Kept { url, path, size, at, failed }| Download {
            fresh: false,
            old: true,
            private: false,
            at,
            id: 0,
            tab: Default::default(),
            url,
            path,
            received: size,
            total: None,
            state: failed.map_or(DownloadState::Done, DownloadState::Failed),
            since: Instant::now(),
            changed: Instant::now(),
        })
        .collect()
}

// PNG uses RGBA and GPUI stores BGRA. The same swap works in both directions.
fn swap_red_blue(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

/// What another browser had that Varco did not.
fn added(bookmarks: usize, visits: usize, name: &str) -> String {
    let count = |n: usize, one: &str, many: &str| format!("{} {}", grouped(n), if n == 1 { one } else { many });
    let (bookmarks_are, visits_are) = (count(bookmarks, "bookmark", "bookmarks"), count(visits, "visited page", "visited pages"));
    match (bookmarks, visits) {
        (0, 0) => format!("Nothing new in {name}."),
        (0, _) => format!("Added {visits_are} from {name}."),
        (_, 0) => format!("Added {bookmarks_are} from {name}."),
        _ => format!("Added {bookmarks_are} and {visits_are} from {name}."),
    }
}

/// 50,000 for 50000.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let cut = |(i, digit): (usize, char)| (i > 0 && (digits.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([digit]);
    digits.chars().enumerate().flat_map(cut).collect()
}

/// A page is often sent under a name that says nothing of its kind, and no program would open it.
pub fn whole_name(name: String, mime: &str) -> String {
    let page = mime.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/html"));
    let known = [".html", ".htm", ".xhtml"].iter().any(|end| name.to_ascii_lowercase().ends_with(end));
    if page && !known { format!("{}.html", if name.is_empty() { "page" } else { &name }) } else { name }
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

pub fn home() -> PathBuf {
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
    let dir = profile_dir();
    if cfg!(all(feature = "native", not(feature = "engine"))) {
        dir.join("native-preview")
    } else {
        dir
    }
}

fn profile_dir() -> PathBuf {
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
    fn clearing_the_history_leaves_no_name_of_a_site() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("icons")).unwrap();
        let mut store = Store::load(dir.path().to_owned());
        let sites = ["clinic.example", "news.example", "kept.example", "unseen.example"];
        for (at, site) in (1..).zip(sites) {
            let url = format!("https://{site}/");
            if site != "unseen.example" {
                store.history.push(Visit { url: url.clone(), title: site.into(), at });
            }
            store.keep_icon(&url, Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))])));
            store.set_zoom(&url, 1.5);
            let mut volume = varco_extensions::volume::Boost::default();
            volume.visit(format!("https://{site}"), &store.settings.volume, false);
            volume.remember(&mut store.settings.volume, false, true);
            store.start.hidden.push(site.into());
        }
        assert_eq!(store.settings.volume.sites.len(), sites.len());
        store.add_bookmark("https://kept.example/page", "", "");
        fs::write(dir.path().join("zooms.broken"), "clinic.example").unwrap();
        let named = |site: &str| {
            let files = [dir.path().to_owned(), dir.path().join("icons")].into_iter().flat_map(|folder| fs::read_dir(folder).unwrap().flatten());
            let mut names: Vec<String> = files
                .filter(|file| file.path().is_file())
                .filter(|file| file.file_name().to_string_lossy().contains(site) || String::from_utf8_lossy(&fs::read(file.path()).unwrap()).contains(site))
                .map(|file| file.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };

        // Of one site, as "Last hour" may do.
        store.forget(|visit| visit.url.contains("clinic"));
        assert_eq!(named("clinic.example"), ["zooms.broken"]);
        assert_eq!(named("news.example"), ["history.jsonl", "news.example.png", "settings.json", "start.json", "zooms.json"]);
        assert_eq!(named("unseen.example").len(), 4);

        store.forget_all();
        for site in ["clinic.example", "news.example", "unseen.example"] {
            assert!(named(site).is_empty(), "{:?} still name {site}", named(site));
        }
        assert_eq!(named("kept.example"), ["bookmarks.json", "kept.example.png", "settings.json", "start.json", "zooms.json"]);
    }

    #[test]
    fn icon_colors_round_trip_between_png_and_gpui() {
        let rgba = [1, 2, 3, 255, 4, 5, 6, 70];
        let mut bytes = rgba;
        swap_red_blue(&mut bytes);
        assert_eq!(bytes, [3, 2, 1, 255, 6, 5, 4, 70]);
        swap_red_blue(&mut bytes);
        assert_eq!(bytes, rgba);
    }

    #[test]
    fn volume_preferences_upgrade_and_round_trip_without_changing_network_filters() {
        let mut settings: Settings = serde_json::from_str(r#"{"extensions":{"adblock":false}}"#).unwrap();
        assert!(settings.volume.enabled && settings.volume.sites.is_empty());
        let mut boost = varco_extensions::volume::Boost::default();
        boost.visit("https://example.test".into(), &settings.volume, false);
        boost.set(275);
        boost.remember(&mut settings.volume, false, true);
        let saved = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded, settings);
        assert!(!loaded.extensions["adblock"]);
        let mut reopened = varco_extensions::volume::Boost::default();
        reopened.visit("https://example.test".into(), &loaded.volume, false);
        assert_eq!(reopened.percent(), 275);
    }

    #[test]
    fn tab_layout_defaults_to_compact_and_keeps_a_saved_choice() {
        let old: Settings = serde_json::from_str(r#"{"appearance":"dark","restore":false}"#).unwrap();
        assert_eq!(old.tab_layout, TabLayout::Compact);
        assert_eq!(old.appearance, Appearance::Dark);
        assert!(!old.restore);

        for tab_layout in [TabLayout::Compact, TabLayout::Expanded, TabLayout::Horizontal] {
            let settings = Settings { tab_layout, ..old.clone() };
            let saved = serde_json::to_string(&settings).unwrap();
            assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), settings);
        }
    }

    #[test]
    fn a_file_never_leaves_its_folder_nor_takes_the_place_of_another() {
        let dir = Path::new("/d");
        let none = |_: &Path| false;
        assert_eq!(free_name(dir, "report.pdf", none), Path::new("/d/report.pdf"));
        assert_eq!(free_name(dir, "../../etc/passwd", none), Path::new("/d/passwd"));
        assert_eq!(free_name(dir, "..", none), Path::new("/d/download"));
        assert_eq!(whole_name("Arch_bridge".into(), "text/html; charset=utf-8"), "Arch_bridge.html");
        assert_eq!(whole_name("index.HTM".into(), "text/html"), "index.HTM");
        assert_eq!(whole_name("a.tar".into(), "application/x-tar"), "a.tar");
        assert_eq!(free_name(dir, "C:\\x\\.bashrc", none), Path::new("/d/bashrc"));
        let taken = |p: &Path| p == Path::new("/d/a.zip") || p == Path::new("/d/a (1).zip");
        assert_eq!(free_name(dir, "a.zip", taken), Path::new("/d/a (2).zip"));
    }

    #[test]
    fn the_windows_open_are_found_again_and_the_last_one_closed() {
        let session = |url: &str| Session { tabs: vec![Saved { url: url.into(), title: String::new(), pinned: false }], ..Session::default() };
        let mut windows = Windows::default();
        let (a, b) = (windows.add(), windows.add());
        windows.put(a, session("a"));
        windows.put(b, session("b"));
        windows.close(a);
        assert_eq!(windows.open.values().collect::<Vec<_>>(), [&session("b")]);
        windows.close(b);
        assert_eq!(windows.open.len(), 1);
        let c = windows.add();
        windows.put(c, session("c"));
        assert_eq!(windows.open.values().collect::<Vec<_>>(), [&session("c")]);
    }

    #[test]
    fn what_came_is_told_without_noughts() {
        assert_eq!(added(1, 50_000, "Firefox"), "Added 1 bookmark and 50,000 visited pages from Firefox.");
        assert_eq!(added(0, 1, "Chrome"), "Added 1 visited page from Chrome.");
        assert_eq!(added(2, 0, "Chrome"), "Added 2 bookmarks from Chrome.");
        assert_eq!(added(0, 0, "Edge"), "Nothing new in Edge.");
    }

    #[test]
    fn a_long_number_is_grouped() {
        assert_eq!([0, 999, 1000, 50_000, 1_234_567].map(grouped), ["0", "999", "1,000", "50,000", "1,234,567"]);
    }

    #[test]
    fn a_page_is_known_by_its_visits_and_its_bookmark() {
        let dir = std::env::temp_dir().join(format!("varco-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = Store::load(dir.clone());
        store.visited("https://a.org/", "A");
        store.visited("https://a.org/", "");
        store.visited("https://b.org/", "B");
        store.add_bookmark("https://a.org/", "A", "");
        let known = &store.known["https://a.org/"];
        assert_eq!((known.visits, known.title.as_str(), known.bookmark), (2, "A", true));
        store.forget(|visit| visit.url.contains("a.org"));
        assert_eq!(store.known["https://a.org/"].visits, 0);
        assert_eq!(fs::read_to_string(dir.join("history.jsonl")).unwrap().lines().count(), 1);

        // Out of another browser, twice: what is there already is not there twice.
        for (n, new) in [(1, (1, 2)), (2, (0, 0))] {
            let visit = |url: &str, at| Visit { url: url.into(), title: String::new(), at };
            let bookmark = |url: &str| Bookmark { url: url.into(), title: String::new(), folder: String::new() };
            let found = import::Found { bookmarks: vec![bookmark("https://a.org/"), bookmark("https://c.org/")], visits: vec![visit("https://c.org/", 5), visit("https://a.org/", 9)], ..Default::default() };
            assert_eq!(store.take_in(found), new, "time {n}");
        }
        let store = Store::load(dir.clone());
        assert_eq!(store.history.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(), ["https://c.org/", "https://a.org/", "https://b.org/"]);
        assert_eq!(store.bookmarks.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["A", "c.org"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bookmarks_go_in_folders_and_come_back() {
        // As the versions before folders wrote them.
        let old: Vec<Bookmark> = serde_json::from_str(r#"[{"url":"https://a.org/","title":"A"}]"#).unwrap();
        assert_eq!(old[0].folder, "");
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().to_owned());
        for (url, folder) in [("a", ""), ("b", "Work"), ("c", "Play"), ("d", "Work")] {
            store.add_bookmark(url, "", folder);
        }
        assert_eq!(store.folders(), ["Work", "Play"]);
        store.move_bookmark("a", "c");
        assert_eq!(store.bookmarks.iter().map(|b| (b.url.as_str(), b.folder.as_str())).collect::<Vec<_>>(), [("b", "Work"), ("c", "Play"), ("a", "Play"), ("d", "Work")]);
        let before = store.bookmarks.clone();
        let gone = store.remove_bookmarks(|b| b.folder == "Work");
        assert_eq!(store.folders(), ["Play"]);
        store.put_back(gone);
        assert_eq!(store.bookmarks, before);
        store.rename_folder("Work", " Job ");
        assert_eq!(Store::load(dir.path().to_owned()).folders(), ["Job", "Play"]);
    }

    #[test]
    fn downloads_are_kept_and_the_private_ones_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().to_owned());
        let download = |url: &str, private, state| Download { private, state, url: url.into(), ..kept_downloads(vec![Kept { url: String::new(), path: "/d/a.zip".into(), size: 7, at: 5, failed: None }]).remove(0) };
        store.downloads = vec![
            download("a", false, DownloadState::Done),
            download("b", true, DownloadState::Done),
            download("c", false, DownloadState::Running),
            download("d", false, DownloadState::Failed("No room".into())),
        ];
        store.save_downloads();
        let kept: Vec<_> = Store::load(dir.path().to_owned()).downloads.into_iter().map(|d| (d.url, d.received, d.state)).collect();
        assert_eq!(kept, [("a".to_owned(), 7, DownloadState::Done), ("d".to_owned(), 7, DownloadState::Failed("No room".into()))]);
    }
}

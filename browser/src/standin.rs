//! A stand-in for the engine, to work on the window without building Servo: its pages are
//! pictures, that scroll and nothing more. `VARCO_STANDIN` names a folder with `pages.json`, a
//! list of [`Page`]; without it every page is blank.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;
use varco_view::api::{Command, DialogKind, DownloadState, Event, Frame, Incoming, LoadState, TILE, TabId, Tile};
use varco_view::{Commands, Incomings};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Page {
    url: String,
    title: String,
    /// PNG files in the folder.
    picture: String,
    dark: String,
    icon: String,
    /// The text a script finds in it: a file as `reading.js` answers.
    article: String,
    /// What it does once loaded: `alert`, `prompt`, `sign-in`, `permission`, `download`,
    /// `unreachable`, `certificate`, `crash`, `menu`, `link`.
    then: String,
}

#[derive(Default)]
struct Tab {
    size: (u32, u32),
    scroll: u32,
    dark: bool,
    visited: Vec<String>,
    at: usize,
    picture: image::RgbaImage,
}

struct Standin {
    dir: PathBuf,
    pages: Vec<Page>,
    tabs: HashMap<TabId, Tab>,
    out: Incomings,
}

pub fn start(out: Incomings) -> std::io::Result<Commands> {
    let dir = std::env::var_os("VARCO_STANDIN").map(PathBuf::from).unwrap_or_default();
    let pages = std::fs::read(dir.join("pages.json")).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let (tx, rx) = mpsc::channel::<Command>();
    std::thread::spawn(move || {
        let mut standin = Standin { dir, pages, tabs: HashMap::new(), out };
        for command in rx {
            standin.take(command);
        }
    });
    Ok(Box::new(move |command| {
        let _ = tx.send(command);
    }))
}

impl Standin {
    fn say(&self, event: Event) {
        (self.out)(Incoming::Event(event));
    }

    fn take(&mut self, command: Command) {
        let Some(tab) = command.tab() else { return };
        match command {
            Command::Open { url, width, height, .. } => {
                self.tabs.insert(tab, Tab { size: (width, height), ..Tab::default() });
                self.navigate(tab, url);
            }
            Command::Navigate { url, .. } => self.navigate(tab, url),
            Command::Back { .. } | Command::Forward { .. } => {
                if let Some(state) = self.tabs.get_mut(&tab) {
                    let at = if matches!(command, Command::Back { .. }) { state.at.wrapping_sub(1) } else { state.at + 1 };
                    if at < state.visited.len() {
                        state.at = at;
                        self.load(tab);
                    }
                }
            }
            Command::Reload { .. } => self.load(tab),
            Command::Resize { width, height, .. } => {
                if let Some(state) = self.tabs.get_mut(&tab) {
                    state.size = (width, height);
                    self.draw(tab);
                }
            }
            Command::Theme { dark, .. } => {
                if let Some(state) = self.tabs.get_mut(&tab) {
                    state.dark = dark;
                    self.picture(tab);
                }
            }
            Command::Wheel { dy, .. } => {
                if let Some(state) = self.tabs.get_mut(&tab) {
                    let most = state.picture.height().saturating_sub(state.size.1);
                    state.scroll = (state.scroll as f64 - dy).clamp(0.0, most as f64) as u32;
                    self.draw(tab);
                }
            }
            Command::Find { text, again, forward, .. } => {
                // As many places as letters, and none for a number: enough to see the bar work.
                let total = text.chars().filter(|c| c.is_alphabetic()).count() * 3;
                let current = if total == 0 { 0 } else if !again { 1 } else if forward { 2 } else { total };
                self.say(Event::Found { tab, current, total });
            }
            Command::Eval { id, .. } => {
                let article = std::fs::read_to_string(self.dir.join(self.page(tab).article)).unwrap_or_default();
                self.say(Event::Evaluated { tab, id, result: Ok(article) });
            }
            Command::DownloadTo { id, path: Some(_), .. } => {
                for part in 0..6 {
                    self.say(Event::DownloadProgress { tab, id, received: part * 9_600_000, total: Some(76_800_000), state: DownloadState::Running });
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
            Command::Close { .. } => {
                self.tabs.remove(&tab);
            }
            _ => {}
        }
    }

    fn navigate(&mut self, tab: TabId, url: String) {
        if let Some(state) = self.tabs.get_mut(&tab) {
            state.visited.truncate(state.at + 1);
            state.visited.push(url);
            state.at = state.visited.len() - 1;
            self.load(tab);
        }
    }

    fn page(&self, tab: TabId) -> Page {
        let url = self.tabs.get(&tab).and_then(|state| state.visited.get(state.at)).cloned().unwrap_or_default();
        self.pages.iter().find(|page| page.url == url).cloned().unwrap_or(Page { url, ..Page::default() })
    }

    fn load(&mut self, tab: TabId) {
        let page = self.page(tab);
        let Some(state) = self.tabs.get_mut(&tab) else { return };
        state.scroll = 0;
        let (back, forward) = (state.at > 0, state.at + 1 < state.visited.len());
        self.say(Event::Url { tab, url: page.url.clone() });
        self.say(Event::Load { tab, state: LoadState::Started });
        self.say(Event::History { tab, back, forward });
        self.say(Event::Security { tab, secure: page.url.starts_with("https://") });
        std::thread::sleep(Duration::from_millis(120));
        let host = page.url.split('/').nth(2).unwrap_or_default().to_owned();
        match page.then.as_str() {
            "unreachable" => return self.say(Event::Failed { tab, url: page.url, reason: "The site’s name was not found (DNS).".into() }),
            "certificate" => {
                let reason = "The certificate expired on November 3, 2026.".into();
                return self.say(Event::Certificate { tab, url: page.url, host, reason, fatal: false });
            }
            "crash" => return self.say(Event::Crashed { tab, reason: String::new() }),
            _ => {}
        }
        self.say(Event::Title { tab, title: Some(page.title.clone()) });
        if let Ok(icon) = image::open(self.dir.join(&page.icon)) {
            let icon = icon.to_rgba8();
            self.say(Event::Icon { tab, width: icon.width(), height: icon.height(), rgba: icon.into_raw() });
        }
        self.picture(tab);
        self.say(Event::Load { tab, state: LoadState::Complete });
        let origin = host.clone();
        match page.then.as_str() {
            "alert" => self.say(Event::Dialog { tab, id: 1, kind: DialogKind::Confirm, message: "Remove this draft? You can’t get it back.".into(), origin }),
            "prompt" => self.say(Event::Dialog { tab, id: 1, kind: DialogKind::Prompt("Notes".into()), message: "A name for the new folder".into(), origin }),
            "sign-in" => self.say(Event::SignIn { tab, id: 2, host, realm: String::new(), proxy: false }),
            "permission" => self.say(Event::NotifyAsk { tab, id: 3, origin: format!("https://{host}") }),
            "download" => self.say(Event::Download {
                tab,
                id: 4,
                url: page.url,
                name: "rust-1.98.0-x86_64-unknown-linux-gnu.tar.xz".into(),
                mime: "application/x-xz".into(),
                size: Some(76_800_000),
            }),
            "menu" => {
                let link = Some("https://en.wikipedia.org/wiki/Triumphal_arch".into());
                self.say(Event::Menu { tab, x: 560, y: 260, link, image: None, selection: String::new(), editable: false });
            }
            "link" => self.say(Event::Hover { tab, url: Some("https://en.wikipedia.org/wiki/Roman_architecture".into()) }),
            _ => {}
        }
    }

    fn picture(&mut self, tab: TabId) {
        let page = self.page(tab);
        let Some(state) = self.tabs.get_mut(&tab) else { return };
        let name = if state.dark && !page.dark.is_empty() { &page.dark } else { &page.picture };
        state.picture = image::open(self.dir.join(name)).map(|picture| picture.to_rgba8()).unwrap_or_default();
        self.draw(tab);
    }

    fn draw(&self, tab: TabId) {
        let Some(state) = self.tabs.get(&tab) else { return };
        let (width, height) = state.size;
        let mut tiles = Vec::new();
        for y in (0..height).step_by(TILE as usize) {
            for x in (0..width).step_by(TILE as usize) {
                let (w, h) = (TILE.min(width - x), TILE.min(height - y));
                let mut bgra = Vec::with_capacity((w * h * 4) as usize);
                for row in y..y + h {
                    for column in x..x + w {
                        let [r, g, b, _] = state.picture.get_pixel_checked(column, row + state.scroll).map_or([255; 4], |p| p.0);
                        bgra.extend([b, g, r, 255]);
                    }
                }
                tiles.push(Tile { x, y, width: w, height: h, bgra });
            }
        }
        (self.out)(Incoming::Frame(Frame { tab, width, height, tiles, moving: None }));
    }
}

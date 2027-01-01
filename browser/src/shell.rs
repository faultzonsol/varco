//! A window: its tabs, what is typed in the address field, what is open over the page. How each
//! part looks is in the modules beside this one.

use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::SliderState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::menu;
use varco_view::api::{AskId, Command, DownloadState, PermissionKind, TabId};
use varco_view::{PageEvent, PageView};

use crate::actions::*;
use crate::default::Made;
use crate::import::Source;
use crate::history::Rows;
use crate::reading::{Article, script};
use crate::store::{Appearance, Download, ONCE_IN, Saved, Session, TabLayout, free_name, now, store, whole_name};
use crate::suggest::{Act, Suggestion, complete, suggest, usual};
use crate::theme::{self, Palette};
use crate::toolbar::Places;
use crate::{address, brand, notes};

pub const ADDRESS_HINT: &str = "Search or enter address";
/// The longest address the history keeps, and how many addresses one page may add to it.
const ADDRESS_MOST: usize = 8192;
const RECORDS_MOST: usize = 200;
/// The pages a tab remembers having shown.
const TRAIL_MOST: usize = 15;
/// None of the suggestions: Enter takes what the field has.
const NONE: usize = usize::MAX;

/// The permissions a site may be given, besides the notifications. The others are refused without a
/// question: in the engine the camera and the microphone are not real yet, and nothing says where one is.
const OFFERED: &[PermissionKind] = if cfg!(feature = "engine") {
    &[]
} else {
    &[PermissionKind::Camera, PermissionKind::Microphone, PermissionKind::Location, PermissionKind::Clipboard]
};

/// The browser's own pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    History,
    Bookmarks,
    Downloads,
    Settings,
}

impl Own {
    pub const ALL: [Own; 4] = [Own::History, Own::Bookmarks, Own::Downloads, Own::Settings];

    pub fn name(self) -> &'static str {
        match self {
            Own::History => "History",
            Own::Bookmarks => "Bookmarks",
            Own::Downloads => "Downloads",
            Own::Settings => "Settings",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Own::History => "history",
            Own::Bookmarks => "bookmark",
            Own::Downloads => "download",
            Own::Settings => "settings",
        }
    }

    pub fn url(self) -> String {
        format!("{}://{}", brand::SCHEME, self.name().to_lowercase())
    }

    fn of(url: &str) -> Option<Own> {
        Own::ALL.into_iter().find(|own| own.url() == url.trim_end_matches('/'))
    }
}

pub enum Place {
    /// A new tab.
    Start,
    Own(Own),
    Web(Entity<PageView>),
}

/// A site's question that waits for the person.
pub struct Permission {
    pub id: AskId,
    pub origin: String,
    pub kind: PermissionKind,
}

pub struct Tab {
    pub id: u64,
    pub place: Place,
    pub boost: varco_extensions::volume::Boost,
    pub pinned: bool,
    pub title: String,
    /// The page gave it: it goes when the page has none. One kept from the last time stays.
    titled: bool,
    pub url: String,
    pub icon: Option<Arc<RenderImage>>,
    pub asks: VecDeque<Permission>,
    /// A page opened it, not the person.
    opened: bool,
    /// The address last written in the history.
    recorded: String,
    /// The pages it has shown, the last one last: their address and title.
    pub trail: Vec<(String, String)>,
    /// The page has an article: what it said when asked, and the question still open.
    pub readable: bool,
    pub probe: Option<u64>,
    /// How many times it was asked, and when.
    probed: (u8, Option<Instant>),
    /// The article, when it is shown in the place of the page, and the question for it.
    pub article: Option<Rc<Article>>,
    pub reading_asked: Option<u64>,
    pub reading_scroll: ScrollHandle,
    /// When, whether another is due, and how many this page has written.
    recorded_at: Option<Instant>,
    record_due: bool,
    records: usize,
    /// What the person had done in the page ([`PageView::acts`]) at its last download, and at the one refused.
    downloaded: Option<u64>,
    refused: Option<u64>,
    _page: Option<Subscription>,
}

impl Tab {
    pub fn page(&self) -> Option<&Entity<PageView>> {
        match &self.place {
            Place::Web(page) => Some(page),
            _ => None,
        }
    }

    pub fn shown_title(&self) -> String {
        match &self.place {
            Place::Start => "New Tab".into(),
            Place::Own(own) => own.name().into(),
            Place::Web(_) if self.title.is_empty() => address::short(&self.url),
            Place::Web(_) => self.title.clone(),
        }
    }

    pub fn saved(&self) -> Saved {
        Saved { url: self.url.clone(), title: self.title.clone(), pinned: self.pinned }
    }
}

/// What is open over the page, one at a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Panel {
    Downloads,
    Site,
    Volume,
    /// The pages this tab has shown, under the way back.
    Trail,
    /// The page's bookmark, under its star.
    Bookmark,
    /// What a folder of the bookmarks bar has.
    Folder { n: usize, at: Point<Pixels> },
    // Those in the middle of the window.
    Tabs,
    Keys,
    Clear,
    Edit(Edit),
}

/// What a dialog with fields is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    /// By its place in the store.
    Bookmark(usize),
    Folder(usize),
    /// One of the start page's own; `None` for a new one.
    Shortcut(Option<usize>),
    Engine,
}

/// A line over the page, and what it offers to do about it.
struct Notice {
    text: String,
    offer: Option<(&'static str, Offer)>,
    _over: Task<()>,
}

/// A row of a menu that does `act` in this window.
pub fn item(
    glyph: &'static str, label: impl Into<SharedString>, key: &'static str, cx: &Context<Shell>,
    act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> Option<menu::Row> {
    let shell = cx.weak_entity();
    Some(menu::row(glyph, label, key, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| {
            act(shell, window, cx);
            cx.notify();
        });
    }))
}

pub type Offer = Rc<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;

pub struct Finding {
    pub current: usize,
    pub total: usize,
    pub match_case: bool,
}

pub struct Shell {
    pub private: bool,
    pub focus: FocusHandle,
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Its number among the windows to open again; a private one has none.
    window: Option<u64>,
    next: u64,
    closed: Vec<(usize, Saved)>,
    pub address: Entity<InputState>,
    /// The address field has the keys, with what it offers.
    pub addressing: bool,
    pub suggestions: Vec<Suggestion>,
    /// The one the arrows are on.
    pub chosen: usize,
    pub typed: String,
    pub panel: Option<Panel>,
    pub volume_slider: Entity<SliderState>,
    pub find: Option<Finding>,
    pub find_text: Entity<InputState>,
    pub look: Entity<InputState>,
    /// The fields of what is being edited: a name, an address, and a folder or a keyword.
    pub fields: [Entity<InputState>; 3],
    /// Why what they have can't be kept.
    pub wrong: Option<&'static str>,
    pub tabs_text: Entity<InputState>,
    /// The tab the arrows are on, among those found.
    pub tabs_chosen: usize,
    pub clear: Clear,
    pub history: Rows,
    /// The folders shut in the page of the bookmarks.
    pub shut: std::collections::HashSet<String>,
    pub sections: ScrollHandle,
    /// The section of the settings that was asked for, until the page is scrolled.
    pub section: Option<usize>,
    /// The compact sidebar is open over the page, as the pointer is on it.
    pub peeking: bool,
    /// What it is about to do.
    peek: Option<(bool, Task<()>)>,
    /// The keys are in what is open over the page.
    pub panel_focus: FocusHandle,
    pub palette: Palette,
    /// Where the address and the tools of the bar are in the window, as last drawn.
    pub field: Rc<Cell<Bounds<Pixels>>>,
    pub places: Places,
    /// The menu that is open, if there is one, is the window's and not that of a right click.
    pub menu_open: bool,
    /// The page fills the screen: nothing of the window over it.
    pub page_fullscreen: bool,
    /// It goes away by itself after a while.
    notice: Option<Notice>,
    /// When something with buttons came over the page by the page's doing: a click meant for the page
    /// is not one for it.
    pub popped: Instant,
    /// The person is asked where to keep a file they did not ask for.
    asking_where: bool,
    /// The window has the keys only because the page is not there.
    took_keys: bool,
    /// The tab whose certificate page shows its details.
    pub details: Option<u64>,
    pub strip: ScrollHandle,
    /// The layout, active tab ID and index, tab count, and window size when the tabs last scrolled.
    pub strip_at: Option<(TabLayout, u64, usize, usize, Size<Pixels>)>,
    resized: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(private: bool, open: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder(ADDRESS_HINT));
        let find_text = cx.new(|cx| InputState::new(window, cx).placeholder("Find in page"));
        let look = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let fields = std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
        let tabs_text = cx.new(|cx| InputState::new(window, cx).placeholder("Search tabs"));
        let volume_slider = cx.new(|_| SliderState::new());
        let mut subscriptions = vec![
            cx.subscribe_in(&tabs_text, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.tabs_chosen = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.open_found_tab(this.tabs_chosen, window, cx),
                _ => {}
            }),
            cx.subscribe(&volume_slider, Self::on_volume_slider),
            cx.subscribe_in(&address, window, |this, _, event, window, cx| this.on_address(event, window, cx)),
            cx.subscribe_in(&find_text, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.find_next(true, false, cx),
                InputEvent::PressEnter { shift, .. } => this.find_next(!shift, true, cx),
                _ => {}
            }),
            cx.observe(&look, |_, _, cx| cx.notify()),
            cx.observe(&store(cx), |this, store, cx| {
                if !store.read(cx).settings.volume.enabled {
                    this.disable_volume(cx);
                }
                cx.notify();
            }),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                if !this.private && window.is_window_active() {
                    let front = Some((cx.weak_entity(), window.window_handle()));
                    store(cx).update(cx, |store, _| store.front = front);
                }
                // The person may come back from the system's settings.
                if window.is_window_active() && matches!(this.tab().place, Place::Own(Own::Settings)) {
                    Self::look_around(cx);
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                // Once it has its size, not at every step of the way.
                this.resized = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = this.update_in(cx, |this, window, cx| this.save(window, cx));
                }));
            }),
            cx.on_release(|this, cx| {
                if let Some(window) = this.window {
                    store(cx).update(cx, |store, _| store.close_window(window));
                }
            }),
        ];
        for field in &fields {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change if this.wrong.take().is_some() => cx.notify(),
                InputEvent::PressEnter { .. } => this.keep_edit(window, cx),
                _ => {}
            }));
        }
        let me = (cx.weak_entity(), window.window_handle());
        store(cx).update(cx, |store, _| {
            store.shells.retain(|(shell, _)| shell.upgrade().is_some());
            store.shells.push(me.clone());
            if !private {
                store.front = Some(me);
            }
        });
        let mut shell = Shell {
            private,
            focus: cx.focus_handle(),
            tabs: Vec::new(),
            active: 0,
            window: (!private).then(|| store(cx).update(cx, |store, _| store.windows.add())),
            next: 1,
            closed: Vec::new(),
            address,
            addressing: false,
            suggestions: Vec::new(),
            chosen: 0,
            typed: String::new(),
            panel: None,
            volume_slider,
            find: None,
            find_text,
            look,
            fields,
            wrong: None,
            tabs_text,
            tabs_chosen: 0,
            clear: Clear::default(),
            history: Rows::default(),
            shut: Default::default(),
            sections: ScrollHandle::new(),
            section: None,
            peeking: false,
            peek: None,
            panel_focus: cx.focus_handle(),
            palette: Palette::light(),
            field: Rc::default(),
            places: Places::default(),
            menu_open: false,
            page_fullscreen: false,
            notice: None,
            popped: Instant::now(),
            asking_where: false,
            took_keys: false,
            details: None,
            strip: ScrollHandle::new(),
            strip_at: None,
            resized: None,
            _subscriptions: subscriptions,
        };
        for saved in &open.tabs {
            shell.add(saved, shell.tabs.len(), window, cx);
        }
        if shell.tabs.is_empty() {
            shell.new_tab(window, cx);
        } else {
            shell.show(open.active.min(shell.tabs.len() - 1), window, cx);
        }
        shell
    }

    // ---- tabs ----

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn page(&self) -> Option<Entity<PageView>> {
        self.tab().page().cloned()
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// A tab on `saved`, at `at`; not shown yet, so its page does not load.
    fn add(&mut self, saved: &Saved, at: usize, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let id = self.next;
        self.next += 1;
        let tab = Tab {
            id,
            place: Place::Start,
            boost: Default::default(),
            pinned: saved.pinned,
            title: saved.title.clone(),
            titled: false,
            url: String::new(),
            icon: None,
            asks: VecDeque::new(),
            opened: false,
            recorded: String::new(),
            trail: Vec::new(),
            readable: false,
            probe: None,
            probed: (0, None),
            article: None,
            reading_asked: None,
            reading_scroll: ScrollHandle::new(),
            recorded_at: None,
            record_due: false,
            records: 0,
            downloaded: None,
            refused: None,
            _page: None,
        };
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, tab);
        if at <= self.active && self.tabs.len() > 1 {
            self.active += 1;
        }
        self.go_in(at, &saved.url, 0, window, cx);
        self.tabs[at].title = saved.title.clone();
        at
    }

    /// The tab at `at` goes to `url`.
    fn go_in(&mut self, at: usize, url: &str, sandbox: u32, window: &mut Window, cx: &mut Context<Self>) {
        let url = url.to_owned();
        let (own, private) = (Own::of(&url), self.private);
        if let (None, false, Place::Web(page)) = (own, url.is_empty(), &self.tabs[at].place) {
            page.update(cx, |page, cx| page.navigate(url, cx));
            return;
        }
        let page = (own.is_none() && !url.is_empty()).then(|| cx.new(|cx| PageView::new(url.clone(), window, cx).sandboxed(sandbox).private(private).sheets_outside().opens_windows().saves_pages(true)));
        if let Some(own) = own {
            let hint = match own {
                Own::History => "Search history",
                Own::Bookmarks => "Search bookmarks",
                Own::Downloads => "Search downloads",
                Own::Settings => "Search settings",
            };
            self.look.update(cx, |look, cx| {
                look.set_placeholder(hint, window, cx);
                look.set_value("", window, cx);
            });
            if own == Own::Settings {
                Self::look_around(cx);
            }
        }
        let heard = page.as_ref().map(|page| cx.subscribe_in(page, window, Self::on_page));
        store(cx).update(cx, |store, _| store.load_icons([url.clone()]));
        let icon = store(cx).read(cx).icon(&url);
        let tab = &mut self.tabs[at];
        tab.boost = Default::default();
        tab.place = match (own, page) {
            (Some(own), _) => Place::Own(own),
            (None, Some(page)) => Place::Web(page),
            (None, None) => Place::Start,
        };
        (tab.url, tab.title, tab.icon, tab._page) = (url, String::new(), icon, heard);
        (tab.readable, tab.article, tab.probe, tab.reading_asked, tab.probed) = (false, None, None, None, (0, None));
        cx.notify();
    }

    /// The tab on screen goes to `url`.
    pub fn go(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        self.end_find(cx);
        self.go_in(self.active, url, 0, window, cx);
        self.leave_address(window, cx);
        self.save(window, cx);
    }

    pub fn open_tab(&mut self, url: &str, sandbox: u32, background: bool, window: &mut Window, cx: &mut Context<Self>) -> usize {
        // Beside the one it comes from, after the ones it opened before.
        let saved = Saved { url: String::new(), title: String::new(), pinned: false };
        let mut at = self.active + 1;
        while background && self.tabs.get(at).is_some_and(|tab| tab.page().is_some_and(|page| !page.read(cx).was_seen())) {
            at += 1;
        }
        let at = at.max(self.tabs.iter().filter(|tab| tab.pinned).count());
        let at = self.add(&saved, at, window, cx);
        self.go_in(at, url, sandbox, window, cx);
        if !background {
            self.show(at, window, cx);
        }
        self.save(window, cx);
        at
    }

    /// Shows one of the browser's pages: the tab that has it, the one on screen if it is new, or
    /// another.
    pub fn open_own(&mut self, own: Own, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        let here = self.tabs.iter().position(|tab| matches!(tab.place, Place::Own(o) if o == own));
        match here {
            Some(at) => self.show(at, window, cx),
            None if !matches!(self.tab().place, Place::Web(_)) => self.go(&own.url(), window, cx),
            None => {
                self.open_tab(&own.url(), 0, false, window, cx);
            }
        }
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.add(&Saved { url: String::new(), title: String::new(), pinned: false }, self.tabs.len(), window, cx);
        self.show(at, window, cx);
        self.focus_address(window, cx);
        self.save(window, cx);
    }

    pub fn show(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.end_find(cx);
        self.leave_fullscreen(window, cx);
        self.panel = None;
        self.active = at.min(self.tabs.len() - 1);
        for (n, tab) in self.tabs.iter().enumerate() {
            if let Some(page) = tab.page() {
                let shown = n == self.active;
                page.update(cx, |page, cx| page.set_shown(shown, cx));
            }
        }
        store(cx).update(cx, |store, _| {
            let bookmarks: Vec<String> = store.bookmarks.iter().map(|b| b.url.clone()).collect();
            store.load_icons(bookmarks);
        });
        self.leave_address(window, cx);
        self.set_title(window);
        self.save(window, cx);
        cx.notify();
    }

    /// What the settings show of the system and of other programs.
    fn look_around(cx: &mut Context<Self>) {
        crate::default::check(cx);
        store(cx).update(cx, |store, cx| store.find_others(cx));
    }

    pub fn import(&mut self, from: Source, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        let tell = move |words, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                shell.popped = Instant::now();
                shell.notify(words, cx);
            });
        };
        store(cx).update(cx, |store, cx| store.import(from, tell, cx));
    }

    pub fn make_default(&mut self, cx: &mut Context<Self>) {
        let made = cx.background_executor().spawn(async { crate::default::make() });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Made::Done => {}
                    Made::Choose(place) => cx.open_url(place),
                    Made::Failed(why) => this.notify(why, cx),
                }
                crate::default::check(cx);
            });
        })
        .detach();
    }

    /// The page of the newer version there is.
    pub fn open_newer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let newer = store(cx).update(cx, |store, cx| {
            let newer = store.looked.newer()?.to_owned();
            store.looked.seen.clone_from(&newer);
            store.save_looked();
            cx.notify();
            Some(newer)
        });
        if let Some(newer) = newer {
            self.open_tab(&crate::update::page(&newer), 0, false, window, cx);
        }
    }

    pub fn notify(&mut self, text: String, cx: &mut Context<Self>) {
        self.tell(text, None, cx);
    }

    /// A line over the page, with a button that does what `offer` says.
    pub fn offer(&mut self, text: String, label: &'static str, act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static, cx: &mut Context<Self>) {
        self.tell(text, Some((label, Rc::new(act))), cx);
    }

    fn tell(&mut self, text: String, offer: Option<(&'static str, Offer)>, cx: &mut Context<Self>) {
        let _over = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        });
        self.notice = Some(Notice { text, offer, _over });
        cx.notify();
    }

    /// What the line over the page says, and what it offers.
    pub fn told(&self) -> Option<(String, Option<(&'static str, Offer)>)> {
        self.notice.as_ref().map(|notice| (notice.text.clone(), notice.offer.clone()))
    }

    pub fn told_enough(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    /// The page gives the screen back; true if it had it.
    fn leave_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let had = std::mem::take(&mut self.page_fullscreen);
        if had {
            self.notice = None;
            for tab in &self.tabs {
                if let Some(page) = tab.page() {
                    page.update(cx, |page, cx| page.leave_fullscreen(cx));
                }
            }
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            cx.notify();
        }
        had
    }

    pub fn show_page(&mut self, page: &WeakEntity<PageView>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.tabs.iter().position(|tab| tab.page().is_some_and(|there| page.entity_id() == there.entity_id())) {
            self.show(at, window, cx);
        }
    }

    pub fn show_id(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.index(id) {
            self.show(at, window, cx);
        }
    }

    pub fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.index(id) else { return };
        let tab = self.tabs.remove(at);
        if !tab.url.is_empty() {
            self.closed.push((at, tab.saved()));
        }
        if self.tabs.is_empty() {
            // The last one closes the window, as everywhere.
            self.tabs.push(tab);
            window.remove_window();
            return;
        }
        // The one that took its place, or the last.
        let next = if at < self.active { self.active - 1 } else { self.active.min(self.tabs.len() - 1) };
        self.show(next, window, cx);
    }

    pub fn close_where(&mut self, gone: impl Fn(usize, &Tab) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.tabs.iter().enumerate().filter(|(n, tab)| !tab.pinned && gone(*n, tab)).map(|(_, tab)| tab.id).collect();
        let before = self.closed.len();
        for id in ids {
            self.close(id, window, cx);
        }
        let closed = self.closed.len() - before;
        if closed > 1 {
            let undo = move |this: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                let on_screen = this.tab().id;
                for _ in 0..closed {
                    this.reopen(window, cx);
                }
                this.show_id(on_screen, window, cx);
            };
            self.offer(format!("{closed} tabs closed"), "Undo", undo, cx);
        }
    }

    /// The tab goes on in a window of its own.
    pub fn move_to_window(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.index(id).filter(|_| self.tabs.len() > 1) else { return };
        let session = Session { tabs: vec![self.tabs[at].saved()], ..Session::default() };
        self.close(id, window, cx);
        // It is not a tab one closed.
        self.closed.pop();
        crate::open_window(self.private, session, cx);
    }

    /// Bookmarks every page open in this window, in a folder named after the day.
    pub fn bookmark_all(&mut self, cx: &mut Context<Self>) {
        let pages: Vec<(String, String)> = self.tabs.iter().filter(|tab| tab.page().is_some()).map(|tab| (tab.url.clone(), tab.title.clone())).collect();
        let folder = chrono::Local::now().format("Tabs of %B %-d").to_string();
        let added = store(cx).update(cx, |store, cx| {
            let new: Vec<_> = pages.into_iter().filter(|(url, _)| !store.is_bookmarked(url)).collect();
            for (url, title) in &new {
                store.add_bookmark(url, title, &folder);
            }
            cx.notify();
            new.into_iter().map(|(url, _)| url).collect::<Vec<_>>()
        });
        if added.is_empty() {
            return self.notify("These pages are bookmarked already".into(), cx);
        }
        let words = format!("{} added to “{folder}”", if added.len() == 1 { "1 page".to_owned() } else { format!("{} pages", added.len()) });
        self.offer(words, "Undo", move |_, _, cx| store(cx).update(cx, |store, cx| {
            store.remove_bookmarks(|b| added.contains(&b.url));
            cx.notify();
        }), cx);
    }

    /// The windows as they were left the last time, when they did not open by themselves.
    pub fn open_last(&mut self, cx: &mut Context<Self>) {
        let last = store(cx).update(cx, |store, _| std::mem::take(&mut store.last));
        for session in last {
            crate::open_window(false, session, cx);
        }
    }

    /// Another window, on `url` alone.
    pub fn open_apart(&self, url: &str, private: bool, cx: &mut App) {
        let tabs = vec![Saved { url: url.to_owned(), title: String::new(), pinned: false }];
        crate::open_window(private, Session { tabs, ..Session::default() }, cx);
    }

    /// The pointer came on the compact sidebar, or left it: it opens and shuts, but not for one
    /// that only passes over it.
    pub fn peek(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.peeking {
            self.peek = None;
        } else if self.peek.as_ref().is_none_or(|(to, _)| *to != on) {
            let wait = Duration::from_millis(if on { 350 } else { 200 });
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    (this.peeking, this.peek) = (on, None);
                    cx.notify();
                });
            });
            self.peek = Some((on, task));
        }
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    pub fn closed(&self) -> impl Iterator<Item = &Saved> {
        self.closed.iter().rev().map(|(_, saved)| saved)
    }

    pub fn keep_closed(&mut self, known: &HashSet<String>) {
        self.closed.retain(|(_, saved)| known.contains(&saved.url));
    }

    pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((at, saved)) = self.closed.pop() {
            let at = self.add(&saved, at, window, cx);
            self.show(at, window, cx);
        }
    }

    pub fn duplicate(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.index(id) {
            let saved = self.tabs[at].saved();
            let at = self.add(&saved, at + 1, window, cx);
            self.show(at, window, cx);
        }
    }

    pub fn pin(&mut self, id: u64, window: &Window, cx: &mut Context<Self>) {
        let Some(at) = self.index(id) else { return };
        let on_screen = self.tab().id;
        let mut tab = self.tabs.remove(at);
        tab.pinned = !tab.pinned;
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        self.tabs.insert(pinned, tab);
        self.active = self.index(on_screen).unwrap_or(0);
        self.save(window, cx);
        cx.notify();
    }

    /// Puts a tab at the place of another, among the pinned ones or among the rest.
    pub fn move_tab(&mut self, id: u64, to: usize, window: &Window, cx: &mut Context<Self>) {
        let (Some(from), on_screen) = (self.index(id), self.tab().id) else { return };
        if from == to || self.tabs.get(to).is_none_or(|tab| tab.pinned != self.tabs[from].pinned) {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.index(on_screen).unwrap_or(0);
        self.save(window, cx);
        cx.notify();
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        self.show((self.active as isize + by).rem_euclid(n) as usize, window, cx);
    }

    fn save(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(number) = self.window else { return };
        let kept: Vec<(usize, &Tab)> = self.tabs.iter().enumerate().filter(|(_, tab)| !tab.url.is_empty()).collect();
        let active = kept.iter().position(|(n, _)| *n == self.active).unwrap_or(kept.len().saturating_sub(1));
        // The shadow is not the window's; on X11 a window opens at the size that has it in.
        let bounds = if cx.compositor_name() == "X11" { window.window_bounds() } else { window.inner_window_bounds() };
        let size = bounds.get_bounds().size;
        let session = Session {
            tabs: kept.iter().map(|(_, tab)| tab.saved()).collect(),
            active,
            size: Some((size.width.into(), size.height.into())),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
        };
        store(cx).update(cx, |store, cx| {
            store.windows.put(number, session);
            store.save_windows_soon(cx);
        });
    }

    fn set_title(&self, window: &mut Window) {
        window.set_window_title(&format!("{} - {}", self.tab().shown_title(), brand::NAME));
    }

    // ---- what the page says ----

    fn on_page(&mut self, page: &Entity<PageView>, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.tabs.iter().position(|tab| tab.page() == Some(page)) else { return };
        match event.clone() {
            PageEvent::Changed => self.page_changed(at, window, cx),
            PageEvent::Navigated(url) => self.volume_on_navigation(at, &url, cx),
            // The person's files are for their own pages, and the browser's for the person.
            PageEvent::OpenTab { url, .. } if Own::of(&url).is_some() || (url.starts_with("file:") && !page.read(cx).url().starts_with("file:")) => {}
            PageEvent::OpenTab { url, sandbox, window: opened, background } => {
                let at = self.open_tab(&url, sandbox, background, window, cx);
                if let Some(page) = self.tabs[at].page() {
                    page.update(cx, |page, cx| page.take_window(opened, cx));
                }
                self.tabs[at].opened = true;
            }
            PageEvent::Closed => self.close(self.tabs[at].id, window, cx),
            PageEvent::OpenWindow { url, .. } if Own::of(&url).is_some() || (url.starts_with("file:") && !page.read(cx).url().starts_with("file:")) => {}
            PageEvent::OpenWindow { url, private } => self.open_apart(&url, private || self.private, cx),
            PageEvent::Search(words) => {
                let url = store(cx).read(cx).settings.engine().search(&words);
                self.open_tab(&url, 0, false, window, cx);
            }
            PageEvent::Answered { id, answer } => self.reading_answered(at, id, answer, window, cx),
            PageEvent::Found { current, total } => {
                if let Some(find) = &mut self.find {
                    (find.current, find.total) = (current, total);
                }
            }
            PageEvent::Fullscreen(on) if at != self.active => {
                if on {
                    page.update(cx, |page, cx| page.leave_fullscreen(cx));
                }
            }
            PageEvent::Fullscreen(on) => {
                self.page_fullscreen = on;
                self.notice = None;
                if on {
                    // Who has the screen could draw a browser on it.
                    let site = varco_view::name_end(&address::host(page.read(cx).url()), 60);
                    self.notify(format!("{} is full screen. Press Esc to leave.", if site.is_empty() { "This page" } else { &site }), cx);
                }
                if window.is_fullscreen() != on {
                    window.toggle_fullscreen();
                }
            }
            PageEvent::Permission { id, kind, .. } if !OFFERED.contains(&kind) => page.update(cx, |page, cx| page.permit(id, false, cx)),
            PageEvent::Permission { id, origin, kind } => match store(cx).read(cx).permission(&origin, kind) {
                Some(allow) => page.update(cx, |page, cx| page.permit(id, allow, cx)),
                None => self.ask(at, Permission { id, origin, kind }, window, cx),
            },
            PageEvent::NotifyAsk { id, origin } => {
                let kind = PermissionKind::Notifications;
                if self.private || store(cx).read(cx).permission(&origin, kind).is_some() {
                    page.update(cx, |page, cx| page.notify_asked(id, cx));
                } else {
                    self.ask(at, Permission { id, origin, kind }, window, cx);
                }
            }
            PageEvent::NotifyAskGone(id) => self.tabs[at].asks.retain(|ask| ask.kind != PermissionKind::Notifications || ask.id != id),
            PageEvent::Notify(note) => notes::show(note, page, cx.weak_entity(), window.window_handle(), cx),
            PageEvent::NotifyClose(id) => notes::close(id, page, cx),
            PageEvent::Download { id, url, name, mime, .. } => {
                let name = whole_name(name, &mime);
                let acts = page.read(cx).acts();
                let tab = &mut self.tabs[at];
                // The second that nobody clicked for: a page could fill the folder.
                let unasked = tab.downloaded.replace(acts) == Some(acts);
                if unasked && (self.asking_where || tab.refused == Some(acts)) {
                    page.update(cx, |page, cx| page.download_to(id, None, cx));
                    return;
                }
                let from = unasked.then_some((tab.id, acts));
                self.download(page.read(cx).tab(), id, url, name, from, cx);
                // A tab opened for the file alone has nothing to show.
                let several = self.tabs.len() > 1;
                let tab = &mut self.tabs[at];
                if tab.opened && several && page.read(cx).title().is_none() && !page.read(cx).can_go_back() {
                    // Not one to reopen.
                    tab.url.clear();
                    let id = tab.id;
                    self.close(id, window, cx);
                    self.panel = Some(Panel::Downloads);
                }
            }
            // Who has the screen is said until its time is over.
            PageEvent::NoPlayer if at == self.active && !(self.page_fullscreen && self.notice.is_some()) => self.notify("Videos and sounds need FFmpeg, which is not on this computer.".into(), cx),
            PageEvent::NoPlayer => {}
            // A file the engine can't show: kept, as any browser does.
            PageEvent::File { url, .. } => page.update(cx, |page, cx| {
                let tab = page.tab();
                page.send(Command::Download { tab, url }, cx);
            }),
        }
        cx.notify();
    }

    fn page_changed(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.tabs[at].page().cloned() else { return };
        let (url, title, icon, loading, zoom, failed) = {
            let page = page.read(cx);
            (page.url().to_owned(), page.title().map(str::to_owned), page.icon(), page.is_loading(), page.zoom(), page.failure().is_some())
        };
        let tab = &mut self.tabs[at];
        let moved = tab.url != url;
        let site = address::host(&tab.url) != address::host(&url);
        if moved {
            tab.url = url.clone();
            tab.asks.clear();
        }
        if moved || loading {
            (tab.readable, tab.article, tab.probe, tab.reading_asked, tab.probed) = (false, None, None, None, (0, None));
        }
        if site {
            tab.icon = store(cx).read(cx).icon(&url);
        }
        if let Some(title) = title {
            tab.title = title;
            tab.titled = true;
        } else if std::mem::take(&mut tab.titled) || moved {
            tab.title.clear();
        }
        if let Some(icon) = icon {
            tab.icon = Some(icon.clone());
            if !self.private {
                store(cx).update(cx, |store, _| store.keep_icon(&url, icon));
            }
        }
        let wanted = store(cx).read(cx).zoom(&url);
        if wanted != zoom {
            page.update(cx, |page, cx| page.set_zoom(wanted, cx));
        }
        let web = url.starts_with("http://") || url.starts_with("https://");
        let tab = &mut self.tabs[at];
        // Asked once the page is there, and twice more as it changes: some write themselves later.
        let due = tab.probed.0 < 3 && tab.probed.1.is_none_or(|last| last.elapsed() > ONCE_IN * 2);
        if web && !loading && !failed && !tab.readable && tab.probe.is_none() && due {
            tab.probed = (tab.probed.0 + 1, Some(Instant::now()));
            tab.probe = Some(page.update(cx, |page, cx| page.evaluate(script(true), cx)));
        }
        let tab = &mut self.tabs[at];
        if loading {
            tab.records = 0;
        } else if web && !failed && url.len() <= ADDRESS_MOST {
            tab.trail.retain(|(there, _)| *there != url);
            tab.trail.push((url.clone(), tab.title.clone()));
            let over = tab.trail.len().saturating_sub(TRAIL_MOST);
            tab.trail.drain(..over);
        }
        // A page can change its address without end: one in a while is kept, and not for ever.
        let keeps = web && !loading && !failed && url.len() <= ADDRESS_MOST && tab.records < RECORDS_MOST;
        if !self.private && keeps && tab.recorded != url {
            if tab.recorded_at.is_none_or(|last| last.elapsed() >= ONCE_IN) {
                tab.recorded = url.clone();
                tab.recorded_at = Some(Instant::now());
                tab.records += 1;
                let title = tab.title.clone();
                store(cx).update(cx, |store, _| store.visited(&url, &title));
            } else if !std::mem::replace(&mut tab.record_due, true) {
                let id = tab.id;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(ONCE_IN).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(at) = this.index(id) {
                            this.tabs[at].record_due = false;
                            this.page_changed(at, window, cx);
                        }
                    });
                })
                .detach();
            }
        }
        if at == self.active {
            // A question hangs from the bar: the bar comes back for it.
            if page.read(cx).is_asking() {
                self.leave_fullscreen(window, cx);
            }
            self.set_title(window);
            if !self.addressing {
                self.write_address(window, cx);
            }
        }
        if moved {
            self.save(window, cx);
        }
        cx.notify();
    }

    /// `unasked`: the tab whose page began it by itself again, and what the person had done there.
    fn download(&mut self, tab: TabId, id: AskId, url: String, name: String, unasked: Option<(u64, u64)>, cx: &mut Context<Self>) {
        let the_store = store(cx);
        let (dir, ask) = {
            let store = the_store.read(cx);
            (store.downloads_dir(), store.settings.ask_where)
        };
        let _ = std::fs::create_dir_all(&dir);
        let path = {
            let store = the_store.read(cx);
            free_name(&dir, &name, |path| path.exists() || store.downloads.iter().any(|d| d.state == DownloadState::Running && d.path == path))
        };
        let private = self.private;
        let begin = move |shell: &mut Shell, path: PathBuf, cx: &mut Context<Shell>| {
            let download = Download { fresh: false, old: false, private, at: now(), id, tab, url, path: path.clone(), received: 0, total: None, state: DownloadState::Running, since: Instant::now(), changed: Instant::now() };
            store(cx).update(cx, |store, cx| {
                store.downloads.insert(0, download);
                cx.notify();
            });
            let _ = varco_view::send(Command::DownloadTo { tab, id, path: Some(path) }, cx);
            shell.panel = Some(Panel::Downloads);
            shell.popped = Instant::now();
            cx.notify();
        };
        if !ask && unasked.is_none() {
            return begin(self, path, cx);
        }
        let suggested = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self.asking_where |= unasked.is_some();
        let asked = cx.prompt_for_new_path(&dir, suggested.as_deref());
        cx.spawn(async move |this, cx| {
            let path = asked.await.ok().and_then(Result::ok).flatten();
            let _ = this.update(cx, |this, cx| {
                if let Some((from, acts)) = unasked {
                    this.asking_where = false;
                    if let Some(at) = this.index(from).filter(|_| path.is_none()) {
                        this.tabs[at].refused = Some(acts);
                    }
                }
                match path {
                    Some(path) => begin(this, path, cx),
                    None => {
                        let _ = varco_view::send(Command::DownloadTo { tab, id, path: None }, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn ask(&mut self, at: usize, ask: Permission, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs[at].asks.push_back(ask);
        self.popped = Instant::now();
        if at == self.active {
            self.leave_fullscreen(window, cx);
        }
    }

    /// The person's answer to the site's question, kept for the site unless `keep` is off.
    pub fn answer_permission(&mut self, allow: bool, keep: bool, cx: &mut Context<Self>) {
        if allow && self.popped.elapsed() < ONCE_IN {
            return;
        }
        self.popped = Instant::now();
        let at = self.active;
        let Some(ask) = self.tabs[at].asks.pop_front() else { return };
        if keep && !self.private {
            store(cx).update(cx, |store, _| store.permit(&ask.origin, &format!("{:?}", ask.kind), Some(allow)));
        }
        if let Some(page) = self.page() {
            page.update(cx, |page, cx| match ask.kind {
                // The engine has the answer already, from the store.
                PermissionKind::Notifications => page.notify_asked(ask.id, cx),
                _ => page.permit(ask.id, allow, cx),
            });
        }
        cx.notify();
    }

    // ---- the address field ----

    /// What the field has when nobody types in it: the whole address.
    fn write_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.tab().url.clone();
        self.address.update(cx, |address, cx| address.set_value(url, window, cx));
    }

    pub fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        self.write_address(window, cx);
        self.addressing = true;
        // A new tab has them on its page.
        self.suggestions = if matches!(self.tab().place, Place::Start) { Vec::new() } else { usual(store(cx).read(cx).known.values(), &self.other_tabs(), &self.tab().url) };
        self.chosen = NONE;
        self.load_suggested(cx);
        self.typed = String::new();
        self.address.update(cx, |address, cx| {
            address.focus(window, cx);
            address.select_all(window, cx);
        });
        cx.notify();
    }

    /// Back to the page, with its address in the field.
    pub fn leave_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.addressing = false;
        self.suggestions.clear();
        self.write_address(window, cx);
        self.give_keys(window, cx);
        cx.notify();
    }

    /// The keys go where they are of use: to the page, or to the field of a new tab.
    fn give_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page() {
            Some(page) if page.read(cx).failure().is_none() && self.tab().article.is_none() => page.update(cx, |page, cx| page.take_focus(window, cx)),
            None if matches!(self.tab().place, Place::Start) => self.focus_address(window, cx),
            _ => self.focus.focus(window, cx),
        }
    }

    fn other_tabs(&self) -> Vec<(u64, String, String)> {
        let on_screen = self.tab().id;
        self.tabs.iter().filter(|tab| tab.id != on_screen && !tab.url.is_empty()).map(|tab| (tab.id, tab.shown_title(), tab.url.clone())).collect()
    }

    fn load_suggested(&self, cx: &mut Context<Self>) {
        let sites: Vec<String> = self.suggestions.iter().filter_map(|s| match s {
            Suggestion::Page(page) => Some(page.url.clone()),
            Suggestion::Tab { url, .. } | Suggestion::Go(url) => Some(url.clone()),
            Suggestion::Search { engine, .. } => Some(engine.url.clone()),
            _ => None,
        }).collect();
        store(cx).update(cx, |store, _| store.load_icons(sites));
    }

    fn on_address(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => self.typing(window, cx),
            InputEvent::PressEnter { secondary, .. } => self.accept(self.chosen, *secondary, window, cx),
            // Not when it is the window that lost the keys: what one typed waits there.
            InputEvent::Blur if self.addressing && !self.address.focus_handle(cx).is_focused(window) => {
                self.addressing = false;
                self.suggestions.clear();
                self.write_address(window, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.address.read(cx).value().to_string();
        let longer = typed.len() > self.typed.len() && typed.starts_with(&self.typed);
        self.typed = typed.clone();
        self.addressing = true;
        self.chosen = 0;
        let the_store = store(cx);
        // The rest of the site's name, selected: the next letter takes its place.
        let at_end = self.address.read(cx).cursor() == typed.len();
        let rest = (longer && at_end).then(|| complete(&typed, the_store.read(cx).known.values())).flatten();
        if let Some((rest, _)) = &rest {
            let whole = format!("{typed}{rest}");
            self.address.update(cx, |address, cx| {
                address.set_value(whole.clone(), window, cx);
                address.set_selected_range(typed.len()..whole.len(), cx);
            });
        }
        let engines = {
            let settings = &the_store.read(cx).settings;
            let first = settings.engine();
            let others = address::engines(&settings.engines).into_iter().filter(|engine| engine.name != first.name);
            std::iter::once(first.clone()).chain(others).collect::<Vec<_>>()
        };
        self.suggestions = suggest(&typed, the_store.read(cx).known.values(), &self.other_tabs(), &engines);
        if let Some((_, url)) = rest {
            // Enter goes to the site the field now names.
            self.suggestions.retain(|s| !matches!(s, Suggestion::Page(page) if page.url == url));
            self.suggestions.insert(0, Suggestion::Go(url));
        }
        self.load_suggested(cx);
        cx.notify();
    }

    /// The arrows go through what the field offers, and write it in the field.
    pub fn choose(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.suggestions.len() as isize;
        if n == 0 {
            return;
        }
        self.chosen = match self.chosen {
            NONE => if by > 0 { 0 } else { self.suggestions.len() - 1 },
            at => (at as isize + by).rem_euclid(n) as usize,
        };
        let text = match &self.suggestions[self.chosen] {
            _ if self.chosen == 0 && !self.typed.is_empty() => self.typed.clone(),
            Suggestion::Go(url) | Suggestion::Tab { url, .. } => url.clone(),
            Suggestion::Page(page) => page.url.clone(),
            Suggestion::Search { words, .. } => words.clone(),
            Suggestion::Act(_) | Suggestion::Answer(_) | Suggestion::Scope { .. } => self.typed.clone(),
        };
        self.address.update(cx, |address, cx| address.set_value(text, window, cx));
        cx.notify();
    }

    /// Goes where the suggestion says; `aside`, in a tab of its own.
    pub fn accept(&mut self, chosen: usize, aside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let engine = store(cx).read(cx).settings.engine();
        let url = match self.suggestions.get(chosen) {
            Some(Suggestion::Tab { id, .. }) => {
                let (id, empty) = (*id, matches!(self.tab().place, Place::Start).then(|| self.tab().id));
                self.show_id(id, window, cx);
                if let Some(empty) = empty {
                    self.close(empty, window, cx);
                }
                return;
            }
            Some(Suggestion::Go(url)) => url.clone(),
            Some(Suggestion::Page(page)) => page.url.clone(),
            Some(Suggestion::Search { engine, words }) => engine.search(words),
            Some(Suggestion::Act(act)) => {
                let act = *act;
                self.leave_address(window, cx);
                return self.act(act, window, cx);
            }
            Some(Suggestion::Answer(value)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                let words = format!("{value} copied");
                self.leave_address(window, cx);
                return self.notify(words, cx);
            }
            Some(Suggestion::Scope { keyword, .. }) => {
                let typed = format!("@{keyword} ");
                self.address.update(cx, |address, cx| {
                    address.set_value(typed.clone(), window, cx);
                    address.focus(window, cx);
                    address.set_selected_range(typed.len()..typed.len(), cx);
                });
                return self.typing(window, cx);
            }
            None => {
                let text = self.address.read(cx).value().to_string();
                if text.trim().is_empty() {
                    return self.leave_address(window, cx);
                }
                if Own::of(&text).is_some() { text } else { address::resolve(&text, &engine) }
            }
        };
        if aside {
            self.open_tab(&url, 0, false, window, cx);
        } else {
            self.go(&url, window, cx);
        }
    }

    /// Takes the page off the history, and off what the field offers.
    pub fn forget_suggestion(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(Suggestion::Page(page)) = self.suggestions.get(n).cloned() {
            self.suggestions.remove(n);
            self.chosen = if self.typed.is_empty() { NONE } else { self.chosen.min(self.suggestions.len().saturating_sub(1)) };
            store(cx).update(cx, |store, cx| {
                store.forget(|visit| visit.url == page.url);
                cx.notify();
            });
            cx.notify();
        }
    }

    /// Goes to what was copied, or searches for it.
    pub fn paste_and_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        // An address cut over several lines is one.
        let copied = copied.lines().map(str::trim).collect::<Vec<_>>().join(if copied.contains("://") { "" } else { " " });
        if !copied.trim().is_empty() {
            let url = address::resolve(&copied, &store(cx).read(cx).settings.engine());
            self.go(&url, window, cx);
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let look = |this: &mut Self, look: Appearance, cx: &mut Context<Self>| {
            store(cx).update(cx, |store, cx| {
                store.settings.appearance = look;
                store.save_settings();
                cx.notify();
            });
            if this.private {
                this.notify("Private windows are always dark".into(), cx);
            }
        };
        match act {
            Act::PrivateWindow => crate::open_window(true, Session::default(), cx),
            Act::SearchTabs => self.search_tabs(window, cx),
            Act::ReopenTab if self.can_reopen() => self.reopen(window, cx),
            Act::ReopenTab => self.notify("No closed tab to reopen".into(), cx),
            Act::History => self.open_own(Own::History, window, cx),
            Act::Bookmarks => self.open_own(Own::Bookmarks, window, cx),
            Act::Downloads => self.open_own(Own::Downloads, window, cx),
            Act::Settings => self.open_own(Own::Settings, window, cx),
            Act::ClearData => self.toggle_panel(Panel::Clear, window, cx),
            Act::Dark => look(self, Appearance::Dark, cx),
            Act::Light => look(self, Appearance::Light, cx),
            Act::BookmarksBar => Self::toggle_bar(cx),
            Act::Shortcuts => self.toggle_panel(Panel::Keys, window, cx),
        }
    }

    pub fn toggle_bar(cx: &mut Context<Self>) {
        store(cx).update(cx, |store, cx| {
            store.settings.bookmarks_bar = !store.settings.bookmarks_bar;
            store.save_settings();
            cx.notify();
        });
    }

    // ---- find in the page ----

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page().is_none() {
            return;
        }
        // The search is in the page.
        let at = self.active;
        self.tabs[at].article = None;
        self.panel = None;
        if self.find.is_none() {
            self.find = Some(Finding { current: 0, total: 0, match_case: false });
        }
        self.find_text.update(cx, |text, cx| {
            text.focus(window, cx);
            text.select_all(window, cx);
        });
        self.find_next(true, false, cx);
        cx.notify();
    }

    pub fn find_next(&mut self, forward: bool, again: bool, cx: &mut Context<Self>) {
        let (Some(find), Some(page)) = (&mut self.find, self.tabs[self.active].page().cloned()) else { return };
        let text = self.find_text.read(cx).value().to_string();
        if text.is_empty() {
            (find.current, find.total) = (0, 0);
            page.update(cx, |page, cx| page.find_end(cx));
        } else {
            let case = find.match_case;
            page.update(cx, |page, cx| page.find(&text, forward, again, case, cx));
        }
        cx.notify();
    }

    fn end_find(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_some()
            && let Some(page) = self.page()
        {
            page.update(cx, |page, cx| page.find_end(cx));
        }
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_find(cx);
        self.leave_address(window, cx);
    }

    // ---- the rest ----

    pub fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Some(panel) {
            self.close_panel(window, cx);
        } else {
            self.open_panel(panel, window, cx);
        }
    }

    /// Opens it with the keys in it: the arrows and Tab go through it, Escape closes it.
    pub fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Some(panel);
        self.panel_focus.focus(window, cx);
        cx.notify();
    }

    pub fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.take() == Some(Panel::Downloads) {
            store(cx).update(cx, |store, _| store.downloads_seen());
        }
        self.wrong = None;
        self.give_keys(window, cx);
        cx.notify();
    }

    /// The next thing in the panel, and from the last one the first again.
    pub fn step_panel(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let inside = |window: &Window, cx: &App| self.panel_focus.contains_focused(window, cx) && !self.panel_focus.is_focused(window);
        if forward {
            window.focus_next(cx);
            if !inside(window, cx) {
                self.panel_focus.focus(window, cx);
                window.focus_next(cx);
            }
        } else {
            window.focus_prev(cx);
            if !inside(window, cx) {
                self.panel_focus.focus(window, cx);
                let mut last = self.panel_focus.clone();
                for _ in 0..500 {
                    window.focus_next(cx);
                    if !inside(window, cx) {
                        break;
                    }
                    last = window.focused(cx).unwrap_or(last);
                }
                last.focus(window, cx);
            }
        }
        cx.notify();
    }

    pub fn zoom_by(&mut self, by: i32, cx: &mut Context<Self>) {
        const STEPS: [f32; 15] = [0.3, 0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.2, 1.33, 1.5, 1.7, 2.0, 2.4, 3.0, 4.0];
        let Some(page) = self.page() else { return };
        let now = page.read(cx).zoom();
        let at = STEPS.iter().position(|step| *step >= now - 0.01).unwrap_or(5) as i32;
        let zoom = if by == 0 { store(cx).read(cx).settings.zoom } else { STEPS[(at + by).clamp(0, STEPS.len() as i32 - 1) as usize] };
        page.update(cx, |page, cx| page.set_zoom(zoom, cx));
        if !self.private {
            let url = self.tab().url.clone();
            store(cx).update(cx, |store, _| store.set_zoom(&url, zoom));
        }
        cx.notify();
    }

    /// Every page takes the zoom its site has now.
    pub fn apply_zoom(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let Some(page) = tab.page() {
                let wanted = store(cx).read(cx).zoom(&tab.url);
                page.update(cx, |page, cx| if page.zoom() != wanted { page.set_zoom(wanted, cx) });
            }
        }
        cx.notify();
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page() {
            page.update(cx, |page, cx| if page.is_loading() { page.stop(cx) } else { page.reload(cx) });
        }
    }

    /// Keeps the page on screen as a file.
    pub fn save_page(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page().filter(|page| page.read(cx).failure().is_none()) {
            page.update(cx, |page, cx| page.save(cx));
        }
    }

    pub fn copy_address(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(url.to_owned()));
        self.notify("Address copied".into(), cx);
    }

    pub fn back(&mut self, by: i32, cx: &mut Context<Self>) {
        if let Some(page) = self.page() {
            page.update(cx, |page, cx| if by < 0 { page.back(cx) } else { page.forward(cx) });
        }
    }

    /// Escape: closes what is open, else it is the page's; a page that loads stops.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_fullscreen(window, cx) {
        } else if self.panel.is_some() {
            self.close_panel(window, cx);
        } else if self.addressing && !(matches!(self.tab().place, Place::Start) && self.typed.is_empty()) {
            self.leave_address(window, cx);
        } else if let Some(page) = self.page().filter(|page| page.read(cx).is_asking()) {
            page.update(cx, |page, cx| page.dismiss_ask(window, cx));
        } else if self.tab().article.is_some() {
            self.leave_reading(window, cx);
        } else if self.find.is_some() {
            self.close_find(window, cx);
        } else if self.page().is_some_and(|page| page.read(cx).is_loading()) {
            self.reload(cx);
        } else {
            cx.propagate();
        }
    }

    fn settle_palette(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.palette = if self.private {
            theme::private()
        } else {
            match store(cx).read(cx).settings.appearance {
                Appearance::Dark => Palette::dark(),
                Appearance::Light => Palette::light(),
                Appearance::System => Palette::system(window.appearance()),
            }
        };
        theme::apply(&self.palette, cx);
    }
}

/// What is about to be deleted, once the person says so.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clear {
    /// Of the last so many seconds; `None` for all there is.
    pub since: Option<i64>,
    pub history: bool,
    pub downloads: bool,
    pub sites: bool,
    pub cache: bool,
}

impl Default for Clear {
    fn default() -> Self {
        Clear { since: Some(3600), history: true, downloads: false, sites: false, cache: false }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_palette(window, cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        // A page that is not drawn, as one that failed, can't have the keys: the window's own would
        // go nowhere. It has them back when it is there again.
        if let Some(page) = self.page() {
            let gone = page.read(cx).failure().is_some() || self.tab().article.is_some();
            if gone && page.focus_handle(cx).is_focused(window) {
                self.focus.focus(window, cx);
                self.took_keys = true;
            } else if !gone && std::mem::take(&mut self.took_keys) && self.focus.is_focused(window) {
                page.update(cx, |page, cx| page.take_focus(window, cx));
            }
        }
        // What had the keys is closed: they go back to the page.
        if self.panel.is_none() && self.panel_focus.contains_focused(window, cx) {
            self.give_keys(window, cx);
        }
        self.menu_open &= menu::is_open(window, cx);
        let p = self.palette;
        let bare = self.page_fullscreen;
        let (layout, bookmarks) = {
            let settings = &store(cx).read(cx).settings;
            (settings.tab_layout, settings.bookmarks_bar)
        };
        let width = crate::frame::place(window).size.width;
        let layout = layout.within(width);
        let sidebar = !bare && layout != TabLayout::Horizontal;
        let wide = store(cx).read(cx).settings.sidebar;
        let sidebar_width = if sidebar { layout.sidebar_width(width, wide) } else { px(0.0) };
        if bare {
            self.strip_at = None;
        } else {
            self.reveal_active_tab(layout, window, cx);
        }
        let corners = crate::frame::corners(window);
        let under = Corners {
            top_left: px(0.0),
            top_right: px(0.0),
            bottom_left: if sidebar { px(0.0) } else { corners.bottom_left },
            ..corners
        };
        if let Some(page) = self.page() {
            page.update(cx, |page, _| page.set_corners(under));
        }
        let asking = self.page().is_some_and(|page| page.read(cx).is_asking());
        let article = self.tab().article.clone();
        let body = match &self.tab().place {
            Place::Web(page) if article.is_some() && page.read(cx).failure().is_none() => article.map_or_else(|| div().into_any_element(), |article| self.render_article(article, cx)),
            Place::Start => self.render_start(window, cx),
            Place::Own(own) => self.render_own(*own, width - sidebar_width, window, cx),
            Place::Web(page) => match page.read(cx).failure().cloned() {
                Some(failure) => self.render_failure(&failure, cx),
                None => page.clone().into_any_element(),
            },
        };
        macro_rules! on {
            ($el:expr, $($action:ty => $do:expr),* $(,)?) => {
                $el$(.on_action(cx.listener(|this: &mut Shell, _: &$action, window: &mut Window, cx: &mut Context<Shell>| {
                    let act: fn(&mut Shell, &mut Window, &mut Context<Shell>) = $do;
                    act(this, window, cx)
                })))*
            };
        }
        let root = div().id("shell").key_context("Shell").track_focus(&self.focus).size_full().relative().flex();
        let root = on!(root,
            NewTab => |this, window, cx| this.new_tab(window, cx),
            NewWindow => |_, _, cx| crate::open_window(false, Session::default(), cx),
            NewPrivateWindow => |_, _, cx| crate::open_window(true, Session::default(), cx),
            CloseTab => |this, window, cx| this.close(this.tab().id, window, cx),
            CloseWindow => |_, window, _| window.remove_window(),
            ReopenTab => |this, window, cx| this.reopen(window, cx),
            NextTab => |this, window, cx| this.step(1, window, cx),
            PrevTab => |this, window, cx| this.step(-1, window, cx),
            MoveTabLeft => |this, window, cx| if this.active > 0 { this.move_tab(this.tab().id, this.active - 1, window, cx) },
            MoveTabRight => |this, window, cx| this.move_tab(this.tab().id, this.active + 1, window, cx),
            Tab1 => |this, window, cx| this.show(0, window, cx),
            Tab2 => |this, window, cx| this.show(1, window, cx),
            Tab3 => |this, window, cx| this.show(2, window, cx),
            Tab4 => |this, window, cx| this.show(3, window, cx),
            Tab5 => |this, window, cx| this.show(4, window, cx),
            Tab6 => |this, window, cx| this.show(5, window, cx),
            Tab7 => |this, window, cx| this.show(6, window, cx),
            Tab8 => |this, window, cx| this.show(7, window, cx),
            LastTab => |this, window, cx| this.show(usize::MAX, window, cx),
            FocusAddress => |this, window, cx| this.focus_address(window, cx),
            Back => |this, _, cx| this.back(-1, cx),
            Forward => |this, _, cx| this.back(1, cx),
            Reload => |this, _, cx| this.reload(cx),
            Find => |this, window, cx| this.open_find(window, cx),
            FindNext => |this, _, cx| this.find_next(true, true, cx),
            FindPrev => |this, _, cx| this.find_next(false, true, cx),
            ZoomIn => |this, _, cx| this.zoom_by(1, cx),
            ZoomOut => |this, _, cx| this.zoom_by(-1, cx),
            ZoomReset => |this, _, cx| this.zoom_by(0, cx),
            Bookmark => |this, window, cx| this.bookmark_page(window, cx),
            BookmarkAll => |this, _, cx| this.bookmark_all(cx),
            ToggleBookmarksBar => |_, _, cx| Self::toggle_bar(cx),
            ReadingView => |this, window, cx| this.toggle_reading(window, cx),
            SavePage => |this, _, cx| this.save_page(cx),
            PasteAndGo => |this, window, cx| this.paste_and_go(window, cx),
            SearchTabs => |this, window, cx| this.search_tabs(window, cx),
            ClearData => |this, window, cx| this.toggle_panel(Panel::Clear, window, cx),
            ShowShortcuts => |this, window, cx| this.toggle_panel(Panel::Keys, window, cx),
            MuteTab => |this, _, cx| this.mute(this.tab().id, cx),
            DuplicateTab => |this, window, cx| this.duplicate(this.tab().id, window, cx),
            NextControl => |this, window, cx| if this.panel.is_some() { this.step_panel(true, window, cx) } else { window.focus_next(cx) },
            PrevControl => |this, window, cx| if this.panel.is_some() { this.step_panel(false, window, cx) } else { window.focus_prev(cx) },
            ShowHistory => |this, window, cx| this.open_own(Own::History, window, cx),
            ShowBookmarks => |this, window, cx| this.open_own(Own::Bookmarks, window, cx),
            ShowDownloads => |this, window, cx| this.open_own(Own::Downloads, window, cx),
            ShowSettings => |this, window, cx| this.open_own(Own::Settings, window, cx),
            ShowMenu => |this, window, cx| if !this.leave_fullscreen(window, cx) {
                this.open_menu(window, cx);
            },
            Fullscreen => |this, window, cx| if !this.leave_fullscreen(window, cx) {
                window.toggle_fullscreen();
            },
            Dismiss => |this, window, cx| this.dismiss(window, cx),
        );
        crate::frame::round(root, corners)
            .bg(p.side)
            .text_color(p.text)
            .text_size(px(theme::size::TEXT))
            .line_height(px(18.0))
            .font_family(crate::assets::FONT)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.focus.is_focused(window) && this.reading_key(&event.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| match event.button {
                MouseButton::Navigate(NavigationDirection::Back) => this.back(-1, cx),
                MouseButton::Navigate(NavigationDirection::Forward) => this.back(1, cx),
                _ => {}
            }))
            // The pointer went out of the open sidebar faster than it could tell.
            .when(self.peeking, |el| el.on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                if event.position.x > crate::frame::place(window).left() + px(wide + 8.0) {
                    this.peek(false, cx);
                }
            })))
            .on_drop(cx.listener(|_, _: &crate::strip::Edge, _, cx| store(cx).read(cx).save_settings()))
            .when(sidebar, |el| el.child(self.render_tab_sidebar(layout, sidebar_width, wide, window, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(!bare && !sidebar, |el| el.child(self.render_tab_bar(window, cx)))
                    .when(!bare, |el| el.child(self.render_toolbar(layout, sidebar_width, window, cx)))
                    .when(!bare && bookmarks, |el| el.child(self.render_bookmarks_bar(cx)))
                    .child(
                        crate::frame::round(div(), under)
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .bg(p.page)
                            .child(body)
                            .children(self.render_find(window, cx))
                            .children(self.render_hovered(cx))
                            .children(self.render_notice(cx))
                            .when(asking, |el| el.child(crate::frame::round(varco_ui::controls::veil(), under))),
                    ),
            )
            .children(self.render_permission(cx))
            .children(self.render_sheet(window, cx))
            .children(self.render_panel(window, cx))
    }
}

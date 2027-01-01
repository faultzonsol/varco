//! The view: a page's picture, and everything the person does on it.

use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use varco_api::{
    keys, AskId, Command, EditAction, Event, Frame, LoadState, MouseAction, MouseButton as WebButton, NotifyNews,
    PermissionKind, SiteNote, TabId,
};

use crate::calendar::{self, Calendar};
use crate::color::ColorPanel;
use crate::dialog::Ask;
use crate::host::Host;
use crate::menu::{ContextMenu, SelectMenu};
use crate::page::{Page, Shared};

/// A wheel's line, in CSS pixels.
const LINE_PX: f32 = 48.0;
/// How long a picture that looks not drawn yet waits for a better one.
const BLANK_WAIT: Duration = Duration::from_secs(2);

/// What the page needs from the app around it.
#[derive(Debug, Clone, PartialEq)]
pub enum PageEvent {
    /// The address, the title, the icon, the load or the history changed: read them again.
    Changed,
    /// The engine committed a URL, including redirects and history traversal.
    Navigated(String),
    /// The page opens another: in a tab, behind this one if `background`.
    OpenTab { url: String, sandbox: u32, window: u64, background: bool },
    /// The page closed its window: the tab goes, as when the person closes it.
    Closed,
    /// The person wants this address in a window of its own, a private one if `private`.
    OpenWindow { url: String, private: bool },
    /// Search the web for this (the menu of a selection).
    Search(String),
    /// A file to keep: answer with [`PageView::download_to`].
    Download { id: AskId, url: String, name: String, mime: String, size: Option<u64> },
    /// Something the engine can't show and does not download.
    File { url: String, mime: String },
    /// The site asks to use something of the person's: answer with [`PageView::permit`].
    Permission { id: AskId, origin: String, kind: PermissionKind },
    /// The site asks to show notifications, after a click: answer with [`PageView::notify_asked`],
    /// once the engine has the choices with the new one (`Browser::set_notify_choices`).
    NotifyAsk { id: u64, origin: String },
    /// The page that asked is gone.
    NotifyAskGone(u64),
    /// A notification to show: say what becomes of it with [`PageView::notify_news`].
    Notify(SiteNote),
    /// The page took this notification back.
    NotifyClose(u64),
    /// The answer to [`PageView::ask`].
    Answered { id: u64, answer: Result<String, String> },
    /// How many places a search found, and which one is shown (from 1).
    Found { current: usize, total: usize },
    Fullscreen(bool),
    /// A video or a sound of the page can't play: the engine was given no FFmpeg, or it does not start.
    NoPlayer,
}

/// Why there is no page to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// It did not load.
    Load { url: String, reason: String },
    /// Its certificate is not good: [`PageView::trust`] goes on all the same, unless it is `fatal`.
    Certificate { url: String, host: String, reason: String, fatal: bool },
    /// Its process went down.
    Crashed(String),
    /// The engine did, and every page with it.
    Engine(String),
}

/// Where the window is on the screen and the page in it, in device pixels.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    window: (i32, i32, i32, i32),
    page: (i32, i32),
}

/// A web page. See the crate's own page for how to use it.
pub struct PageView {
    pub(crate) tab: TabId,
    pub(crate) window: AnyWindowHandle,
    pub(crate) focus: FocusHandle,
    /// The address asked for, and the one the page has.
    target: String,
    url: String,
    title: Option<String>,
    /// Whether the title came after the last load began, and the site it is of.
    titled: bool,
    titled_site: String,
    icon: Option<Arc<RenderImage>>,
    hover: Option<String>,
    secure: bool,
    audible: bool,
    muted: bool,
    zoom: f32,
    loading: bool,
    failure: Option<Failure>,
    /// The addresses that failed: gone back to, they are tried again.
    failed: HashSet<String>,
    /// The address of the page that is there: `url` may be of one still to come.
    arrived: String,
    /// Another site's page came, and its picture has not yet.
    awaited: Option<Instant>,
    /// When the last other site's page came.
    arrived_at: Option<Instant>,
    /// What is shown is of the site before: not drawn any more.
    covered: bool,
    /// How many times the person did something in the page.
    acts: u64,
    /// How many questions it was asked.
    asked: u64,
    /// Back or Forward was asked, and the page is not there yet.
    moving: bool,
    pub(crate) can_back: bool,
    pub(crate) can_forward: bool,
    opened: bool,
    pub(crate) shown: bool,
    /// The window is minimized, or otherwise nobody sees anything of it.
    window_hidden: bool,
    sandbox: u32,
    private: bool,
    pub(crate) opens_windows: bool,
    pub(crate) saves_pages: bool,
    dark: Option<bool>,
    // The picture.
    frame: Option<Page>,
    /// The ones the engine draws a page that moves into, by its count.
    pictures: Vec<Arc<Shared>>,
    /// A picture not drawn yet that waits, and since when.
    blank: Option<(Instant, Page)>,
    retired: Vec<Arc<RenderImage>>,
    unshown: bool,
    background: Rgba,
    bounds: Option<Bounds<Pixels>>,
    /// Width, height and scale, as told to the engine.
    device: Option<(u32, u32, f32)>,
    place: Option<Place>,
    told_place: Option<Place>,
    // Input.
    cursor: CursorStyle,
    dragging: Option<WebButton>,
    modifiers: Modifiers,
    /// The field the page's caret is in, in device pixels of the page.
    field: Option<(i32, i32, i32, i32)>,
    composing: Option<String>,
    dead: bool,
    // What the page has open.
    pub(crate) select: Option<SelectMenu>,
    pub(crate) calendar: Option<Calendar>,
    pub(crate) color: Option<ColorPanel>,
    pub(crate) color_text: Entity<InputState>,
    pub(crate) context: Option<ContextMenu>,
    pub(crate) asks: VecDeque<Ask>,
    pub(crate) answer: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    pub(crate) no_focus: FocusHandle,
    pub(crate) yes_focus: FocusHandle,
    pub(crate) sheets_outside: bool,
    corners: Corners<Pixels>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PageEvent> for PageView {}

impl Focusable for PageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What the app asks and tells.
impl PageView {
    /// A page on `url`, a whole address. It loads as soon as it is laid out.
    pub fn new(url: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let color_text = cx.new(|cx| InputState::new(window, cx));
        let answer = cx.new(|cx| InputState::new(window, cx).placeholder("Username"));
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("Password").masked(true));
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.subscribe(&color_text, |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value();
                    this.color_typed(&text, cx);
                }
            }),
            cx.subscribe_in(&answer, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.answer_ask(true, window, cx);
                }
            }),
            cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.answer_ask(true, window, cx);
                }
            }),
            cx.on_focus(&focus, window, |this, _, cx| this.send(Command::Focus { tab: this.tab, focused: true }, cx)),
            cx.observe_window_visibility(window, |this, seen, _, cx| this.set_window_hidden(!seen.is_visible(), cx)),
            cx.on_blur(&focus, window, |this, _, cx| this.send(Command::Focus { tab: this.tab, focused: false }, cx)),
            cx.on_release_in(window, |this, window, _| {
                for image in this.frame.iter().flat_map(|page| page.pieces()).map(|(_, image)| image.clone()).chain(this.retired.drain(..)) {
                    let _ = window.drop_image(image);
                }
            }),
            // Not with the images: that one never runs when the window has gone first.
            cx.on_release(|this, cx| Host::unregister(this.tab, cx)),
        ];
        let url = url.into();
        PageView {
            tab: Host::register(cx.weak_entity(), cx),
            window: window.window_handle(),
            focus,
            target: url.clone(),
            url,
            title: None,
            titled: false,
            titled_site: String::new(),
            icon: None,
            hover: None,
            secure: false,
            audible: false,
            muted: false,
            zoom: 1.0,
            loading: true,
            failure: None,
            failed: HashSet::new(),
            arrived: String::new(),
            awaited: None,
            arrived_at: None,
            covered: false,
            acts: 0,
            asked: 0,
            moving: false,
            can_back: false,
            can_forward: false,
            opened: false,
            shown: true,
            window_hidden: false,
            sandbox: 0,
            private: false,
            opens_windows: false,
            saves_pages: false,
            dark: None,
            frame: None,
            pictures: Vec::new(),
            blank: None,
            retired: Vec::new(),
            unshown: false,
            background: rgb(0xffffff),
            bounds: None,
            device: None,
            place: None,
            told_place: None,
            cursor: CursorStyle::Arrow,
            dragging: None,
            modifiers: Modifiers::default(),
            field: None,
            composing: None,
            dead: false,
            select: None,
            calendar: None,
            color: None,
            color_text,
            context: None,
            asks: VecDeque::new(),
            answer,
            password,
            no_focus: cx.focus_handle(),
            yes_focus: cx.focus_handle(),
            sheets_outside: false,
            corners: Corners::default(),
            _subscriptions: subscriptions,
        }
    }

    /// The page keeps the sandbox of the one that opened it ([`PageEvent::OpenTab`]).
    pub fn sandboxed(mut self, sandbox: u32) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// The page is the window that another one opened ([`PageEvent::OpenTab`]'s `window`), and the two know of
    /// each other. At once, before the page is drawn: the window does not wait for long.
    pub fn take_window(&self, window: u64, cx: &mut App) {
        if window != 0 {
            self.send(Command::Window { tab: self.tab, window }, cx);
        }
    }

    /// Its cookies and storage stay in memory, apart from those of the other pages.
    pub fn private(mut self, private: bool) -> Self {
        self.private = private;
        self
    }

    /// The app answers [`PageEvent::OpenWindow`]: a link's menu offers windows too.
    pub fn opens_windows(mut self) -> Self {
        self.opens_windows = true;
        self
    }

    /// The engine can keep a page as a file ([`PageView::save`]): the page's menu offers it.
    pub fn saves_pages(mut self, saves: bool) -> Self {
        self.saves_pages = saves;
        self
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref().filter(|t| !t.trim().is_empty())
    }

    /// The site's icon.
    pub fn icon(&self) -> Option<Arc<RenderImage>> {
        // Under the address of a page still to come, it would be taken for its icon.
        self.icon.clone().filter(|_| self.url == self.arrived)
    }

    /// The link under the pointer.
    pub fn hovered_link(&self) -> Option<&str> {
        self.hover.as_deref()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// It came over a connection nobody else can read.
    pub fn is_secure(&self) -> bool {
        self.secure && self.url == self.arrived
    }

    pub fn is_audible(&self) -> bool {
        self.audible
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn can_go_back(&self) -> bool {
        self.can_back
    }

    pub fn can_go_forward(&self) -> bool {
        self.can_forward
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Why there is no page. The app shows it in the view's place.
    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    pub fn navigate(&mut self, url: impl Into<String>, cx: &mut Context<Self>) {
        self.target = url.into();
        self.url = self.target.clone();
        self.loading = true;
        self.failure = None;
        self.moving = false;
        self.acts += 1;
        if self.opened {
            self.send(Command::Navigate { tab: self.tab, url: self.target.clone() }, cx);
        } else {
            self.open(cx);
        }
        self.changed(cx);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.moving = true;
        self.send(Command::Back { tab: self.tab }, cx);
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        self.moving = true;
        self.send(Command::Forward { tab: self.tab }, cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match self.failure.take() {
            Some(Failure::Load { url, .. } | Failure::Certificate { url, .. }) => self.navigate(url, cx),
            Some(Failure::Crashed(_)) => self.navigate(self.url.clone(), cx),
            Some(stopped @ Failure::Engine(_)) => self.failure = Some(stopped),
            // Its first page never came: there is nothing to load again.
            None if self.arrived.is_empty() && self.opened => self.navigate(self.target.clone(), cx),
            None => self.send(Command::Reload { tab: self.tab }, cx),
        }
        self.changed(cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Stop { tab: self.tab }, cx);
        self.loading = false;
        self.stay();
        self.changed(cx);
    }

    /// Runs `script` in the page. Its value, or why it has none, comes under the number given here
    /// with [`PageEvent::Answered`]. The page's own scripts can change it: it is to be believed as
    /// much as the page.
    pub fn evaluate(&mut self, script: String, cx: &mut Context<Self>) -> u64 {
        self.asked += 1;
        self.send(Command::Eval { tab: self.tab, id: self.asked, script }, cx);
        self.asked
    }

    /// Keeps the page as a file: [`PageEvent::Download`] asks where.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Download { tab: self.tab, url: self.url.clone() }, cx);
    }

    /// The corners of the page, for a window that has round ones.
    pub fn set_corners(&mut self, corners: Corners<Pixels>) {
        self.corners = corners;
    }

    /// Whether the page is on screen: one nobody sees rests.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            // In a window nobody sees, the engine has it at rest already.
            if !self.window_hidden {
                self.send(Command::Show { tab: self.tab, shown }, cx);
            }
        }
    }

    fn set_window_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.window_hidden != hidden {
            self.window_hidden = hidden;
            if self.shown {
                self.send(Command::Show { tab: self.tab, shown: !hidden }, cx);
            }
        }
    }

    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom;
        self.send(Command::Zoom { tab: self.tab, factor: zoom }, cx);
        self.changed(cx);
    }

    pub fn set_muted(&mut self, muted: bool, cx: &mut Context<Self>) {
        self.muted = muted;
        self.send(Command::Mute { tab: self.tab, on: muted }, cx);
        self.changed(cx);
    }

    /// Search the page, answered with [`PageEvent::Found`]; `again` goes on from the place shown.
    pub fn find(&mut self, text: &str, forward: bool, again: bool, match_case: bool, cx: &mut Context<Self>) {
        self.send(Command::Find { tab: self.tab, text: text.to_owned(), forward, again, match_case }, cx);
    }

    pub fn find_end(&mut self, cx: &mut Context<Self>) {
        self.send(Command::FindEnd { tab: self.tab }, cx);
    }

    /// Out of [`PageEvent::Fullscreen`].
    pub fn leave_fullscreen(&mut self, cx: &mut Context<Self>) {
        self.send(Command::LeaveFullscreen { tab: self.tab }, cx);
    }

    /// Where to keep the file of a [`PageEvent::Download`]; `None` refuses it.
    pub fn download_to(&mut self, id: AskId, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.send(Command::DownloadTo { tab: self.tab, id, path }, cx);
    }

    /// The answer to a [`PageEvent::Permission`].
    pub fn permit(&mut self, id: AskId, allow: bool, cx: &mut Context<Self>) {
        self.send(Command::PermissionDone { tab: self.tab, id, allow }, cx);
    }

    /// The question of a [`PageEvent::NotifyAsk`] has its answer, or was put away without one.
    pub fn notify_asked(&mut self, id: u64, cx: &mut Context<Self>) {
        self.send(Command::NotifyAsked { tab: self.tab, id }, cx);
    }

    /// What became of a [`PageEvent::Notify`].
    pub fn notify_news(&mut self, id: u64, news: NotifyNews, cx: &mut Context<Self>) {
        self.send(Command::NotifyNews { tab: self.tab, id, news }, cx);
    }

    /// Go on to a site whose certificate is not good ([`Failure::Certificate`]).
    pub fn trust(&mut self, cx: &mut Context<Self>) {
        self.failure = None;
        self.loading = true;
        self.send(Command::CertificateDone { tab: self.tab, proceed: true }, cx);
        self.changed(cx);
    }

    /// How many times the person did something in the page, for what one may do only when asked.
    pub fn acts(&self) -> u64 {
        self.acts
    }

    /// It was on screen at least once.
    pub fn was_seen(&self) -> bool {
        self.opened
    }

    /// Any other command of the interface; its `tab` is [`PageView::tab`].
    pub fn send(&self, command: Command, cx: &mut App) {
        Host::send(command, cx);
    }

    pub fn tab(&self) -> TabId {
        self.tab
    }
}

/// What the engine says.
impl PageView {
    pub(crate) fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(PageEvent::Changed);
        cx.notify();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        let Some((width, height, scale)) = self.device else { return };
        if let Err(why) = Host::ensure_started(cx) {
            self.engine_stopped(why, cx);
            return;
        }
        let tab = self.tab;
        self.opened = true;
        self.field = None;
        self.composing = None;
        self.dark = None;
        self.told_place = None;
        self.loading = true;
        if self.sandbox != 0 {
            self.send(Command::Sandboxed { tab, flags: self.sandbox }, cx);
        }
        self.send(Command::Open { tab, url: self.target.clone(), width, height, scale, private: self.private }, cx);
        if self.zoom != 1.0 {
            self.send(Command::Zoom { tab, factor: self.zoom }, cx);
        }
    }

    /// The page was laid out (each time it is drawn).
    fn layout(&mut self, bounds: Bounds<Pixels>, scale: f32, on_screen: Bounds<Pixels>, dark: bool, cx: &mut Context<Self>) {
        self.bounds = Some(bounds);
        let at = |v: Pixels| (f32::from(v) * scale).round() as i32;
        let device = (at(bounds.size.width).max(1) as u32, at(bounds.size.height).max(1) as u32, scale);
        self.place = Some(Place {
            window: (at(on_screen.origin.x), at(on_screen.origin.y), at(on_screen.size.width), at(on_screen.size.height)),
            page: (at(on_screen.origin.x + bounds.origin.x), at(on_screen.origin.y + bounds.origin.y)),
        });
        let tab = self.tab;
        if self.device != Some(device) {
            self.device = Some(device);
            if self.opened {
                self.send(Command::Resize { tab, width: device.0, height: device.1, scale }, cx);
            }
        }
        if !self.opened && self.failure.is_none() {
            self.open(cx);
        }
        if self.opened && self.told_place != self.place {
            self.told_place = self.place;
            if let Some(Place { window, page }) = self.place {
                self.send(Command::Place { tab, window, page }, cx);
            }
        }
        if self.opened && self.dark != Some(dark) {
            self.dark = Some(dark);
            self.send(Command::Theme { tab, dark }, cx);
        }
    }

    /// The engine leaves white what the page has not drawn yet (all of a new page, the margin
    /// of a size just taken): a flash in a dark window. Such a picture waits for a better one,
    /// or until the page has had the time.
    pub(crate) fn on_frame(&mut self, frame: Frame, cx: &mut Context<Self>) {
        let (since, last) = self.blank.take().unzip();
        let mut page = last.or_else(|| self.frame.clone()).unwrap_or_default();
        let moves = frame.moving.is_some();
        page.update(frame, &self.pictures);
        if moves && page.moving().is_none() {
            self.lose_pictures(cx);
        }
        let was_white = self.frame.is_some() && self.background == rgb(0xffffff);
        let blank = page.all_white();
        let margin = self.frame.as_ref().is_some_and(|shown| page.undrawn_margin(shown.size));
        if (!blank && !margin) || (was_white && !(blank && self.loading)) {
            return self.show_page(page, cx);
        }
        self.blank = Some((since.unwrap_or_else(Instant::now), page));
        self.send(Command::FrameShown { tab: self.tab }, cx);
        if !blank || !self.loading {
            self.show_blank_soon(cx);
        }
    }

    /// The page moves: pictures of the window's for the engine to draw it into. Where that cannot be, it
    /// goes on coming in tiles.
    #[cfg(all(feature = "card", target_os = "linux"))]
    fn give_pictures(&mut self, width: u32, height: u32, cx: &mut Context<Self>) {
        self.pictures.clear();
        if let Ok(made) = (0..varco_api::PICTURES).map(|_| Shared::new(width, height)).collect::<Result<Vec<_>, _>>() {
            let (ours, pictures): (Vec<_>, Vec<_>) = made.into_iter().unzip();
            self.pictures = ours.into_iter().map(Arc::new).collect();
            self.send(Command::Pictures { tab: self.tab, pictures }, cx);
        }
    }

    #[cfg(not(all(feature = "card", target_os = "linux")))]
    fn give_pictures(&mut self, _: u32, _: u32, _: &mut Context<Self>) {}

    /// They went with the card the window drew with: the engine is not to draw into them any more, and
    /// asks for others.
    #[cfg_attr(not(target_os = "linux"), expect(unused_variables))]
    fn lose_pictures(&mut self, cx: &mut Context<Self>) {
        self.pictures.clear();
        #[cfg(target_os = "linux")]
        self.send(Command::Pictures { tab: self.tab, pictures: Vec::new() }, cx);
    }

    fn show_blank_soon(&mut self, cx: &mut Context<Self>) {
        if self.blank.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BLANK_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                let waited = |(since, page): &mut (Instant, Page)| since.elapsed() >= BLANK_WAIT && !(this.loading && page.all_white());
                if let Some((_, page)) = this.blank.take_if(waited) {
                    this.show_page(page, cx);
                }
            });
        })
        .detach();
    }

    /// The picture of the site before is not left under the address of this one, however slow
    /// it is: a page could send the person to a bank and stay on screen as if it were the bank.
    fn uncover_soon(&mut self, cx: &mut Context<Self>) {
        let since = Instant::now();
        (self.awaited, self.arrived_at) = (Some(since), Some(since));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BLANK_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                // The last picture of the site before may have come after the address.
                let late = this.blank.is_some() && this.arrived_at == Some(since);
                if this.awaited != Some(since) && !late {
                    return;
                }
                match this.blank.take() {
                    Some((_, page)) => this.show_page(page, cx),
                    // Kept: the engine sends only what changes of it.
                    None => {
                        this.covered = true;
                        this.background = rgb(0xffffff);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The page does not change after all: the address is its own again.
    pub(crate) fn stay(&mut self) {
        if !self.arrived.is_empty() && self.url != self.arrived {
            self.url = self.arrived.clone();
            self.loading = false;
        }
    }

    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.background = page.edge_color();
        if let Some(old) = &self.frame {
            self.retired.extend(old.gone(&page));
        }
        self.frame = Some(page);
        self.covered = false;
        self.awaited = None;
        self.unshown = true;
        cx.notify();
    }

    /// Painted: what was replaced leaves the graphics card, and the next frame may come.
    fn painted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.retired.drain(..) {
            let _ = window.drop_image(old);
        }
        if std::mem::take(&mut self.unshown) {
            self.send(Command::FrameShown { tab: self.tab }, cx);
        }
    }

    /// Under a control of the page: its left and its bottom, in window coordinates.
    fn under(&self, x: i32, y: i32, height: i32) -> Option<Point<Pixels>> {
        let ((_, _, scale), bounds) = (self.device?, self.bounds?);
        Some(bounds.origin + point(px(x as f32 / scale), px((y + height) as f32 / scale)))
    }

    fn close_menus(&mut self) {
        self.select = None;
        self.calendar = None;
        self.color = None;
        self.context = None;
    }

    pub(crate) fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Url { url, .. } => {
                if site(&url) != site(&self.arrived) {
                    self.icon = None;
                    if !self.titled {
                        self.title = None;
                    }
                    if self.frame.is_some() {
                        self.uncover_soon(cx);
                    }
                }
                cx.emit(PageEvent::Navigated(url.clone()));
                self.arrived = url.clone();
                self.url = url;
                self.hover = None;
                // A page that was there comes back as it was, and says nothing of a load.
                if std::mem::take(&mut self.moving) {
                    self.loading = false;
                    if matches!(self.failure, Some(Failure::Load { .. } | Failure::Certificate { .. })) {
                        self.failure = None;
                    }
                    if self.failure.is_none() && self.failed.remove(&self.url) {
                        self.loading = true;
                        self.send(Command::Reload { tab: self.tab }, cx);
                    }
                }
                self.changed(cx);
            }
            Event::Title { title, .. } => {
                self.title = title;
                self.titled = true;
                self.titled_site = site(&self.arrived).to_owned();
                self.changed(cx);
            }
            Event::Icon { width, height, rgba, .. } => {
                self.icon = if width == 0 { None } else { image(width, height, rgba) };
                self.changed(cx);
            }
            Event::Load { state, .. } => {
                self.loading = state != LoadState::Complete;
                if state == LoadState::Started {
                    self.failure = None;
                    self.moving = false;
                    // The next page says its own.
                    self.icon = None;
                    // Its address may have come first, or comes later.
                    self.titled = false;
                    if self.titled_site != site(&self.arrived) {
                        self.title = None;
                    }
                    self.close_menus();
                    self.drop_asks(window, cx);
                }
                if !self.loading {
                    if self.failure.is_none() {
                        self.stay();
                    }
                    if self.failure.is_none() && !self.moving {
                        self.failed.remove(&self.url);
                    }
                    self.show_blank_soon(cx);
                }
                self.changed(cx);
            }
            Event::History { back, forward, .. } => {
                (self.can_back, self.can_forward) = (back, forward);
                self.changed(cx);
            }
            Event::Security { secure, .. } => {
                self.secure = secure;
                self.changed(cx);
            }
            Event::Hover { url, .. } => {
                self.hover = url;
                self.changed(cx);
            }
            Event::Audible { on, .. } => {
                self.audible = on;
                self.changed(cx);
            }
            Event::Cursor { cursor, .. } => self.cursor = cursor_style(&cursor),
            Event::Failed { .. } | Event::Certificate { .. } | Event::Crashed { .. } if self.is_asking() => {
                self.drop_asks(window, cx);
                self.on_event(event, window, cx);
            }
            Event::Failed { url, reason, .. } => self.fail(Failure::Load { url, reason }, cx),
            Event::Certificate { url, host, reason, fatal, .. } => self.fail(Failure::Certificate { url, host, reason, fatal }, cx),
            Event::Crashed { reason, .. } => self.fail(Failure::Crashed(reason), cx),
            Event::Editing { field, .. } => {
                self.field = field;
                self.composing = None;
                self.dead = false;
            }
            Event::Closed { .. } => cx.emit(PageEvent::Closed),
            Event::OpenTab { url, sandbox, window, background, .. } => cx.emit(PageEvent::OpenTab { url, sandbox, window, background }),
            Event::File { url, mime, back, .. } => {
                self.stay();
                self.moving = back;
                cx.emit(PageEvent::File { url, mime })
            }
            Event::Evaluated { id, result, .. } => cx.emit(PageEvent::Answered { id, answer: result }),
            Event::Found { current, total, .. } => cx.emit(PageEvent::Found { current, total }),
            Event::NoPlayer { .. } => cx.emit(PageEvent::NoPlayer),
            Event::Moves { width, height, .. } => self.give_pictures(width, height, cx),
            Event::NotifyAsk { id, origin, .. } => cx.emit(PageEvent::NotifyAsk { id, origin }),
            Event::NotifyAskGone { id, .. } => cx.emit(PageEvent::NotifyAskGone(id)),
            Event::Notify { note, .. } => cx.emit(PageEvent::Notify(note)),
            Event::NotifyClose { id, .. } => cx.emit(PageEvent::NotifyClose(id)),
            Event::Fullscreen { on, .. } => cx.emit(PageEvent::Fullscreen(on)),
            Event::Download { id, url, name, mime, size, .. } => {
                self.stay();
                self.changed(cx);
                cx.emit(PageEvent::Download { id, url, name, mime, size })
            }
            Event::Permission { id, origin, kind, .. } => cx.emit(PageEvent::Permission { id, origin, kind }),
            Event::Dialog { id, kind, message, origin, .. } => self.ask(Ask::Dialog { id, kind, message, origin }, window, cx),
            Event::SignIn { id, host, realm, proxy, .. } => self.ask(Ask::SignIn { id, host, realm, proxy }, window, cx),
            Event::Menu { x, y, link, image, selection, editable, .. } => {
                if let Some(at) = self.under(x, y, 0) {
                    self.context = Some(ContextMenu { at, link, image, selection, editable, chosen: None });
                }
            }
            Event::Select { options, selected, x, y, width, height, .. } => {
                if let (Some(at), Some((_, _, scale))) = (self.under(x, y, height), self.device) {
                    let width = px(width as f32 / scale);
                    let menu = SelectMenu { options, selected, at, width, scroll: ScrollHandle::new(), times: false };
                    menu.reveal();
                    self.select = Some(menu);
                }
            }
            Event::Date { time, value, min, max, x, y, height, .. } => {
                let Some(at) = self.under(x, y, height) else { return };
                if time {
                    let (options, selected) = calendar::times(&value, &min, &max);
                    let menu = SelectMenu { options, selected, at, width: px(0.0), scroll: ScrollHandle::new(), times: true };
                    menu.reveal();
                    self.select = Some(menu);
                } else {
                    self.calendar = Some(Calendar::new(&value, &min, &max, at));
                }
            }
            Event::Color { value, x, y, height, .. } => {
                if let Some(at) = self.under(x, y, height) {
                    self.open_color(value, at, window, cx);
                }
            }
            Event::Files { multiple, directory, .. } => self.ask_for_files(multiple, directory, cx),
            _ => {}
        }
        cx.notify();
    }

    fn fail(&mut self, failure: Failure, cx: &mut Context<Self>) {
        if let Failure::Load { url, .. } | Failure::Certificate { url, .. } = &failure {
            self.failed.insert(url.clone());
            (self.url, self.arrived) = (url.clone(), url.clone());
        }
        self.failure = Some(failure);
        self.loading = false;
        self.close_menus();
        self.changed(cx);
    }

    pub(crate) fn engine_stopped(&mut self, why: String, cx: &mut Context<Self>) {
        self.opened = false;
        self.fail(Failure::Engine(why), cx);
    }

    fn ask_for_files(&self, multiple: bool, directory: bool, cx: &mut Context<Self>) {
        let tab = self.tab;
        let asked = cx.prompt_for_paths(PathPromptOptions { files: !directory, directories: directory, multiple, prompt: None });
        cx.spawn(async move |_, cx| {
            let paths = asked.await.ok().and_then(Result::ok).flatten();
            cx.update(|cx| Host::send(Command::FilesDone { tab, paths }, cx));
        })
        .detach();
    }
}

/// What the person does.
impl PageView {
    /// A window position in the page's device pixels.
    fn page_point(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let (bounds, (_, _, scale)) = (self.bounds?, self.device?);
        let at = position - bounds.origin;
        Some((f32::from(at.x) * scale, f32::from(at.y) * scale))
    }

    fn mouse(&mut self, action: MouseAction, button: WebButton, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let (true, Some((x, y))) = (self.opened, self.page_point(position)) {
            self.send(Command::Mouse { tab: self.tab, action, button, x, y, at: None }, cx);
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A mouse's own back and forward are the app's.
        let Some(button) = web_button(event.button) else { return };
        self.focus.focus(window, cx);
        self.dragging = Some(button);
        self.acts += 1;
        self.mouse(MouseAction::Down, button, event.position, cx);
        cx.stop_propagation();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = web_button(event.button) else { return };
        if self.dragging == Some(button) {
            self.dragging = None;
        }
        self.mouse(MouseAction::Up, button, event.position, cx);
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.mouse(MouseAction::Move, self.dragging.unwrap_or(WebButton::Left), event.position, cx);
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some((x, y)), Some((_, _, scale)), true) = (self.page_point(event.position), self.device, self.opened) else { return };
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(d) => (f32::from(d.x) * scale, f32::from(d.y) * scale),
            ScrollDelta::Lines(d) => (d.x * LINE_PX * scale, d.y * LINE_PX * scale),
        };
        self.send(Command::Wheel { tab: self.tab, dx: dx as f64, dy: dy as f64, x, y }, cx);
        // The link goes away from under the pointer, and the page says so only when that moves.
        if self.hover.take().is_some() {
            self.changed(cx);
        }
        cx.stop_propagation();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.opened {
            return;
        }
        self.acts += 1;
        let stroke = &event.keystroke;
        let mods = &stroke.modifiers;
        // What the page has open takes the keys first.
        if self.calendar.is_some() {
            self.calendar_key(&stroke.key, cx);
        } else if self.color.is_some() {
            self.color_key(&stroke.key, window, cx);
        } else if self.select.is_some() {
            self.select_key(&stroke.key, cx);
        } else if self.context.is_some() {
            self.context_key(&stroke.key, cx);
        } else if let Some(action) = edit_action(stroke) {
            self.send(Command::Edit { tab: self.tab, action }, cx);
        } else {
            // Windows writes the text of a dead key and of the one after it itself: both go on
            // to it, and it comes back to `replace_text_in_range`.
            if self.field.is_some() && event.prefer_character_input {
                self.send_key(true, "dead_", None, mods, event.is_held, cx);
                self.compose(stroke.key_char.clone().unwrap_or_default(), false, cx);
                self.dead = true;
                return;
            }
            let dead = std::mem::take(&mut self.dead) && stroke.key_char.is_some();
            // The text of a key pressed in the middle of a composition is its end.
            let composed = stroke.key_char.clone().filter(|_| self.composing.is_some());
            if self.composing.is_some() && composed.is_none() {
                self.unmark(cx);
            }
            let sent = self.send_key(true, &stroke.key, stroke.key_char.as_deref(), mods, event.is_held, cx);
            if !sent || dead {
                return;
            }
            if let Some(text) = composed {
                self.compose(text, true, cx);
            }
        }
        cx.stop_propagation();
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.opened {
            self.send_key(false, &stroke.key, stroke.key_char.as_deref(), &stroke.modifiers, false, cx);
        }
    }

    /// Ctrl, Shift, Alt and the system's key: a page hears those too.
    fn on_modifiers(&mut self, event: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        let list = |m: &Modifiers| keys::modifiers(m.control, m.shift, m.alt, m.platform);
        let before = std::mem::replace(&mut self.modifiers, event.modifiers);
        if !self.opened || self.select.is_some() || self.calendar.is_some() || self.color.is_some() {
            return;
        }
        for ((was, ..), (down, key, code)) in list(&before).into_iter().zip(list(&event.modifiers)) {
            if was != down {
                self.send_w3c(down, key.into(), code.into(), &event.modifiers, false, cx);
            }
        }
    }

    fn send_key(&self, down: bool, key: &str, text: Option<&str>, mods: &Modifiers, repeat: bool, cx: &mut App) -> bool {
        let Some((key, code)) = keys::w3c(key, text) else { return false };
        self.send_w3c(down, key, code, mods, repeat, cx);
        true
    }

    fn send_w3c(&self, down: bool, key: String, code: String, mods: &Modifiers, repeat: bool, cx: &mut App) {
        let modifiers = varco_api::Modifiers { ctrl: mods.control, shift: mods.shift, alt: mods.alt, meta: mods.platform };
        self.send(Command::Key { tab: self.tab, down, key, code, modifiers, repeat }, cx);
    }

    /// The page's field has `text` from an input method, for good if `done`.
    fn compose(&mut self, text: String, done: bool, cx: &mut Context<Self>) {
        self.composing = (!done && !text.is_empty()).then(|| text.clone());
        let done = self.composing.is_none();
        self.send(Command::Compose { tab: self.tab, text, done }, cx);
    }

    fn unmark(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.composing.clone() {
            self.compose(text, true, cx);
        }
    }
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone().filter(|_| !self.covered);
        let theme = cx.theme();
        let dark = theme.is_dark();
        // Before the page has a picture: the window's own colour, not a white flash.
        let behind = if frame.is_some() { self.background.into() } else { theme.background };
        let (laid, drawn, corners) = (cx.entity(), cx.entity(), self.corners);
        let picture = canvas(
            move |bounds, window, cx| {
                let (scale, on_screen) = (window.scale_factor(), window.bounds());
                laid.update(cx, |view, cx| view.layout(bounds, scale, on_screen, dark, cx));
            },
            move |bounds, (), window, cx| {
                if let Some(frame) = frame {
                    let scale = window.scale_factor();
                    let at = |x: i32, y: i32| bounds.origin + point(px(x as f32 / scale), px(y as f32 / scale));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for ((x, y), image) in frame.pieces() {
                            let (x, y, size) = (x as i32, y as i32, image.size(0));
                            let piece = Bounds::from_corners(at(x, y), at(x + size.width.0, y + size.height.0));
                            let _ = window.paint_image(piece, piece, corners_of(piece, bounds, corners), image.clone(), 0, false);
                        }
                        if let Some((image, part)) = frame.moving() {
                            let ([left, top, right, bottom], (width, height)) = (part.map(|side| side as i32), frame.size);
                            let part = Bounds::from_corners(at(left, top), at(right, bottom));
                            let whole = Bounds::from_corners(at(0, 0), at(width as i32, height as i32));
                            let _ = window.paint_image(part, whole, corners_of(part, bounds, corners), image.clone(), 0, false);
                        }
                    });
                }
                let writes = drawn.update(cx, |view, cx| {
                    view.painted(window, cx);
                    (view.field.is_some() && view.select.is_none()).then(|| view.focus.clone())
                });
                if let Some(focus) = writes {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, drawn), cx);
                }
            },
        )
        .size_full();
        // A drag that leaves the page goes on until the button is let go.
        let (dragging, dragged) = (self.dragging.is_some(), cx.entity().downgrade());
        let drag = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if !dragging {
                    return;
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    let Some(view) = dragged.upgrade().filter(|_| phase.bubble()) else { return };
                    if view.read(cx).bounds.is_none_or(|b| !b.contains(&event.position)) {
                        view.update(cx, |view, cx| view.on_mouse_move(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0();
        let over = [self.render_select(window, cx), self.render_calendar(cx), self.render_color(cx), self.render_context_menu(cx), self.render_ask(window, cx)];
        div()
            .id(("page", self.tab as usize))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(behind)
            .rounded_tl(self.corners.top_left)
            .rounded_tr(self.corners.top_right)
            .rounded_bl(self.corners.bottom_left)
            .rounded_br(self.corners.bottom_right)
            .child(
                div()
                    .id("picture")
                    .size_full()
                    .track_focus(&self.focus)
                    .key_context("Page")
                    .cursor(self.cursor)
                    .on_key_down(cx.listener(Self::on_key_down))
                    .on_key_up(cx.listener(Self::on_key_up))
                    .on_modifiers_changed(cx.listener(Self::on_modifiers))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseUpEvent, window, cx| {
                            if this.dragging.is_some() {
                                this.on_mouse_up(event, window, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_scroll_wheel(cx.listener(Self::on_scroll))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !*hovered && this.dragging.is_none() {
                            this.send(Command::MouseLeave { tab: this.tab }, cx);
                            if this.hover.take().is_some() {
                                this.changed(cx);
                            }
                        }
                    }))
                    .child(picture)
                    .child(drag),
            )
            .children(over.into_iter().flatten())
    }
}

/// Text from an input method, for the page's field. The page keeps its text to itself: what is
/// asked here is only about what is being composed.
impl EntityInputHandler for PageView {
    fn text_for_range(&mut self, range: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let text: Vec<u16> = self.composing.as_ref()?.encode_utf16().collect();
        String::from_utf16(text.get(range)?).ok()
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.composing.as_ref().map_or(0, |text| text.encode_utf16().count());
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_ref().map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.unmark(cx);
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.compose(text.to_owned(), true, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compose(text.to_owned(), false, cx);
    }

    /// Where the list of an input method goes: under the field.
    fn bounds_for_range(&mut self, _: Range<usize>, page: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let ((x, y, width, height), (_, _, scale)) = (self.field?, self.device?);
        let at = |v: i32| px(v as f32 / scale);
        Some(Bounds::new(page.origin + point(at(x), at(y)), size(at(width), at(height))).intersect(&page))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

/// RGBA pixels as GPUI draws them.
/// The corners of the page that are `piece`'s too.
fn corners_of(piece: Bounds<Pixels>, page: Bounds<Pixels>, corners: Corners<Pixels>) -> Corners<Pixels> {
    let (left, top) = (piece.left() <= page.left(), piece.top() <= page.top());
    let (right, bottom) = (piece.right() >= page.right() - px(0.5), piece.bottom() >= page.bottom() - px(0.5));
    let corner = |here: bool, radius: Pixels| if here { radius } else { px(0.0) };
    Corners {
        top_left: corner(left && top, corners.top_left),
        top_right: corner(right && top, corners.top_right),
        bottom_left: corner(left && bottom, corners.bottom_left),
        bottom_right: corner(right && bottom, corners.bottom_right),
    }
}

/// Scheme, host and port.
fn site(url: &str) -> &str {
    let from = url.find("://").map_or(0, |at| at + 3);
    url[from..].find(['/', '?', '#']).map_or(url, |end| &url[..from + end])
}

/// A site's name in at most `most` characters: its end says whose it is, and is never cut.
pub fn name_end(name: &str, most: usize) -> String {
    match name.chars().count() {
        n if n > most => std::iter::once('…').chain(name.chars().skip(n + 1 - most)).collect(),
        _ => name.to_owned(),
    }
}

fn image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    rgba.chunks_exact_mut(4).for_each(|px| px.swap(0, 2));
    let buffer = image::RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// The keys for copy, cut and paste, that the page does not get as keys.
fn edit_action(stroke: &Keystroke) -> Option<EditAction> {
    let mods = &stroke.modifiers;
    if !mods.secondary() || mods.alt || mods.shift {
        return None;
    }
    Some(match stroke.key.as_str() {
        "c" => EditAction::Copy,
        "x" => EditAction::Cut,
        "v" => EditAction::Paste,
        _ => return None,
    })
}

fn web_button(button: MouseButton) -> Option<WebButton> {
    Some(match button {
        MouseButton::Left => WebButton::Left,
        MouseButton::Right => WebButton::Right,
        MouseButton::Middle => WebButton::Middle,
        MouseButton::Navigate(_) => return None,
    })
}

fn cursor_style(css: &str) -> CursorStyle {
    match css {
        "pointer" => CursorStyle::PointingHand,
        "text" => CursorStyle::IBeam,
        "vertical-text" => CursorStyle::IBeamCursorForVerticalLayout,
        "crosshair" => CursorStyle::Crosshair,
        "grab" => CursorStyle::OpenHand,
        "grabbing" => CursorStyle::ClosedHand,
        "not-allowed" | "no-drop" => CursorStyle::OperationNotAllowed,
        "alias" => CursorStyle::DragLink,
        "copy" => CursorStyle::DragCopy,
        "context-menu" => CursorStyle::ContextualMenu,
        "e-resize" => CursorStyle::ResizeRight,
        "w-resize" => CursorStyle::ResizeLeft,
        "ew-resize" => CursorStyle::ResizeLeftRight,
        "n-resize" => CursorStyle::ResizeUp,
        "s-resize" => CursorStyle::ResizeDown,
        "ns-resize" => CursorStyle::ResizeUpDown,
        "nesw-resize" | "ne-resize" | "sw-resize" => CursorStyle::ResizeUpRightDownLeft,
        "nwse-resize" | "nw-resize" | "se-resize" => CursorStyle::ResizeUpLeftDownRight,
        "col-resize" => CursorStyle::ResizeColumn,
        "row-resize" => CursorStyle::ResizeRow,
        _ => CursorStyle::Arrow,
    }
}

#[cfg(test)]
mod tests {
    use super::{name_end, site};

    #[test]
    fn whose_site_it_is() {
        assert_eq!(name_end("bank.com", 10), "bank.com");
        assert_eq!(name_end("bank.com.long.evil.com", 10), "….evil.com");
        assert_eq!(site("https://bank.com:8080/a?b"), "https://bank.com:8080");
        assert_eq!(site("https://bank.com?a://b"), "https://bank.com");
        assert_ne!(site("http://bank.com/"), site("https://bank.com/"));
    }
}

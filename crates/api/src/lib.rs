//! What an app and the engine say to each other, without the engine: an app's own
//! crates can be built and tried on this alone.
//!
//! - [`Command`]: app → engine (open a tab, resize, navigate, input).
//! - [`Event`]: engine → app (url, title, load state, history, cursor, and
//!   pick mode's [`Element`]s).
//! - [`Frame`]: engine → app, a tab's rendered page as BGRA pixels.
//! - [`keys`]: GPUI's key names to the W3C key/code values the engine takes.
//!
//! What the engine asks ([`Event::Dialog`], `SignIn`, `Permission`, `Certificate`) wants its answer: the page
//! waits for it.

pub mod keys;

use std::path::PathBuf;

use serde::Deserialize;

/// A browser tab, numbered by the app.
pub type TabId = u32;

/// App → engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// A new tab of `width`×`height` device pixels at `scale` device pixels
    /// per CSS pixel, loading `url`.
    Open {
        tab: TabId,
        url: String,
        width: u32,
        height: u32,
        scale: f32,
        /// What its sites store is kept apart from the other tabs', and gone when the last
        /// private tab closes. In memory, but for the files of IndexedDB, in a temporary folder.
        /// What it opens ([`Event::OpenTab`]) is the app's to open as private too.
        private: bool,
    },
    Resize {
        tab: TabId,
        width: u32,
        height: u32,
        scale: f32,
    },
    /// Where the app's window is on the screen (x, y, width, height) and where the page
    /// begins, in device pixels: what a page reads as `screenX`, `outerWidth` and the
    /// screen point of a click. Until told, the page is a window at the screen's corner.
    Place {
        tab: TabId,
        window: (i32, i32, i32, i32),
        page: (i32, i32),
    },
    Navigate {
        tab: TabId,
        url: String,
    },
    Back {
        tab: TabId,
    },
    Forward {
        tab: TabId,
    },
    Reload {
        tab: TabId,
    },
    Close {
        tab: TabId,
    },
    /// The page is on screen, or not: a page nobody sees rests (no
    /// animation frames, slow timers), as a tab in the background of any
    /// browser. A new tab is shown.
    Show {
        tab: TabId,
        shown: bool,
    },
    /// The app's appearance, for the page's `prefers-color-scheme` (
    /// Servo starts every page light).
    Theme {
        tab: TabId,
        dark: bool,
    },
    /// The page has keyboard focus in the app (caret, focus rings).
    Focus {
        tab: TabId,
        focused: bool,
    },
    /// Pointer input; `x`/`y` in device pixels from the page's top left.
    Mouse {
        tab: TabId,
        action: MouseAction,
        button: MouseButton,
        x: f32,
        y: f32,
        /// When it happened, where the system says; else when it arrives.
        at: Option<std::time::Instant>,
    },
    /// The pointer left the page.
    MouseLeave {
        tab: TabId,
    },
    /// A wheel or trackpad scroll, in device pixels (lines already scaled).
    Wheel {
        tab: TabId,
        dx: f64,
        dy: f64,
        x: f32,
        y: f32,
    },
    /// A key, as W3C `key` and `code` values ([`keys`]).
    Key {
        tab: TabId,
        down: bool,
        key: String,
        code: String,
        modifiers: Modifiers,
        repeat: bool,
    },
    /// Copy / cut / paste / select all on the page (the system clipboard).
    Edit {
        tab: TabId,
        action: EditAction,
    },
    /// The app painted the tab's last [`Frame`]: the next may come.
    FrameShown {
        tab: TabId,
    },
    /// The app is about to look at the page's pixels ([`Frame::moving`] has none of them): a
    /// frame comes that is all in tiles.
    Look {
        tab: TabId,
    },
    /// The answer to [`Event::Moves`]: textures of the window's the engine may draw the page
    /// into, in the order [`Moving::picture`] counts them. None, when the window lost them.
    #[cfg(target_os = "linux")]
    Pictures {
        tab: TabId,
        pictures: Vec<WindowPicture>,
    },
    /// The answer to [`Event::Select`]: the chosen option's id, or `None`
    /// when the menu was dismissed.
    SelectDone {
        tab: TabId,
        chosen: Option<usize>,
    },
    /// The answer to [`Event::Date`]: what was chosen, "" for none; `None` when the
    /// calendar was dismissed.
    DateDone {
        tab: TabId,
        value: Option<String>,
    },
    /// What the person does in the panel of [`Event::Color`]: each colour they go over, and at
    /// the end (`done`) the one it closes with, `None` for the one it opened with.
    Color {
        tab: TabId,
        value: Option<[u8; 3]>,
        done: bool,
    },
    /// The answer to [`Event::Files`]: the files chosen, `None` for no change.
    FilesDone {
        tab: TabId,
        paths: Option<Vec<PathBuf>>,
    },
    /// Pick mode: the element at `x`/`y`, in CSS pixels from the page's top
    /// left (not device pixels: the page's own coordinates). Answered with
    /// [`Event::Inspected`]: just its box and label for the hover highlight,
    /// or, with `pick`, all that [`Element`] has.
    Inspect {
        tab: TabId,
        x: f32,
        y: f32,
        pick: bool,
    },
    /// An agent drives this tab, from now until it closes: the page's
    /// `navigator.webdriver` is true. Before [`Command::Open`], from
    /// its first page on.
    Automated {
        tab: TabId,
    },
    /// The tab is the window that a page opened ([`Event::OpenTab`]'s `window`), and not a new one: the two
    /// pages know of each other. Before [`Command::Open`], of which the address is then the window's own
    /// affair. A number that is no window's any more does nothing. A window that no tab says it takes
    /// goes away within seconds.
    Window {
        tab: TabId,
        window: u64,
    },
    /// The tab shows a window that a sandboxed page opened, and keeps its
    /// sandbox: `flags` are [`Event::OpenTab`]'s. Before
    /// [`Command::Open`].
    Sandboxed {
        tab: TabId,
        flags: u32,
    },
    /// Text from an input method or a dead key, in the page's field: `text` is
    /// all it has so far, `done` when it stays (empty: given up). Sent while
    /// [`Event::Editing`] says there is a field.
    Compose {
        tab: TabId,
        text: String,
        done: bool,
    },
    Stop {
        tab: TabId,
    },
    /// Through the history by `delta` pages, back when negative.
    Go {
        tab: TabId,
        delta: i32,
    },
    /// The page's own zoom, 1 for none.
    Zoom {
        tab: TabId,
        factor: f32,
    },
    /// Find `text` in the page (not in its frames, nor in what is written in its fields) and select the next
    /// place it is at, answered with [`Event::Found`].
    Find {
        tab: TabId,
        text: String,
        forward: bool,
        /// The same text as before: to the next one.
        again: bool,
        match_case: bool,
    },
    /// What was found stays selected.
    FindEnd {
        tab: TabId,
    },
    Mute {
        tab: TabId,
        on: bool,
    },
    /// Scale the tab's media independently of element volume and mute. 100 is unity.
    Volume {
        tab: TabId,
        percent: u16,
    },
    /// Out of [`Event::Fullscreen`], as with Esc.
    LeaveFullscreen {
        tab: TabId,
    },
    /// Download `url` as a link of the page would, with its cookies and its referrer: "Save link as", or a
    /// [`Event::File`] to keep. Answered with [`Event::Download`].
    Download {
        tab: TabId,
        url: String,
    },
    /// The answer to [`Event::Download`]: the file to keep it in, `None` to refuse it. Until it is whole its
    /// name ends in `.part`; one that is there already is replaced.
    DownloadTo {
        tab: TabId,
        id: AskId,
        path: Option<PathBuf>,
    },
    DownloadCancel {
        tab: TabId,
        id: AskId,
    },
    DialogDone {
        tab: TabId,
        id: AskId,
        accept: bool,
        text: String,
    },
    /// The answer to [`Event::SignIn`]: name and password, `None` when given up.
    SignInDone {
        tab: TabId,
        id: AskId,
        with: Option<(String, String)>,
    },
    PermissionDone {
        tab: TabId,
        id: AskId,
        allow: bool,
    },
    /// The answer to [`Event::Certificate`]: go on to the site all the same, which does nothing if that was
    /// `fatal`, or back.
    CertificateDone {
        tab: TabId,
        proceed: bool,
    },
    /// The question [`Event::NotifyAsk`] has its answer, already in the choices the browser was
    /// given (`Browser::set_notify_choices`), or was put away without one.
    NotifyAsked {
        tab: TabId,
        id: u64,
    },
    /// What became of a page's notification ([`Event::Notify`]).
    NotifyNews {
        tab: TabId,
        id: u64,
        news: NotifyNews,
    },
    /// Delete what every site has stored, but for private tabs: cookies (and the names and
    /// passwords given to servers), storage (local and session storage, IndexedDB, caches) and
    /// the network's cache. Pages already open keep what they have read until they load again.
    ClearData {
        cookies: bool,
        storage: bool,
        cache: bool,
    },
    /// Run `script` in the page (an app or an agent that reads
    /// or uses it). Answered with [`Event::Evaluated`] under the same `id`.
    Eval {
        tab: TabId,
        id: u64,
        script: String,
    },
}

impl Command {
    /// The tab it is for, if it is for one.
    pub fn tab(&self) -> Option<TabId> {
        Some(match self {
            Command::ClearData { .. } => return None,
            Command::Open { tab, .. }
            | Command::Resize { tab, .. }
            | Command::Place { tab, .. }
            | Command::Navigate { tab, .. }
            | Command::Back { tab, .. }
            | Command::Forward { tab, .. }
            | Command::Reload { tab, .. }
            | Command::Close { tab, .. }
            | Command::Show { tab, .. }
            | Command::Theme { tab, .. }
            | Command::Focus { tab, .. }
            | Command::Mouse { tab, .. }
            | Command::MouseLeave { tab, .. }
            | Command::Wheel { tab, .. }
            | Command::Key { tab, .. }
            | Command::Compose { tab, .. }
            | Command::Edit { tab, .. }
            | Command::FrameShown { tab, .. }
            | Command::Look { tab }
            | Command::SelectDone { tab, .. }
            | Command::DateDone { tab, .. }
            | Command::Color { tab, .. }
            | Command::FilesDone { tab, .. }
            | Command::Inspect { tab, .. }
            | Command::Automated { tab }
            | Command::Sandboxed { tab, .. }
            | Command::Window { tab, .. }
            | Command::Stop { tab }
            | Command::Go { tab, .. }
            | Command::Zoom { tab, .. }
            | Command::Find { tab, .. }
            | Command::FindEnd { tab }
            | Command::Mute { tab, .. }
            | Command::Volume { tab, .. }
            | Command::LeaveFullscreen { tab }
            | Command::Download { tab, .. }
            | Command::DownloadTo { tab, .. }
            | Command::DownloadCancel { tab, .. }
            | Command::DialogDone { tab, .. }
            | Command::SignInDone { tab, .. }
            | Command::PermissionDone { tab, .. }
            | Command::CertificateDone { tab, .. }
            | Command::NotifyAsked { tab, .. }
            | Command::NotifyNews { tab, .. }
            | Command::Eval { tab, .. } => *tab,
            #[cfg(target_os = "linux")]
            Command::Pictures { tab, .. } => *tab,
        })
    }
}

/// What the page hears of its notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyNews {
    /// The system shows it.
    Shown,
    Clicked,
    /// Gone from the screen: the person put it away, or another took its place.
    Closed,
    /// Never shown.
    Failed,
}

/// A page's notification.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SiteNote {
    pub id: u64,
    /// Whose it is: `https://site.example`.
    pub origin: String,
    pub title: String,
    pub body: String,
    /// Another of the same origin and tag gives its place to this one; "" for none.
    pub tag: String,
    /// Said aloud even when it takes another's place.
    pub renotify: bool,
    pub silent: bool,
    /// It stays until the person has seen it.
    pub sticky: bool,
    /// Width, height and RGBA.
    pub icon: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Down,
    Up,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditAction {
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
}

/// Engine → app.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The engine is up: commands sent so far are being served.
    Ready,
    /// The page moves, a page of this size: with [`Command::Pictures`] it would come without
    /// passing through memory. Linux only.
    Moves {
        tab: TabId,
        width: u32,
        height: u32,
    },
    Url {
        tab: TabId,
        url: String,
    },
    Title {
        tab: TabId,
        title: Option<String>,
    },
    Load {
        tab: TabId,
        state: LoadState,
    },
    History {
        tab: TabId,
        back: bool,
        forward: bool,
    },
    /// The CSS cursor over the page (`pointer`, `text`, `default`, …).
    Cursor {
        tab: TabId,
        cursor: String,
    },
    /// The page closed its own window (`window.close()`), or another page that may did it: the app
    /// takes the tab away, as when the person closes it ([`Command::Close`]).
    Closed {
        tab: TabId,
    },
    /// The page's content process went down; the tab shows `reason`.
    Crashed {
        tab: TabId,
        reason: String,
    },
    /// The page asked for a new window (`target=_blank`, `window.open`):
    /// the app opens `url` in a new tab, in the same `sandbox` when it isn't
    /// 0 ([`Command::Sandboxed`]). The page waits to load until then.
    OpenTab {
        tab: TabId,
        url: String,
        sandbox: u32,
        /// The page keeps hold of the window (`window.opener`, messages, closing it): the new tab takes
        /// it with [`Command::Window`]. 0 when the two have nothing to do with each other: what a form sends
        /// goes with the first tab opened at `url`.
        window: u64,
        /// Behind the one on screen (a middle click).
        background: bool,
    },
    /// The page's caret came into a field, whose box in the page this is
    /// (`x, y, width, height`, device pixels), or left it: where text from an
    /// input method goes ([`Command::Compose`]).
    Editing {
        tab: TabId,
        field: Option<(i32, i32, i32, i32)>,
    },
    /// The tab went to a file the engine can't show (a PDF, a sound, a
    /// document): the app opens `url` in a viewer of its own. `back`: the
    /// tab went back to the page before; without one it shows nothing.
    File {
        tab: TabId,
        url: String,
        mime: String,
        back: bool,
    },
    /// A `<select>` was clicked: the app shows its options under the
    /// control (`x`, `y`, `width`, `height` in device pixels from the page's
    /// top left) and answers with [`Command::SelectDone`].
    Select {
        tab: TabId,
        options: Vec<SelectOption>,
        selected: Option<usize>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// The button of a date or time field was clicked: the app shows a calendar, or times to
    /// choose from, under the field and answers with [`Command::DateDone`]. `value`, `min`
    /// and `max` are the field's, as in HTML ("2026-12-25", "18:30", or both with a "T"
    /// between), "" for none.
    Date {
        tab: TabId,
        /// Only a time: no calendar.
        time: bool,
        value: String,
        min: String,
        max: String,
        /// Where the field counts the hours up to 12, how it writes a time of the morning and one
        /// of the afternoon: "{} AM" and "{} PM".
        half_days: Option<[String; 2]>,
        x: i32,
        y: i32,
        height: i32,
    },
    /// The page of `origin` asks the person whether it may show notifications, after a click or
    /// a key of theirs in it: the app answers with [`Command::NotifyAsked`], at once if it
    /// shows none. Only sites without a choice ask, never a frame of another site nor a
    /// private tab.
    NotifyAsk {
        tab: TabId,
        id: u64,
        origin: String,
    },
    /// The page that asked is gone.
    NotifyAskGone {
        tab: TabId,
        id: u64,
    },
    /// A page shows a notification.
    Notify {
        tab: TabId,
        note: SiteNote,
    },
    /// The page took its notification back.
    NotifyClose {
        tab: TabId,
        id: u64,
    },
    /// A colour field was clicked: the app shows a panel to choose from, under the field, and
    /// answers with [`Command::Color`]. `value` is red, green and blue.
    Color {
        tab: TabId,
        value: [u8; 3],
        x: i32,
        y: i32,
        height: i32,
    },
    /// A field for files was clicked: the app asks which with the system's dialog and answers
    /// with [`Command::FilesDone`].
    Files {
        tab: TabId,
        multiple: bool,
        /// A folder, not files.
        directory: bool,
    },
    /// The answer to [`Command::Inspect`] (`pick` as asked); `None` when
    /// there is no element there or the page can't say (still loading).
    Inspected {
        tab: TabId,
        pick: bool,
        element: Option<Element>,
    },
    /// The page can't be loaded: why, in a sentence for the person. The tab shows a plain page that says it.
    Failed {
        tab: TabId,
        url: String,
        reason: String,
    },
    /// The page's icon, RGBA; 0 wide and high when it has none.
    Icon {
        tab: TabId,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// The link under the pointer.
    Hover {
        tab: TabId,
        url: Option<String>,
    },
    /// Whether the page came over a connection nobody else can read.
    Security {
        tab: TabId,
        secure: bool,
    },
    Found {
        tab: TabId,
        /// The one shown, from 1; 0 when there is none.
        current: usize,
        total: usize,
    },
    /// The page asks to fill the screen, or stops.
    Fullscreen {
        tab: TabId,
        on: bool,
    },
    /// The page plays sound, or stops: also while the tab is muted.
    Audible {
        tab: TabId,
        on: bool,
    },
    /// The page has a video or a sound, and it can't play: `Browser::start` was given no FFmpeg, or it does
    /// not start. Once for each page.
    NoPlayer {
        tab: TabId,
    },
    /// A file to keep, answered with [`Command::DownloadTo`]: the server says it is one, or the link does
    /// (`download`). It is on its way already, and goes on if the tab closes. `name` is one that any system
    /// takes, without folders. The page stays where it was: a tab opened for it shows nothing.
    Download {
        tab: TabId,
        id: AskId,
        url: String,
        name: String,
        mime: String,
        size: Option<u64>,
    },
    DownloadProgress {
        tab: TabId,
        id: AskId,
        received: u64,
        total: Option<u64>,
        state: DownloadState,
    },
    /// `alert`, `confirm`, `prompt`: answered with [`Command::DialogDone`].
    Dialog {
        tab: TabId,
        id: AskId,
        kind: DialogKind,
        message: String,
        origin: String,
    },
    /// A right click the page leaves to the window.
    Menu {
        tab: TabId,
        x: i32,
        y: i32,
        link: Option<String>,
        image: Option<String>,
        /// The text selected, if any.
        selection: String,
        editable: bool,
    },
    /// The server asks for a name and a password (HTTP authentication).
    SignIn {
        tab: TabId,
        id: AskId,
        host: String,
        /// What the server calls the place, "" when the engine doesn't say.
        realm: String,
        proxy: bool,
    },
    /// The site's certificate is not good, and the tab shows a page that says it: answered with
    /// [`Command::CertificateDone`]. To go on is to accept this certificate for this host until the app
    /// quits (or the last private tab closes), and no tab calls the host secure from then on.
    /// `url` and `host` are those of the site that showed it: after a redirect, not what was asked for.
    Certificate {
        tab: TabId,
        url: String,
        host: String,
        reason: String,
        /// There is no way on, only back: the site had said it is never to be reached so (HSTS).
        fatal: bool,
    },
    Permission {
        tab: TabId,
        id: AskId,
        origin: String,
        kind: PermissionKind,
    },
    /// The answer to [`Command::Eval`]: the script's value (a string as it
    /// is, anything else as JSON), or why it failed.
    Evaluated {
        tab: TabId,
        id: u64,
        result: Result<String, String>,
    },
}

/// An element of the page, as pick mode sees it. The box and the label come
/// with every [`Event::Inspected`]; the rest only with a pick.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Element {
    /// `div#hero.card`: the tag, the id, up to two classes.
    pub label: String,
    /// The border box, in CSS pixels from the page's top left.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// A CSS path to it (ids, up to two classes and `:nth-of-type` per step).
    pub selector: String,
    pub tag: String,
    pub element_id: String,
    pub class_name: String,
    /// Its `outerHTML`, cut short when long.
    pub html: String,
    /// The computed styles that matter for a change (box, layout, type,
    /// colours), defaults left out.
    pub css: String,
    /// Its visible text, cut short.
    pub text: String,
    /// What a framework's dev build says about it: the component (React,
    /// Vue, Svelte) and, when it knows, the source file and line.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub id: usize,
    pub label: String,
    pub disabled: bool,
    /// The `<optgroup>` label it sits under, if any.
    pub group: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadState {
    Started,
    HeadParsed,
    Complete,
}

/// The side of the squares a page's picture is cut in, from its top left. Only the ones
/// that changed go from the engine to the window: a video in a page, or a caret that
/// blinks, does not cost a whole page.
pub const TILE: u32 = 256;

/// What changed of a tab's page, `width`×`height` device pixels: all of it when the size
/// is not the last frame's.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub tab: TabId,
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<Tile>,
    /// The page moves: this part of it is over the tiles until a frame comes without.
    pub moving: Option<Moving>,
}

/// How many pictures the window makes for a page that moves: one is on screen, one was a moment
/// ago, one is drawn into.
pub const PICTURES: usize = 3;

/// A picture the window made with Vulkan, for the engine to draw the page into with OpenGL
/// ([`Command::Pictures`]): `RGBA8`, tiled as the driver likes, of a memory all its own.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct WindowPicture {
    /// The memory, as Vulkan gives it out (`OPAQUE_FD`), and how much there is.
    pub file: std::sync::Arc<std::os::fd::OwnedFd>,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    /// The names Vulkan gives the card and its driver (`deviceUUID`, `driverUUID`): the engine may
    /// draw with another.
    pub device: [u8; 16],
    pub driver: [u8; 16],
}

#[cfg(target_os = "linux")]
impl PartialEq for WindowPicture {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.file, &other.file)
    }
}

/// A part of the page as it is in one of the window's own pictures ([`Command::Pictures`]),
/// which are as large as the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moving {
    pub picture: usize,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

/// A piece of the page, at most [`TILE`] wide and high: BGRA, rows top to bottom. `x` and
/// `y` are multiples of [`TILE`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// A page's whole picture, BGRA, rows top to bottom, kept by its frames.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Picture {
    pub fn update(&mut self, frame: &Frame) {
        if (self.width, self.height) != (frame.width, frame.height) {
            (self.width, self.height) = (frame.width, frame.height);
            self.bgra = vec![255; frame.width as usize * frame.height as usize * 4];
        }
        for tile in &frame.tiles {
            self.put(tile.x, tile.y, tile.width, &tile.bgra);
        }
    }

    /// Copies a tile's rows, `width` pixels each, to their place.
    pub fn put(&mut self, x: u32, y: u32, width: u32, bgra: &[u8]) {
        for (row, line) in bgra.chunks_exact(width as usize * 4).enumerate() {
            let at = ((y as usize + row) * self.width as usize + x as usize) * 4;
            self.bgra[at..at + line.len()].copy_from_slice(line);
        }
    }
}

/// What the app hears from the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Event(Event),
    Frame(Frame),
    /// The engine stopped (a page brought it down, or it never started):
    /// why. Nothing more comes.
    Exited(String),
}

/// A question or an answer's number, unique while the engine runs.
pub type AskId = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    /// With the text the field starts with.
    Prompt(String),
    /// Leave the page, and what was typed in it?
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionKind {
    Camera,
    Microphone,
    Location,
    Notifications,
    Clipboard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadState {
    Running,
    Done,
    Failed(String),
}

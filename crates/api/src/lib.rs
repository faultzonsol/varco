//! What an app and the engine say to each other, without the engine: an app's own
//! crates can be built and tried on this alone.
//!
//! - [`Command`]: app → engine (open a tab, resize, navigate, input).
//! - [`Event`]: engine → app (url, title, load state, history, cursor, and
//!   pick mode's [`Element`]s).
//! - [`Frame`]: engine → app, a tab's rendered page as BGRA pixels.
//! - [`keys`]: GPUI's key names to the W3C key/code values the engine takes.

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
    /// Servo starts every page light). macOS: WebKit follows the system by
    /// itself.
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
    /// its first page on. macOS: WebKit says false.
    Automated {
        tab: TabId,
    },
    /// The tab shows a window that a sandboxed page opened, and keeps its
    /// sandbox: `flags` are [`Event::OpenTab`]'s. Before
    /// [`Command::Open`]. Not on macOS, where WebKit's pages open none here.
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
    /// Run `script` in the page (an app or an agent that reads
    /// or uses it). Answered with [`Event::Evaluated`] under the same `id`.
    Eval {
        tab: TabId,
        id: u64,
        script: String,
    },
}

impl Command {
    /// The tab it is for.
    pub fn tab(&self) -> TabId {
        match self {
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
            | Command::SelectDone { tab, .. }
            | Command::DateDone { tab, .. }
            | Command::Color { tab, .. }
            | Command::FilesDone { tab, .. }
            | Command::Inspect { tab, .. }
            | Command::Automated { tab }
            | Command::Sandboxed { tab, .. }
            | Command::Eval { tab, .. } => *tab,
        }
    }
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
}

/// Engine → app.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The engine is up: commands sent so far are being served.
    Ready,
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
    /// The page's content process went down; the tab shows `reason`.
    Crashed {
        tab: TabId,
        reason: String,
    },
    /// The page asked for a new window (`target=_blank`, `window.open`):
    /// the app opens `url` in a new tab, in the same `sandbox` when it isn't
    /// 0 ([`Command::Sandboxed`]).
    OpenTab {
        tab: TabId,
        url: String,
        sandbox: u32,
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
        x: i32,
        y: i32,
        height: i32,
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


//! Start: every application beside the files used last, and one search over all there is. As high as
//! what is in it.

use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{Pressed, app_icon, icon, small, tool};
use varco_ui::{menu, theme::{Palette, size}};

use crate::{apps::{self, Program}, find::{self, File}};

pub const WIDTH: f32 = 560.;
/// The most it takes: then its lists scroll.
pub const HEIGHT: f32 = 640.;
/// The applications, with the files beside them where there is room for both.
const APPS: f32 = 212.;
const BOTH: f32 = 480.;
const LINE: f32 = 34.;
const FOUND: f32 = 38.;
const RECENT: usize = 6;

/// What Start asks of whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Close,
    /// Keep the application in the panel, or take it out.
    Pin(String),
    Lock,
    LogOut,
    Power(usize),
    /// The ways to leave the desktop, all of them.
    Leave,
    Screenshot,
}

/// What the session around it offers. All empty in a window on another desktop.
#[derive(Clone, Default)]
pub struct Session {
    pub pins: Option<Vec<String>>,
    pub lock: bool,
    pub log_out: bool,
    pub screenshot: bool,
    /// Name and icon of what the computer lets this person do.
    pub power: Vec<(&'static str, &'static str)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    App(usize),
    Sum(String),
    Setting(usize),
    Screenshot,
    File(File),
    Web(String),
}

pub struct Start {
    search: Entity<InputState>,
    apps: Vec<Program>,
    files: Vec<File>,
    recent: Vec<File>,
    hits: Vec<Hit>,
    /// How many of them are applications, with the recent files after them. 0 in a search.
    known: usize,
    /// The files stand beside the applications, not under them.
    beside: bool,
    chosen: usize,
    pressed: Pressed,
    error: Option<String>,
    home: PathBuf,
    user: String,
    session: Session,
    scroll: ScrollHandle,
    ask: Rc<dyn Fn(Ask, &mut Window, &mut App)>,
    palette: Rc<dyn Fn(&Window) -> Palette>,
    _subscriptions: Vec<Subscription>,
}

impl Start {
    /// `known` are the applications found the last time: they are there at once, and looked for again.
    pub fn new(
        known: Vec<Program>, session: Session, palette: impl Fn(&Window) -> Palette + 'static,
        ask: impl Fn(Ask, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search apps, files and settings, or type a sum"));
        search.update(cx, |input, cx| input.focus(window, cx));
        let typed = cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.refresh(true, cx),
            InputEvent::PressEnter { .. } => this.open(this.chosen, window, cx),
            _ => {}
        });
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let user = varco_preferences::person();
        let look = {
            let home = home.clone();
            cx.background_executor().spawn(async move {
                let files = find::files(&home);
                (apps::all(), find::recent(&files, RECENT), files)
            })
        };
        cx.spawn(async move |this, cx| {
            let (apps, recent, files) = look.await;
            let _ = this.update(cx, |this, cx| {
                // Keep what is chosen if this ends between an arrow and Enter.
                let chosen = this.hits.get(this.chosen).cloned().map(|hit| match hit { Hit::App(i) => Err(this.apps[i].id.clone()), other => Ok(other) });
                (this.apps, this.recent, this.files) = (apps, recent, files);
                this.refresh(false, cx);
                this.chosen = chosen.and_then(|chosen| this.hits.iter().position(|hit| match (&chosen, hit) {
                    (Err(id), Hit::App(i)) => this.apps[*i].id == *id,
                    (Ok(old), hit) => old == hit,
                    _ => false,
                })).unwrap_or(0);
            });
        }).detach();
        let mut this = Self {
            search, apps: if known.is_empty() { apps::own() } else { known }, files: Vec::new(), recent: Vec::new(), hits: Vec::new(), known: 0, beside: true, chosen: 0,
            pressed: Pressed::default(), error: None, home, user, session, scroll: ScrollHandle::new(), ask: Rc::new(ask), palette: Rc::new(palette),
            _subscriptions: vec![typed],
        };
        this.refresh(true, cx);
        this
    }

    pub fn apps(&self) -> &[Program] { &self.apps }

    fn refresh(&mut self, from_start: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        self.hits = hits(&self.apps, &self.files, &self.recent, &query, self.session.screenshot);
        self.known = if query.is_empty() { self.apps.len() } else { 0 };
        if from_start {
            self.chosen = 0;
            self.error = None;
            self.scroll.scroll_to_item(0);
        }
        cx.notify();
    }

    fn done(&mut self, result: std::io::Result<()>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.say(Ask::Close, window, cx),
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// After this update: the answer may close the window that holds this view.
    fn say(&self, what: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let ask = self.ask.clone();
        window.defer(cx, move |window, cx| ask(what, window, cx));
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hits.get(index).cloned() else { return };
        let result = match hit {
            Hit::App(i) => self.apps[i].open(),
            Hit::Sum(result) => {
                cx.write_to_clipboard(ClipboardItem::new_string(result));
                Ok(())
            }
            Hit::Setting(i) => settings(find::SETTINGS[i].1),
            Hit::Screenshot => return self.say(Ask::Screenshot, window, cx),
            Hit::File(file) => apps::open_path(&file.path),
            Hit::Web(words) => {
                let mut command = Command::new("varco");
                command.arg(words);
                apps::start(command)
            }
        };
        self.done(result, window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if menu::is_open(window, cx) { return }
        if !self.pressed.here(event) { return cx.stop_propagation() }
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let writing = self.search.read(cx).focus_handle(cx).is_focused(window);
        match key {
            "escape" if !self.search.read(cx).value().is_empty() => self.clear(window, cx),
            "escape" => self.say(Ask::Close, window, cx),
            "tab" => if mods.shift { window.focus_prev(cx) } else { window.focus_next(cx) },
            "p" if mods.control => self.pin(self.chosen, window, cx),
            _ if !writing || mods.modified() => return,
            _ => match step(key, self.chosen, self.known, self.hits.len(), self.beside) {
                Some(next) => {
                    self.chosen = next;
                    // Under the applications the files come after a title.
                    if !self.beside || next < self.known || self.known == 0 { self.scroll.scroll_to_item(next + usize::from(self.known > 0 && next >= self.known)); }
                }
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        // set_value is programmatic and does not send InputEvent::Change.
        self.refresh(true, cx);
    }

    fn pin(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Hit::App(app)) = self.hits.get(index) else { return };
        let Some(pins) = &mut self.session.pins else { return };
        let id = self.apps[*app].id.clone();
        if pins.contains(&id) { pins.retain(|pin| *pin != id) } else { pins.push(id.clone()) }
        self.say(Ask::Pin(id), window, cx);
        cx.notify();
    }

    fn picture(app: &Program, size: f32) -> AnyElement {
        match &app.picture {
            Some(path) => img(path.clone()).flex_none().size(px(size)).object_fit(ObjectFit::Contain).into_any_element(),
            None => app_icon(&app.id, size).into_any_element(),
        }
    }

    fn line(&self, index: usize, high: f32, cx: &Context<Self>, p: &Palette) -> Stateful<Div> {
        let id: ElementId = ("hit", index).into();
        // Chosen with the arrows from the search: a stop of the Tab key for each would be one too many.
        div().id(id).role(Role::Button).aria_selected(self.chosen == index).flex().flex_none().items_center().gap(px(12.)).h(px(high)).px(px(10.)).rounded(px(size::RADIUS))
            .map(|el| if self.chosen == index { el.bg(p.selected) } else { let hover = p.hover; el.hover(move |s| s.bg(hover)) })
            .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx)))
    }

    fn app(&self, index: usize, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let app = &self.apps[index];
        self.right(self.line(index, LINE, cx, p).aria_label(app.name.clone()), index, cx).child(Self::picture(app, 20.)).child(div().flex_1().min_w_0().truncate().child(app.name.clone())).into_any_element()
    }

    fn file(&self, index: usize, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let Hit::File(file) = &self.hits[index] else { return div().into_any_element() };
        self.line(index, LINE, cx, p).aria_label(file.name.clone()).child(icon(picture_of(file), 16., p.muted)).child(div().flex_1().min_w_0().truncate().child(file.name.clone()))
            .child(div().flex_none().max_w(px(120.)).truncate().text_size(px(size::SMALL)).text_color(p.muted).child(self.folder(file))).into_any_element()
    }

    /// The name of the folder a file is in.
    fn folder(&self, file: &File) -> String {
        file.path.parent().map(|dir| if dir == self.home { "Home".into() } else { dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default() }).unwrap_or_default()
    }

    fn found(&self, index: usize, query: &str, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let chosen = self.chosen == index;
        let glyph = |name: &str| icon(name, 16., p.muted).into_any_element();
        let (picture, name, note, kind): (AnyElement, String, String, &str) = match &self.hits[index] {
            Hit::App(i) => (Self::picture(&self.apps[*i], 20.), self.apps[*i].name.clone(), String::new(), "App"),
            Hit::Sum(result) => (glyph("calculator"), format!("= {result}"), String::new(), if chosen { "Enter to copy" } else { "Sum" }),
            Hit::Setting(i) => (app_icon("varco-settings", 20.).into_any_element(), find::SETTINGS[*i].0.into(), "Settings".into(), "Settings"),
            Hit::Screenshot => (glyph("camera"), "Take a screenshot".into(), String::new(), if chosen { "Enter" } else { "Print" }),
            Hit::File(file) => (glyph(picture_of(file)), file.name.clone(), self.folder(file), if file.folder { "Folder" } else { "File" }),
            Hit::Web(words) => (glyph("search"), format!("Look up “{words}”"), String::new(), "Web"),
        };
        let kind = if chosen && !kind.starts_with("Enter") { "Enter" } else { kind };
        // What was typed stands out in the name. The last line is all of it.
        let typed = found_in(&name, query).filter(|_| !matches!(self.hits[index], Hit::Web(_))).map(|range| (range, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
        let line = self.line(index, FOUND, cx, p).aria_label(name.clone());
        let line = if matches!(self.hits[index], Hit::App(_)) { self.right(line, index, cx) } else { line };
        line.child(div().flex().flex_none().justify_center().w(px(20.)).child(picture))
            .child(div().flex_1().min_w_0().flex().gap(px(6.)).child(div().min_w_0().truncate().child(StyledText::new(name).with_highlights(typed)))
                .when(!note.is_empty(), |el| el.child(div().flex_none().max_w(px(160.)).truncate().text_color(p.muted).child(note))))
            .child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(kind))
            .into_any_element()
    }

    fn right(&self, line: Stateful<Div>, index: usize, cx: &Context<Self>) -> Stateful<Div> {
        let this = cx.weak_entity();
        line.on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
            let Some(Hit::App(app)) = view.hits.get(index) else { return };
            let kept = view.session.pins.as_ref().map(|pins| pins.contains(&view.apps[*app].id));
            let (open, pin) = (this.clone(), this.clone());
            let mut rows = vec![Some(menu::row("external-link", "Open", "Enter", move |window, cx| { let _ = open.update(cx, |this, cx| this.open(index, window, cx)); }))];
            if let Some(kept) = kept {
                let (glyph, words) = if kept { ("pin-off", "Remove from the panel") } else { ("pin", "Keep in the panel") };
                rows.push(Some(menu::row(glyph, words, "Ctrl+P", move |window, cx| { let _ = pin.update(cx, |this, cx| this.pin(index, window, cx)); })));
            }
            view.chosen = index;
            menu::show(rows, event.position, window, cx);
            cx.stop_propagation();
            cx.notify();
        }))
    }

    fn footer(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let error = self.error.clone();
        div().flex().flex_none().items_center().h(px(44.)).pl(px(18.)).pr(px(8.)).border_t_1().border_color(p.line)
            .child(div().flex_1().min_w_0().truncate().when(error.is_some(), |el| el.text_color(p.danger)).child(error.unwrap_or_else(|| self.user.clone())))
            .when(self.session.pins.is_some(), |bar| bar.child(tool("settings", "settings", "Settings  Super+I", true, p)
                .on_click(cx.listener(|this, _, window, cx| this.done(settings(""), window, cx)))))
            .when(self.session.lock, |bar| bar.child(tool("lock", "lock", "Lock the screen  Super+L", true, p)
                .on_click(cx.listener(|this, _, window, cx| this.say(Ask::Lock, window, cx)))))
            .when(self.session.log_out || !self.session.power.is_empty(), |bar| bar.child(tool("power", "power", "Log out or shut down  Super+Shift+E", true, p)
                .on_click(cx.listener(|this, _, window, cx| this.say(Ask::Leave, window, cx)))))
    }
}

/// Where `query` is in `name`, whatever the case of the letters.
fn found_in(name: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let small = name.to_lowercase();
    let at = small.find(&query.to_lowercase()).filter(|_| !query.is_empty())?;
    // A letter that changes its length would move what follows.
    let end = at + query.to_lowercase().len();
    (small.len() == name.len() && name.is_char_boundary(at) && name.is_char_boundary(end)).then_some(at..end)
}

/// Opens Settings on a page. An empty name is where it was left.
pub fn settings(page: &str) -> std::io::Result<()> {
    let mut command = Command::new("varco-settings");
    if !page.is_empty() { command.arg(page); }
    apps::start(command)
}

fn picture_of(file: &File) -> &'static str { if file.folder { "folder" } else { glyph_of(&file.name) } }

/// The line icon of a file by the ending of its name.
pub fn glyph_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff") => "image",
        Some("mp3" | "ogg" | "oga" | "flac" | "wav" | "m4a" | "aac" | "opus") => "music",
        Some("mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi") => "video",
        Some("zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z") => "file-archive",
        Some("csv" | "tsv" | "ods" | "xlsx") => "table",
        Some("md" | "ipynb") => "notebook-pen",
        Some("pdf") => "book-open",
        Some("txt" | "doc" | "docx" | "odt" | "log") => "file-text",
        _ => "file",
    }
}

fn hits(apps: &[Program], files: &[File], recent: &[File], query: &str, screenshot: bool) -> Vec<Hit> {
    if query.is_empty() {
        return (0..apps.len()).map(Hit::App).chain(recent.iter().cloned().map(Hit::File)).collect();
    }
    let mut hits: Vec<_> = apps::matching(apps, query).into_iter().take(6).map(Hit::App).collect();
    let words: Vec<_> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    if query.chars().count() > 1 && apps.iter().any(|app| app.id == "varco-settings") {
        hits.extend(find::SETTINGS.iter().enumerate()
            .filter(|(_, (name, _, more))| words.iter().all(|word| name.to_lowercase().contains(word.as_str()) || more.split(' ').any(|known| known.starts_with(word.as_str()))))
            .take(3).map(|(i, _)| Hit::Setting(i)));
    }
    // A page of that name goes before an application that only has the word among its keywords.
    let start = query.to_lowercase();
    hits.sort_by_key(|hit| match hit {
        Hit::App(i) => !apps[*i].name.to_lowercase().starts_with(&start),
        Hit::Setting(i) => !find::SETTINGS[*i].0.to_lowercase().starts_with(&start),
        _ => true,
    });
    if screenshot && query.chars().count() > 2 && words.iter().all(|word| ["take", "a", "screenshot", "screen", "picture", "capture", "print"].iter().any(|known| known.starts_with(word.as_str()))) {
        hits.push(Hit::Screenshot);
    }
    if let Some(sum) = find::sum(query) { hits.insert(0, Hit::Sum(sum)); }
    hits.extend(find::named(files, query, 6).into_iter().map(Hit::File));
    if apps.iter().any(|app| app.id == "varco") { hits.push(Hit::Web(query.to_owned())); }
    hits
}

/// Where an arrow leads among `known` applications and the files `beside` them, or in one list.
fn step(key: &str, at: usize, known: usize, all: usize, beside: bool) -> Option<usize> {
    if all == 0 { return None }
    let two = beside && known > 0 && known < all;
    // The column it is in.
    let (first, end) = match at { _ if !two => (0, all), _ if at < known => (0, known), _ => (known, all) };
    Some(match key {
        "up" => if at == first { end - 1 } else { at - 1 },
        "down" => if at + 1 == end { first } else { at + 1 },
        // The files begin a line lower, under their title.
        "right" if two && at < known => (known + at.saturating_sub(1)).min(all - 1),
        "left" if two && at >= known => (at - known + 1).min(known - 1),
        "home" if known > 0 => 0,
        "end" if known > 0 => all - 1,
        _ => return None,
    })
}

impl Render for Start {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = (self.palette)(window);
        varco_ui::theme::apply(&p, cx);
        let query = self.search.read(cx).value().trim().to_owned();
        let writing = !self.search.read(cx).value().is_empty();
        self.beside = f32::from(window.viewport_size().width) >= BOTH;
        let title = || div().flex_none().h(px(LINE)).px(px(10.)).flex().items_center().text_size(px(size::SMALL)).text_color(p.muted).child("Recent files");
        let column = |id: &'static str| div().id(id).min_h_0().overflow_y_scroll().flex().flex_col().p(px(8.));
        let files = (self.known > 0 && self.hits.len() > self.known).then(|| (self.known..self.hits.len()).map(|index| self.file(index, &p, cx)).collect::<Vec<_>>());
        let apps = (0..self.known).map(|index| self.app(index, &p, cx)).collect::<Vec<_>>();
        let body = match files {
            _ if self.known == 0 => column("hits").track_scroll(&self.scroll).children((0..self.hits.len()).map(|index| self.found(index, &query, &p, cx)))
                .when(self.hits.is_empty(), |el| el.child(div().flex().items_center().justify_center().h(px(76.)).text_color(p.muted).child("Nothing with that name"))).into_any_element(),
            Some(files) if self.beside => div().flex().min_h_0()
                .child(column("apps").flex_none().w(px(APPS + 16.)).track_scroll(&self.scroll).children(apps))
                .child(column("files").flex_1().min_w_0().child(title()).children(files)).into_any_element(),
            files => column("apps").track_scroll(&self.scroll).children(apps).when_some(files, |el, files| el.child(title()).children(files)).into_any_element(),
        };
        div().id("start").w_full().flex_grow_1().flex_shrink_1().min_h_0().overflow_hidden().flex().flex_col()
            .capture_key_down(cx.listener(Self::key))
            .text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .child(div().flex().flex_none().items_center().gap(px(4.)).h(px(48.)).pl(px(18.)).pr(px(8.)).border_b_1().border_color(p.line)
                .child(icon("search", 16., p.muted)).child(Input::new(&self.search).appearance(false).text_size(px(size::TEXT)))
                .when(writing, |el| el.child(small("clear", "x", "Clear the search  Esc", &p).on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))))))
            .child(div().flex().flex_col().flex_grow_1().flex_shrink_1().min_h_0().child(body))
            .child(self.footer(&p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{File, Hit, apps, found_in, hits, step};

    #[test]
    fn arrows_walk_both_columns_and_the_results() {
        // Seven applications beside three files.
        let go = |key, at| step(key, at, 7, 10, true).unwrap();
        assert_eq!((go("down", 0), go("down", 6), go("up", 0)), (1, 0, 6));
        assert_eq!((go("right", 0), go("right", 1), go("right", 6)), (7, 7, 9));
        assert_eq!((go("down", 9), go("up", 7), go("left", 7), go("left", 9)), (7, 9, 1, 3));
        assert_eq!((go("home", 8), go("end", 0)), (0, 9));
        // One under the other.
        assert_eq!((step("down", 6, 7, 10, false), step("down", 9, 7, 10, false), step("right", 6, 7, 10, false)), (Some(7), Some(0), None));
        // In a search the side arrows belong to the text.
        assert_eq!((step("left", 0, 0, 3, true), step("home", 2, 0, 3, true)), (None, None));
        assert_eq!((step("down", 2, 0, 3, true), step("down", 0, 0, 0, true)), (Some(0), None));
    }

    #[test]
    fn what_was_typed_is_marked_in_the_name() {
        assert_eq!(found_in("South wall.jpg", "so"), Some(0..2));
        assert_eq!(found_in("The Città map", "CITTÀ"), Some(4..10));
        assert_eq!((found_in("Sound", ""), found_in("Sound", "x"), found_in("İstanbul", "stan")), (None, None, None));
    }

    #[test]
    fn a_search_brings_together_apps_settings_files_and_the_web() {
        let apps = apps::tests::own();
        let file = File { path: "/home/a/sound of rain.txt".into(), name: "sound of rain.txt".into(), changed: std::time::UNIX_EPOCH, folder: false };
        let found = hits(&apps, std::slice::from_ref(&file), &[], "sound", true);
        let sound = crate::find::SETTINGS.iter().position(|(_, page, _)| *page == "sound").unwrap();
        assert!(found[0] == Hit::Setting(sound) && found.contains(&Hit::File(file)));
        assert_eq!(found.last(), Some(&Hit::Web("sound".into())));
        assert_eq!(hits(&apps, &[], &[], "2*21", true)[0], Hit::Sum("42".into()));
        assert_eq!(hits(&apps, &[], &[], "", true).len(), apps.len());
        assert!(matches!(hits(&apps, &[], &[], "files", true)[0], Hit::App(1)));
        assert_eq!(hits(&apps, &[], &[], "screensh", true)[0], Hit::Screenshot);
        assert!(!hits(&apps, &[], &[], "screensh", false).contains(&Hit::Screenshot));
    }
}

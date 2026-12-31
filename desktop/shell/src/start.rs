//! Start: every application, the files used last, and one search over all there is.

use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{Pressed, app_icon, field, icon, key, menu_row, panel, reachable, rule, small, tool};
use varco_ui::theme::{Palette, size};

use crate::{apps::{self, Program}, find::{self, File}};

const COLUMNS: usize = 5;
const TILE: f32 = 94.;
pub const WIDTH: f32 = 580.;
pub const HEIGHT: f32 = 600.;

/// What Start asks of whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Close,
    /// Keep the application in the panel, or take it out.
    Pin(String),
    Lock,
    LogOut,
    Power(usize),
}

/// What the session around it offers. All empty in a window on another desktop.
#[derive(Clone, Default)]
pub struct Session {
    pub pins: Option<Vec<String>>,
    pub lock: bool,
    pub log_out: bool,
    /// Name and icon of what the computer lets this person do.
    pub power: Vec<(&'static str, &'static str)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    App(usize),
    Sum(String),
    Setting(usize),
    File(File),
    Web(String),
}

pub struct Start {
    search: Entity<InputState>,
    apps: Vec<Program>,
    files: Vec<File>,
    recent: Vec<File>,
    hits: Vec<Hit>,
    /// How many of them are tiles.
    tiles: usize,
    chosen: usize,
    menu: Option<(usize, Point<Pixels>)>,
    leaving: bool,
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
        let user = std::env::var("USER").ok().filter(|name| !name.trim().is_empty())
            .or_else(|| home.file_name()?.to_str().map(str::to_owned)).unwrap_or_else(|| "Varco".into());
        let look = {
            let home = home.clone();
            cx.background_executor().spawn(async move {
                let files = find::files(&home);
                (apps::all(), find::recent(&files, 4), files)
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
            search, apps: if known.is_empty() { apps::own() } else { known }, files: Vec::new(), recent: Vec::new(), hits: Vec::new(), tiles: 0, chosen: 0,
            menu: None, leaving: false, pressed: Pressed::default(), error: None, home, user, session, scroll: ScrollHandle::new(), ask: Rc::new(ask), palette: Rc::new(palette),
            _subscriptions: vec![typed],
        };
        this.refresh(true, cx);
        this
    }

    pub fn apps(&self) -> &[Program] { &self.apps }

    fn refresh(&mut self, from_start: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        self.hits = hits(&self.apps, &self.files, &self.recent, &query);
        self.tiles = if query.is_empty() { self.apps.len() } else { 0 };
        self.menu = None;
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
        if !self.pressed.here(event) { return cx.stop_propagation() }
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let writing = self.search.read(cx).focus_handle(cx).is_focused(window);
        match key {
            "escape" if self.menu.is_some() || self.leaving => {
                self.menu = None;
                self.leaving = false;
            }
            "escape" if !self.search.read(cx).value().is_empty() => self.clear(window, cx),
            "escape" => self.say(Ask::Close, window, cx),
            "tab" => if mods.shift { window.focus_prev(cx) } else { window.focus_next(cx) },
            "p" if mods.control => self.pin(self.chosen, window, cx),
            _ if !writing || mods.modified() => return,
            _ => match step(key, self.chosen, self.tiles, self.hits.len()) {
                Some(next) => {
                    self.chosen = next;
                    self.menu = None;
                    // The tiles are rows of the scrolled column, then come a title and the list.
                    let row = if next < self.tiles { next / COLUMNS } else { self.tiles.div_ceil(COLUMNS) + usize::from(self.tiles > 0) + next - self.tiles };
                    self.scroll.scroll_to_item(row);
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
        self.menu = None;
        self.say(Ask::Pin(id), window, cx);
        cx.notify();
    }

    fn picture(app: &Program, size: f32) -> AnyElement {
        match &app.picture {
            Some(path) => img(path.clone()).flex_none().size(px(size)).object_fit(ObjectFit::Contain).into_any_element(),
            None => app_icon(&app.id, size).into_any_element(),
        }
    }

    fn tile(&self, index: usize, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let Some(Hit::App(app)) = self.hits.get(index) else { return div().flex_1().px(px(4.)).into_any_element() };
        let app = &self.apps[*app];
        let chosen = self.chosen == index;
        let hover = p.hover;
        div().id(("app", index)).role(Role::Button).aria_label(app.name.clone())
            .flex_1().min_w_0().h(px(TILE)).flex().flex_col().items_center().justify_center().gap(px(8.)).px(px(4.))
            .rounded(px(size::FLOAT)).text_size(px(12.5))
            .map(|el| if chosen { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) })
            .child(Self::picture(app, 44.))
            .child(div().w_full().truncate().text_center().child(app.name.clone()))
            .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                (this.chosen, this.menu) = (index, Some((index, event.position)));
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    fn row(&self, index: usize, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let chosen = self.chosen == index;
        let hover = p.hover;
        let glyph = |name: &str| div().flex().flex_none().items_center().justify_center().size(px(28.)).rounded(px(size::RADIUS)).bg(p.hover)
            .child(icon(name, 16., p.muted)).into_any_element();
        let (picture, name, note, does): (AnyElement, String, String, &str) = match &self.hits[index] {
            Hit::App(i) => (Self::picture(&self.apps[*i], 28.), self.apps[*i].name.clone(), "App".into(), "Open"),
            Hit::Sum(result) => (glyph("calculator"), format!("= {result}"), "Sum".into(), "Copy"),
            Hit::Setting(i) => (glyph("settings"), find::SETTINGS[*i].0.into(), "Settings".into(), "Open"),
            Hit::File(file) => (glyph(if file.folder { "folder" } else { picture_of(&file.name) }), file.name.clone(),
                file.path.parent().map(|dir| find::place(dir, &self.home)).unwrap_or_default(), "Open"),
            Hit::Web(words) => (glyph("globe"), format!("Look up “{words}”"), "Web".into(), "Open"),
        };
        div().id(("hit", index)).role(Role::Button).aria_label(name.clone())
            .flex().flex_none().items_center().gap(px(12.)).h(px(42.)).px(px(10.)).rounded(px(size::RADIUS))
            .map(|el| if chosen { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) })
            .child(picture)
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().max_w(px(220.)).truncate().text_size(px(size::SMALL)).text_color(p.muted).child(note))
            .when(chosen, |row| row.child(key(does, p)))
            .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx)))
            .into_any_element()
    }

    fn footer(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let bar = div().flex().flex_none().items_center().gap(px(4.)).h(px(56.)).px(px(16.)).border_t_1().border_color(p.line).bg(p.side).rounded_b(px(size::FLOAT - 1.));
        let act = |id: &'static str, glyph: &'static str, name: &'static str, what: Ask| {
            let hover = p.hover;
            reachable(div().id(id).role(Role::Button).aria_label(name).flex().items_center().gap(px(7.)).h(px(size::CONTROL)).px(px(10.)).rounded(px(size::RADIUS))
                .hover(move |s| s.bg(hover)).child(icon(glyph, 16., p.muted)).child(name), p)
                .on_click(cx.listener(move |this, _, window, cx| this.say(what.clone(), window, cx)))
        };
        if self.leaving {
            return bar.text_size(px(13.))
                .child(tool("stay", "arrow-left", "Back", true, p).on_click(cx.listener(|this, _, _, cx| { this.leaving = false; cx.notify(); })))
                .child(div().flex_1())
                .when(self.session.log_out, |bar| bar.child(act("log-out", "log-out", "Log out", Ask::LogOut)))
                .children(self.session.power.iter().enumerate().map(|(i, (name, glyph))| act(name, glyph, name, Ask::Power(i))));
        }
        let initial = self.user.chars().next().unwrap_or('V').to_uppercase().to_string();
        let error = self.error.clone();
        bar.child(div().flex().flex_none().items_center().justify_center().size(px(28.)).rounded_full().bg(p.selected).text_color(p.accent)
                .text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(initial))
            .child(div().flex_1().min_w_0().truncate().pl(px(8.)).text_size(px(13.))
                .when(error.is_some(), |el| el.text_color(p.danger)).child(error.unwrap_or_else(|| self.user.clone())))
            .when(self.session.pins.is_some(), |bar| bar.child(tool("settings", "settings", "Settings", true, p)
                .on_click(cx.listener(|this, _, window, cx| this.done(settings(""), window, cx)))))
            .when(self.session.lock, |bar| bar.child(tool("lock", "lock", "Lock the screen", true, p)
                .on_click(cx.listener(|this, _, window, cx| this.say(Ask::Lock, window, cx)))))
            .when(self.session.log_out || !self.session.power.is_empty(), |bar| bar.child(tool("power", "power", "Log out or shut down", true, p)
                .on_click(cx.listener(|this, _, _, cx| { this.leaving = true; cx.notify(); }))))
    }

    fn menu(&self, index: usize, at: Point<Pixels>, p: &Palette, cx: &Context<Self>) -> Option<impl IntoElement> {
        let Hit::App(app) = self.hits.get(index)? else { return None };
        let id = &self.apps[*app].id;
        let pinned = self.session.pins.as_ref().map(|pins| pins.contains(id));
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(
            panel(p).w(px(260.)).p(px(5.))
                .child(menu_row("menu-open", Some("external-link"), "Open", "Enter", p)
                    .on_click(cx.listener(move |this, _, window, cx| this.open(index, window, cx))))
                .when_some(pinned, |menu, pinned| menu.child(rule(p)).child(
                    menu_row("menu-pin", Some(if pinned { "pin-off" } else { "pin" }), if pinned { "Remove from the panel" } else { "Keep in the panel" }, "Ctrl+P", p)
                        .on_click(cx.listener(move |this, _, window, cx| this.pin(index, window, cx)))))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| { this.menu = None; cx.notify(); })),
        )).with_priority(1))
    }
}

/// Opens Settings on a page. An empty name is where it was left.
pub fn settings(page: &str) -> std::io::Result<()> {
    let mut command = Command::new("varco-settings");
    if !page.is_empty() { command.arg(page); }
    apps::start(command)
}

fn picture_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tiff") => "image",
        Some("mp3" | "ogg" | "flac" | "wav" | "m4a" | "opus") => "music",
        Some("mp4" | "webm" | "mkv" | "mov" | "avi") => "video",
        Some("txt" | "md" | "pdf" | "csv") => "file-text",
        _ => "file",
    }
}

fn hits(apps: &[Program], files: &[File], recent: &[File], query: &str) -> Vec<Hit> {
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
    if let Some(sum) = find::sum(query) { hits.insert(0, Hit::Sum(sum)); }
    hits.extend(find::named(files, query, 6).into_iter().map(Hit::File));
    if apps.iter().any(|app| app.id == "varco") { hits.push(Hit::Web(query.to_owned())); }
    hits
}

/// Where an arrow leads among `tiles` in rows, then the lines of the list.
fn step(key: &str, at: usize, tiles: usize, all: usize) -> Option<usize> {
    if all == 0 { return None }
    let next = match key {
        "left" if at < tiles => at.checked_sub(1).unwrap_or(all - 1),
        "right" if at < tiles => at + 1,
        "up" if at < tiles => at.checked_sub(COLUMNS).unwrap_or(all - 1),
        "up" if at == tiles && tiles > 0 => (tiles - 1) / COLUMNS * COLUMNS,
        "up" => at.checked_sub(1).unwrap_or(all - 1),
        // From a full row over a short one, to the end of the short one.
        "down" if at < tiles && at / COLUMNS < (tiles - 1) / COLUMNS => (at + COLUMNS).min(tiles - 1),
        "down" if at < tiles => tiles,
        "down" => at + 1,
        "home" => 0,
        "end" => all - 1,
        _ => return None,
    };
    Some(next % all)
}

impl Render for Start {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = (self.palette)(window);
        varco_ui::theme::apply(&p, cx);
        let writing = !self.search.read(cx).value().is_empty();
        let title = |text: &'static str| div().flex_none().px(px(10.)).pt(px(14.)).pb(px(6.)).text_size(px(size::SMALL)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(text);
        let mut lines: Vec<AnyElement> = (0..self.tiles.div_ceil(COLUMNS))
            .map(|row| div().flex().flex_none().gap(px(4.)).pb(px(4.)).children((0..COLUMNS).map(|column| self.tile(row * COLUMNS + column, &p, cx))).into_any_element())
            .collect();
        if self.tiles > 0 && self.hits.len() > self.tiles { lines.push(title("Recent files").into_any_element()); }
        lines.extend((self.tiles..self.hits.len()).map(|index| self.row(index, &p, cx)));
        let nothing = self.hits.is_empty();
        div().id("start").size_full().overflow_hidden().flex().flex_col().relative()
            .capture_key_down(cx.listener(Self::key))
            .text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .child(div().flex_none().p(px(16.)).pb(px(10.)).child(
                field(&self.search, Some("search"), true, &p).h(px(42.)).pl(px(13.)).pr(px(8.)).rounded(px(size::FLOAT))
                    .when(writing, |el| el.child(small("clear", "x", "Clear the search", &p).on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)))))))
            .child(div().id("hits").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().px(px(16.)).pb(px(12.))
                .children(lines)
                .when(nothing, |el| el.child(div().flex().flex_col().items_center().gap(px(10.)).pt(px(90.)).text_color(p.muted)
                    .child(icon("search", 26., p.faint)).child("Nothing with that name"))))
            .child(self.footer(&p, cx))
            .children(self.menu.and_then(|(index, at)| self.menu(index, at, &p, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::{File, Hit, apps, hits, step};

    #[test]
    fn arrows_walk_the_tiles_and_the_list_below() {
        // Seven tiles in rows of five, three files.
        let go = |key, at| step(key, at, 7, 10).unwrap();
        assert_eq!(go("right", 4), 5);
        assert_eq!(go("down", 1), 6);
        assert_eq!(go("down", 4), 6);
        assert_eq!(go("down", 6), 7);
        assert_eq!(go("up", 7), 5);
        assert_eq!(go("up", 6), 1);
        assert_eq!(go("up", 2), 9);
        assert_eq!(go("down", 9), 0);
        assert_eq!(go("left", 0), 9);
        // In a search the side arrows belong to the text.
        assert_eq!(step("left", 0, 0, 3), None);
        assert_eq!(step("down", 2, 0, 3), Some(0));
        assert_eq!(step("down", 0, 0, 0), None);
    }

    #[test]
    fn a_search_brings_together_apps_settings_files_and_the_web() {
        let apps = apps::tests::own();
        let file = File { path: "/home/a/sound of rain.txt".into(), name: "sound of rain.txt".into(), changed: std::time::UNIX_EPOCH, folder: false };
        let found = hits(&apps, std::slice::from_ref(&file), &[], "sound");
        assert!(found[0] == Hit::Setting(3) && found.contains(&Hit::File(file)));
        assert_eq!(found.last(), Some(&Hit::Web("sound".into())));
        assert_eq!(hits(&apps, &[], &[], "2*21")[0], Hit::Sum("42".into()));
        assert_eq!(hits(&apps, &[], &[], "").len(), apps.len());
        assert!(matches!(hits(&apps, &[], &[], "files")[0], Hit::App(1)));
    }
}

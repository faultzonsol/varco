use std::{path::PathBuf, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{self as config, Preferences};
use varco_shell::{apps::{self, Program}, find::SETTINGS};
use varco_system::{bluetooth::{self, Bluetooth, Code, Device}, network::{self, Network, Spot}, sound::{self, Sound}};
use varco_ui::controls::{FOOT, Tone, banner, button, danger, dialog, field, foot, foot_action, side, side_over, side_row, small, spinner, tool};
use varco_ui::menu;
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;
use varco_windows::Session;

use crate::{about::About, before::Before};

const GLYPHS: [&str; 9] = ["palette", "panel-bottom", "bell", "volume-2", "wifi", "bluetooth", "lock", "keyboard", "info"];

/// What the open page shows of the computer, read again while it is open.
#[derive(Default)]
pub struct Seen {
    pub sound: Sound,
    pub network: Network,
    pub spots: Vec<Spot>,
    pub bluetooth: Option<Bluetooth>,
    pub about: Option<About>,
    pub pictures: Vec<PathBuf>,
    pub apps: Vec<Program>,
}

/// What was just done, at the foot of the window for a while.
struct Done {
    text: String,
    /// The apps that were in the panel, where one was taken away.
    before: Option<Vec<String>>,
    _end: Task<()>,
}

/// Dropping it gives the pairing up.
pub struct Pairing {
    pub device: Device,
    /// What it wants from the person. Nothing while it is thinking.
    pub wants: Option<Code>,
    pub answer: async_channel::Sender<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Inner { Notes, Before }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Question { Reset, Remove }

pub struct Settings {
    pub page: &'static str,
    pub prefs: Preferences,
    pub seen: Seen,
    /// Whether the page was read once: before, nothing is said to be missing.
    pub ready: bool,
    /// It is taking long: a service of the system answers late.
    late: bool,
    /// The network or the device something is being done with.
    pub busy: Option<String>,
    /// The network whose password is asked.
    pub asked: Option<Spot>,
    pub secret: Entity<InputState>,
    /// The password of now, where changing it wants that.
    pub old: Entity<InputState>,
    pub again: Entity<InputState>,
    /// Whether the password of the lock screen is being changed.
    pub changing: bool,
    /// What is open over the page About.
    pub inner: Option<Inner>,
    /// The system that was on the disk before this one.
    pub before: Before,
    /// The question before something that cannot be undone, and its two buttons.
    asking: Option<(Question, Subscription)>,
    answers: [FocusHandle; 2],
    /// The device that is being paired.
    pub pairing: Option<Pairing>,
    pub code: Entity<InputState>,
    /// The column of the pages is open over a narrow window.
    column: bool,
    /// The page: its width, for what goes in columns, and the height a page with nothing in it takes.
    pub wide: f32,
    pub high: f32,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    /// The row of the page that is brought in sight.
    pub row: ScrollAnchor,
    pub message: Option<(Tone, String)>,
    done: Option<Done>,
    search: Entity<InputState>,
    reading: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

fn page(name: &str) -> &'static str { SETTINGS.iter().map(|(_, page, _)| *page).find(|page| *page == name).unwrap_or(SETTINGS[0].1) }

fn read(page: &str) -> Seen {
    let mut seen = Seen::default();
    match page {
        "sound" => seen.sound = sound::read(),
        "network" => { seen.network = network::read(); if seen.network.wifi == Some(true) { seen.spots = network::spots(); } }
        "bluetooth" => seen.bluetooth = bluetooth::read(),
        "about" => seen.about = Some(About::read()),
        "appearance" => seen.pictures = crate::pages::pictures(),
        "panel" => seen.apps = apps::all(),
        _ => {}
    }
    seen
}

impl Settings {
    fn new(first: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let hidden = |words: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(words).masked(true));
        let (secret, again, old) = (hidden("Password", window, cx), hidden("The same again", window, cx), hidden("Password of now", window, cx));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Code"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && let Some((_, page, _)) = this.found(cx).first() { this.open(page, cx); this.column = false; }
                cx.notify();
            }),
            cx.subscribe_in(&secret, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
            cx.subscribe_in(&again, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
            cx.subscribe_in(&old, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
            cx.subscribe_in(&code, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        ];
        let (prefs, message) = match config::path().and_then(|path| Preferences::load(&path)) {
            Ok(prefs) => (prefs, None),
            Err(error) => (Preferences::default(), Some((Tone::Bad, format!("The settings file cannot be read: {error}")))),
        };
        let scroll = ScrollHandle::new();
        let mut this = Self {
            row: ScrollAnchor::for_handle(scroll.clone()), scroll,
            column: false, wide: 0., high: 0., focus: cx.focus_handle(), changing: false, inner: None, before: Before::default(), asking: None, answers: [cx.focus_handle(), cx.focus_handle()], done: None,
            page: "", prefs, seen: Seen::default(), ready: false, late: false, busy: None, asked: None, secret, old, again, pairing: None, code, message, search, reading: None, _subscriptions: subscriptions,
        };
        let message = this.message.take();
        this.open_named(first, cx);
        this.message = message;
        this
    }

    fn found(&self, cx: &App) -> Vec<&'static (&'static str, &'static str, &'static str)> {
        let query = self.search.read(cx).value().to_lowercase();
        let mut found: Vec<_> = SETTINGS.iter().filter(|(name, _, words)| query.split_whitespace().all(|word| name.to_lowercase().contains(word) || words.split(' ').any(|known| known.starts_with(word)))).collect();
        // Before the others the page that has the word in its name.
        found.sort_by_key(|(name, ..)| !name.to_lowercase().contains(query.trim()));
        found
    }

    /// A page by its name, or what opens over one.
    fn open_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let before = name == "before";
        self.open(if before { "about" } else { page(name) }, cx);
        if before && varco_setup::before().is_some() {
            self.inner = Some(Inner::Before);
            self.look_before(cx);
        }
    }

    pub fn open(&mut self, page: &'static str, cx: &mut Context<Self>) {
        if self.page == page { return }
        if self.page == "bluetooth" && let Some(seen) = self.seen.bluetooth.take().filter(|seen| seen.searching) {
            cx.background_executor().spawn(async move { let _ = seen.search(false); }).detach();
        }
        self.give_up(cx);
        (self.page, self.ready, self.late, self.busy, self.asked, self.message, self.changing, self.inner) = (page, false, false, None, None, None, false, None);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.look(cx);
        cx.notify();
    }

    /// Opens something over the page, or goes back from it. The button that was pressed is gone.
    pub fn show(&mut self, inner: Option<Inner>, window: &mut Window, cx: &mut Context<Self>) {
        self.inner = inner;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Reads the page now and every few seconds. A new call takes the place of the one before.
    fn look(&mut self, cx: &mut Context<Self>) {
        let page = self.page;
        if !self.ready {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                let _ = this.update(cx, |this, cx| if this.page == page && !this.ready { this.late = true; cx.notify(); });
            }).detach();
        }
        self.reading = Some(cx.spawn(async move |this, cx| {
            if page == "network" { cx.background_executor().spawn(async { network::scan() }).detach(); }
            loop {
                let seen = cx.background_executor().spawn(async move { read(page) }).await;
                let still = this.update(cx, |this, cx| {
                    if let Ok(prefs) = config::path().and_then(|path| Preferences::load(&path)) { this.prefs = prefs; }
                    (this.seen, this.ready) = (seen, true);
                    cx.notify();
                });
                if still.is_err() { return }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
    }

    pub fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        match Preferences::change(change) {
            Ok(prefs) => (self.prefs, self.message) = (prefs, None),
            Err(error) => self.message = Some((Tone::Bad, format!("Could not save: {error}"))),
        }
        cx.notify();
    }

    /// Says what was just done, for a while.
    pub fn say(&mut self, text: impl Into<String>, before: Option<Vec<String>>, cx: &mut Context<Self>) {
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOOT).await;
            let _ = this.update(cx, |this, cx| { this.done = None; cx.notify(); });
        });
        self.done = Some(Done { text: text.into(), before, _end: end });
        cx.notify();
    }

    /// Asks before something that cannot be undone. The keys stay between the two answers.
    pub fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let answers = self.answers.clone();
        let this = cx.weak_entity();
        self.asking = Some((question, cx.intercept_keystrokes(move |event, window, cx| match event.keystroke.key.as_str() {
            "tab" | "left" | "right" => {
                cx.stop_propagation();
                answers[usize::from(answers[0].is_focused(window))].focus(window, cx);
            }
            "escape" => {
                cx.stop_propagation();
                // Once the key is over: the window hears it too, after this.
                let this = this.clone();
                window.defer(cx, move |window, cx| { let _ = this.update(cx, |this, cx| this.answered(window, cx)); });
            }
            _ => {}
        })));
        self.answers[0].focus(window, cx);
        cx.notify();
    }

    fn answered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if menu::is_open(window, cx) || self.asking.is_some() { return }
        match event.keystroke.key.as_str() {
            "w" if event.keystroke.modifiers.control => window.remove_window(),
            "f" if event.keystroke.modifiers.control => {
                self.column = true;
                self.search.update(cx, |input, cx| input.focus(window, cx));
            }
            "escape" if !self.search.read(cx).value().is_empty() => self.search.update(cx, |input, cx| input.set_value("", window, cx)),
            "escape" if self.column => self.leave_column(window, cx),
            "escape" if self.inner.is_some() => self.show(None, window, cx),
            "escape" if self.asked.is_some() || self.changing => {
                (self.asked, self.changing, self.message) = (None, false, None);
                self.wipe(window, cx);
                self.focus.focus(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Closes the column that lies over a narrow window. What had the focus in it is gone.
    fn leave_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.column = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Asks a service, says so in the row of `name` meanwhile, and what went wrong at the end.
    pub fn work(&mut self, name: impl Into<String>, cx: &mut Context<Self>, work: impl FnOnce() -> varco_system::Result<()> + Send + 'static) {
        (self.busy, self.message) = (Some(name.into()), None);
        let done = cx.background_executor().spawn(async move { work().map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = done.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(error) = result { this.message = Some((Tone::Bad, plain(&error))); }
                this.look(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Enter in a password field.
    pub fn entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            "network" => self.join(window, cx),
            "lock" => self.protect(window, cx),
            "bluetooth" => self.tell(cx),
            _ => {}
        }
    }

    pub fn wipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.secret, &self.old, &self.again] { input.update(cx, |input, cx| input.set_value("", window, cx)); }
        self.secret.update(cx, |input, cx| input.set_placeholder("Password", window, cx));
    }
}

/// The words of a service without the name of its error.
fn plain(error: &str) -> String {
    let words = error.rsplit_once(": ").map_or(error, |(_, words)| words).trim();
    if words.is_empty() { error.to_owned() } else { words.to_owned() }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let room = titlebar::content_bounds(window).size;
        let whole = f32::from(room.width);
        self.high = f32::from(room.height) - size::BAR * 2.;
        let narrow = whole < size::FOLD;
        let edge = if narrow { size::PAD } else { 28. };
        self.column &= narrow;
        self.wide = (whole - if narrow { 0. } else { size::SIDE } - edge * 2.).min(720.);
        let name = SETTINGS.iter().find(|(_, page, _)| *page == self.page).map_or("", |(name, ..)| name);
        let version = self.seen.about.as_ref().and_then(|about| about.version.as_ref());
        let name = match version { Some(version) if self.inner == Some(Inner::Notes) => format!("What is new in {version}"), _ if self.inner == Some(Inner::Before) => self.before.left.name.clone(), _ => name.to_owned() };
        let page = if self.late && !self.ready && matches!(self.page, "sound" | "network" | "bluetooth" | "about") {
            vec![div().flex().items_center().gap(px(10.)).h(px(44.)).text_color(p.muted).child(spinner("late", 16., p.muted)).child("Asking the system").into_any_element()]
        } else { self.body(&p, window, cx) };
        let column = (!narrow || self.column).then(|| self.pages(&p, window, cx));
        // The name of a first part stands a little closer to the bar than those after it.
        let first = matches!(self.page, "appearance" | "panel" | "lock" | "keyboard") || self.page == "sound" && self.seen.sound.running;
        let scrolled = titlebar::scrolled(&self.scroll);
        let bar = titlebar::bar("bar", window, cx).when(scrolled, |el| el.border_color(p.line))
            .when(narrow, |el| el.child(tool("pages", "panel-left", "Pages  Ctrl+F", true, &p).on_click(cx.listener(|this, _, window, cx| {
                this.column = true;
                this.search.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }))))
            .when(self.inner.is_some(), |el| el.child(tool("back", "arrow-left", "Back  Esc", true, &p).when(!narrow, |el| el.ml(px(12.))).on_click(cx.listener(|this, _, window, cx| this.show(None, window, cx)))))
            .child(titlebar::title(name, window, &p).when(!narrow && self.inner.is_none(), |el| el.pl(px(20.))))
            .child(div().flex_1())
            .children(titlebar::captions(window, &p, |_, window, _| window.remove_window()));
        let content = div().id(self.page).flex_1().min_h_0().w_full().overflow_y_scroll().track_scroll(&self.scroll)
            .child(div().mt(px(if first { -10. } else { 0. })).flex().flex_col().w(px(self.wide + edge * 2.)).px(px(edge)).pb(px(24.)).children(page));
        let main = div().flex().flex_col().flex_1().min_w_0().h_full().child(bar)
            .children(self.message.as_ref().map(|(tone, text)| banner(*tone, text.clone(), &p).mx(px(8.)).mb(px(8.)).child(
                small("seen", "x", "Dismiss", &p).on_click(cx.listener(|this, _, _, cx| { this.message = None; cx.notify(); })))))
            .child(content);
        let this = cx.weak_entity();
        let (docked, over) = match column {
            Some(column) if narrow => (None, Some(side_over(column, &p, move |window, cx| { let _ = this.update(cx, |this, cx| this.leave_column(window, cx)); }))),
            column => (column, None),
        };
        let done = self.done.as_ref().map(|done| foot(done.text.clone(), done.before.clone().map(|before| {
            foot_action("undo", "Undo", &p).on_click(cx.listener(move |this, _, _, cx| {
                let before = before.clone();
                this.done = None;
                this.change(cx, move |prefs| prefs.pins = before);
            }))
        }), &p));
        let question = self.asking.as_ref().map(|(question, _)| {
            let question = *question;
            let (title, words, yes) = match question {
                Question::Reset => ("Reset the desktop?".to_owned(), "Every choice about the desktop goes back to how it was at first. Your files and passwords stay.".to_owned(), "Reset"),
                Question::Remove => (format!("Remove {}?", self.before.left.name), "It cannot be started again. Your home folder stays as it is. What you kept goes to a folder in it.".to_owned(), "Remove"),
            };
            dialog(title, words, None, [
                button("keep", "Cancel", false, &p).track_focus(&self.answers[0]).on_click(cx.listener(|this, _, window, cx| this.answered(window, cx))),
                danger("yes", yes, &p).track_focus(&self.answers[1]).on_click(cx.listener(move |this, _, window, cx| {
                    this.answered(window, cx);
                    match question {
                        Question::Reset => {
                            this.change(cx, |prefs| *prefs = Default::default());
                            if this.message.is_none() { this.say("The desktop is as it was at first.", None, cx); }
                        }
                        Question::Remove => this.remove_before(cx),
                    }
                })),
            ], &p)
        });
        div().id("settings").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            .relative().size_full().flex().font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).line_height(px(18.)).bg(p.page).text_color(p.text)
            .children(docked).child(main).children(over).children(done).children(question)
            .children(titlebar::frame(window, cx, &p))
    }
}

impl Settings {
    /// The search and the pages, at the left.
    fn pages(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let found = self.found(cx);
        let searching = !self.search.read(cx).value().is_empty();
        let writing = self.search.read(cx).focus_handle(cx).is_focused(window);
        let rows: Vec<_> = found.iter().map(|(name, page, _)| {
            let glyph = SETTINGS.iter().position(|(_, known, _)| known == page).map_or("settings", |i| GLYPHS[i]);
            side_row(*page, glyph, *name, self.page == *page, p).on_click(cx.listener(move |this, _, window, cx| {
                this.open(page, cx);
                if this.column { this.leave_column(window, cx); }
            }))
        }).collect();
        side(p)
            .child(field(&self.search, Some("search"), writing, p).flex_none().mb(px(8.)).pl(px(8.5)).pr(px(4.)).when(!writing && !searching, |el| el.bg(transparent_black()))
                .when(searching, |el| el.child(small("clear", "x", "Clear the search  Esc", p).on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |input, cx| input.set_value("", window, cx));
                    cx.notify();
                })))))
            .when(rows.is_empty(), |el| el.child(div().px(px(10.)).py(px(6.)).text_color(p.muted).child("Nothing with that name")))
            .child(div().id("rows").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(1.)).children(rows))
    }
}

pub fn run(first: String) {
    // One window: a second one would show the same.
    if varco_windows::talk::tell("settings", &first).is_ok() {
        if let Some(session) = Session::current() { let _ = session.show("varco-settings"); }
        return;
    }
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-settings".into()),
            window_bounds: titlebar::sized("varco-settings", size(px(860.), px(620.)), cx),
            window_min_size: Some(size(px(400.), px(300.))),
            ..titlebar::options("Settings")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let (_, settings) = open_window(options, cx, |window, cx| {
            window.set_window_title("Settings");
            let settings = cx.new(|cx| Settings::new(&first, window, cx));
            settings.read(cx).focus.clone().focus(window, cx);
            settings
        }).expect("open the settings");
        cx.activate(true);
        let (tell, told) = async_channel::unbounded();
        std::thread::spawn(move || {
            if let Err(error) = varco_windows::talk::listen("settings", |line| { let _ = tell.try_send(line); String::new }) { eprintln!("Settings will open more than once: {error}"); }
        });
        cx.spawn(async move |cx| while let Ok(line) = told.recv().await {
            cx.update(|cx| if !line.is_empty() { settings.update(cx, |settings, cx| settings.open_named(&line, cx)); });
        }).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{GLYPHS, SETTINGS, page, plain};

    #[test]
    fn every_page_has_an_icon_and_is_found_by_its_name() {
        assert_eq!(GLYPHS.len(), SETTINGS.len());
        for (_, name, _) in SETTINGS { assert_eq!(page(name), *name); }
        assert_eq!(page("no such page"), "appearance");
    }

    #[test]
    fn errors_are_said_without_their_technical_name() {
        assert_eq!(plain("org.bluez.Error.Failed: Page timeout"), "Page timeout");
        assert_eq!(plain("The sound server did not answer"), "The sound server did not answer");
        assert_eq!(plain("org.bluez.Error.Failed: "), "org.bluez.Error.Failed: ");
    }
}

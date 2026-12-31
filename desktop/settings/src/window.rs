use std::{path::PathBuf, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{self as config, Preferences};
use varco_shell::find::SETTINGS;
use varco_system::{bluetooth::{self, Bluetooth, Code, Device}, network::{self, Network, Spot}, sound::{self, Sound}};
use varco_ui::controls::{Tone, banner, field, side, side_row, small};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;
use varco_windows::Session;

use crate::about::About;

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
}

/// Dropping it gives the pairing up.
pub struct Pairing {
    pub device: Device,
    /// What it wants from the person. Nothing while it is thinking.
    pub wants: Option<Code>,
    pub answer: async_channel::Sender<String>,
}

pub struct Settings {
    pub page: &'static str,
    pub prefs: Preferences,
    pub seen: Seen,
    /// Whether the page was read once: before, nothing is said to be missing.
    pub ready: bool,
    /// The network or the device something is being done with.
    pub busy: Option<String>,
    /// The network whose password is asked.
    pub asked: Option<Spot>,
    pub secret: Entity<InputState>,
    pub again: Entity<InputState>,
    pub sure: bool,
    /// The device that is being paired.
    pub pairing: Option<Pairing>,
    pub code: Entity<InputState>,
    scroll: ScrollHandle,
    /// The row of the page that is brought in sight.
    pub row: ScrollAnchor,
    pub message: Option<(Tone, String)>,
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
        _ => {}
    }
    seen
}

impl Settings {
    fn new(first: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let hidden = |words: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(words).masked(true));
        let (secret, again) = (hidden("Password", window, cx), hidden("The same again", window, cx));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Code"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && let Some((_, page, _)) = this.found(cx).first() { this.open(page, cx); }
                cx.notify();
            }),
            cx.subscribe_in(&secret, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
            cx.subscribe_in(&again, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.entered(window, cx) }),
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
            page: "", prefs, seen: Seen::default(), ready: false, busy: None, asked: None, secret, again, sure: false, pairing: None, code, message, search, reading: None, _subscriptions: subscriptions,
        };
        let message = this.message.take();
        this.open(page(first), cx);
        this.message = message;
        this
    }

    fn found(&self, cx: &App) -> Vec<&'static (&'static str, &'static str, &'static str)> {
        let query = self.search.read(cx).value().to_lowercase();
        SETTINGS.iter().filter(|(name, _, words)| query.split_whitespace().all(|word| name.to_lowercase().contains(word) || words.split(' ').any(|known| known.starts_with(word)))).collect()
    }

    pub fn open(&mut self, page: &'static str, cx: &mut Context<Self>) {
        if self.page == page { return }
        if self.page == "bluetooth" && let Some(seen) = self.seen.bluetooth.take().filter(|seen| seen.searching) {
            cx.background_executor().spawn(async move { let _ = seen.search(false); }).detach();
        }
        self.give_up(cx);
        (self.page, self.ready, self.busy, self.asked, self.message, self.sure) = (page, false, None, None, None, false);
        self.look(cx);
        cx.notify();
    }

    /// Reads the page now and every few seconds. A new call takes the place of the one before.
    fn look(&mut self, cx: &mut Context<Self>) {
        let page = self.page;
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
        for input in [&self.secret, &self.again] { input.update(cx, |input, cx| input.set_value("", window, cx)); }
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
        let found = self.found(cx);
        let searching = !self.search.read(cx).value().is_empty();
        let rows: Vec<_> = found.iter().map(|(name, page, _)| {
            let glyph = SETTINGS.iter().position(|(_, known, _)| known == page).map_or("settings", |i| GLYPHS[i]);
            side_row(*page, glyph, *name, self.page == *page, &p).on_click(cx.listener(move |this, _, _, cx| this.open(page, cx)))
        }).collect();
        let name = SETTINGS.iter().find(|(_, page, _)| *page == self.page).map_or("", |(name, ..)| name);
        let body = self.body(&p, window, cx);
        let content = div().id(self.page).flex_1().min_w_0().h_full().overflow_y_scroll().track_scroll(&self.scroll).child(
            div().w_full().max_w(px(720.)).mx_auto().flex().flex_col().gap(px(14.)).px(px(26.)).pt(px(20.)).pb(px(30.))
                .child(div().text_size(px(size::PAGE)).font_weight(FontWeight::SEMIBOLD).child(name))
                .children(self.message.as_ref().map(|(tone, text)| banner(*tone, text.clone(), &p).child(
                    small("seen", "x", "Close", &p).on_click(cx.listener(|this, _, _, cx| { this.message = None; cx.notify(); })))))
                .children(body));
        
        div().size_full().flex().flex_col().font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).bg(p.page).text_color(p.text)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.control && event.keystroke.key == "f" { this.search.update(cx, |input, cx| input.focus(window, cx)); cx.stop_propagation(); }
            }))
            .when(titlebar::visible(window), |el| el.child(titlebar::titled(window, cx, &p, "Settings", None, |_, window, _| window.remove_window())))
            .child(div().flex().flex_1().min_h_0()
                .child(side(&p).w(px(216.))
                    .child(field(&self.search, Some("search"), false, &p).flex_none().mb(px(8.)).pr(px(4.)).when(searching, |el| el.child(
                        small("clear", "x", "Clear the search", &p).on_click(cx.listener(|this, _, window, cx| {
                            this.search.update(cx, |input, cx| input.set_value("", window, cx));
                            cx.notify();
                        })))))
                    .when(rows.is_empty(), |el| el.child(div().px(px(10.)).py(px(6.)).text_color(p.muted).child("Nothing with that name")))
                    .children(rows))
                .child(content))
            .children(titlebar::frame(window, cx, &p))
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
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(860.), px(620.)), cx))),
            window_min_size: Some(size(px(560.), px(380.))),
            ..titlebar::options("Settings")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let (_, settings) = open_window(options, cx, |window, cx| {
            window.set_window_title("Settings");
            cx.new(|cx| Settings::new(&first, window, cx))
        }).expect("open the settings");
        cx.activate(true);
        let (tell, told) = async_channel::unbounded();
        std::thread::spawn(move || {
            if let Err(error) = varco_windows::talk::listen("settings", |line| { let _ = tell.try_send(line); String::new() }) { eprintln!("Settings will open more than once: {error}"); }
        });
        cx.spawn(async move |cx| while let Ok(line) = told.recv().await {
            cx.update(|cx| if !line.is_empty() { settings.update(cx, |settings, cx| settings.open(page(&line), cx)); });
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

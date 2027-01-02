use std::{fs, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{KEYBOARDS, Preferences};
use varco_setup::{Ask, Choice, Replace, State, account_for, leave, plan::{self, Disk, Linux, words}, read, talk, wrong};
use varco_ui::controls::{Tone, banner, button, choice, danger, dialog, field, group, icon, row, setting, spinner, switch};
use varco_ui::menu;
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

use crate::zones::{self, Zone};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page { Disk, Place, You, Checking, Review, Writing, Done }

struct Installer {
    page: Page,
    zones: Vec<Zone>,
    keyboard: usize,
    /// Whether the person chose the zone: then a keyboard no longer does.
    zoned: bool,
    search: Entity<InputState>,
    name: Entity<InputState>,
    account: Entity<InputState>,
    /// The account as it was made out of the name.
    made: String,
    password: Entity<InputState>,
    again: Entity<InputState>,
    disks: Option<Vec<Disk>>,
    disk: Option<usize>,
    /// Whether the Linux on that disk gives its place to Varco OS.
    replace: bool,
    /// The person says that what matters has a copy.
    copied: bool,
    copy: FocusHandle,
    choice: Choice,
    state: State,
    asking: bool,
    answers: [FocusHandle; 2],
    message: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _work: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

const NARROW: f32 = 520.;

impl Installer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |words: &'static str, hidden: bool, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(words).masked(hidden));
        let (search, name, account) = (input("Search a city", false, window, cx), input("Your name", false, window, cx), input("Account", false, window, cx));
        let (password, again) = (input("Password", true, window, cx), input("The same again", true, window, cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&name, window, |this, name, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) {
                // The account follows the name until the person writes their own.
                if this.account.read(cx).value() == this.made {
                    this.made = account_for(&name.read(cx).value());
                    let made = this.made.clone();
                    this.account.update(cx, |input, cx| input.set_value(made, window, cx));
                }
                cx.notify();
            }),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
            cx.subscribe_in(&search, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
        ];
        for input in [&name, &account, &password, &again] {
            subscriptions.push(cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { this.next(window, cx) }));
        }
        let now = varco_preferences::path().and_then(|path| Preferences::load(&path)).map(|prefs| prefs.keyboard).unwrap_or_default();
        let mut this = Self {
            page: Page::Disk, zones: zones::all(), keyboard: KEYBOARDS.iter().position(|(id, _)| *id == now).unwrap_or(0), zoned: false,
            search, name, account, made: String::new(), password, again, disks: None, disk: None, replace: false, copied: false, copy: cx.focus_handle(),
            choice: Choice { zone: "Etc/UTC".into(), ..Default::default() }, state: State::default(), asking: false, answers: [cx.focus_handle(), cx.focus_handle()],
            message: None, focus: cx.focus_handle(), scroll: ScrollHandle::new(), _work: None, _subscriptions: subscriptions,
        };
        this.look(cx);
        this
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        (self.page, self.message) = (page, None);
        self.scroll.set_offset(point(px(0.), px(0.)));
        match page {
            Page::You => self.name.update(cx, |input, cx| input.focus(window, cx)),
            _ => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    /// Asks what disks there are.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.disks = None;
        let _ = fs::remove_file(talk("disks"));
        if let Err(error) = leave("ask", &Ask::Look) { self.message = Some(format!("The disks cannot be read: {error}")); }
        self._work = Some(cx.spawn(async move |this, cx| {
            for _ in 0..150 {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let Ok(disks) = read::<Vec<Disk>>("disks") else { continue };
                let _ = this.update(cx, |this, cx| {
                    let linux = disks.iter().position(|disk| disk.linux.as_ref().is_some_and(|linux| linux.refused.is_none()));
                    this.replace = linux.is_some();
                    this.disk = linux.or_else(|| disks.iter().position(|disk| disk.room().is_ok()));
                    this.disks = Some(disks);
                    cx.notify();
                });
                return;
            }
            let _ = this.update(cx, |this, cx| {
                (this.disks, this.message) = (Some(Vec::new()), Some("The disks did not answer. Look again.".into()));
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn layout(&mut self, chosen: usize, cx: &mut Context<Self>) {
        self.keyboard = chosen;
        // The password is typed with it, so this session takes it now.
        if let Err(error) = Preferences::change(|prefs| prefs.keyboard = KEYBOARDS[chosen].0.into()) { self.message = Some(format!("The keyboard did not change: {error}")); }
        if !self.zoned { self.choice.zone = zones::of_keyboard(&self.zones, KEYBOARDS[chosen].0).unwrap_or_else(|| "Etc/UTC".into()); }
        cx.notify();
    }

    fn chosen(&self) -> Option<&Disk> { self.disks.as_ref()?.get(self.disk?) }

    /// The system that gives its place.
    fn linux(&self) -> Option<&Linux> { self.chosen().filter(|_| self.replace)?.linux.as_ref() }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Place => self.go(Page::Disk, window, cx),
            Page::You => self.go(if self.replace { Page::Disk } else { Page::Place }, window, cx),
            Page::Review => self.go(if self.replace { Page::Disk } else { Page::You }, window, cx),
            Page::Disk | Page::Checking | Page::Writing | Page::Done => {}
        }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Disk => match self.linux() {
                // Who they are comes with the old system, but for a password that it does not have.
                Some(linux) if linux.person.has_password => self.check(window, cx),
                Some(_) => self.go(Page::You, window, cx),
                None => if self.disk.is_some() { self.go(Page::Place, window, cx) },
            },
            Page::Place => self.go(Page::You, window, cx),
            Page::You => {
                let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
                let (name, account, password, again) = (text(&self.name).trim().to_owned(), text(&self.account), text(&self.password), text(&self.again));
                let Some(disk) = self.chosen() else { return };
                let (path, seen) = (disk.path.clone(), disk.mark());
                // The old system's account is taken as it is: only the password is looked at.
                let (name, account) = if self.replace { ("Name".into(), "account".into()) } else { (name, account) };
                self.choice = Choice { disk: path, seen, name, account, password, keyboard: KEYBOARDS[self.keyboard].0.into(), ..self.choice.clone() };
                self.message = wrong(&self.choice).map(str::to_owned).or_else(|| (self.choice.password != again).then(|| "The two passwords are not the same.".into()));
                if self.message.is_none() { if self.replace { self.check(window, cx) } else { self.go(Page::Review, window, cx) } }
                cx.notify();
            }
            // The one thing left to say is brought in sight.
            Page::Review if self.replace && !self.copied => {
                self.scroll.scroll_to_bottom();
                self.copy.focus(window, cx);
                cx.notify();
            }
            Page::Review => {
                self.asking = true;
                self.answers[0].focus(window, cx);
                cx.notify();
            }
            Page::Checking | Page::Writing | Page::Done => {}
        }
    }

    /// Asks for something that is done by root, and goes on to `after` when it is.
    fn ask(&mut self, ask: &Ask, during: Page, after: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        self.state = State { step: "Looking at the disk".into(), ..Default::default() };
        let _ = (fs::remove_file(talk("state")), fs::remove_file(talk("stop")));
        if let Err(error) = leave("ask", ask) {
            self.message = Some(format!("It did not start: {error}"));
            return cx.notify();
        }
        self.go(during, window, cx);
        self._work = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let Ok(state) = read::<State>("state") else { continue };
            let over = state.done || state.error.is_some();
            let still = this.update_in(cx, |this, window, cx| {
                if let Some(error) = state.error.clone() {
                    this.go(Page::Disk, window, cx);
                    this.look(cx);
                    this.message = Some(error);
                } else if state.done { this.go(after, window, cx); }
                this.state = state;
                cx.notify();
            });
            if over || still.is_err() { return }
        }));
    }

    /// All of the old file system is read before anything is written in it.
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.linux().map(|linux| linux.part.clone()) else { return };
        self.copied = false;
        self.ask(&Ask::Check { part }, Page::Checking, Page::Review, window, cx);
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = match (self.linux(), self.chosen()) {
            (Some(linux), Some(disk)) => Ask::Replace(Box::new(Replace { disk: disk.path.clone(), seen: linux.mark(), password: (!linux.person.has_password).then(|| self.choice.password.clone()), zone: self.choice.zone.clone() })),
            _ => Ask::Install(Box::new(self.choice.clone())),
        };
        self.ask(&ask, Page::Writing, Page::Done, window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if menu::is_open(window, cx) { return }
        match event.keystroke.key.as_str() {
            "tab" | "left" | "right" if self.asking => self.answers[usize::from(self.answers[0].is_focused(window))].focus(window, cx),
            "escape" if self.asking => { self.asking = false; self.focus.focus(window, cx); }
            "escape" => self.back(window, cx),
            "enter" if self.focus.is_focused(window) => self.next(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn title(text: impl Into<SharedString>) -> Div { div().text_size(px(size::PAGE)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child(text.into()) }

fn note(text: impl Into<SharedString>, p: &Palette) -> Div { div().pt(px(4.)).pb(px(16.)).text_color(p.muted).child(text.into()) }

fn small(text: impl Into<SharedString>, p: &Palette) -> Div { div().text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted).child(text.into()) }

/// A disk as a line: what is on it and stays, what Varco OS takes, what is free.
fn line(disk: &Disk, p: &Palette) -> Div {
    let whole = disk.size.max(1) as f32;
    let at = |start: u64, size: u64, colour: Hsla| div().absolute().top_0().h_full().left(relative(start as f32 / whole)).w(relative(size as f32 / whole)).min_w(px(2.)).border_r_1().border_color(p.page).bg(colour);
    let room = disk.room().ok();
    div().relative().h(px(14.)).w_full().rounded(px(4.)).overflow_hidden().bg(p.field)
        .children(disk.others().into_iter().map(|part| at(part.start, part.size, p.faint)))
        .children(room.map(|room| at(room.start, room.size, p.accent)))
}

impl Installer {
    fn place(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let found = zones::found(&self.zones, &self.search.read(cx).value());
        let names: Vec<_> = KEYBOARDS.iter().map(|(_, name)| *name).collect();
        let this = cx.weak_entity();
        let rows: Vec<_> = found.iter().take(200).map(|zone| {
            let (name, chosen) = (zone.name.clone(), zone.name == self.choice.zone);
            row(SharedString::from(zone.name.clone()), chosen, p).child(div().flex_1().min_w_0().truncate().child(zone.words())).when(chosen, |el| el.child(icon("check", 16., p.text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    (this.choice.zone, this.zoned) = (name.clone(), true);
                    cx.notify();
                })).into_any_element()
        }).collect();
        let zone = self.zones.iter().find(|zone| zone.name == self.choice.zone).map(Zone::words).unwrap_or_default();
        vec![
            title("Your keyboard and your time").into_any_element(),
            note("The keyboard changes at once. Try it in the search below.", p).into_any_element(),
            group([
                setting("", "Keyboard", "", choice("keyboard", "Keyboard", &names, self.keyboard, p, move |i, _, cx| { let _ = this.update(cx, |this, cx| this.layout(i, cx)); }), p),
                setting("", "Time zone", "", div().text_color(p.muted).child(zone), p),
            ], p).into_any_element(),
            field(&self.search, Some("search"), self.search.read(cx).focus_handle(cx).is_focused(window), p).mt(px(8.)).into_any_element(),
            div().id("zones").mt(px(6.)).h(px(190.)).overflow_y_scroll().flex().flex_col().children(rows)
                .when(found.is_empty(), |el| el.child(div().p(px(10.)).text_color(p.muted).child("Nothing with that name. Choose a large city of the same zone."))).into_any_element(),
        ]
    }

    fn disks(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut all = vec![
            title("Where Varco OS goes").into_any_element(),
            note("In place of the Linux that is there, with your files where they are. Or on an empty disk, or in free space on one.", p).into_any_element(),
        ];
        let Some(disks) = &self.disks else {
            all.push(div().flex().items_center().gap(px(10.)).h(px(44.)).text_color(p.muted).child(spinner("looking", 16., p.muted)).child("Looking at the disks").into_any_element());
            return all;
        };
        for (i, disk) in disks.iter().enumerate().filter(|(_, disk)| !disk.ours) {
            if let Some(linux) = &disk.linux {
                let (can, chosen) = (linux.refused.is_none(), self.disk == Some(i) && self.replace);
                let about = linux.refused.clone().unwrap_or_else(|| format!("{} and the home folders keep their place. {} free of {}", linux.person.name, words(linux.free), words(linux.size)));
                all.push(row(("linux", i), chosen, p).h_auto().py(px(10.)).mb(px(4.)).items_start().when(!can, |el| el.opacity(0.6))
                    .child(icon("refresh-cw", 16., p.muted).mt(px(1.)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(format!("Replace {}, keep my files", linux.name)))
                        .child(small(format!("{about}.  {}, {}", disk.name, disk.path), p)))
                    .when(can, |el| el.on_click(cx.listener(move |this, _, _, cx| { (this.disk, this.replace) = (Some(i), true); cx.notify(); }))).into_any_element());
            }
            let (room, chosen) = (disk.room(), self.disk == Some(i) && !self.replace);
            let others = disk.others().len();
            let words = match &room {
                Ok(room) if disk.blank() => format!("Empty. Varco OS takes all of it, {}", words(room.size)),
                Ok(room) => format!("{} free for Varco OS. {}", words(room.size), match others { 0 => "Nothing else is on it".into(), 1 => "1 partition stays".to_owned(), many => format!("{many} partitions stay") }),
                Err(why) => why.clone(),
            };
            let can = room.is_ok();
            if !can && disk.linux.is_some() { continue }
            all.push(row(("disk", i), chosen, p).h_auto().py(px(10.)).mb(px(4.)).items_start().when(!can, |el| el.opacity(0.6))
                .child(icon("hard-drive", 16., p.muted).mt(px(1.)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.))
                    .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(disk.name.clone())).child(div().text_color(p.muted).child(plan::words(disk.size))))
                    .child(line(disk, p)).child(small(format!("{words}.  {}{}", disk.path, if disk.usb { ", USB" } else { "" }), p)))
                .when(can, |el| el.on_click(cx.listener(move |this, _, _, cx| { (this.disk, this.replace) = (Some(i), false); cx.notify(); }))).into_any_element());
        }
        if disks.iter().all(|disk| disk.ours) { all.push(div().py(px(12.)).text_color(p.muted).child("No disk was found.").into_any_element()); }
        else if self.disk.is_none() { all.push(banner(Tone::Warning, format!("No disk has room. Varco OS needs {} that no partition has: make a partition smaller with the system that is there, then look again.", words(plan::LEAST)), p).into_any_element()); }
        all.push(div().pt(px(8.)).flex().child(button("look", "Look again", false, p).on_click(cx.listener(|this, _, _, cx| { this.message = None; this.look(cx); }))).into_any_element());
        all
    }

    fn you(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let written = |input: &Entity<InputState>, glyph: &'static str| field(input, Some(glyph), input.read(cx).focus_handle(cx).is_focused(window), p).mb(px(8.)).into_any_element();
        if let Some(linux) = self.linux() {
            return vec![
                title("A password").into_any_element(),
                note(format!("{} has none in {}. It opens the computer and the locked screen.", linux.person.account, linux.name), p).into_any_element(),
                written(&self.password, "key-round"), written(&self.again, "key-round"),
            ];
        }
        vec![
            title("Who uses it").into_any_element(),
            note("The password opens the computer and the locked screen.", p).into_any_element(),
            written(&self.name, "user"), written(&self.account, "user"), written(&self.password, "key-round"), written(&self.again, "key-round"),
            group([setting("", "Encrypt the disk", "Without the password nobody reads your files, not even from another computer. It is asked at each start, before the login.",
                switch("encrypt", "Encrypt the disk", self.choice.encrypt, p).on_click(cx.listener(|this, _, _, cx| { this.choice.encrypt = !this.choice.encrypt; cx.notify(); })), p)], p).pt(px(8.)).into_any_element(),
        ]
    }

    /// What is there, what changes, what stays, and what is not promised.
    fn replacing(&self, disk: &Disk, linux: &Linux, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let value = |text: String| div().max_w_full().text_color(p.muted).child(text);
        let heading = |text: &'static str| varco_ui::controls::heading(text, p).pt(px(16.)).pb(px(2.)).into_any_element();
        let person = &linux.person;
        let networks = match (linux.networks.len(), linux.asked_again.len()) {
            (0, _) => "None was set up".into(),
            (all, 0) => format!("{all}, with their passwords"),
            (all, again) => format!("{all}. The password is asked again for {again}"),
        };
        let keyboard = KEYBOARDS.iter().find(|(id, _)| *id == linux.keyboard).map_or_else(|| linux.keyboard.clone(), |(_, name)| (*name).into());
        let mut stays = vec![
            setting("", "The home folders", "Every file where it is. Nothing is moved or copied", div(), p),
            setting("", person.name.clone(), format!("Account {}, number {}", person.account, person.number), value(if person.has_password { "With its password".into() } else { "With a new password".into() }), p),
            setting("", "Computer", "", value(linux.host.clone()), p),
            setting("", "Keyboard and time zone", "", value(format!("{keyboard}, {}", linux.zone.replace('_', " "))), p),
            setting("", "Networks", "", value(networks), p),
        ];
        if !linux.others.is_empty() { stays.push(setting("", "Other accounts", "Their files stay. They cannot sign in to Varco OS", value(linux.others.join(", ")), p)); }
        if !linux.mounts.is_empty() { stays.push(setting("", "Other disks", "Varco OS does not open them by itself", value(linux.mounts.join(", ")), p)); }
        vec![
            title(format!("Varco OS in place of {}", linux.name)).into_any_element(),
            note(format!("{}, {}, {}. No other disk is written, and no partition changes.", disk.name, words(disk.size), disk.path), p).into_any_element(),
            banner(Tone::Warning, "Have a copy of what you cannot lose, on another disk. Nothing here moves your files, but no program can promise them against a disk that breaks.", p).into_any_element(),
            heading("Before"),
            group([
                setting("", "File system", "Read from end to end just now", value("No damage".into()), p),
                setting("", "Disk", "What it says of itself", value(linux.health.clone()), p),
                setting("", "Room", format!("Varco OS needs {}, for two versions of itself", words(linux.needs)), value(format!("{} free", words(linux.free))), p),
            ], p).into_any_element(),
            heading("Stays"),
            group(stays, p).into_any_element(),
            heading("Changes"),
            group([
                setting("", "The computer starts Varco OS", "", div(), p),
                setting("", linux.name.clone(), "It stays too, and can be started from the menu that the space bar opens at the start. You remove it from Settings, when all is well", div(), p),
            ], p).into_any_element(),
            div().pt(px(12.)).child(group([setting("", "I have a copy of what I cannot lose", "", switch("copied", "I have a copy of what I cannot lose", self.copied, p).track_focus(&self.copy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.copied = !this.copied;
                    // Enter goes on from here.
                    if this.copied { this.focus.focus(window, cx); }
                    cx.notify();
                })), p)], p)).into_any_element(),
        ]
    }

    fn checking(&self, linux: &Linux, p: &Palette) -> Vec<AnyElement> {
        vec![
            title("Reading the disk").into_any_element(),
            note(format!("The file system of {} is read from end to end, {}. Nothing is written.", linux.name, words(linux.size)), p).into_any_element(),
            div().flex().items_center().gap(px(10.)).h(px(44.)).text_color(p.muted).child(spinner("checking", 16., p.muted)).child("Looking for damage").into_any_element(),
        ]
    }

    fn review(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let (Some(disk), Some(linux)) = (self.chosen(), self.linux()) { return self.replacing(disk, linux, p, cx) }
        let Some((disk, room)) = self.disk.and_then(|i| self.disks.as_ref()?.get(i)).and_then(|disk| Some((disk, disk.room().ok()?))) else { return Vec::new() };
        let value = |text: String| div().max_w_full().text_color(p.muted).child(text);
        let pieces = plan::pieces(room);
        let mut stays: Vec<_> = disk.others().into_iter().map(|part| {
            let name = [&part.label, &part.name].into_iter().find(|name| !name.is_empty()).cloned().unwrap_or_else(|| format!("Partition {}", part.number));
            setting("", name, "", value(format!("{}{}, stays as it is", if part.holds.is_empty() { String::new() } else { format!("{}, ", part.holds) }, words(part.size))), p)
        }).collect();
        if stays.is_empty() { stays.push(setting("", "Nothing else is on this disk", "", div(), p)); }
        let left = disk.leftovers().len();
        let mut all = vec![
            title("What changes on the disk").into_any_element(),
            note(format!("{}, {}, {}. No other disk is written.", disk.name, words(disk.size), disk.path), p).into_any_element(),
            line(disk, p).mb(px(12.)).into_any_element(),
        ];
        if left > 0 { all.push(banner(Tone::Info, "An installation that was not finished is there. Its space is used again.", p).mb(px(8.)).into_any_element()); }
        all.push(varco_ui::controls::heading("Stays", p).pt(px(8.)).pb(px(2.)).into_any_element());
        all.push(group(stays, p).into_any_element());
        all.push(varco_ui::controls::heading("New", p).pt(px(16.)).pb(px(2.)).into_any_element());
        all.push(group([
            setting("", "Start", "The boot menu", value(words(pieces[0].size)), p),
            setting("", if self.choice.encrypt { "Varco OS and your files, encrypted" } else { "Varco OS and your files" }, "Your files stay when the system changes", value(words(pieces[1].size)), p),
        ], p).into_any_element());
        all.push(varco_ui::controls::heading("You", p).pt(px(16.)).pb(px(2.)).into_any_element());
        all.push(group([setting("", self.choice.name.clone(), format!("Account {}", self.choice.account), value(format!("{}, {}", KEYBOARDS[self.keyboard].1, self.choice.zone.replace('_', " "))), p)], p).into_any_element());
        all
    }

    fn writing(&self, p: &Palette) -> Vec<AnyElement> {
        vec![
            title("Installing Varco OS").into_any_element(),
            note(if self.replace { "Leave the computer on. If it goes off, it starts the old system as before, and you can begin again from the stick." } else { "Leave the computer on. If it goes off, start from the stick again: what was on the disk is still there." }, p).into_any_element(),
            div().h(px(6.)).w_full().rounded_full().overflow_hidden().bg(p.field).child(div().h_full().w(relative(self.state.part.clamp(0., 1.))).rounded_full().bg(p.accent)).into_any_element(),
            div().pt(px(10.)).text_color(p.muted).child(self.state.step.clone()).into_any_element(),
        ]
    }

    fn done(&self, p: &Palette) -> Vec<AnyElement> {
        let mut all = vec![title("Varco OS is installed").into_any_element(), note("Restart, and take the stick out when the screen goes dark.", p).into_any_element()];
        if let Some(note) = &self.state.note { all.push(banner(Tone::Warning, note.clone(), p).mb(px(12.)).into_any_element()); }
        if let Some(key) = &self.state.recovery {
            all.push(varco_ui::controls::heading("Write this down", p).pb(px(4.)).into_any_element());
            all.push(div().p(px(12.)).rounded(px(size::RADIUS)).bg(p.field).font_family(varco_ui::assets::MONO).line_height(px(20.)).child(key.clone()).into_any_element());
            all.push(small("This key opens the disk if you forget its password. It is shown only now. Keep it on paper, away from the computer.", p).pt(px(6.)).into_any_element());
        }
        if let Some(linux) = self.linux() {
            all.push(small(format!("{} is still there. To start it, hold the space bar right after the computer is turned on. When all is well, remove it in Settings, under About.", linux.name), p).pt(px(12.)).into_any_element());
        } else if self.chosen().is_some_and(|disk| !disk.others().is_empty()) {
            all.push(small("To start the other system, choose it in the start menu of the computer, often with F12, F11, F8 or Esc right after it is turned on.", p).pt(px(12.)).into_any_element());
        }
        all
    }
}

impl Render for Installer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let page = match self.page {
            Page::Place => self.place(&p, window, cx), Page::Disk => self.disks(&p, cx), Page::You => self.you(&p, window, cx),
            Page::Checking => self.linux().map(|linux| self.checking(linux, &p)).unwrap_or_default(), Page::Review => self.review(&p, cx), Page::Writing => self.writing(&p), Page::Done => self.done(&p),
        };
        let forward = match self.page {
            Page::Place | Page::You => Some(button("next", "Next", true, &p)),
            Page::Disk => self.disk.map(|_| button("next", "Next", true, &p)),
            Page::Checking => None,
            Page::Review => (!self.replace || self.copied).then(|| button("next", "Install…", true, &p)),
            Page::Writing => Some(button("stop", "Stop", false, &p)),
            Page::Done => Some(button("restart", "Restart", true, &p)),
        };
        let here = self.page;
        let foot = div().flex().flex_none().items_center().justify_end().gap(px(size::GAP)).px(px(28.)).py(px(16.))
            .when(matches!(here, Page::Place | Page::You | Page::Review), |el| el.child(button("back", "Back", false, &p).on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))))
            .children(forward.map(|el| el.on_click(cx.listener(move |this, _, window, cx| match here {
                Page::Writing => if let Err(error) = fs::write(talk("stop"), "") { this.message = Some(error.to_string()); cx.notify(); },
                Page::Done => if let Err(error) = varco_system::power::Action::Restart.run() { this.message = Some(error.to_string()); cx.notify(); },
                _ => this.next(window, cx),
            }))));
        let bar = titlebar::bar("bar", window, cx).when(titlebar::scrolled(&self.scroll), |el| el.border_color(p.line))
            .child(titlebar::title("Install Varco OS", window, &p).pl(px(20.))).child(div().flex_1())
            .children(titlebar::captions(window, &p, |_, window, _| window.remove_window()));
        let question = self.asking.then(|| {
            let (name, stays) = self.chosen().map_or_else(Default::default, |disk| (disk.name.clone(), !disk.others().is_empty()));
            let words = match self.linux() {
                Some(linux) => format!("Varco OS is written beside {}, and the computer starts it from now on. Your files are not touched.", linux.name),
                None => format!("New partitions are written on {name} ({}). {}", self.choice.disk, if stays { "Those that are there stay as they are. Have a copy of what matters to you all the same." } else { "The disk is empty." }),
            };
            dialog("Install now?", words, None, [
                button("keep", "Cancel", false, &p).track_focus(&self.answers[0]).on_click(cx.listener(|this, _, window, cx| { this.asking = false; this.focus.focus(window, cx); cx.notify(); })),
                danger("install", "Install", &p).track_focus(&self.answers[1]).on_click(cx.listener(|this, _, window, cx| this.write(window, cx))),
            ], &p)
        });
        div().id("installer").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            .relative().size_full().flex().flex_col().font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).line_height(px(18.)).bg(p.page).text_color(p.text)
            .child(bar)
            .children(self.message.as_ref().map(|text| banner(Tone::Bad, text.clone(), &p).mx(px(8.)).mb(px(8.))))
            .child(div().id("page").flex_1().min_h_0().w_full().overflow_y_scroll().track_scroll(&self.scroll)
                .child(div().mx_auto().w_full().max_w(px(NARROW + 56.)).px(px(28.)).pt(px(8.)).pb(px(16.)).children(page)))
            .child(foot).children(question).children(titlebar::frame(window, cx, &p))
    }
}

pub fn run() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-install".into()),
            window_bounds: titlebar::sized("varco-install", gpui_kit::size(px(640.), px(600.)), cx),
            window_min_size: Some(gpui_kit::size(px(420.), px(400.))),
            ..titlebar::options("Install Varco OS")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title("Install Varco OS");
            let installer = cx.new(|cx| Installer::new(window, cx));
            installer.read(cx).focus.clone().focus(window, cx);
            installer
        }).expect("open the installer");
        cx.activate(true);
    });
}

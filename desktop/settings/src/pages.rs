//! The pages about the desktop itself. Those about devices are in `devices.rs`.

use std::{fs, path::{Path, PathBuf}, time::SystemTime};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{BACKGROUNDS, KEYBOARDS, password};
use varco_shell::apps::Program;
use varco_ui::controls::{Tone, app_icon, banner, button, choice, danger, field, group, heading, icon, key, reachable, setting, switch, tool};
use varco_ui::theme::{Palette, size};

use crate::window::{Inner, Question, Settings};

const KEYS: &[(&str, &[(&str, &str)])] = &[
    ("Find and open", &[
        ("Start and search", "Super+Space"), ("Quick settings", "Super+A"), ("Notifications and calendar", "Super+V"), ("Files", "Super+E"),
        ("Terminal", "Super+Enter"), ("Quick notes", "Super+N"), ("Settings", "Super+I"), ("Monitor", "Ctrl+Shift+Esc"), ("Apps kept in the panel, in their order", "Super+1 … 9"),
    ]),
    ("Windows", &[
        ("Change window", "Alt+Tab"), ("Left half, right half", "Super+← →"), ("Fill the screen", "Super+↑"), ("Minimize", "Super+↓"),
        ("Full screen", "Super+Shift+F"), ("Close", "Alt+F4"), ("Show the desktop, then arrows for its files", "Super+D"),
    ]),
    ("Session", &[
        ("Lock the screen", "Super+L"), ("Take a screenshot", "Print"), ("Leave the desktop", "Super+Shift+E"), ("Every shortcut", "Super+Shift+/"),
    ]),
];

/// Pictures of the Pictures folder, the newest first.
pub fn pictures() -> Vec<PathBuf> {
    let Some(folder) = std::env::home_dir().map(|home| home.join("Pictures")) else { return Vec::new() };
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let within = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<_>>();
    let mut paths = within(&folder);
    // One level of folders, screenshots left out.
    for dir in paths.clone().into_iter().filter(|path| path.is_dir() && !path.ends_with("Screenshots")) { paths.extend(within(&dir)); }
    for path in paths {
        let known = path.extension().and_then(|end| end.to_str()).is_some_and(|end| ["png", "jpg", "jpeg", "webp"].contains(&end.to_lowercase().as_str()));
        if known && let Ok(about) = path.metadata() { found.push((about.modified().unwrap_or(SystemTime::UNIX_EPOCH), path)); }
    }
    found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    found.into_iter().map(|(_, path)| path).take(12).collect()
}

fn title(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The name of a part of a page.
pub fn section(name: &'static str, p: &Palette) -> Div { heading(name, p).pt(px(20.)).pb(px(4.)) }

/// A line under what it is about.
pub fn words(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().pt(px(6.)).text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted).child(text.into())
}

/// How wide each of `many` pictures is in a row as long as `room`.
fn part(room: f32, many: usize) -> f32 { ((room + BETWEEN) / many as f32 - BETWEEN).floor() }

/// Between two pictures.
const BETWEEN: f32 = 20.;
/// Around a picture and its name: the ring of the chosen one and of the keyboard go there.
const AROUND: f32 = 6.;

fn pictures_row() -> Div { div().flex().flex_wrap().mx(px(-AROUND)).gap_x(px(BETWEEN - AROUND * 2.)).gap_y(px(2.)) }

/// A picture to choose, with its name under it.
fn picture(id: impl Into<ElementId>, name: String, chosen: bool, wide: f32, picture: AnyElement, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    let high = (wide * 0.57).round();
    reachable(div().id(id).role(Role::RadioButton).aria_label(name.clone()).aria_toggled(if chosen { Toggled::True } else { Toggled::False }), p)
        .flex_none().w(px(wide + AROUND * 2.)).p(px(AROUND)).rounded(px(size::FLOAT)).when(!chosen, |el| el.hover(move |s| s.bg(hover)))
        .child(div().relative().w(px(wide)).h(px(high)).child(div().absolute().top_0().left_0().w(px(wide)).h(px(high)).flex().overflow_hidden().child(picture)).map(|el| if chosen {
            el.child(div().absolute().inset(px(-4.)).rounded(px(size::FLOAT)).border_2().border_color(p.accent))
        } else {
            el.child(div().absolute().inset_0().rounded(px(size::RADIUS)).border_1().border_color(p.line))
        }))
        .child(div().pt(px(8.)).text_center().truncate().map(|el| if chosen { el.font_weight(FontWeight::MEDIUM) } else { el.text_color(p.muted) }).child(name))
}

/// A window on a desktop, as it is in the light or in the dark.
fn sketch(dark: bool, wide: f32) -> Div {
    let p = if dark { Palette::dark() } else { Palette::light() };
    let at = move |x: f32| px(x * wide / 148.);
    let line = move |top: f32, long: f32, ink: f32| div().absolute().left(at(40.)).top(at(top)).w(at(long)).h(at(4.)).rounded_full().bg(p.faint.opacity(ink));
    div().absolute().top_0().w(px(wide)).h_full().child(
        div().absolute().left(at(22.)).top(at(16.)).w(at(104.)).bottom_0().rounded_t(at(5.)).bg(p.page).border_1().border_b_0().border_color(p.line)
            .child(div().absolute().left_0().top_0().bottom_0().w(at(30.)).rounded_tl(at(4.)).bg(p.side))
            .child(line(14., 44., 0.8)).child(line(26., 54., 0.45)))
}

/// Light, dark, and half of each.
fn looks(i: usize, wide: f32) -> AnyElement {
    let desk = |dark: bool| rgb(if dark { 0x0f0f0e } else { 0xd9d3c8 });
    let round = px(size::RADIUS);
    let half = px(wide / 2.);
    match i {
        0 | 1 => div().relative().size_full().rounded(round).bg(desk(i == 1)).child(sketch(i == 1, wide)),
        _ => div().relative().size_full()
            .child(div().absolute().left_0().top_0().h_full().w(half).overflow_hidden().rounded_l(round).bg(desk(false)).child(sketch(false, wide)))
            .child(div().absolute().left(half).top_0().h_full().w(half).overflow_hidden().rounded_r(round).bg(desk(true)).child(sketch(true, wide).left(-half))),
    }.into_any_element()
}

/// An application's own icon, or Varco's for it.
fn face(app: &Program, edge: f32) -> AnyElement {
    match &app.picture {
        Some(path) => img(path.clone()).flex_none().size(px(edge)).object_fit(ObjectFit::Contain).into_any_element(),
        None => app_icon(&app.id, edge).into_any_element(),
    }
}

/// Puts `app` beside `other`, which is before or after it, with those that are not in sight left where they are.
fn trade(pins: &mut [String], app: &str, other: &str) {
    let place = |name: &str| pins.iter().position(|pin| pin == name);
    if let (Some(a), Some(b)) = (place(app), place(other)) { pins.swap(a, b); }
}

impl Settings {
    pub fn body(&mut self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.page {
            "appearance" => self.appearance(p, cx),
            "panel" => self.panel(p, cx),
            "notifications" => self.notifications(p, cx),
            "sound" => self.sound(p, cx),
            "network" => self.network(p, window, cx),
            "bluetooth" => self.bluetooth(p, window, cx),
            "lock" => self.lock(p, window, cx),
            "keyboard" => self.keyboard(p, cx),
            _ => self.about(p, cx),
        }
    }

    fn toggle(&self, name: &'static str, note: &'static str, on: bool, p: &Palette, cx: &Context<Self>, change: impl Fn(&mut varco_preferences::Preferences) + 'static) -> AnyElement {
        let change = std::rc::Rc::new(change);
        setting("", name, note, switch(name, name, on, p).on_click(cx.listener(move |this, _, _, cx| {
            let change = change.clone();
            this.change(cx, move |prefs| change(prefs));
        })), p)
    }

    /// One of several, in a menu.
    fn select(&self, id: &'static str, name: &'static str, note: &'static str, options: &[&'static str], chosen: usize, p: &Palette, cx: &Context<Self>,
        change: impl Fn(usize, &mut varco_preferences::Preferences) + 'static) -> AnyElement {
        let (this, change) = (cx.entity(), std::rc::Rc::new(change));
        setting("", name, note, choice(id, name, options, chosen, p, move |i, _, cx| {
            let change = change.clone();
            this.update(cx, |this, cx| this.change(cx, move |prefs| change(i, prefs)));
        }), p)
    }

    fn appearance(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.prefs;
        let look = if prefs.automatic { 2 } else { usize::from(!prefs.light) };
        // One grid for both, but the three looks always stay on a line.
        let across = if self.wide < 480. { 2 } else { 4 };
        let wide = part(self.wide, across.max(3));
        let looks = ["Light", "Dark", "Automatic"].into_iter().enumerate().map(|(i, name)| {
            picture(("look", i), name.into(), i == look, wide, looks(i, wide), p)
                .on_click(cx.listener(move |this, _, _, cx| this.change(cx, |prefs| { prefs.automatic = i == 2; if i < 2 { prefs.light = i == 0; } })))
        });
        let now = prefs.background().to_owned();
        let wide = part(self.wide, across);
        let pick = |id: usize, value: String, label: String, face: AnyElement| {
            picture(("background", id), label, now == value, wide, face, p)
                .on_click(cx.listener(move |this, _, _, cx| { let value = value.clone(); this.change(cx, move |prefs| prefs.set_background(&value)); }))
        };
        let photo = |path: PathBuf| img(path).size_full().rounded(px(size::RADIUS)).object_fit(ObjectFit::Cover).into_any_element();
        let dark = p.dark;
        let own = BACKGROUNDS.iter().enumerate().map(|(i, (name, ..))| {
            let one = varco_preferences::Preferences { background: (*name).into(), ..Default::default() };
            let (top, bottom) = one.colours(dark);
            let face = match one.picture(dark) {
                Some(path) => photo(path),
                None => div().size_full().rounded(px(size::RADIUS)).bg(linear_gradient(165., linear_color_stop(rgb(top), 0.), linear_color_stop(rgb(bottom), 1.))).into_any_element(),
            };
            pick(i, (*name).to_owned(), title(name), face)
        });
        let theirs: Vec<_> = self.seen.pictures.iter().enumerate().map(|(i, path)| {
            pick(100 + i, path.display().to_string(), path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(), photo(path.clone()))
        }).collect();
        vec![
            section("Colours", p).into_any_element(),
            pictures_row().pt(px(2.)).children(looks).into_any_element(),
            words("Automatic is light from 7 to 19, dark in the evening.", p).into_any_element(),
            section("Background", p).into_any_element(),
            pictures_row().pt(px(2.)).children(own).into_any_element(),
            section("Your pictures", p).into_any_element(),
            if theirs.is_empty() { words(if self.ready { "Pictures you put in the Pictures folder appear here." } else { "" }, p).into_any_element() } else { pictures_row().pt(px(2.)).children(theirs).into_any_element() },
        ]
    }

    fn panel(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.prefs;
        // The panel shows only what is installed.
        let pins: Vec<&Program> = prefs.pins.iter().filter_map(|pin| self.seen.apps.iter().find(|app| app.id == *pin)).collect();
        let rows = pins.iter().enumerate().map(|(i, app)| {
            let side = |id: &'static str, glyph: &str, label: &'static str, other: Option<&&Program>| {
                let (app, other) = (app.id.clone(), other.map(|other| other.id.clone()));
                // By its name: the focus goes along with the app.
                tool(ElementId::from(SharedString::from(format!("{id}-{app}"))), glyph, label, other.is_some(), p).when_some(other, |el, other| el.on_click(cx.listener(move |this, _, _, cx| {
                    let (app, other) = (app.clone(), other.clone());
                    this.change(cx, move |prefs| trade(&mut prefs.pins, &app, &other));
                })))
            };
            let (id, name) = (app.id.clone(), app.name.clone());
            div().flex().items_center().gap(px(12.)).h(px(44.)).child(face(app, 22.)).child(div().flex_1().min_w_0().truncate().child(app.name.clone()))
                .child(div().flex().flex_none()
                    .child(side("up", "arrow-up", "Before", i.checked_sub(1).and_then(|i| pins.get(i))))
                    .child(side("down", "arrow-down", "After", pins.get(i + 1)))
                    .child(tool(ElementId::from(SharedString::from(format!("unpin-{id}"))), "x", "Take out of the panel", true, p).on_click(cx.listener(move |this, _, _, cx| {
                        let (id, before) = (id.clone(), this.prefs.pins.clone());
                        this.change(cx, move |prefs| prefs.pins.retain(|pin| *pin != id));
                        if this.message.is_none() { this.say(format!("{name} is out of the panel."), Some(before), cx); }
                    }))))
                .into_any_element()
        });
        vec![
            section("Panel", p).into_any_element(),
            group([
                self.select("edge", "Position", "", &["Bottom", "Top"], usize::from(!prefs.bottom), p, cx, |i, prefs| prefs.bottom = i == 0),
                self.select("hours", "Clock", "Hours of the day", &["24 hours", "12 hours"], usize::from(prefs.twelve_hour), p, cx, |i, prefs| prefs.twelve_hour = i == 1),
                self.toggle("Seconds", "", prefs.seconds, p, cx, |prefs| prefs.seconds = !prefs.seconds),
            ], p).into_any_element(),
            section("Apps in the panel", p).into_any_element(),
            group(rows, p).into_any_element(),
            words("To add one, click it in Start with the right button, or choose it there and press Ctrl+P. Super+1 to 9 open them in this order.", p).into_any_element(),
            section("Desktop", p).into_any_element(),
            group([
                self.toggle("Files on the desktop", "What is in your Desktop folder", prefs.desktop_files, p, cx, |prefs| prefs.desktop_files = !prefs.desktop_files),
                setting("", "Every choice about the desktop", "Your files and passwords stay", danger("ask", "Reset…", p).on_click(cx.listener(|this, _, window, cx| this.ask(Question::Reset, window, cx))), p),
            ], p).into_any_element(),
        ]
    }

    fn notifications(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            group([
                self.toggle("Do not disturb", "Notifications go straight to the list, without popping up. Urgent ones still appear.", self.prefs.quiet, p, cx, |prefs| prefs.quiet = !prefs.quiet),
                setting("", "Open the list", "Or click the clock", key("Super+V", p), p),
            ], p).into_any_element(),
        ]
    }

    pub fn protect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (first, second, old) = (self.secret.read(cx).value().to_string(), self.again.read(cx).value().to_string(), self.old.read(cx).value().to_string());
        let account = password::of_account();
        if account && old.is_empty() { return self.old.update(cx, |input, cx| input.focus(window, cx)) }
        if first.is_empty() { return self.secret.update(cx, |input, cx| input.focus(window, cx)) }
        if second.is_empty() {
            self.again.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if first != second {
            self.message = Some((Tone::Bad, "The two passwords are not the same.".into()));
            self.again.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            return cx.notify();
        }
        self.message = None;
        if account {
            self.changing = false;
            self.wipe(window, cx);
            self.focus.focus(window, cx);
            // It takes its time, more when the password of now is wrong.
            let done = cx.background_executor().spawn(async move { password::change(&old, &first) });
            return cx.spawn(async move |this, cx| {
                let result = done.await;
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok(()) => this.say("This is now the password of the computer.", None, cx),
                        Err(error) => this.message = Some((Tone::Bad, format!("The password did not change. {error}"))),
                    }
                    cx.notify();
                });
            }).detach();
        }
        match password::set(&first) {
            Ok(()) => self.say("The screen now asks for this password.", None, cx),
            Err(error) => self.message = Some((Tone::Bad, format!("Could not save the password: {error}"))),
        }
        self.changing = false;
        self.wipe(window, cx);
        // The fields are gone, and the keys with them.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn lock(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let (set, account) = (password::is_set(), password::of_account());
        const AFTER: [u32; 5] = [0, 5, 10, 20, 60];
        let after = AFTER.iter().rposition(|minutes| *minutes <= self.prefs.lock_after).unwrap_or(0);
        let editing = !set || self.changing;
        let written = |input: &Entity<component::input::InputState>| div().flex_1().min_w(px(170.)).child(field(input, Some("key-round"), input.read(cx).focus_handle(cx).is_focused(window), p));
        let actions = div().flex().gap(px(size::GAP)).when(!editing, |el| el
            .when(!account, |el| el.child(button("remove", "Remove", false, p).on_click(cx.listener(|this, _, window, cx| {
                this.message = None;
                this.focus.focus(window, cx);
                match password::remove() { Ok(()) => this.say("The screen no longer asks for a password.", None, cx), Err(error) => this.message = Some((Tone::Bad, error.to_string())) }
                cx.notify();
            }))))
            .child(button("change", "Change", false, p).on_click(cx.listener(move |this, _, window, cx| {
                this.changing = true;
                this.secret.update(cx, |input, cx| {
                    input.set_placeholder("New password", window, cx);
                    input.focus(window, cx);
                });
                if account { this.old.update(cx, |input, cx| input.focus(window, cx)); }
                cx.notify();
            }))));
        let row = setting("", if account { "Asked at the start and by the lock screen" } else if set { "Asked by the lock screen" } else { "No password" }, if set { "" } else { "Any key opens the locked screen" }, actions, p);
        vec![
            section("Password", p).into_any_element(),
            div().child(row).when(editing, |el| el.child(div().flex().flex_wrap().items_center().gap(px(size::GAP)).pt(px(2.)).pb(px(8.))
                .when(account, |el| el.child(written(&self.old))).child(written(&self.secret)).child(written(&self.again))
                .child(div().flex().gap(px(size::GAP))
                    .when(set, |el| el.child(button("cancel", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| {
                        (this.changing, this.message) = (false, None);
                        this.wipe(window, cx);
                        this.focus.focus(window, cx);
                        cx.notify();
                    }))))
                    .child(button("save", "Set password", true, p).on_click(cx.listener(|this, _, window, cx| this.protect(window, cx))))))).into_any_element(),
            words(if account { "It is the password of your account. The one of an encrypted disk is another, and does not change with it." } else { "It keeps out who passes by while you are away. It does not encrypt your files." }, p).into_any_element(),
            section("When you are away", p).into_any_element(),
            group([
                self.select("after", "Lock after", if set { "Without a key or the mouse" } else { "Once there is a password" }, &["Never", "5 minutes", "10 minutes", "20 minutes", "1 hour"], after, p, cx, |i, prefs| prefs.lock_after = AFTER[i]),
                setting("", "Lock now", "", key("Super+L", p), p),
            ], p).into_any_element(),
        ]
    }

    fn keyboard(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let chosen = KEYBOARDS.iter().position(|(code, _)| *code == self.prefs.keyboard).unwrap_or(0);
        let names: Vec<_> = KEYBOARDS.iter().map(|(_, name)| *name).collect();
        let mut all = vec![
            section("Writing", p).into_any_element(),
            group([self.select("layout", "Layout", "", &names, chosen, p, cx, |i, prefs| prefs.keyboard = KEYBOARDS[i].0.into())], p).into_any_element(),
        ];
        for (name, keys) in KEYS {
            all.push(section(name, p).into_any_element());
            all.push(group(keys.iter().map(|(name, keys)| div().flex().items_center().gap(px(12.)).min_h(px(36.)).py(px(4.)).child(div().flex_1().min_w_0().child(*name)).child(key(keys, p)).into_any_element()), p).into_any_element());
        }
        all
    }

    fn about(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(about) = &self.seen.about else { return Vec::new() };
        match (self.inner, &about.notes) {
            (Some(Inner::Notes), Some(notes)) => return crate::notes::view(notes, p),
            (Some(Inner::Before), _) => return self.before(p, cx),
            _ => {}
        }
        let rows = about.rows.iter().map(|(name, value)| setting("", *name, "", div().max_w_full().text_color(p.muted).child(value.clone()), p));
        let mut all = vec![
            // The arch has 6 of its 48 free at each side: without them it stands on the line of the words below.
            div().flex().items_center().gap(px(10.)).pt(px(14.)).pb(px(18.)).child(icon("mark", 48., p.text).ml(px(-6.)))
                .child(div().flex_1().min_w_0().child(div().text_size(px(size::PAGE)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child("Varco OS"))
                    .child(div().text_color(p.muted).child(about.version.as_ref().map_or("Development version".to_owned(), |version| format!("Version {version}")))))
                .when(about.notes.is_some(), |el| el.child(button("notes", "What is new", false, p).on_click(cx.listener(|this, _, window, cx| this.show(Some(Inner::Notes), window, cx))))).into_any_element(),
        ];
        if about.temporary == Some(true) {
            all.push(banner(Tone::Warning, "This is a live session: files in the home folder are lost when it ends. Start it with a data disk to keep them.", p).mb(px(8.)).into_any_element());
        }
        if let Some(name) = &about.before {
            all.push(group([setting("", name.clone(), "The system before Varco OS is still on this disk", button("before", "Open", false, p).on_click(cx.listener(|this, _, window, cx| {
                this.show(Some(Inner::Before), window, cx);
                this.look_before(cx);
            })), p)], p).mb(px(8.)).into_any_element());
        }
        all.push(group(rows, p).into_any_element());
        all.push(words("Free software, under the MPL 2.0. The programs it is made with keep their own licenses, in /usr/share/doc.", p).into_any_element());
        if about.temporary == Some(false) { all.push(words("Your home folder is on its own disk and stays between sessions.", p).into_any_element()); }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::{BETWEEN, part, trade};

    #[test]
    fn pictures_fill_the_page_at_every_width() {
        assert_eq!((part(604., 4), part(368., 2)), (136., 174.));
        for room in 300..=720 {
            for many in 2..=4 { assert!(many as f32 * (part(room as f32, many) + BETWEEN) - BETWEEN <= room as f32); }
        }
    }

    #[test]
    fn an_app_moves_past_the_one_in_sight() {
        let mut pins = ["files", "gone", "mail"].map(str::to_owned);
        trade(&mut pins, "mail", "files");
        assert_eq!(pins, ["mail", "gone", "files"]);
        trade(&mut pins, "mail", "nowhere");
        assert_eq!(pins, ["mail", "gone", "files"]);
    }
}

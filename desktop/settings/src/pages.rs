//! The pages about the desktop itself. Those about devices are in `devices.rs`.

use std::{fs, path::{Path, PathBuf}, time::SystemTime};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{BACKGROUNDS, KEYBOARDS, password};
use varco_ui::controls::{Tone, banner, button, group, danger, field, heading, icon, key, reachable, tabs, setting, switch};
use varco_ui::theme::{Palette, size};

use crate::window::Settings;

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

impl Settings {
    pub fn body(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.page {
            "appearance" => self.appearance(p, cx),
            "panel" => self.panel(p, cx),
            "notifications" => self.notifications(p, cx),
            "sound" => self.sound(p, cx),
            "network" => self.network(p, window, cx),
            "bluetooth" => self.bluetooth(p, window, cx),
            "lock" => self.lock(p, window, cx),
            "keyboard" => self.keyboard(p, cx),
            _ => self.about(p),
        }
    }

    fn toggle(&self, glyph: &str, name: &'static str, note: &'static str, on: bool, p: &Palette, cx: &Context<Self>, change: impl Fn(&mut varco_preferences::Preferences) + 'static) -> AnyElement {
        let change = std::rc::Rc::new(change);
        setting(glyph, name, note, switch(name, name, on, p).on_click(cx.listener(move |this, _, _, cx| {
            let change = change.clone();
            this.change(cx, move |prefs| change(prefs));
        })), p)
    }

    fn appearance(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.prefs;
        let this = cx.entity();
        let look = if prefs.automatic { 2 } else { usize::from(!prefs.light) };
        let look = tabs("look", &[("sun", "Light"), ("moon", "Dark"), ("contrast", "Automatic")], look, p, move |i, _, cx| this.update(cx, |this, cx| {
            this.change(cx, |prefs| { prefs.automatic = i == 2; if i < 2 { prefs.light = i == 0; } });
        }));
        let now = prefs.background().to_owned();
        let pick = |id: usize, name: String, label: String, picture: AnyElement| {
            let chosen = now == name;
            let ring = if chosen { p.accent } else { transparent_black() };
            reachable(div().id(("background", id)).role(Role::RadioButton).aria_label(label.clone()), p).flex().flex_col().gap(px(6.)).w(px(150.)).rounded(px(size::FLOAT))
                .child(div().w_full().h(px(94.)).p(px(3.)).rounded(px(size::FLOAT)).border_2().border_color(ring)
                    .child(div().size_full().rounded(px(size::RADIUS)).overflow_hidden().child(picture)))
                .child(div().flex().items_center().justify_center().gap(px(5.)).text_size(px(size::SMALL)).text_color(if chosen { p.accent } else { p.muted })
                    .when(chosen, |el| el.child(icon("check", 13., p.accent))).child(div().truncate().child(label)))
                .on_click(cx.listener(move |this, _, _, cx| { let name = name.clone(); this.change(cx, move |prefs| prefs.set_background(&name)); }))
        };
        let photo = |path: PathBuf| img(path).size_full().rounded(px(size::RADIUS)).object_fit(ObjectFit::Cover).into_any_element();
        let dark = p.dark;
        let own = BACKGROUNDS.iter().enumerate().map(|(i, (name, top, bottom))| {
            let own = varco_preferences::Preferences { background: (*name).into(), ..Default::default() }.picture(dark);
            let picture = match own {
                Some(path) => photo(path),
                _ => div().size_full().rounded(px(size::RADIUS)).bg(linear_gradient(165., linear_color_stop(rgb(*top), 0.), linear_color_stop(rgb(*bottom), 1.))).into_any_element(),
            };
            pick(i, (*name).to_owned(), title(name), picture)
        });
        let theirs: Vec<_> = self.seen.pictures.iter().enumerate().map(|(i, path)| {
            pick(100 + i, path.display().to_string(), path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(), photo(path.clone()))
        }).collect();
        let none = theirs.is_empty();
        let grid = || div().flex().flex_wrap().gap(px(12.));
        vec![
            group([setting("palette", "Colours", if prefs.automatic { "Light from 7 to 19, dark in the evening" } else { "Of the desktop and of every app" }, look, p)], p).into_any_element(),
            heading("Background", p).mt(px(8.)).into_any_element(),
            grid().children(own).into_any_element(),
            heading("Your pictures", p).mt(px(8.)).into_any_element(),
            if none { div().text_color(p.muted).child("Pictures you put in the Pictures folder appear here.").into_any_element() } else { grid().children(theirs).into_any_element() },
        ]
    }

    fn panel(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.prefs;
        let (edge, hours, reset) = (cx.entity(), cx.entity(), self.sure);
        vec![
            group([
                setting("panel-bottom", "Position", "", tabs("edge", &[("", "Bottom"), ("", "Top")], usize::from(!prefs.bottom), p,
                    move |i, _, cx| edge.update(cx, |this, cx| this.change(cx, |prefs| prefs.bottom = i == 0))), p),
                self.toggle("folder", "Files on the desktop", "What is in your Desktop folder", prefs.desktop_files, p, cx, |prefs| prefs.desktop_files = !prefs.desktop_files),
            ], p).into_any_element(),
            heading("Clock", p).mt(px(8.)).into_any_element(),
            group([
                setting("clock", "Hours", "", tabs("hours", &[("", "24 hours"), ("", "12 hours")], usize::from(prefs.twelve_hour), p,
                    move |i, _, cx| hours.update(cx, |this, cx| this.change(cx, |prefs| prefs.twelve_hour = i == 1))), p),
                self.toggle("activity", "Seconds", "", prefs.seconds, p, cx, |prefs| prefs.seconds = !prefs.seconds),
            ], p).into_any_element(),
            heading("Apps in the panel", p).mt(px(8.)).into_any_element(),
            div().text_color(p.muted).child("In Start, click an app with the right button, or choose it and press Ctrl+P, to keep it in the panel. The keys Super+1 to 9 open them in their order.").into_any_element(),
            div().mt(px(10.)).flex().items_center().gap(px(8.)).map(|row| if reset {
                row.child(div().flex_1().child("Put back every choice about the desktop? Your files and passwords stay."))
                    .child(button("keep", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| { this.sure = false; cx.notify(); })))
                    .child(danger("reset", "Reset", p).on_click(cx.listener(|this, _, _, cx| { this.sure = false; this.change(cx, |prefs| *prefs = Default::default()); })))
            } else {
                row.child(button("ask", "Reset the desktop…", false, p).on_click(cx.listener(|this, _, _, cx| { this.sure = true; cx.notify(); })))
            }).into_any_element(),
        ]
    }

    fn notifications(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            group([self.toggle("bell-off", "Do not disturb", "Notifications go straight to the list, without popping up. Urgent ones still appear.", self.prefs.quiet, p, cx, |prefs| prefs.quiet = !prefs.quiet)], p).into_any_element(),
            div().flex().items_center().gap(px(8.)).text_color(p.muted).child("The list opens from the clock, or with").child(key("Super+V", p)).into_any_element(),
        ]
    }

    pub fn protect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (first, second) = (self.secret.read(cx).value().to_string(), self.again.read(cx).value().to_string());
        if first.is_empty() { return }
        if second.is_empty() {
            self.again.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if first != second {
            self.message = Some((Tone::Bad, "The two passwords are not the same.".into()));
            return cx.notify();
        }
        self.message = Some(match password::set(&first) {
            Ok(()) => (Tone::Good, "The screen now asks for this password.".into()),
            Err(error) => (Tone::Bad, format!("Could not save the password: {error}")),
        });
        self.sure = false;
        self.wipe(window, cx);
        cx.notify();
    }

    fn lock(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let set = password::is_set();
        let this = cx.entity();
        const AFTER: [u32; 5] = [0, 5, 10, 20, 60];
        let after = AFTER.iter().rposition(|minutes| *minutes <= self.prefs.lock_after).unwrap_or(0);
        let after = tabs("after", &[("", "Never"), ("", "5 min"), ("", "10 min"), ("", "20 min"), ("", "1 hour")], after, p,
            move |i, _, cx| this.update(cx, |this, cx| this.change(cx, |prefs| prefs.lock_after = AFTER[i])));
        let editing = !set || self.sure;
        let focused = |input: &Entity<component::input::InputState>| input.read(cx).focus_handle(cx).is_focused(window);
        let mut rows = vec![setting(if set { "lock" } else { "lock-open" }, "Password", if set { "Asked by the lock screen" } else { "Without one, any key opens the locked screen" },
            div().flex().gap(px(8.)).when(set && !editing, |el| el
                .child(button("change", "Change", false, p).on_click(cx.listener(|this, _, _, cx| { this.sure = true; cx.notify(); })))
                .child(button("remove", "Remove", false, p).on_click(cx.listener(|this, _, _, cx| {
                    this.message = Some(match password::remove() { Ok(()) => (Tone::Info, "The screen no longer asks for a password.".into()), Err(error) => (Tone::Bad, error.to_string()) });
                    cx.notify();
                })))), p)];
        if editing {
            rows.push(div().flex().items_center().gap(px(8.)).p(px(size::PAD))
                .child(div().flex_1().child(field(&self.secret, Some("key-round"), focused(&self.secret), p)))
                .child(div().flex_1().child(field(&self.again, Some("key-round"), focused(&self.again), p)))
                .when(set, |el| el.child(button("cancel", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| { this.sure = false; this.wipe(window, cx); cx.notify(); }))))
                .child(button("save", "Set password", true, p).on_click(cx.listener(|this, _, window, cx| this.protect(window, cx)))).into_any_element());
        }
        vec![
            group(rows, p).into_any_element(),
            group([setting("clock", "Lock after", if set { "Without a key or the mouse" } else { "Once there is a password" }, after, p)], p).into_any_element(),
            div().flex().items_center().gap(px(8.)).text_color(p.muted).child("Lock the screen at any time with").child(key("Super+L", p)).into_any_element(),
            banner(Tone::Info, "The password keeps out who passes by while you are away. It does not encrypt your files.", p).into_any_element(),
        ]
    }

    fn keyboard(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let chosen = if self.prefs.keyboard.is_empty() { "us" } else { &self.prefs.keyboard };
        let layouts = KEYBOARDS.iter().map(|(code, name)| {
            let on = *code == chosen;
            let hover = p.hover;
            reachable(div().id(*code).role(Role::RadioButton).aria_label(*name), p).flex().items_center().gap(px(6.)).h(px(30.)).px(px(11.)).rounded(px(size::RADIUS))
                .border_1().border_color(if on { p.accent } else { p.line })
                .map(|el| if on { el.bg(p.selected).font_weight(FontWeight::MEDIUM) } else { el.hover(move |s| s.bg(hover)) })
                .when(on, |el| el.child(icon("check", 13., p.accent))).child(*name)
                .on_click(cx.listener(move |this, _, _, cx| this.change(cx, |prefs| prefs.keyboard = (*code).into())))
        });
        let mut all = vec![heading("Layout", p).into_any_element(), div().flex().flex_wrap().gap(px(7.)).children(layouts).into_any_element()];
        for (name, keys) in KEYS {
            all.push(heading(*name, p).mt(px(8.)).into_any_element());
            all.push(group(keys.iter().map(|(name, keys)| div().flex().items_center().h(px(40.)).px(px(size::PAD)).child(div().flex_1().child(*name)).child(key(keys, p)).into_any_element()), p).into_any_element());
        }
        all
    }

    fn about(&self, p: &Palette) -> Vec<AnyElement> {
        let Some(about) = &self.seen.about else { return Vec::new() };
        let rows = about.rows.iter().map(|(glyph, name, value)| setting(glyph, *name, "", div().max_w(px(380.)).text_color(p.muted).text_right().child(value.clone()), p));
        let mut all = vec![
            div().flex().items_center().gap(px(16.)).py(px(6.)).child(varco_ui::controls::app_icon("varco", 60.))
                .child(div().child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child("Varco OS")).child(div().text_color(p.muted).child("Development version. Free software, under the MPL 2.0."))).into_any_element(),
            group(rows, p).into_any_element(),
        ];
        match about.temporary {
            Some(true) => all.push(banner(Tone::Warning, "This is a live session: files in the home folder are lost when it ends. Start it with a data disk to keep them.", p).into_any_element()),
            Some(false) => all.push(banner(Tone::Good, "Your home folder is on its own disk and stays between sessions.", p).into_any_element()),
            None => {}
        }
        all
    }
}

//! The displays: where they stand, and how each is set.

use std::{path::PathBuf, time::Duration};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences as config;
use varco_system::monitor::{self, Lamp};
use varco_ui::controls::{Tone, button, choice, dialog, group, icon, reachable, setting, slider, switch};
use varco_ui::theme::{Palette, size};
use varco_windows::{Session, displays::{self, Display}};

use crate::pages::{section, words};
use crate::window::Settings;

/// Seconds to say that a change can be seen. Without an answer it goes back.
const TRIAL: u32 = 15;
/// How high the drawing of the displays is.
const HIGH: f32 = 220.;

/// A change that waits for an answer.
pub struct Trial {
    before: String,
    left: u32,
    _clock: Task<()>,
}

/// What the page keeps between two drawings.
#[derive(Default)]
pub struct Places {
    /// The display whose settings are in sight, by its plug.
    chosen: Option<String>,
    /// The display under the mouse, where it was taken and where it is now.
    held: Option<(usize, Point<Pixels>, Point<Pixels>)>,
    pub trial: Option<Trial>,
    lamps: Vec<Lamp>,
    /// A light is being set, and the last one wanted meanwhile.
    lighting: bool,
    wanted: Option<(String, f32)>,
}

fn file() -> std::io::Result<PathBuf> { Ok(config::folder()?.join("displays.kdl")) }

pub fn read() -> Vec<Display> {
    let (Some(session), Ok(file)) = (Session::current(), file()) else { return Vec::new() };
    session.every_display(&file).unwrap_or_default()
}

fn hertz(rate: u32) -> String {
    let rate = f64::from(rate) / 1000.;
    if (rate - rate.round()).abs() < 0.1 { format!("{rate:.0} Hz") } else { format!("{rate:.1} Hz") }
}

impl Settings {
    /// Asks the displays for their light, once: it takes them a moment.
    pub fn find_lamps(&mut self, cx: &mut Context<Self>) {
        let look = cx.background_executor().spawn(async { monitor::lamps() });
        cx.spawn(async move |this, cx| {
            let lamps = look.await;
            let _ = this.update(cx, |this, cx| { this.places.lamps = lamps; cx.notify(); });
        }).detach();
    }

    /// Sets the last light that was wanted. The cable is slow: those in between are left out.
    fn light(&mut self, cx: &mut Context<Self>) {
        if self.places.lighting { return }
        let Some((plug, light)) = self.places.wanted.take() else { return };
        let Some(lamp) = self.places.lamps.iter().find(|lamp| lamp.plug == plug).cloned() else { return };
        self.places.lighting = true;
        let set = cx.background_executor().spawn(async move { lamp.set(light).map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let done = set.await;
            let _ = this.update(cx, |this, cx| {
                this.places.lighting = false;
                if let Err(error) = done { this.message = Some((Tone::Bad, error)); }
                this.light(cx);
                cx.notify();
            });
        }).detach();
    }

    /// Sets the displays as they are on the page. `ask`: the picture may be gone, so it goes back by
    /// itself when nobody says that it is there.
    fn arrange(&mut self, ask: bool, cx: &mut Context<Self>) {
        let (Some(session), Ok(file)) = (Session::current(), file()) else { return };
        match session.arrange(&self.seen.displays, &file) {
            Ok(before) if ask => {
                let clock = cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let more = this.update(cx, |this, cx| {
                        let Some(trial) = &mut this.places.trial else { return false };
                        trial.left -= 1;
                        let more = trial.left > 0;
                        if !more { this.go_back(cx); }
                        cx.notify();
                        more
                    });
                    if !more.unwrap_or(false) { return }
                });
                // The first state is the one to go back to, whatever was tried after it.
                let before = self.places.trial.take().map_or(before, |trial| trial.before);
                self.places.trial = Some(Trial { before, left: TRIAL, _clock: clock });
            }
            Ok(_) => {}
            Err(error) => self.message = Some((Tone::Bad, format!("The displays cannot be set: {error}"))),
        }
        self.look(cx);
        cx.notify();
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(trial) = self.places.trial.take() else { return };
        let (Some(session), Ok(file)) = (Session::current(), file()) else { return };
        if let Err(error) = session.restore(&trial.before, &file) { self.message = Some((Tone::Bad, error.to_string())); }
        self.look(cx);
        cx.notify();
    }

    fn alter(&mut self, i: usize, cx: &mut Context<Self>, change: impl FnOnce(&mut Display)) {
        if i >= self.seen.displays.len() { return }
        displays::change(&mut self.seen.displays, i, change);
        self.arrange(true, cx);
    }

    /// The question after a change, over the window.
    pub fn trial(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let trial = self.places.trial.as_ref()?;
        let note = format!("Without an answer the displays go back to how they were in {} second{}.", trial.left, if trial.left == 1 { "" } else { "s" });
        Some(dialog("Keep these settings?", note, None, [
            button("back", "Go back", false, p).on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
            button("keep", "Keep", true, p).on_click(cx.listener(|this, _, _, cx| { this.places.trial = None; cx.notify(); })),
        ], p))
    }

    /// The displays as they stand, each to be dragged to its place.
    fn map(&self, chosen: usize, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let all = &self.seen.displays;
        let on: Vec<_> = all.iter().enumerate().filter(|(_, display)| display.on).collect();
        let end = |side: fn(&Display) -> i32| on.iter().map(|(_, display)| side(display)).max().unwrap_or(1).max(1) as f32;
        let (wide, high) = (end(|d| d.at.0 + d.size().0), end(|d| d.at.1 + d.size().1));
        // Room around them, to drag one to the other side.
        let unit = ((self.wide - 80.) / wide).min((HIGH - 60.) / high);
        let (left, top) = ((self.wide - wide * unit) / 2., (HIGH - high * unit) / 2.);
        let held = self.places.held;
        let several = on.len() > 1;
        let screens: Vec<_> = on.iter().map(|&(i, display)| {
            let (mut x, mut y) = (left + display.at.0 as f32 * unit, top + display.at.1 as f32 * unit);
            let moving = held.filter(|(k, ..)| *k == i);
            if let Some((_, from, to)) = moving { x += f32::from(to.x - from.x); y += f32::from(to.y - from.y); }
            let (w, h) = (display.size().0 as f32 * unit, display.size().1 as f32 * unit);
            let plug = display.plug.clone();
            reachable(div().id(("display", i)).role(Role::RadioButton).aria_label(display.label.clone()).aria_toggled(if i == chosen { Toggled::True } else { Toggled::False }), p)
                .absolute().left(px(x + 2.)).top(px(y + 2.)).w(px(w - 4.)).h(px(h - 4.)).rounded(px(size::RADIUS)).overflow_hidden()
                .flex().flex_col().items_center().justify_center().gap(px(2.)).px(px(6.))
                .bg(p.page).border_color(if i == chosen { p.accent } else { p.line }).map(|el| if i == chosen { el.border_2() } else { el.border_1() })
                .when(several, |el| el.cursor_grab()).when(moving.is_some(), |el| el.opacity(0.85))
                .child(div().max_w_full().truncate().font_weight(FontWeight::MEDIUM).child(display.label.clone()))
                .when(display.main && several, |el| el.child(div().text_size(px(size::SMALL)).text_color(p.muted).child("Main")))
                .on_click({ let plug = plug.clone(); cx.listener(move |this, _, _, cx| { this.places.chosen = Some(plug.clone()); cx.notify(); }) })
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.places.chosen = Some(plug.clone());
                    if several { this.places.held = Some((i, event.position, event.position)); }
                    cx.notify();
                }))
        }).collect();
        // The one that is dragged lies over the others.
        let (over, under): (Vec<_>, Vec<_>) = screens.into_iter().zip(&on).partition(|(_, (i, _))| held.is_some_and(|(k, ..)| k == *i));
        let drop = move |this: &mut Self, cx: &mut Context<Self>| {
            let Some((i, from, to)) = this.places.held.take() else { return };
            let (x, y) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
            if x.hypot(y) > 4. && let Some(display) = this.seen.displays.get(i) {
                let wanted = (display.at.0 + (x / unit) as i32, display.at.1 + (y / unit) as i32);
                displays::place(&mut this.seen.displays, i, wanted);
                this.arrange(false, cx);
            }
            cx.notify();
        };
        div().id("map").relative().w_full().h(px(HIGH)).rounded(px(size::FLOAT)).bg(p.side).overflow_hidden()
            .children(under.into_iter().chain(over).map(|(screen, _)| screen))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| if let Some((_, _, to)) = &mut this.places.held {
                if event.dragging() { *to = event.position } else { this.places.held = None }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |this, _, _, cx| drop(this, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |this, _, _, cx| drop(this, cx)))
    }

    pub fn displays(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let all = &self.seen.displays;
        let i = self.places.chosen.as_ref().and_then(|plug| all.iter().position(|display| display.plug == *plug))
            .or_else(|| all.iter().position(|display| display.main)).unwrap_or(0);
        let Some(display) = all.get(i) else {
            return if self.ready { vec![varco_ui::controls::empty("monitor", "No displays to set", "They can be changed in the session of Varco OS.", p).h(px(self.high)).into_any_element()] } else { Vec::new() };
        };
        let mut page = Vec::new();
        let off = all.iter().filter(|display| !display.on).count();
        if all.len() > 1 {
            page.push(self.map(i, p, cx).into_any_element());
            page.push(words("Drag a display to where it stands on your desk.", p).into_any_element());
            // Those that are off are not in the drawing.
            if off > 0 {
                page.push(section("Connected, and off", p).into_any_element());
                page.push(group(all.iter().enumerate().filter(|(_, display)| !display.on).map(|(k, display)| {
                    setting("monitor", display.label.clone(), display.plug.clone(), button(("on", k), "Turn on", false, p).on_click(cx.listener(move |this, _, _, cx| {
                        this.alter(k, cx, |display| { display.on = true; display.at = (i32::MAX / 4, 0); });
                    })), p)
                }), p).into_any_element());
            }
        }
        if !display.on { return page }
        let this = cx.entity();
        let pick = |change: fn(&mut Display, usize)| { let this = this.clone(); move |k: usize, _: &mut Window, cx: &mut App| this.update(cx, |this, cx| this.alter(i, cx, |display| change(display, k))) };
        let now = display.modes.get(display.mode).copied();
        let mut rows = Vec::new();
        if let Some(now) = now {
            let sizes = display.sizes();
            let names: Vec<_> = sizes.iter().map(|(w, h)| {
                let own = display.modes.iter().any(|mode| mode.own && (mode.wide, mode.high) == (*w, *h));
                format!("{w} × {h}{}", if own && sizes.len() > 1 { "  (its own)" } else { "" })
            }).collect();
            let at = sizes.iter().position(|size| *size == (now.wide, now.high)).unwrap_or(0);
            rows.push(setting("", "Resolution", "", choice("size", "Resolution", &names, at, p, pick(|display, k| {
                let size = display.sizes()[k];
                if let Some(mode) = display.rates(size).first() { display.mode = *mode; }
            })), p));
            let rates = display.rates((now.wide, now.high));
            let names: Vec<_> = rates.iter().map(|mode| hertz(display.modes[*mode].rate)).collect();
            let at = rates.iter().position(|mode| display.modes[*mode].rate.abs_diff(now.rate) < 10).unwrap_or(0);
            rows.push(setting("", "Refresh rate", "Higher is smoother", choice("rate", "Refresh rate", &names, at, p, pick(|display, k| {
                let Some(now) = display.modes.get(display.mode) else { return };
                display.mode = display.rates((now.wide, now.high))[k];
            })), p));
        }
        let scales = display.scales();
        let names: Vec<_> = scales.iter().map(|scale| format!("{:.0}%", scale * 100.)).collect();
        let at = scales.iter().position(|scale| (scale - display.scale).abs() < 0.01).unwrap_or(0);
        rows.push(setting("", "Scale", "How large text and windows are", choice("scale", "Scale", &names, at, p, pick(|display, k| display.scale = display.scales()[k])), p));
        // Against the clock in the file, and as people turn a display here.
        rows.push(setting("", "Rotation", "", choice("turn", "Rotation", &["None", "To the right", "Upside down", "To the left"], usize::from((4 - display.turns) % 4), p, pick(|display, k| display.turns = (4 - k as u8) % 4)), p));
        if let Some(on) = display.smooth {
            rows.push(setting("", "Variable refresh rate", "While a game or a video fills the display", switch("smooth", "Variable refresh rate", on, p).on_click(cx.listener(move |this, _, _, cx| {
                this.alter(i, cx, |display| display.smooth = Some(!on));
            })), p));
        }
        if let Some(lamp) = self.places.lamps.iter().find(|lamp| lamp.plug == display.plug) {
            let plug = lamp.plug.clone();
            let this = this.clone();
            rows.push(setting("", "Brightness", "", div().flex().items_center().w(px(if self.wide < 440. { self.wide } else { 280. })).child(
                slider("light", "Brightness", lamp.light, p, move |value, _, cx| this.update(cx, |this, cx| {
                    if let Some(lamp) = this.places.lamps.iter_mut().find(|lamp| lamp.plug == plug) { lamp.light = value; }
                    this.places.wanted = Some((plug.clone(), value));
                    this.light(cx);
                    cx.notify();
                }))), p));
        }
        if all.len() > 1 {
            let main = display.main;
            rows.push(setting("", "Main display", if main { "The desktop starts here" } else { "" }, if main { icon("check", 16., p.accent).into_any_element() } else {
                button("main", "Make it the main one", false, p).on_click(cx.listener(move |this, _, _, cx| {
                    for (k, display) in this.seen.displays.iter_mut().enumerate() { display.main = k == i; }
                    this.arrange(false, cx);
                })).into_any_element()
            }, p));
            if all.len() - off > 1 {
                rows.push(setting("", "Use this display", "", switch("use", "Use this display", true, p).on_click(cx.listener(move |this, _, _, cx| this.alter(i, cx, |display| display.on = false))), p));
            }
        }
        page.push(section_named(&display.label, p).into_any_element());
        page.push(group(rows, p).into_any_element());
        page
    }
}

fn section_named(name: &str, p: &Palette) -> Div { varco_ui::controls::heading(name.to_owned(), p).pt(px(20.)).pb(px(4.)) }

#[cfg(test)]
mod tests {
    #[test]
    fn rates_as_people_say_them() {
        assert_eq!(super::hertz(59_997), "60 Hz");
        assert_eq!(super::hertz(143_856), "143.9 Hz");
        assert_eq!(super::hertz(74_500), "74.5 Hz");
    }
}

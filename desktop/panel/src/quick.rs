//! Quick settings: what one changes often, one click from the panel. A device that is not there has
//! no place here.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::start;
use varco_system::{bluetooth, network};
use varco_ui::controls::{icon, reachable, rule, slider, switch, tool};
use varco_ui::theme::{Palette, size};

use crate::{bar::{network_glyph, network_words, sound_glyph}, desk::{self, desk}, popup};

pub struct Quick { _follow: Subscription }

type Act = Box<dyn Fn(&mut App)>;

/// Something that is on or off, with the page of Settings that has the rest of it.
struct Line { id: &'static str, glyph: &'static str, name: &'static str, note: String, on: Option<bool>, act: Act, page: Option<&'static str> }

fn none(_: &mut App) {}

impl Quick {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let desk = desk(cx);
        desk::work(cx, || Ok(()));
        Self { _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
    }

    fn line(line: Line, p: &Palette) -> Div {
        let act = std::rc::Rc::new(line.act);
        let ink = if line.on == Some(false) { p.muted } else { p.text };
        let hover = p.hover;
        let words = div().id(line.id).flex().flex_1().min_w_0().items_center().gap(px(14.)).h(px(32.)).px(px(10.)).rounded(px(size::RADIUS))
            .child(icon(line.glyph, 16., ink))
            .child(div().flex().flex_1().min_w_0().gap(px(6.)).child(div().flex_none().child(line.name)).child(div().min_w_0().truncate().text_color(p.muted).child(line.note)));
        // The words lead to the list of networks or devices; where there is none, they are part of the switch.
        let words = match line.page {
            Some(page) => reachable(words.role(Role::Button).aria_label(format!("{} settings", line.name)), p).hover(move |s| s.bg(hover)).child(icon("chevron-right", 15., p.muted))
                .on_click(move |_, _, cx| { popup::close(cx); desk::launch(start::settings(page), cx); }),
            None => { let act = act.clone(); words.on_click(move |_, _, cx| act(cx)) }
        };
        div().flex().flex_none().items_center().gap(px(4.)).h(px(40.)).pr(px(10.)).child(words)
            .children(line.on.map(|on| switch((line.id, 1usize), line.name, on, p).on_click(move |_, _, cx| act(cx))))
    }
}

impl Render for Quick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let p = desk.palette();
        let status = desk.status.clone();
        let (quiet, dark, automatic) = (desk.prefs.quiet, desk.dark(), desk.prefs.automatic);
        let mut lines = vec![match status.network.wifi {
            Some(on) => Line {
                id: "wifi", glyph: if on { "wifi" } else { "wifi-off" }, name: "Wi-Fi", on: Some(on), page: Some("network"),
                note: if on { network_words(&status.network.link) } else { String::new() }, act: Box::new(move |cx| desk::work(cx, move || network::set_wifi(!on))),
            },
            None => Line { id: "network", glyph: network_glyph(&status.network.link), name: "Network", on: None, page: Some("network"), note: network_words(&status.network.link), act: Box::new(none) },
        }];
        if let Some((on, connected)) = status.bluetooth.clone() {
            lines.push(Line {
                id: "bluetooth", glyph: if on { "bluetooth" } else { "bluetooth-off" }, name: "Bluetooth", on: Some(on), page: Some("bluetooth"), note: connected.filter(|_| on).unwrap_or_default(),
                act: Box::new(move |cx| desk::work(cx, move || bluetooth::read().map_or(Ok(()), |seen| seen.set(!on)))),
            });
        }
        lines.push(Line { id: "quiet", glyph: "bell-off", name: "Do not disturb", note: String::new(), on: Some(quiet), page: None,
            act: Box::new(move |cx| desk::change(cx, move |prefs| prefs.quiet = !quiet)) });
        lines.push(Line { id: "dark", glyph: "moon", name: "Dark", note: if automatic { "By the hour" } else { "" }.into(), on: Some(dark), page: None,
            act: Box::new(move |cx| desk::change(cx, move |prefs| { prefs.automatic = false; prefs.light = dark; })) });
        let level = |glyph: AnyElement, control: Stateful<Div>, value: f32| div().flex().flex_none().items_center().gap(px(7.)).h(px(36.)).pl(px(3.)).pr(px(10.)).child(glyph).child(control)
            .child(div().w(px(34.)).text_right().text_size(px(size::SMALL)).text_color(p.muted).child(format!("{:.0}%", value * 100.)));
        let offer = desk.offer();
        let sliders = status.sound.is_some() || status.light.is_some();
        div().id("quick").flex().flex_col().min_h_0().flex_shrink_1().overflow_y_scroll().p(px(6.))
            .children(status.sound.map(|now| {
                let value = if now.muted { 0. } else { now.volume };
                level(tool("mute", sound_glyph(now), if now.muted { "Sound on" } else { "Sound off" }, true, &p).on_click(move |_, _, cx| desk::mute(!now.muted, cx)).into_any_element(),
                    slider("volume", "Volume", value, &p, |value, _, cx| desk::volume(value, cx)), value)
            }))
            .children(status.light.map(|light| level(div().flex().flex_none().items_center().justify_center().size(px(30.)).child(icon("sun", 16., p.text.opacity(0.78))).into_any_element(),
                slider("light", "Screen light", light, &p, |value, _, cx| desk::light(value, cx)), light)))
            .when(sliders, |el| el.child(rule(&p)))
            .children(lines.into_iter().map(|line| Self::line(line, &p)))
            .child(rule(&p))
            .when(desk.temporary, |el| el.child(div().flex_none().px(px(10.)).pt(px(4.)).pb(px(6.)).text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted)
                .child("Files here are lost when the session ends")))
            .child(div().flex().flex_none().items_center().h(px(34.)).pl(px(9.))
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(13.)).text_size(px(size::SMALL)).text_color(p.muted)
                    .when_some(status.battery, |el, battery| el.child(icon(battery.glyph(), 18., p.text)).child(div().truncate().child(battery.words()))))
                .child(tool("settings", "settings", "Settings  Super+I", true, &p).on_click(|_, _, cx| { popup::close(cx); desk::launch(start::settings(""), cx); }))
                .when(offer.lock, |el| el.child(tool("lock", "lock", "Lock the screen  Super+L", true, &p).on_click(|_, _, cx| desk::ask(start::Ask::Lock, cx))))
                .child(tool("power", "power", "Log out or shut down  Super+Shift+E", true, &p).on_click(|_, _, cx| desk::ask(start::Ask::Leave, cx))))
    }
}

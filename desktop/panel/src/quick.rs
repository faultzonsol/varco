//! Quick settings: what one changes often, one click from the panel. A device that is not there has
//! no place here.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::start;
use varco_system::{bluetooth, network};
use varco_ui::controls::{icon, reachable, reachable_on, slider, small, tip, tool};
use varco_ui::theme::{Palette, size};
use varco_windows::Session;

use crate::{bar::{network_glyph, network_words, sound_glyph}, desk::{self, desk}, popup::{self, Popup}};

pub struct Quick { _follow: Subscription }

type Act = Box<dyn Fn(&mut App)>;

struct Tile { id: &'static str, glyph: &'static str, name: &'static str, note: String, on: bool, act: Act, page: Option<&'static str> }

impl Quick {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let desk = desk(cx);
        desk::work(cx, || Ok(()));
        Self { _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
    }

    fn tile(tile: Tile, p: &Palette) -> Div {
        let (on, act) = (tile.on, tile.act);
        let hover = if on { p.accent.opacity(0.88) } else { p.pressed };
        let (ink, note) = if on { (p.on_accent, p.on_accent.opacity(0.85)) } else { (p.text, p.muted) };
        let stop = |el| if on { reachable_on(el, p.accent, p.on_accent) } else { reachable(el, p) };
        let body = stop(div().id(tile.id).role(Role::Switch).aria_label(tile.name).aria_toggled(if on { Toggled::True } else { Toggled::False }))
            .flex().items_center().gap(px(11.)).size_full().pl(px(13.)).pr(px(if tile.page.is_some() { 34. } else { 10. })).rounded(px(size::CARD))
            .bg(if on { p.accent } else { p.hover }).hover(move |s| s.bg(hover)).text_color(ink)
            .child(icon(tile.glyph, 18., ink))
            .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).line_height(px(17.)).child(tile.name))
                .when(!tile.note.is_empty(), |el| el.child(div().truncate().text_size(px(11.5)).line_height(px(15.)).text_color(note).child(tile.note))))
            .on_click(move |_, _, cx| act(cx));
        div().relative().flex_1().min_w_0().h(px(58.)).child(body).when_some(tile.page, |el, page| el.child(
            div().absolute().right(px(6.)).top(px(17.)).child(
                stop(div().id((tile.id, 1usize)).role(Role::Button).aria_label(format!("{} settings", tile.name))).flex().items_center().justify_center().size(px(24.)).rounded(px(6.))
                    .hover(move |s| s.bg(ink.opacity(0.14))).child(icon("chevron-right", 15., ink)).tooltip(tip(format!("{} settings", tile.name)))
                    .on_click(move |_, _, cx| { popup::close(cx); desk::launch(start::settings(page), cx); }),
            ),
        ))
    }
}

impl Render for Quick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let p = desk.palette();
        let status = desk.status.clone();
        let (quiet, dark, automatic) = (desk.prefs.quiet, desk.dark(), desk.prefs.automatic);
        let mut tiles = vec![match status.network.wifi {
            Some(on) => Tile {
                id: "wifi", glyph: if on { "wifi" } else { "wifi-off" }, name: "Wi-Fi", on, page: Some("network"),
                note: if on { network_words(&status.network.link) } else { "Off".into() }, act: Box::new(move |cx| desk::work(cx, move || network::set_wifi(!on))),
            },
            None => Tile {
                id: "network", glyph: network_glyph(&status.network.link), name: "Network", on: false, page: None, note: network_words(&status.network.link),
                act: Box::new(|cx| { popup::close(cx); desk::launch(start::settings("network"), cx); }),
            },
        }];
        if let Some((on, connected)) = status.bluetooth.clone() {
            tiles.push(Tile {
                id: "bluetooth", glyph: if on { "bluetooth" } else { "bluetooth-off" }, name: "Bluetooth", on, page: Some("bluetooth"),
                note: connected.unwrap_or_else(|| if on { "On" } else { "Off" }.into()),
                act: Box::new(move |cx| desk::work(cx, move || bluetooth::read().map_or(Ok(()), |seen| seen.set(!on)))),
            });
        }
        tiles.push(Tile { id: "quiet", glyph: if quiet { "bell-off" } else { "bell" }, name: "Do not disturb", note: if quiet { "Kept in the list" } else { "Off" }.into(), on: quiet,
            act: Box::new(move |cx| desk::change(cx, move |prefs| prefs.quiet = !quiet)), page: None });
        tiles.push(Tile { id: "dark", glyph: "moon", name: "Dark mode", note: if automatic { "Automatic" } else if dark { "On" } else { "Off" }.into(), on: dark,
            act: Box::new(move |cx| desk::change(cx, move |prefs| { prefs.automatic = false; prefs.light = dark; })), page: None });
        let mut rows = Vec::new();
        let mut rest = tiles.into_iter().peekable();
        while rest.peek().is_some() {
            let pair: Vec<_> = rest.by_ref().take(2).map(|tile| Self::tile(tile, &p)).collect();
            rows.push(div().flex().gap(px(8.)).children(pair));
        }
        let line = |glyph: Stateful<Div>, control: Stateful<Div>, value: f32| div().flex().items_center().gap(px(8.)).h(px(36.)).child(glyph).child(control)
            .child(div().w(px(38.)).text_right().text_size(px(size::SMALL)).text_color(p.muted).child(format!("{:.0}%", value * 100.)));
        let offer = desk.offer();
        let shot = matches!(desk.session, Some(Session::Niri));
        div().flex().flex_col()
            .child(div().flex().flex_col().gap(px(8.)).p(px(14.)).children(rows)
                .when(status.sound.is_some() || status.light.is_some(), |el| el.pb(px(10.))
                    .children(status.sound.map(|level| line(
                        small("mute", sound_glyph(level), if level.muted { "Sound on" } else { "Sound off" }, &p).size(px(30.)).on_click(move |_, _, cx| desk::mute(!level.muted, cx)),
                        slider("volume", "Volume", if level.muted { 0. } else { level.volume }, &p, |value, _, cx| desk::volume(value, cx)), if level.muted { 0. } else { level.volume },
                    )))
                    .children(status.light.map(|light| line(
                        div().id("light-icon").flex().items_center().justify_center().size(px(30.)).child(icon("sun", 16., p.muted)),
                        slider("light", "Screen light", light, &p, |value, _, cx| desk::light(value, cx)), light,
                    )))))
            .child(div().flex().items_center().gap(px(4.)).h(px(50.)).px(px(12.)).border_t_1().border_color(p.line).bg(p.bar).rounded_b(px(size::FLOAT - 1.))
                .child(div().flex_1().min_w_0().flex().items_center().gap(px(8.)).pl(px(4.)).text_size(px(size::SMALL)).text_color(p.muted)
                    .when_some(status.battery, |el, battery| el.child(icon(battery.glyph(), 18., p.muted)).child(div().truncate().child(battery.words()))))
                .when(shot, |el| el.child(tool("shot", "camera", "Take a screenshot", true, &p).on_click(|_, _, cx| { popup::close(cx); desk::windows(cx, Session::screenshot); })))
                .child(tool("settings", "settings", "Settings", true, &p).on_click(|_, _, cx| { popup::close(cx); desk::launch(start::settings(""), cx); }))
                .when(offer.lock, |el| el.child(tool("lock", "lock", "Lock the screen", true, &p).on_click(|_, _, cx| desk::ask(start::Ask::Lock, cx))))
                .child(tool("power", "power", "Log out or shut down", true, &p).on_click(|_, _, cx| popup::toggle(Popup::Power, None, cx))))
    }
}

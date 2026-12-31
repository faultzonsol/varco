//! What floats for a moment and never takes the keyboard: notifications, the volume after its key,
//! the name of a button of the panel.

use std::time::Duration;

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{app_icon, icon};
use varco_ui::theme::{self, Palette, size as sizes};

use crate::{bar, bus::Note, center::{ANSWERS, card}, desk::{Desk, desk, shut}};

#[derive(Default)]
pub struct Floats { toasts: Option<(Pixels, AnyWindowHandle)>, osd: Option<(WindowHandle<Message>, bool)>, tip: Option<AnyWindowHandle> }

#[derive(Clone, Debug, PartialEq)]
pub enum Osd { Level(&'static str, f32), Text(&'static str, String) }

fn options(name: &str, display: Option<DisplayId>, size: Size<Pixels>, anchor: Anchor, margin: (f32, f32, f32, f32)) -> WindowOptions {
    WindowOptions {
        titlebar: None, focus: false, display_id: display, app_id: Some("varco-popup".into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), size))),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: format!("varco-{name}"), layer: Layer::Overlay, anchor, exclusive_zone: Some(px(0.)),
            margin: Some((px(margin.0), px(margin.1), px(margin.2), px(margin.3))), keyboard_interactivity: KeyboardInteractivity::None, ..Default::default()
        }),
        ..Default::default()
    }
}

const TOAST: f32 = 340.;
/// Between two cards, and around them for their shadow.
const APART: f32 = 8.;
const ROOM: f32 = 14.;

/// A shadow that ends before the edge of these small surfaces, which would cut a wider one.
fn near(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow { blur_radius: px(8.), ..BoxShadow::new(px(0.), px(3.), black().opacity(if p.dark { 0.4 } else { 0.16 })) }]
}

/// The icon of who sent it.
pub fn picture(note: &Note, desk: &Desk) -> AnyElement {
    let app = desk.apps.iter().find(|app| app.id == note.entry || app.name == note.app);
    app.map_or_else(|| app_icon("", 20.).into_any_element(), |app| bar::picture(app, 20.))
}

/// How high the card is drawn: the surface is as large as what is on it, or it would take clicks
/// meant for the windows behind.
fn height(note: &Note, cx: &App) -> f32 {
    // The card without its borders, margins, icon and the space after it.
    let mut wrapper = cx.text_system().line_wrapper(font(varco_ui::assets::FONT), px(sizes::TEXT));
    let lines: usize = note.body.lines().map(|line| wrapper.wrap_line(&[LineFragment::text(line)], px(TOAST - 66.), Default::default()).count() + 1).sum();
    let body = if note.body.is_empty() { 0. } else { 18. * lines.clamp(1, 3) as f32 };
    let answers = if note.actions.iter().any(|(key, _)| key != "default") { ANSWERS } else { 0. };
    // Its own margins, and those of the plate with the outline.
    20. + 18. + body + answers + 10.
}

/// Shows, changes or takes away the cards after a change of the list.
pub fn toasts(cx: &mut App) {
    let shared = desk(cx);
    let (high, open) = { let desk = shared.read(cx); (desk.toasts.iter().map(|(note, _)| height(note, cx) + APART).sum::<f32>(), desk.floats.toasts) };
    if high == 0. {
        if let Some((_, window)) = open { shared.update(cx, |desk, _| desk.floats.toasts = None); shut(window, cx); }
        return;
    }
    // Room for the shadow at the left and below.
    let high = px(high + ROOM);
    if let Some((before, window)) = open {
        if before != high {
            // The view asks for its new size as it draws.
            shared.update(cx, |desk, cx| { desk.floats.toasts = Some((high, window)); cx.notify(); });
        }
        return;
    }
    let bottom = shared.read(cx).prefs.bottom;
    let edge = if bottom { Anchor::BOTTOM } else { Anchor::TOP };
    let options = options("notes", None, size(px(TOAST + EDGE + ROOM), high), Anchor::RIGHT | edge, (0., 0., 0., 0.));
    match cx.open_window(options, |_, cx| cx.new(|cx| Toasts { asked: (px(0.), 0), _follow: cx.observe(&desk(cx), |_, _, cx| cx.notify()) })) {
        Ok(window) => shared.update(cx, |desk, _| desk.floats.toasts = Some((high, window.into()))),
        Err(error) => eprintln!("Could not show a notification: {error}"),
    }
}

struct Toasts { asked: (Pixels, u8), _follow: Subscription }

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk: &Desk = shared.read(cx);
        let (p, bottom) = (desk.palette(), desk.prefs.bottom);
        // A size asked for while the compositor still confirms the last one is lost, and what is
        // drawn after that is of the old size: ask again, but not for ever.
        if let Some((high, _)) = desk.floats.toasts && window.viewport_size().height != high {
            if self.asked.0 != high { self.asked = (high, 0); }
            if self.asked.1 < 20 {
                self.asked.1 += 1;
                window.on_next_frame(move |window, _| window.resize(size(px(TOAST + EDGE + ROOM), high)));
                window.request_animation_frame();
            }
        }
        // A new card that the surface has no room for yet would be cut: it waits for the size asked
        // above, and those that are there do not move meanwhile.
        let mut room = f32::from(window.viewport_size().height) - ROOM;
        let fit = desk.toasts.iter().rev().take_while(|(note, _)| { room -= height(note, cx) + APART; room >= -1. }).count();
        let cards: Vec<_> = desk.toasts.iter().skip(desk.toasts.len() - fit).map(|(note, _)| {
            // The card lights up under the pointer: what is behind it stays opaque.
            div().flex().flex_col().flex_none().w(px(TOAST)).h(px(height(note, cx))).p(px(4.)).rounded(px(sizes::FLOAT)).border_1().border_color(p.edge).bg(p.over).shadow(near(&p))
                .child(card(note, desk.time(note.at), picture(note, desk), &p))
        }).collect();
        theme::apply(&p, cx);
        // Against the corner: the margins of the surface keep the cards 8 from the panel and the edge.
        div().child(varco_ui::titlebar::pointer_watch()).size_full().flex().flex_col().items_end().when(bottom, |el| el.justify_end().pb(px(EDGE))).when(!bottom, |el| el.pt(px(EDGE))).pr(px(EDGE)).gap(px(APART))
            .text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(sizes::TEXT)).children(cards)
    }
}

/// From the panel and from the edge of the display.
const EDGE: f32 = 8.;

struct Message { what: Osd, end: Option<Task<()>> }

/// A level or a line of text in the middle of the screen, for a second or two.
pub fn osd(what: Osd, cx: &mut App) {
    let shared = desk(cx);
    let level = matches!(what, Osd::Level(..));
    if let Some((window, before)) = shared.read(cx).floats.osd {
        // A key held down moves the level that is already there.
        if level && before && window.update(cx, |message, _, cx| { message.what = what.clone(); message.end = None; cx.notify(); }).is_ok() { return }
        shut(window.into(), cx);
    }
    let wide = match &what {
        Osd::Level(..) => 250.,
        Osd::Text(_, text) => (text.chars().count() as f32 * 7.6 + 70.).clamp(220., 640.),
    };
    let edge = if shared.read(cx).prefs.bottom { Anchor::BOTTOM } else { Anchor::TOP };
    let opened = cx.open_window(options("osd", None, size(px(wide + 28.), px(76.)), edge, (28., 0., 28., 0.)), |_, cx| cx.new(|_| Message { what, end: None }));
    shared.update(cx, |desk, _| desk.floats.osd = opened.ok().map(|window| (window, level)));
}

impl Render for Message {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The time begins when it can be seen.
        if self.end.is_none() {
            let (time, this) = (if matches!(self.what, Osd::Level(..)) { 1300 } else { 4500 }, window.window_handle());
            self.end = Some(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_millis(time)).await;
                cx.update(|cx| cx.defer(move |cx| {
                    desk(cx).update(cx, |desk, _| if desk.floats.osd.is_some_and(|(window, _)| window.window_id() == this.window_id()) { desk.floats.osd = None });
                    shut(this, cx);
                }));
            }));
        }
        let p = desk(cx).read(cx).palette();
        let body = div().size_full().flex().items_center().gap(px(13.)).px(px(18.)).rounded(px(sizes::FLOAT)).border_1().border_color(p.edge).bg(p.over).shadow(near(&p));
        div().size_full().px(px(14.)).pt(px(6.)).pb(px(18.)).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(sizes::TEXT)).child(match &self.what {
            Osd::Level(glyph, value) => body.child(icon(glyph, 16., p.text))
                .child(div().flex_1().h(px(4.)).rounded_full().bg(p.selected).child(div().h_full().rounded_full().bg(p.accent).w(relative(value.clamp(0., 1.)))))
                .child(div().w(px(36.)).text_right().text_size(px(sizes::SMALL)).text_color(p.muted).child(format!("{:.0}%", *value * 100.))),
            Osd::Text(glyph, text) => body.child(icon(glyph, 16., p.warning)).child(div().flex_1().min_w_0().line_clamp(2).child(text.clone())),
        })
    }
}

struct Tip(SharedString);

/// `name` beside the panel, over the button at `x`.
pub fn tip(name: SharedString, x: Pixels, display: DisplayId, cx: &mut App) {
    hide_tip(cx);
    let shared = desk(cx);
    if shared.read(cx).popup.is_some() || name.is_empty() { return }
    let wide = (name.chars().count() as f32 * 7.2 + 26.).clamp(44., 380.);
    let (left, bottom) = { let desk = shared.read(cx); ((f32::from(x) - wide / 2.).max(6.), desk.prefs.bottom) };
    let screen = cx.displays().into_iter().find(|known| known.id() == display).map_or(f32::MAX, |display| f32::from(display.bounds().size.width));
    let left = left.min(screen - wide - 6.);
    let edge = if bottom { Anchor::BOTTOM } else { Anchor::TOP };
    let opened = cx.open_window(options("tip", Some(display), size(px(wide), px(30.)), Anchor::LEFT | edge, (6., 0., 6., left)), |_, cx| cx.new(|_| Tip(name)));
    if let Ok(window) = opened { shared.update(cx, |desk, _| desk.floats.tip = Some(window.into())); }
}

pub fn hide_tip(cx: &mut App) {
    if let Some(window) = desk(cx).update(cx, |desk, _| desk.floats.tip.take()) { shut(window, cx); }
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = desk(cx).read(cx).palette();
        div().size_full().flex().items_center().justify_center().px(px(8.)).rounded(px(sizes::RADIUS)).border_1().border_color(p.edge).bg(p.over).text_color(p.text)
            .font_family(varco_ui::assets::FONT).text_size(px(sizes::SMALL)).child(div().truncate().child(self.0.clone())).when(self.0.is_empty(), |el| el.invisible())
    }
}

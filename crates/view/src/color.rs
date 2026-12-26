//! The panel of a page's colour field: the field is the page's, the panel is the view's. The
//! page has each colour as the person goes over it, and the last one when the panel closes;
//! Esc gives it back the one it had.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::Input;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_api::Command;

use crate::menu::{card, floating};
use crate::view::PageView;

/// Hue, saturation and value, 0 to 1. Kept apart from the colour itself: a grey has no hue, and
/// the panel would jump to red going over one.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
}

impl Hsv {
    fn of(rgb: [u8; 3]) -> Self {
        let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let h = hue(r, g, b);
        Hsv { h, s: if max > 0.0 { (max - min) / max } else { 0.0 }, v: max }
    }

    fn rgb(self) -> [u8; 3] {
        // How far each channel is from full, by how far the hue is from it.
        [5.0, 3.0, 1.0].map(|channel| {
            let k = (channel + self.h * 6.0) % 6.0;
            let c = self.v - self.v * self.s * k.min(4.0 - k).clamp(0.0, 1.0);
            (c * 255.0).round() as u8
        })
    }
}

/// The hue of a colour, 0 for a grey.
fn hue(r: f32, g: f32, b: f32) -> f32 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d == 0.0 {
        return 0.0;
    }
    let sixths = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    sixths / 6.0
}

fn hex(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb;
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The colour of "#1a2b3c", "1a2b3c" or "#abc".
fn typed(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().trim_start_matches('#');
    let digits: Vec<u8> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    match digits[..] {
        [r, g, b] => Some([r * 17, g * 17, b * 17]),
        [a, b, c, d, e, f] => Some([a * 16 + b, c * 16 + d, e * 16 + f]),
        _ => None,
    }
}

fn paint(color: [u8; 3]) -> Hsla {
    let [r, g, b] = color.map(u32::from);
    rgb(r << 16 | g << 8 | b).into()
}

/// What of the panel is dragged.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Saturation across, value up.
    Shade,
    Hue,
}

#[derive(Clone, Copy)]
struct ColorDrag(Part);

/// What a drag shows under the pointer: nothing.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) struct ColorPanel {
    color: Hsv,
    /// Under the field, in window coordinates.
    at: Point<Pixels>,
}

impl ColorPanel {
    pub fn new(value: [u8; 3], at: Point<Pixels>) -> Self {
        ColorPanel { color: Hsv::of(value), at }
    }
}

impl PageView {
    pub(crate) fn open_color(&mut self, value: [u8; 3], at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.color = Some(ColorPanel::new(value, at));
        self.write_color(hex(value), window, cx);
    }

    /// Closed: with the colour it shows, or as it was before.
    pub(crate) fn color_done(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.color.take() {
            let value = keep.then(|| panel.color.rgb());
            self.send(Command::Color { tab: self.tab, value, done: true }, cx);
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Another colour under the pointer, or by the keys.
    fn color_to(&mut self, color: Hsv, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.color else { return };
        if panel.color == color {
            return;
        }
        panel.color = color;
        let value = color.rgb();
        self.write_color(hex(value), window, cx);
        self.send(Command::Color { tab: self.tab, value: Some(value), done: false }, cx);
        cx.notify();
    }

    fn write_color(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.color_text.update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// The field with the colour's digits was typed in.
    pub(crate) fn color_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let (Some(value), Some(panel)) = (typed(text), &mut self.color) else { return };
        if panel.color.rgb() != value {
            panel.color = Hsv::of(value);
            self.send(Command::Color { tab: self.tab, value: Some(value), done: false }, cx);
            cx.notify();
        }
    }

    /// The keys while the panel is open: the arrows move in the square.
    pub(crate) fn color_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Hsv { h, s, v }) = self.color.as_ref().map(|panel| panel.color) else { return };
        let to = |s: f32, v: f32| Hsv { h, s: s.clamp(0.0, 1.0), v: v.clamp(0.0, 1.0) };
        match key {
            "escape" => self.color_done(false, window, cx),
            "enter" | "space" | "tab" => self.color_done(true, window, cx),
            "left" => self.color_to(to(s - 0.01, v), window, cx),
            "right" => self.color_to(to(s + 0.01, v), window, cx),
            "up" => self.color_to(to(s, v + 0.01), window, cx),
            "down" => self.color_to(to(s, v - 0.01), window, cx),
            _ => {}
        }
    }

    fn color_dragged(&mut self, part: Part, at: Point<Pixels>, area: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(color) = self.color.as_ref().map(|panel| panel.color) else { return };
        let along = |at: Pixels, from: Pixels, size: Pixels| {
            (f32::from(at - from) / f32::from(size).max(1.0)).clamp(0.0, 1.0)
        };
        let x = along(at.x, area.origin.x, area.size.width);
        let y = along(at.y, area.origin.y, area.size.height);
        let color = match part {
            Part::Shade => Hsv { s: x, v: 1.0 - y, ..color },
            Part::Hue => Hsv { h: x, ..color },
        };
        self.color_to(color, window, cx);
    }

    /// A part one presses or drags, `inside` it what it shows and its thumb at `x`, `y`.
    fn color_part(
        &self,
        part: Part,
        height: Pixels,
        inside: Vec<Div>,
        (x, y): (f32, f32),
        shown: [u8; 3],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        const THUMB: Pixels = px(14.0);
        let area = Rc::new(Cell::new(Bounds::default()));
        let measured = area.clone();
        let thumb = div()
            .absolute()
            .left(relative(x))
            .top(relative(y))
            .ml(-THUMB / 2.0)
            .mt(-THUMB / 2.0)
            .size(THUMB)
            .rounded_full()
            .border_2()
            .border_color(white())
            .bg(paint(shown))
            .shadow_md();
        div()
            .id(match part {
                Part::Shade => "color-shade",
                Part::Hue => "color-hue",
            })
            .relative()
            .h(height)
            .cursor_pointer()
            .children(inside)
            .child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0())
            .child(thumb)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.color_dragged(part, event.position, area.get(), window, cx);
                }),
            )
            .on_drag(ColorDrag(part), |_, _, _, cx| cx.new(|_| NoGhost))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<ColorDrag>, window, cx| {
                if event.drag(cx).0 == part {
                    this.color_dragged(part, event.event.position, event.bounds, window, cx);
                }
            }))
    }

    pub(crate) fn render_color(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (color, at) = self.color.as_ref().map(|panel| (panel.color, panel.at))?;
        let theme = cx.theme().clone();
        let full = |h| Hsv { h, s: 1.0, v: 1.0 }.rgb();
        let fade = |angle, from: Hsla, to: Hsla| {
            linear_gradient(angle, linear_color_stop(from, 0.0), linear_color_stop(to, 1.0))
        };
        let layer = || div().absolute().inset_0().rounded(px(8.0));
        let shade = vec![
            layer().bg(paint(full(color.h))),
            layer().bg(fade(90.0, white(), white().opacity(0.0))),
            layer().bg(fade(0.0, black(), black().opacity(0.0))),
        ];
        let hues = (0..6).map(|sixth| {
            let (from, to) = (sixth as f32 / 6.0, (sixth + 1) as f32 / 6.0);
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from))
                .w(relative(1.0 / 6.0))
                .when(sixth == 0, |el| el.rounded_l(px(6.0)))
                .when(sixth == 5, |el| el.rounded_r(px(6.0)))
                .bg(fade(90.0, paint(full(from)), paint(full(to))))
        });
        let shown = color.rgb();
        let text = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().size(px(24.0)).rounded(px(6.0)).border_1().border_color(theme.border).bg(paint(shown)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(12.0))
                    .child(Input::new(&self.color_text).appearance(false)),
            );
        let card = card(&theme)
            .w(px(220.0))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.color_done(false, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.color_done(true, window, cx)))
            .child(self.color_part(Part::Shade, px(130.0), shade, (color.s, 1.0 - color.v), shown, cx))
            .child(self.color_part(Part::Hue, px(12.0), hues.collect(), (color.h, 0.5), full(color.h), cx))
            .child(text);
        Some(floating(at, card))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_color_comes_back_from_hue_saturation_and_value() {
        for rgb in [[0, 0, 0], [255, 255, 255], [86, 61, 124], [255, 0, 0], [12, 200, 199], [250, 128, 1], [90, 90, 90]] {
            assert_eq!(Hsv::of(rgb).rgb(), rgb);
        }
    }

    #[test]
    fn a_color_as_people_type_it() {
        assert_eq!(typed("#1a2B3c"), Some([0x1a, 0x2b, 0x3c]));
        assert_eq!(typed(" fa0 "), Some([0xff, 0xaa, 0]));
        assert_eq!((typed("#12"), typed("red"), typed("")), (None, None, None));
        assert_eq!(hex([1, 171, 0]), "#01ab00");
    }
}

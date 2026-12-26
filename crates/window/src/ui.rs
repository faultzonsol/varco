//! The pieces the window is made of.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::Palette;

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(format!("own/{name}.svg")).flex_none().size(px(size)).text_color(color)
}

/// `Ctrl+T`, or `⌘T` on a Mac.
pub fn keys(key: &str) -> String {
    if cfg!(target_os = "macos") {
        key.replace("Ctrl+", "⌘").replace("Shift+", "⇧").replace("Alt+", "⌥")
    } else {
        key.to_owned()
    }
}

pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// A button of the toolbar.
pub fn tool(id: impl Into<ElementId>, name: &str, label: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    let (hover, pressed) = (p.hover, p.pressed);
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.0))
        .rounded(px(8.0))
        .child(icon(name, 17.0, if enabled { p.text.opacity(0.82) } else { p.faint.opacity(0.5) }))
        .when(enabled, |el| el.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
        .tooltip(tip(label))
}

/// A small one, inside something else.
pub fn small(id: impl Into<ElementId>, name: &str, label: &'static str, p: &Palette) -> Stateful<Div> {
    let hover = p.pressed;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(6.0))
        .child(icon(name, 14.0, p.muted))
        .hover(move |s| s.bg(hover))
        .tooltip(tip(label))
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, main: bool, p: &Palette) -> Stateful<Div> {
    if main { plate(id, label, p.accent, p.on_accent, p.accent.opacity(0.88)) } else { plate(id, label, p.hover, p.text, p.pressed) }
}

/// The button of what can't be undone.
pub fn danger(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    plate(id, label, p.danger, if p.dark { p.page } else { white() }, p.danger.opacity(0.88))
}

fn plate(id: impl Into<ElementId>, label: impl Into<SharedString>, bg: Hsla, ink: Hsla, over: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px(px(14.0))
        .rounded(px(8.0))
        .bg(bg)
        .text_color(ink)
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(over))
        .child(label.into())
}

pub fn shadow(p: &Palette) -> Vec<BoxShadow> {
    let layer = |y: f32, blur: f32, a: f32| BoxShadow {
        color: hsla(0.0, 0.0, 0.0, a),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    };
    if p.dark { vec![layer(10.0, 32.0, 0.45), layer(1.0, 3.0, 0.3)] } else { vec![layer(10.0, 32.0, 0.15), layer(1.0, 3.0, 0.07)] }
}

/// The plate of a menu or a panel over the page.
pub fn panel(p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .border_1()
        .border_color(p.line)
        .bg(p.over)
        .text_color(p.text)
        .text_size(px(13.0))
        .shadow(shadow(p))
        .occlude()
}

pub fn menu_row(id: impl Into<ElementId>, name: Option<&str>, label: impl Into<SharedString>, key: &str, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .hover(move |s| s.bg(hover))
        .children(name.map(|name| icon(name, 16.0, p.muted)))
        .child(div().flex_1().child(label.into()))
        .when(!key.is_empty(), |el| el.child(div().text_size(px(12.0)).text_color(p.muted).child(keys(key))))
}

/// `text` with what was typed in it stronger.
pub fn marked(typed: &str, text: String, p: &Palette) -> StyledText {
    let strong = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(p.text), ..HighlightStyle::default() };
    let marks = crate::suggest::marks(typed, &text);
    StyledText::new(text).with_highlights(marks.into_iter().map(|at| (at, strong)))
}

/// `12 sec left`
pub fn left(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} sec left"),
        60..3600 => format!("{} min left", seconds.div_ceil(60)),
        _ => format!("{} hr {} min left", seconds / 3600, seconds % 3600 / 60),
    }
}

pub fn rule(p: &Palette) -> Div {
    div().flex_none().h(px(1.0)).my(px(5.0)).bg(p.line)
}

/// A field of one line.
pub fn field(input: &Entity<InputState>, name: Option<&str>, focused: bool, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(34.0))
        .pl(px(if name.is_some() { 10.0 } else { 2.0 }))
        .rounded(px(9.0))
        .border_1()
        .border_color(if focused { p.accent } else { p.line })
        .bg(p.card)
        .children(name.map(|name| icon(name, 15.0, p.faint)))
        .child(Input::new(input).appearance(false).text_size(px(13.5)))
}

/// Whether what one sees of the icon is dark, asked once for each.
fn is_dark(icon: &Arc<RenderImage>) -> bool {
    thread_local! {
        static SEEN: RefCell<HashMap<ImageId, bool>> = RefCell::default();
    }
    SEEN.with_borrow_mut(|seen| {
        *seen.entry(icon.id).or_insert_with(|| {
            let (mut light, mut parts) = (0u64, 0u64);
            for px in icon.as_bytes(0).unwrap_or_default().chunks_exact(4) {
                light += px[..3].iter().map(|c| u64::from(*c)).sum::<u64>() * u64::from(px[3]);
                parts += u64::from(px[3]) * 3;
            }
            parts > 0 && light / parts < 70
        })
    })
}

/// A site's icon; without one, the first letter of its name on a colour of its own.
pub fn site_icon(icon: Option<Arc<RenderImage>>, host: &str, size: f32, p: &Palette) -> AnyElement {
    if let Some(icon) = icon {
        // A black icon on a dark window would not be seen: it goes on a light plate.
        let plate = p.dark && is_dark(&icon);
        let edge = if plate { size * 0.1 } else { 0.0 };
        return div()
            .flex_none()
            .size(px(size))
            .p(px(edge))
            .rounded(px(size * 0.22))
            .when(plate, |el| el.bg(hsla(0.0, 0.0, 0.93, 1.0)))
            .child(img(ImageSource::Render(icon)).size_full().rounded(px(size * 0.18)))
            .into_any_element();
    }
    let Some(letter) = host.chars().find(|c| c.is_alphanumeric()) else {
        return self::icon("globe", size, p.muted).into_any_element();
    };
    let hue = host.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % 360;
    let hue = hue as f32 / 360.0;
    let (bg, ink) = if p.dark { (hsla(hue, 0.35, 0.30, 1.0), hsla(hue, 0.7, 0.85, 1.0)) } else { (hsla(hue, 0.6, 0.89, 1.0), hsla(hue, 0.6, 0.33, 1.0)) };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size * 0.26))
        .bg(bg)
        .text_color(ink)
        .text_size(px(size * 0.56))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter.to_uppercase().to_string())
        .into_any_element()
}

pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement {
    icon("loader-circle", size, color).with_animation(id, Animation::new(Duration::from_millis(900)).repeat(), |el, t| {
        el.with_transformation(Transformation::rotate(percentage(t)))
    })
}

/// `12.4 MB`
pub fn bytes(n: u64) -> String {
    let units = ["B", "kB", "MB", "GB", "TB"];
    let (mut n, mut unit) = (n as f64, 0);
    while n >= 1000.0 && unit + 1 < units.len() {
        n /= 1000.0;
        unit += 1;
    }
    if unit == 0 { format!("{n} B") } else { format!("{n:.1} {}", units[unit]) }
}

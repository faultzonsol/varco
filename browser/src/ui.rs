//! Browser-specific controls and labels.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
pub use varco_ui::controls::*;
use varco_ui::controls;

use crate::theme::Palette;

/// [`controls::reachable`], in a chain: a stop of the Tab key that leaves the keys in the page when
/// the mouse presses it.
pub trait Reach {
    fn reach(self, p: &Palette) -> Self;
}

impl Reach for Stateful<Div> {
    fn reach(self, p: &Palette) -> Self {
        controls::reachable(self, p)
    }
}

/// A button of a row, seen when the pointer is on the row or the keys on the button.
pub fn quiet(button: Stateful<Div>, group: &'static str, p: &Palette) -> Stateful<Div> {
    let (wash, accent) = (p.selected, p.accent);
    button.opacity(0.0).group_hover(group, |s| s.opacity(1.0)).focus_visible(move |s| s.opacity(1.0).bg(wash).text_color(accent))
}

/// A row of a menu for what has a face of its own.
pub fn face_row(id: impl Into<ElementId>, p: &Palette) -> Stateful<Div> {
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
        .reach(p)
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

/// Whether what one sees of the icon is dark, asked once for each.
fn is_dark(icon: &Arc<RenderImage>) -> bool {
    thread_local! {
        static SEEN: RefCell<HashMap<ImageId, bool>> = RefCell::default();
    }
    SEEN.with_borrow_mut(|seen| {
        *seen.entry(icon.id).or_insert_with(|| {
            let (mut light, mut parts) = (0u64, 0u64);
            for px in icon.as_bytes(0).unwrap_or_default().as_chunks::<4>().0 {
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

//! The colours and the sizes of every Varco window. `crates/ui/README.md` says how to use them.
//!
//! Text reaches 4.5 to 1 on what is behind it (WCAG AA), `faint` left out: that is for icons and
//! lines alone.

use std::sync::LazyLock;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::assets;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Toolbars and other window chrome.
    pub bar: Hsla,
    /// The active tab.
    pub tab: Hsla,
    /// Text inputs at rest.
    pub field: Hsla,
    /// Content background.
    pub page: Hsla,
    /// Cards on them.
    pub card: Hsla,
    /// Menus and panels.
    pub over: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    /// The accent as a tint.
    pub wash: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
}

/// Sizes in pixels. Few of them, so that two windows side by side line up.
pub mod size {
    /// Text of notes, captions and counters.
    pub const SMALL: f32 = 12.0;
    /// Text of controls, lists and menus.
    pub const TEXT: f32 = 13.5;
    /// The name of a section or a dialog.
    pub const TITLE: f32 = 15.0;
    /// The name of a page.
    pub const PAGE: f32 = 21.0;

    /// Between things that belong together, and between groups.
    pub const GAP: f32 = 8.0;
    pub const PAD: f32 = 16.0;

    /// A button, a field, a choice.
    pub const CONTROL: f32 = 32.0;
    /// A line of a list.
    pub const ROW: f32 = 36.0;
    /// The list of places or pages beside the content.
    pub const SIDE: f32 = 200.0;

    /// Corners of controls, of cards, and of what floats over a window.
    pub const RADIUS: f32 = 8.0;
    pub const CARD: f32 = 12.0;
    pub const FLOAT: f32 = 14.0;
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn ca(hex: u32) -> Hsla {
    rgba(hex).into()
}

impl Palette {
    pub fn light() -> Self {
        Palette {
            dark: false,
            bar: c(0xf0f1f4),
            tab: c(0xffffff),
            field: c(0xffffff),
            page: c(0xf9f9fb),
            card: c(0xffffff),
            over: c(0xffffff),
            text: c(0x191b20),
            muted: c(0x5b606d),
            faint: c(0x8b919e),
            line: ca(0x0a102017),
            hover: ca(0x0a10200d),
            pressed: ca(0x0a102019),
            accent: c(0x2f56dc),
            on_accent: c(0xffffff),
            wash: ca(0x2f56dc17),
            danger: c(0xbf2534),
            warning: c(0x8a5000),
            success: c(0x127343),
        }
    }

    pub fn dark() -> Self {
        Palette {
            dark: true,
            bar: c(0x18191d),
            tab: c(0x2c2e35),
            field: c(0x26282e),
            page: c(0x1d1e23),
            card: c(0x26282e),
            over: c(0x2a2c33),
            text: c(0xf0f1f4),
            muted: c(0xadb2be),
            faint: c(0x757b89),
            line: ca(0xffffff17),
            hover: ca(0xffffff12),
            pressed: ca(0xffffff1f),
            accent: c(0x8aa8ff),
            on_accent: c(0x0d1633),
            wash: ca(0x8aa8ff22),
            danger: c(0xff7b84),
            warning: c(0xf0b355),
            success: c(0x5fd39a),
        }
    }

    /// What the desktop asks for. `VARCO_APPEARANCE=light` or `dark` decides for one program.
    pub fn system(appearance: WindowAppearance) -> Self {
        static FORCED: LazyLock<Option<bool>> = LazyLock::new(|| match std::env::var("VARCO_APPEARANCE").ok()?.as_str() {
            "dark" => Some(true),
            "light" => Some(false),
            _ => None,
        });
        if let Some(dark) = *FORCED {
            return if dark { Self::dark() } else { Self::light() };
        }
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            _ => Self::light(),
        }
    }
}

/// `p` in gpui-component's theme. There is one theme for all the windows, so each window puts
/// its own in before it draws. Changing it draws every window again, and two of different
/// colours would go on forever: each theme is made once, and then only put in its place.
pub fn apply(p: &Palette, cx: &mut App) {
    let theme = Theme::global(cx);
    if theme.is_dark() == p.dark && theme.colors.popover == p.over && theme.colors.primary == p.accent && theme.font_family == assets::FONT {
        return;
    }
    if let Some((_, theme, base)) = cx.default_global::<Made>().0.iter().find(|made| made.0 == *p).cloned() {
        cx.set_global(theme);
        cx.set_global(base);
        return;
    }
    let p = *p;
    Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        t.font_family = assets::FONT.into();
        t.font_size = px(size::TEXT);
        t.radius = px(size::RADIUS);
        t.focus_ring = false;
        let k = &mut t.colors;
        k.background = p.page;
        k.foreground = p.text;
        k.border = p.line;
        k.input = p.line;
        k.caret = p.accent;
        k.ring = p.accent;
        k.selection = p.accent.opacity(if p.dark { 0.36 } else { 0.24 });
        k.popover = p.over;
        k.popover_foreground = p.text;
        k.muted = p.hover;
        k.muted_foreground = p.muted;
        k.accent = p.hover;
        k.accent_foreground = p.text;
        k.primary = p.accent;
        k.primary_hover = p.accent.opacity(0.88);
        k.primary_foreground = p.on_accent;
        k.secondary = p.pressed;
        k.secondary_hover = p.pressed.opacity(1.4);
        k.secondary_foreground = p.text;
        k.window_border = p.line;
        k.table_head = p.hover;
        k.table_head_foreground = p.muted;
    });
    let made = (p, Theme::global(cx).clone(), cx.global::<base::Theme>().clone());
    cx.default_global::<Made>().0.push(made);
}

/// The themes made so far, one for each set of colours.
#[derive(Default)]
struct Made(Vec<(Palette, Theme, base::Theme)>);

impl Global for Made {}

#[cfg(test)]
mod tests {
    use super::Palette;
    use gpui_kit::{Hsla, Rgba, WindowAppearance};

    /// `ink` over `ground`, both opaque or not, as WCAG measures it.
    fn contrast(ink: Hsla, wash: Option<Hsla>, ground: Hsla) -> f32 {
        let mix = |over: Rgba, under: Rgba| {
            let one = |a: f32, b: f32| a * over.a + b * (1.0 - over.a);
            Rgba { r: one(over.r, under.r), g: one(over.g, under.g), b: one(over.b, under.b), a: 1.0 }
        };
        let ground = wash.map_or(ground.into(), |wash| mix(wash.into(), ground.into()));
        let light = |c: Rgba| {
            let one = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * one(c.r) + 0.7152 * one(c.g) + 0.0722 * one(c.b)
        };
        let (a, b) = (light(mix(ink.into(), ground)) + 0.05, light(ground) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_can_be_read_on_every_surface() {
        for p in [Palette::light(), Palette::dark()] {
            for ground in [p.bar, p.tab, p.field, p.page, p.card, p.over] {
                for wash in [None, Some(p.hover), Some(p.wash)] {
                    for (name, ink) in [("text", p.text), ("muted", p.muted), ("accent", p.accent)] {
                        let seen = contrast(ink, wash, ground);
                        assert!(seen >= 4.5, "{name} at {seen:.2} on {ground:?} with {wash:?}, dark: {}", p.dark);
                    }
                }
                for (name, ink) in [("danger", p.danger), ("warning", p.warning), ("success", p.success)] {
                    let seen = contrast(ink, None, ground);
                    assert!(seen >= 4.5, "{name} at {seen:.2} on {ground:?}, dark: {}", p.dark);
                }
            }
            assert!(contrast(p.on_accent, None, p.accent) >= 4.5);
        }
    }

    #[test]
    fn native_appearances_use_the_same_two_palettes() {
        use WindowAppearance::*;
        for appearance in [Light, VibrantLight] {
            assert_eq!(Palette::system(appearance), Palette::light());
        }
        for appearance in [Dark, VibrantDark] {
            assert_eq!(Palette::system(appearance), Palette::dark());
        }
    }
}

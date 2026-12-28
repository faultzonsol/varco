//! Text reaches 4.5 to 1 on what is behind it (WCAG AA), `faint` left out: that is for icons and
//! lines alone.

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
            bar: c(0xe9ebf0),
            tab: c(0xffffff),
            field: c(0xf8f9fb),
            page: c(0xf7f8fa),
            card: c(0xffffff),
            over: c(0xffffff),
            text: c(0x1b1d23),
            muted: c(0x565c6a),
            faint: c(0x8b919e),
            line: ca(0x0a10201a),
            hover: ca(0x0a10200f),
            pressed: ca(0x0a10201c),
            accent: c(0x2852de),
            on_accent: c(0xffffff),
            wash: ca(0x2852de1a),
            danger: c(0xbf2534),
            warning: c(0x8a5000),
            success: c(0x17824c),
        }
    }

    pub fn dark() -> Self {
        Palette {
            dark: true,
            bar: c(0x17181c),
            tab: c(0x2d2f37),
            field: c(0x23252b),
            page: c(0x1c1d22),
            card: c(0x25272e),
            over: c(0x282a31),
            text: c(0xf0f1f4),
            muted: c(0xa3a8b5),
            faint: c(0x757b89),
            line: ca(0xffffff17),
            hover: ca(0xffffff12),
            pressed: ca(0xffffff1f),
            accent: c(0x7ea0ff),
            on_accent: c(0x0d1633),
            wash: ca(0x7ea0ff24),
            danger: c(0xff7b84),
            warning: c(0xf0b355),
            success: c(0x5fd39a),
        }
    }

    pub fn system(appearance: WindowAppearance) -> Self {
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
        t.font_size = px(14.0);
        t.radius = px(8.0);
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
    use gpui_kit::WindowAppearance;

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

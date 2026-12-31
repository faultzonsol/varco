//! The colours and the sizes of every Varco window. `crates/ui/README.md` says how to use them.
//!
//! Text reaches 4.5 to 1 on what is behind it (WCAG AA), `faint` left out: that is for icons and
//! lines alone.

use std::sync::{Arc, LazyLock};

use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;

use crate::assets;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// What the window is about, and the bar over it.
    pub page: Hsla,
    /// The column of places, the desktop's panel, the browser's bar.
    pub side: Hsla,
    /// Menus, dialogs, what floats.
    pub over: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    /// Icons that weigh nothing. Never text.
    pub faint: Hsla,
    /// Between rows and groups.
    pub line: Hsla,
    /// Around windows and what floats.
    pub edge: Hsla,
    pub hover: Hsla,
    /// The chosen row or tab, the tool whose panel is open. Its text stays `text`.
    pub selected: Hsla,
    /// Fields, second buttons, notices.
    pub field: Hsla,
    /// Focus, caret, links, unread, switches and sliders. Never a button nor a row.
    pub accent: Hsla,
    /// The one main button, ticks, today, the message at the foot.
    pub fill: Hsla,
    pub on_fill: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
    pub folder: Hsla,
    /// Behind words that were searched.
    pub found: Hsla,
}

/// Sizes in pixels. Few of them, so that two windows side by side line up.
pub mod size {
    /// Text of notes, captions and keys.
    pub const SMALL: f32 = 12.0;
    /// Text of everything else.
    pub const TEXT: f32 = 13.0;
    /// The name of a dialog.
    pub const TITLE: f32 = 15.0;
    /// The one title of a page or a message.
    pub const PAGE: f32 = 20.0;

    /// Between things that belong together, and between groups.
    pub const GAP: f32 = 8.0;
    pub const PAD: f32 = 16.0;

    /// The top of a window.
    pub const BAR: f32 = 44.0;
    /// A button, a tool, a line of a menu.
    pub const CONTROL: f32 = 30.0;
    /// A field, a line of a list.
    pub const ROW: f32 = 32.0;
    /// The column of places beside the content.
    pub const SIDE: f32 = 200.0;
    /// A window narrower than this puts that column away: [`side_over`](crate::controls::side_over).
    pub const FOLD: f32 = 640.0;

    /// Corners of controls and rows, and of windows and what floats.
    pub const RADIUS: f32 = 6.0;
    pub const FLOAT: f32 = 10.0;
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
            page: c(0xffffff),
            side: c(0xf6f5f3),
            over: c(0xffffff),
            text: c(0x1c1b1a),
            muted: c(0x66645f),
            faint: c(0x8f8c86),
            line: ca(0x1c1b1917),
            edge: ca(0x1c1b1929),
            hover: ca(0x1c1b190b),
            selected: ca(0x1c1b1916),
            field: ca(0x1c1b190d),
            accent: c(0x2c54c0),
            fill: c(0x1c1b1a),
            on_fill: c(0xffffff),
            danger: c(0xb3261e),
            warning: c(0x865200),
            success: c(0x1f6f45),
            folder: c(0x8a97a8),
            found: ca(0x2c54c029),
        }
    }

    pub fn dark() -> Self {
        Palette {
            dark: true,
            page: c(0x1e1e1d),
            side: c(0x262524),
            over: c(0x2d2c2b),
            text: c(0xedece9),
            muted: c(0xb0ada7),
            faint: c(0x7d7a74),
            line: ca(0xffffff14),
            edge: ca(0xffffff26),
            hover: ca(0xffffff0d),
            selected: ca(0xffffff1a),
            field: ca(0xffffff0f),
            accent: c(0x9db5f5),
            fill: c(0xedece9),
            on_fill: c(0x1e1e1d),
            danger: c(0xff9a90),
            warning: c(0xe8b566),
            success: c(0x7ccfa0),
            folder: c(0x8593a6),
            found: ca(0x9db5f53d),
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
    if theme.is_dark() == p.dark && theme.colors.popover == p.over && theme.colors.caret == p.accent && theme.font_family == assets::FONT {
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
        // What the toolkit counts its own sizes from: its small text comes to 12.
        t.font_size = px(14.0);
        t.mono_font_family = assets::MONO.into();
        t.mono_font_size = px(size::TEXT);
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
        k.accent = p.selected;
        k.accent_foreground = p.text;
        k.primary = p.fill;
        k.primary_hover = p.fill.opacity(0.88);
        k.primary_foreground = p.on_fill;
        k.secondary = p.field;
        k.secondary_hover = p.selected;
        k.secondary_foreground = p.text;
        k.window_border = p.edge;
        k.link = p.accent;
        k.link_hover = p.accent;
        k.link_active = p.accent;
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

/// How formatted text is laid out, for a `TextView` whose text is `letter` high: titles that keep to the
/// sizes of the windows, and tables of thin lines and nothing else.
pub fn reading(letter: f32, p: &Palette, cx: &App) -> TextViewStyle {
    TextViewStyle {
        paragraph_gap: rems(0.6),
        heading_base_font_size: px(letter),
        heading_font_size: Some(Arc::new(|level, base| match level { 1 => base * 20.0 / 14.0, 2 => base * 15.0 / 14.0, _ => base })),
        highlight_theme: cx.theme().highlight_theme.clone(),
        is_dark: p.dark,
        code_block: StyleRefinement::default().bg(p.field).rounded(px(size::RADIUS)),
        table: StyleRefinement::default().border_0().bg(transparent_black()),
        table_head: StyleRefinement::default().bg(transparent_black()).text_color(p.text).font_weight(FontWeight::MEDIUM),
        table_cell: StyleRefinement::default().px(px(0.0)).py(px(6.0)).border_r_0(),
        ..Default::default()
    }
}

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
            for ground in [p.page, p.side, p.over] {
                for wash in [None, Some(p.hover), Some(p.selected), Some(p.field)] {
                    let inks = [("text", p.text), ("muted", p.muted), ("accent", p.accent), ("danger", p.danger), ("warning", p.warning), ("success", p.success)];
                    for (name, ink) in inks {
                        let seen = contrast(ink, wash, ground);
                        assert!(seen >= 4.5, "{name} at {seen:.2} on {ground:?} with {wash:?}, dark: {}", p.dark);
                    }
                }
                assert!(contrast(p.text, Some(p.found), ground) >= 4.5);
            }
            assert!(contrast(p.on_fill, None, p.fill) >= 4.5);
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

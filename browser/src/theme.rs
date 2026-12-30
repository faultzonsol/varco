//! A private window keeps its own colours even when the system changes theme.

use gpui_kit::*;
pub use varco_ui::theme::{Palette, apply, size};

pub fn private() -> Palette {
    Palette {
        bar: rgb(0x1d1530).into(),
        tab: rgb(0x3a2d58).into(),
        field: rgb(0x2b2143).into(),
        page: rgb(0x1a132a).into(),
        card: rgb(0x271e3c).into(),
        over: rgb(0x2b2143).into(),
        accent: rgb(0xb79aff).into(),
        on_accent: rgb(0x1f1038).into(),
        wash: rgba(0xb79aff29).into(),
        ..Palette::dark()
    }
}

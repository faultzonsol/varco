//! A private window keeps its own colours even when the system changes theme.

use gpui_kit::*;
pub use varco_ui::theme::{Palette, apply, size};

pub fn private() -> Palette {
    Palette {
        page: rgb(0x1a132a).into(),
        side: rgb(0x1d1530).into(),
        over: rgb(0x2b2143).into(),
        accent: rgb(0xb79aff).into(),
        found: rgba(0xb79aff3d).into(),
        ..Palette::dark()
    }
}

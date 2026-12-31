//! A private window keeps its own colours even when the system changes theme.

use gpui_kit::*;
pub use varco_ui::theme::{Palette, apply, size};

pub fn private() -> Palette {
    Palette {
        page: rgb(0x1d1926).into(),
        side: rgb(0x26212f).into(),
        over: rgb(0x2e2838).into(),
        accent: rgb(0xc0a8ff).into(),
        found: rgba(0xc0a8ff3d).into(),
        ..Palette::dark()
    }
}

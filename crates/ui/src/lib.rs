//! Native UI shared by applications with or without a web engine.

pub mod assets;
pub mod controls;
pub mod menu;
pub mod notify;
pub mod theme;
pub mod time;
pub mod titlebar;
pub mod wm;

use gpui_kit::{App, application, init};

/// Install the shared assets before GPUI creates any application windows.
pub fn run(start: impl FnOnce(&mut App) + 'static) {
    application().with_assets(assets::Assets).run(move |cx| {
        init(cx);
        assets::register_fonts(cx);
        start(cx);
    });
}

//! What the window draws that is not code: Inter (OFL) and Lucide's icons (ISC), in the
//! program.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::{App, AssetSource, Result, SharedString};

pub const FONT: &str = "Inter";

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$((concat!("own/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];
    };
}

icons!(
    "app-window",
    "arrow-left",
    "arrow-right",
    "ban",
    "bell",
    "bookmark",
    "camera",
    "case-sensitive",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chevron-up",
    "circle-alert",
    "circle-check",
    "circle-x",
    "clipboard",
    "copy",
    "download",
    "ellipsis",
    "external-link",
    "eye-off",
    "file",
    "folder-open",
    "folder",
    "globe",
    "history",
    "house",
    "info",
    "key-round",
    "link",
    "loader-circle",
    "lock-open", "log-out",
    "lock",
    "map-pin",
    "maximize",
    "menu",
    "mic",
    "minus",
    "monitor",
    "moon-star",
    "moon",
    "palette",
    "panel-top",
    "pencil",
    "pin-off",
    "pin",
    "plus",
    "rocket",
    "rotate-cw",
    "search",
    "settings",
    "shield-alert",
    "shield",
    "square-plus",
    "square",
    "star-filled",
    "star",
    "sun",
    "trash",
    "triangle-alert",
    "undo-2",
    "volume-2",
    "volume-x",
    "wifi-off",
    "x",
    "zoom-in",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "own/mark.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/mark.svg"))));
        }
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

pub fn register_fonts(cx: &mut App) {
    let fonts = [
        &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..],
        &include_bytes!("../assets/fonts/Inter-Medium.ttf")[..],
        &include_bytes!("../assets/fonts/Inter-SemiBold.ttf")[..],
    ];
    if let Err(why) = cx.text_system().add_fonts(fonts.map(Cow::Borrowed).to_vec()) {
        eprintln!("the window's font was not loaded: {why}");
    }
}

/// The program's icon, for the window.
pub fn icon() -> Option<Arc<image::RgbaImage>> {
    let icon = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png);
    icon.ok().map(|icon| Arc::new(icon.to_rgba8()))
}

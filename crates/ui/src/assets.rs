//! What the window draws that is not code, in the program: Inter and JetBrains Mono (OFL), Lucide's icons (ISC).

use std::borrow::Cow;

use gpui_kit::{App, AssetSource, Result, SharedString};

pub const FONT: &str = "Inter";
/// For code and the terminal.
pub const MONO: &str = "JetBrains Mono";

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$((concat!("own/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];
    };
}

icons!(
    "a-arrow-down",
    "a-arrow-up",
    "accessibility",
    "activity",
    "app-window",
    "app-window-mac",
    "archive",
    "arrow-down",
    "arrow-left",
    "arrow-right",
    "arrow-up",
    "ban",
    "battery",
    "battery-charging",
    "battery-full",
    "battery-low",
    "battery-medium",
    "battery-warning",
    "bell",
    "bell-off",
    "bell-ring",
    "bluetooth",
    "bluetooth-connected",
    "bluetooth-off",
    "book-open",
    "bookmark",
    "cable",
    "calculator",
    "calendar",
    "camera",
    "case-sensitive",
    "chat",
    "check",
    "check-check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chevron-up",
    "circle-alert",
    "circle-check",
    "circle-x",
    "clipboard",
    "clipboard-paste",
    "clock",
    "columns-2",
    "contrast",
    "copy",
    "corner-down-left",
    "cpu",
    "download",
    "eject",
    "ellipsis",
    "eraser",
    "ethernet-port",
    "external-link",
    "eye",
    "eye-off",
    "file",
    "file-archive",
    "file-down",
    "file-pen",
    "file-text",
    "film",
    "folder",
    "folder-filled",
    "folder-input",
    "folder-open",
    "folder-plus",
    "forward",
    "funnel",
    "gauge",
    "globe",
    "grid-2x2",
    "hard-drive",
    "headphones",
    "heart",
    "history",
    "house",
    "image",
    "inbox",
    "info",
    "key-round",
    "keyboard",
    "languages",
    "laptop",
    "layers",
    "layout-grid",
    "link",
    "list",
    "loader-circle",
    "lock",
    "lock-open",
    "log-in",
    "log-out",
    "mail",
    "mail-open",
    "map-pin",
    "maximize",
    "memory-stick",
    "menu",
    "mic",
    "minus",
    "monitor",
    "moon",
    "moon-star",
    "mouse",
    "music",
    "network",
    "notebook-pen",
    "package",
    "palette",
    "panel-bottom",
    "panel-left",
    "panel-right",
    "panel-top",
    "paperclip",
    "pause",
    "pencil",
    "pin",
    "pin-off",
    "plane",
    "play",
    "plus",
    "power",
    "printer",
    "redo-2",
    "refresh-cw",
    "reply",
    "reply-all",
    "rocket",
    "rotate-ccw",
    "rotate-cw",
    "save",
    "scissors",
    "search",
    "send",
    "settings",
    "share-2",
    "shield",
    "shield-alert",
    "shield-x",
    "skip-back",
    "skip-forward",
    "sliders-horizontal",
    "smartphone",
    "smile-plus",
    "sparkles",
    "split",
    "square",
    "square-plus",
    "star",
    "star-filled",
    "sun",
    "sun-dim",
    "table",
    "tag",
    "terminal",
    "thermometer",
    "trash",
    "triangle-alert",
    "type",
    "undo-2",
    "usb",
    "user",
    "users",
    "video",
    "volume",
    "volume-1",
    "volume-2",
    "volume-x",
    "wallpaper",
    "wifi",
    "wifi-high",
    "wifi-low",
    "wifi-off",
    "wifi-zero",
    "x",
    "zoom-in",
    "zoom-out",
);

macro_rules! apps {
    ($($name:literal),* $(,)?) => {
        const APPS: &[(&str, &[u8])] = &[$((concat!("app/", $name, ".svg"), include_bytes!(concat!("../assets/apps/", $name, ".svg")))),*];
    };
}

apps!(
    "generic", "varco", "varco-chat", "varco-files", "varco-mail", "varco-monitor", "varco-notepad", "varco-settings",
    "varco-terminal", "varco-viewer",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "own/mark.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/mark.svg"))));
        }
        // `app/24/varco.svg`: GPUI draws a picture at twice its own size and scales it down without smoothing,
        // so the icon says it is as large as it is shown.
        if let Some((edge, name)) = path.strip_prefix("app/").and_then(|rest| rest.split_once('/')) {
            let Some((_, bytes)) = APPS.iter().find(|(app, _)| app.strip_prefix("app/") == Some(name)) else { return Ok(None) };
            let icon = String::from_utf8_lossy(bytes).replacen("<svg ", &format!("<svg width=\"{edge}\" height=\"{edge}\" "), 1);
            return Ok(Some(Cow::Owned(icon.into_bytes())));
        }
        match ICONS.iter().chain(APPS).find(|(name, _)| *name == path) {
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
        &include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")[..],
        &include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")[..],
    ];
    if let Err(why) = cx.text_system().add_fonts(fonts.map(Cow::Borrowed).to_vec()) {
        eprintln!("the window's fonts were not loaded: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_file_can_be_drawn_by_name() {
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons")).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|end| end == "svg") {
                let name = path.file_stem().unwrap().to_str().unwrap();
                assert!(ICONS.iter().any(|(known, _)| *known == format!("own/{name}.svg")), "{name} is not in the list");
            }
        }
    }
}

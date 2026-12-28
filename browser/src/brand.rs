//! The browser's name, and what follows from it: the one place to change them. The icon is
//! `assets/icon.svg`, with its PNG beside it.

pub const NAME: &str = "Varco";
/// Folders, the window's identifier, the program.
pub const ID: &str = "varco";
/// The browser's own pages: `varco://settings`.
pub const SCHEME: &str = "varco";
pub const SOURCE: &str = "https://github.com/faultzonsol/varco";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The program's icon, for the window.
pub fn icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let icon = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png);
    icon.ok().map(|icon| std::sync::Arc::new(icon.to_rgba8()))
}

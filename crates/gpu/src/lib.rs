//! Pictures that stay on the graphics card. `varco-video` (video/varco-video.c), a
//! program beside FFmpeg's, decodes a video there and sends each picture as DMA-BUFs: a
//! [`Frame`]. The page's player says which one is up ([`Shown`]), and WebRender's handler draws
//! it into a texture of the engine's ([`gl::Converter`]). Nothing goes through memory, but for
//! who wants the pixels: a canvas, a copy of the picture ([`Frame::bgra`]).
//!
//! Linux only; elsewhere there is never a [`Frame`], and the card decodes nothing ([`known`]).

#[cfg(target_os = "linux")]
pub mod decoder;
#[cfg(target_os = "linux")]
mod egl;
#[cfg(target_os = "linux")]
pub mod gl;
pub mod known;
#[cfg(target_os = "linux")]
mod reader;
mod shown;
#[cfg(target_os = "linux")]
pub mod target;

#[cfg(target_os = "linux")]
pub use decoder::Frame;
pub use shown::{Picture, Shown, ids_from, shown};

#[cfg(not(target_os = "linux"))]
mod never {
    use std::sync::Arc;

    /// A picture on the graphics card: never, on this system.
    pub enum Frame {}

    impl Frame {
        pub fn size(&self) -> (u32, u32) {
            match *self {}
        }

        pub fn bgra(&self) -> Option<Arc<Vec<u8>>> {
            match *self {}
        }
    }
}
#[cfg(not(target_os = "linux"))]
pub use never::Frame;

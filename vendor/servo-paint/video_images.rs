/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the pictures of videos, for WebRender, which knows each by a number. Those that a
//! decoder left on the graphics card are drawn into a texture of ours when first asked for; those
//! in memory it reads where they are.

use std::sync::Arc;

use euclid::default::Size2D;
use paint_api::{ExternalImageSource, WebRenderExternalImageApi};
#[cfg(target_os = "linux")]
use rustc_hash::FxHashMap;
use varco_gpu::Picture;
#[cfg(target_os = "linux")]
use varco_gpu::{Frame, gl::Converter};

#[cfg(target_os = "linux")]
struct Drawn {
    texture: glow::Texture,
    /// What is in it, and what was before: the card may still be reading that one, and the
    /// decoder would write into it as soon as it is let go of.
    frame: Arc<Frame>,
    _before: Option<Arc<Frame>>,
}

pub(crate) struct VideoImages {
    /// The one in memory that WebRender is reading.
    read: Option<Arc<Vec<u8>>>,
    #[cfg(target_os = "linux")]
    card: CardImages,
}

#[cfg(target_os = "linux")]
struct CardImages {
    gl: Arc<glow::Context>,
    /// Made at the first picture; `None` inside, when it cannot be.
    converter: Option<Option<Converter>>,
    pictures: FxHashMap<u64, Drawn>,
}

impl VideoImages {
    /// The context is current whenever WebRender draws.
    pub(crate) fn new(#[cfg(target_os = "linux")] gl: Arc<glow::Context>) -> Self {
        Self {
            read: None,
            #[cfg(target_os = "linux")]
            card: CardImages { gl, converter: None, pictures: FxHashMap::default() },
        }
    }
}

#[cfg(target_os = "linux")]
impl CardImages {
    fn picture(&mut self, id: u64, frame: Arc<Frame>) -> Option<(glow::Texture, (u32, u32))> {
        let gl = &self.gl;
        let converter = self
            .converter
            .get_or_insert_with(|| {
                Converter::new(gl.clone())
                    .inspect_err(|why| varco_gpu::known::give_up(why))
                    .ok()
            })
            .as_ref()?;
        let size = frame.size();
        let before = self.pictures.remove(&id);
        if let Some(same) = before.as_ref().filter(|before| Arc::ptr_eq(&before.frame, &frame)) {
            let texture = same.texture;
            self.pictures.extend(before.map(|same| (id, same)));
            return Some((texture, size));
        }
        let (texture, before) = match before {
            Some(before) if before.frame.size() == size => (before.texture, Some(before.frame)),
            before => {
                if let Some(other) = before {
                    converter.delete(other.texture);
                }
                let texture = converter
                    .texture(size)
                    .inspect_err(|why| varco_gpu::known::give_up(why))
                    .ok()?;
                (texture, None)
            },
        };
        if let Err(why) = converter.draw(&frame, texture) {
            varco_gpu::known::give_up(&why);
        }
        self.pictures.insert(id, Drawn { texture, frame, _before: before });
        Some((texture, size))
    }

    /// Those of videos that are gone: WebRender does not ask for them again.
    fn sweep(&mut self) {
        let Some(Some(converter)) = &self.converter else { return };
        self.pictures.retain(|id, picture| {
            let here = varco_gpu::shown(*id).is_some();
            if !here {
                converter.delete(picture.texture);
            }
            here
        });
    }
}

impl WebRenderExternalImageApi for VideoImages {
    fn lock(&mut self, id: u64) -> (ExternalImageSource<'_>, Size2D<i32>) {
        match varco_gpu::shown(id) {
            Some(Picture::Memory(bgra)) => (
                ExternalImageSource::RawData(self.read.insert(bgra).as_slice()),
                Size2D::zero(),
            ),
            #[cfg(target_os = "linux")]
            Some(Picture::Card(frame)) => match self.card.picture(id, frame) {
                Some((texture, (width, height))) => (
                    ExternalImageSource::NativeTexture(texture.0.get()),
                    Size2D::new(width as i32, height as i32),
                ),
                None => (ExternalImageSource::Invalid, Size2D::zero()),
            },
            #[cfg(not(target_os = "linux"))]
            Some(Picture::Card(frame)) => match *frame {},
            // The video is gone from the page.
            None => (ExternalImageSource::Invalid, Size2D::zero()),
        }
    }

    fn unlock(&mut self, _: u64) {
        self.read = None;
        #[cfg(target_os = "linux")]
        self.card.sweep();
    }
}

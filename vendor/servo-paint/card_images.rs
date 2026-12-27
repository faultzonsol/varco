/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the pictures of videos that a decoder left on the graphics card, for
//! WebRender: each is drawn into a texture of ours when it is first asked for.

use std::sync::Arc;

use euclid::default::Size2D;
use paint_api::{ExternalImageSource, WebRenderExternalImageApi};
use rustc_hash::FxHashMap;
use varco_gpu::Frame;
use varco_gpu::gl::Converter;

struct Picture {
    texture: glow::Texture,
    /// What is in it, and what was before: the card may still be reading that one, and the
    /// decoder would write into it as soon as it is let go of.
    frame: Arc<Frame>,
    _before: Option<Arc<Frame>>,
}

pub(crate) struct CardImages {
    gl: Arc<glow::Context>,
    /// Made at the first picture; `None` inside, when it cannot be.
    converter: Option<Option<Converter>>,
    pictures: FxHashMap<u64, Picture>,
}

impl CardImages {
    /// The context is current whenever WebRender draws.
    pub(crate) fn new(gl: Arc<glow::Context>) -> Self {
        Self { gl, converter: None, pictures: FxHashMap::default() }
    }

    fn picture(&mut self, id: u64) -> Option<(glow::Texture, (u32, u32))> {
        let gl = &self.gl;
        let converter = self
            .converter
            .get_or_insert_with(|| {
                Converter::new(gl.clone())
                    .inspect_err(|why| varco_gpu::known::give_up(why))
                    .ok()
            })
            .as_ref()?;
        let Some(frame) = varco_gpu::shown(id) else {
            // The video is gone from the page.
            if let Some(gone) = self.pictures.remove(&id) {
                converter.delete(gone.texture);
            }
            return None;
        };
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
        self.pictures.insert(id, Picture { texture, frame, _before: before });
        Some((texture, size))
    }
}

impl WebRenderExternalImageApi for CardImages {
    fn lock(&mut self, id: u64) -> (ExternalImageSource<'_>, Size2D<i32>) {
        match self.picture(id) {
            Some((texture, (width, height))) => (
                ExternalImageSource::NativeTexture(texture.0.get()),
                Size2D::new(width as i32, height as i32),
            ),
            None => (ExternalImageSource::Invalid, Size2D::zero()),
        }
    }

    fn unlock(&mut self, _: u64) {
        // Those of videos that are gone: WebRender does not ask for them again.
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

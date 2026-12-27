/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;

use malloc_size_of::MallocSizeOf;
use malloc_size_of_derive::MallocSizeOf;

#[derive(Clone, MallocSizeOf)]
pub enum VideoFrameData {
    Raw(#[conditional_malloc_size_of] Arc<Vec<u8>>),
    Texture(u32),
    OESTexture(u32),
    /// local patch: it stays with the player, in the app's process.
    Far(#[ignore_malloc_size_of = "In the player"] Arc<dyn Far>),
}

/// local patch: the picture of a player in another process.
pub trait Far: Send + Sync {
    /// The number WebRender knows it by.
    fn id(&self) -> u64;
    /// It is on the graphics card: a texture, and nothing shows through it.
    fn is_on_card(&self) -> bool;
    /// It is asked for: BGRA.
    fn pixels(&self) -> Option<Arc<Vec<u8>>>;
}

pub trait Buffer: Send + Sync + MallocSizeOf {
    fn to_vec(&self) -> Option<VideoFrameData>;
}

#[derive(Clone, MallocSizeOf)]
pub struct VideoFrame {
    width: i32,
    height: i32,
    data: VideoFrameData,
    #[ignore_malloc_size_of = "Difficult"]
    _buffer: Arc<dyn Buffer>,
}

impl VideoFrame {
    pub fn new(width: i32, height: i32, buffer: Arc<dyn Buffer>) -> Option<Self> {
        let data = buffer.to_vec()?;
        Some(VideoFrame {
            width,
            height,
            data,
            _buffer: buffer,
        })
    }

    pub fn get_width(&self) -> i32 {
        self.width
    }

    pub fn get_height(&self) -> i32 {
        self.height
    }

    pub fn get_data(&self) -> Arc<Vec<u8>> {
        match self.data {
            VideoFrameData::Raw(ref data) => data.clone(),
            // Black, should the player not give it.
            VideoFrameData::Far(ref frame) => {
                let size = self.width as usize * self.height as usize;
                let pixels = frame.pixels().filter(|pixels| pixels.len() == size * 4);
                pixels.unwrap_or_else(|| Arc::new([0, 0, 0, 255].repeat(size)))
            },
            _ => unreachable!("invalid raw data request for texture frame"),
        }
    }

    pub fn get_texture_id(&self) -> u32 {
        match self.data {
            VideoFrameData::Texture(data) | VideoFrameData::OESTexture(data) => data,
            _ => unreachable!("invalid texture id request for raw data frame"),
        }
    }

    /// local patch.
    pub fn far(&self) -> Option<&dyn Far> {
        match self.data {
            VideoFrameData::Far(ref frame) => Some(&**frame),
            _ => None,
        }
    }

    pub fn is_gl_texture(&self) -> bool {
        matches!(
            self.data,
            VideoFrameData::Texture(_) | VideoFrameData::OESTexture(_)
        )
    }

    pub fn is_external_oes(&self) -> bool {
        matches!(self.data, VideoFrameData::OESTexture(_))
    }
}

pub trait VideoFrameRenderer: Send + MallocSizeOf + 'static {
    fn render(&mut self, frame: VideoFrame);
}

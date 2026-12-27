//! A page that moves (a video, a scroll) goes to the window without passing through memory: the
//! engine draws it into pictures that the window made ([`Target`]), and the window shows those
//! over the page's tiles. Once it is still, what moved goes in tiles again: the app looks at a
//! page's pixels, and a page that is still costs nothing either way.

use std::sync::Arc;
use std::time::{Duration, Instant};

use servo::DeviceIntRect;
use varco_gpu::target::{Context, Target};

use crate::{PICTURES, TILE, WindowPicture};

/// A page moves when this much of it changes, in pixels, this many frames in a row, no further
/// apart than this. Less than that costs little in tiles.
const LARGE: i32 = 2 * (TILE * TILE) as i32;
const IN_A_ROW: u32 = 4;
const APART: Duration = Duration::from_millis(150);
/// And it is still after this long without.
const STILL: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(crate) struct Moving {
    pictures: Vec<Target>,
    next: usize,
    /// The size the window was asked pictures of: once for each.
    asked: Option<(u32, u32)>,
    in_a_row: u32,
    last: Option<Instant>,
    /// All that moved since the page was last whole in tiles.
    area: Option<DeviceIntRect>,
}

pub(crate) enum Way {
    /// In tiles, as a page that is still.
    Tiles,
    /// In tiles this time, and the window is asked for pictures.
    Ask,
    /// In the window's pictures.
    Pictures,
}

impl Moving {
    /// The pictures the window made; none, when it lost them: it is asked for others.
    pub fn take(&mut self, gl: Arc<Context>, shared: &[WindowPicture]) {
        if shared.is_empty() {
            self.asked = None;
        }
        self.pictures.clear();
        self.next = 0;
        let made = shared.iter().map(|shared| Target::new(gl.clone(), shared)).collect::<Result<Vec<_>, _>>();
        match made {
            Ok(pictures) => self.pictures = pictures,
            Err(why) => tracing::info!(target: "browser", "pages go through memory: {why}"),
        }
    }

    /// How a frame goes, of which this changed.
    pub fn way(&mut self, changed: &[DeviceIntRect], size: (u32, u32)) -> Way {
        let now = Instant::now();
        if changed.iter().map(DeviceIntRect::area).sum::<i32>() >= LARGE {
            let soon = self.last.is_some_and(|last| now - last < APART);
            self.in_a_row = if soon { self.in_a_row + 1 } else { 1 };
            self.last = Some(now);
        }
        let has = self.pictures.len() == PICTURES && self.pictures[0].size() == size;
        if self.area.is_none() && self.in_a_row < IN_A_ROW {
            Way::Tiles
        } else if has {
            Way::Pictures
        } else if self.asked != Some(size) {
            self.asked = Some(size);
            Way::Ask
        } else {
            Way::Tiles
        }
    }

    /// Draws what is bound to be read into the next picture: which one, and where in it the page
    /// is up to date. `None` when the card did not do it.
    pub fn draw(&mut self, changed: &[DeviceIntRect]) -> Option<crate::Moving> {
        let area = changed.iter().copied().chain(self.area).reduce(|a, b| a.union(&b))?;
        let picture = self.pictures.get(self.next)?;
        let (left, top, right, bottom) = (area.min.x, area.min.y, area.max.x, area.max.y);
        picture.copy((left, top, right, bottom));
        if !picture.finish() {
            tracing::warn!(target: "browser", "the page was not drawn in time: it goes through memory");
            self.pictures.clear();
            return None;
        }
        self.area = Some(area);
        let moving = crate::Moving { picture: self.next, left: left as u32, top: top as u32, right: right as u32, bottom: bottom as u32 };
        self.next = (self.next + 1) % PICTURES;
        Some(moving)
    }

    /// When the page will have been still for long enough.
    pub fn still_at(&self) -> Option<Instant> {
        self.area.and(self.last).map(|last| last + STILL)
    }

    /// What goes in tiles again, once it is still.
    pub fn stilled(&mut self) -> Option<DeviceIntRect> {
        if self.still_at()? > Instant::now() {
            return None;
        }
        self.in_a_row = 0;
        self.area.take()
    }

    /// The app looks at the page's pixels: what moved goes in tiles as if it were still, and
    /// some frames after it.
    pub fn look(&mut self) {
        self.last = self.last.and_then(|last| last.checked_sub(STILL));
    }

    /// What goes in tiles again now: the window's pictures cannot be used.
    pub fn stop(&mut self) -> Option<DeviceIntRect> {
        self.area.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use servo::{DeviceIntPoint, DeviceIntSize};

    #[test]
    fn who_looks_at_a_page_that_moves_gets_all_of_it_in_tiles() {
        let page = DeviceIntRect::from_origin_and_size(DeviceIntPoint::new(0, 0), DeviceIntSize::new(1920, 1080));
        let mut moving = Moving { in_a_row: 90, last: Some(Instant::now()), area: Some(page), ..Moving::default() };
        assert_eq!(moving.stilled(), None);
        moving.look();
        assert_eq!(moving.stilled(), Some(page));
        // And the frames right after: there is time to look.
        assert!(matches!(moving.way(&[page], (1920, 1080)), Way::Tiles));
        assert_eq!(moving.still_at(), None);
    }
}

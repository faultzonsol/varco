//! The pages of a PDF: where each one is in the long strip, and the ones that are drawn.

use crate::Image;
use gpui_kit::RenderImage;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use varco_documents::pdf::{Book, RenderCache};

pub const GAP: f32 = 16.;

pub enum Answer {
    Sizes(Vec<(f32, f32)>),
    Page { index: usize, width: u32, image: Option<Image> },
    Failed(String),
}

/// What is wanted now. The worker takes the first and looks again: what was scrolled past is never drawn.
type Wanted = Arc<Mutex<Vec<(usize, u32)>>>;

pub struct Pages {
    pub sizes: Vec<(f32, f32)>,
    pub drawn: HashMap<usize, (u32, Option<Image>)>,
    wanted: Wanted,
    bell: mpsc::Sender<()>,
}

impl Pages {
    /// The answers come on the channel, the sizes of all the pages first.
    pub fn open(file: &Path) -> (Self, async_channel::Receiver<Answer>) {
        let (bell, rings) = mpsc::channel::<()>();
        let (send, receive) = async_channel::bounded(2);
        let wanted = Wanted::default();
        let (file, list) = (file.to_owned(), wanted.clone());
        std::thread::spawn(move || {
            let book = match std::fs::read(&file).map_err(|e| varco_documents::transfer::plain(&e)).and_then(Book::open) {
                Ok(book) => book,
                Err(why) => { let _ = send.send_blocking(Answer::Failed(why)); return }
            };
            if send.send_blocking(Answer::Sizes(book.sizes.clone())).is_err() { return }
            let mut cache = RenderCache::new();
            let mut since = 0;
            while rings.recv().is_ok() {
                loop {
                    let next = { let mut list = list.lock().unwrap_or_else(|e| e.into_inner()); if list.is_empty() { None } else { Some(list.remove(0)) } };
                    let Some((index, width)) = next else { break };
                    // Fonts and pictures of pages long gone.
                    since += 1;
                    if since % 40 == 0 { cache = RenderCache::new() }
                    let image = book.page(&cache, index, width).and_then(|page| image::RgbaImage::from_raw(page.width, page.height, page.bgra))
                        .map(|pixels| Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])));
                    if send.send_blocking(Answer::Page { index, width, image }).is_err() { return }
                }
            }
        });
        (Self { sizes: vec![], drawn: HashMap::new(), wanted, bell }, receive)
    }

    /// Asks for the pages in sight, sharp at `width`, and gives back the ones to forget.
    pub fn want(&mut self, seen: std::ops::Range<usize>, width: u32) -> Vec<Image> {
        let last = self.sizes.len();
        // The one after, ready before it is reached.
        let near = seen.start.saturating_sub(1)..(seen.end + 1).min(last);
        let list: Vec<_> = seen.clone().chain(near.clone().filter(|index| !seen.contains(index)))
            .filter(|index| self.drawn.get(index).is_none_or(|(drawn, _)| *drawn != width)).map(|index| (index, width)).collect();
        let ask = !list.is_empty();
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = list;
        if ask { let _ = self.bell.send(()); }
        let far: Vec<_> = self.drawn.keys().copied().filter(|index| *index + 3 < near.start || *index > near.end + 2).collect();
        far.into_iter().filter_map(|index| self.drawn.remove(&index)?.1).collect()
    }

    pub fn height(&self, index: usize, width: f32) -> f32 {
        let (w, h) = self.sizes[index];
        if w > 0. && h.is_finite() { width * h / w } else { width }
    }

    /// Where a page begins in the strip, and for the number after the last, where the strip ends.
    pub fn top(&self, index: usize, width: f32) -> f32 {
        GAP + (0..index).map(|i| self.height(i, width) + GAP).sum::<f32>()
    }

    pub fn seen(&self, from: f32, to: f32, width: f32) -> std::ops::Range<usize> {
        let mut top = GAP;
        let (mut first, mut end) = (None, 0);
        for index in 0..self.sizes.len() {
            let bottom = top + self.height(index, width);
            if bottom >= from && top <= to {
                first.get_or_insert(index);
                end = index + 1;
            }
            if top > to { break }
            top = bottom + GAP;
        }
        first.unwrap_or(end)..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_found_by_their_place() {
        let mut pages = Pages { sizes: vec![(100., 200.), (200., 100.), (100., 100.)], drawn: HashMap::new(), wanted: Wanted::default(), bell: mpsc::channel().0 };
        assert_eq!(pages.top(1, 100.), GAP + 200. + GAP);
        assert_eq!(pages.top(3, 100.), 4. * GAP + 350.);
        assert_eq!(pages.seen(0., 100., 100.), 0..1);
        assert_eq!(pages.seen(210., 240., 100.), 0..2);
        assert_eq!(pages.seen(290., 5000., 100.), 2..3);
        pages.want(0..1, 50);
        assert_eq!(*pages.wanted.lock().unwrap(), [(0, 50), (1, 50)]);
        pages.want(1..2, 50);
        assert_eq!(*pages.wanted.lock().unwrap(), [(1, 50), (0, 50), (2, 50)]);
    }
}

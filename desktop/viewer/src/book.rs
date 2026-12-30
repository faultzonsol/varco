//! The pages of a PDF: where each one is in the long strip, and the ones that are drawn.

use crate::Image;
use gpui_kit::RenderImage;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use varco_documents::pdf::{Book, RenderCache, Text, TextCache};

pub const GAP: f32 = 16.;

pub enum Answer {
    Sizes(Vec<(f32, f32)>),
    Page { index: usize, width: u32, image: Option<Image> },
    Text { index: usize, text: Arc<Text> },
    Failed(String),
}

/// What is wanted now. The worker takes the first and looks again: what was scrolled past is never drawn.
/// The words come after the pages, and those of the pages in sight before the others.
#[derive(Default)]
struct List {
    pages: Vec<(usize, u32)>,
    texts: BTreeSet<usize>,
    near: Range<usize>,
}

enum Next { Page(usize, u32), Text(usize) }

impl List {
    fn next(&mut self) -> Option<Next> {
        if !self.pages.is_empty() { return Some(self.pages.remove(0)).map(|(index, width)| Next::Page(index, width)) }
        let index = self.texts.range(self.near.clone()).next().or(self.texts.first()).copied()?;
        self.texts.remove(&index);
        Some(Next::Text(index))
    }
}

type Wanted = Arc<Mutex<List>>;

/// A place between two letters, on a page.
pub type Spot = (usize, usize);

pub struct Pages {
    pub sizes: Vec<(f32, f32)>,
    pub drawn: HashMap<usize, (u32, Option<Image>)>,
    pub texts: HashMap<usize, Arc<Text>>,
    asked: HashSet<usize>,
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
            let (mut cache, mut fonts) = (RenderCache::new(), TextCache::new());
            let mut since = 0;
            while rings.recv().is_ok() {
                loop {
                    let next = list.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let (index, width) = match next {
                        None => break,
                        Some(Next::Page(index, width)) => (index, width),
                        Some(Next::Text(index)) => {
                            if index % 40 == 39 { fonts = TextCache::new() }
                            let text = Arc::new(book.text(&fonts, index).unwrap_or_default());
                            if send.send_blocking(Answer::Text { index, text }).is_err() { return }
                            continue;
                        }
                    };
                    // Fonts and pictures of pages long gone.
                    since += 1;
                    if since % 40 == 0 { cache = RenderCache::new() }
                    let image = book.page(&cache, index, width).and_then(|page| image::RgbaImage::from_raw(page.width, page.height, page.bgra))
                        .map(|pixels| Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])));
                    if send.send_blocking(Answer::Page { index, width, image }).is_err() { return }
                }
            }
        });
        (Self { sizes: vec![], drawn: HashMap::new(), texts: HashMap::new(), asked: HashSet::new(), wanted, bell }, receive)
    }

    /// Asks for the pages in sight, sharp at `width`, and gives back the ones to forget.
    pub fn want(&mut self, seen: std::ops::Range<usize>, width: u32) -> Vec<Image> {
        let last = self.sizes.len();
        // The one after, ready before it is reached.
        let near = seen.start.saturating_sub(1)..(seen.end + 1).min(last);
        let list: Vec<_> = seen.clone().chain(near.clone().filter(|index| !seen.contains(index)))
            .filter(|index| self.drawn.get(index).is_none_or(|(drawn, _)| *drawn != width)).map(|index| (index, width)).collect();
        {
            let mut wanted = self.wanted.lock().unwrap_or_else(|e| e.into_inner());
            wanted.texts.extend(near.clone().filter(|index| self.asked.insert(*index)));
            (wanted.pages, wanted.near) = (list, near.clone());
            if !wanted.pages.is_empty() || !wanted.texts.is_empty() { let _ = self.bell.send(()); }
        }
        let far: Vec<_> = self.drawn.keys().copied().filter(|index| *index + 3 < near.start || *index > near.end + 2).collect();
        far.into_iter().filter_map(|index| self.drawn.remove(&index)?.1).collect()
    }

    /// Asks for the words of these pages, and says whether they are all here.
    pub fn read(&mut self, pages: Range<usize>) -> bool {
        let new: Vec<_> = pages.clone().filter(|index| self.asked.insert(*index)).collect();
        if !new.is_empty() {
            self.wanted.lock().unwrap_or_else(|e| e.into_inner()).texts.extend(new);
            let _ = self.bell.send(());
        }
        pages.into_iter().all(|index| self.texts.contains_key(&index))
    }

    /// The nearest place between two letters to a point of the strip, with the letter there. `None`: the words
    /// of that page are not here yet.
    pub fn spot(&self, x: f32, y: f32, width: f32) -> Option<(Spot, usize)> {
        let index = (0..self.sizes.len()).find(|index| y < self.top(index + 1, width)).unwrap_or(self.sizes.len().checked_sub(1)?);
        let measure = self.sizes[index].0 / width;
        let (letter, place) = self.texts.get(&index)?.nearest(x * measure, (y - self.top(index, width)) * measure);
        Some(((index, place), letter))
    }

    /// The letters of a page between two spots.
    pub fn part(&self, page: usize, from: Spot, to: Spot) -> Range<usize> {
        let count = self.texts.get(&page).map_or(0, |text| text.letters.len());
        if page < from.0 || page > to.0 { return 0..0 }
        (if page == from.0 { from.1.min(count) } else { 0 })..(if page == to.0 { to.1.min(count) } else { count })
    }

    pub fn words(&self, from: Spot, to: Spot) -> String {
        let pages = (from.0..=to.0).filter_map(|page| Some(self.texts.get(&page)?.slice(self.part(page, from, to))));
        pages.filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")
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
        let mut pages = Pages { sizes: vec![(100., 200.), (200., 100.), (100., 100.)], drawn: HashMap::new(), texts: HashMap::new(), asked: HashSet::new(), wanted: Wanted::default(), bell: mpsc::channel().0 };
        assert_eq!(pages.top(1, 100.), GAP + 200. + GAP);
        assert_eq!(pages.top(3, 100.), 4. * GAP + 350.);
        assert_eq!(pages.seen(0., 100., 100.), 0..1);
        assert_eq!(pages.seen(210., 240., 100.), 0..2);
        assert_eq!(pages.seen(290., 5000., 100.), 2..3);
        pages.want(0..1, 50);
        assert_eq!(pages.wanted.lock().unwrap().pages, [(0, 50), (1, 50)]);
        pages.want(1..2, 50);
        assert_eq!(pages.wanted.lock().unwrap().pages, [(1, 50), (0, 50), (2, 50)]);
        assert!(!pages.read(0..3) && pages.spot(10., 10., 100.).is_none());
        // Nothing is asked twice, and what is in sight comes first.
        let mut list = pages.wanted.lock().unwrap();
        assert_eq!(list.texts.len(), 3);
        (list.pages, list.near) = (vec![], 2..3);
        let order: Vec<_> = std::iter::from_fn(|| list.next()).map(|next| match next { Next::Text(index) | Next::Page(index, _) => index }).collect();
        assert_eq!(order, [2, 0, 1]);
    }
}

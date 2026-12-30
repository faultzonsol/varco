//! The words of a PDF: selecting them with the mouse, copying them, and finding them.

use crate::book::Spot;
use crate::{Shown, Viewer};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use std::ops::Range;
use std::time::Duration;
use varco_ui::controls::Tone;

const COPIED: &str = "Text copied";

/// Where a selection began, and where it is now. A double click begins with a whole word.
pub struct Picked {
    from: (Spot, Spot),
    to: Spot,
    /// While the button is down: where the pointer is.
    held: Option<Point<Pixels>>,
    /// Copied as soon as all its pages are read.
    copying: bool,
}

impl Picked {
    pub fn ends(&self) -> (Spot, Spot) {
        (self.from.0.min(self.to), self.from.1.max(self.to))
    }

    fn empty(&self) -> bool {
        let (from, to) = self.ends();
        from == to
    }
}

pub struct Find {
    pub input: Entity<InputState>,
    words: String,
    /// In the order of the pages, also while they are still being read.
    found: Vec<(usize, Range<usize>)>,
    now: Option<(usize, usize)>,
    /// The page that was in sight when these words were written.
    start: usize,
}

impl Find {
    pub fn on(&self, page: usize) -> impl Iterator<Item = (Range<usize>, bool)> {
        let from = self.found.partition_point(|(at, _)| *at < page);
        self.found[from..].iter().take_while(move |(at, _)| *at == page).map(|(at, range)| (range.clone(), self.now == Some((*at, range.start))))
    }

    /// Which one of how many. `None`: nothing was asked.
    pub fn count(&self) -> Option<(usize, usize)> {
        if self.words.trim().is_empty() { return None }
        Some((self.now.map_or(0, |now| self.found.partition_point(|(page, range)| (*page, range.start) <= now)), self.found.len()))
    }
}

impl Viewer {
    // ---- Selecting

    /// Where the pointer is: its place between the letters, and the word under it.
    fn spot(&self, at: Point<Pixels>) -> Option<(Spot, usize)> {
        let Shown::Book(pages) = &self.shown else { return None };
        let (room, width) = (self.room.get(), self.page_width());
        let at = at - room.origin - self.scroll.offset();
        let across = (width + 48.).max(f32::from(room.size.width));
        pages.spot(f32::from(at.x) - (across - width) / 2., f32::from(at.y), width)
    }

    pub fn pick(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(w, cx);
        cx.notify();
        let spot = self.spot(event.position);
        if event.modifiers.shift && let Some(picked) = &mut self.picked {
            if let Some((to, _)) = spot { picked.to = to }
            picked.held = Some(event.position);
            return self.follow(cx);
        }
        self.picked = None;
        let Some(((page, place), letter)) = spot else { return };
        let Shown::Book(pages) = &self.shown else { return };
        let word = if event.click_count > 1 { pages.texts.get(&page).map_or(place..place, |text| text.word(letter)) } else { place..place };
        self.picked = Some(Picked { from: ((page, word.start), (page, word.end)), to: (page, word.end), held: Some(event.position), copying: false });
        self.follow(cx);
    }

    pub fn pick_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.picked.as_ref().is_some_and(|picked| picked.held.is_some()) { return }
        if event.pressed_button != Some(MouseButton::Left) { return self.pick_end(cx) }
        let spot = self.spot(event.position);
        let Some(picked) = &mut self.picked else { return };
        picked.held = Some(event.position);
        if let Some((to, _)) = spot { picked.to = to }
        cx.notify();
    }

    pub fn pick_end(&mut self, cx: &mut Context<Self>) {
        let Some(picked) = &mut self.picked else { return };
        if picked.held.take().is_none() { return }
        if picked.empty() { self.picked = None }
        cx.notify();
    }

    /// The pages move while the pointer is held above or below them.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let go = this.update(cx, |this, cx| {
                let Some(at) = this.picked.as_ref().and_then(|picked| picked.held) else { return false };
                let room = this.room.get();
                let past = (at.y - room.bottom()).max(px(0.)) + (at.y - room.top()).min(px(0.));
                if past != px(0.) {
                    this.slide(f32::from(past) * 0.25, cx);
                    let spot = this.spot(at);
                    if let (Some(picked), Some((to, _))) = (&mut this.picked, spot) { picked.to = to }
                }
                true
            });
            if !go.unwrap_or(false) { break }
        }).detach();
    }

    pub fn pick_all(&mut self, cx: &mut Context<Self>) {
        let Shown::Book(pages) = &self.shown else { return };
        let Some(last) = pages.sizes.len().checked_sub(1) else { return };
        self.picked = Some(Picked { from: ((0, 0), (0, 0)), to: (last, usize::MAX), held: None, copying: false });
        cx.notify();
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let (Shown::Book(pages), Some(picked)) = (&mut self.shown, &mut self.picked) else { return };
        let (from, to) = picked.ends();
        // A long selection has pages that nobody has looked at yet.
        picked.copying = !pages.read(from.0..to.0 + 1);
        self.note = Some(if picked.copying { (Tone::Info, "Reading the pages to copy…".into()) } else {
            let words = pages.words(from, to);
            if words.is_empty() { (Tone::Info, "There is no text here to copy".into()) } else {
                cx.write_to_clipboard(ClipboardItem::new_string(words));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let _ = this.update(cx, |this, cx| if this.note.as_ref().is_some_and(|(_, text)| text == COPIED) { this.note = None; cx.notify() });
                }).detach();
                (Tone::Good, COPIED.into())
            }
        });
        cx.notify();
    }

    // ---- Finding

    pub fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Shown::Book(pages) = &self.shown else { return };
        // What is selected is what one looks for, if it is short.
        let chosen = self.picked.as_ref().map(Picked::ends).filter(|(from, to)| from.0 == to.0).map(|(from, to)| pages.words(from, to)).filter(|words| words.chars().count() <= 60 && !words.contains('\n'));
        let input = match &self.find {
            Some(find) => find.input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(w, cx).placeholder("Find in this file"));
                cx.subscribe_in(&input, w, |this, input, event, _, cx| match event {
                    InputEvent::Change => { let words = input.read(cx).value().to_string(); this.look_for(words, cx) }
                    InputEvent::PressEnter { shift, .. } => this.step(!shift, cx),
                    _ => {}
                }).detach();
                self.find = Some(Find { input: input.clone(), words: String::new(), found: vec![], now: None, start: 0 });
                input
            }
        };
        input.update(cx, |input, cx| {
            if let Some(words) = chosen.clone() { input.set_value(words, w, cx) }
            input.focus(w, cx);
            let end = input.value().len();
            input.set_selected_range(0..end, cx);
        });
        let words = input.read(cx).value().to_string();
        self.look_for(words, cx);
    }

    /// The one that was reached stays selected.
    pub fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.find.take() else { return };
        if let Some((page, range)) = find.now.and_then(|now| find.found.into_iter().find(|(page, range)| (*page, range.start) == now)) {
            self.picked = Some(Picked { from: ((page, range.start), (page, range.start)), to: (page, range.end), held: None, copying: false });
        }
        self.focus.focus(w, cx);
        cx.notify();
    }

    fn look_for(&mut self, words: String, cx: &mut Context<Self>) {
        let start = self.page_now();
        let (Shown::Book(pages), Some(find)) = (&mut self.shown, &mut self.find) else { return };
        if find.words == words { return cx.notify() }
        // The search goes on from where the last one was while a word gets longer.
        find.start = find.now.take().map_or(start, |(page, _)| page);
        pages.read(0..pages.sizes.len());
        find.found = (0..pages.sizes.len()).filter_map(|page| Some((page, pages.texts.get(&page)?)))
            .flat_map(|(page, text)| text.find(&words).into_iter().map(move |range| (page, range))).collect();
        find.words = words;
        // One colour less over the same words. Closing selects the one that was reached.
        if !find.words.trim().is_empty() { self.picked = None }
        self.first_found(cx);
        cx.notify();
    }

    /// Goes to the first one from the page in sight, once all the pages before it are known.
    fn first_found(&mut self, cx: &mut Context<Self>) {
        let (Shown::Book(pages), Some(find)) = (&self.shown, &mut self.find) else { return };
        if find.now.is_some() { return }
        let from = find.found.partition_point(|(page, _)| *page < find.start);
        let Some((page, range)) = find.found.get(from).or(if pages.texts.len() == pages.sizes.len() { find.found.first() } else { None }) else { return };
        if (find.start..*page).any(|page| !pages.texts.contains_key(&page)) { return }
        find.now = Some((*page, range.start));
        self.reveal(cx);
    }

    pub fn step(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let count = find.found.len();
        let Some(now) = find.now.filter(|_| count > 0) else { return };
        let at = find.found.partition_point(|(page, range)| (*page, range.start) < now);
        // After the last one comes the first.
        let (page, range) = &find.found[if on { (at + 1) % count } else { (at + count - 1) % count }];
        find.now = Some((*page, range.start));
        self.reveal(cx);
    }

    /// Brings the one that was reached into sight, if it is not.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let (Shown::Book(pages), Some((page, letter))) = (&self.shown, self.find.as_ref().and_then(|find| find.now)) else { return };
        let Some(letter) = pages.texts.get(&page).and_then(|text| text.letters.get(letter)) else { return };
        let (width, room) = (self.page_width(), self.room.get().size);
        let zoom = width / pages.sizes[page].0;
        let [left, top, right, bottom] = letter.area.map(|side| side * zoom);
        let (top, bottom) = (pages.top(page, width) + top, pages.top(page, width) + bottom);
        let edge = ((width + 48.).max(f32::from(room.width)) - width) / 2.;
        let (wide, high) = (f32::from(room.width), f32::from(room.height));
        let mut at = self.scroll.offset();
        // The field to write in is over the first lines.
        if top + f32::from(at.y) < 72. || bottom + f32::from(at.y) > high - 24. { at.y = px(-(top - high / 3.)) }
        if edge + left + f32::from(at.x) < 0. || edge + right + f32::from(at.x) > wide { at.x = px(-(edge + left - wide / 3.).clamp(0., (width + 48. - wide).max(0.))) }
        self.scroll.set_offset(at);
        self.within(cx);
    }

    /// The words of one more page are here.
    pub fn learned(&mut self, index: usize, text: std::sync::Arc<varco_documents::pdf::Text>, cx: &mut Context<Self>) {
        let Shown::Book(pages) = &mut self.shown else { return };
        if let Some(find) = &mut self.find && !find.words.trim().is_empty() {
            let at = find.found.partition_point(|(page, _)| *page < index);
            find.found.splice(at..at, text.find(&find.words).into_iter().map(|range| (index, range)));
        }
        pages.texts.insert(index, text);
        self.first_found(cx);
        if self.picked.as_ref().is_some_and(|picked| picked.copying) { self.copy(cx) }
    }

    /// What is coloured on a page: the areas in its own measure, those found first.
    pub fn marks(&self, page: usize) -> Vec<([f32; 4], Mark)> {
        let Shown::Book(pages) = &self.shown else { return vec![] };
        let Some(text) = pages.texts.get(&page) else { return vec![] };
        let mut marks: Vec<_> = self.find.iter().flat_map(|find| find.on(page)).flat_map(|(range, now)| text.areas(range).into_iter().map(move |area| (area, if now { Mark::Now } else { Mark::Found }))).collect();
        if let Some(picked) = &self.picked {
            let (from, to) = picked.ends();
            marks.extend(text.areas(pages.part(page, from, to)).into_iter().map(|area| (area, Mark::Picked)));
        }
        marks
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark { Found, Now, Picked }

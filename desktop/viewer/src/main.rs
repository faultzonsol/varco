//! Varco Viewer: one file at a time, and the others of its folder with one key.

mod book;
mod media;
mod view;
mod words;

use book::{Answer, Pages};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use media::{Media, Step, probe};
use serde_json::json;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use varco_documents::choose::{Choice, choose, program};
use varco_documents::formats::{by_name, kind_of};
use varco_documents::transfer::{display_name, plain};
use varco_documents::trash::{Bin, Trashed};
use varco_documents::{Kind, picture, store};
use varco_ui::controls::{Tone, foot_clock};
use varco_ui::titlebar;
use words::{Find, Picked};

type Image = Arc<RenderImage>;

/// How long the tools over a picture stay once the pointer rests.
const REST: Duration = Duration::from_millis(2000);

/// Larger pictures are drawn from a smaller copy: a card has a limit, and so has the memory.
const MOST: u32 = 5000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Open, Previous, Next, Back, On, Bigger, Smaller, Fit, Actual, Turn, Play, Mute, Louder, Quieter,
    Full, Trash, Undo, Reveal, CopyPath, Page, Find, FindNext, FindBefore, Copy, All, Close,
}

enum Shown {
    Nothing,
    Loading,
    Failed(String),
    Picture { image: Image, size: (f32, f32) },
    /// Drawn by the toolkit at any size.
    Vector,
    Book(Pages),
    Media { media: Media, image: Option<Image> },
}

struct Viewer {
    file: Option<PathBuf>,
    bytes: u64,
    /// The files of the same kind in the folder.
    others: Vec<PathBuf>,
    shown: Shown,
    /// Counts the files opened: an answer about an older one is dropped.
    turn: usize,
    /// `None`: as large as the window allows.
    zoom: Option<f32>,
    shift: Point<Pixels>,
    grabbed: Option<(Point<Pixels>, Point<Pixels>)>,
    room: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    page: Option<Entity<InputState>>,
    find: Option<Find>,
    picked: Option<Picked>,
    seek: Option<(f64, Instant, bool)>,
    volume: Arc<AtomicU32>,
    level: f32,
    /// The pointer is on the loudspeaker, and its slider is there.
    at_sound: bool,
    sound_open: bool,
    note: Option<(Tone, String)>,
    /// What just happened, at the foot, and whether the pointer is over it.
    foot: Option<(String, bool)>,
    feet: usize,
    thrown: Option<Trashed>,
    moved: Instant,
    choosing: bool,
    retired: Vec<Image>,
    focus: FocusHandle,
    title: String,
    ticking: bool,
}

/// Pictures go with pictures, and sound with video.
fn family(path: &Path) -> Option<u8> {
    match kind_of(&path.to_string_lossy())? {
        Kind::Image => Some(0),
        Kind::Pdf => Some(1),
        Kind::Audio | Kind::Video => Some(2),
        _ => None,
    }
}

fn others(file: &Path) -> Vec<PathBuf> {
    let kind = family(file);
    let mut files: Vec<_> = file.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten().map(|entry| entry.path())
        .filter(|path| path == file || family(path) == kind && !display_name(path).starts_with('.') && path.is_file()).collect();
    files.sort_by(|a, b| by_name(&display_name(a), &display_name(b)));
    files
}

impl Viewer {
    fn new(file: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let level = store::load("viewer")["volume"].as_f64().map_or(1., |level| level as f32).clamp(0., 1.);
        let mut viewer = Self {
            file: None, bytes: 0, others: vec![], shown: Shown::Nothing, turn: 0, zoom: None, shift: Point::default(), grabbed: None,
            room: Rc::default(), scroll: ScrollHandle::new(), page: None, find: None, picked: None, seek: None, volume: Arc::new(level.to_bits().into()), level, at_sound: false, sound_open: false,
            note: None, foot: None, feet: 0, thrown: None, moved: Instant::now(), choosing: false, retired: vec![], focus, title: String::new(), ticking: false,
        };
        if let Some(file) = file { viewer.open(file, cx) }
        viewer
    }

    fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.foot = Some((text, false));
        self.feet += 1;
        let ours = self.feet;
        foot_clock(cx, move |this| this.foot.as_ref().filter(|_| this.feet == ours).map(|(_, held)| *held), |this| this.foot = None);
        cx.notify();
    }

    /// The tools over the picture come back, and go again when nothing moves.
    fn stir(&mut self, cx: &mut Context<Self>) {
        let hidden = self.moved.elapsed() >= REST;
        self.moved = Instant::now();
        if hidden { (self.at_sound, self.sound_open) = (false, false); cx.notify() }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST + Duration::from_millis(50)).await;
            let _ = this.update(cx, |this, cx| if this.moved.elapsed() >= REST { cx.notify() });
        }).detach();
    }

    fn retire(&mut self) {
        match std::mem::replace(&mut self.shown, Shown::Nothing) {
            Shown::Picture { image, .. } | Shown::Media { image: Some(image), .. } => self.retired.push(image),
            Shown::Book(pages) => self.retired.extend(pages.drawn.into_values().filter_map(|(_, image)| image)),
            _ => {}
        }
    }

    fn open(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        let file = std::path::absolute(&file).unwrap_or(file);
        self.turn += 1;
        let turn = self.turn;
        // The one before stays in sight until this one is ready: no flash between two pictures.
        let quick = matches!(self.shown, Shown::Picture { .. }) && family(&file) == Some(0);
        if !quick {
            self.retire();
            self.shown = Shown::Loading;
        }
        (self.zoom, self.shift, self.grabbed, self.page, self.seek) = (None, Point::default(), None, None, None);
        (self.find, self.picked) = (None, None);
        if matches!(self.note, Some((Tone::Bad, _))) { self.note = None }
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.file = Some(file.clone());

        let path = file.clone();
        let around = cx.background_executor().spawn(async move { (others(&path), path.metadata().map(|meta| meta.len()).unwrap_or_default()) });
        cx.spawn(async move |this, cx| {
            let (others, bytes) = around.await;
            let _ = this.update(cx, |this, cx| if this.turn == turn { (this.others, this.bytes) = (others, bytes); cx.notify() });
        }).detach();

        match family(&file) {
            Some(0) if file.extension().is_some_and(|end| end.eq_ignore_ascii_case("svg")) => {
                self.retire();
                self.shown = if file.is_file() { Shown::Vector } else { Shown::Failed("It is no longer there".into()) };
            }
            Some(0) => {
                let task = cx.background_executor().spawn(async move { picture::open(&file, MOST, true) });
                cx.spawn(async move |this, cx| {
                    let read = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.turn != turn { return }
                        this.retire();
                        this.shown = match read {
                            Ok(read) => Shown::Picture { size: (read.width as f32, read.height as f32), image: Arc::new(RenderImage::new(read.frames)) },
                            Err(why) => Shown::Failed(why),
                        };
                        cx.notify();
                    });
                }).detach();
            }
            Some(1) => {
                let (pages, answers) = Pages::open(&file);
                self.shown = Shown::Book(pages);
                cx.spawn(async move |this, cx| {
                    while let Ok(answer) = answers.recv().await {
                        let go = this.update(cx, |this, cx| {
                            if this.turn != turn { return false }
                            let Shown::Book(pages) = &mut this.shown else { return false };
                            match answer {
                                Answer::Sizes(sizes) => pages.sizes = sizes,
                                Answer::Page { index, width, image } => if let Some((_, Some(old))) = pages.drawn.insert(index, (width, image)) { this.retired.push(old) },
                                Answer::Text { index, text } => this.learned(index, text, cx),
                                Answer::Failed(why) => { this.retire(); this.shown = Shown::Failed(why) }
                            }
                            cx.notify();
                            true
                        });
                        if !go.unwrap_or(false) { break }
                    }
                }).detach();
            }
            Some(_) => {
                let path = file.clone();
                let task = cx.background_executor().spawn(async move { probe(&path) });
                cx.spawn(async move |this, cx| {
                    let info = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.turn != turn { return }
                        match info {
                            Ok(info) => {
                                this.shown = Shown::Media { media: Media::new(file, info, this.volume.clone()), image: None };
                                this.play(0., false, cx);
                                this.stir(cx);
                            }
                            Err(why) => this.shown = Shown::Failed(why),
                        }
                        cx.notify();
                    });
                }).detach();
            }
            None => self.shown = Shown::Failed("Viewer shows pictures, PDF files, music and videos".into()),
        }
        cx.notify();
    }

    fn place(&self) -> Option<usize> {
        self.others.iter().position(|path| Some(path) == self.file.as_ref())
    }

    fn beside(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(at) = self.place() else { return };
        let next = if on { at + 1 } else { at.wrapping_sub(1) };
        if let Some(file) = self.others.get(next).cloned() { self.open(file, cx) }
    }

    // ---- Sound and video

    fn play(&mut self, from: f64, still: bool, cx: &mut Context<Self>) {
        let Shown::Media { media, .. } = &mut self.shown else { return };
        if let Err(why) = media.start(from, still) { self.note = Some((Tone::Warning, why)) }
        self.tick(cx);
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ticking, true) { return }
        cx.spawn(async move |this, cx| {
            while this.update(cx, |this, cx| this.advance(cx)).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
        }).detach();
    }

    fn advance(&mut self, cx: &mut Context<Self>) -> bool {
        // The hand has stopped on the bar: now go there.
        if let Some((at, since, playing)) = self.seek && since.elapsed() > Duration::from_millis(120) {
            self.seek = None;
            self.play(at, !playing, cx);
        }
        let mut next = None;
        let Shown::Media { media, image } = &mut self.shown else { self.ticking = false; return false };
        let step = media.step();
        let going = !matches!(step, Step::Quiet) || self.seek.is_some();
        let new = match step {
            Step::Quiet => None,
            Step::Going(new) => new,
            Step::Ended(new) => {
                // Music goes on with the next one of the folder; a video stops where it is.
                if media.info.width == 0 { next = Some(()) }
                new
            }
        };
        if let Some(new) = new { self.retired.extend(image.replace(new)) }
        if next.is_some() && self.place().is_some_and(|at| at + 1 < self.others.len()) {
            self.ticking = false;
            self.beside(true, cx);
            return false;
        }
        self.ticking = going;
        cx.notify();
        going
    }

    fn go_to(&mut self, at: f64, cx: &mut Context<Self>) {
        let Shown::Media { media, .. } = &mut self.shown else { return };
        let playing = self.seek.map_or(media.playing(), |(_, _, playing)| playing);
        let end = if media.info.duration > 0. { media.info.duration } else { f64::MAX };
        media.pause();
        media.at = at.clamp(0., end);
        self.seek = Some((media.at, Instant::now(), playing));
        self.tick(cx);
        cx.notify();
    }

    fn loud(&mut self, level: f32, cx: &mut Context<Self>) {
        self.level = level.clamp(0., 1.);
        if let Shown::Media { media, .. } = &mut self.shown { media.muted = false }
        self.volume.store(self.level.to_bits(), Relaxed);
        let _ = store::set("viewer", "volume", json!(self.level));
        cx.notify();
    }

    // ---- Size and place

    /// A picture's size in the window at 100%: one point of it on one point of the screen.
    fn natural(&self, w: &Window) -> Option<(f32, f32)> {
        match &self.shown {
            Shown::Picture { size, .. } => Some((size.0 / w.scale_factor(), size.1 / w.scale_factor())),
            Shown::Vector => {
                let room = self.room.get().size;
                Some((f32::from(room.width), f32::from(room.height)))
            }
            _ => None,
        }
    }

    fn fitting(&self, w: &Window) -> f32 {
        let room = self.room.get().size;
        self.natural(w).map_or(1., |(width, height)| (f32::from(room.width) / width).min(f32::from(room.height) / height).min(1.)).max(0.001)
    }

    fn scale(&self, w: &Window) -> f32 {
        self.zoom.unwrap_or_else(|| if matches!(self.shown, Shown::Book(_)) { 1. } else { self.fitting(w) })
    }

    /// `about` stays under the pointer.
    fn resize(&mut self, to: f32, about: Option<Point<Pixels>>, w: &Window, cx: &mut Context<Self>) {
        let old = self.scale(w);
        let to = to.clamp(if matches!(self.shown, Shown::Book(_)) { 0.3 } else { self.fitting(w).min(0.05) }, if matches!(self.shown, Shown::Book(_)) { 5. } else { 32. });
        self.zoom = Some(to);
        if matches!(self.shown, Shown::Book(_)) {
            let (offset, room) = (self.scroll.offset(), self.room.get().size);
            // What was in the middle of the window stays there.
            let keep = |offset: Pixels, side: Pixels| -((-offset + side / 2.) * (to / old) - side / 2.);
            self.scroll.set_offset(point(keep(offset.x, room.width).min(px(0.)), keep(offset.y, room.height).min(px(0.))));
        } else {
            let from = about.map_or(Point::default(), |at| at - self.room.get().center());
            self.shift = from - (from - self.shift) * (to / old);
            self.hold(w);
        }
        cx.notify();
    }

    /// A picture can be moved only as far as there is more of it to see.
    fn hold(&mut self, w: &Window) {
        let (Some((width, height)), scale, room) = (self.natural(w), self.scale(w), self.room.get().size) else { return };
        let most = |side: f32, room: Pixels| px(((side * scale - f32::from(room)) / 2.).max(0.));
        let (x, y) = (most(width, room.width), most(height, room.height));
        self.shift = point(self.shift.x.clamp(-x, x), self.shift.y.clamp(-y, y));
    }

    fn turned(&mut self, cx: &mut Context<Self>) {
        let Shown::Picture { image, size } = &self.shown else { return };
        let (image, size, turn) = (image.clone(), *size, self.turn);
        let task = cx.background_executor().spawn(async move {
            let frames: Option<Vec<_>> = (0..image.frame_count()).map(|i| {
                let size = image.size(i);
                let pixels = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, image.as_bytes(i)?.to_vec())?;
                Some(image::Frame::from_parts(image::imageops::rotate90(&pixels), 0, 0, image.delay(i)))
            }).collect();
            frames.map(|frames| Arc::new(RenderImage::new(frames)))
        });
        cx.spawn(async move |this, cx| {
            let Some(new) = task.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.turn != turn { return }
                this.retire();
                this.shown = Shown::Picture { image: new, size: (size.1, size.0) };
                (this.zoom, this.shift) = (None, Point::default());
                cx.notify();
            });
        }).detach();
    }

    // ---- Pages

    fn page_width(&self) -> f32 {
        let room = f32::from(self.room.get().size.width);
        // A page has air around it where there is room for it.
        (room * 0.7).max(640.).min(room - 48.).clamp(120., 900.) * self.zoom.unwrap_or(1.)
    }

    /// The page that has the middle of the window.
    fn page_now(&self) -> usize {
        let Shown::Book(pages) = &self.shown else { return 0 };
        let middle = f32::from(-self.scroll.offset().y) + f32::from(self.room.get().size.height) / 2.;
        pages.seen(middle - book::GAP, middle, self.page_width()).start.min(pages.sizes.len().saturating_sub(1))
    }

    fn to_page(&mut self, index: usize, cx: &mut Context<Self>) {
        let Shown::Book(pages) = &self.shown else { return };
        if pages.sizes.is_empty() { return }
        let top = pages.top(index.min(pages.sizes.len() - 1), self.page_width()) - book::GAP / 2.;
        self.scroll.set_offset(point(self.scroll.offset().x, px(-top)));
        self.within(cx);
    }

    fn slide(&mut self, by: f32, cx: &mut Context<Self>) {
        let at = self.scroll.offset();
        self.scroll.set_offset(point(at.x, at.y - px(by)));
        self.within(cx);
    }

    fn within(&mut self, cx: &mut Context<Self>) {
        let Shown::Book(pages) = &self.shown else { return };
        let end = pages.top(pages.sizes.len(), self.page_width()) - f32::from(self.room.get().size.height);
        let at = self.scroll.offset();
        self.scroll.set_offset(point(at.x, at.y.clamp(px(-end.max(0.)), px(0.))));
        cx.notify();
    }

    // ---- Commands

    fn trash(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone() else { return };
        match Bin::user().and_then(|bin| bin.put(&file)) {
            Ok(item) => {
                self.thrown = Some(item);
                let at = self.place();
                self.others.retain(|path| *path != file);
                let next = at.and_then(|at| self.others.get(at).or(self.others.last())).cloned();
                match next {
                    Some(next) => self.open(next, cx),
                    None => { self.turn += 1; self.retire(); self.file = None }
                }
                self.note = None;
                self.say(format!("Moved “{}” to the trash", display_name(&file)), cx);
            }
            Err(e) => self.note = Some((Tone::Bad, format!("It could not go to the trash: {}", plain(&e)))),
        }
        cx.notify();
    }

    fn ask_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.choosing, true) { return }
        let start = self.file.as_deref().and_then(Path::parent).map(Path::to_owned);
        let task = cx.background_executor().spawn(async move { choose(Choice::File, start.as_deref()) });
        cx.spawn_in(w, async move |this, cx| {
            let answer = task.await;
            let _ = this.update(cx, |this, cx| {
                this.choosing = false;
                match answer {
                    Ok(paths) => if let Some(path) = paths.into_iter().next() { this.open(path, cx) },
                    Err(e) => this.note = Some((Tone::Bad, plain(&e))),
                }
                cx.notify();
            });
        }).detach();
    }

    fn act(&mut self, act: Act, w: &mut Window, cx: &mut Context<Self>) {
        let step = if matches!(self.shown, Shown::Book(_)) { 1.2 } else { 1.25 };
        if matches!(self.shown, Shown::Media { .. }) { self.stir(cx) }
        match act {
            Act::Open => self.ask_open(w, cx),
            Act::Previous => self.beside(false, cx),
            Act::Next => self.beside(true, cx),
            Act::Back | Act::On => match &self.shown {
                Shown::Book(_) => {
                    let now = self.page_now();
                    self.to_page(if act == Act::On { now + 1 } else { now.saturating_sub(1) }, cx);
                }
                Shown::Media { media, .. } => {
                    let at = media.at + if act == Act::On { 10. } else { -10. };
                    self.go_to(at, cx);
                }
                _ => self.beside(act == Act::On, cx),
            },
            Act::Bigger => self.resize(self.scale(w) * step, None, w, cx),
            Act::Smaller => self.resize(self.scale(w) / step, None, w, cx),
            Act::Fit => (self.zoom, self.shift) = (None, Point::default()),
            Act::Actual => self.resize(1., None, w, cx),
            Act::Turn => self.turned(cx),
            Act::Play => if let Shown::Media { media, .. } = &mut self.shown {
                if media.playing() { media.pause() } else {
                    let from = if media.ended { 0. } else { media.at };
                    self.play(from, false, cx);
                }
            },
            Act::Mute => if let Shown::Media { media, .. } = &mut self.shown {
                media.muted = !media.muted;
                self.volume.store(if media.muted { 0 } else { self.level.to_bits() }, Relaxed);
            },
            Act::Louder => self.loud(self.level + 0.05, cx),
            Act::Quieter => self.loud(self.level - 0.05, cx),
            Act::Full => {
                w.toggle_fullscreen();
                self.stir(cx);
                self.focus.focus(w, cx);
            }
            Act::Trash => self.trash(cx),
            Act::Undo => if let Some(item) = self.thrown.take() {
                match Bin::user().and_then(|bin| bin.restore(&item)) {
                    Ok(path) => { (self.note, self.foot) = (None, None); self.open(path, cx) }
                    Err(e) => self.note = Some((Tone::Bad, format!("It could not be brought back: {}", plain(&e)))),
                }
            },
            Act::Reveal => if let Some(file) = &self.file {
                let mut command = program("varco-files");
                match command.arg("--show").arg(file).spawn() {
                    Ok(mut child) => { std::thread::spawn(move || child.wait()); }
                    Err(e) => self.note = Some((Tone::Bad, format!("Files did not open: {}", plain(&e)))),
                }
            },
            Act::CopyPath => if let Some(file) = &self.file {
                cx.write_to_clipboard(ClipboardItem::new_string(file.display().to_string()));
                self.thrown = None;
                self.say("Path copied".into(), cx);
            },
            Act::Page => if matches!(self.shown, Shown::Book(_)) {
                let input = cx.new(|cx| InputState::new(w, cx).default_value((self.page_now() + 1).to_string()));
                cx.subscribe_in(&input, w, |this, input, event, w, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let page = input.read(cx).value().trim().parse::<usize>().ok();
                        this.page = None;
                        this.focus.focus(w, cx);
                        if let Some(page) = page { this.to_page(page.saturating_sub(1), cx) }
                        cx.notify();
                    }
                    InputEvent::Blur => { this.page = None; cx.notify() }
                    _ => {}
                }).detach();
                input.update(cx, |input, cx| { input.focus(w, cx); let end = input.value().len(); input.set_selected_range(0..end, cx) });
                self.page = Some(input);
            },
            Act::Find => self.open_find(w, cx),
            Act::FindNext | Act::FindBefore => if self.find.is_some() { self.step(act == Act::FindNext, cx) } else { self.open_find(w, cx) },
            Act::Copy => self.copy(cx),
            Act::All => self.pick_all(cx),
            Act::Close => w.remove_window(),
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let book = matches!(self.shown, Shown::Book(_));
        let media = matches!(self.shown, Shown::Media { .. });
        let page = f32::from(self.room.get().size.height) - 60.;
        // The menu and the page number being written have their own use for these.
        if self.page.is_some() && !m.control && e.keystroke.key != "escape" { return }
        let finding = self.find.as_ref().is_some_and(|find| find.input.focus_handle(cx).is_focused(w));
        if finding && !matches!((e.keystroke.key.as_str(), m.control), ("escape" | "f3" | "f11", _) | ("f" | "g" | "w" | "q" | "o", true)) { return }
        let act = match e.keystroke.key.as_str() {
            "w" | "q" if m.control => Act::Close,
            "o" if m.control => Act::Open,
            "z" if m.control => Act::Undo,
            "g" if m.control => Act::Page,
            "f" if m.control && book => Act::Find,
            "f3" if book => if m.shift { Act::FindBefore } else { Act::FindNext },
            "c" if m.control && m.shift => Act::CopyPath,
            "c" if m.control && book => Act::Copy,
            "a" if m.control && book => Act::All,
            "left" if m.control => Act::Previous,
            "right" if m.control => Act::Next,
            "=" | "+" => Act::Bigger,
            "-" => Act::Smaller,
            "0" => Act::Fit,
            "1" => Act::Actual,
            "f11" => Act::Full,
            "escape" if self.page.take().is_some() => { self.focus.focus(w, cx); cx.notify(); return }
            "escape" if self.find.is_some() => return self.close_find(w, cx),
            "escape" if self.picked.take().is_some() => return cx.notify(),
            "escape" if w.is_fullscreen() => Act::Full,
            // On a button these are the button's.
            _ if m.control || m.alt || !self.focus.is_focused(w) => return,
            "left" => Act::Back,
            "right" => Act::On,
            "up" if media => Act::Louder,
            "down" if media => Act::Quieter,
            "up" if book => return self.slide(-60., cx),
            "down" if book => return self.slide(60., cx),
            "pageup" if book => return self.slide(-page, cx),
            "pagedown" if book => return self.slide(page, cx),
            "space" if book => return self.slide(if m.shift { -page } else { page }, cx),
            "home" if book => return self.to_page(0, cx),
            "end" if book => return self.slide(f32::MAX / 4., cx),
            "home" if media => return self.go_to(0., cx),
            "space" if media => Act::Play,
            "space" => if self.zoom.is_some() { Act::Fit } else { Act::Actual },
            "pageup" => Act::Previous,
            "pagedown" => Act::Next,
            "delete" => Act::Trash,
            "r" => Act::Turn,
            "m" => Act::Mute,
            "f" => Act::Full,
            _ => return,
        };
        self.act(act, w, cx);
        cx.stop_propagation();
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    args.next_if(|arg| arg == "--");
    let file = args.next().filter(|path| !path.is_empty()).map(PathBuf::from);
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-viewer".into()),
            window_bounds: titlebar::sized("varco-viewer", size(px(960.), px(684.)), cx),
            window_min_size: Some(size(px(400.), px(300.))),
            ..titlebar::options("Viewer")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |w, cx| cx.new(|cx| {
            cx.observe_window_appearance(w, |_, _, cx| cx.notify()).detach();
            Viewer::new(file, w, cx)
        })).expect("open Viewer");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::others;

    #[test]
    fn the_others_are_of_the_same_kind_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["10.png", "9.JPG", "a.txt", "b.pdf", ".hidden.png", "song.mp3", "film.mp4"] { std::fs::write(tmp.path().join(name), "").unwrap() }
        let names = |file: &str| others(&tmp.path().join(file)).iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names("9.JPG"), ["9.JPG", "10.png"]);
        assert_eq!(names("film.mp4"), ["film.mp4", "song.mp3"]);
        assert_eq!(names("b.pdf"), ["b.pdf"]);
    }
}

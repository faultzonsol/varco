//! Experimental backend for trusted, host-supplied documents. All content runs in
//! the embedding process. No network, file loading, external resources or scripts.

mod document;
mod layout;
mod paint;

use std::collections::HashMap;
use std::sync::mpsc;
use std::thread;

use crate::{Command, Event, Incoming, LoadState, Picture, TabId};
use document::Document;
use layout::{Fonts, Layout};

pub const DEMO_URL: &str = "about:varco";

/// The same in-memory page for the GPUI example and the browser.
pub fn demo(url: &str) -> Option<String> {
    (url == DEMO_URL).then(|| include_str!("demo.html").to_owned())
}

pub struct Browser {
    sender: mpsc::Sender<Command>,
}

impl Browser {
    /// Resolve addresses only from trusted documents supplied by the app. A reload
    /// calls the resolver again. Returning None reports a failed navigation.
    pub fn start(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, commands) = mpsc::channel::<Command>();
        thread::Builder::new().name("Varco layout".into()).spawn(move || {
            let mut tabs = HashMap::new();
            let fonts = Fonts::new();
            out(Incoming::Event(Event::Ready));
            for command in commands {
                let Some(tab) = command.tab() else { continue };
                let page = match command {
                    Command::Close { .. } => {
                        tabs.remove(&tab);
                        continue;
                    }
                    Command::Open { .. } => tabs.entry(tab).or_insert_with(Page::new),
                    _ => {
                        let Some(page) = tabs.get_mut(&tab) else { continue };
                        page
                    }
                };
                page.update(tab, command, &resolve, &out);
                page.paint(tab, &fonts, &out);
            }
        })?;
        Ok(Self { sender })
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(command);
    }
}

struct Page {
    url: String,
    doc: Option<Document>,
    layout: Option<Layout>,
    size: (u32, u32),
    scale: f32,
    zoom: f32,
    scroll: f32,
    shown: bool,
    waiting: bool,
    dirty: bool,
    last: Picture,
}

impl Page {
    fn new() -> Self {
        Self {
            url: String::new(), doc: None, layout: None, size: (0, 0), scale: 1.0, zoom: 1.0,
            scroll: 0.0, shown: true, waiting: false, dirty: false, last: Picture::default(),
        }
    }

    fn update(&mut self, tab: TabId, command: Command, resolve: &impl Fn(&str) -> Option<String>, out: &impl Fn(Incoming)) {
        match command {
            Command::Open { width, height, scale, url, .. } => {
                self.size = (width, height);
                self.scale = scale;
                self.navigate(tab, url, resolve, out);
            }
            Command::Navigate { url, .. } => self.navigate(tab, url, resolve, out),
            Command::Reload { .. } => self.navigate(tab, self.url.clone(), resolve, out),
            Command::Resize { width, height, scale, .. } => {
                self.size = (width, height);
                self.scale = scale;
                self.layout = None;
                self.dirty = true;
            }
            Command::Zoom { factor, .. } => {
                self.zoom = factor;
                self.layout = None;
                self.dirty = true;
            }
            Command::Wheel { dy, .. } if dy.is_finite() => {
                self.scroll -= dy as f32 / self.factor();
                self.dirty = true;
            }
            Command::Show { shown, .. } => self.shown = shown,
            Command::FrameShown { .. } => self.waiting = false,
            Command::Look { .. } => {
                self.last = Picture::default();
                self.dirty = true;
            }
            Command::Inspect { x, y, pick, .. } => {
                let element = self.layout.as_ref().and_then(|l| l.inspect(x, y, self.scroll));
                out(Incoming::Event(Event::Inspected { tab, pick, element }));
            }
            _ => {}
        }
    }

    fn factor(&self) -> f32 {
        self.scale * self.zoom
    }

    fn navigate(&mut self, tab: TabId, url: String, resolve: &impl Fn(&str) -> Option<String>, out: &impl Fn(Incoming)) {
        let say = |event| out(Incoming::Event(event));
        say(Event::Load { tab, state: LoadState::Started });
        // The view covers the old site until the new one delivers a frame, even
        // when both addresses happen to produce identical pixels.
        if self.url != url {
            self.last = Picture::default();
        }
        self.url = url.clone();
        self.layout = None;
        self.scroll = 0.0;
        self.doc = resolve(&url).map(Document::parse);
        self.dirty = self.doc.is_some();
        if let Some(doc) = &self.doc {
            say(Event::Url { tab, url });
            say(Event::Title { tab, title: doc.title.clone() });
        } else {
            say(Event::Failed { tab, url, reason: "This build can only open local pages supplied by the app.".into() });
        }
        say(Event::Load { tab, state: LoadState::Complete });
    }

    fn paint(&mut self, tab: TabId, fonts: &Fonts, out: &impl Fn(Incoming)) {
        if self.waiting || !self.dirty || !self.shown {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        let (width, height) = self.size;
        let scale = self.factor();
        if width == 0 || height == 0 {
            return;
        }
        self.dirty = false;
        if u64::from(width) * u64::from(height) > 16_777_216 || !(0.1..=16.0).contains(&scale) {
            out(Incoming::Event(Event::Failed { tab, url: self.url.clone(), reason: "Unsupported page size or scale.".into() }));
            return;
        }
        let layout = self.layout.get_or_insert_with(|| Layout::new(doc, fonts, width as f32 / scale));
        self.scroll = self.scroll.clamp(0.0, (layout.height - height as f32 / scale).max(0.0));
        let frame = layout.draw(fonts, tab, self.size, scale, self.scroll, &mut self.last);
        if !frame.tiles.is_empty() {
            self.waiting = true;
            out(Incoming::Frame(frame));
        }
    }
}

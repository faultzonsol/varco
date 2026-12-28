//! Experimental backend for trusted, host-supplied documents. All content runs in
//! the embedding process. No network, file loading, external resources or scripts.

mod document;
mod layout;
mod paint;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread;

use crate::{Command, Event, Incoming, LoadState, MouseAction, MouseButton, Picture, TabId};
use document::Document;
use layout::{Fonts, Layout};

pub const DEMO_URL: &str = "about:varco";

/// Only these two documents are available in the offline preview.
pub fn demo(url: &str) -> Option<String> {
    match url {
        DEMO_URL => Some(include_str!("demo.html").to_owned()),
        "about:layout" => Some(include_str!("inside.html").to_owned()),
        _ => None,
    }
}

type Loaded = Result<(String, String), String>;
type Loader = dyn Fn(&str) -> Loaded + Send + Sync;

struct Request {
    tab: TabId,
    url: String,
}

enum Message {
    Command(Command),
    Loaded(Arc<Request>, Loaded),
    Shutdown,
}

struct Sources<'a> {
    resolve: &'a dyn Fn(&str) -> Option<String>,
    jobs: Option<mpsc::Sender<Weak<Request>>>,
}

// Only the tab keeps a queued request alive. Navigating away or closing the
// tab skips work that hasn't started, even if the host reuses its TabId.
fn workers(load: Arc<Loader>, reply: &mpsc::Sender<Message>) -> std::io::Result<mpsc::Sender<Weak<Request>>> {
    let (jobs, queue) = mpsc::channel::<Weak<Request>>();
    let queue = Arc::new(Mutex::new(queue));
    for _ in 0..4 {
        let (queue, load, reply) = (queue.clone(), load.clone(), reply.clone());
        thread::Builder::new().name("Varco document".into()).spawn(move || loop {
            let next = queue.lock().unwrap().recv();
            let Ok(ticket) = next else { break };
            let Some(request) = ticket.upgrade() else { continue };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&request.url)))
                .unwrap_or_else(|_| Err("The document loader stopped unexpectedly.".into()));
            if reply.send(Message::Loaded(request, result)).is_err() {
                break;
            }
        })?;
    }
    Ok(jobs)
}

pub struct Browser {
    sender: mpsc::Sender<Message>,
}

impl Browser {
    /// Resolve addresses only from trusted documents supplied by the app. A reload
    /// calls the resolver again. Returning None reports a failed navigation.
    pub fn start(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, None, out)
    }

    /// Try the local resolver first. For unknown addresses, up to four workers
    /// ask the host for a final URL and trusted document, or a displayable error.
    /// The host controls access, resource limits and timeouts. Leaving the page
    /// discards a late result but cannot interrupt a callback already running.
    pub fn start_with_loader(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: impl Fn(&str) -> Result<(String, String), String> + Send + Sync + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, Some(Arc::new(load)), out)
    }

    fn run(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: Option<Arc<Loader>>,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, commands) = mpsc::channel();
        let jobs = load.map(|load| workers(load, &sender)).transpose()?;
        thread::Builder::new().name("Varco layout".into()).spawn(move || {
            let sources = Sources { resolve: &resolve, jobs };
            let mut tabs = HashMap::<TabId, Page>::new();
            let fonts = Fonts::new();
            out(Incoming::Event(Event::Ready));
            for message in commands {
                let command = match message {
                    Message::Shutdown => break,
                    Message::Loaded(request, result) => {
                        let tab = request.tab;
                        if let Some(page) = tabs.get_mut(&tab)
                            && page.pending.as_ref().is_some_and(|active| Arc::ptr_eq(active, &request))
                        {
                            page.finish(tab, result, &out);
                            page.paint(tab, &fonts, &out);
                        }
                        continue;
                    }
                    Message::Command(command) => command,
                };
                let Some(tab) = command.tab() else { continue };
                let page = match command {
                    Command::Close { .. } => {
                        tabs.remove(&tab);
                        continue;
                    }
                    Command::Open { ref url, .. } => tabs.entry(tab).or_insert_with(|| Page::new(url.clone())),
                    _ => {
                        let Some(page) = tabs.get_mut(&tab) else { continue };
                        page
                    }
                };
                page.update(tab, command, &sources, &out);
                page.paint(tab, &fonts, &out);
            }
        })?;
        Ok(Self { sender })
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(Message::Command(command));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // Workers hold reply senders, so the layout thread cannot wait for disconnect.
        let _ = self.sender.send(Message::Shutdown);
    }
}

struct Visit {
    url: String,
    scroll: f32,
}

struct Page {
    history: Vec<Visit>,
    at: usize,
    pressed: Option<usize>,
    hovered: Option<usize>,
    pending: Option<Arc<Request>>,
    doc: Option<Document>,
    layout: Option<Layout>,
    size: (u32, u32),
    scale: f32,
    zoom: f32,
    shown: bool,
    waiting: bool,
    dirty: bool,
    last: Picture,
}

impl Page {
    fn new(url: String) -> Self {
        Self {
            history: vec![Visit { url, scroll: 0.0 }], at: 0, pressed: None, hovered: None,
            pending: None, doc: None, layout: None, size: (0, 0), scale: 1.0, zoom: 1.0,
            shown: true, waiting: false, dirty: false, last: Picture::default(),
        }
    }

    fn update(&mut self, tab: TabId, command: Command, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        match command {
            Command::Open { width, height, scale, url, .. } => {
                self.size = (width, height);
                self.scale = scale;
                self.navigate(tab, url, sources, out);
            }
            Command::Navigate { url, .. } => self.navigate(tab, url, sources, out),
            Command::Reload { .. } => self.load(tab, sources, out),
            Command::Stop { .. } if self.pending.is_some() => self.finish(tab, Err("Loading stopped.".into()), out),
            Command::Back { .. } => self.go(tab, -1, sources, out),
            Command::Forward { .. } => self.go(tab, 1, sources, out),
            Command::Go { delta, .. } => self.go(tab, delta, sources, out),
            Command::Mouse { action, button, x, y, .. } => {
                let hit = self.link_at(x, y);
                match action {
                    MouseAction::Move => self.hover(tab, hit, out),
                    MouseAction::Down => self.pressed = if button == MouseButton::Left { hit } else { None },
                    MouseAction::Up => {
                        let pressed = self.pressed.take();
                        if button == MouseButton::Left && pressed == hit && let Some(url) = self.destination(hit) {
                            self.navigate(tab, url, sources, out);
                        }
                    }
                }
            }
            Command::MouseLeave { .. } => self.reset_pointer(tab, out),
            Command::Resize { width, height, scale, .. } => {
                self.reset_pointer(tab, out);
                self.size = (width, height);
                self.scale = scale;
                self.layout = None;
                self.dirty = true;
            }
            Command::Zoom { factor, .. } => {
                self.reset_pointer(tab, out);
                self.zoom = factor;
                self.layout = None;
                self.dirty = true;
            }
            Command::Wheel { dy, .. } if dy.is_finite() => {
                self.reset_pointer(tab, out);
                self.history[self.at].scroll -= dy as f32 / self.factor();
                self.dirty = true;
            }
            Command::Show { shown, .. } => {
                self.shown = shown;
                if !shown {
                    self.reset_pointer(tab, out);
                }
            }
            Command::FrameShown { .. } => self.waiting = false,
            Command::Look { .. } => {
                self.last = Picture::default();
                self.dirty = true;
            }
            Command::Inspect { x, y, pick, .. } => {
                let element = self.layout.as_ref().and_then(|l| l.inspect(x, y, self.history[self.at].scroll));
                out(Incoming::Event(Event::Inspected { tab, pick, element }));
            }
            _ => {}
        }
    }

    fn factor(&self) -> f32 {
        self.scale * self.zoom
    }

    fn link_at(&self, x: f32, y: f32) -> Option<usize> {
        // Ignore clicks while a pending resize or scroll has made the last frame stale.
        if !self.shown || self.dirty || !(0.0..self.size.0 as f32).contains(&x) || !(0.0..self.size.1 as f32).contains(&y) {
            return None;
        }
        let scale = self.factor();
        self.layout.as_ref()?.link_at(x / scale, y / scale, self.history[self.at].scroll)
    }

    fn destination(&self, link: Option<usize>) -> Option<String> {
        Some(self.layout.as_ref()?.links.get(link?)?.url.clone())
    }

    fn hover(&mut self, tab: TabId, link: Option<usize>, out: &impl Fn(Incoming)) {
        if self.hovered == link {
            return;
        }
        self.hovered = link;
        let cursor = if link.is_some() { "pointer" } else { "default" };
        out(Incoming::Event(Event::Cursor { tab, cursor: cursor.into() }));
        out(Incoming::Event(Event::Hover { tab, url: self.destination(link) }));
    }

    fn reset_pointer(&mut self, tab: TabId, out: &impl Fn(Incoming)) {
        self.pressed = None;
        self.hover(tab, None, out);
    }

    fn navigate(&mut self, tab: TabId, url: String, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        if self.history[self.at].url != url {
            self.history.truncate(self.at + 1);
            self.history.push(Visit { url, scroll: 0.0 });
            self.at += 1;
            self.last = Picture::default();
        }
        self.load(tab, sources, out);
    }

    fn go(&mut self, tab: TabId, delta: i32, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        // Match the default backend: zero reloads, a large step stops at either end.
        let at = self.at.saturating_add_signed(delta as isize).min(self.history.len() - 1);
        if at != self.at {
            self.at = at;
            self.last = Picture::default();
        } else if delta != 0 {
            return;
        }
        self.load(tab, sources, out);
    }

    fn load(&mut self, tab: TabId, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        self.reset_pointer(tab, out);
        out(Incoming::Event(Event::Load { tab, state: LoadState::Started }));
        self.pending = None;
        self.layout = None;
        self.doc = None;
        self.dirty = false;
        let url = self.history[self.at].url.clone();
        let result = if let Some(document) = (sources.resolve)(&url) {
            Ok((url, document))
        } else if let Some(jobs) = &sources.jobs {
            let request = Arc::new(Request { tab, url });
            if jobs.send(Arc::downgrade(&request)).is_ok() {
                self.pending = Some(request);
                return;
            }
            Err("The document loader is unavailable.".into())
        } else {
            Err("This build can only open local pages supplied by the app.".into())
        };
        self.finish(tab, result, out);
    }

    fn finish(&mut self, tab: TabId, result: Loaded, out: &impl Fn(Incoming)) {
        self.pending = None;
        let say = |event| out(Incoming::Event(event));
        match result {
            Ok((url, document)) => {
                if self.history[self.at].url != url {
                    self.history[self.at] = Visit { url: url.clone(), scroll: 0.0 };
                    self.last = Picture::default();
                }
                let doc = Document::parse(document);
                say(Event::Url { tab, url });
                say(Event::Title { tab, title: doc.title.clone() });
                self.doc = Some(doc);
                self.dirty = true;
            }
            Err(reason) => {
                let url = self.history[self.at].url.clone();
                say(Event::Failed { tab, url, reason });
            }
        }
        say(Event::History { tab, back: self.at > 0, forward: self.at + 1 < self.history.len() });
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
            out(Incoming::Event(Event::Failed { tab, url: self.history[self.at].url.clone(), reason: "Unsupported page size or scale.".into() }));
            return;
        }
        let layout = self.layout.get_or_insert_with(|| Layout::new(doc, fonts, width as f32 / scale));
        let scroll = &mut self.history[self.at].scroll;
        *scroll = scroll.clamp(0.0, (layout.height - height as f32 / scale).max(0.0));
        let frame = layout.draw(fonts, tab, self.size, scale, *scroll, &mut self.last);
        if !frame.tiles.is_empty() {
            self.waiting = true;
            out(Incoming::Frame(frame));
        }
    }
}

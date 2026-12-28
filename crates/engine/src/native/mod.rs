//! Experimental backend for trusted, host-supplied documents. All content runs in
//! the embedding process. With scripting, only the synchronous resolver can
//! supply executable documents. Background loader results always remain inert.

mod document;
mod input;
mod keys;
mod find;
#[cfg(feature = "scripting")]
mod script;
mod layout;
mod navigation;
mod paint;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread;

use crate::{Command, EditAction, Event, Incoming, LoadState, MouseAction, MouseButton, Picture, TabId};
use document::Document;
#[cfg(all(feature = "reader", target_os = "linux"))]
pub(crate) use document::supported_media;
use layout::{Fonts, Layout};
use navigation::Visit;

pub const DEMO_URL: &str = "about:varco";

/// Built-in documents available without network access.
pub fn demo(url: &str) -> Option<String> {
    match url {
        DEMO_URL => Some(include_str!("demo.html").to_owned()),
        #[cfg(feature = "scripting")]
        "about:interactive" => Some(include_str!("interactive.html").to_owned()),
        "about:layout" => Some(include_str!("inside.html").to_owned()),
        _ => None,
    }
}

/// Tightly packed, unpremultiplied RGBA pixels in row-major order.
/// A raster belongs to a single document and has no URL or access to the network.
#[derive(Clone, Debug)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Raster {
    pub fn valid(&self) -> bool {
        (1..=1600).contains(&self.width) && (1..=1200).contains(&self.height)
            && self.rgba.len() == (self.width * self.height * 4) as usize
    }
}

/// A trusted template and its decoded images. An img element indexes this
/// document's rasters using the zero-based data-varco-image attribute.
pub struct LoadedDocument {
    pub url: String,
    pub html: String,
    pub images: Vec<Raster>,
}

impl From<(String, String)> for LoadedDocument {
    fn from((url, html): (String, String)) -> Self {
        Self { url, html, images: Vec::new() }
    }
}

type Loaded = Result<LoadedDocument, String>;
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
    script_local: bool,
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
    /// Resolve trusted documents supplied by the app with scripts disabled. A reload
    /// calls the resolver again. Returning None reports a failed navigation.
    pub fn start(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, None, false, out)
    }

    /// Leave scripts disabled and try the local resolver first. For unknown addresses, up to four workers
    /// ask the host for a final URL and trusted document, or a displayable error.
    /// The host controls access, resource limits and timeouts. Leaving the page
    /// discards a late result but cannot interrupt a callback already running.
    pub fn start_with_loader(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: impl Fn(&str) -> Result<(String, String), String> + Send + Sync + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, Some(Arc::new(move |url| load(url).map(LoadedDocument::from))), false, out)
    }

    /// Allow classic inline scripts and host evaluation only on documents
    /// returned by `resolve`. These scripts run inside the embedding process.
    /// Only use this for code shipped with the application or trusted fixtures.
    /// The loader must still supply trusted templates. It cannot enable scripts.
    #[cfg(feature = "scripting")]
    pub fn start_scripted(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: impl Fn(&str) -> Result<(String, String), String> + Send + Sync + 'static,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, Some(Arc::new(move |url| load(url).map(LoadedDocument::from))), true, out)
    }

    /// Resolve pages with document-local images. Scripts can only run on
    /// trusted documents from the synchronous resolver, if explicitly enabled.
    pub fn start_with_resources(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: impl Fn(&str) -> Result<LoadedDocument, String> + Send + Sync + 'static,
        script_local: bool,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::run(resolve, Some(Arc::new(load)), script_local, out)
    }

    fn run(
        resolve: impl Fn(&str) -> Option<String> + Send + 'static,
        load: Option<Arc<Loader>>,
        script_local: bool,
        out: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, commands) = mpsc::channel();
        let jobs = load.map(|load| workers(load, &sender)).transpose()?;
        thread::Builder::new().name("Varco layout".into()).spawn(move || {
            let sources = Sources { resolve: &resolve, jobs, script_local };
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
                            page.finish(tab, result, false, &out);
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

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Link(usize),
    Control(usize),
}

struct Page {
    #[cfg(feature = "scripting")]
    runtime: Option<script::Runtime>,
    input: input::Input,
    find: find::Find,
    field: Option<(i32, i32, i32, i32)>,
    reflow: bool,
    history: Vec<Visit>,
    at: usize,
    pressed: Option<Target>,
    hovered: Option<Target>,
    pending: Option<Arc<Request>>,
    doc: Option<std::rc::Rc<Document>>,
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
            #[cfg(feature = "scripting")]
            runtime: None,
            find: find::Find::default(),
            input: input::Input::default(), field: None, reflow: false,
            history: vec![Visit::new(url)], at: 0, pressed: None, hovered: None,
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
            Command::Navigate { url, .. } => {
                let url = if url.starts_with('#') {
                    input::link(&self.history[self.at].url, &url).unwrap_or(url)
                } else { url };
                if self.jump(tab, &url, out) {
                    // The view marks address-bar navigations loading immediately.
                    out(Incoming::Event(Event::Load { tab, state: LoadState::Complete }));
                } else {
                    self.navigate(tab, url, sources, out);
                }
            }
            Command::Reload { .. } => self.load(tab, sources, out),
            Command::Stop { .. } if self.pending.is_some() => self.finish(tab, Err("Loading stopped.".into()), false, out),
            Command::Back { .. } => self.go(tab, -1, sources, out),
            Command::Forward { .. } => self.go(tab, 1, sources, out),
            Command::Go { delta, .. } => self.go(tab, delta, sources, out),
            #[cfg(feature = "scripting")]
            Command::Eval { id, script, .. } => self.evaluate(tab, id, &script, out),
            #[cfg(not(feature = "scripting"))]
            Command::Eval { id, .. } => out(Incoming::Event(Event::Evaluated {
                tab, id, result: Err("Scripting is disabled in this build.".into()),
            })),
            Command::Mouse { action, button, x, y, .. } => {
                #[cfg(feature = "scripting")]
                if button == MouseButton::Left && matches!(action, MouseAction::Down | MouseAction::Up)
                    && self.script_pointer(tab, action == MouseAction::Down, x, y, out) {
                    self.pressed = None;
                    return;
                }
                let hit = self.target_at(x, y);
                match action {
                    MouseAction::Move => self.hover(tab, hit, out),
                    MouseAction::Down => self.pressed = if button == MouseButton::Left { hit } else { None },
                    MouseAction::Up => {
                        let pressed = self.pressed.take();
                        if button == MouseButton::Left && pressed == hit {
                            if let Some(url) = self.destination(hit) {
                                if !self.jump(tab, &url, out) { self.navigate(tab, url, sources, out) }
                            } else if let Some(Target::Control(index)) = hit {
                                let node = &self.layout.as_ref().unwrap().controls[index].node;
                                self.input.focus(Some(node));
                                if !self.input.editing() && self.activate(tab, sources, out) {
                                    return;
                                }
                                self.redraw_input(tab, out);
                            } else if self.input.focused() {
                                self.input.clear();
                                self.redraw_input(tab, out);
                            }
                        }
                    }
                }
            }
            Command::MouseLeave { .. } => self.reset_pointer(tab, out),
            Command::Key { key, down: true, modifiers, repeat, .. } if self.shown => {
                #[cfg(feature = "scripting")]
                let before = self.input.active().map(|n| document::attribute(&n, "value"));
                let plain = !modifiers.ctrl && !modifiers.meta && !modifiers.alt;
                if plain && key == "Tab" {
                    if let Some(layout) = &self.layout {
                        self.input.tab(layout, modifiers.shift);
                        self.redraw_input(tab, out);
                    }
                } else if plain && (key == "Enter" || (key == " " && self.input.focused() && !self.input.editing())) {
                    if !repeat {
                        self.activate(tab, sources, out);
                    }
                } else if key == "Escape" && self.input.focused() {
                    self.input.clear();
                    self.redraw_input(tab, out);
                } else if self.input.key(&key, modifiers) {
                    #[cfg(feature = "scripting")]
                    if let Some(node) = self.input.active()
                        && before.as_deref() != Some(&document::attribute(&node, "value")) {
                        self.script_event(tab, &node, "input", out);
                    }
                    self.redraw_input(tab, out);
                } else if plain && !self.input.editing() {
                    self.scroll_key(tab, &key, modifiers.shift, out);
                }
            }
            Command::Compose { text, done: true, .. } if self.shown && self.input.insert(&text) => {
                #[cfg(feature = "scripting")]
                if let Some(node) = self.input.active() {
                    self.script_event(tab, &node, "input", out);
                }
                self.redraw_input(tab, out);
            }
            Command::Edit { action: EditAction::SelectAll, .. } if self.shown => {
                if self.input.key("a", crate::Modifiers { ctrl: true, ..Default::default() }) {
                    self.redraw_input(tab, out);
                }
            }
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
            Command::Find { text, forward, again, match_case, .. } => {
                if let Some(y) = self.find.search(self.layout.as_ref(), text, match_case, forward, again) {
                    let height = self.size.1 as f32 / self.factor();
                    let scroll = &mut self.history[self.at].scroll;
                    if y < *scroll + 16.0 || y > *scroll + height - 8.0 {
                        *scroll = (y - height / 2.0).max(0.0);
                    }
                }
                self.reset_pointer(tab, out);
                self.dirty = true;
                out(Incoming::Event(Event::Found { tab, current: self.find.current, total: self.find.total }));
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

    fn activate(&mut self, tab: TabId, sources: &Sources<'_>, out: &impl Fn(Incoming)) -> bool {
        let Some(layout) = &self.layout else { return false };
        let Some(url) = self.input.submit(layout, &self.history[self.at].url) else { return false };
        #[cfg(feature = "scripting")]
        if let Some(form) = self.input.active().as_ref().and_then(input::form)
            && self.script_event(tab, &form, "submit", out) {
            self.redraw_input(tab, out);
            return true;
        }
        self.navigate(tab, url, sources, out);
        true
    }

    fn redraw_input(&mut self, tab: TabId, out: &impl Fn(Incoming)) {
        if let Some(bounds) = self.layout.as_ref().and_then(|layout| self.input.bounds(layout)) {
            let height = self.size.1 as f32 / self.factor();
            let scroll = &mut self.history[self.at].scroll;
            *scroll = scroll.max(bounds.y + bounds.height - height).min(bounds.y).max(0.0);
        }
        self.report_field(tab, out);
        // Keep the previous geometry until paint. Several keystrokes, including
        // Enter, may arrive before FrameShown releases the next frame.
        self.reflow = true;
        self.dirty = true;
    }

    fn report_field(&mut self, tab: TabId, out: &impl Fn(Incoming)) {
        let pixels = |n: f32| (n * self.factor()).round() as i32;
        let field = self.layout.as_ref().filter(|_| self.input.editing())
            .and_then(|layout| self.input.bounds(layout))
            .map(|b| (pixels(b.x), pixels(b.y - self.history[self.at].scroll), pixels(b.width), pixels(b.height)));
        if self.field != field {
            self.field = field;
            out(Incoming::Event(Event::Editing { tab, field }));
        }
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        // Ignore clicks while a pending resize or scroll has made the last frame stale.
        if !self.shown || self.dirty || !(0.0..self.size.0 as f32).contains(&x) || !(0.0..self.size.1 as f32).contains(&y) {
            return None;
        }
        let scale = self.factor();
        let layout = self.layout.as_ref()?;
        let (x, y, scroll) = (x / scale, y / scale, self.history[self.at].scroll);
        layout.control_at(x, y, scroll).map(Target::Control)
            .or_else(|| layout.link_at(x, y, scroll).map(Target::Link))
    }

    fn destination(&self, hit: Option<Target>) -> Option<String> {
        let Target::Link(index) = hit? else { return None };
        let href = &self.layout.as_ref()?.links.get(index)?.url;
        input::link(&self.history[self.at].url, href)
    }

    fn hover(&mut self, tab: TabId, hit: Option<Target>, out: &impl Fn(Incoming)) {
        if self.hovered == hit {
            return;
        }
        self.hovered = hit;
        let cursor = match hit {
            Some(Target::Control(i)) if self.layout.as_ref().is_some_and(|l| input::editable(&l.controls[i].node)) => "text",
            Some(_) => "pointer",
            None => "default",
        };
        out(Incoming::Event(Event::Cursor { tab, cursor: cursor.into() }));
        out(Incoming::Event(Event::Hover { tab, url: self.destination(hit) }));
    }

    fn reset_pointer(&mut self, tab: TabId, out: &impl Fn(Incoming)) {
        #[cfg(feature = "scripting")]
        if let Some(js) = &mut self.runtime { js.reset_pointer() }
        self.pressed = None;
        self.hover(tab, None, out);
    }

    fn navigate(&mut self, tab: TabId, url: String, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        if self.history[self.at].url != url {
            self.history.truncate(self.at + 1);
            self.history.push(Visit::new(url));
            self.at += 1;
            self.last = Picture::default();
        }
        self.load(tab, sources, out);
    }

    fn load(&mut self, tab: TabId, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        self.reset_pointer(tab, out);
        self.input.clear();
        self.find = find::Find::default();
        self.report_field(tab, out);
        out(Incoming::Event(Event::Load { tab, state: LoadState::Started }));
        self.pending = None;
        self.layout = None;
        self.doc = None;
        #[cfg(feature = "scripting")]
        { self.runtime = None; }
        self.dirty = false;
        // Fragment identifiers are client-side and never leave for the loader.
        let url = self.history[self.at].resource().to_owned();
        let result = if let Some(document) = (sources.resolve)(&url) {
            Ok(LoadedDocument::from((url, document)))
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
        self.finish(tab, result, sources.script_local, out);
    }

    fn finish(&mut self, tab: TabId, result: Loaded, _scripted: bool, out: &impl Fn(Incoming)) {
        self.pending = None;
        let say = |event| out(Incoming::Event(event));
        match result {
            Ok(LoadedDocument { url, html, images }) => {
                let visit = &mut self.history[self.at];
                if visit.resource() != url { self.last = Picture::default() }
                visit.arrived(url);
                let url = visit.url.clone();
                let mut doc = Document::parse(html);
                doc.images = images;
                let doc = std::rc::Rc::new(doc);
                let title = doc.title.clone();
                #[cfg(feature = "scripting")]
                let title = if _scripted {
                    let width = self.size.0 as f32 / self.factor();
                    self.runtime = script::Runtime::new(doc.clone(), width, &url).ok();
                    self.runtime.as_ref().map_or(title, script::Runtime::title)
                } else {
                    title
                };
                say(Event::Url { tab, url });
                say(Event::Title { tab, title });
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
        if std::mem::take(&mut self.reflow) {
            self.layout = None;
        }
        if self.layout.is_none() {
            self.find.clear_marks();
        }
        let layout = self.layout.get_or_insert_with(|| Layout::new(doc, fonts, width as f32 / scale));
        let visit = &mut self.history[self.at];
        visit.position(layout, height as f32 / scale);
        self.find.highlight(layout, fonts);
        let frame = layout.draw((fonts, &doc.images), tab, self.size, scale, visit.scroll, &mut self.last);
        self.find.restore(layout);
        self.report_field(tab, out);
        if !frame.tiles.is_empty() {
            self.waiting = true;
            out(Incoming::Frame(frame));
        }
    }
}

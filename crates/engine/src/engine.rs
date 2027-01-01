//! Servo on a thread of the app.
//!
//! The thread owns a winit event loop for a hidden 64×64 window: its GL
//! context (the GPU, so WebGL works) is shared by every tab's offscreen
//! framebuffer. Commands reach it through the loop's proxy; events and
//! frames leave through the app's callback, on this thread.
//!
//! On macOS windows are the main thread's, and that is the app's: there GL
//! has a surface without a window, and the loop is a channel's ([`mac`]).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use net::downloads;
use net::resource_thread::certificate_overrides;
use script::{NotificationNews, NotificationRequest};

use crate::steps::{Step, tell as diagnostic};
use euclid::{Point2D, Scale, Size2D};
use servo::{
    AllowOrDenyRequest, AuthenticationRequest, ClipboardAction, Code, ColorPicker,
    CompositionEvent, CompositionState, ContextMenuElementInformationFlags,
    CreateNewWebViewRequest, Cursor, DeviceIntRect, DevicePoint, EmbedderControl,
    EmbedderControlId, FilePicker, ImeEvent, InputEvent, InputEventId, InputEventResult, InputMethodType,
    JSValue, Key, KeyState,
    KeyboardEvent, LoadStatus, Location, Modifiers, MouseButtonAction, MouseButtonEvent,
    MouseLeftViewportEvent, MouseMoveEvent, OffscreenRenderingContext, PermissionFeature,
    PermissionRequest, PixelFormat, RenderingContext, RgbColor, SelectElement,
    SelectElementOptionOrOptgroup, Servo, ServoBuilder, SimpleDialog, WebView, WebViewBuilder,
    WebViewId, WebViewPoint, WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};

#[cfg(feature = "webdriver")]
pub(crate) mod webdriver;

#[cfg(target_os = "macos")]
use crate::mac as system;
use crate::sound;
#[cfg(not(target_os = "macos"))]
use crate::winit_loop as system;
use crate::{
    AskId, Command, DialogKind, DownloadState, EditAction, Event, Frame, Incoming, LoadState,
    MouseAction, MouseButton, NotifyNews, PermissionKind, SelectOption, SiteNote, TILE, TabId, Tile,
};

/// Servo (and winit's event loop) start once per process.
static STARTED: AtomicBool = AtomicBool::new(false);

/// How long dropping the engine waits for Servo to shut down. An app that ends before it has can
/// crash on its way out: JavaScript's threads still run while what they use is taken down.
const SHUTDOWN_WITHIN: Duration = Duration::from_secs(10);
/// How long a hidden tab keeps its graphics memory.
const FREED_AFTER: Duration = Duration::from_secs(5);

/// An arrow of a number's field held by the mouse repeats after so long, and then so often: Firefox's times.
const HELD_AFTER: Duration = Duration::from_millis(250);
const HELD_EVERY: Duration = Duration::from_millis(if cfg!(target_os = "macos") { 25 } else { 50 });

/// What wakes the event loop.
pub(crate) enum Wake {
    /// Servo has work (its waker).
    Servo,
    /// A command from the app.
    Command(Command),
    UserStyle(Option<String>),
    /// A tab's sound begins, or ends.
    Audible(WebViewId, bool),
    /// A tab has something to play, and there is no FFmpeg.
    NoPlayer(WebViewId),
    /// A page's notification, or its question about them.
    Notify(NotificationRequest),
    /// Something of a download, from the network's threads.
    Download(downloads::Told),
    /// The left button is still down on a tab's page ([`Engine::held`]).
    Held(TabId),
    /// The app is done with the engine: shut down.
    Gone,
}

/// The app's callback, on the engine's thread.
type Out = Rc<dyn Fn(Incoming)>;

/// The app's side: the loop's proxy, and the thread's end.
pub(crate) struct Handle {
    proxy: system::Proxy,
    done: Mutex<mpsc::Receiver<()>>,
}

impl Handle {
    pub(crate) fn start(
        user_agent: Option<String>,
        profile: Option<PathBuf>,
        ffmpeg: Option<PathBuf>,
        on_incoming: impl Fn(Incoming) + Send + 'static,
    ) -> io::Result<Handle> {
        if !crate::apart::is_ready() {
            return Err(io::Error::other(
                "varco_engine::page_process() is to be the first line of main",
            ));
        }
        if STARTED.swap(true, Ordering::SeqCst) {
            return Err(io::Error::other(
                "the browser stopped: restart the app to browse again",
            ));
        }
        diagnostic(Step::EngineStarting, None);
        crate::media::sweep();
        crate::media::install(ffmpeg);
        // Its pages are its own threads there.
        if cfg!(target_os = "macos") {
            crate::distant::install();
        }
        let (ready, proxy) = mpsc::channel::<io::Result<system::Proxy>>();
        let (finished, done) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("browser".into())
            .spawn(move || {
                let out: Out = Rc::new(on_incoming);
                let ended = panic::catch_unwind(AssertUnwindSafe(|| run(user_agent, profile, &out, ready)));
                let why = match ended {
                    Ok(why) => why,
                    Err(panic) => {
                        diagnostic(Step::EnginePanicked, None);
                        Some(format!("The browser stopped: {}", panic_text(&panic)))
                    }
                };
                if let Some(why) = why {
                    diagnostic(Step::EngineFailed, None);
                    tracing::warn!(target: "browser", %why, "engine stopped");
                    out(Incoming::Exited(why));
                } else {
                    diagnostic(Step::EngineStopped, None);
                }
                let _ = finished.send(());
            })?;
        let proxy = proxy
            .recv()
            .map_err(|_| io::Error::other("the browser didn't start"))??;
        Ok(Handle {
            proxy,
            done: Mutex::new(done),
        })
    }

    pub(crate) fn send(&self, command: Command) {
        let _ = self.proxy.send_event(Wake::Command(command));
    }

    pub(crate) fn style(&self, css: Option<String>) {
        let _ = self.proxy.send_event(Wake::UserStyle(css));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.proxy.send_event(Wake::Gone).is_ok() {
            let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
            if done.recv_timeout(SHUTDOWN_WITHIN).is_err() {
                tracing::warn!(target: "browser", "the engine did not stop in time");
            }
        }
    }
}

/// The engine thread: the event loop until the app is done with it. Returns
/// why it stopped when it wasn't asked to.
fn run(
    user_agent: Option<String>,
    profile: Option<PathBuf>,
    out: &Out,
    ready: mpsc::Sender<io::Result<system::Proxy>>,
) -> Option<String> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (event_loop, proxy) = match system::event_loop() {
        Ok(event_loop) => event_loop,
        Err(e) => {
            diagnostic(Step::EventLoopFailed, None);
            let _ = ready.send(Err(io::Error::other(format!(
                "the browser didn't start: {e}"
            ))));
            return None;
        }
    };
    if ready.send(Ok(proxy.clone())).is_err() {
        return None;
    }
    let mut app = App::Starting {
        proxy,
        out: out.clone(),
        user_agent,
        profile,
    };
    if let Err(e) = system::run(event_loop, &mut app) {
        return Some(format!("The browser stopped: {e}"));
    }
    match app {
        App::Failed(why) => Some(why),
        _ => None,
    }
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a crash in the engine".into())
}

#[derive(Clone)]
struct Waker {
    proxy: system::Proxy,
    /// It is asked already, and the engine has not begun yet: a busy page asks for more than there is
    /// time for, and what the person does would wait behind all of it.
    asked: Arc<AtomicBool>,
}

impl servo::EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn servo::EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        if !self.asked.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(Wake::Servo);
        }
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum App {
    Starting {
        proxy: system::Proxy,
        out: Out,
        user_agent: Option<String>,
        profile: Option<PathBuf>,
    },
    Running(Engine),
    Stopped,
    /// Servo couldn't start (no GL): why.
    Failed(String),
}

impl App {
    /// Start Servo on the GL that `gl` opens, the first time; false if it could not.
    pub(crate) fn start(&mut self, gl: impl FnOnce() -> Result<(WindowRenderingContext, system::Screen), String>) -> bool {
        let App::Starting {
            proxy,
            out,
            user_agent,
            profile,
        } = self
        else {
            return true;
        };
        match Engine::start(gl, proxy.clone(), out.clone(), user_agent.take(), profile.take()) {
            Ok(engine) => {
                diagnostic(Step::EngineReady, None);
                (engine.out)(Incoming::Event(Event::Ready));
                *self = App::Running(engine);
                true
            }
            Err(why) => {
                *self = App::Failed(why);
                false
            }
        }
    }

    /// Something for the engine; false once the app is done with it.
    pub(crate) fn wake(&mut self, wake: Wake) -> bool {
        if let Wake::Gone = wake {
            diagnostic(Step::EngineStopping, None);
            // Dropping the tabs, then Servo, shuts the engine down cleanly
            // (storage flushed) before the loop ends.
            if let App::Running(engine) = std::mem::replace(self, App::Stopped) {
                // A window that no tab took holds itself, and Servo with it.
                drop(engine.windows.take());
                drop(engine);
            }
            return false;
        }
        let App::Running(engine) = self else {
            return true;
        };
        match wake {
            Wake::Command(command) => engine.handle(command),
            Wake::UserStyle(css) => engine.set_user_style(css),
            Wake::Download(told) => engine.download(told),
            Wake::Audible(webview, on) => engine.audible(webview, on),
            Wake::NoPlayer(webview) => engine.no_player(webview),
            Wake::Notify(request) => engine.notify(request),
            Wake::Held(tab) => engine.still_held(tab),
            _ => {}
        }
        engine.pump();
        true
    }

    /// Nothing more to hear for now. Returns when to come back even if nothing comes.
    pub(crate) fn rest(&mut self) -> Option<Instant> {
        let App::Running(engine) = self else {
            return None;
        };
        engine.pump();
        let next = engine.free_hidden().into_iter().chain(engine.held()).chain(engine.drop_windows()).min();
        #[cfg(target_os = "linux")]
        let next = next.into_iter().chain(engine.still_at()).min();
        next
    }
}

/// Servo, its GL, and the open tabs.
pub(crate) struct Engine {
    // Field order is drop order: tabs (and their webviews) before Servo,
    // the window last.
    tabs: HashMap<TabId, Tab>,
    /// The tabs an agent drives ([`Command::Automated`]).
    automated: HashSet<TabId>,
    /// The tabs in a sandbox that isn't their page's ([`Command::Sandboxed`]).
    sandboxed: HashMap<TabId, u32>,
    /// Whose tab the downloads on their way are.
    downloads: HashMap<AskId, TabId>,
    /// The private tabs open: with the last one goes what they stored.
    private: HashSet<TabId>,
    windows: Windows,
    contents: Rc<servo::UserContentManager>,
    user_style: Option<Rc<servo::user_contents::UserStyleSheet>>,
    servo: Servo,
    gl: Rc<WindowRenderingContext>,
    out: Out,
    /// The GL buffer a page's pixels are read into, and its size ([`read_page`]).
    pixels: (u32, usize),
    screen: system::Screen,
    /// Servo asked for a turn that has not begun ([`Waker`]).
    asked: Arc<AtomicBool>,
    proxy: system::Proxy,
    /// What the tests ask for, and the tab they are on ([`webdriver`]).
    #[cfg(feature = "webdriver")]
    webdriver: Option<crossbeam_channel::Receiver<servo::WebDriverCommandMsg>>,
    #[cfg(feature = "webdriver")]
    selected: Option<TabId>,
}

struct Tab {
    webview: WebView,
    ctx: Rc<OffscreenRenderingContext>,
    state: Rc<TabState>,
    #[cfg(target_os = "linux")]
    moving: RefCell<crate::moving::Moving>,
}

/// What a page asks of the person, until the app answers.
enum Ask {
    Dialog(EmbedderControlId, SimpleDialog),
    Leave(AllowOrDenyRequest),
    SignIn(AuthenticationRequest),
    Permission(PermissionRequest),
}

fn next_ask() -> AskId {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// The windows that pages opened and that no tab has yet, by their number ([`Event::OpenTab`]).
type Windows = Rc<RefCell<HashMap<u64, Tab>>>;

/// How long a window waits for a tab that says it takes it ([`Command::Window`]).
const WINDOW_WAITS: Duration = Duration::from_secs(10);

/// A window that no tab has: it stays on `about:blank`, and what it goes to is asked of nobody before the app
/// has a tab for it.
struct Waits {
    number: u64,
    /// The page that opened it, and whether it was to go behind that one.
    opener: Rc<TabState>,
    background: bool,
    /// The two know of each other. Without, the app opens a new tab at the address, and that tab has it.
    linked: bool,
    /// The address that the app was told.
    told: Option<String>,
    until: Instant,
    /// The tab that is to have it once it opens.
    tab: Option<TabId>,
    goes: Vec<servo::NavigationRequest>,
    closed: bool,
}

impl Drop for Waits {
    fn drop(&mut self) {
        // Let go without an answer, a request goes on.
        self.goes.drain(..).for_each(servo::NavigationRequest::deny);
    }
}

/// What a tab's delegate and the engine share.
struct TabState {
    /// 0 while it `waits`.
    id: Cell<TabId>,
    out: Out,
    asks: RefCell<HashMap<AskId, Ask>>,
    /// The pages of the tab's history before the one shown, and after it.
    around: Cell<(usize, usize)>,
    /// Ctrl or Cmd is down, and the last click was with it or with the middle button: what it
    /// opens goes behind the page.
    command_key: Cell<bool>,
    behind: Cell<bool>,
    private: bool,
    /// The page of a certificate that is not good is shown: its host, and the certificate,
    /// empty when it can't be let pass.
    certificate: RefCell<Option<(String, Vec<u8>)>>,
    /// It crashed, and Servo loads a page of its own in its place.
    crashed: Cell<bool>,
    /// The app was told that this page needs FFmpeg.
    no_player: Cell<bool>,
    /// Servo painted a frame the app hasn't been sent.
    dirty: Cell<bool>,
    /// The app shows another tab: Servo draws this one all white.
    hidden: Cell<bool>,
    /// Hidden since then, with its graphics memory still taken ([`Engine::free_hidden`]).
    hidden_since: Cell<Option<Instant>>,
    /// A frame is with the app, not yet shown.
    in_flight: Cell<bool>,
    // One breadcrumb per load, not on every animation frame.
    first_paint: Cell<bool>,
    first_readback: Cell<bool>,
    /// An open `<select>` picker, waiting for the app's answer.
    select: RefCell<Option<SelectElement>>,
    /// The colour field whose panel is open.
    color: RefCell<Option<ColorPicker>>,
    /// The field for files whose dialog is open.
    files: RefCell<Option<FilePicker>>,
    /// The field the caret is in ([`Event::Editing`]), and what an input method has
    /// written there so far.
    field: Cell<Option<EmbedderControlId>>,
    composing: RefCell<Option<String>>,
    gl: Rc<WindowRenderingContext>,
    windows: Windows,
    contents: Rc<servo::UserContentManager>,
    /// It is a window that a page opened, and no tab has it yet.
    waits: RefCell<Option<Waits>>,
    /// The monitor's size, and the tab's own (device pixels): what
    /// `screen.width` and `outerWidth` answer.
    screen: Cell<Option<(i32, i32)>>,
    size: Cell<(i32, i32)>,
    /// The app's window on the screen ([`Command::Place`]).
    window: Cell<Option<(i32, i32, i32, i32)>>,
    held: Cell<Option<Held>>,
}

/// The left button is down on the page.
#[derive(Clone, Copy)]
enum Held {
    /// The page is to hear so at that moment.
    Until(Instant),
    /// The moment came: it goes through the queue, behind what the person did meanwhile.
    Queued,
    /// Told then, and the page has not answered yet.
    Told(InputEventId, Instant),
}

impl TabState {
    fn new(
        out: Out,
        gl: Rc<WindowRenderingContext>,
        windows: Windows,
        contents: Rc<servo::UserContentManager>,
        private: bool,
        screen: Option<(i32, i32)>,
        size: (i32, i32),
    ) -> Self {
        TabState {
            id: Cell::new(0),
            out,
            asks: RefCell::default(),
            around: Cell::new((0, 0)),
            command_key: Cell::new(false),
            behind: Cell::new(false),
            private,
            certificate: RefCell::new(None),
            crashed: Cell::new(false),
            dirty: Cell::new(false),
            hidden: Cell::new(false),
            hidden_since: Cell::new(None),
            in_flight: Cell::new(false),
            no_player: Cell::new(false),
            first_paint: Cell::new(true),
            first_readback: Cell::new(true),
            select: RefCell::new(None),
            color: RefCell::new(None),
            files: RefCell::new(None),
            field: Cell::new(None),
            composing: RefCell::new(None),
            gl,
            windows,
            contents,
            waits: RefCell::new(None),
            screen: Cell::new(screen),
            size: Cell::new(size),
            window: Cell::new(None),
            held: Cell::new(None),
        }
    }

    /// Nothing of it is drawn now: its last frame is not on screen yet, or nobody looks at it.
    fn rests(&self) -> bool {
        self.in_flight.get() || self.hidden.get()
    }
}

impl Tab {
    /// Ctrl and a key (Cmd on macOS), pressed and let go.
    fn chord(&self, key: &str, code: &str) {
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        // Let go last of all: what the last key was pressed with, the next click is too, and with Ctrl
        // a link opens in another tab.
        for (state, modifiers) in [(KeyState::Down, modifiers), (KeyState::Up, Modifiers::empty())] {
            self.webview.notify_input_event(InputEvent::Keyboard(
                KeyboardEvent::new_without_event(
                    state,
                    Key::Character(key.into()),
                    code.parse().unwrap_or(Code::Unidentified),
                    Location::Standard,
                    modifiers,
                    false,
                    false,
                ),
            ));
        }
    }

    /// [`Command::Compose`], as the page hears it: `compositionstart`, an update at each change,
    /// `compositionend`.
    fn compose(&self, text: String, done: bool) {
        let say = |state, data: &str| {
            let event = CompositionEvent {
                state,
                data: data.to_owned(),
            };
            self.webview
                .notify_input_event(InputEvent::Ime(ImeEvent::Composition(event)));
        };
        let before = self.state.composing.take();
        if before.is_none() {
            if text.is_empty() {
                return;
            }
            say(CompositionState::Start, "");
        }
        if before.as_ref() != Some(&text) {
            say(CompositionState::Update, &text);
        }
        if done {
            say(CompositionState::End, &text);
        } else {
            *self.state.composing.borrow_mut() = Some(text);
        }
    }
}

impl Engine {
    fn start(
        gl: impl FnOnce() -> Result<(WindowRenderingContext, system::Screen), String>,
        proxy: system::Proxy,
        out: Out,
        user_agent: Option<String>,
        profile: Option<PathBuf>,
    ) -> Result<Engine, String> {
        diagnostic(Step::GlStarting, None);
        let (gl, screen) = gl()?;
        let gl = Rc::new(gl);
        let _ = gl.make_current();

        let mut opts = servo::Opts::default();
        // On macOS a page is still in the app's process: nobody has tried it otherwise there.
        opts.multiprocess = cfg!(not(target_os = "macos"));
        // A page that goes down says so in its tab, and the others stay.
        opts.hard_fail = !opts.multiprocess;
        if let Some(profile) = profile {
            // For the person alone: it holds their cookies.
            let mut folder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
            let _ = folder.recursive(true).create(&profile);
            opts.config_dir = Some(profile);
        }
        style_prefs();
        let downloads = Mutex::new(proxy.clone());
        downloads::listen(move |told| {
            let proxy = downloads.lock().unwrap_or_else(|e| e.into_inner());
            let _ = proxy.send_event(Wake::Download(told));
        });
        let sounds = proxy.clone();
        sound::listen(move |webview, on| {
            let _ = sounds.send_event(Wake::Audible(webview, on));
        });
        let players = proxy.clone();
        crate::media::listen(move |webview| {
            let _ = players.send_event(Wake::NoPlayer(webview));
        });
        // From the pages' own threads, each in its turn (the proxy is not for many at once
        // on every system).
        let pages = Mutex::new(proxy.clone());
        script::on_notification_request(move |request| {
            let proxy = pages.lock().unwrap_or_else(|e| e.into_inner());
            let _ = proxy.send_event(Wake::Notify(request));
        });
        diagnostic(Step::ServoStarting, None);
        let asked = Arc::new(AtomicBool::new(false));
        let waker = Waker { proxy: proxy.clone(), asked: asked.clone() };
        #[cfg_attr(not(feature = "webdriver"), expect(unused_mut))]
        let mut preferences = preferences(user_agent);
        #[cfg(feature = "webdriver")]
        webdriver::configure(&mut opts, &mut preferences);
        #[cfg(feature = "webdriver")]
        let asks = (waker.clone(), preferences.clone());
        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(preferences)
            .event_loop_waker(Box::new(waker))
            .build();
        // Its channels ask for Servo's options, which are there from here on.
        #[cfg(feature = "webdriver")]
        let webdriver = webdriver::listen(asks.0, asks.1);
        // No `servo.setup_logging()`: the app's tracing already takes the
        // `log` records (Servo's too), and a second logger can't be set.
        Ok(Engine {
            tabs: HashMap::new(),
            automated: HashSet::new(),
            sandboxed: HashMap::new(),
            downloads: HashMap::new(),
            private: HashSet::new(),
            windows: Rc::default(),
            contents: Rc::new(servo::UserContentManager::new(&servo)),
            user_style: None,
            servo,
            gl,
            out,
            pixels: (0, 0),
            screen,
            asked,
            proxy,
            #[cfg(feature = "webdriver")]
            webdriver,
            #[cfg(feature = "webdriver")]
            selected: None,
        })
    }

    fn set_user_style(&mut self, css: Option<String>) {
        if let Some(old) = self.user_style.take() {
            self.contents.remove_stylesheet(old);
        }
        if let Some(css) = css {
            let sheet = Rc::new(servo::user_contents::UserStyleSheet::new(css, url::Url::parse("about:blank").unwrap()));
            self.contents.add_stylesheet(sheet.clone());
            self.user_style = Some(sheet);
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Open {
                tab,
                url,
                width,
                height,
                scale,
                private,
            } => {
                // Again before the first one: a page on its way out may have written since.
                if private && self.private.is_empty() {
                    self.servo.site_data_manager().forget_private();
                }
                if private {
                    self.private.insert(tab);
                }
                if !self.take_window(tab, &url, width, height, scale) {
                    self.open(tab, &url, width, height, scale)
                }
            }
            Command::Resize {
                tab,
                width,
                height,
                scale,
            } => {
                if let Some(t) = self.tabs.get(&tab) {
                    // Only the webview: its painter resizes the rendering
                    // context itself, and skips the viewport update when it
                    // finds the context already at the new size.
                    let size = dpi::PhysicalSize::new(width.max(1), height.max(1));
                    t.state.size.set((size.width as i32, size.height as i32));
                    // The monitor may have been rotated or changed too.
                    t.state.screen.set(self.screen.size());
                    t.webview.resize(size);
                    t.webview.set_hidpi_scale_factor(Scale::new(scale.max(0.5)));
                }
            }
            Command::Navigate { tab, url } => {
                diagnostic(Step::Navigate, tab);
                if let Some(t) = self.tabs.get(&tab) {
                    match parse_url(&url) {
                        Some(url) => t.webview.load(url),
                        None => (self.out)(Incoming::Event(Event::Load {
                            tab,
                            state: LoadState::Complete,
                        })),
                    }
                }
            }
            Command::Back { tab } => {
                diagnostic(Step::Back, tab);
                if let Some(t) = self.tabs.get(&tab)
                    && t.webview.can_go_back()
                {
                    t.webview.go_back(1);
                }
            }
            Command::Forward { tab } => {
                diagnostic(Step::Forward, tab);
                if let Some(t) = self.tabs.get(&tab)
                    && t.webview.can_go_forward()
                {
                    t.webview.go_forward(1);
                }
            }
            Command::Reload { tab } => {
                diagnostic(Step::Reload, tab);
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.reload();
                }
            }
            Command::Automated { tab } => {
                self.automated.insert(tab);
                if let Some(t) = self.tabs.get(&tab) {
                    script::set_automated(t.webview.id(), true);
                }
            }
            Command::Sandboxed { tab, flags } => {
                self.sandboxed.insert(tab, flags);
            }
            Command::Window { tab, window } => {
                let windows = self.windows.borrow();
                let Some(taken) = windows.get(&window).filter(|_| !self.tabs.contains_key(&tab)) else {
                    return;
                };
                if let Some(waits) = &mut *taken.state.waits.borrow_mut()
                    && waits.linked
                    && waits.told.is_some()
                    && waits.tab.is_none()
                {
                    waits.tab = Some(tab);
                    // What its session stored stays for as long as this tab.
                    if taken.state.private {
                        self.private.insert(tab);
                    }
                }
            }
            Command::NotifyAsked { id, .. } => script::notification_question_done(id),
            Command::NotifyNews { id, news, .. } => script::notification_news(
                id,
                match news {
                    NotifyNews::Shown => NotificationNews::Shown,
                    NotifyNews::Clicked => NotificationNews::Clicked,
                    NotifyNews::Closed => NotificationNews::Closed,
                    NotifyNews::Failed => NotificationNews::Failed,
                },
            ),
            Command::Place { tab, window, page } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.state.window.set(Some(window));
                    script::set_page_on_screen(t.webview.id(), page);
                }
            }
            Command::Close { tab } => {
                diagnostic(Step::TabClosing, tab);
                self.automated.remove(&tab);
                self.sandboxed.remove(&tab);
                // With the windows it opened that nobody takes, and the one it was to have.
                self.windows.borrow_mut().retain(|_, window| {
                    window.state.waits.borrow().as_ref().is_none_or(|waits| match waits.tab {
                        Some(taken) => taken != tab,
                        None => waits.opener.id.get() != tab,
                    })
                });
                if let Some(t) = self.tabs.remove(&tab) {
                    script::forget(t.webview.id());
                    sound::forget(t.webview.id());
                }
                if self.private.remove(&tab) && self.private.is_empty() {
                    self.servo.site_data_manager().forget_private();
                    if let Some(all) = certificate_overrides(true) {
                        all.clear_overrides();
                    }
                }
            }
            Command::ClearData {
                cookies,
                storage,
                cache,
            } => self
                .servo
                .site_data_manager()
                .clear_public(cookies, storage, cache),
            Command::Show { tab, shown } => {
                if let Some(t) = self.tabs.get(&tab) {
                    let was_hidden = t.state.hidden.replace(!shown);
                    if shown {
                        t.state.hidden_since.set(None);
                        t.webview.show();
                        if was_hidden {
                            // The white it has from when it was hidden is not for the app: the
                            // frame that shows the page comes after it.
                            t.webview.paint();
                        }
                        // What it painted last was for a size or a moment gone by.
                        t.state.dirty.set(!was_hidden);
                    } else {
                        t.webview.hide();
                        if !was_hidden {
                            t.state.hidden_since.set(Some(Instant::now()));
                        }
                    }
                }
            }
            Command::Theme { tab, dark } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.notify_theme_change(if dark {
                        servo::Theme::Dark
                    } else {
                        servo::Theme::Light
                    });
                }
            }
            Command::Focus { tab, focused } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.set_focused(focused);
                }
            }
            Command::Mouse {
                tab,
                action,
                button,
                x,
                y,
                at,
            } => {
                if action == MouseAction::Up {
                    diagnostic(Step::Click, tab);
                }
                if let Some(t) = self.tabs.get(&tab) {
                    if action != MouseAction::Move {
                        t.state
                            .behind
                            .set(button == MouseButton::Middle || t.state.command_key.get());
                        let holds = action == MouseAction::Down && button == MouseButton::Left;
                        t.state.held.set(holds.then(|| Held::Until(Instant::now() + HELD_AFTER)));
                    }
                    let point = WebViewPoint::Device(DevicePoint::new(x, y));
                    let event = match action {
                        MouseAction::Move => InputEvent::MouseMove(MouseMoveEvent::new(point)),
                        MouseAction::Down | MouseAction::Up => {
                            InputEvent::MouseButton(MouseButtonEvent::new(
                                if action == MouseAction::Down {
                                    MouseButtonAction::Down
                                } else {
                                    MouseButtonAction::Up
                                },
                                servo_button(button),
                                point,
                            ))
                        }
                    };
                    let send = || t.webview.notify_input_event(event);
                    match at {
                        Some(at) => drop(servo::send_input_of(at.into(), send)),
                        None => drop(send()),
                    }
                }
            }
            Command::MouseLeave { tab } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.notify_input_event(InputEvent::MouseLeftViewport(
                        MouseLeftViewportEvent::default(),
                    ));
                }
            }
            Command::Wheel { tab, dx, dy, x, y } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview
                        .notify_input_event(InputEvent::Wheel(WheelEvent::new(
                            WheelDelta {
                                x: dx,
                                y: dy,
                                z: 0.0,
                                mode: WheelMode::DeltaPixel,
                            },
                            WebViewPoint::Device(DevicePoint::new(x, y)),
                            // Shift scrolls sideways already where the app reads the wheel.
                            Modifiers::empty(),
                        )));
                }
            }
            Command::Key {
                tab,
                down,
                key,
                code,
                modifiers,
                repeat,
            } => {
                if let (Some(t), Ok(key)) = (self.tabs.get(&tab), Key::from_str(&key)) {
                    let mut mods = Modifiers::empty();
                    mods.set(Modifiers::CONTROL, modifiers.ctrl);
                    mods.set(Modifiers::SHIFT, modifiers.shift);
                    mods.set(Modifiers::ALT, modifiers.alt);
                    mods.set(Modifiers::META, modifiers.meta);
                    let command = if cfg!(target_os = "macos") {
                        modifiers.meta
                    } else {
                        modifiers.ctrl
                    };
                    t.state.command_key.set(command);
                    let code = Code::from_str(&code).unwrap_or(Code::Unidentified);
                    let location = match code {
                        Code::ControlLeft | Code::ShiftLeft | Code::AltLeft | Code::MetaLeft => {
                            Location::Left
                        }
                        _ => Location::Standard,
                    };
                    let event = KeyboardEvent::new_without_event(
                        if down { KeyState::Down } else { KeyState::Up },
                        key,
                        code,
                        location,
                        mods,
                        repeat,
                        t.state.composing.borrow().is_some(),
                    );
                    t.webview.notify_input_event(InputEvent::Keyboard(event));
                }
            }
            Command::Compose { tab, text, done } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.compose(text, done);
                }
            }
            Command::Edit { tab, action } => {
                if let Some(t) = self.tabs.get(&tab) {
                    let action = match action {
                        EditAction::Copy => ClipboardAction::Copy,
                        EditAction::Cut => ClipboardAction::Cut,
                        EditAction::Paste => ClipboardAction::Paste,
                        // The keys of these, which the page may take for itself.
                        EditAction::SelectAll => return t.chord("a", "KeyA"),
                        EditAction::Undo => return t.chord("z", "KeyZ"),
                        EditAction::Redo => return t.chord("y", "KeyY"),
                    };
                    t.webview
                        .notify_input_event(InputEvent::EditingAction(action));
                }
            }
            Command::FrameShown { tab } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.state.in_flight.set(false);
                }
            }
            #[cfg_attr(not(target_os = "linux"), expect(unused_variables))]
            Command::Look { tab } => {
                #[cfg(target_os = "linux")]
                if let Some(t) = self.tabs.get(&tab) {
                    t.moving.borrow_mut().look();
                }
            }
            #[cfg(target_os = "linux")]
            Command::Pictures { tab, pictures } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.moving.borrow_mut().take(self.gl.glow_gl_api(), &pictures);
                }
            }
            Command::SelectDone { tab, chosen } => {
                if let Some(t) = self.tabs.get(&tab)
                    && let Some(mut select) = t.state.select.borrow_mut().take()
                {
                    if let Some(id) = chosen {
                        select.select(vec![id]);
                    }
                    select.submit();
                }
            }
            Command::FilesDone { tab, paths } => {
                if let Some(t) = self.tabs.get(&tab)
                    && let Some(mut files) = t.state.files.borrow_mut().take()
                    && let Some(paths) = paths
                {
                    files.select(&paths);
                    files.submit();
                }
            }
            Command::DateDone { tab, value } => {
                if let Some(t) = self.tabs.get(&tab) {
                    script::date_picked(t.webview.id(), value);
                }
            }
            Command::Color { tab, value, done } => {
                let Some(t) = self.tabs.get(&tab) else {
                    return;
                };
                if !done {
                    if let Some(color) = value {
                        script::color_passed(t.webview.id(), color);
                    }
                } else if let Some(mut picker) = t.state.color.borrow_mut().take() {
                    if let Some([red, green, blue]) = value {
                        picker.select(Some(RgbColor { red, green, blue }));
                    }
                    picker.submit();
                }
            }
            Command::Eval { tab, id, script } => {
                diagnostic(Step::Evaluation, tab);
                let Some(t) = self.tabs.get(&tab) else {
                    (self.out)(Incoming::Event(Event::Evaluated {
                        tab,
                        id,
                        result: Err("the tab is gone".into()),
                    }));
                    return;
                };
                let out = self.out.clone();
                t.webview.evaluate_javascript(script, move |result| {
                    diagnostic(
                        if result.is_ok() {
                            Step::EvaluationReturned
                        } else {
                            Step::EvaluationFailed
                        },
                        tab,
                    );
                    let result = match result {
                        Ok(JSValue::String(s)) => Ok(s),
                        Ok(value) => Ok(js_json(&value).to_string()),
                        Err(e) => Err(format!("{e:?}")),
                    };
                    out(Incoming::Event(Event::Evaluated { tab, id, result }));
                });
            }
            Command::Inspect { tab, x, y, pick } => {
                let Some(t) = self.tabs.get(&tab) else {
                    return;
                };
                let out = self.out.clone();
                t.webview
                    .evaluate_javascript(crate::inspect_script(x, y, pick), move |result| {
                        let element = match result {
                            Ok(JSValue::String(json)) => serde_json::from_str(&json)
                                .map_err(
                                    |e| tracing::debug!(target: "browser", tab, "inspect: {e}"),
                                )
                                .ok(),
                            Ok(_) => None,
                            Err(e) => {
                                tracing::debug!(target: "browser", tab, "inspect: {e:?}");
                                None
                            }
                        };
                        out(Incoming::Event(Event::Inspected { tab, pick, element }));
                    });
            }
            Command::Stop { tab } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.stop_pending_load();
                    t.webview.evaluate_javascript("window.stop()", |_| {});
                    // Of a page that never came, nothing else says so.
                    (self.out)(Incoming::Event(Event::Load {
                        tab,
                        state: LoadState::Complete,
                    }));
                }
            }
            Command::Go { tab, delta } => {
                if let Some(t) = self.tabs.get(&tab) {
                    let (back, forward) = t.state.around.get();
                    let steps = delta.unsigned_abs() as usize;
                    match delta {
                        0 => t.webview.reload(),
                        ..0 if back > 0 => drop(t.webview.go_back(steps.min(back))),
                        1.. if forward > 0 => drop(t.webview.go_forward(steps.min(forward))),
                        _ => {}
                    }
                }
            }
            Command::Zoom { tab, factor } => {
                if let Some(t) = self.tabs.get(&tab)
                    && factor.is_finite()
                {
                    t.webview.set_page_zoom(factor);
                }
            }
            Command::LeaveFullscreen { tab } => {
                if let Some(t) = self.tabs.get(&tab) {
                    t.webview.exit_fullscreen();
                }
            }
            Command::DialogDone {
                tab,
                id,
                accept,
                text,
            } => match self.answered(tab, id) {
                Some(Ask::Dialog(_, SimpleDialog::Prompt(mut prompt))) if accept => {
                    prompt.set_current_value(&text);
                    prompt.confirm();
                }
                Some(Ask::Dialog(_, dialog)) if accept => dialog.confirm(),
                Some(Ask::Dialog(_, dialog)) => dialog.dismiss(),
                Some(Ask::Leave(leave)) if accept => leave.allow(),
                Some(Ask::Leave(leave)) => leave.deny(),
                _ => {}
            },
            // Given up: the request goes on without, and the page says what the server says.
            Command::SignInDone { tab, id, with } => {
                if let Some(Ask::SignIn(asked)) = self.answered(tab, id)
                    && let Some((name, password)) = with
                {
                    asked.authenticate(name, password);
                }
            }
            Command::PermissionDone { tab, id, allow } => match self.answered(tab, id) {
                Some(Ask::Permission(asked)) if allow => asked.allow(),
                Some(Ask::Permission(asked)) => asked.deny(),
                _ => {}
            },
            Command::CertificateDone { tab, proceed } => {
                let Some(t) = self.tabs.get(&tab) else {
                    return;
                };
                if !proceed {
                    if t.state.certificate.take().is_some() && t.webview.can_go_back() {
                        t.webview.go_back(1);
                    }
                    return;
                }
                let private = t.state.private;
                let asked = t.state.certificate.borrow().clone();
                let Some((host, certificate)) = asked.filter(|(_, bytes)| !bytes.is_empty()) else {
                    return;
                };
                if !certificate_overrides(private)
                    .is_some_and(|all| all.add_override(&host, &certificate.into()))
                {
                    return;
                }
                t.webview.reload();
                // From now on that host can be anybody, in the other tabs too.
                for other in self.tabs.values() {
                    let url = other.webview.url();
                    if other.state.private == private
                        && url.is_some_and(|url| url.host_str() == Some(&host))
                    {
                        (self.out)(Incoming::Event(Event::Security {
                            tab: other.state.id.get(),
                            secure: false,
                        }));
                    }
                }
            }
            Command::Download { tab, url } => {
                if let (Some(t), Some(url)) = (self.tabs.get(&tab), parse_url(&url)) {
                    // As a link of the page's that has just been clicked: with its referrer
                    // and its cookies.
                    script::want_download(t.webview.id(), url.to_string());
                    let url = serde_json::Value::from(url.as_str());
                    t.webview.evaluate_javascript(
                        format!(
                            "Object.assign(document.createElement('a'), {{ href: {url} }}).click()"
                        ),
                        |_| {},
                    );
                }
            }
            Command::DownloadTo { id, path, .. } => {
                if path.is_none() {
                    self.downloads.remove(&id);
                }
                downloads::answer(id, path);
            }
            Command::DownloadCancel { id, .. } => {
                self.downloads.remove(&id);
                downloads::cancel(id);
            }
            Command::Find {
                tab,
                text,
                forward,
                again,
                match_case,
            } => {
                if let Some(t) = self.tabs.get(&tab) {
                    let out = self.out.clone();
                    let script = crate::find_script(&text, forward, again, match_case);
                    t.webview.evaluate_javascript(script, move |answer| {
                        let (current, total) = match answer {
                            Ok(JSValue::String(answer)) => crate::found(&answer),
                            _ => (0, 0),
                        };
                        out(Incoming::Event(Event::Found {
                            tab,
                            current,
                            total,
                        }));
                    });
                }
            }
            // The one found stays selected.
            Command::FindEnd { .. } => {}
            Command::Volume { tab, percent } => {
                if let Some(t) = self.tabs.get(&tab) {
                    sound::set_volume(t.webview.id(), percent);
                }
            }
            Command::Mute { tab, on } => {
                if let Some(t) = self.tabs.get(&tab) {
                    sound::mute(t.webview.id(), on);
                }
            }
        }
    }

    fn tab_of(&self, webview: WebViewId) -> Option<TabId> {
        self.tabs
            .iter()
            .find(|(_, t)| t.webview.id() == webview)
            .map(|(tab, _)| *tab)
    }

    /// What a page asks about notifications goes to the app with its tab; from a page in none,
    /// there is nobody to ask.
    fn notify(&self, request: NotificationRequest) {
        let webview = match &request {
            NotificationRequest::Ask { webview, .. }
            | NotificationRequest::Withdraw { webview, .. }
            | NotificationRequest::Close { webview, .. } => *webview,
            NotificationRequest::Show(note) => note.webview,
        };
        // A closed tab's last words: the app finds what goes by its number.
        let tab = self.tab_of(webview);
        let event = match (request, tab) {
            (NotificationRequest::Ask { id, origin, .. }, Some(tab)) => Event::NotifyAsk { tab, id, origin },
            (NotificationRequest::Ask { id, .. }, None) => return script::notification_question_done(id),
            (NotificationRequest::Withdraw { id, .. }, tab) => {
                Event::NotifyAskGone { tab: tab.unwrap_or_default(), id }
            }
            (NotificationRequest::Close { id, .. }, tab) => {
                Event::NotifyClose { tab: tab.unwrap_or_default(), id }
            }
            (NotificationRequest::Show(note), Some(tab)) => Event::Notify {
                tab,
                note: SiteNote {
                    id: note.id,
                    origin: note.origin,
                    title: note.title,
                    body: note.body,
                    tag: note.tag,
                    renotify: note.renotify,
                    silent: note.silent,
                    sticky: note.require_interaction,
                    icon: note.icon,
                },
            },
            (NotificationRequest::Show(note), None) => {
                return script::notification_news(note.id, NotificationNews::Failed);
            }
        };
        (self.out)(Incoming::Event(event));
    }

    fn audible(&self, webview: WebViewId, on: bool) {
        if let Some(tab) = self.tab_of(webview) {
            (self.out)(Incoming::Event(Event::Audible { tab, on }));
        }
    }

    fn no_player(&self, webview: WebViewId) {
        let tab = self.tabs.values().find(|t| t.webview.id() == webview).map(|t| &t.state);
        if let Some(tab) = tab.filter(|tab| !tab.no_player.replace(true)) {
            (self.out)(Incoming::Event(Event::NoPlayer { tab: tab.id.get() }));
        }
    }

    fn download(&mut self, told: downloads::Told) {
        use downloads::Told;
        let event = match told {
            Told::Asked {
                webview,
                id,
                url,
                name,
                mime,
                size,
            } => {
                // Its tab has closed meanwhile: there is nobody to ask.
                let Some(tab) = webview.and_then(|webview| self.tab_of(webview)) else {
                    return downloads::cancel(id);
                };
                self.downloads.insert(id, tab);
                Event::Download {
                    tab,
                    id,
                    url,
                    name,
                    mime,
                    size,
                }
            }
            Told::Progress {
                id,
                received,
                total,
            } => {
                let Some(&tab) = self.downloads.get(&id) else {
                    return;
                };
                Event::DownloadProgress {
                    tab,
                    id,
                    received,
                    total,
                    state: DownloadState::Running,
                }
            }
            Told::Done { id, size } => {
                let Some(tab) = self.downloads.remove(&id) else {
                    return;
                };
                Event::DownloadProgress {
                    tab,
                    id,
                    received: size,
                    total: Some(size),
                    state: DownloadState::Done,
                }
            }
            Told::Failed {
                id,
                received,
                reason,
            } => {
                let Some(tab) = self.downloads.remove(&id) else {
                    return;
                };
                Event::DownloadProgress {
                    tab,
                    id,
                    received,
                    total: None,
                    state: DownloadState::Failed(reason),
                }
            }
        };
        (self.out)(Incoming::Event(event));
    }

    fn answered(&self, tab: TabId, id: AskId) -> Option<Ask> {
        self.tabs.get(&tab)?.state.asks.borrow_mut().remove(&id)
    }

    fn open(&mut self, tab: TabId, url: &str, width: u32, height: u32, scale: f32) {
        diagnostic(Step::TabOpening, tab);
        let size = dpi::PhysicalSize::new(width.max(1), height.max(1));
        let ctx = Rc::new(self.gl.offscreen_context(size));
        let state = Rc::new(TabState::new(
            self.out.clone(),
            self.gl.clone(),
            self.windows.clone(),
            self.contents.clone(),
            self.private.contains(&tab),
            self.screen.size(),
            (size.width as i32, size.height as i32),
        ));
        state.id.set(tab);
        let mut builder = WebViewBuilder::new(&self.servo, ctx.clone())
            .user_content_manager(self.contents.clone())
            .hidpi_scale_factor(Scale::new(scale.max(0.5)))
            .private(self.private.contains(&tab))
            .delegate(Rc::new(TabDelegate(state.clone())));
        if let Some(url) = parse_url(url) {
            builder = builder.url(url);
        }
        let webview = match self.sandboxed.get(&tab) {
            Some(&flags) => script::open_in_sandbox(flags, || {
                let webview = builder.build();
                (webview.id(), webview)
            }),
            None => builder.build(),
        };
        if self.automated.contains(&tab) {
            script::set_automated(webview.id(), true);
        }
        webview.show();
        self.tabs.insert(
            tab,
            Tab {
                webview,
                ctx,
                state,
                #[cfg(target_os = "linux")]
                moving: RefCell::default(),
            },
        );
        diagnostic(Step::TabOpened, tab);
    }

    /// The tab opens as the window that it was to have ([`Command::Window`]), or as one without an opener that
    /// goes to this address: what a form sends and where the person came from are in its own request.
    fn take_window(&mut self, tab: TabId, url: &str, width: u32, height: u32, scale: f32) -> bool {
        let private = self.private.contains(&tab);
        // (Its own first, then the one that waits longest.)
        let order = |(number, window): (&u64, &Tab)| {
            let waits = window.state.waits.borrow();
            let waits = waits.as_ref()?;
            let is_its = match waits.tab {
                Some(taken) => taken == tab,
                None => !waits.linked && window.state.private == private && waits.told.as_deref() == Some(url),
            };
            is_its.then_some((waits.tab.is_none(), *number))
        };
        let number = self.windows.borrow().iter().filter_map(order).min().map(|(_, number)| number);
        let Some(window) = number.and_then(|number| self.windows.borrow_mut().remove(&number)) else {
            return false;
        };
        let Some(mut waits) = window.state.waits.take() else {
            return false;
        };
        window.state.id.set(tab);
        // Nobody saw what it asked so far.
        window.state.asks.take();
        let webview = window.webview.clone();
        if self.automated.contains(&tab) {
            script::set_automated(webview.id(), true);
        }
        webview.show();
        self.tabs.insert(tab, window);
        self.handle(Command::Resize { tab, width, height, scale });
        let delegate = TabDelegate(self.tabs[&tab].state.clone());
        use servo::WebViewDelegate;
        if let Some(url) = webview.url() {
            delegate.notify_url_changed(webview.clone(), url);
        }
        if let Some(title) = webview.page_title() {
            delegate.notify_page_title_changed(webview.clone(), Some(title));
        }
        // (A page that is still to come says it all by itself.)
        if webview.load_status() == LoadStatus::Complete {
            delegate.notify_load_status_changed(webview, LoadStatus::Complete);
        }
        if waits.closed {
            delegate.send(Event::Closed { tab });
        }
        waits.goes.drain(..).for_each(servo::NavigationRequest::allow);
        true
    }

    /// The windows that no tab said it takes go away. When the next one will.
    fn drop_windows(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        self.windows.borrow_mut().retain(|_, window| {
            let waits = window.state.waits.borrow();
            let Some(until) = waits.as_ref().filter(|waits| waits.tab.is_none()).map(|waits| waits.until) else {
                return true;
            };
            if until > now {
                next = Some(next.map_or(until, |next: Instant| next.min(until)));
            }
            until > now
        });
        next
    }

    /// When the page is to hear that the mouse is still held. What the person did while this thread
    /// painted waits in its queue: the news goes there too, and a button let go comes before it.
    fn held(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        for (id, tab) in &self.tabs {
            let Some(Held::Until(at)) = tab.state.held.get() else {
                continue;
            };
            if at <= now {
                tab.state.held.set(Some(Held::Queued));
                let _ = self.proxy.send_event(Wake::Held(*id));
            } else {
                next = Some(next.map_or(at, |next: Instant| next.min(at)));
            }
        }
        next
    }

    fn still_held(&self, tab: TabId) {
        if let Some(tab) = self.tabs.get(&tab) &&
            let Some(Held::Queued) = tab.state.held.get()
        {
            let id = tab.webview.notify_input_event(InputEvent::MouseHeld);
            tab.state.held.set(Some(Held::Told(id, Instant::now())));
        }
    }

    /// The tabs hidden for a while give back their graphics memory, 100 to 300 MB each: not at
    /// once, for who goes back and forth between two. When the next one will.
    fn free_hidden(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        for tab in self.tabs.values() {
            let Some(at) = tab.state.hidden_since.get().map(|since| since + FREED_AFTER) else {
                continue;
            };
            if at <= now {
                tab.state.hidden_since.set(None);
                tab.webview.free_hidden_memory();
            } else {
                next = Some(next.map_or(at, |next: Instant| next.min(at)));
            }
        }
        next
    }

    /// When a page that moved will have been still for long enough.
    #[cfg(target_os = "linux")]
    fn still_at(&self) -> Option<Instant> {
        self.tabs.values().filter(|tab| !tab.state.rests()).filter_map(|tab| tab.moving.borrow().still_at()).min()
    }

    /// Let Servo work, then send every tab's new frame the app is ready for.
    fn pump(&mut self) {
        self.asked.store(false, Ordering::Release);
        #[cfg(feature = "webdriver")]
        self.answer_webdriver();
        self.servo.spin_event_loop();
        for tab in self.tabs.values() {
            let state = &tab.state;
            if state.rests() {
                continue;
            }
            #[cfg(target_os = "linux")]
            if let Some(moved) = tab.moving.borrow_mut().stilled() {
                tab.ctx.painted(&[moved]);
                state.dirty.set(true);
            }
            if !state.dirty.get() {
                continue;
            }
            if state.first_readback.replace(false) {
                diagnostic(Step::FirstFrameReadback, state.id.get());
            }
            tab.webview.paint();
            let size = tab.ctx.size();
            let mut changed = blocks(&tab.ctx.take_changed(), size.width, size.height);
            let moving = self.draw_moving(tab, &mut changed);
            let tiles = match moving {
                Some(_) => Vec::new(),
                None => {
                    let Some(tiles) = read_page(&tab.ctx, &changed, &mut self.pixels) else {
                        continue;
                    };
                    tiles
                }
            };
            state.dirty.set(false);
            // Painted again, and nothing looks different.
            if tiles.is_empty() && moving.is_none() {
                continue;
            }
            state.in_flight.set(true);
            (self.out)(Incoming::Frame(Frame {
                tab: state.id.get(),
                width: size.width,
                height: size.height,
                tiles,
                moving,
            }));
        }
    }
}

impl Engine {
    /// The page into one of the window's pictures, when it is one that moves ([`moving`]).
    ///
    /// [`moving`]: crate::moving
    #[cfg(target_os = "linux")]
    fn draw_moving(&self, tab: &Tab, changed: &mut Vec<DeviceIntRect>) -> Option<crate::Moving> {
        use crate::moving::Way;
        if changed.is_empty() {
            return None;
        }
        let size = tab.ctx.size();
        let mut moving = tab.moving.borrow_mut();
        match moving.way(changed, (size.width, size.height)) {
            Way::Tiles => {}
            Way::Ask => {
                (self.out)(Incoming::Event(Event::Moves { tab: tab.state.id.get(), width: size.width, height: size.height }));
            }
            Way::Pictures => {
                tab.ctx.prepare_for_rendering();
                let drawn = moving.draw(changed);
                if drawn.is_some() {
                    return drawn;
                }
            }
        }
        // What had moved is not in the tiles yet.
        if let Some(moved) = moving.stop() {
            changed.push(moved);
            *changed = blocks(changed, size.width, size.height);
        }
        None
    }

    #[cfg(not(target_os = "linux"))]
    fn draw_moving(&self, _: &Tab, _: &mut Vec<DeviceIntRect>) -> Option<crate::Moving> {
        None
    }
}

/// What changed of the page, in tiles. `buffer`: where the graphics card
/// puts the pixels, and its size; the tiles are cut straight out of it. Servo's own reading
/// gives RGBA, always the whole page, and went over it three times more: a playing video was
/// a third of a core in here alone.
fn read_page(ctx: &OffscreenRenderingContext, changed: &[DeviceIntRect], buffer: &mut (u32, usize)) -> Option<Vec<Tile>> {
    const BGRA: u32 = 0x80E1;
    const RGBA: u32 = 0x1908;
    const UNSIGNED_BYTE: u32 = 0x1401;
    const PIXEL_PACK_BUFFER: u32 = 0x88EB;
    const STREAM_READ: u32 = 0x88E1;
    const MAP_READ_BIT: u32 = 1;
    let size = ctx.size();
    let gl = ctx.gleam_gl_api();
    ctx.prepare_for_rendering();
    if buffer.0 == 0 {
        buffer.0 = gl.gen_buffers(1)[0];
    }
    gl.bind_buffer(PIXEL_PACK_BUFFER, buffer.0);
    let _ = gl.get_error();
    let mut tiles = Some(Vec::new());
    for block in changed {
        let (width, height) = (block.width() as usize, block.height() as usize);
        let bytes = width * height * 4;
        if buffer.1 < bytes {
            gl.buffer_data_untyped(
                PIXEL_PACK_BUFFER,
                bytes as isize,
                std::ptr::null(),
                STREAM_READ,
            );
            buffer.1 = bytes;
        }
        // GL counts the rows from the bottom.
        let bottom = size.height as i32 - block.max.y;
        let read = |format| {
            // SAFETY: a buffer with room for these pixels is bound.
            unsafe {
                gl.read_pixels_into_pbo(
                    block.min.x,
                    bottom,
                    width as i32,
                    height as i32,
                    format,
                    UNSIGNED_BYTE,
                );
            }
            gl.get_error() == 0
        };
        // A GL ES may not read BGRA.
        let swap = !read(BGRA) && read(RGBA);
        let mapped = gl.map_buffer_range(PIXEL_PACK_BUFFER, 0, bytes as isize, MAP_READ_BIT);
        if mapped.is_null() || gl.get_error() != 0 {
            let whole = Size2D::new(size.width as i32, size.height as i32);
            ctx.painted(&[DeviceIntRect::from_size(whole)]);
            tiles = None;
            break;
        }
        // SAFETY: GL mapped this many bytes, and nobody writes there until they are unmapped.
        let pixels = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), bytes) };
        for y in (0..height).step_by(TILE as usize) {
            for x in (0..width).step_by(TILE as usize) {
                let (w, h) = (
                    (width - x).min(TILE as usize),
                    (height - y).min(TILE as usize),
                );
                let mut bgra = Vec::with_capacity(w * h * 4);
                for row in y..y + h {
                    let at = ((height - 1 - row) * width + x) * 4;
                    bgra.extend_from_slice(&pixels[at..at + w * 4]);
                }
                if swap {
                    for px in bgra.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                }
                tiles.get_or_insert_default().push(Tile {
                    x: block.min.x as u32 + x as u32,
                    y: block.min.y as u32 + y as u32,
                    width: w as u32,
                    height: h as u32,
                    bgra,
                });
            }
        }
        gl.unmap_buffer(PIXEL_PACK_BUFFER);
    }
    gl.bind_buffer(PIXEL_PACK_BUFFER, 0);
    tiles
}

/// The tiles that `changed` touches, together where they make a rectangle.
fn blocks(changed: &[DeviceIntRect], width: u32, height: u32) -> Vec<DeviceIntRect> {
    let tile = TILE as i32;
    let page = DeviceIntRect::from_size(Size2D::new(width as i32, height as i32));
    let mut touched = BTreeSet::new();
    for rect in changed.iter().filter_map(|rect| rect.intersection(&page)) {
        for row in rect.min.y / tile..=(rect.max.y - 1) / tile {
            touched
                .extend((rect.min.x / tile..=(rect.max.x - 1) / tile).map(|column| (row, column)));
        }
    }
    // In tiles, until the end: the runs of each row, joined to the same run of the row above.
    let mut blocks: Vec<DeviceIntRect> = Vec::new();
    for (row, column) in touched {
        match blocks.last_mut() {
            Some(run) if run.max.y == row + 1 && run.max.x == column => run.max.x += 1,
            _ => blocks.push(DeviceIntRect::new(
                Point2D::new(column, row),
                Point2D::new(column + 1, row + 1),
            )),
        }
    }
    let mut joined: Vec<DeviceIntRect> = Vec::new();
    for run in blocks {
        match joined
            .iter_mut()
            .find(|b| b.max.y == run.min.y && (b.min.x, b.max.x) == (run.min.x, run.max.x))
        {
            Some(above) => above.max.y = run.max.y,
            None => joined.push(run),
        }
    }
    joined
        .iter()
        .filter_map(|block| (*block * tile).intersection(&page))
        .collect()
}

/// Servo's name for itself whole, then ours: "Mozilla/5.0 (X11; Linux x86_64; rv:153.0) Servo/0.9.0 Firefox/153.0
/// Varco/0.6.2". The word Firefox is Servo's: some sites give an old page to a name they don't know.
fn user_agent(servo: &str) -> String {
    format!("{servo} Varco/{}", env!("CARGO_PKG_VERSION"))
}

/// Stylo's own switches, in every process that has pages: what they turn on is painted, or laid
/// out, by the vendored crates.
pub(crate) fn style_prefs() {
    // CSS masks (`mask-image` & co.): Stylo parses them only behind this
    // pref, which Servo's preferences don't expose; the vendored layout
    // paints them (vendor/servo-layout/display_list/mask.rs).
    stylo_static_prefs::set_pref!("layout.css.masking.enabled", true);
    // `background-clip: text` (gradient headings): painted by the
    // vendored layout (`build_text_fill` in display_list/mod.rs).
    stylo_static_prefs::set_pref!("layout.css.background-clip.text.enabled", true);
    // `-webkit-line-clamp`: lines are counted by the vendored layout
    // (`line_ellipsis` in flow/inline/mod.rs).
    stylo_static_prefs::set_pref!("layout.css.line-clamp.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.display-webkit-box.enabled", true);
    // `text-wrap: balance`: titles in lines of about one length
    // (`balanced_inline_size` in flow/inline/mod.rs).
    stylo_static_prefs::set_pref!("layout.css.text-wrap-style.balance.enabled", true);
    // `:has()`: kept up to date as the page changes by the
    // vendored layout (relative_selectors.rs).
    stylo_static_prefs::set_pref!("layout.css.has-selector.enabled", true);
    // `subgrid`: laid out by the vendored layout (taffy/subgrid.rs).
    stylo_static_prefs::set_pref!("layout.css.grid-template-subgrid-value.enabled", true);
    // `word-break: break-word` and the text for readers after a `/` in
    // `content`: without them the whole declaration was dropped.
    stylo_static_prefs::set_pref!("layout.css.word-break.break-word.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.content.alt-text.enabled", true);
    // Checkboxes that a page draws by itself (stylo style_resolver.rs).
    stylo_static_prefs::set_pref!("layout.css.appearance.enabled", true);
    // The colors of gradients and the like, when a page's CSS gives them to its
    // inline SVGs (servo-script svgsvgelement.rs).
    stylo_static_prefs::set_pref!("layout.css.svg-properties.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.transform-box.enabled", true);
    // The numbers of lists, and a page's own (servo-layout counters.rs).
    stylo_static_prefs::set_pref!("layout.css.counters.enabled", true);
    // `@scope` (servo-script dom/css/cssscoperule.rs).
    stylo_static_prefs::set_pref!("layout.css.at-scope.enabled", true);
    // What needs nothing but the style engine.
    stylo_static_prefs::set_pref!("layout.css.nth-child-of.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.style-queries.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.tree-counting-functions.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.zoom.enabled", true);
    // `text-box-trim` (servo-layout flow/mod.rs).
    stylo_static_prefs::set_pref!("layout.css.text-box.enabled", true);
    // The bars of what scrolls (servo-paint scrollbars.rs).
    stylo_static_prefs::set_pref!("layout.css.scrollbar-styling.enabled", true);
    // How a scroll goes (servo-script dom/window/scrolling.rs), and where it stops
    // (servo-paint-api display_list.rs).
    stylo_static_prefs::set_pref!("layout.css.scroll-behavior.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.overscroll-behavior.enabled", true);
    // `contain`: a box cut off from what is around it, by itself or as a
    // query container (servo-layout style_ext.rs).
    stylo_static_prefs::set_pref!("layout.css.contain.enabled", true);
}

/// servoshell's `--enable-experimental-web-platform-features`, less the
/// ones a browser inside an app has no use for (protocol handlers,
/// WebGPU). Without IntersectionObserver most React / Vite / Next sites
/// throw on load.
/// `named` is what the app calls the browser, when it does.
fn preferences(named: Option<String>) -> servo::Preferences {
    let mut p = servo::Preferences::default();
    p.user_agent = named.unwrap_or_else(|| user_agent(&p.user_agent));
    p.dom_intersection_observer_enabled = true;
    // Sites made of web components throw without it.
    p.dom_adoptedstylesheet_enabled = true;
    p.dom_fontface_enabled = true;
    p.dom_indexeddb_enabled = true;
    p.dom_async_clipboard_enabled = true;
    p.dom_exec_command_enabled = true;
    p.dom_entries_api_enabled = true;
    p.dom_offscreen_canvas_enabled = true;
    // The painter shares a device between canvases and falls back to software.
    if std::env::var("VARCO_CANVAS").as_deref() != Ok("cpu") {
        p.dom_canvas_backend = "auto".into();
    }
    // Amortize IPC for shapes. Reads and presentation still flush immediately.
    p.dom_canvas_msg_buffer_size = 64;
    p.dom_permissions_enabled = true;
    p.dom_sanitizer_enabled = true;
    p.dom_storage_manager_api_enabled = true;
    p.dom_webgl2_enabled = true;
    // Windows: no WebGL. With an NVIDIA driver and its overlay on, a page
    // that opens a WebGL context closes the whole process, with an access
    // violation inside a DLL on a thread that is neither the app's nor the
    // engine's: Servo's WebGL thread drives WGL contexts of its own. Pages
    // see no WebGL, as on a machine without it; the page itself still
    // renders on GL.
    p.webgl_testing_context_creation_error = cfg!(windows);
    // The pages behind Back and Forward kept alive, scripts and all: Servo's
    // 20 per tab left 2.6 GB after some twenty heavy pages in one tab. Further back, Back loads the page again.
    p.session_history_max_length = 3;
    p.layout_css_columns_enabled = true;
    p.dom_composition_event_enabled = true;
    // Modern layouts lean on these; Servo ships them off.
    p.layout_css_container_queries_enabled = true;
    p.layout_css_backdrop_filter_enabled = true;
    p.layout_css_font_variations_enabled = true;
    // Without it the box of an image not loaded yet has no height.
    p.layout_css_aspect_ratio_enabled = true;
    // The keys that drawn icons take, asked for ten at a time: a page has
    // many more, and each round was one more frame without them.
    p.image_key_batch_size = 100;
    // The gradient headings that use `-webkit-text-fill-color` came out in
    // their fallback color.
    p.layout_css_webkit_text_fill_color_enabled = true;
    // Vertical text: servo-layout and servo-fonts in vendor/ have what
    // Servo lacks of it.
    p.layout_css_writing_mode_enabled = true;
    // Asked and shown by the app.
    p.dom_notification_enabled = true;
    // Kept on the disk with the site's other data. Push stays off.
    p.dom_serviceworker_enabled = true;
    // The visual viewport and cookieStore work. Geolocation stays off: nothing in
    // the app answers it.
    p.dom_visual_viewport_enabled = true;
    // Script files are read by the engine's other threads, as in other browsers:
    // a big site's were 40% of the page's thread for its first half minute.
    p.dom_script_asynch = true;
    p.dom_cookiestore_enabled = true;
    // `element.animate()`: pages call it without asking whether it is there,
    // and the script stopped at that point.
    p.dom_web_animations_enabled = true;
    p
}

fn parse_url(url: &str) -> Option<url::Url> {
    url::Url::parse(url).ok()
}

/// A script's value as JSON (elements, frames and windows as their ids).
fn js_json(value: &JSValue) -> serde_json::Value {
    use serde_json::Value;
    match value {
        JSValue::Undefined | JSValue::Null => Value::Null,
        JSValue::Boolean(b) => Value::Bool(*b),
        JSValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        JSValue::String(s)
        | JSValue::Element(s)
        | JSValue::ShadowRoot(s)
        | JSValue::Frame(s)
        | JSValue::Window(s) => Value::String(s.clone()),
        JSValue::Array(items) => Value::Array(items.iter().map(js_json).collect()),
        JSValue::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), js_json(v))).collect())
        }
    }
}

fn servo_button(button: MouseButton) -> servo::MouseButton {
    match button {
        MouseButton::Left => servo::MouseButton::Primary,
        MouseButton::Middle => servo::MouseButton::Auxiliary,
        MouseButton::Right => servo::MouseButton::Secondary,
        MouseButton::Back => servo::MouseButton::Back,
        MouseButton::Forward => servo::MouseButton::Forward,
    }
}

struct TabDelegate(Rc<TabState>);

/// What is selected, in a field too, but not a password.
const SELECTION: &str = "(() => { const a = document.activeElement; \
    return a && typeof a.selectionStart == 'number' && a.type != 'password' \
        ? a.value.slice(a.selectionStart, a.selectionEnd) : a && a.type == 'password' ? '' : String(getSelection()) })()";

/// Who asks, for a dialog to say.
fn origin(webview: &WebView) -> String {
    webview
        .url()
        .map_or_else(String::new, |url| match url.host_str() {
            Some(_) => format!("{}://{}", url.scheme(), host_and_port(&url)),
            None => format!("{}:", url.scheme()),
        })
}

fn host_and_port(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port()
        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
}

fn to_rgba(data: &[u8], format: PixelFormat) -> Vec<u8> {
    match format {
        PixelFormat::K8 => data.iter().flat_map(|&k| [k, k, k, 255]).collect(),
        PixelFormat::KA8 => data
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        PixelFormat::RGB8 => data
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        PixelFormat::RGBA8 => data.to_vec(),
        PixelFormat::BGRA8 => data
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect(),
    }
}

impl TabDelegate {
    /// Keeps what the page asks until the app answers with this number.
    fn ask(&self, ask: Ask) -> AskId {
        let id = next_ask();
        self.0.asks.borrow_mut().insert(id, ask);
        id
    }

    fn send(&self, event: Event) {
        // (Of a window that no tab has, the tab hears when it takes it.)
        if self.0.waits.borrow().is_none() {
            (self.0.out)(Incoming::Event(event));
        }
    }

    /// The app hears of a window that goes to `url`, once.
    fn tell_window(&self, webview: &WebView, url: &str) {
        let mut waits = self.0.waits.borrow_mut();
        let Some(waits) = waits.as_mut().filter(|waits| waits.told.is_none()) else {
            return;
        };
        waits.told = Some(url.to_owned());
        diagnostic(Step::PopupNavigated, waits.opener.id.get());
        TabDelegate(waits.opener.clone()).send(Event::OpenTab {
            tab: waits.opener.id.get(),
            url: url.to_owned(),
            sandbox: script::popup_sandbox(webview.id()),
            background: waits.background,
            window: if waits.linked { waits.number } else { 0 },
        });
    }

    /// Whether what the tab shows at `url` came over a connection with a good certificate.
    /// The address can come before the page, or the word that there is none: until then it did not.
    fn is_secure(&self, webview: WebViewId, url: &url::Url) -> bool {
        let let_pass = url.host_str().is_some_and(|host| {
            certificate_overrides(self.0.private).is_some_and(|all| all.has_override(host))
        });
        url.scheme() == "https"
            && !let_pass
            && script::has_arrived(webview, &url.origin().ascii_serialization())
    }
}

impl servo::WebViewDelegate for TabDelegate {
    fn notify_closed(&self, _webview: WebView) {
        #[cfg(feature = "webdriver")]
        webdriver::closed(_webview.id());
        if let Some(waits) = &mut *self.0.waits.borrow_mut() {
            waits.closed = true;
            return;
        }
        self.send(Event::Closed { tab: self.0.id.get() });
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        if self.0.first_paint.replace(false) {
            diagnostic(Step::FirstPaint, self.0.id.get());
        }
        // Painted when the app is ready for it (`pump`): a page that moves
        // faster than the app draws costs nothing more.
        let _ = webview;
        self.0.dirty.set(true);
    }

    /// The page heard that the mouse is still held: again in a while, if something of it repeats.
    fn notify_input_event_handled(&self, _webview: WebView, event: InputEventId, result: InputEventResult) {
        #[cfg(feature = "webdriver")]
        webdriver::event_handled(event);
        if let Some(Held::Told(id, at)) = self.0.held.get() &&
            id == event
        {
            let repeats = result.contains(InputEventResult::Consumed);
            self.0.held.set(repeats.then(|| Held::Until(at + HELD_EVERY)));
        }
    }

    fn request_navigation(&self, webview: WebView, request: servo::NavigationRequest) {
        if self.0.waits.borrow().is_none() {
            return request.allow();
        }
        self.tell_window(&webview, request.url.as_str());
        if let Some(waits) = &mut *self.0.waits.borrow_mut() {
            waits.goes.push(request);
        }
    }

    fn notify_url_changed(&self, webview: WebView, url: url::Url) {
        diagnostic(Step::UrlChanged, self.0.id.get());
        let secure = self.is_secure(webview.id(), &url);
        self.send(Event::Url {
            tab: self.0.id.get(),
            url: url.to_string(),
        });
        self.send(Event::Security {
            tab: self.0.id.get(),
            secure,
        });
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        self.send(Event::Title {
            tab: self.0.id.get(),
            title,
        });
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        if self.0.waits.borrow().is_some() {
            // `window.open()` with no address: it is ready at once.
            if status == LoadStatus::Complete {
                self.tell_window(&webview, "about:blank");
            }
            return;
        }
        if status == LoadStatus::Started {
            self.0.certificate.take();
            self.0.no_player.set(false);
        } else if let Some(file) = script::take_unshown(webview.id()) {
            // A file the engine can't show (servoparser's "local patch"): the app opens it, and
            // the page before it comes back.
            let back = webview.can_go_back();
            if back {
                webview.go_back(1);
            }
            self.send(Event::File {
                tab: self.0.id.get(),
                url: file.url,
                mime: file.mime,
                back,
            });
            if back {
                // Nothing more is told of the file's own load.
                self.send(Event::Load {
                    tab: self.0.id.get(),
                    state: LoadState::Complete,
                });
                return;
            }
        } else if let Some(failure) = script::take_failure(webview.id()) {
            let (tab, url, reason) = (self.0.id.get(), failure.url, failure.reason);
            self.send(Event::Security { tab, secure: false });
            self.send(if let Some(certificate) = failure.certificate {
                let host = parse_url(&url)
                    .and_then(|url| Some(url.host_str()?.to_owned()))
                    .unwrap_or_default();
                let fatal = certificate.is_empty();
                *self.0.certificate.borrow_mut() = Some((host.clone(), certificate));
                Event::Certificate {
                    tab,
                    url,
                    host,
                    reason,
                    fatal,
                }
            } else if self.0.crashed.take() {
                Event::Crashed { tab, reason }
            } else {
                Event::Failed { tab, url, reason }
            });
        } else {
            if let Some(url) = webview.url() {
                self.send(Event::Security {
                    tab: self.0.id.get(),
                    secure: self.is_secure(webview.id(), &url),
                });
            }
        }
        let (state, step) = match status {
            LoadStatus::Started => {
                self.0.first_paint.set(true);
                self.0.first_readback.set(true);
                (LoadState::Started, Step::LoadStarted)
            }
            LoadStatus::HeadParsed => (LoadState::HeadParsed, Step::HeadParsed),
            // Stopped (by the user, or a failed load) ends the spinner too.
            LoadStatus::Complete => (LoadState::Complete, Step::LoadComplete),
            LoadStatus::Stopped => (LoadState::Complete, Step::LoadStopped),
        };
        diagnostic(step, self.0.id.get());
        self.send(Event::Load {
            tab: self.0.id.get(),
            state,
        });
    }

    fn notify_history_changed(&self, _webview: WebView, entries: Vec<url::Url>, current: usize) {
        self.0
            .around
            .set((current, entries.len().saturating_sub(current + 1)));
        self.send(Event::History {
            tab: self.0.id.get(),
            back: current > 0,
            forward: current + 1 < entries.len(),
        });
    }

    fn notify_cursor_changed(&self, _webview: WebView, cursor: Cursor) {
        self.send(Event::Cursor {
            tab: self.0.id.get(),
            cursor: css_cursor(cursor).to_owned(),
        });
    }

    /// `screen.width`, `availWidth`, `outerWidth` and the like: without it
    /// Servo answers 0 for all of them, which breaks pages that size things
    /// by the screen. The window is the app's; a page shown in the
    /// size of a phone is a window of its own at the screen's corner.
    fn screen_geometry(&self, _webview: WebView) -> Option<servo::ScreenGeometry> {
        let (w, h) = self.0.size.get();
        let (x, y, w, h) = self.0.window.get().unwrap_or((0, 0, w, h));
        let (sw, sh) = self.0.screen.get().unwrap_or((w, h));
        let screen = servo::DeviceIntSize::new(sw.max(w), sh.max(h));
        Some(servo::ScreenGeometry {
            size: screen,
            available_size: screen,
            window_rect: servo::DeviceIntRect::from_origin_and_size(
                euclid::Point2D::new(x, y),
                servo::DeviceIntSize::new(w, h),
            ),
        })
    }

    fn notify_favicon_changed(&self, webview: WebView) {
        let (mut width, mut height, mut rgba) = (0, 0, Vec::new());
        if let Some(icon) = webview.favicon() {
            (width, height) = (icon.width, icon.height);
            rgba = to_rgba(icon.data(), icon.format);
            rgba.truncate(width as usize * height as usize * 4);
            // Servo's colours come multiplied by their alpha.
            for pixel in rgba.chunks_exact_mut(4) {
                let alpha = u32::from(pixel[3]);
                if alpha != 0 {
                    for color in &mut pixel[..3] {
                        *color = ((u32::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
        }
        self.send(Event::Icon {
            tab: self.0.id.get(),
            width,
            height,
            rgba,
        });
    }

    fn notify_status_text_changed(&self, _webview: WebView, status: Option<String>) {
        self.send(Event::Hover {
            tab: self.0.id.get(),
            url: status,
        });
    }

    fn notify_fullscreen_state_changed(&self, _webview: WebView, on: bool) {
        self.send(Event::Fullscreen { tab: self.0.id.get(), on });
    }

    /// The page has something not saved (`beforeunload`): whether to leave it.
    fn request_unload(&self, webview: WebView, asked: AllowOrDenyRequest) {
        let id = self.ask(Ask::Leave(asked));
        self.send(Event::Dialog {
            tab: self.0.id.get(),
            id,
            kind: DialogKind::Leave,
            message: String::new(),
            origin: origin(&webview),
        });
    }

    fn request_permission(&self, webview: WebView, asked: PermissionRequest) {
        let kind = match asked.feature() {
            PermissionFeature::Camera => PermissionKind::Camera,
            PermissionFeature::Microphone => PermissionKind::Microphone,
            PermissionFeature::Geolocation => PermissionKind::Location,
            PermissionFeature::Notifications => PermissionKind::Notifications,
            // Not there to give: dropped, it is refused.
            _ => return,
        };
        let id = self.ask(Ask::Permission(asked));
        self.send(Event::Permission {
            tab: self.0.id.get(),
            id,
            origin: origin(&webview),
            kind,
        });
    }

    fn request_authentication(&self, _webview: WebView, asked: AuthenticationRequest) {
        let (host, proxy) = (host_and_port(asked.url()), asked.for_proxy());
        let id = self.ask(Ask::SignIn(asked));
        self.send(Event::SignIn {
            tab: self.0.id.get(),
            id,
            host,
            realm: String::new(),
            proxy,
        });
    }

    fn notify_crashed(&self, _webview: WebView, reason: String, _backtrace: Option<String>) {
        diagnostic(Step::PageCrashed, self.0.id.get());
        tracing::warn!(target: "browser", tab = self.0.id.get(), "page crashed: {reason}");
        self.0.crashed.set(true);
        self.send(Event::Crashed {
            tab: self.0.id.get(),
            reason: "This page stopped working.".into(),
        });
    }

    /// `target=_blank` / `window.open`: load it in a hidden webview just
    /// long enough to learn where it goes, then hand that URL to the app as
    /// a new tab.
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        diagnostic(Step::PopupRequested, self.0.id.get());
        let opener = &self.0;
        let size = opener.size.get();
        let state = Rc::new(TabState::new(
            opener.out.clone(),
            opener.gl.clone(),
            opener.windows.clone(),
            opener.contents.clone(),
            opener.private,
            opener.screen.get(),
            size,
        ));
        state.window.set(opener.window.get());
        let number = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        state.waits.replace(Some(Waits {
            number,
            opener: opener.clone(),
            background: opener.behind.get(),
            linked: !request.noopener,
            told: None,
            until: Instant::now() + WINDOW_WAITS,
            tab: None,
            goes: Vec::new(),
            closed: false,
        }));
        let ctx = Rc::new(opener.gl.offscreen_context(dpi::PhysicalSize::new(size.0 as u32, size.1 as u32)));
        let webview = request
            .builder(ctx.clone())
            .user_content_manager(opener.contents.clone())
            .hidpi_scale_factor(parent.hidpi_scale_factor())
            .private(opener.private)
            .delegate(Rc::new(TabDelegate(state.clone())))
            .build();
        opener.windows.borrow_mut().insert(
            number,
            Tab {
                webview,
                ctx,
                state,
                #[cfg(target_os = "linux")]
                moving: RefCell::default(),
            },
        );
    }

    fn show_embedder_control(&self, webview: WebView, control: EmbedderControl) {
        let control_id = control.id();
        if let EmbedderControl::SimpleDialog(dialog) = control {
            let kind = match &dialog {
                SimpleDialog::Alert(_) => DialogKind::Alert,
                SimpleDialog::Confirm(_) => DialogKind::Confirm,
                SimpleDialog::Prompt(prompt) => {
                    DialogKind::Prompt(prompt.current_value().to_owned())
                }
            };
            let message = dialog.message().to_owned();
            let id = self.ask(Ask::Dialog(control_id, dialog));
            #[cfg(feature = "webdriver")]
            webdriver::dialog_opened(webview.id());
            self.send(Event::Dialog {
                tab: self.0.id.get(),
                id,
                kind,
                message,
                origin: origin(&webview),
            });
            return;
        }
        // The app's own menu, whose entries are commands of its: Servo's is let go.
        if let EmbedderControl::ContextMenu(menu) = control {
            let at = menu.position();
            let about = menu.element_info();
            let (tab, x, y) = (self.0.id.get(), at.min.x, at.min.y);
            let link = about.link_url.as_ref().map(ToString::to_string);
            let image = about.image_url.as_ref().map(ToString::to_string);
            let editable = about
                .flags
                .contains(ContextMenuElementInformationFlags::EditableText);
            let out = self.0.out.clone();
            webview.evaluate_javascript(SELECTION, move |text| {
                let selection = match text {
                    Ok(JSValue::String(text)) => text,
                    _ => String::new(),
                };
                out(Incoming::Event(Event::Menu {
                    tab,
                    x,
                    y,
                    link,
                    image,
                    selection,
                    editable,
                }));
            });
            return;
        }
        // The vendored script asks for a calendar as for a keyboard of dates, whose text is
        // the value, the least and the most it can be, and how a morning and an afternoon are
        // written, a line each (its date_picker.rs).
        if let EmbedderControl::InputMethod(asked) = &control
            && let [value, min, max, morning, afternoon] =
                asked.text().split('\n').collect::<Vec<_>>()[..]
            && matches!(
                asked.input_method_type(),
                InputMethodType::Date | InputMethodType::Time | InputMethodType::DatetimeLocal
            )
        {
            let at = asked.position();
            self.send(Event::Date {
                tab: self.0.id.get(),
                time: matches!(asked.input_method_type(), InputMethodType::Time),
                value: value.into(),
                min: min.into(),
                max: max.into(),
                half_days: (!morning.is_empty()).then(|| [morning.into(), afternoon.into()]),
                x: at.min.x,
                y: at.min.y,
                height: at.height(),
            });
            return;
        }
        if let EmbedderControl::FilePicker(files) = control {
            self.send(Event::Files {
                tab: self.0.id.get(),
                multiple: files.allow_select_multiple(),
                directory: files.select_directory(),
            });
            *self.0.files.borrow_mut() = Some(files);
            return;
        }
        if let EmbedderControl::ColorPicker(picker) = control {
            let at = picker.position();
            let value = picker
                .current_color()
                .map_or([0; 3], |c| [c.red, c.green, c.blue]);
            *self.0.color.borrow_mut() = Some(picker);
            self.send(Event::Color {
                tab: self.0.id.get(),
                value,
                x: at.min.x,
                y: at.min.y,
                height: at.height(),
            });
            return;
        }
        // Other controls are dismissed when dropped here.
        if let EmbedderControl::InputMethod(field) = &control {
            let at = field.position();
            self.0.field.set(Some(field.id()));
            self.0.composing.take();
            self.send(Event::Editing {
                tab: self.0.id.get(),
                field: Some((at.min.x, at.min.y, at.width(), at.height())),
            });
        }
        if let EmbedderControl::SelectElement(select) = control {
            let mut options = Vec::new();
            for item in select.options() {
                match item {
                    SelectElementOptionOrOptgroup::Option(o) => options.push(SelectOption {
                        id: o.id,
                        label: o.label.clone(),
                        disabled: o.is_disabled,
                        group: None,
                    }),
                    SelectElementOptionOrOptgroup::Optgroup {
                        label,
                        options: group,
                    } => options.extend(group.iter().map(|o| SelectOption {
                        id: o.id,
                        label: o.label.clone(),
                        disabled: o.is_disabled,
                        group: Some(label.clone()),
                    })),
                }
            }
            let at = select.position();
            let selected = select.selected_options().first().copied();
            self.send(Event::Select {
                tab: self.0.id.get(),
                options,
                selected,
                x: at.min.x,
                y: at.min.y,
                width: at.width(),
                height: at.height(),
            });
            *self.0.select.borrow_mut() = Some(select);
        }
    }

    fn hide_embedder_control(&self, _webview: WebView, id: EmbedderControlId) {
        self.0
            .asks
            .borrow_mut()
            .retain(|_, ask| !matches!(ask, Ask::Dialog(control, _) if *control == id));
        if self.0.field.get() == Some(id) {
            self.0.field.set(None);
            self.0.composing.take();
            self.send(Event::Editing {
                tab: self.0.id.get(),
                field: None,
            });
        }
        let mut select = self.0.select.borrow_mut();
        if select.as_ref().is_some_and(|s| s.id() == id) {
            select.take();
        }
        let mut color = self.0.color.borrow_mut();
        if color.as_ref().is_some_and(|c| c.id() == id) {
            color.take();
        }
    }

    fn show_console_message(
        &self,
        _webview: WebView,
        level: servo::ConsoleLogLevel,
        message: String,
    ) {
        let short: String = message.chars().take(400).collect();
        tracing::debug!(target: "browser", tab = self.0.id.get(), "console {level:?}: {short}");
    }
}

fn css_cursor(cursor: Cursor) -> &'static str {
    match cursor {
        Cursor::None => "none",
        Cursor::Default => "default",
        Cursor::Pointer => "pointer",
        Cursor::ContextMenu => "context-menu",
        Cursor::Help => "help",
        Cursor::Progress => "progress",
        Cursor::Wait => "wait",
        Cursor::Cell => "cell",
        Cursor::Crosshair => "crosshair",
        Cursor::Text => "text",
        Cursor::VerticalText => "vertical-text",
        Cursor::Alias => "alias",
        Cursor::Copy => "copy",
        Cursor::Move => "move",
        Cursor::NoDrop => "no-drop",
        Cursor::NotAllowed => "not-allowed",
        Cursor::Grab => "grab",
        Cursor::Grabbing => "grabbing",
        Cursor::EResize => "e-resize",
        Cursor::NResize => "n-resize",
        Cursor::NeResize => "ne-resize",
        Cursor::NwResize => "nw-resize",
        Cursor::SResize => "s-resize",
        Cursor::SeResize => "se-resize",
        Cursor::SwResize => "sw-resize",
        Cursor::WResize => "w-resize",
        Cursor::EwResize => "ew-resize",
        Cursor::NsResize => "ns-resize",
        Cursor::NeswResize => "nesw-resize",
        Cursor::NwseResize => "nwse-resize",
        Cursor::ColResize => "col-resize",
        Cursor::RowResize => "row-resize",
        Cursor::AllScroll => "all-scroll",
        Cursor::ZoomIn => "zoom-in",
        Cursor::ZoomOut => "zoom-out",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_its_own_name() {
        let varco = concat!("Varco/", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            user_agent("Mozilla/5.0 (X11; Linux x86_64; rv:153.0) Servo/0.9.0 Firefox/153.0"),
            format!("Mozilla/5.0 (X11; Linux x86_64; rv:153.0) Servo/0.9.0 Firefox/153.0 {varco}")
        );
        let ours = preferences(None).user_agent;
        assert!(ours.ends_with(varco) && ours.contains(" Servo/"), "{ours}");
        assert_eq!(preferences(Some("An app/1.0".into())).user_agent, "An app/1.0");
    }

    #[test]
    fn what_changed_is_read_by_tiles() {
        let rect = |x0, y0, x1, y1| DeviceIntRect::new(Point2D::new(x0, y0), Point2D::new(x1, y1));
        assert_eq!(blocks(&[], 800, 600), []);
        // The whole page, as large as it is.
        assert_eq!(
            blocks(&[rect(0, 0, 800, 600)], 800, 600),
            [rect(0, 0, 800, 600)]
        );
        // A caret, and one that is out of the page.
        assert_eq!(
            blocks(&[rect(300, 10, 301, 30), rect(900, 0, 950, 9)], 800, 600),
            [rect(256, 0, 512, 256)]
        );
        // Two far corners: not what is between them.
        assert_eq!(
            blocks(&[rect(0, 0, 10, 10), rect(790, 590, 800, 600)], 800, 600),
            [rect(0, 0, 256, 256), rect(768, 512, 800, 600)]
        );
    }
}

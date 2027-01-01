//! Servo's WebDriver server on this engine, for the web platform tests alone (`examples/wpt.rs`): sites close
//! their door to a browser that programs can drive, so none is built with the feature `webdriver`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use crossbeam_channel::{Receiver, Sender, unbounded};
use euclid::{Point2D, Size2D};
use servo::{
    InputEventId, JSValue, Opts, PrefValue, Preferences, ScreenshotCaptureError, SimpleDialog,
    WebDriverCommandMsg, WebDriverLoadStatus, WebDriverLoadStatusMessage, WebDriverScriptCommand, WebDriverSenders,
    WebDriverUserPrompt, WebDriverUserPromptAction, WebView, WebViewId,
};

use super::{Ask, Engine, Waker};
use crate::{AskId, Command, Incoming, TabId};

/// What the runner of the tests asks for, before the engine starts.
struct Settings {
    port: u16,
    authority: Option<PathBuf>,
    preferences: Vec<(String, PrefValue)>,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

/// Listen on `port` once the engine starts. Certificates are not looked at, `authority` is the tests' own, and
/// `preferences` (Servo's names, with a boolean or a number) come over the engine's.
pub fn webdriver(port: u16, authority: Option<PathBuf>, preferences: HashMap<String, serde_json::Value>) {
    let preferences = preferences.into_iter().filter_map(|(name, value)| {
        let value = match value {
            serde_json::Value::Bool(on) => PrefValue::Bool(on),
            other => PrefValue::Int(other.as_i64()?),
        };
        Some((name, value))
    });
    let _ = SETTINGS.set(Settings { port, authority, preferences: preferences.collect() });
}

/// Who waits for something of a page.
#[derive(Default)]
struct Waiting {
    senders: WebDriverSenders,
    /// Until the page has heard the event: dropping it is the answer.
    events: HashMap<InputEventId, Sender<()>>,
    /// Tabs whose page closed itself. One left open would be waited for, and never answer.
    closed: Vec<WebViewId>,
}

thread_local! {
    static WAITING: RefCell<Waiting> = RefCell::default();
}

pub(super) fn event_handled(event: InputEventId) {
    WAITING.with_borrow_mut(|waiting| waiting.events.remove(&event));
}

pub(super) fn closed(webview_id: WebViewId) {
    WAITING.with_borrow_mut(|waiting| waiting.closed.push(webview_id));
}

/// A dialog holds the page: neither its script nor its load goes on.
pub(super) fn dialog_opened(webview_id: WebViewId) {
    WAITING.with_borrow(|Waiting { senders, .. }| {
        if let Some(script) = &senders.script_evaluation_interrupt_sender {
            let _ = script.send(Ok(JSValue::Null));
        }
        if let Some(load) = senders.load_status_senders.get(&webview_id) {
            let _ = load.send(WebDriverLoadStatusMessage { webview_id, status: WebDriverLoadStatus::Blocked });
        }
    });
}

pub(super) fn configure(opts: &mut Opts, preferences: &mut Preferences) {
    let Some(settings) = SETTINGS.get() else { return };
    opts.ignore_certificate_errors = true;
    opts.certificate_path = settings.authority.as_ref().map(|path| path.to_string_lossy().into_owned());
    for (name, value) in &settings.preferences {
        preferences.set_value(name, value.clone());
    }
}

pub(super) fn listen(waker: Waker, preferences: Preferences) -> Option<Receiver<WebDriverCommandMsg>> {
    let (sender, commands) = unbounded();
    webdriver_server::start_server(SETTINGS.get()?.port, sender, Box::new(waker), preferences);
    Some(commands)
}

impl Engine {
    /// A tab's page, or a window's that does not know yet where it goes.
    fn page(&self, id: WebViewId) -> Option<WebView> {
        let tab = self.tabs.values().map(|tab| &tab.webview).find(|webview| webview.id() == id).cloned();
        tab.or_else(|| self.windows.borrow().values().map(|window| &window.webview).find(|webview| webview.id() == id).cloned())
    }

    /// The last dialog that a page opened, and is still open.
    fn dialog<T>(&self, page: WebViewId, read: impl FnOnce(TabId, AskId, &mut SimpleDialog) -> T) -> Option<T> {
        let tab = self.tab_of(page)?;
        let mut asks = self.tabs[&tab].state.asks.borrow_mut();
        let dialogs = asks.iter_mut().filter_map(|(id, ask)| match ask {
            Ask::Dialog(_, dialog) => Some((*id, dialog)),
            _ => None,
        });
        let (id, dialog) = dialogs.max_by_key(|(id, _)| *id)?;
        Some(read(tab, id, dialog))
    }

    fn window_rect(&self, tab: TabId) -> servo::DeviceIndependentIntRect {
        let state = &self.tabs[&tab].state;
        let (x, y, ..) = state.window.get().unwrap_or_default();
        let (width, height) = state.size.get();
        servo::DeviceIndependentIntRect::from_origin_and_size(Point2D::new(x, y), Size2D::new(width, height))
    }

    fn place(&mut self, tab: TabId, (x, y, width, height): (i32, i32, i32, i32)) {
        let size = (width.max(1), height.max(1));
        self.handle(Command::Resize { tab, width: size.0 as u32, height: size.1 as u32, scale: 1.0 });
        self.handle(Command::Place { tab, window: (x, y, size.0, size.1), page: (x, y) });
    }

    /// This tab is on screen, and no other.
    fn select(&mut self, chosen: TabId) {
        for tab in self.tabs.keys().copied().collect::<Vec<_>>() {
            let hidden = self.tabs[&tab].state.hidden.get();
            if hidden == (tab == chosen) {
                self.handle(Command::Show { tab, shown: hidden });
            }
            self.handle(Command::Focus { tab, focused: tab == chosen });
        }
        self.selected = Some(chosen);
    }

    pub(super) fn answer_webdriver(&mut self) {
        let Some(commands) = self.webdriver.clone() else { return };
        while let Ok(message) = commands.try_recv() {
            for page in WAITING.with_borrow_mut(|waiting| std::mem::take(&mut waiting.closed)) {
                if let Some(tab) = self.tab_of(page) {
                    self.handle(Command::Close { tab });
                }
            }
            self.answer_one(message);
        }
    }

    // Nobody waits for an answer any more when it cannot be sent.
    fn answer_one(&mut self, message: WebDriverCommandMsg) {
        use WebDriverCommandMsg::*;
        match message {
            ResetAllCookies(done) => {
                self.servo.site_data_manager().clear_cookies(None);
                let _ = done.send(());
            }
            Shutdown => (self.out)(Incoming::Exited("asked to".into())),
            IsWebViewOpen(page, answer) => {
                let _ = answer.send(self.page(page).is_some());
            }
            AddLoadStatusSender(page, ref sender) => {
                WAITING.with_borrow_mut(|waiting| waiting.senders.load_status_senders.insert(page, sender.clone()));
                self.servo.execute_webdriver_command(message);
            }
            RemoveLoadStatusSender(page) => {
                WAITING.with_borrow_mut(|waiting| waiting.senders.load_status_senders.remove(&page));
                self.servo.execute_webdriver_command(message);
            }
            ScriptCommand(_, ref command) => {
                let script = match command {
                    WebDriverScriptCommand::ExecuteScriptWithCallback(_, sender) => Some(sender.clone()),
                    _ => None,
                };
                WAITING.with_borrow_mut(|waiting| waiting.senders.script_evaluation_interrupt_sender = script);
                self.servo.execute_webdriver_command(message);
            }
            IsBrowsingContextOpen(..) | IsNavigationInProgress(..) | FocusBrowsingContext(..) => {
                self.servo.execute_webdriver_command(message);
            }
            NewWindow(_, answer) => {
                let tab = (1..).find(|tab| !self.tabs.contains_key(tab)).unwrap();
                self.handle(Command::Automated { tab });
                self.handle(Command::Open {
                    tab,
                    url: "about:blank".into(),
                    width: 800,
                    height: 600,
                    scale: 1.0,
                    private: false,
                });
                let _ = answer.send(self.tabs[&tab].webview.id());
            }
            CloseWebView(page, answer) => {
                if let Some(tab) = self.tab_of(page) {
                    self.handle(Command::Close { tab });
                }
                self.windows.borrow_mut().retain(|_, window| window.webview.id() != page);
                let _ = answer.send(());
            }
            SelectWebViewForInteraction(page) => {
                if let Some(tab) = self.tab_of(page) {
                    self.select(tab);
                }
            }
            GetWebViewSelectedForInteraction(answer) => {
                let chosen = self.selected.and_then(|tab| self.tabs.get(&tab)).or_else(|| self.tabs.values().next());
                let _ = answer.send(chosen.map(|tab| tab.webview.id()));
            }
            GetAllWebViews(answer) => {
                let mut pages: Vec<_> = self.tabs.values().map(|tab| tab.webview.id()).collect();
                pages.extend(self.windows.borrow().values().map(|window| window.webview.id()));
                let _ = answer.send(pages);
            }
            GetWindowRect(page, answer) => {
                if let Some(tab) = self.tab_of(page) {
                    let _ = answer.send(self.window_rect(tab));
                }
            }
            GetViewportSize(page, answer) => {
                if let Some(tab) = self.tab_of(page) {
                    let _ = answer.send(self.window_rect(tab).size().to_f32());
                }
            }
            MaximizeWebView(page, answer) => {
                if let Some(tab) = self.tab_of(page) {
                    let (width, height) = self.screen.size().unwrap_or((800, 600));
                    self.place(tab, (0, 0, width, height));
                    let _ = answer.send(self.window_rect(tab));
                }
            }
            SetWindowRect(page, to, answer) => {
                if let Some(tab) = self.tab_of(page) {
                    self.place(tab, (to.min.x, to.min.y, to.width(), to.height()));
                    let _ = answer.send(self.window_rect(tab));
                }
            }
            LoadUrl(page, url) => {
                if let Some(tab) = self.tab_of(page) {
                    self.tabs[&tab].state.asks.borrow_mut().clear();
                }
                if let Some(webview) = self.page(page) {
                    webview.load(url);
                }
            }
            Refresh(page) => {
                if let Some(webview) = self.page(page) {
                    webview.reload();
                }
            }
            GoBack(page) => {
                if let Some(webview) = self.page(page) {
                    webview.go_back(1);
                }
            }
            GoForward(page) => {
                if let Some(webview) = self.page(page) {
                    webview.go_forward(1);
                }
            }
            InputEvent(page, event, done) => {
                if let Some(webview) = self.page(page) {
                    let id = webview.notify_input_event(event);
                    if let Some(done) = done.filter(|_| self.tab_of(page).is_some()) {
                        WAITING.with_borrow_mut(|waiting| waiting.events.insert(id, done));
                    }
                }
            }
            CurrentUserPrompt(page, answer) => {
                let dialog = self.dialog(page, |_, _, dialog| match dialog {
                    SimpleDialog::Alert(_) => WebDriverUserPrompt::Alert,
                    SimpleDialog::Confirm(_) => WebDriverUserPrompt::Confirm,
                    SimpleDialog::Prompt(_) => WebDriverUserPrompt::Prompt,
                });
                let _ = answer.send(dialog);
            }
            HandleUserPrompt(page, action, answer) => {
                let open = self.dialog(page, |tab, id, dialog| {
                    let text = match dialog {
                        SimpleDialog::Prompt(prompt) => prompt.current_value().to_owned(),
                        _ => String::new(),
                    };
                    (tab, id, dialog.message().to_owned(), text)
                });
                let said = open.map(|(tab, id, message, text)| {
                    if action != WebDriverUserPromptAction::Ignore {
                        let accept = action == WebDriverUserPromptAction::Accept;
                        self.handle(Command::DialogDone { tab, id, accept, text });
                    }
                    message
                });
                let _ = answer.send(said.ok_or(()));
            }
            GetAlertText(page, answer) => {
                let message = self.dialog(page, |_, _, dialog| dialog.message().to_owned());
                let _ = answer.send(message.ok_or(()));
            }
            SendAlertText(page, text) => {
                self.dialog(page, |_, _, dialog| {
                    if let SimpleDialog::Prompt(prompt) = dialog {
                        prompt.set_current_value(&text);
                    }
                });
            }
            TakeScreenshot(page, rect, answer) => match self.page(page) {
                Some(webview) => webview.take_screenshot(rect.map(|rect| rect.to_box2d().into()), move |picture| {
                    let _ = answer.send(picture);
                }),
                None => {
                    let _ = answer.send(Err(ScreenshotCaptureError::WebViewDoesNotExist));
                }
            },
        }
    }
}

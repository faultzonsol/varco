//! WebKit in the app's window (macOS, where Servo has no GL context off the
//! main thread): every tab is a `WKWebView` laid over the page's place.
//!
//! Everything runs on the app's main thread. A tab's view is made when the
//! app first shows where it goes ([`Handle::place`]) and sits above what the
//! app draws, so the app hides it while something of its own covers the page
//! ([`Handle::hide`]). The person's mouse and keys reach the page natively;
//! the mouse, key and wheel commands are an agent's, done by script.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use raw_window_handle::HasWindowHandle;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder, WebViewExtMacOS};

use crate::{Command, EditAction, Event, Incoming, LoadState, MouseAction, NotifyNews, SiteNote, TabId};

type Out = Rc<dyn Fn(Incoming)>;

/// A page's place in the window, in points from its top left.
pub type Place = (f64, f64, f64, f64);

struct Tab {
    /// The page to load when the view is made.
    url: String,
    private: bool,
    scale: f32,
    view: Option<WebView>,
    place: Option<Place>,
    shown: bool,
    /// The address and history last told to the app.
    told: (String, bool, bool),
}

pub(crate) struct Handle {
    tabs: RefCell<HashMap<TabId, Tab>>,
    out: Out,
    user_agent: String,
    /// What tells a page the sites' choices ([`sites_script`]).
    sites: RefCell<String>,
}

impl Handle {
    pub(crate) fn start(user_agent: Option<String>, on_incoming: impl Fn(Incoming) + 'static) -> Handle {
        on_incoming(Incoming::Event(Event::Ready));
        Handle {
            tabs: RefCell::default(),
            out: Rc::new(on_incoming),
            sites: RefCell::new(sites_script(&HashMap::new())),
            // WebKit's own, and our name: by itself it ends at the engine's.
            user_agent: user_agent.unwrap_or_else(|| {
                concat!(
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Varco/",
                    env!("CARGO_PKG_VERSION")
                )
                .into()
            }),
        }
    }

    /// The open pages know at once, the next ones from their start. Private tabs have none.
    pub(crate) fn set_notify_choices(&self, choices: HashMap<String, bool>) {
        let script = sites_script(&choices);
        for view in self.tabs.borrow().values().filter(|t| !t.private).filter_map(|t| t.view.as_ref()) {
            before_pages(view, &script);
            if let Err(e) = view.evaluate_script(&script) {
                tracing::warn!(target: "browser", "webkit: {e}");
            }
        }
        *self.sites.borrow_mut() = script;
    }

    /// Show the tab at `place` in `window`.
    pub(crate) fn place(&self, tab: TabId, window: &impl HasWindowHandle, place: Place) -> io::Result<()> {
        let mut tabs = self.tabs.borrow_mut();
        let Some(t) = tabs.get_mut(&tab) else {
            return Ok(());
        };
        if t.view.is_none() {
            t.view = Some(build(tab, t, window, place, &self.user_agent, &self.sites.borrow(), &self.out).map_err(io::Error::other)?);
            t.place = Some(place);
            t.shown = true;
            return Ok(());
        }
        let Some(view) = &t.view else {
            return Ok(());
        };
        if t.place != Some(place) {
            t.place = Some(place);
            view.set_bounds(rect(place)).map_err(io::Error::other)?;
        }
        if !t.shown {
            t.shown = true;
            view.set_visible(true).map_err(io::Error::other)?;
        }
        // WebKit says nothing when a page moves in its own history.
        let now = (
            view.url().unwrap_or_default(),
            view.can_go_back().unwrap_or_default(),
            view.can_go_forward().unwrap_or_default(),
        );
        if t.told != now {
            if !now.0.is_empty() && t.told.0 != now.0 {
                (self.out)(Incoming::Event(Event::Url { tab, url: now.0.clone() }));
            }
            (self.out)(Incoming::Event(Event::History { tab, back: now.1, forward: now.2 }));
            t.told = now;
        }
        Ok(())
    }

    /// Hide every tab shown but `keep`.
    pub(crate) fn hide(&self, keep: &[TabId]) {
        for (id, t) in self.tabs.borrow_mut().iter_mut() {
            if t.shown && !keep.contains(id) {
                t.shown = false;
                if let Some(view) = &t.view {
                    let _ = view.focus_parent();
                    let _ = view.set_visible(false);
                }
            }
        }
    }

    pub(crate) fn send(&self, command: Command) {
        let Some(tab) = command.tab() else {
            if let Command::ClearData { cookies, storage, cache } = command {
                self.clear_data(cookies && storage && cache);
            }
            return;
        };
        match command {
            Command::Open { url, scale, private, .. } => {
                self.tabs.borrow_mut().insert(
                    tab,
                    Tab { url, private, scale: scale.max(0.5), view: None, place: None, shown: false, told: Default::default() },
                );
                return;
            }
            Command::Close { .. } => {
                let gone = self.tabs.borrow_mut().remove(&tab);
                drop(gone);
                return;
            }
            _ => {}
        }
        let mut tabs = self.tabs.borrow_mut();
        let Some(t) = tabs.get_mut(&tab) else {
            return;
        };
        if let Command::Resize { scale, .. } = command {
            t.scale = scale.max(0.5);
            return;
        }
        let scale = t.scale;
        let Some(view) = &t.view else {
            match command {
                Command::Navigate { url, .. } => t.url = url,
                Command::Eval { id, .. } => (self.out)(Incoming::Event(Event::Evaluated {
                    tab,
                    id,
                    result: Err("the page is not on screen yet".into()),
                })),
                _ => {}
            }
            return;
        };
        let done = match command {
            Command::Navigate { url, .. } => view.load_url(&url),
            Command::Back { .. } => view.go_back(),
            Command::Forward { .. } => view.go_forward(),
            Command::Reload { .. } => view.reload(),
            Command::Stop { .. } => view.evaluate_script("window.stop()"),
            Command::Go { delta, .. } => view.evaluate_script(&format!("history.go({delta})")),
            Command::Zoom { factor, .. } => view.zoom(factor.into()),
            Command::Mouse { action: MouseAction::Up, x, y, .. } => {
                view.evaluate_script(&click_script(x / scale, y / scale))
            }
            Command::Wheel { dx, dy, .. } => {
                let s = f64::from(scale);
                view.evaluate_script(&format!("window.scrollBy({:.1}, {:.1})", -dx / s, -dy / s))
            }
            Command::Key { down: true, key, code, modifiers, .. } => view.evaluate_script(&key_script(
                &key,
                &code,
                modifiers.ctrl || modifiers.alt || modifiers.meta,
                modifiers.shift,
            )),
            Command::Edit { action, .. } => view.evaluate_script(match action {
                EditAction::Copy => "document.execCommand('copy')",
                EditAction::Cut => "document.execCommand('cut')",
                EditAction::Paste => "document.execCommand('paste')",
                EditAction::SelectAll => "document.execCommand('selectAll')",
                EditAction::Undo => "document.execCommand('undo')",
                EditAction::Redo => "document.execCommand('redo')",
            }),
            Command::NotifyAsked { id, .. } => view.evaluate_script(&format!("window.__siteNotifications.asked({id})")),
            Command::NotifyNews { id, news, .. } => {
                let news = match news {
                    NotifyNews::Shown => "show",
                    NotifyNews::Clicked => "click",
                    NotifyNews::Closed => "close",
                    NotifyNews::Failed => "error",
                };
                view.evaluate_script(&format!("window.__siteNotifications.news({id}, '{news}')"))
            }
            Command::Eval { id, script, .. } => {
                let out = self.out.clone();
                // wry hands the callback to WebKit as Send; it runs here, on
                // the main thread.
                let out = MainThread(out);
                view.evaluate_script_with_callback(&script, move |json| {
                    out.call(Incoming::Event(Event::Evaluated { tab, id, result: Ok(value_text(json)) }));
                })
            }
            Command::Find { text, forward, again, match_case, .. } => {
                let out = MainThread(self.out.clone());
                let script = crate::find_script(&text, forward, again, match_case);
                view.evaluate_script_with_callback(&script, move |json| {
                    let (current, total) = crate::found(&value_text(json));
                    out.call(Incoming::Event(Event::Found { tab, current, total }));
                })
            }
            Command::Inspect { x, y, pick, .. } => {
                let out = MainThread(self.out.clone());
                view.evaluate_script_with_callback(&crate::inspect_script(x, y, pick), move |json| {
                    let element = serde_json::from_str(&value_text(json)).ok();
                    out.call(Incoming::Event(Event::Inspected { tab, pick, element }));
                })
            }
            _ => Ok(()),
        };
        if let Err(e) = done {
            tracing::warn!(target: "browser", tab, "webkit: {e}");
        }
    }
}

impl Handle {
    /// WebKit's data is one through wry: all of it, or none.
    fn clear_data(&self, all: bool) {
        let tabs = self.tabs.borrow();
        let view = tabs.values().find_map(|t| t.view.as_ref().filter(|_| !t.private));
        let done = match view {
            Some(view) if all => view.clear_all_browsing_data().map_err(|e| e.to_string()),
            Some(_) => Err("only all of it can be cleared".to_owned()),
            None => Err("no page is on screen".to_owned()),
        };
        if let Err(e) = done {
            tracing::warn!(target: "browser", "clear data: {e}");
        }
    }
}

/// The app's callback, in a closure wry asks to be `Send`.
struct MainThread(Out);

// SAFETY: WebKit runs a script's completion handler on the main thread, the
// only one that has the `Rc`.
unsafe impl Send for MainThread {}

impl MainThread {
    fn call(&self, incoming: Incoming) {
        (self.0)(incoming);
    }
}

fn rect((x, y, w, h): Place) -> Rect {
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: LogicalSize::new(w.max(1.0), h.max(1.0)).into(),
    }
}

/// A private tab's: no site may, nor ask.
const NO_SITES: &str = "window.__siteNotifications && window.__siteNotifications.sites(null)";

fn sites_script(choices: &HashMap<String, bool>) -> String {
    let choices = serde_json::to_string(choices).unwrap_or_else(|_| "{}".into());
    format!("window.__siteNotifications && window.__siteNotifications.sites({choices})")
}

/// `script` runs at the start of every page to come, after the ones already there.
fn before_pages(view: &WebView, script: &str) {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_foundation::NSString;
    use objc2_web_kit::{WKUserScript, WKUserScriptInjectionTime};

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: on the main thread, with a live view's controller.
    unsafe {
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(main),
            &NSString::from_str(script),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
        );
        view.manager().addUserScript(&script);
    }
}

/// `https://site.example` of an address there.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// What a page asks about notifications (notify.js), as the app hears it.
fn notify_event(tab: TabId, origin: String, message: &str) -> Option<Event> {
    #[derive(serde::Deserialize)]
    struct Message {
        notify: Notify,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum Notify {
        Ask(u64),
        Gone(u64),
        Close(u64),
        Show(Show),
    }
    #[derive(serde::Deserialize)]
    struct Show {
        id: u64,
        title: String,
        body: String,
        tag: String,
        renotify: bool,
        silent: bool,
        sticky: bool,
        icon: Option<(u32, u32, Vec<u8>)>,
    }
    Some(match serde_json::from_str::<Message>(message).ok()?.notify {
        Notify::Ask(id) => Event::NotifyAsk { tab, id, origin },
        Notify::Gone(id) => Event::NotifyAskGone { tab, id },
        Notify::Close(id) => Event::NotifyClose { tab, id },
        Notify::Show(show) => Event::Notify {
            tab,
            note: SiteNote {
                id: show.id,
                origin,
                title: show.title,
                body: show.body,
                tag: show.tag,
                renotify: show.renotify,
                silent: show.silent,
                sticky: show.sticky,
                icon: show.icon,
            },
        },
    })
}

fn build(
    tab: TabId,
    t: &Tab,
    window: &impl HasWindowHandle,
    place: Place,
    user_agent: &str,
    sites: &str,
    out: &Out,
) -> wry::Result<WebView> {
    let (title, load, popup, notify) = (out.clone(), out.clone(), out.clone(), out.clone());
    // The site of the page itself: a frame of another has no say.
    let page = Rc::new(RefCell::new(origin_of(&t.url)));
    let shown = page.clone();
    WebViewBuilder::new()
        .with_url(&t.url)
        .with_incognito(t.private)
        .with_user_agent(user_agent)
        .with_bounds(rect(place))
        .with_back_forward_navigation_gestures(true)
        .with_accept_first_mouse(true)
        .with_devtools(true)
        .with_initialization_script(include_str!("notify.js"))
        .with_initialization_script(if t.private { NO_SITES } else { sites })
        .with_ipc_handler(move |request| {
            let from = origin_of(&request.uri().to_string());
            if let Some(origin) = from.filter(|from| shown.borrow().as_ref() == Some(from))
                && let Some(event) = notify_event(tab, origin, request.body())
            {
                notify(Incoming::Event(event));
            }
        })
        .with_document_title_changed_handler(move |text| {
            title(Incoming::Event(Event::Title { tab, title: Some(text) }));
        })
        .with_on_page_load_handler(move |event, url| {
            let state = match event {
                PageLoadEvent::Started => LoadState::Started,
                PageLoadEvent::Finished => LoadState::Complete,
            };
            *page.borrow_mut() = origin_of(&url);
            load(Incoming::Event(Event::Url { tab, url }));
            load(Incoming::Event(Event::Load { tab, state }));
        })
        // `target=_blank` / `window.open`: a new tab of the app.
        .with_new_window_req_handler(move |url, _| {
            popup(Incoming::Event(Event::OpenTab { tab, url, sandbox: 0, background: false }));
            NewWindowResponse::Deny
        })
        .build_as_child(window)
}

/// wry's answer is the value as JSON: a string is its own text.
fn value_text(json: String) -> String {
    match serde_json::from_str::<serde_json::Value>(&json) {
        Ok(serde_json::Value::String(s)) => s,
        _ => json,
    }
}

fn click_script(x: f32, y: f32) -> String {
    format!(
        r#"(function(){{
  var x = {x:.1}, y = {y:.1}, e = document.elementFromPoint(x, y);
  if (!e) return;
  var o = {{ bubbles: true, cancelable: true, composed: true, view: window, clientX: x, clientY: y, button: 0, detail: 1 }};
  e.dispatchEvent(new PointerEvent('pointerdown', o)); e.dispatchEvent(new MouseEvent('mousedown', o));
  var f = e.closest('input,textarea,select,button,a[href],[contenteditable],[tabindex]'); if (f) f.focus();
  e.dispatchEvent(new PointerEvent('pointerup', o)); e.dispatchEvent(new MouseEvent('mouseup', o));
  if (typeof e.click === 'function') e.click(); else e.dispatchEvent(new MouseEvent('click', o));
}})()"#
    )
}

/// A key where the page's focus is: the page hears it, then what the key
/// does by itself (a letter typed, Enter sending a form) is done.
fn key_script(key: &str, code: &str, held: bool, shift: bool) -> String {
    let key = serde_json::to_string(key).unwrap_or_default();
    let code = serde_json::to_string(code).unwrap_or_default();
    format!(
        r#"(function(){{
  var key = {key}, held = {held}, e = document.activeElement || document.body;
  var o = {{ key: key, code: {code}, shiftKey: {shift}, bubbles: true, cancelable: true, composed: true }};
  var go = e.dispatchEvent(new KeyboardEvent('keydown', o));
  if (go && !held) {{
    var area = e.tagName === 'TEXTAREA' || e.isContentEditable;
    if (key.length === 1) document.execCommand('insertText', false, key);
    else if (key === 'Backspace') document.execCommand('delete');
    else if (key === 'Delete') document.execCommand('forwardDelete');
    else if (key === 'Enter' && area) document.execCommand('insertLineBreak');
    else if (key === 'Enter' && e.form && e.form.requestSubmit) e.form.requestSubmit();
    else if (key === 'Enter' && e.click) e.click();
    else if (key === 'Tab') {{
      var all = Array.prototype.filter.call(document.querySelectorAll('a[href],button,input,select,textarea,[tabindex]:not([tabindex="-1"])'), function(n) {{ return !n.disabled && n.offsetParent; }});
      var next = all[(all.indexOf(e) + ({shift} ? all.length - 1 : 1)) % all.length]; if (next) next.focus();
    }}
  }}
  e.dispatchEvent(new KeyboardEvent('keyup', o));
}})()"#
    )
}

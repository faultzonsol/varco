/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the webviews an agent drives, told by the app
//! (crates/engine): `navigator.webdriver` is true in every frame of theirs.
//! Script threads run in the app's own process.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::InputEventId;
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::id::{BrowsingContextId, WebViewId};

static AUTOMATED: RwLock<Option<HashSet<WebViewId>>> = RwLock::new(None);
static ON_SCREEN: RwLock<Option<HashMap<WebViewId, (i32, i32)>>> = RwLock::new(None);

/// local patch: what the app wants to keep of a page (its "Save link as"), until the link that
/// the app clicks for it.
static WANTED: Mutex<Option<(WebViewId, String)>> = Mutex::new(None);

pub fn want_download(webview: WebViewId, url: String) {
    *WANTED.lock().unwrap_or_else(|e| e.into_inner()) = Some((webview, url));
}

pub(crate) fn take_wanted_download(webview: WebViewId, url: &str) -> bool {
    WANTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take_if(|(of, wanted)| *of == webview && wanted == url)
        .is_some()
}

std::thread_local! {
    static MEDIA_PAGE: std::cell::Cell<Option<WebViewId>> = const { std::cell::Cell::new(None) };
}

/// local patch: runs `make`, which has the media backend make a player for `webview`: the backend is
/// told of the page only a number that says nothing of its tab.
pub(crate) fn making_media_of<R>(webview: WebViewId, make: impl FnOnce() -> R) -> R {
    MEDIA_PAGE.set(Some(webview));
    let made = make();
    MEDIA_PAGE.set(None);
    made
}

/// Whose page the player is that is being made on this thread.
pub fn media_page() -> Option<WebViewId> {
    MEDIA_PAGE.get()
}

/// local patch: a page that could not be loaded, for the app to say so by its own means.
pub struct Failure {
    pub url: String,
    pub reason: String,
    /// The site's certificate, when that is what is not good; empty when it can't be let pass.
    pub certificate: Option<Vec<u8>>,
}

static FAILURES: Mutex<Option<HashMap<WebViewId, Failure>>> = Mutex::new(None);

pub(crate) fn set_failure(webview: WebViewId, failure: Failure) {
    let mut failures = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    failures.get_or_insert_default().insert(webview, failure);
}

/// The failure of the page that `webview` shows, told once.
pub fn take_failure(webview: WebViewId) -> Option<Failure> {
    let mut failures = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    failures.as_mut()?.remove(&webview)
}

/// local patch: the origins whose pages came to each webview, for the app to know that a page is
/// what its address says: the address comes to it by another way, also before the page.
static ARRIVED: Mutex<Option<HashMap<WebViewId, HashSet<String>>>> = Mutex::new(None);

pub(crate) fn set_arrived(webview: WebViewId, origin: String, well: bool) {
    let mut arrived = ARRIVED.lock().unwrap_or_else(|e| e.into_inner());
    let origins = arrived.get_or_insert_default().entry(webview).or_default();
    if well {
        origins.insert(origin);
    } else {
        origins.remove(&origin);
    }
}

/// Whether a page of `origin` came to `webview`, and the last one was no failure.
pub fn has_arrived(webview: WebViewId, origin: &str) -> bool {
    ARRIVED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|arrived| arrived.get(&webview))
        .is_some_and(|origins| origins.contains(origin))
}

/// `webview` is closed.
pub fn forget(webview: WebViewId) {
    set_automated(webview, false);
    set_page_on_screen(webview, None);
    take_failure(webview);
    take_unshown(webview);
    let mut arrived = ARRIVED.lock().unwrap_or_else(|e| e.into_inner());
    arrived.as_mut().map(|arrived| arrived.remove(&webview));
}

/// local patch: a file the engine can't show, which the app opens with a viewer of its own.
pub struct Unshown {
    pub url: String,
    pub mime: String,
}

static UNSHOWN: Mutex<Option<HashMap<WebViewId, Unshown>>> = Mutex::new(None);

pub(crate) fn set_unshown(webview: WebViewId, file: Unshown) {
    let mut files = UNSHOWN.lock().unwrap_or_else(|e| e.into_inner());
    files.get_or_insert_default().insert(webview, file);
}

/// The file that `webview` went to, told once.
pub fn take_unshown(webview: WebViewId) -> Option<Unshown> {
    let mut files = UNSHOWN.lock().unwrap_or_else(|e| e.into_inner());
    files.as_mut()?.remove(&webview)
}

/// local patch: the popup sandboxing flag set of the webviews that a sandboxed page
/// opened. It stays with the window whatever page it goes to, and whoever sends it there (no
/// id comes twice, so nothing is taken out when one closes).
/// <https://html.spec.whatwg.org/multipage/#popup-sandboxing-flag-set>
static POPUP_SANDBOX: RwLock<Option<HashMap<WebViewId, SandboxingFlagSet>>> = RwLock::new(None);

pub(crate) fn set_popup_sandboxing_flag_set(webview: WebViewId, flags: SandboxingFlagSet) {
    if !flags.is_empty() {
        open_in_sandbox(flags.bits(), || (webview, ()));
    }
}

pub(crate) fn popup_sandboxing_flag_set(webview: WebViewId) -> SandboxingFlagSet {
    POPUP_SANDBOX
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|map| map.get(&webview).copied())
        .unwrap_or_default()
}

/// local patch: the flags a page gets in each frame that has some, as its element says
/// them now. The constellation goes back to a page it has thrown away without asking the element.
static FRAME_SANDBOX: RwLock<Option<HashMap<BrowsingContextId, SandboxingFlagSet>>> =
    RwLock::new(None);

pub(crate) fn set_frame_sandboxing_flag_set(frame: BrowsingContextId, flags: SandboxingFlagSet) {
    let mut map = FRAME_SANDBOX.write().unwrap_or_else(|e| e.into_inner());
    if flags.is_empty() {
        map.as_mut().map(|map| map.remove(&frame));
    } else {
        map.get_or_insert_default().insert(frame, flags);
    }
}

pub(crate) fn frame_sandboxing_flag_set(frame: BrowsingContextId) -> SandboxingFlagSet {
    FRAME_SANDBOX
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|map| map.get(&frame).copied())
        .unwrap_or_default()
}

/// The same for the app, which shows a popup in a webview of its own: 0 is no sandbox.
pub fn popup_sandbox(webview: WebViewId) -> u32 {
    popup_sandboxing_flag_set(webview).bits()
}

/// A webview made by `open`, with these flags from its first page on: a page that comes
/// while it is being made waits for them.
pub fn open_in_sandbox<T>(flags: u32, open: impl FnOnce() -> (WebViewId, T)) -> T {
    let mut map = POPUP_SANDBOX.write().unwrap_or_else(|e| e.into_inner());
    let (webview, made) = open();
    map.get_or_insert_default()
        .insert(webview, SandboxingFlagSet::from_bits_retain(flags));
    made
}

/// local patch: where `webview`'s page begins on the screen, in device pixels, for
/// the screen point of its mouse events; `None` when it closes.
pub fn set_page_on_screen(webview: WebViewId, place: Option<(i32, i32)>) {
    let mut map = ON_SCREEN.write().unwrap_or_else(|e| e.into_inner());
    let map = map.get_or_insert_default();
    match place {
        Some(place) => map.insert(webview, place),
        None => map.remove(&webview),
    };
}

pub(crate) fn page_on_screen(webview: WebViewId) -> (i32, i32) {
    ON_SCREEN
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|map| map.get(&webview).copied())
        .unwrap_or_default()
}

static INPUT_TIMES: Mutex<VecDeque<(InputEventId, CrossProcessInstant)>> =
    Mutex::new(VecDeque::new());

/// local patch: when an input happened, for `Event.timeStamp`: the app may be
/// busy and send it later. `send` sends it, with the list held: a script thread that gets it
/// at once waits for its time. The last few hundred are kept.
pub fn send_input_of(at: Instant, send: impl FnOnce() -> InputEventId) {
    let mut times = INPUT_TIMES.lock().unwrap_or_else(|e| e.into_inner());
    let id = send();
    let ago = time::Duration::try_from(at.elapsed()).unwrap_or_default();
    if times.len() == 256 {
        times.pop_front();
    }
    times.push_back((id, CrossProcessInstant::now() - ago));
}

pub(crate) fn input_time(id: InputEventId) -> Option<CrossProcessInstant> {
    let times = INPUT_TIMES.lock().unwrap_or_else(|e| e.into_inner());
    times.iter().rev().find(|(i, _)| *i == id).map(|(_, at)| *at)
}

/// Say whether an agent drives `webview`; `false` also when it closes.
pub fn set_automated(webview: WebViewId, automated: bool) {
    let mut set = AUTOMATED.write().unwrap_or_else(|e| e.into_inner());
    let set = set.get_or_insert_default();
    if automated {
        set.insert(webview);
    } else {
        set.remove(&webview);
    }
}

pub(crate) fn is_automated(webview: WebViewId) -> bool {
    AUTOMATED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|set| set.contains(&webview))
}

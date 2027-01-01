/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what the app (crates/engine) and the pages say to each other of a webview:
//! whether an agent drives it, where it is on the screen, what came to it. The app calls the
//! `pub` functions, the pages the others, and between them it goes by `script_traits::apart`:
//! what is kept here is the app's in the app's process and the pages' in theirs.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, RwLock};

use script_traits::apart::{self, ToApp, ToPages};
pub use script_traits::apart::{Failure, Unshown};
use servo_base::generic_channel::{GenericCallback, GenericReceiver};
use servo_base::id::WebViewId;
use servo_media::player::apart::{self as player, NewPlayer, News, Order};

static AUTOMATED: RwLock<Option<HashSet<WebViewId>>> = RwLock::new(None);
static ON_SCREEN: RwLock<Option<HashMap<WebViewId, (i32, i32)>>> = RwLock::new(None);
static WANTED: Mutex<Option<(WebViewId, String)>> = Mutex::new(None);

static FAILURES: Mutex<Option<HashMap<WebViewId, Failure>>> = Mutex::new(None);
/// The origins whose pages came to each webview.
static ARRIVED: Mutex<Option<HashMap<WebViewId, HashSet<String>>>> = Mutex::new(None);
static UNSHOWN: Mutex<Option<HashMap<WebViewId, Unshown>>> = Mutex::new(None);

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// The two ends, once in each process and before the first page: this module hears the pages
/// for the app, but for what they ask about notifications, which goes to `notifications`.
pub fn hear_pages(notifications: impl Fn(u64, apart::NotificationRequest) + Send + Sync + 'static) {
    apart::hear_pages(move |process, said| match said {
        ToApp::Failed(webview, failure) => {
            lock(&FAILURES).get_or_insert_default().insert(webview, failure);
        },
        ToApp::Arrived(webview, origin, well) => {
            let mut arrived = lock(&ARRIVED);
            let origins = arrived.get_or_insert_default().entry(webview).or_default();
            if well {
                origins.insert(origin);
            } else {
                origins.remove(&origin);
            }
        },
        ToApp::Unshown(webview, file) => {
            lock(&UNSHOWN).get_or_insert_default().insert(webview, file);
        },
        ToApp::Notification(request) => notifications(process, request),
        ToApp::Player(new) => player::play(new),
        ToApp::Heard(page) => {
            let _ = page.send(());
        },
    });
}

pub(crate) fn hear_app(news: ToPages) {
    match news {
        ToPages::Automated(webview, automated) => {
            let mut set = AUTOMATED.write().unwrap_or_else(|e| e.into_inner());
            let set = set.get_or_insert_default();
            if automated {
                set.insert(webview);
            } else {
                set.remove(&webview);
            }
        },
        ToPages::OnScreen(webview, place) => {
            let mut map = ON_SCREEN.write().unwrap_or_else(|e| e.into_inner());
            map.get_or_insert_default().insert(webview, place);
        },
        ToPages::Wanted(webview, url) => *lock(&WANTED) = Some((webview, url)),
        ToPages::Closed(webview) => {
            let mut automated = AUTOMATED.write().unwrap_or_else(|e| e.into_inner());
            automated.as_mut().map(|set| set.remove(&webview));
            let mut places = ON_SCREEN.write().unwrap_or_else(|e| e.into_inner());
            places.as_mut().map(|map| map.remove(&webview));
        },
        ToPages::NotificationChoices(choices) => crate::notifications::set_choices(choices),
        ToPages::QuestionDone(id) => crate::notifications::question_done(id),
        ToPages::News(id, news) => crate::notifications::hear_news(id, news),
        ToPages::DatePicked(webview, value) => crate::date_picker::picked(webview, value),
        ToPages::ColorPassed(webview, color) => crate::date_picker::passes(webview, color),
        ToPages::CardDecodes(what) => varco_gpu::known::learn(&what),
        ToPages::LockAnswer(id, answer) => crate::dom::lockqueue::answered(id, answer),
        ToPages::ForgetServiceWorkers => crate::dom::serviceworker::serviceworker_manager::forget(),
    }
}

// The app's.

/// Say whether an agent drives `webview`: `navigator.webdriver` is true in every frame of it.
pub fn set_automated(webview: WebViewId, automated: bool) {
    apart::tell_pages(ToPages::Automated(webview, automated));
}

/// Where `webview`'s page begins on the screen, in device pixels, for the screen point of its
/// mouse events.
pub fn set_page_on_screen(webview: WebViewId, place: (i32, i32)) {
    apart::tell_pages(ToPages::OnScreen(webview, place));
}

/// What the app wants to keep of a page (its "Save link as"), until the link that the app
/// clicks for it.
pub fn want_download(webview: WebViewId, url: String) {
    apart::tell_pages(ToPages::Wanted(webview, url));
}

/// The failure of the page that `webview` shows, told once.
pub fn take_failure(webview: WebViewId) -> Option<Failure> {
    lock(&FAILURES).as_mut()?.remove(&webview)
}

/// Whether a page of `origin` came to `webview`, and the last one was no failure: the app
/// knows by it that a page is what its address says. The address comes to it by another way,
/// also before the page.
pub fn has_arrived(webview: WebViewId, origin: &str) -> bool {
    let arrived = lock(&ARRIVED);
    let origins = arrived.as_ref().and_then(|arrived| arrived.get(&webview));
    origins.is_some_and(|origins| origins.contains(origin))
}

/// The file that `webview` went to, told once.
pub fn take_unshown(webview: WebViewId) -> Option<Unshown> {
    lock(&UNSHOWN).as_mut()?.remove(&webview)
}

/// `webview` is closed.
pub fn forget(webview: WebViewId) {
    apart::tell_pages(ToPages::Closed(webview));
    take_failure(webview);
    take_unshown(webview);
    lock(&ARRIVED).as_mut().map(|arrived| arrived.remove(&webview));
}

/// The flags a sandboxed page gave a popup, for the app, which shows it in a webview of its
/// own: 0 is no sandbox.
pub fn popup_sandbox(webview: WebViewId) -> u32 {
    apart::popup_sandbox(webview).bits()
}

// The pages'.

pub(crate) fn is_automated(webview: WebViewId) -> bool {
    let set = AUTOMATED.read().unwrap_or_else(|e| e.into_inner());
    set.as_ref().is_some_and(|set| set.contains(&webview))
}

pub(crate) fn page_on_screen(webview: WebViewId) -> (i32, i32) {
    let map = ON_SCREEN.read().unwrap_or_else(|e| e.into_inner());
    map.as_ref().and_then(|map| map.get(&webview).copied()).unwrap_or_default()
}

pub(crate) fn take_wanted_download(webview: WebViewId, url: &str) -> bool {
    lock(&WANTED)
        .take_if(|(of, wanted)| *of == webview && wanted == url)
        .is_some()
}

pub(crate) fn set_failure(webview: WebViewId, failure: Failure) {
    apart::tell_app_first(ToApp::Failed(webview, failure));
}

pub(crate) fn set_arrived(webview: WebViewId, origin: String, well: bool) {
    apart::tell_app(ToApp::Arrived(webview, origin, well));
}

pub(crate) fn set_unshown(webview: WebViewId, file: Unshown) {
    apart::tell_app_first(ToApp::Unshown(webview, file));
}

std::thread_local! {
    static MEDIA_PAGE: std::cell::Cell<Option<WebViewId>> = const { std::cell::Cell::new(None) };
}

/// Runs `make`, which has the media backend make a player for `webview`: the backend is told of
/// the page only a number that says nothing of its tab.
pub(crate) fn making_media_of<R>(webview: WebViewId, make: impl FnOnce() -> R) -> R {
    MEDIA_PAGE.set(Some(webview));
    let made = make();
    MEDIA_PAGE.set(None);
    made
}

/// What the graphics card decodes, for the pages that ask before they play.
pub fn set_card_decodes(what: String) {
    apart::tell_pages(ToPages::CardDecodes(what));
}

/// The media backend, while it makes a player ([`making_media_of`]), has the app's process play.
pub fn new_player(pictures: bool, news: GenericCallback<News>, orders: GenericReceiver<Order>) {
    apart::tell_app(ToApp::Player(NewPlayer {
        webview: MEDIA_PAGE.get(),
        pictures,
        news,
        orders,
    }));
}

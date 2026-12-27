/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the notifications of the pages, between the script threads and the
//! app, which has the answers of the person, asks for the ones it lacks and
//! shows the notifications. Script threads run in the app's own process.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use script_bindings::codegen::GenericBindings::PermissionStatusBinding::PermissionState;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::inheritance::Castable;
use servo_base::id::{PipelineId, WebViewId};

use crate::dom::globalscope::GlobalScope;
use crate::dom::window::Window;

/// What a page asks of the app.
pub enum NotificationRequest {
    /// The page of `origin` asks the person whether it may show notifications. The app has
    /// [`set_notification_choices`] know the answer, then calls
    /// [`notification_question_done`]: without a choice the page hears that there is none.
    Ask {
        webview: WebViewId,
        id: u64,
        origin: String,
    },
    /// The page that asked is gone.
    Withdraw { webview: WebViewId, id: u64 },
    Show(ShownNotification),
    /// The page takes its notification away.
    Close { webview: WebViewId, id: u64 },
}

pub struct ShownNotification {
    pub webview: WebViewId,
    pub id: u64,
    pub origin: String,
    pub title: String,
    pub body: String,
    /// Another of the same origin and tag gives its place to this one; "" for none.
    pub tag: String,
    /// Said aloud even when it takes another's place.
    pub renotify: bool,
    pub silent: bool,
    /// It stays until the person has seen it.
    pub require_interaction: bool,
    /// Width, height and RGBA.
    pub icon: Option<(u32, u32, Vec<u8>)>,
}

/// What became of a notification, for its page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationNews {
    Shown,
    Clicked,
    Closed,
    Failed,
}

type Sink = Arc<dyn Fn(NotificationRequest) + Send + Sync>;

/// A page's, until it is answered, closed, or the page goes.
struct Pending<F: ?Sized> {
    webview: WebViewId,
    pipeline: PipelineId,
    tell: Box<F>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static SINK: RwLock<Option<Sink>> = RwLock::new(None);
/// The sites with an answer: allowed or not.
static CHOICES: RwLock<Option<HashMap<String, bool>>> = RwLock::new(None);
static QUESTIONS: Mutex<BTreeMap<u64, Pending<dyn FnOnce() + Send>>> = Mutex::new(BTreeMap::new());
static SHOWN: Mutex<BTreeMap<u64, Pending<dyn Fn(NotificationNews) + Send>>> =
    Mutex::new(BTreeMap::new());

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn send(request: NotificationRequest) {
    let sink = SINK.read().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(sink) = sink {
        sink(request);
    }
}

/// Who hears what the pages ask, on any thread.
pub fn on_notification_request(sink: impl Fn(NotificationRequest) + Send + Sync + 'static) {
    *SINK.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(sink));
}

/// The answers of the person, by origin ("https://site.example").
pub fn set_notification_choices(choices: HashMap<String, bool>) {
    *CHOICES.write().unwrap_or_else(|e| e.into_inner()) = Some(choices);
}

/// The person answered a question, or put it away.
pub fn notification_question_done(id: u64) {
    let question = lock(&QUESTIONS).remove(&id);
    if let Some(question) = question {
        (question.tell)();
    }
}

pub fn notification_news(id: u64, news: NotificationNews) {
    let mut shown = lock(&SHOWN);
    if let Some(notification) = shown.get(&id) {
        (notification.tell)(news);
    }
    if matches!(news, NotificationNews::Closed | NotificationNews::Failed) {
        shown.remove(&id);
    }
}

/// Whether the page may show notifications: a frame of another site than the page it is in,
/// a sandbox without an origin, a private tab and a worker never may, nor can they ask.
pub(crate) fn permission_state(global: &GlobalScope) -> PermissionState {
    let Some(window) = global.downcast::<Window>() else {
        return PermissionState::Denied;
    };
    let origin = global.origin().immutable().clone();
    if !origin.is_tuple() {
        return PermissionState::Denied;
    }
    if !window.is_top_level() {
        let document = window.Document();
        let ancestors = document.internal_ancestor_origin_objects_list();
        if !ancestors
            .as_ref()
            .is_some_and(|list| list.iter().all(|ancestor| *ancestor == origin))
        {
            return PermissionState::Denied;
        }
    }
    // The choices are the normal tabs': a private one does not read them, nor ask for its own.
    if global.storage_threads().is_private() {
        return PermissionState::Denied;
    }
    let choices = CHOICES.read().unwrap_or_else(|e| e.into_inner());
    match choices
        .as_ref()
        .and_then(|choices| choices.get(&*origin.ascii_serialization()))
    {
        Some(true) => PermissionState::Granted,
        Some(false) => PermissionState::Denied,
        None => PermissionState::Prompt,
    }
}

/// Asks the person; `done` runs when there is nothing more to wait for.
pub(crate) fn ask(global: &GlobalScope, done: impl FnOnce() + Send + 'static) {
    let Some(webview) = global.webview_id() else {
        return done();
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    lock(&QUESTIONS).insert(
        id,
        Pending {
            webview,
            pipeline: global.pipeline_id(),
            tell: Box::new(done),
        },
    );
    send(NotificationRequest::Ask {
        webview,
        id,
        origin: global.origin().immutable().ascii_serialization().into_owned(),
    });
}

/// Shows `notification`, under the id it answers; `tell` hears what becomes of it.
pub(crate) fn show(
    global: &GlobalScope,
    mut notification: ShownNotification,
    tell: impl Fn(NotificationNews) + Send + 'static,
) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    notification.id = id;
    lock(&SHOWN).insert(
        id,
        Pending {
            webview: notification.webview,
            pipeline: global.pipeline_id(),
            tell: Box::new(tell),
        },
    );
    send(NotificationRequest::Show(notification));
    id
}

/// The page closes its notification, and knows it.
pub(crate) fn close(id: u64) {
    let shown = lock(&SHOWN).remove(&id);
    if let Some(Pending { webview, .. }) = shown {
        send(NotificationRequest::Close { webview, id });
    }
}

/// The page left the screen for another: its question goes.
pub(crate) fn page_left(pipeline: PipelineId) {
    let ids: Vec<u64> = lock(&QUESTIONS)
        .iter()
        .filter(|(_, question)| question.pipeline == pipeline)
        .map(|(id, _)| *id)
        .collect();
    for id in ids {
        let question = lock(&QUESTIONS).remove(&id);
        if let Some(question) = question {
            (question.tell)();
            send(NotificationRequest::Withdraw {
                webview: question.webview,
                id,
            });
        }
    }
}

/// The page is no more. Its notifications stay for the person to see, as in Firefox: a click
/// still brings the tab, but nobody hears it.
pub(crate) fn page_gone(pipeline: PipelineId) {
    page_left(pipeline);
    lock(&SHOWN).retain(|_, notification| notification.pipeline != pipeline);
}

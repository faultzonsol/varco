/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what the app and its pages tell each other besides what Servo's own channels
//! carry. The pages run in processes of their own, which are closed: whatever they say may come
//! from a page that has taken its process over.
//!
//! The app's process has an end for each of them ([`begin`]), each of them has one for the app
//! ([`join`]). In a build whose pages are threads of the app both ends are here, and what one
//! says the other hears at once.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use log::warn;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericReceiver, GenericSender};
use servo_base::id::WebViewId;
use servo_media_player::apart::NewPlayer;
use servo_url::ServoUrl;

use net_traits::page_process::PageProcess;

use crate::kept::{Ask, LockAnswer};

/// What the app tells the pages.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum ToPages {
    /// Whether an agent drives the pages of a webview (`navigator.webdriver`).
    Automated(WebViewId, bool),
    /// Where a webview's page begins on the screen, in device pixels.
    OnScreen(WebViewId, (i32, i32)),
    /// What the app wants to keep of a page (its "Save link as"), until the link that it
    /// clicks for it.
    Wanted(WebViewId, String),
    /// The sites with an answer about notifications, by origin: allowed or not.
    NotificationChoices(HashMap<String, bool>),
    /// The person answered a page's question about notifications, or put it away.
    QuestionDone(u64),
    /// What became of a page's notification.
    News(u64, NotificationNews),
    /// What the person chose in the calendar of a webview's field: see `date_picker.rs` in script.
    DatePicked(WebViewId, Option<String>),
    /// The person goes over a colour in the panel of a webview's field.
    ColorPassed(WebViewId, [u8; 3]),
    /// What the graphics card decodes, as `varco_gpu::known` writes it.
    CardDecodes(String),
    /// About a Web Lock that was asked for.
    LockAnswer(u64, LockAnswer),
    /// The person deleted what the service workers were kept in.
    ForgetServiceWorkers,
    /// A webview is closed.
    Closed(WebViewId),
}

/// What a page tells the app.
#[derive(Debug, Deserialize, Serialize)]
pub enum ToApp {
    /// The page of a webview could not be loaded.
    Failed(WebViewId, Failure),
    /// A page of this origin came to a webview, well or not.
    Arrived(WebViewId, String, bool),
    /// A webview went to a file that the engine can't show.
    Unshown(WebViewId, Unshown),
    /// About notifications.
    Notification(NotificationRequest),
    /// It has a sound or a video to play.
    Player(NewPlayer),
}

/// A page that could not be loaded, for the app to say so by its own means.
#[derive(Debug, Deserialize, Serialize)]
pub struct Failure {
    /// Its address.
    pub url: String,
    /// Why, in a sentence for the person.
    pub reason: String,
    /// The site's certificate, when that is what is not good; empty when it can't be let pass.
    pub certificate: Option<Vec<u8>>,
}

/// A file the engine can't show, which the app opens with a viewer of its own.
#[derive(Debug, Deserialize, Serialize)]
pub struct Unshown {
    /// Its address.
    pub url: String,
    /// Its type.
    pub mime: String,
}

/// What a page asks of the app about notifications.
#[derive(Debug, Deserialize, Serialize)]
pub enum NotificationRequest {
    /// The page of `origin` asks the person whether it may show notifications. The app sends
    /// [`ToPages::NotificationChoices`] with the answer, then [`ToPages::QuestionDone`]: without a
    /// choice the page hears that there is none.
    Ask {
        /// The page's.
        webview: WebViewId,
        /// The question's.
        id: u64,
        /// Who asks.
        origin: String,
    },
    /// The page that asked is gone.
    Withdraw {
        /// The page's.
        webview: WebViewId,
        /// The question's.
        id: u64,
    },
    /// Show it.
    Show(ShownNotification),
    /// The page takes its notification away.
    Close {
        /// The page's.
        webview: WebViewId,
        /// The notification's.
        id: u64,
    },
}

/// A page's notification.
#[derive(Debug, Deserialize, Serialize)]
pub struct ShownNotification {
    /// The page's.
    pub webview: WebViewId,
    /// Its own.
    pub id: u64,
    /// Whose it is.
    pub origin: String,
    /// Its title.
    pub title: String,
    /// Its text.
    pub body: String,
    /// Another of the same origin and tag gives its place to this one; "" for none.
    pub tag: String,
    /// Said aloud even when it takes another's place.
    pub renotify: bool,
    /// Without a sound.
    pub silent: bool,
    /// It stays until the person has seen it.
    pub require_interaction: bool,
    /// Width, height and RGBA.
    pub icon: Option<(u32, u32, Vec<u8>)>,
}

/// What became of a notification, for its page.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum NotificationNews {
    /// It is there.
    Shown,
    /// The person clicked it.
    Clicked,
    /// It is gone.
    Closed,
    /// It could not be shown.
    Failed,
}

/// The app's end of a page process, kept here.
struct Process {
    number: u64,
    to: GenericSender<ToPages>,
}

/// What a page process is started with.
#[derive(Deserialize, Serialize)]
pub struct PageEnd {
    /// What the app said before it was there, and still holds.
    known: Vec<ToPages>,
    from_app: GenericReceiver<ToPages>,
    to_app: GenericCallback<ToApp>,
    asks: GenericSender<Ask>,
}

/// Answers what the pages of a process ask, one thing after the other. It is dropped when the
/// process is over.
pub trait Answers: Send {
    /// To the sender that is in it.
    fn answer(&mut self, ask: Ask);
}

type HearsPages = Box<dyn Fn(u64, ToApp) + Send + Sync>;

/// Of the app's process.
static PROCESSES: Mutex<Vec<Process>> = Mutex::new(Vec::new());
static KNOWN: Mutex<BTreeMap<(u8, Option<WebViewId>), ToPages>> = Mutex::new(BTreeMap::new());
static APP: OnceLock<HearsPages> = OnceLock::new();
static ANSWERS: OnceLock<fn(Arc<PageProcess>) -> Box<dyn Answers>> = OnceLock::new();
/// Of the process that has pages.
static PAGES: OnceLock<fn(ToPages)> = OnceLock::new();
static TO_APP: OnceLock<Mutex<GenericCallback<ToApp>>> = OnceLock::new();
static ASKS: OnceLock<Mutex<GenericSender<Ask>>> = OnceLock::new();

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// What stays true for the pages to come: only the last of each.
fn keep(news: &ToPages) {
    let mut known = lock(&KNOWN);
    match news {
        ToPages::Automated(webview, true) => {
            known.insert((0, Some(*webview)), news.clone());
        },
        ToPages::Automated(webview, false) => {
            known.remove(&(0, Some(*webview)));
        },
        ToPages::OnScreen(webview, _) => {
            known.insert((1, Some(*webview)), news.clone());
        },
        ToPages::Wanted(webview, _) => {
            known.insert((2, Some(*webview)), news.clone());
        },
        ToPages::NotificationChoices(_) => {
            known.insert((3, None), news.clone());
        },
        ToPages::CardDecodes(_) => {
            known.insert((4, None), news.clone());
        },
        ToPages::Closed(webview) => known.retain(|(_, of), _| *of != Some(*webview)),
        _ => {},
    }
}

/// The app tells all the pages.
pub fn tell_pages(news: ToPages) {
    // Held until all have it: one that begins now has it in what is known, and once.
    let mut processes = lock(&PROCESSES);
    keep(&news);
    processes.retain(|process| process.to.send(news.clone()).is_ok());
    drop(processes);
    if let Some(hear) = PAGES.get() {
        hear(news);
    }
}

/// The app tells the page process that has this number, as [`hear_pages`] heard it.
pub fn tell_process(number: u64, news: ToPages) {
    let processes = lock(&PROCESSES);
    if let Some(process) = processes.iter().find(|process| process.number == number) {
        let _ = process.to.send(news);
        return;
    }
    drop(processes);
    if number == 0 && let Some(hear) = PAGES.get() {
        hear(news);
    }
}

/// How the app hears the pages, and which process speaks: 0 when they are threads of its own.
pub fn hear_pages(hear: impl Fn(u64, ToApp) + Send + Sync + 'static) {
    let _ = APP.set(Box::new(hear));
}

/// How the app answers what pages [`ask`].
pub fn answer_with(make: fn(Arc<PageProcess>) -> Box<dyn Answers>) {
    let _ = ANSWERS.set(make);
}

/// The ends of a page process that is about to start. The app's stays here until the other is
/// gone.
pub fn begin(process: Arc<PageProcess>) -> PageEnd {
    let number = process.number();
    let (to, from_app) = generic_channel::channel().expect("a channel for a page process");
    let speaks = process.clone();
    let to_app = GenericCallback::new(move |said| {
        if let (Ok(said), Some(hear)) = (said, APP.get()) {
            if is_its_own(&speaks, &said) {
                hear(number, said);
            } else {
                warn!("A page spoke for another's: {said:?}");
            }
        }
    })
    .expect("a channel from a page process");
    let (asks, asked) = generic_channel::channel().expect("a channel for what pages ask");
    if let Some(make) = ANSWERS.get() {
        let mut answers = make(process);
        // Of its own: what one process asks for takes its time from no other.
        std::thread::Builder::new()
            .name(format!("Answers{number}"))
            .spawn(move || {
                while let Ok(ask) = asked.recv() {
                    answers.answer(ask);
                }
            })
            .expect("a thread to answer pages");
    }
    let mut processes = lock(&PROCESSES);
    processes.push(Process { number, to });
    PageEnd {
        known: lock(&KNOWN).values().cloned().collect(),
        from_app,
        to_app,
        asks,
    }
}

/// Whether pages of the process can have said it, by whom it names.
fn is_its_own(process: &PageProcess, said: &ToApp) -> bool {
    let origin = match said {
        ToApp::Arrived(_, origin, _) |
        ToApp::Notification(NotificationRequest::Ask { origin, .. }) |
        ToApp::Notification(NotificationRequest::Show(ShownNotification { origin, .. })) => origin,
        _ => return true,
    };
    // What is no address is nobody's.
    ServoUrl::parse(origin).map_or(true, |url| {
        !url.origin().is_tuple() || process.has(&url.origin())
    })
}

/// The page process has its end, before its first page.
pub fn join(end: PageEnd) {
    let _ = TO_APP.set(Mutex::new(end.to_app));
    let _ = ASKS.set(Mutex::new(end.asks));
    let hear = *PAGES.get().expect("pages that hear");
    end.known.into_iter().for_each(hear);
    std::thread::Builder::new()
        .name("FromApp".into())
        .spawn(move || {
            while let Ok(news) = end.from_app.recv() {
                hear(news);
            }
            // The app is over, however it ended: nobody is left to say so to the pages.
            varco_closed::end();
        })
        .expect("a thread to hear the app");
}

/// How the pages of this process hear the app.
pub fn hear_app(hear: fn(ToPages)) {
    if PAGES.set(hear).is_ok() {
        // They are threads of the app's, which has said something already.
        lock(&KNOWN).values().cloned().for_each(hear);
    }
}

/// A page asks the app for something that takes time.
pub fn ask(ask: Ask) {
    /// Of pages that are threads of the app's process.
    static HERE: OnceLock<Mutex<Box<dyn Answers>>> = OnceLock::new();
    if let Some(asks) = ASKS.get() {
        let _ = lock(asks).send(ask);
    } else if let Some(make) = ANSWERS.get() {
        lock(HERE.get_or_init(|| Mutex::new(make(PageProcess::app())))).answer(ask);
    }
}

/// A page asks the app, and waits for the answer: `None` when there is no app any more.
pub fn answer<T>(with: impl FnOnce(GenericSender<T>) -> Ask) -> Option<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    let (to, answer) = generic_channel::channel()?;
    ask(with(to));
    answer.recv().ok()
}

/// A page tells the app.
pub fn tell_app(said: ToApp) {
    if let Some(app) = TO_APP.get() {
        let _ = lock(app).send(said);
    } else if let Some(hear) = APP.get() {
        hear(0, said);
    }
}

/// The popup sandboxing flag set of the webviews that a sandboxed page opened, in the app's
/// process, where no page can change it. It stays with the window whatever page it goes to, and
/// whoever sends it there (no id comes twice, so nothing is taken out when one closes).
/// <https://html.spec.whatwg.org/multipage/#popup-sandboxing-flag-set>
static POPUPS: RwLock<BTreeMap<WebViewId, SandboxingFlagSet>> = RwLock::new(BTreeMap::new());

/// `webview` was opened by a page with these flags.
pub fn set_popup_sandbox(webview: WebViewId, flags: SandboxingFlagSet) {
    if !flags.is_empty() {
        open_in_sandbox(flags.bits(), || (webview, ()));
    }
}

/// The flags of every page of `webview`, whatever it is.
pub fn popup_sandbox(webview: WebViewId) -> SandboxingFlagSet {
    let popups = POPUPS.read().unwrap_or_else(|e| e.into_inner());
    popups.get(&webview).copied().unwrap_or_default()
}

/// A webview made by `open`, with these flags from its first page on: a page that comes
/// while it is being made waits for them.
pub fn open_in_sandbox<T>(flags: u32, open: impl FnOnce() -> (WebViewId, T)) -> T {
    let mut popups = POPUPS.write().unwrap_or_else(|e| e.into_inner());
    let (webview, made) = open();
    popups.insert(webview, SandboxingFlagSet::from_bits_retain(flags));
    made
}

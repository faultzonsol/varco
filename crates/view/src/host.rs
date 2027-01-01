//! The engine and the pages it draws: one engine for the whole app, started with the first
//! page.

use std::collections::HashMap;
use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::{App, Global, Subscription, WeakEntity};
use varco_api::{AskId, Command, DownloadState, Event, Incoming, TabId};

use crate::view::PageView;

/// Sends the engine a command.
pub type Commands = Box<dyn Fn(Command)>;
/// What the engine calls, from its own thread, for everything it has to say.
pub type Incomings = Box<dyn Fn(Incoming) + Send>;

type Start = Box<dyn FnOnce(Incomings) -> std::io::Result<Commands>>;

#[derive(Default)]
pub(crate) struct Host {
    start: Option<Start>,
    engine: Option<Commands>,
    /// Why it does not run any more: it can't start twice in a process.
    stopped: Option<String>,
    views: HashMap<TabId, WeakEntity<PageView>>,
    progress: Option<Rc<dyn Fn(DownloadProgress, &mut App)>>,
    next: TabId,
    _quit: Option<Subscription>,
}

impl Global for Host {}

/// How the engine starts, called when the first page opens. What it gives back is dropped
/// when the app quits.
pub fn set_engine(cx: &mut App, start: impl FnOnce(Incomings) -> std::io::Result<Commands> + 'static) {
    cx.default_global::<Host>().start = Some(Box::new(start));
    crate::dialog::bind(cx);
}

/// How far the download is that a [`PageEvent::Download`](crate::PageEvent::Download) began.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadProgress {
    pub id: AskId,
    pub received: u64,
    pub total: Option<u64>,
    pub state: DownloadState,
}

/// Who hears how the downloads go, whatever page began them: they go on when it closes.
pub fn on_download(cx: &mut App, hear: impl Fn(DownloadProgress, &mut App) + 'static) {
    cx.default_global::<Host>().progress = Some(Rc::new(hear));
}

/// Tell the engine something that is not for a page on screen: to stop a download whose page
/// is closed, to delete what the sites have stored. The engine starts for it if it has not.
pub fn send(command: Command, cx: &mut App) -> Result<(), String> {
    Host::ensure_started(cx)?;
    Host::send(command, cx);
    Ok(())
}

impl Host {
    pub fn register(view: WeakEntity<PageView>, cx: &mut App) -> TabId {
        let host = cx.default_global::<Host>();
        host.next += 1;
        host.views.insert(host.next, view);
        host.next
    }

    pub fn unregister(tab: TabId, cx: &mut App) {
        cx.default_global::<Host>().views.remove(&tab);
        Host::send(Command::Close { tab }, cx);
    }

    pub fn send(command: Command, cx: &mut App) {
        if let Some(send) = &cx.default_global::<Host>().engine {
            send(command);
        }
    }

    /// Start the engine if it is not running; `Err` says why it can't.
    pub fn ensure_started(cx: &mut App) -> Result<(), String> {
        let host = cx.default_global::<Host>();
        if host.engine.is_some() {
            return Ok(());
        }
        if let Some(why) = &host.stopped {
            return Err(why.clone());
        }
        let start = host.start.take().ok_or("No engine: call varco_view::set_engine first")?;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let engine = start(Box::new(move |incoming| {
            let _ = tx.unbounded_send(incoming);
        }))
        .map_err(|e| {
            let why = format!("The engine couldn’t start: {e}");
            cx.default_global::<Host>().stopped = Some(why.clone());
            why
        })?;
        // The engine writes cookies and storage as it goes away: before the process does.
        let quit = cx.on_app_quit(|cx| {
            drop(cx.default_global::<Host>().engine.take());
            async {}
        });
        let host = cx.default_global::<Host>();
        host.engine = Some(engine);
        host._quit = Some(quit);
        cx.spawn(async move |cx| {
            while let Some(incoming) = rx.next().await {
                cx.update(|cx| Host::dispatch(incoming, cx));
            }
        })
        .detach();
        Ok(())
    }

    fn dispatch(incoming: Incoming, cx: &mut App) {
        let view = |tab: TabId, cx: &mut App| cx.default_global::<Host>().views.get(&tab).and_then(WeakEntity::upgrade);
        match incoming {
            Incoming::Frame(frame) => {
                if let Some(view) = view(frame.tab, cx) {
                    view.update(cx, |view, cx| view.on_frame(frame, cx));
                }
            }
            Incoming::Event(Event::DownloadProgress { id, received, total, state, .. }) => {
                if let Some(hear) = cx.default_global::<Host>().progress.clone() {
                    hear(DownloadProgress { id, received, total, state }, cx);
                }
            }
            Incoming::Event(event) => {
                if let Some(view) = tab_of(&event).and_then(|tab| view(tab, cx)) {
                    let window = view.read(cx).window;
                    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.on_event(event, window, cx)));
                }
            }
            Incoming::Exited(why) => {
                let host = cx.default_global::<Host>();
                host.engine = None;
                host.stopped = Some(why.clone());
                let views: Vec<_> = host.views.values().filter_map(WeakEntity::upgrade).collect();
                for view in views {
                    view.update(cx, |view, cx| view.engine_stopped(why.clone(), cx));
                }
            }
        }
    }
}

fn tab_of(event: &Event) -> Option<TabId> {
    use Event::*;
    match event {
        Url { tab, .. } | Title { tab, .. } | Load { tab, .. } | History { tab, .. } | Cursor { tab, .. }
        | Crashed { tab, .. } | OpenTab { tab, .. } | Editing { tab, .. } | File { tab, .. } | Select { tab, .. }
        | Date { tab, .. } | Color { tab, .. } | Files { tab, .. } | Inspected { tab, .. } | Failed { tab, .. }
        | Icon { tab, .. } | Hover { tab, .. } | Security { tab, .. } | Found { tab, .. } | Fullscreen { tab, .. }
        | Audible { tab, .. } | Download { tab, .. } | Dialog { tab, .. }
        | Menu { tab, .. } | SignIn { tab, .. } | Certificate { tab, .. } | Permission { tab, .. } | NoPlayer { tab } | Closed { tab }
        | Evaluated { tab, .. } | NotifyAsk { tab, .. } | NotifyAskGone { tab, .. } | Notify { tab, .. }
        | NotifyClose { tab, .. } | Moves { tab, .. } => Some(*tab),
        // All by name: one that is forgotten never reaches its page.
        Ready { .. } | DownloadProgress { .. } => None,
    }
}

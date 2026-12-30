//! Varco Chat: a person's own Telegram conversations, in a native window.
#[cfg(feature = "demo")]
mod demo;
mod service;
mod signin;
mod storage;
#[cfg_attr(feature = "demo", allow(dead_code))]
mod telegram;
mod vault;
mod view;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use service::{Chat, Kind, Letter, Line, Parcel, Reply, Request, State, Step};
use signin::SignIn;
use varco_documents::choose::{Choice, choose};
use varco_ui::{notify, titlebar};
use vault::{Session, Vault};

const TITLE: &str = "Varco Chat";
/// Above every id Telegram gives.
const LEAVING: i64 = 1 << 40;
/// A caption is shorter than a message.
const CAPTION: usize = 1024;

type Inbox = varco_chat_core::Inbox<Chat, Line>;

#[derive(Clone, PartialEq, Eq)]
enum Page {
    /// Reading what the system keeps, then waiting for Telegram.
    Opening,
    /// Telegram did not answer.
    Unreachable,
    Key,
    Step(Step),
    Chats,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Account,
    Chat(PeerId),
    Line(i64),
}

#[derive(Clone, PartialEq, Eq)]
enum Ask {
    Delete(i64),
    SignOut,
    /// A link whose text says something else.
    Open(String),
}

struct Notice {
    text: SharedString,
    error: bool,
    file: Option<PathBuf>,
}

struct Leaving {
    peer: PeerRef,
    line: Line,
    parcel: Option<Parcel>,
}

struct ChatWindow {
    requests: async_channel::Sender<Request>,
    page: Page,
    vault: Vault,
    can_keep: bool,
    /// The session file of an earlier version, and what it held.
    earlier: Option<(PathBuf, Session)>,
    sign_in: SignIn,
    inbox: Inbox,
    listed: bool,
    unread_only: bool,
    search: Entity<InputState>,
    /// People and groups outside the list, for the words searched.
    found: (String, Vec<Chat>),
    list: UniformListScrollHandle,
    lines: ListState,
    write: Entity<TextareaState>,
    parcels: Vec<Parcel>,
    reply: Option<i64>,
    editing: Option<i64>,
    /// What was being written before a message was edited.
    aside: String,
    /// There are older lines on Telegram.
    more: bool,
    loading: bool,
    /// The first line not yet read when the conversation opened.
    news: Option<i64>,
    /// Lines that arrived while looking further up.
    below: usize,
    chosen: Option<i64>,
    /// The line an answer points at, being looked for among the older ones, and how many pages are left to look in.
    seek: Option<(i64, u8)>,
    uncovered: HashSet<i64>,
    leaving: Vec<Leaving>,
    next: i64,
    /// None while it is on its way, or when there is none to show.
    pictures: HashMap<(PeerId, i64), Option<Arc<Image>>>,
    faces: HashMap<PeerId, Option<Arc<Image>>>,
    looking: Option<(i64, Option<Arc<Image>>)>,
    typing: HashMap<PeerId, Instant>,
    said_typing: Option<Instant>,
    online: bool,
    menu: Option<(Menu, Point<Pixels>)>,
    question: Option<Ask>,
    help: bool,
    notice: Option<Notice>,
    notices: u64,
    quitting: bool,
    focus: FocusHandle,
    window: AnyWindowHandle,
}

/// Telegram sends its pictures as JPEG, and now and then as something else.
fn format(bytes: &[u8]) -> ImageFormat {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [b'R', b'I', b'F', b'F', ..] => ImageFormat::Webp,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        _ => ImageFormat::Jpeg,
    }
}

/// Whether the demo skips the sign-in. The real one never does.
fn known() -> bool {
    #[cfg(feature = "demo")]
    return demo::known();
    #[cfg(not(feature = "demo"))]
    false
}

fn start() -> (async_channel::Sender<Request>, async_channel::Receiver<Reply>) {
    #[cfg(feature = "demo")]
    return demo::start();
    #[cfg(not(feature = "demo"))]
    telegram::start()
}

impl ChatWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (requests, replies) = start();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(reply) = replies.recv().await {
                if this.update_in(cx, |this, window, cx| this.receive(reply, window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        // Messages arrive by themselves. This also finds out when the connection is gone, and when it is back.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |this, _| this.refresh()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe_in(&search, window, |this, search, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.list.scroll_to_item(0, ScrollStrategy::Top);
                let words = search.read(cx).value().trim().to_owned();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    let _ = this.update(cx, |this, cx| {
                        if words.chars().count() > 2 && this.search.read(cx).value().trim() == words && this.found.0 != words {
                            this.ask(Request::Find(words));
                        }
                    });
                })
                .detach();
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let (here, beyond) = this.shown(cx);
                if let Some(chat) = here.first().or(beyond.first()).cloned() {
                    this.open(chat, window, cx);
                }
            }
            _ => {}
        })
        .detach();
        let write = cx.new(|cx| TextareaState::new(window, cx).placeholder("Write a message").auto_grow(1, 9).submit_on_enter(true));
        cx.subscribe_in(&write, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
            InputEvent::Change => {
                this.say_typing(cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && this.page == Page::Chats {
                this.refresh();
                this.read(cx);
            }
        })
        .detach();
        let lines = ListState::new(0, ListAlignment::Bottom, px(600.));
        let view = cx.weak_entity();
        lines.set_scroll_handler(move |event, _, cx| {
            let (top, view) = (event.visible_range.start, view.clone());
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.scrolled(top, cx));
            });
        });
        let view = cx.entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |this, cx| this.may_close(cx)));
        let mut this = Self {
            requests,
            page: Page::Opening,
            vault: Vault::default(),
            can_keep: true,
            earlier: None,
            sign_in: SignIn::new(window, cx),
            inbox: Inbox::default(),
            listed: false,
            unread_only: false,
            search,
            found: Default::default(),
            list: UniformListScrollHandle::new(),
            lines,
            write,
            parcels: Vec::new(),
            reply: None,
            editing: None,
            aside: String::new(),
            more: false,
            loading: false,
            news: None,
            below: 0,
            chosen: None,
            seek: None,
            uncovered: HashSet::new(),
            leaving: Vec::new(),
            next: LEAVING,
            pictures: HashMap::new(),
            faces: HashMap::new(),
            looking: None,
            typing: HashMap::new(),
            said_typing: None,
            online: true,
            menu: None,
            question: None,
            help: false,
            notice: None,
            notices: 0,
            quitting: false,
            focus: cx.focus_handle(),
            window: window.window_handle(),
        };
        this.focus.focus(window, cx);
        this.begin(window, cx);
        this
    }

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let load = Vault::load(cx);
        let earlier = cx.background_executor().spawn(async {
            let file = storage::file()?;
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            let session = runtime.block_on(storage::read(&file))?;
            Some((file, session))
        });
        cx.spawn_in(window, async move |this, cx| {
            let ((vault, can_keep), earlier) = (load.await, earlier.await);
            let _ = this.update_in(cx, |this, window, cx| {
                (this.vault, this.can_keep, this.earlier) = (vault, can_keep, earlier);
                if this.vault.session.is_none() {
                    this.vault.session = this.earlier.as_ref().map(|(_, session)| session.clone());
                }
                if known() || (this.vault.api_id > 0 && !this.vault.api_hash.is_empty()) {
                    this.connect(window, cx);
                } else {
                    this.show(Page::Key, window, cx);
                }
            });
        })
        .detach();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Page::Opening, window, cx);
        self.ask(Request::Connect { api_id: self.vault.api_id, session: self.vault.session.clone() });
    }

    fn ask(&self, request: Request) {
        let _ = self.requests.try_send(request);
    }

    /// Keeps the way in where the system keeps secrets, and only then lets go of the file it was in before.
    fn keep(&mut self, cx: &mut Context<Self>) {
        let save = self.vault.save(cx);
        let earlier = self.vault.session.is_some().then(|| self.earlier.as_ref().map(|(file, _)| file.clone())).flatten();
        cx.spawn(async move |this, cx| {
            let kept = save.await;
            let _ = this.update(cx, |this, cx| {
                if kept && let Some(file) = earlier && storage::remove(&file).is_ok() {
                    this.earlier = None;
                }
                this.can_keep = kept;
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh(&mut self) {
        if self.page == Page::Chats {
            self.ask(Request::List);
        }
    }

    fn peer(&self) -> Option<PeerRef> {
        self.inbox.selected().map(|c| c.peer)
    }

    fn here(&self, peer: PeerId) -> bool {
        self.inbox.current == Some(peer)
    }

    fn line(&self, id: i64) -> Option<&Line> {
        self.at(id).map(|at| &self.inbox.messages[at])
    }

    fn at(&self, id: i64) -> Option<usize> {
        self.inbox.messages.binary_search_by_key(&id, |l| l.id).ok()
    }

    /// The conversations the list shows, and who else answers to the words searched.
    fn shown(&self, cx: &App) -> (Vec<Chat>, Vec<Chat>) {
        use varco_chat_core::Conversation as _;
        let words = self.search.read(cx).value().trim().to_owned();
        let here = self.inbox.chats.iter().filter(|c| c.matches(&words) && (!self.unread_only || c.unread > 0 || self.here(c.peer.id))).cloned().collect();
        let beyond = if words.is_empty() || self.found.0 != words {
            Vec::new()
        } else {
            self.found.1.iter().filter(|f| !self.inbox.chats.iter().any(|c| c.peer.id == f.peer.id)).cloned().collect()
        };
        (here, beyond)
    }

    fn open(&mut self, chat: Chat, window: &mut Window, cx: &mut Context<Self>) {
        let peer = chat.peer;
        self.menu = None;
        if !self.inbox.chats.iter().any(|c| c.peer.id == peer.id) {
            self.inbox.chats.push(chat.clone());
            self.inbox.raise(&peer.id);
        }
        // A message half edited is not a draft.
        let written = if self.editing.take().is_some() { std::mem::take(&mut self.aside) } else { self.write.read(cx).value().to_string() };
        if let Some(draft) = self.inbox.switch(peer.id, written) {
            self.write.update(cx, |w, cx| w.set_value(draft, window, cx));
            self.parcels.clear();
            self.uncovered.clear();
            (self.reply, self.chosen, self.seek, self.news, self.below, self.looking) = (None, None, None, None, 0, None);
            self.more = false;
            self.lines.reset(0);
            self.loading = true;
            self.ask(Request::Open(peer));
        }
        if chat.writable {
            self.write.update(cx, |w, cx| w.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn close_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = if self.editing.take().is_some() { std::mem::take(&mut self.aside) } else { self.write.read(cx).value().to_string() };
        self.inbox.save_draft(written);
        self.inbox.current = None;
        self.inbox.messages.clear();
        self.lines.reset(0);
        self.write.update(cx, |w, cx| w.set_value("", window, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (chats, _) = self.shown(cx);
        if chats.is_empty() {
            return;
        }
        let at = chats.iter().position(|c| self.here(c.peer.id));
        let to = at.map_or(0, |at| at.saturating_add_signed(by).min(chats.len() - 1));
        self.list.scroll_to_item(to, ScrollStrategy::Nearest);
        self.open(chats[to].clone(), window, cx);
    }

    /// Tells the other side its messages were seen, when they were.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.inbox.current.and_then(|id| self.inbox.chats.iter_mut().find(|c| c.peer.id == id)) else { return };
        if chat.unread > 0 && !self.loading {
            chat.unread = 0;
            let peer = chat.peer;
            self.ask(Request::Read(peer));
            cx.notify();
        }
    }

    fn scrolled(&mut self, top: usize, cx: &mut Context<Self>) {
        if self.lines.is_scrolled_to_end() == Some(true) && self.below > 0 {
            self.below = 0;
        }
        if top < 10 {
            self.older();
        }
        cx.notify();
    }

    fn older(&mut self) {
        if self.more && !self.loading && let (Some(peer), Some(first)) = (self.peer(), self.inbox.messages.first().filter(|l| l.id < LEAVING)) {
            self.loading = true;
            self.ask(Request::Older(peer, first.id));
        }
    }

    fn latest(&mut self, cx: &mut Context<Self>) {
        self.below = 0;
        self.lines.scroll_to_end();
        cx.notify();
    }

    /// Goes to the line an answer is about.
    fn go_to(&mut self, id: i64, cx: &mut Context<Self>) {
        match self.at(id) {
            Some(at) => {
                self.seek = None;
                self.chosen = Some(id);
                self.lines.scroll_to(ListOffset { item_ix: at.saturating_sub(2), offset_in_item: px(0.) });
            }
            None if self.more && self.seek.is_none_or(|(_, left)| left > 0) => {
                self.seek = Some((id, self.seek.map_or(10, |(_, left)| left - 1)));
                self.older();
            }
            None => {
                self.seek = None;
                self.say("That message is no longer here.", cx);
            }
        }
        cx.notify();
    }

    fn receive(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Step(step) => self.show(Page::Step(step), window, cx),
            Reply::Session(session) => {
                self.vault.session = Some(session);
                self.keep(cx);
            }
            Reply::SignedIn => {
                self.show(Page::Chats, window, cx);
                self.search.update(cx, |s, cx| s.focus(window, cx));
                self.ask(Request::List);
            }
            Reply::SignedOut => {
                self.vault.session = None;
                if let Some((file, _)) = self.earlier.take() {
                    let _ = storage::remove(&file);
                }
                self.keep(cx);
                self.forget(window, cx);
                self.connect(window, cx);
            }
            Reply::Chats(chats) => self.chats(chats, window, cx),
            Reply::History { peer, lines, older, more } if self.here(peer) => self.history(peer, lines, older, more, window, cx),
            Reply::History { .. } => {}
            Reply::Arrived(peer, line) => self.arrived(peer, line, window, cx),
            Reply::Changed(peer, line) => {
                if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) && chat.date == line.date {
                    chat.preview = line.listed(chat.kind);
                }
                if self.here(peer) && let Some(at) = self.at(line.id) {
                    self.inbox.messages[at] = line;
                    self.lines.remeasure_items(at..at + 1);
                }
            }
            Reply::Deleted(channel, ids) => {
                // Ids are one series over every conversation that is not a channel.
                let ours = self.inbox.current.is_some_and(|c| channel.map_or(c.kind() != PeerKind::Channel, |id| id == c));
                if ours {
                    for id in ids {
                        self.drop_line(id);
                    }
                }
                self.refresh();
            }
            Reply::Unread(peer, left) => {
                if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) {
                    chat.unread = left;
                }
            }
            Reply::Seen(peer, id) => {
                if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) {
                    chat.seen = chat.seen.max(id);
                }
            }
            Reply::Typing(peer) => {
                self.typing.insert(peer, Instant::now());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(6)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            Reply::Sent { peer, id, line } => {
                self.leaving.retain(|l| l.line.id != id);
                self.listed_last(peer, &line);
                if self.here(peer) {
                    // What was just sent as a picture is already on this computer.
                    if let Some(picture) = self.pictures.remove(&(peer, id)) {
                        self.pictures.insert((peer, line.id), picture);
                    }
                    self.drop_line(id);
                    self.put(line);
                }
                self.leave(cx);
            }
            Reply::NotSent { peer, id, why } => {
                if let Some(left) = self.leaving.iter_mut().find(|l| l.line.id == id) {
                    left.line.state = State::Failed;
                }
                if self.here(peer) && let Some(at) = self.at(id) {
                    self.inbox.messages[at].state = State::Failed;
                    self.lines.remeasure_items(at..at + 1);
                }
                self.quitting = false;
                self.fail(why);
            }
            Reply::Picture { peer, id, whole, bytes } => {
                let image = bytes.map(|b| Arc::new(Image::from_bytes(format(&b), b)));
                if !whole {
                    self.pictures.insert((peer, id), image);
                } else if let Some((looking, shown)) = &mut self.looking && *looking == id && self.inbox.current == Some(peer) {
                    if image.is_none() {
                        self.looking = None;
                        self.fail("The picture could not be opened.");
                    } else {
                        *shown = image;
                    }
                }
            }
            Reply::Saved(Some(path)) => {
                self.say(format!("{} is in Downloads.", path.file_name().unwrap_or_default().to_string_lossy()), cx);
                if let Some(notice) = &mut self.notice {
                    notice.file = Some(path);
                }
            }
            Reply::Saved(None) => self.fail("The file could not be saved in Downloads."),
            Reply::Face(peer, bytes) => {
                self.faces.insert(peer, Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes))));
            }
            Reply::Found(words, chats) => self.found = (words, chats),
            Reply::Online(online) => {
                self.online = online;
                self.listed |= !online && !self.inbox.chats.is_empty();
            }
            Reply::Failed(why) => {
                self.loading = false;
                match &self.page {
                    Page::Opening if self.vault.api_id > 0 && !why.contains("API ID") => {
                        self.show(Page::Unreachable, window, cx);
                        self.sign_in.error = Some(why);
                    }
                    Page::Chats => self.fail(why),
                    Page::Opening => {
                        self.show(Page::Key, window, cx);
                        self.sign_in.error = Some(why);
                    }
                    _ => {
                        self.sign_in.busy = false;
                        self.sign_in.error = Some(why);
                    }
                }
            }
        }
        cx.notify();
    }

    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inbox = Inbox::default();
        self.lines.reset(0);
        self.pictures.clear();
        self.faces.clear();
        self.leaving.clear();
        self.parcels.clear();
        self.found = Default::default();
        self.listed = false;
        (self.menu, self.question, self.notice, self.looking, self.editing, self.reply) = (None, None, None, None, None, None);
        self.write.update(cx, |w, cx| w.set_value("", window, cx));
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
    }

    fn chats(&mut self, mut chats: Vec<Chat>, window: &mut Window, cx: &mut Context<Self>) {
        self.listed = true;
        // One opened from a search may be further down than the list goes, or not have a message yet.
        if let Some(open) = self.inbox.selected() && !chats.iter().any(|c| c.peer.id == open.peer.id) {
            chats.insert(0, open.clone());
        }
        if let Some(chat) = chats.iter_mut().find(|c| self.inbox.current == Some(c.peer.id)) && window.is_window_active() {
            chat.unread = 0;
        }
        self.inbox.set_chats(chats, String::new());
        cx.notify();
    }

    fn history(&mut self, peer: PeerId, lines: Vec<Line>, older: bool, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = false;
        self.more = more;
        if older {
            let added = self.inbox.put_older(lines);
            self.lines.splice(0..0, added);
            // The heading of the day moves up with the first line.
            if self.inbox.messages.len() > added {
                self.lines.remeasure_items(added..added + 1);
            }
            if let Some((id, _)) = self.seek {
                self.go_to(id, cx);
            }
            return;
        }
        let unread = self.inbox.selected().map_or(0, |c| c.unread.max(0) as usize);
        let theirs: Vec<i64> = lines.iter().filter(|l| !l.mine).map(|l| l.id).collect();
        self.news = (unread > 0).then(|| theirs.get(theirs.len().saturating_sub(unread)).copied()).flatten();
        let last = lines.last().cloned();
        self.inbox.set_history(peer, lines, false);
        if let Some(last) = last {
            self.listed_last(peer, &last);
        }
        let waiting = self.leaving.iter().filter(|l| l.peer.id == peer).map(|l| l.line.clone());
        self.inbox.messages.extend(waiting);
        self.lines.reset(self.inbox.messages.len());
        // With more news than fit, the first of them is where to start.
        if unread > 8 && let Some(at) = self.news.and_then(|id| self.at(id)) {
            self.lines.scroll_to(ListOffset { item_ix: at.saturating_sub(1), offset_in_item: px(0.) });
        }
        if window.is_window_active() {
            self.read(cx);
        }
    }

    fn listed_last(&mut self, peer: PeerId, line: &Line) {
        if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) && line.date >= chat.date {
            chat.preview = line.listed(chat.kind);
            chat.date = line.date;
            self.inbox.raise(&peer);
        }
    }

    fn put(&mut self, line: Line) {
        let (at, new) = self.inbox.put(line);
        if new {
            self.lines.splice(at..at, 1);
        }
        // The line after it may lose its heading or its author.
        self.lines.remeasure_items(at..(at + 2).min(self.inbox.messages.len()));
    }

    fn drop_line(&mut self, id: i64) {
        if let Some(at) = self.at(id) {
            self.inbox.messages.remove(at);
            self.lines.splice(at..at + 1, 0);
            if at < self.inbox.messages.len() {
                self.lines.remeasure_items(at..at + 1);
            }
            for open in [&mut self.reply, &mut self.chosen] {
                if *open == Some(id) {
                    *open = None;
                }
            }
        }
    }

    fn arrived(&mut self, peer: PeerId, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        self.typing.remove(&peer);
        let looking = self.here(peer) && window.is_window_active();
        let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) else {
            // Someone new, whose name comes with the list.
            return self.refresh();
        };
        if !line.mine {
            chat.unread += 1;
            if !looking && !chat.muted && !self.vault.silent {
                notify::show("varco-chat", "Chat", &chat.name, &line.listed(chat.kind));
            }
        }
        self.listed_last(peer, &line);
        if self.here(peer) {
            let ending = self.lines.is_scrolled_to_end() != Some(false);
            // The answer to one's own message can come after the news of it.
            if line.mine && let Some(id) = self.leaving.iter().find(|l| l.peer.id == peer && l.line.text == line.text && l.line.state == State::Leaving).map(|l| l.line.id) {
                self.drop_line(id);
            }
            self.below += usize::from(!ending && !line.mine);
            self.put(line);
            if looking {
                self.read(cx);
            }
        }
    }

    fn say_typing(&mut self, cx: &mut Context<Self>) {
        let empty = self.write.read(cx).value().trim().is_empty();
        let recent = self.said_typing.is_some_and(|t| t.elapsed() < Duration::from_secs(5));
        if let Some(chat) = self.inbox.selected() && !empty && !recent && self.editing.is_none() && matches!(chat.kind, Kind::Person | Kind::Group) {
            let peer = chat.peer;
            self.said_typing = Some(Instant::now());
            self.ask(Request::Typing(peer));
        }
    }

    fn is_typing(&self, peer: PeerId) -> bool {
        self.typing.get(&peer).is_some_and(|t| t.elapsed() < Duration::from_secs(6))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.inbox.selected().filter(|c| c.writable).cloned() else { return };
        let text = self.write.read(cx).value().trim().to_owned();
        if !varco_chat_core::fits(&text) {
            return self.fail(format!("This message is too long: Telegram takes {} letters at a time.", varco_chat_core::MAX_TEXT));
        }
        if let Some(id) = self.editing {
            let Some(line) = self.line(id) else { return self.stop_editing(window, cx) };
            if text.is_empty() && line.media.is_none() {
                self.question = Some(Ask::Delete(id));
                return cx.notify();
            }
            if text != line.text {
                self.ask(Request::Edit { peer: chat.peer, id, text });
            }
            return self.stop_editing(window, cx);
        }
        if text.is_empty() && self.parcels.is_empty() {
            return;
        }
        let reply = self.reply.take();
        let mut parcels = std::mem::take(&mut self.parcels).into_iter();
        let caption = text.encode_utf16().count() <= CAPTION;
        if !text.is_empty() {
            let first = if caption { parcels.next() } else { None };
            self.dispatch(chat.peer, text, reply, first);
        }
        for parcel in parcels {
            self.dispatch(chat.peer, String::new(), reply, Some(parcel));
        }
        self.write.update(cx, |w, cx| w.set_value("", window, cx));
        self.said_typing = None;
        self.news = None;
        self.latest(cx);
    }

    fn dispatch(&mut self, peer: PeerRef, text: String, reply: Option<i64>, parcel: Option<Parcel>) {
        self.next += 1;
        let id = self.next;
        let media = parcel.as_ref().map(|p| match p {
            Parcel::Picture(image) => {
                self.pictures.insert((peer.id, id), Some(image.clone()));
                service::Media::Picture { width: 4, height: 3 }
            }
            Parcel::File(path) => service::Media::File { name: p.name(), size: path.metadata().map_or(0, |m| m.len() as usize) },
        });
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let line = Line {
            id,
            mine: true,
            author: String::new(),
            text: text.clone(),
            marks: Vec::new(),
            date: now,
            edited: false,
            reply,
            forwarded: None,
            media,
            event: false,
            state: State::Leaving,
        };
        self.leaving.push(Leaving { peer, line: line.clone(), parcel: parcel.clone() });
        self.put(line);
        self.ask(Request::Send(Letter { peer, id, text, reply, parcel }));
    }

    fn send_again(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(at) = self.leaving.iter().position(|l| l.line.id == id) else { return };
        let Leaving { peer, line, parcel } = self.leaving.remove(at);
        self.drop_line(id);
        self.notice = None;
        self.dispatch(peer, line.text, line.reply, parcel);
        self.latest(cx);
    }

    fn give_up(&mut self, id: i64) {
        self.leaving.retain(|l| l.line.id != id);
        self.drop_line(id);
        self.notice = None;
    }

    fn answer(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.inbox.selected().is_some_and(|c| c.writable) && self.line(id).is_some_and(|l| l.state == State::Sent && !l.event) {
            if self.editing.is_some() {
                self.stop_editing(window, cx);
            }
            self.reply = Some(id);
            self.write.update(cx, |w, cx| w.focus(window, cx));
            cx.notify();
        }
    }

    fn can_edit(&self, line: &Line) -> bool {
        line.mine && !line.event && line.state == State::Sent && line.forwarded.is_none() && self.inbox.selected().is_some_and(|c| c.writable)
    }

    fn edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.line(id).filter(|l| self.can_edit(l)).map(|l| l.text.clone()) else { return };
        if self.editing.is_none() {
            self.aside = self.write.read(cx).value().to_string();
        }
        self.editing = Some(id);
        self.reply = None;
        self.write.update(cx, |w, cx| {
            w.set_value(text, window, cx);
            w.focus(window, cx);
        });
        cx.notify();
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        let aside = std::mem::take(&mut self.aside);
        self.write.update(cx, |w, cx| w.set_value(aside, window, cx));
        cx.notify();
    }

    fn copy(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(line) = self.line(id).filter(|l| !l.text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(line.text.clone()));
            self.say("Copied.", cx);
        }
    }

    fn save(&mut self, id: i64, cx: &mut Context<Self>) {
        if let (Some(peer), Some(line)) = (self.peer(), self.line(id)) && line.state == State::Sent && matches!(line.media, Some(service::Media::File { .. } | service::Media::Picture { .. })) {
            self.ask(Request::Save(peer, id));
            self.say("Saving…", cx);
        }
    }

    fn look(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(peer) = self.peer() else { return };
        if id < LEAVING {
            self.looking = Some((id, None));
            self.ask(Request::Picture { peer, id, whole: true });
        }
        cx.notify();
    }

    /// The picture before or after the one being looked at.
    fn beside(&self, by: isize) -> Option<i64> {
        let (id, _) = self.looking.as_ref()?;
        let pictures: Vec<i64> = self.inbox.messages.iter().filter(|l| l.id < LEAVING && matches!(l.media, Some(service::Media::Picture { .. }))).map(|l| l.id).collect();
        pictures.get(pictures.iter().position(|p| p == id)?.checked_add_signed(by)?).copied()
    }

    fn look_beside(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(to) = self.beside(by) {
            self.look(to, cx);
        }
    }

    /// What a chosen line is for: its picture, or its file.
    fn enter(&mut self, id: i64, cx: &mut Context<Self>) {
        match self.line(id).and_then(|l| l.media.clone()) {
            Some(service::Media::Picture { .. }) => self.look(id, cx),
            Some(service::Media::File { .. }) => self.save(id, cx),
            _ => {}
        }
    }

    fn choose(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.inbox.messages.len();
        if count == 0 {
            return;
        }
        let at = match self.chosen.and_then(|id| self.at(id)) {
            Some(at) if by > 0 && at + 1 == count => {
                self.chosen = None;
                return self.latest(cx);
            }
            Some(at) => at.saturating_add_signed(by).min(count - 1),
            None => count - 1,
        };
        self.chosen = Some(self.inbox.messages[at].id);
        self.lines.scroll_to_reveal_item(at);
        if at < 10 {
            self.older();
        }
        cx.notify();
    }

    fn attach(&mut self, parcels: Vec<Parcel>, window: &mut Window, cx: &mut Context<Self>) {
        if self.inbox.selected().is_none_or(|c| !c.writable) || self.editing.is_some() {
            return;
        }
        for parcel in parcels {
            if let Parcel::File(path) = &parcel && path.is_dir() {
                self.fail("A folder cannot be sent. Make an archive of it first.");
                continue;
            }
            self.parcels.push(parcel);
        }
        self.write.update(cx, |w, cx| w.focus(window, cx));
        cx.notify();
    }

    /// Whether what was copied is something to send and not words.
    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let parcels: Vec<Parcel> = item
            .entries()
            .iter()
            .flat_map(|entry| match entry {
                ClipboardEntry::Image(image) => vec![Parcel::Picture(Arc::new(image.clone()))],
                ClipboardEntry::ExternalPaths(paths) => paths.paths().iter().cloned().map(Parcel::File).collect(),
                ClipboardEntry::String(_) => Vec::new(),
            })
            .collect();
        let any = !parcels.is_empty();
        self.attach(parcels, window, cx);
        any
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inbox.selected().is_none_or(|c| !c.writable) || self.editing.is_some() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = cx.background_executor().spawn(async { choose(Choice::Files, None) }).await;
            // Without Varco Files, the window of the desktop this runs on.
            if answer.is_err() && let Ok(ask) = cx.update(|_, cx| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) })) && let Ok(Ok(paths)) = ask.await {
                answer = Ok(paths.unwrap_or_default());
            }
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(files) => this.attach(files.into_iter().map(Parcel::File).collect(), window, cx),
                    Err(_) => this.fail("No window to choose files could be opened. Drop them on the conversation instead."),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn follow(&mut self, url: &str, disguised: bool, cx: &mut Context<Self>) {
        let plain = ["https://", "http://", "mailto:"].iter().any(|s| url.to_lowercase().starts_with(s));
        if !plain {
            self.fail("This link does not open a web page.");
        } else if disguised {
            self.question = Some(Ask::Open(url.to_owned()));
        } else {
            cx.open_url(url);
        }
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.question.take() {
            Some(Ask::Delete(id)) => {
                if self.editing == Some(id) {
                    self.stop_editing(window, cx);
                }
                if let Some(peer) = self.peer() {
                    self.ask(Request::Delete(peer, id));
                }
            }
            Some(Ask::SignOut) => {
                self.say("Signing out…", cx);
                self.ask(Request::SignOut);
            }
            Some(Ask::Open(url)) => cx.open_url(&url),
            None => {}
        }
        cx.notify();
    }

    fn set_muted(&mut self, peer: PeerId) {
        if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) {
            chat.muted = !chat.muted;
            let request = Request::Mute(chat.peer, chat.muted);
            self.ask(request);
        }
    }

    fn set_pinned(&mut self, peer: PeerId) {
        if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) {
            chat.pinned = !chat.pinned;
            let request = Request::Pin(chat.peer, chat.pinned);
            self.ask(request);
            self.inbox.chats.sort_by_key(|c| (!c.pinned, std::cmp::Reverse(c.date)));
        }
    }

    fn set_read(&mut self, peer: PeerId) {
        if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) {
            chat.unread = 0;
            let request = Request::Read(chat.peer);
            self.ask(request);
        }
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice { text: text.into(), error: false, file: None });
        self.notices += 1;
        let number = self.notices;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notices == number && this.notice.as_ref().is_some_and(|n| !n.error) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Stays until it is read.
    fn fail(&mut self, why: impl Into<SharedString>) {
        self.notice = Some(Notice { text: why.into(), error: true, file: None });
    }

    /// A message on its way holds the window until it is sent. Closing again does not wait.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let waiting = self.leaving.iter().any(|l| l.line.state == State::Leaving);
        if !waiting || self.quitting {
            return true;
        }
        self.quitting = true;
        self.say("Sending what is left. Close again to leave now.", cx);
        false
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.quitting && !self.leaving.iter().any(|l| l.line.state == State::Leaving) {
            let window = self.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        if self.page != Page::Chats {
            return;
        }
        if self.question.is_some() || self.menu.is_some() || self.help || self.looking.is_some() {
            match key {
                "escape" => (self.question, self.menu, self.help, self.looking) = (None, None, false, None),
                "enter" if self.question.is_some() => self.confirm(window, cx),
                "left" => self.look_beside(-1, cx),
                "right" => self.look_beside(1, cx),
                "s" if let (true, Some((id, _))) = (ctrl, &self.looking) => {
                    let id = *id;
                    self.save(id, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        let typed = self.write.read(cx).value().to_string();
        let writing = self.write.read(cx).focus_handle(cx).is_focused(window);
        let searching = self.search.read(cx).focus_handle(cx).is_focused(window);
        match key {
            "k" | "f" if ctrl => self.search.update(cx, |s, cx| s.focus(window, cx)),
            "o" if ctrl => self.pick(window, cx),
            "down" if m.alt => self.step(1, window, cx),
            "up" if m.alt => self.step(-1, window, cx),
            "down" if searching => self.step(1, window, cx),
            "up" if ctrl => self.choose(-1, cx),
            "down" if ctrl => self.choose(1, cx),
            "end" if ctrl => self.latest(cx),
            "/" if ctrl => self.help = true,
            "r" if ctrl && let Some(id) = self.chosen => self.answer(id, window, cx),
            "e" if ctrl && let Some(id) = self.chosen => self.edit(id, window, cx),
            "c" if ctrl && m.shift && let Some(id) = self.chosen => self.copy(id, cx),
            "enter" if ctrl && let Some(id) = self.chosen => self.enter(id, cx),
            "delete" if ctrl && let Some(id) = self.chosen => {
                if self.line(id).is_some_and(|l| l.state == State::Sent && !l.event) {
                    self.question = Some(Ask::Delete(id));
                }
            }
            // In an empty field there is nothing above: the last message is what one wants to correct.
            "up" if writing && typed.is_empty() && self.editing.is_none() => {
                let last = self.inbox.messages.iter().rev().find(|l| self.can_edit(l) && !l.text.is_empty()).map(|l| l.id);
                match last {
                    Some(id) => self.edit(id, window, cx),
                    None => return,
                }
            }
            "escape" if self.editing.is_some() => self.stop_editing(window, cx),
            "escape" if self.reply.is_some() => self.reply = None,
            "escape" if self.chosen.is_some() => self.chosen = None,
            "escape" if searching && !self.search.read(cx).value().is_empty() => self.search.update(cx, |s, cx| s.set_value("", window, cx)),
            "escape" if self.inbox.current.is_some() => self.close_chat(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-chat".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1020.), px(720.)), cx))),
            window_min_size: Some(size(px(380.), px(420.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                ChatWindow::new(window, cx)
            })
        })
        .expect("open chat");
        cx.activate(true);
    });
}

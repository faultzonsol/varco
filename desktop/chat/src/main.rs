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
use service::{Chat, Kind, Letter, Line, Parcel, Part, Reaction, Reply, Request, State, Step};
use signin::SignIn;
use varco_documents::choose::{Choice, choose, landed};
use varco_ui::{controls::FOOT, notify, titlebar};
use vault::{Session, Vault};

const TITLE: &str = "Chat";
/// Above every id Telegram gives.
const LEAVING: i64 = 1 << 40;
/// A caption is shorter than a message.
const CAPTION: usize = 1024;
/// Where a conversation takes them all. Telegram has more, these are the ones people use.
const REACTIONS: [&str; 12] = ["👍", "❤", "🔥", "🥰", "👏", "😁", "🎉", "🤔", "😱", "😢", "🙏", "👎"];
/// Reactions in a row of the ones to choose from.
const ACROSS: usize = 6;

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

#[derive(Clone, PartialEq, Eq)]
enum Ask {
    Delete(i64),
    SignOut,
    /// A link whose text says something else.
    Open(String),
    /// To close with something not sent, to these people.
    Close(String),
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

/// Words looked for in the open conversation.
#[derive(Default)]
struct Finding {
    words: String,
    /// The lines that have them, from the newest, as far as Telegram has told.
    ids: Vec<i64>,
    at: usize,
    total: usize,
    busy: bool,
}

struct ChatWindow {
    title: String,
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
    /// The files to send in the conversations that are not open.
    apart: HashMap<PeerId, Vec<Parcel>>,
    reply: Option<i64>,
    editing: Option<i64>,
    /// What was being written before a message was edited.
    aside: String,
    /// There are older lines on Telegram.
    more: bool,
    /// There are newer ones: this is a place in the past, not the end.
    newer: bool,
    loading: bool,
    /// The first line in sight.
    top: usize,
    /// The first line not yet read when the conversation opened.
    news: Option<i64>,
    /// Lines that arrived while looking further up.
    below: usize,
    chosen: Option<i64>,
    /// The reactions this conversation takes, when it does not take them all.
    taken: Option<Vec<String>>,
    /// The line to react to, with the reactions open beside it, and the one the keys are on.
    reacting: Option<(i64, Point<Pixels>)>,
    pointed: usize,
    find: Entity<InputState>,
    finding: Option<Finding>,
    to: Entity<InputState>,
    /// The line to forward, and the conversation the keys are on: the list moves when someone writes.
    forwarding: Option<(i64, Option<PeerId>)>,
    targets: ScrollHandle,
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
    /// The search is open, in place of the title of the list.
    searching: bool,
    /// The list and the conversation take turns.
    alone: bool,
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

/// Some looks at the reactions of a line leave out which are one's own: they stay as they were.
fn own(before: &[Reaction], now: &mut [Reaction]) {
    if !now.iter().any(|r| r.mine) && let Some(mine) = before.iter().find(|r| r.mine) && let Some(same) = now.iter_mut().find(|r| r.emoji == mine.emoji) {
        same.mine = true;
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
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this conversation"));
        cx.subscribe(&find, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.spawn(async move |this, cx| {
                    let words = this.update(cx, |this, cx| this.find.read(cx).value().to_string());
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = this.update(cx, |this, cx| {
                        if words.is_ok_and(|w| this.find.read(cx).value() == *w) {
                            this.look_for(cx);
                        }
                    });
                })
                .detach();
            }
        })
        .detach();
        let to = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&to, |this, _, event: &InputEvent, cx| {
            if let (InputEvent::Change, Some((id, _))) = (event, this.forwarding) {
                this.forwarding = Some((id, this.targets(cx).first().map(|c| c.peer.id)));
                this.targets.scroll_to_item(0);
                cx.notify();
            }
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
            let (seen, view) = (event.visible_range.clone(), view.clone());
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.scrolled(seen, cx));
            });
        });
        let view = cx.entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |this, cx| this.may_close(cx)));
        let mut this = Self {
            title: TITLE.into(),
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
            apart: HashMap::new(),
            reply: None,
            editing: None,
            aside: String::new(),
            more: false,
            newer: false,
            loading: false,
            top: 0,
            news: None,
            below: 0,
            chosen: None,
            taken: None,
            reacting: None,
            pointed: 0,
            find,
            finding: None,
            to,
            forwarding: None,
            targets: ScrollHandle::new(),
            uncovered: HashSet::new(),
            leaving: Vec::new(),
            next: LEAVING,
            pictures: HashMap::new(),
            faces: HashMap::new(),
            looking: None,
            typing: HashMap::new(),
            said_typing: None,
            online: true,
            searching: false,
            alone: false,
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
    fn keep(&mut self, change: impl Fn(&mut Vault) + 'static, cx: &mut Context<Self>) {
        change(&mut self.vault);
        let session = self.vault.session.clone();
        let earlier = self.earlier.as_ref().map(|(file, _)| file.clone());
        let save = Vault::change(change, cx);
        cx.spawn(async move |this, cx| {
            let kept = save.await;
            let _ = this.update(cx, |this, cx| {
                if session.is_some() && kept.as_ref().is_some_and(|k| k.session == session) && let Some(file) = earlier && storage::remove(&file).is_ok() {
                    this.earlier = None;
                }
                this.can_keep = kept.is_some();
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
        self.reacting = None;
        if self.searching {
            self.searching = false;
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if !self.inbox.chats.iter().any(|c| c.peer.id == peer.id) {
            self.inbox.chats.push(chat.clone());
            self.inbox.raise(&peer.id);
        }
        // A message half edited is not a draft.
        let written = if self.editing.take().is_some() { std::mem::take(&mut self.aside) } else { self.write.read(cx).value().to_string() };
        self.set_apart();
        if let Some(draft) = self.inbox.switch(peer.id, written) {
            self.write.update(cx, |w, cx| w.set_value(draft, window, cx));
            self.uncovered.clear();
            (self.reply, self.chosen, self.news, self.below, self.looking) = (None, None, None, 0, None);
            (self.more, self.newer, self.taken, self.finding) = (false, false, None, None);
            self.lines.reset(0);
            self.loading = true;
            self.ask(Request::Open(peer));
        }
        self.parcels = self.apart.remove(&peer.id).unwrap_or_default();
        if chat.writable {
            self.write.update(cx, |w, cx| w.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The files to send stay with their conversation, as what is written does.
    fn set_apart(&mut self) {
        let parcels = std::mem::take(&mut self.parcels);
        if let Some(peer) = self.inbox.current && !parcels.is_empty() {
            self.apart.insert(peer, parcels);
        }
    }

    fn close_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = if self.editing.take().is_some() { std::mem::take(&mut self.aside) } else { self.write.read(cx).value().to_string() };
        self.inbox.save_draft(written);
        self.set_apart();
        self.inbox.current = None;
        self.inbox.messages.clear();
        self.finding = None;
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
        if chat.unread > 0 && !self.loading && !self.newer {
            chat.unread = 0;
            let peer = chat.peer;
            self.ask(Request::Read(peer));
            cx.notify();
        }
    }

    fn scrolled(&mut self, seen: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.top = seen.start;
        if self.lines.is_scrolled_to_end() == Some(true) && self.below > 0 && !self.newer {
            self.below = 0;
        }
        if self.newer && !self.loading && seen.end + 10 > self.inbox.messages.len() {
            if let (Some(peer), Some(last)) = (self.peer(), self.inbox.messages.last()) {
                self.loading = true;
                self.ask(Request::Newer(peer, last.id));
            }
        } else if seen.start < 10 {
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
        if self.newer && let Some(peer) = self.peer() {
            self.loading = true;
            self.ask(Request::Open(peer));
        } else {
            self.lines.scroll_to_end();
        }
        cx.notify();
    }

    /// Goes to a line, with what is around it when it is far from the ones here.
    fn go_to(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(at) = self.at(id) {
            self.chosen = Some(id);
            self.top = at.saturating_sub(2);
            self.lines.scroll_to(ListOffset { item_ix: self.top, offset_in_item: px(0.) });
            if at < 10 {
                self.older();
            }
        } else if let Some(peer) = self.peer() {
            self.loading = true;
            self.ask(Request::Around(peer, id));
        }
        cx.notify();
    }

    /// Of a conversation, by its name. It has to be in sight: where there is one pane, the open one makes room.
    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.alone && self.inbox.current.is_some() {
            self.close_chat(window, cx);
        }
        self.searching = true;
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        if self.inbox.selected().is_some_and(|c| c.writable) {
            self.write.update(cx, |w, cx| w.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn start_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding.is_none() && self.inbox.current.is_some() {
            self.finding = Some(Finding::default());
            self.find.update(cx, |f, cx| f.set_value("", window, cx));
        }
        self.find.update(cx, |f, cx| f.focus(window, cx));
        cx.notify();
    }

    fn stop_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = None;
        if self.inbox.selected().is_some_and(|c| c.writable) {
            self.write.update(cx, |w, cx| w.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn look_for(&mut self, cx: &mut Context<Self>) {
        let words = self.find.read(cx).value().trim().to_owned();
        let (Some(peer), Some(finding)) = (self.peer(), &mut self.finding) else { return };
        if finding.words != words {
            *finding = Finding { busy: !words.is_empty(), words: words.clone(), ..Default::default() };
            if !words.is_empty() {
                self.ask(Request::Search { peer, words, before: None });
            }
            cx.notify();
        }
    }

    /// To the one found before this, or after it.
    fn look_on(&mut self, older: bool, cx: &mut Context<Self>) {
        self.look_for(cx);
        let (Some(peer), Some(finding)) = (self.peer(), &mut self.finding) else { return };
        let to = if older { finding.at + 1 } else { finding.at.wrapping_sub(1) };
        if let Some(&id) = finding.ids.get(to) {
            finding.at = to;
            self.go_to(id, cx);
        } else if older && !finding.busy && finding.ids.len() < finding.total {
            finding.busy = true;
            let request = Request::Search { peer, words: finding.words.clone(), before: finding.ids.last().copied() };
            self.ask(request);
        }
        cx.notify();
    }

    fn can_react(&self, line: &Line) -> bool {
        line.state == State::Sent && !line.event && self.taken.as_ref().is_none_or(|t| !t.is_empty()) && self.inbox.selected().is_some_and(|c| c.kind != Kind::Saved)
    }

    fn reactions(&self) -> Vec<String> {
        match &self.taken {
            Some(some) => some.iter().take(4 * ACROSS).cloned().collect(),
            None => REACTIONS.map(str::to_owned).into(),
        }
    }

    /// Opens the reactions beside the line the keys chose.
    fn point(&mut self, id: i64) {
        if let Some(at) = self.at(id).filter(|_| self.line(id).is_some_and(|l| self.can_react(l))) {
            // At the end of the list the places of the lines are not told.
            let all = self.lines.viewport_bounds();
            let place = self.lines.bounds_for_item(at).map_or(all.bottom() - px(160.), |b| b.center().y);
            let own = self.line(id).is_some_and(|l| l.mine);
            let place = point(if own { all.right() - px(300.) } else { all.left() + px(40.) }, place);
            self.pointed = 0;
            self.reacting = Some((id, place));
        }
    }

    fn react(&mut self, id: i64, emoji: &str) {
        if let (Some(peer), Some(at)) = (self.peer(), self.at(id)) && self.inbox.messages[at].state == State::Sent {
            let emoji = service::react(&mut self.inbox.messages[at].reactions, emoji);
            self.lines.remeasure_items(at..at + 1);
            self.ask(Request::React { peer, id, emoji });
        }
    }

    fn start_forwarding(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.line(id).is_some_and(|l| l.state == State::Sent && !l.event && !l.held) {
            self.to.update(cx, |t, cx| {
                t.set_value("", window, cx);
                t.focus(window, cx);
            });
            self.forwarding = Some((id, self.targets(cx).first().map(|c| c.peer.id)));
            self.targets.scroll_to_item(0);
            cx.notify();
        }
    }

    /// Where a message can be forwarded, by the words written.
    fn targets(&self, cx: &App) -> Vec<Chat> {
        use varco_chat_core::Conversation as _;
        let words = self.to.read(cx).value().trim().to_owned();
        self.inbox.chats.iter().filter(|c| c.writable && c.matches(&words)).cloned().collect()
    }

    fn forward(&mut self, to: PeerRef, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some((id, _)), Some(from)) = (self.forwarding.take(), self.peer()) {
            self.ask(Request::Forward { from, id, to });
        }
        self.write.update(cx, |w, cx| w.focus(window, cx));
        cx.notify();
    }

    fn receive(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Step(step) => self.show(Page::Step(step), window, cx),
            Reply::Session(session) => {
                let (id, hash) = (self.vault.api_id, self.vault.api_hash.clone());
                self.keep(move |vault| (vault.api_id, vault.api_hash, vault.session) = (id, hash.clone(), Some(session.clone())), cx);
            }
            Reply::SignedIn => {
                self.show(Page::Chats, window, cx);
                self.focus.focus(window, cx);
                self.ask(Request::List);
            }
            Reply::SignedOut => {
                let gone = self.vault.session.clone();
                if let Some((file, _)) = self.earlier.take() {
                    let _ = storage::remove(&file);
                }
                // Not the one another window may have signed in with since.
                self.keep(move |vault| vault.session = vault.session.take().filter(|s| gone.as_ref().is_some_and(|g| !g.akin(s))), cx);
                self.forget(window, cx);
                self.connect(window, cx);
            }
            Reply::Chats(chats) => self.chats(chats, window, cx),
            Reply::History { peer, lines, part } if self.here(peer) => self.history(peer, lines, part, window, cx),
            Reply::History { .. } => {}
            Reply::Arrived(peer, line) => self.arrived(peer, line, window, cx),
            Reply::Searched { peer, words, before, ids, total } => {
                if self.here(peer) && let Some(finding) = self.finding.as_mut().filter(|f| f.words == words) {
                    let first = ids.first().copied();
                    (finding.busy, finding.total) = (false, total);
                    match (before, first) {
                        (None, _) => (finding.ids, finding.at) = (ids, 0),
                        (Some(before), Some(_)) if finding.ids.last() == Some(&before) => {
                            finding.at = finding.ids.len();
                            finding.ids.extend(ids);
                        }
                        // Telegram counted more than there are.
                        _ => finding.total = finding.ids.len(),
                    }
                    if let Some(id) = first {
                        self.go_to(id, cx);
                    }
                }
            }
            Reply::Reactions { peer, id, mut reactions, glance } => {
                if self.here(peer) && let Some(at) = self.at(id) {
                    if glance {
                        own(&self.inbox.messages[at].reactions, &mut reactions);
                    }
                    self.inbox.messages[at].reactions = reactions;
                    self.lines.remeasure_items(at..at + 1);
                }
            }
            Reply::Taken(peer, some) => {
                if self.here(peer) {
                    let face = self.reactions().get(self.pointed).cloned();
                    self.taken = Some(some);
                    // The one the keys are on stays, or they all go.
                    if self.reacting.is_some() {
                        match self.reactions().iter().position(|r| Some(r) == face.as_ref()) {
                            Some(at) => self.pointed = at,
                            None => self.reacting = None,
                        }
                    }
                }
            }
            Reply::Forwarded { to, line } => {
                if let Some(line) = line {
                    self.listed_last(to, &line);
                    if self.here(to) && !self.newer {
                        self.put(line);
                    }
                }
                let name = self.inbox.chats.iter().find(|c| c.peer.id == to).map(|c| c.name.clone()).unwrap_or_default();
                self.say(format!("Forwarded to {name}."), cx);
            }
            Reply::Changed(peer, mut line) => {
                if let Some(chat) = self.inbox.chats.iter_mut().find(|c| c.peer.id == peer) && chat.date == line.date {
                    chat.preview = line.listed(chat.kind);
                }
                if self.here(peer) && let Some(at) = self.at(line.id) {
                    own(&self.inbox.messages[at].reactions, &mut line.reactions);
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
                    if !self.newer {
                        self.put(line);
                    }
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
                self.say(landed(&path), cx);
                if let Some(notice) = &mut self.notice {
                    notice.file = Some(path);
                }
            }
            Reply::Saved(None) => self.fail("The file could not be saved."),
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
                if let Some(finding) = &mut self.finding {
                    finding.busy = false;
                }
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
        self.apart.clear();
        self.found = Default::default();
        self.listed = false;
        (self.reacting, self.question, self.notice, self.looking, self.editing, self.reply) = (None, None, None, None, None, None);
        (self.finding, self.forwarding, self.searching) = (None, None, false);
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

    fn history(&mut self, peer: PeerId, mut lines: Vec<Line>, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = false;
        let count = self.inbox.messages.len();
        match part {
            Part::Older { before, more } => {
                if self.inbox.messages.first().is_some_and(|l| l.id == before) {
                    self.more = more;
                    let added = self.inbox.put_older(lines);
                    self.lines.splice(0..0, added);
                    // The heading of the day moves up with the first line.
                    self.lines.remeasure_items(added..added + 1);
                }
                return;
            }
            Part::Newer { after, more } => {
                if self.inbox.messages.last().is_some_and(|l| l.id == after) {
                    self.newer = more;
                    let at_end = self.lines.logical_scroll_top().item_ix >= count;
                    lines.retain(|l| l.id > after);
                    self.lines.splice(count..count, lines.len());
                    self.lines.remeasure_items(count - 1..count);
                    self.inbox.messages.extend(lines);
                    // At its end the list would follow the new ones down.
                    if at_end && self.inbox.messages.len() > count {
                        self.lines.scroll_to(ListOffset { item_ix: self.top, offset_in_item: px(0.) });
                    }
                }
                return;
            }
            Part::Around { id, older, newer } => {
                (self.more, self.newer, self.news) = (older, newer, None);
                self.inbox.messages = lines;
                if !newer {
                    self.inbox.messages.extend(self.leaving.iter().filter(|l| l.peer.id == peer).map(|l| l.line.clone()));
                }
                self.lines.reset(self.inbox.messages.len());
                if self.at(id).is_some() {
                    self.go_to(id, cx);
                } else {
                    self.say("That message is no longer here.", cx);
                }
                return;
            }
            Part::Latest { older } => (self.more, self.newer) = (older, false),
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
            let new = line.date > chat.date;
            chat.preview = line.listed(chat.kind);
            chat.date = line.date;
            // Only something new moves it: opening one leaves it where it is.
            if new {
                self.inbox.raise(&peer);
            }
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
        // In the past the new ones only add to the count of what is below.
        if self.here(peer) && self.newer {
            self.below += usize::from(!line.mine);
        } else if self.here(peer) {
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
            reactions: Vec::new(),
            held: false,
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

    /// The name to save what a message holds under.
    fn savable(&self, id: i64) -> Option<String> {
        match &self.line(id).filter(|l| l.state == State::Sent)?.media {
            Some(service::Media::File { name, .. }) => Some(name.clone()),
            Some(service::Media::Picture { .. }) => Some(format!("Picture {id}.jpg")),
            _ => None,
        }
    }

    fn save(&mut self, id: i64, cx: &mut Context<Self>) {
        if let (Some(peer), Some(_)) = (self.peer(), self.savable(id)) {
            self.ask(Request::Save(peer, id, None));
            self.say("Saving…", cx);
        }
    }

    /// Asks where, starting from Downloads.
    fn save_as(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(peer), Some(name)) = (self.peer(), self.savable(id)) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let folder = service::downloads().filter(|f| f.is_dir()).or_else(dirs::home_dir).unwrap_or_default();
            let job = cx.background_executor().spawn({
                let (name, folder) = (name.clone(), folder.clone());
                async move { choose(Choice::Save(&name), Some(&folder)) }
            });
            let mut answer = job.await.map(|paths| paths.into_iter().next());
            // Without Varco Files, the window of the desktop this runs on.
            if answer.is_err() && let Ok(ask) = cx.update(|_, cx| cx.prompt_for_new_path(&folder, Some(&name))) && let Ok(Ok(path)) = ask.await {
                answer = Ok(path);
            }
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(path)) => {
                        this.ask(Request::Save(peer, id, Some(path)));
                        this.say("Saving…", cx);
                    }
                    Ok(None) => {}
                    Err(_) => this.fail("No window to choose the place could be opened. Save it in Downloads instead."),
                }
                cx.notify();
            });
        })
        .detach();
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
        let Some(peer) = self.inbox.selected().filter(|c| c.writable && self.editing.is_none()).map(|c| c.peer.id) else { return };
        self.attach_to(peer, parcels);
        self.write.update(cx, |w, cx| w.focus(window, cx));
        cx.notify();
    }

    /// To the conversation they were chosen for, open or not.
    fn attach_to(&mut self, peer: PeerId, mut parcels: Vec<Parcel>) {
        let count = parcels.len();
        parcels.retain(|p| !matches!(p, Parcel::File(path) if path.is_dir()));
        if parcels.len() < count {
            self.fail("A folder cannot be sent. Make an archive of it first.");
        }
        if self.here(peer) {
            self.parcels.extend(parcels);
        } else if !parcels.is_empty() {
            self.apart.entry(peer).or_default().extend(parcels);
        }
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
        let Some(to) = self.inbox.selected().filter(|c| c.writable && self.editing.is_none()).cloned() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = cx.background_executor().spawn(async { choose(Choice::Files, None) }).await;
            // Without Varco Files, the window of the desktop this runs on.
            if answer.is_err() && let Ok(ask) = cx.update(|_, cx| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) })) && let Ok(Ok(paths)) = ask.await {
                answer = Ok(paths.unwrap_or_default());
            }
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(files) => {
                        let any = !files.is_empty();
                        this.attach_to(to.peer.id, files.into_iter().map(Parcel::File).collect());
                        if this.here(to.peer.id) {
                            this.write.update(cx, |w, cx| w.focus(window, cx));
                        } else if any && this.apart.contains_key(&to.peer.id) {
                            this.say(format!("What you chose waits in {}.", to.name), cx);
                        }
                    }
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
            Some(Ask::Close(_)) => window.remove_window(),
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
            cx.background_executor().timer(FOOT).await;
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

    /// The conversations with something written, chosen or refused that Telegram does not have.
    fn unsent(&self, cx: &App) -> Vec<&str> {
        let text = self.write.read(cx).value();
        let open = match self.editing {
            Some(id) => !self.aside.trim().is_empty() || self.line(id).is_some_and(|l| l.text != text.trim()),
            None => !text.trim().is_empty(),
        };
        let waits = |c: &&Chat| {
            let id = c.peer.id;
            let written = if self.here(id) { open || !self.parcels.is_empty() } else { self.inbox.draft(&id).is_some_and(|d| !d.trim().is_empty()) || self.apart.contains_key(&id) };
            written || self.leaving.iter().any(|l| l.peer.id == id)
        };
        self.inbox.chats.iter().filter(waits).map(|c| c.name.as_str()).collect()
    }

    /// A message on its way holds the window until it is sent. What was not sent is only here, so it asks.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let waiting = self.leaving.iter().any(|l| l.line.state == State::Leaving);
        if waiting && !self.quitting {
            self.quitting = true;
            self.say("Sending what is left. Close again to leave now.", cx);
            return false;
        }
        let names = match &self.unsent(cx)[..] {
            [] => return true,
            [one] => (*one).to_owned(),
            [some @ .., last] if some.len() < 3 => format!("{} and {last}", some.join(", ")),
            [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
        };
        self.quitting = false;
        self.reacting = None;
        self.question = Some(Ask::Close(names));
        cx.notify();
        false
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.quitting && !self.leaving.iter().any(|l| l.line.state == State::Leaving) {
            let (window, view) = (self.window, cx.entity());
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    if view.update(cx, |this, cx| this.may_close(cx)) {
                        window.remove_window();
                    }
                });
            });
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if varco_ui::menu::is_open(window, cx) { return }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        if key == "w" && ctrl {
            if self.may_close(cx) { window.remove_window() }
            return cx.stop_propagation();
        }
        if self.page != Page::Chats {
            return;
        }
        if self.forwarding.is_some() {
            let targets = self.targets(cx);
            let Some((id, to)) = self.forwarding else { return };
            let at = to.and_then(|to| targets.iter().position(|c| c.peer.id == to));
            let step = |to: usize| Some((id, targets.get(to.min(targets.len().saturating_sub(1))).map(|c| c.peer.id)));
            match key {
                "escape" => {
                    self.forwarding = None;
                    self.write.update(cx, |w, cx| w.focus(window, cx));
                }
                "up" => self.forwarding = step(at.map_or(0, |at| at.saturating_sub(1))),
                "down" => self.forwarding = step(at.map_or(0, |at| at + 1)),
                "enter" => match at.and_then(|at| targets.get(at)) {
                    Some(chat) => self.forward(chat.peer, window, cx),
                    None => return,
                },
                _ => return,
            }
            if let Some((_, Some(to))) = self.forwarding && let Some(at) = targets.iter().position(|c| c.peer.id == to) {
                self.targets.scroll_to_item(at);
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if let Some((id, _)) = self.reacting {
            let reactions = self.reactions();
            let last = reactions.len().saturating_sub(1);
            match key {
                "left" => self.pointed = self.pointed.saturating_sub(1),
                "right" => self.pointed = (self.pointed + 1).min(last),
                "up" => self.pointed = self.pointed.checked_sub(ACROSS).unwrap_or(self.pointed),
                "down" => self.pointed = if self.pointed + ACROSS <= last { self.pointed + ACROSS } else { self.pointed },
                "enter" | "escape" => {
                    self.reacting = None;
                    if key == "enter" && let Some(emoji) = reactions.get(self.pointed) {
                        self.react(id, emoji);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.question.is_some() || self.help || self.looking.is_some() {
            match key {
                "escape" => (self.question, self.help, self.looking) = (None, false, None),
                "enter" if self.question.is_some() => self.confirm(window, cx),
                "left" => self.look_beside(-1, cx),
                "right" => self.look_beside(1, cx),
                "s" if let (true, Some((id, _))) = (ctrl, &self.looking) => {
                    let id = *id;
                    if m.shift { self.save_as(id, window, cx) } else { self.save(id, cx) }
                }
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        let typed = self.write.read(cx).value().to_string();
        let writing = self.write.read(cx).focus_handle(cx).is_focused(window);
        let searching = self.searching && self.search.read(cx).focus_handle(cx).is_focused(window);
        let finding = self.finding.is_some() && self.find.read(cx).focus_handle(cx).is_focused(window);
        match key {
            "enter" if finding => self.look_on(!m.shift, cx),
            "up" if finding && !ctrl && !m.alt => self.look_on(true, cx),
            "down" if finding && !ctrl && !m.alt => self.look_on(false, cx),
            "escape" if finding => self.stop_finding(window, cx),
            "escape" if searching => self.close_search(window, cx),
            "f" if ctrl && m.shift && let Some(id) = self.chosen => self.start_forwarding(id, window, cx),
            "f" if ctrl && self.inbox.current.is_some() => self.start_finding(window, cx),
            "l" if ctrl && let Some(id) = self.chosen => self.point(id),
            "k" | "f" if ctrl => self.open_search(window, cx),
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
            "s" if ctrl && let Some(id) = self.chosen => if m.shift { self.save_as(id, window, cx) } else { self.save(id, cx) },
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
            "escape" if self.finding.is_some() => self.stop_finding(window, cx),
            "escape" if self.chosen.is_some() => self.chosen = None,
            "escape" if self.searching => self.close_search(window, cx),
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
            window_bounds: titlebar::sized("varco-chat", size(px(1100.), px(720.)), cx),
            window_min_size: Some(size(px(400.), px(300.))),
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

#[cfg(all(test, feature = "demo"))]
mod kept {
    use super::{ChatWindow, Reply};
    use gpui_kit::{AnyWindowHandle, AppContext, Entity, KeyDownEvent, Keystroke, TestAppContext, WindowOptions};

    /// The window with the invented people, who arrive from a thread of their own.
    fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<ChatWindow>) {
        cx.executor().allow_parking();
        let opened = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| ChatWindow::new(window, cx))).unwrap()
        });
        settle(cx);
        opened
    }

    fn settle(cx: &mut TestAppContext) {
        for _ in 0..80 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn closing_the_window_does_not_lose_what_was_being_written(cx: &mut TestAppContext) {
        let (window, view) = window(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |this, cx| {
                let person = this.inbox.chats.iter().find(|c| c.writable).expect("the invented people").clone();
                this.open(person, window, cx);
                this.write.update(cx, |write, cx| write.set_value("a long answer, not sent yet", window, cx));
                assert!(!this.may_close(cx), "the window closes at once: the text is only in it, and nothing was asked");
            })
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_message_that_arrives_does_not_change_who_a_forward_goes_to(cx: &mut TestAppContext) {
        let (window, view) = window(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.vault.silent = true;
                let person = this.inbox.chats.iter().find(|c| c.writable).unwrap().clone();
                this.open(person, window, cx);
            })
        })
        .unwrap();
        settle(cx);
        let chosen = cx
            .update_window(window, |_, window, cx| {
                view.update(cx, |this, cx| {
                    let line = this.inbox.messages.iter().find(|l| !l.event && !l.held).expect("something to forward").clone();
                    this.start_forwarding(line.id, window, cx);
                    // The keys go down to the first one that is not pinned.
                    let targets = this.targets(cx);
                    let at = targets.iter().position(|c| !c.pinned).unwrap();
                    this.forwarding.as_mut().unwrap().1 = Some(targets[at].peer.id);
                    // Someone else writes in that moment.
                    let other = targets[at + 1..].iter().find(|c| c.kind == super::Kind::Person).expect("another person").clone();
                    let news = super::Line { id: 1 << 30, mine: false, date: targets[at].date + 60, ..line };
                    this.receive(Reply::Arrived(other.peer.id, news), window, cx);
                    let enter = KeyDownEvent { keystroke: Keystroke::parse("enter").unwrap(), is_held: false, prefer_character_input: false };
                    this.key(&enter, window, cx);
                    targets[at].name.clone()
                })
            })
            .unwrap();
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.notice.as_ref().map(|n| n.text.to_string()), Some(format!("Forwarded to {chosen}."))));
    }

    #[gpui_kit::test]
    fn files_go_to_the_conversation_they_were_chosen_for(cx: &mut TestAppContext) {
        let (window, view) = window(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |this, cx| {
                let people: Vec<_> = this.inbox.chats.iter().filter(|c| c.writable).take(2).cloned().collect();
                this.open(people[0].clone(), window, cx);
                this.open(people[1].clone(), window, cx);
                // The window to choose them was opened in the first one, and answers now.
                this.attach_to(people[0].peer.id, vec![super::Parcel::File("/invented/plan.pdf".into())]);
                assert!(this.parcels.is_empty(), "they would leave for the wrong person");
                assert_eq!(this.unsent(cx), [people[0].name.as_str()]);
                this.open(people[0].clone(), window, cx);
                assert_eq!(this.parcels.len(), 1);
            })
        })
        .unwrap();
    }
}

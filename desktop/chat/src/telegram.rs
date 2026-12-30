//! Telegram, away from the window's thread. No raw error, code or key ever reaches the window or a log.
use std::{io, path::Path, sync::Arc, time::Duration};

use async_channel::{Receiver, Sender};
use grammers_client::{
    Client, InvocationError, SenderPool, SignInError,
    client::{LoginToken, PasswordToken},
    media::{self, Downloadable},
    message::{InputMessage, InputReactions, Message},
    peer::{Dialog, Peer},
    sender::{ConnectionParams, UpdatesConfiguration},
    tl::{self, enums::MessageEntity as Entity},
    update::Update,
};
use grammers_session::{
    Session as _,
    storages::MemorySession,
    types::{PeerId, PeerInfo, PeerKind, PeerRef},
    updates::UpdatesLike,
};
use tokio::{
    sync::{Semaphore, mpsc},
    task::JoinHandle,
    time::{sleep, timeout},
};

use crate::service::{Chat, Kind, Letter, Line, Mark, Media, Parcel, Part, Reaction, Reply, Request, State, Step, downloads, free};
use crate::vault::Session;
use varco_documents::trash::Bin;

const PAGE: usize = 50;
const CHATS: usize = 300;
const WAIT: Duration = Duration::from_secs(30);
const NETWORK: &str = "Telegram does not answer. Check the connection and try again.";
const RESTART: &str = "The sign-in was interrupted. Start again.";

pub fn start() -> (Sender<Request>, Receiver<Reply>) {
    let (tx, requests) = async_channel::unbounded();
    let (replies, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        if let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
            runtime.block_on(run(requests, replies));
        }
    });
    (tx, rx)
}

/// What Telegram answers, as advice.
fn why(error: &InvocationError) -> String {
    let InvocationError::Rpc(e) = error else { return NETWORK.into() };
    match e.name.as_str() {
        "FLOOD_WAIT" | "FLOOD_PREMIUM_WAIT" | "SLOWMODE_WAIT" => match e.value.unwrap_or(60) {
            s if s < 90 => format!("Telegram asks to wait {s} seconds before trying again."),
            s if s < 5400 => format!("Telegram asks to wait {} minutes before trying again.", s.div_ceil(60)),
            s => format!("Telegram asks to wait {} hours before trying again.", s.div_ceil(3600)),
        },
        "PHONE_NUMBER_INVALID" => "Telegram does not know this number. Check it, with its country prefix.".into(),
        "PHONE_NUMBER_BANNED" => "Telegram has blocked this number.".into(),
        "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => "Telegram does not accept this API ID and hash. Check that both are copied whole.".into(),
        "PHONE_CODE_EXPIRED" => "This code has expired. Go back and ask for another.".into(),
        "MESSAGE_EDIT_TIME_EXPIRED" => "It is too late to change this message.".into(),
        "MESSAGE_DELETE_FORBIDDEN" => "You cannot delete this message.".into(),
        "PEER_FLOOD" => "Telegram limits new conversations from this account for now.".into(),
        "USER_IS_BLOCKED" | "YOU_BLOCKED_USER" => "One of you has blocked the other.".into(),
        "CHAT_FORWARDS_RESTRICTED" => "The messages of this conversation cannot be forwarded.".into(),
        "REACTION_INVALID" | "REACTIONS_TOO_MANY" => "This conversation does not take this reaction.".into(),
        "FILE_PARTS_INVALID" | "FILE_PART_TOO_BIG" => "This file is too big for Telegram.".into(),
        name if name.starts_with("CHAT_") || name.ends_with("_FORBIDDEN") || name.ends_with("_PRIVATE") => "You are not allowed to do this here.".into(),
        _ => "Telegram refused this.".into(),
    }
}

fn name(peer: &Peer) -> String {
    match peer {
        Peer::User(u) if u.is_self() => "Saved messages".into(),
        Peer::User(u) if u.deleted() => "Deleted account".into(),
        Peer::User(u) if !u.full_name().is_empty() => u.full_name(),
        _ => peer.name().filter(|s| !s.is_empty()).unwrap_or("Chat").to_owned(),
    }
}

/// Telegram counts in UTF-16 units, Rust in bytes.
fn range(text: &str, offset: i32, length: i32) -> Option<std::ops::Range<usize>> {
    let (from, to) = (offset, offset.checked_add(length)?);
    let (mut unit, mut start, mut end) = (0, None, None);
    for (at, c) in text.char_indices().chain([(text.len(), '\0')]) {
        if unit >= from && start.is_none() {
            start = Some(at);
        }
        if unit >= to {
            end = Some(at);
            break;
        }
        unit += c.len_utf16() as i32;
    }
    let range = start?..end.unwrap_or(text.len());
    (!range.is_empty()).then_some(range)
}

fn marks(text: &str, entities: &[Entity]) -> Vec<(std::ops::Range<usize>, Mark)> {
    entities
        .iter()
        .filter_map(|e| {
            let range = range(text, e.offset(), e.length())?;
            let said = &text[range.clone()];
            let mark = match e {
                Entity::Bold(_) => Mark::Bold,
                Entity::Italic(_) => Mark::Italic,
                Entity::Code(_) | Entity::Pre(_) => Mark::Code,
                Entity::Underline(_) => Mark::Underlined,
                Entity::Strike(_) => Mark::Struck,
                Entity::Spoiler(_) => Mark::Spoiler,
                Entity::Url(_) if said.contains("://") => Mark::Link(said.into(), false),
                Entity::Url(_) => Mark::Link(format!("https://{said}"), false),
                Entity::Email(_) => Mark::Link(format!("mailto:{said}"), false),
                Entity::Mention(_) => Mark::Link(format!("https://t.me/{}", said.trim_start_matches('@')), false),
                Entity::TextUrl(link) => Mark::Link(link.url.clone(), link.url.trim_end_matches('/') != said.trim_end_matches('/')),
                _ => return None,
            };
            Some((range, mark))
        })
        .collect()
}

fn length(seconds: f64) -> String {
    let s = seconds.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn media(message: &Message) -> Option<Media> {
    Some(match message.media()? {
        media::Media::Photo(photo) => {
            let sizes = sizes(&photo);
            let (_, width, height) = sizes.last().cloned().unwrap_or_default();
            Media::Picture { width, height }
        }
        media::Media::Document(file) => {
            let kind = file.mime_type().unwrap_or_default().to_owned();
            let name = match file.name().filter(|n| !n.is_empty()) {
                Some(name) => name.to_owned(),
                None => match (kind.split('/').next().unwrap_or_default(), file.duration()) {
                    ("video", Some(s)) => format!("Video, {}", length(s)),
                    ("audio", Some(s)) => format!("Voice message, {}", length(s)),
                    ("video", None) => "Video".into(),
                    ("audio", None) => "Audio".into(),
                    _ => "File".into(),
                },
            };
            Media::File { name, size: file.size().unwrap_or_default() }
        }
        media::Media::Sticker(sticker) => Media::Other(format!("{} Sticker", sticker.emoji()).trim().into()),
        media::Media::Contact(_) => Media::Other("Contact".into()),
        media::Media::Poll(_) => Media::Other("Poll".into()),
        media::Media::Geo(_) | media::Media::Venue(_) | media::Media::GeoLive(_) => Media::Other("Place on the map".into()),
        media::Media::Dice(_) => Media::Other("Dice".into()),
        _ => return None,
    })
}

/// The sizes a photo comes in, from the smallest.
fn sizes(photo: &media::Photo) -> Vec<(String, i32, i32)> {
    let Some(tl::enums::Photo::Photo(raw)) = &photo.raw.photo else { return Vec::new() };
    let mut sizes: Vec<_> = raw
        .sizes
        .iter()
        .filter_map(|size| match size {
            tl::enums::PhotoSize::Size(s) => Some((s.r#type.clone(), s.w, s.h)),
            tl::enums::PhotoSize::Progressive(s) => Some((s.r#type.clone(), s.w, s.h)),
            _ => None,
        })
        .collect();
    sizes.sort_by_key(|(_, w, h)| w * h);
    sizes
}

/// What a message was answered with, and whether this look leaves out which are one's own.
fn reactions(all: &tl::enums::MessageReactions) -> (Vec<Reaction>, bool) {
    let tl::enums::MessageReactions::Reactions(all) = all;
    let one = |r: &tl::enums::ReactionCount| {
        let tl::enums::ReactionCount::Count(r) = r;
        Reaction { emoji: emoji(&r.reaction), count: r.count, mine: r.chosen_order.is_some() }
    };
    (all.results.iter().map(one).collect(), all.min)
}

fn emoji(reaction: &tl::enums::Reaction) -> Option<String> {
    match reaction {
        tl::enums::Reaction::Emoji(e) => Some(e.emoticon.clone()),
        _ => None,
    }
}

fn event(who: &str, action: &tl::enums::MessageAction) -> Option<String> {
    use tl::enums::MessageAction as A;
    let who = if who.is_empty() { "Someone" } else { who };
    Some(match action {
        A::ChatCreate(_) | A::ChannelCreate(_) => "The conversation was created".into(),
        A::ChatEditTitle(t) => format!("{who} renamed the group to {}", t.title),
        A::ChatEditPhoto(_) | A::ChatDeletePhoto => format!("{who} changed the picture"),
        A::ChatAddUser(_) => format!("{who} added someone"),
        A::ChatJoinedByLink(_) | A::ChatJoinedByRequest => format!("{who} joined"),
        A::ChatDeleteUser(_) => format!("{who} left or was removed"),
        A::PinMessage => format!("{who} pinned a message"),
        A::PhoneCall(_) => "Call".into(),
        A::ContactSignUp => format!("{who} joined Telegram"),
        _ => return None,
    })
}

/// Whether the message, or where it is, is not to be forwarded.
fn held(m: &Message) -> bool {
    let here = match m.peer() {
        Some(Peer::Group(g)) => matches!(&g.raw, tl::enums::Chat::Chat(c) if c.noforwards) || matches!(&g.raw, tl::enums::Chat::Channel(c) if c.noforwards),
        Some(Peer::Channel(c)) => c.raw.noforwards,
        _ => false,
    };
    here || matches!(&m.raw, tl::enums::Message::Message(m) if m.noforwards)
}

fn line(m: &Message) -> Line {
    let author = m.sender().map(|p| match p {
        Peer::User(u) if u.is_self() => u.full_name(),
        p => name(p),
    });
    let author = author.unwrap_or_default();
    let happened = m.action().map(|a| event(&author, a).unwrap_or_else(|| "Something changed here".into()));
    let forwarded = m.forward_header().map(|tl::enums::MessageFwdHeader::Header(h)| h.from_name.or(h.post_author).unwrap_or_default());
    Line {
        id: m.id().into(),
        mine: m.outgoing(),
        text: happened.clone().unwrap_or_else(|| m.text().to_owned()),
        marks: m.fmt_entities().map(|e| marks(m.text(), e)).unwrap_or_default(),
        date: m.date().as_second(),
        edited: m.edit_date().is_some() && !m.edit_hide(),
        reply: m.reply_to_message_id().map(i64::from),
        forwarded,
        media: media(m),
        reactions: match &m.raw {
            tl::enums::Message::Message(m) => m.reactions.as_ref().map(|r| reactions(r).0).unwrap_or_default(),
            _ => Vec::new(),
        },
        held: held(m),
        event: happened.is_some(),
        state: State::Sent,
        author,
    }
}

fn chat(peer: &Peer, reference: PeerRef) -> Chat {
    let kind = match peer {
        Peer::User(u) if u.is_self() => Kind::Saved,
        Peer::User(_) => Kind::Person,
        Peer::Channel(_) => Kind::Channel,
        _ => Kind::Group,
    };
    Chat {
        peer: reference,
        name: name(peer),
        preview: String::new(),
        date: 0,
        unread: 0,
        kind,
        writable: match peer {
            Peer::User(u) => !u.deleted(),
            Peer::Group(_) => true,
            Peer::Channel(c) => c.raw.creator || c.raw.admin_rights.as_ref().is_some_and(|tl::enums::ChatAdminRights::Rights(r)| r.post_messages),
            _ => false,
        },
        pinned: false,
        muted: false,
        seen: 0,
        photo: match peer {
            Peer::User(u) => u.photo().map(|p| p.photo_id),
            Peer::Group(g) => g.photo().map(|p| p.photo_id),
            Peer::Channel(c) => c.photo().map(|p| p.photo_id),
            _ => None,
        },
    }
}

fn listed(d: &Dialog) -> Option<Chat> {
    let tl::enums::Dialog::Dialog(raw) = &d.raw else { return None };
    let tl::enums::PeerNotifySettings::Settings(notify) = &raw.notify_settings;
    let mut chat = chat(d.peer(), d.peer_ref());
    chat.unread = raw.unread_count.max(i32::from(raw.unread_mark));
    chat.pinned = raw.pinned;
    chat.seen = raw.read_outbox_max_id;
    chat.muted = notify.silent.unwrap_or_default() || notify.mute_until.is_some_and(|t| i64::from(t) > now());
    if let Some(last) = &d.last_message {
        let last = line(last);
        chat.date = last.date;
        chat.preview = last.listed(chat.kind);
    }
    Some(chat)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

struct Link {
    client: Client,
    session: Arc<MemorySession>,
    runner: JoinHandle<()>,
    updates: Option<mpsc::Receiver<UpdatesLike>>,
    listener: Option<JoinHandle<()>>,
    letters: Option<mpsc::UnboundedSender<Letter>>,
    login: Option<LoginToken>,
    password: Option<PasswordToken>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.client.disconnect();
        self.runner.abort();
        if let Some(listener) = &self.listener {
            listener.abort();
        }
    }
}

impl Link {
    fn open(api_id: i32, session: Option<Session>) -> Self {
        let session = Arc::new(session.map(|s| s.open()).unwrap_or_default());
        let params = ConnectionParams { app_version: format!("Varco/{}", env!("CARGO_PKG_VERSION")), ..Default::default() };
        let SenderPool { runner, handle, updates } = SenderPool::with_configuration(session.clone(), api_id, params);
        Self {
            client: Client::new(handle),
            session,
            runner: tokio::spawn(async move {
                runner.run().await;
            }),
            updates: Some(updates),
            listener: None,
            letters: None,
            login: None,
            password: None,
        }
    }

    async fn signed_in(&mut self, replies: &Sender<Reply>) -> Result<(), String> {
        // Updates only flow once Telegram's side knows who is asking.
        let me = self.client.get_me().await.map_err(|e| why(&e))?;
        let _ = self.session.cache_peer(PeerInfo::from(Peer::User(me))).await;
        if let Some(session) = Session::of(&*self.session) {
            let _ = replies.send(Reply::Session(session)).await;
        }
        if let Some(updates) = self.updates.take() {
            self.listener = Some(tokio::spawn(listen(self.client.clone(), updates, replies.clone())));
        }
        let (letters, mut queue) = mpsc::unbounded_channel::<Letter>();
        let (client, answers) = (self.client.clone(), replies.clone());
        // One after another, in the order they were written.
        tokio::spawn(async move {
            while let Some(letter) = queue.recv().await {
                let (peer, id) = (letter.peer.id, letter.id);
                let answer = match deliver(&client, letter).await {
                    Ok(line) => Reply::Sent { peer, id, line },
                    Err(why) => Reply::NotSent { peer, id, why },
                };
                let _ = answers.send(answer).await;
            }
        });
        self.letters = Some(letters);
        let _ = replies.send(Reply::SignedIn).await;
        Ok(())
    }

    /// One step of the sign-in. The answer is the next one, or none when it is over.
    async fn step(&mut self, request: Request) -> Result<Option<Step>, String> {
        let result = match request {
            Request::Phone { number, api_hash } => {
                self.login = Some(self.client.request_login_code(&number, &api_hash).await.map_err(|e| why(&e))?);
                return Ok(Some(Step::Code));
            }
            Request::Code(code) => self.client.sign_in(self.login.as_ref().ok_or(RESTART)?, &code).await,
            Request::Password(password) => self.client.check_password(self.password.take().ok_or(RESTART)?, password).await,
            _ => return Ok(None),
        };
        match result {
            Ok(_) => Ok(None),
            Err(SignInError::PasswordRequired(token)) => {
                let hint = token.hint().map(str::to_owned);
                self.password = Some(token);
                Ok(Some(Step::Password(hint)))
            }
            Err(SignInError::InvalidPassword(token)) => {
                self.password = Some(token);
                Err("This password is not right.".into())
            }
            Err(SignInError::InvalidCode) => Err("This code is not right.".into()),
            Err(SignInError::SignUpRequired) => Err("This number has no Telegram account. Make one in the Telegram app on a phone first.".into()),
            Err(SignInError::Other(e)) => Err(why(&e)),
        }
    }
}

async fn run(requests: Receiver<Request>, replies: Sender<Reply>) {
    let mut link: Option<Link> = None;
    // Pictures and faces come a few at a time, so that messages never wait for them.
    let few = Arc::new(Semaphore::new(3));
    while let Ok(request) = requests.recv().await {
        let failed = |why: String| replies.send(Reply::Failed(why));
        match request {
            Request::Connect { api_id, session } => {
                let mut new = Link::open(api_id, session);
                link = None;
                match timeout(WAIT, new.client.is_authorized()).await {
                    Ok(Ok(true)) => match new.signed_in(&replies).await {
                        Ok(()) => link = Some(new),
                        Err(why) => drop(failed(why).await),
                    },
                    Ok(Ok(false)) => {
                        link = Some(new);
                        let _ = replies.send(Reply::Step(Step::Phone)).await;
                    }
                    Ok(Err(e)) => drop(failed(why(&e)).await),
                    Err(_) => drop(failed(NETWORK.into()).await),
                }
            }
            step @ (Request::Phone { .. } | Request::Code(_) | Request::Password(_)) => {
                let Some(link) = &mut link else {
                    let _ = failed(RESTART.into()).await;
                    continue;
                };
                let next = timeout(WAIT, link.step(step)).await.unwrap_or_else(|_| Err(NETWORK.into()));
                let done = match next {
                    Ok(Some(step)) => {
                        let _ = replies.send(Reply::Step(step)).await;
                        Ok(())
                    }
                    Ok(None) => link.signed_in(&replies).await,
                    Err(why) => Err(why),
                };
                if let Err(why) = done {
                    let _ = failed(why).await;
                }
            }
            Request::SignOut => {
                let Some(open) = &link else { continue };
                match timeout(WAIT, open.client.sign_out()).await {
                    Ok(Ok(_)) => {
                        link = None;
                        let _ = replies.send(Reply::SignedOut).await;
                    }
                    // Already revoked from another device.
                    Ok(Err(InvocationError::Rpc(e))) if e.code == 401 => {
                        link = None;
                        let _ = replies.send(Reply::SignedOut).await;
                    }
                    _ => drop(failed("Telegram did not confirm the sign-out. Try again.".into()).await),
                }
            }
            Request::Send(letter) => {
                if let Some(letters) = link.as_ref().and_then(|l| l.letters.as_ref()) {
                    let _ = letters.send(letter);
                }
            }
            other => {
                let Some(link) = &link else { continue };
                let (client, session, replies, few) = (link.client.clone(), link.session.clone(), replies.clone(), few.clone());
                tokio::spawn(async move { answer(client, session, few, other, &replies).await });
            }
        }
    }
}

async fn answer(client: Client, session: Arc<MemorySession>, few: Arc<Semaphore>, request: Request, replies: &Sender<Reply>) {
    let say = |reply| replies.send(reply);
    let known = Session::of(&*session);
    match request {
        Request::List => match timeout(WAIT, list(&client)).await {
            Ok(Ok(chats)) => {
                let _ = say(Reply::Online(true)).await;
                let _ = say(Reply::Chats(chats)).await;
            }
            // The session was ended from another device.
            Ok(Err(InvocationError::Rpc(e))) if e.code == 401 => drop(say(Reply::SignedOut).await),
            _ => drop(say(Reply::Online(false)).await),
        },
        Request::Open(peer) => match timeout(WAIT, history(&client, peer, None)).await {
            Ok(Ok(lines)) => {
                let _ = say(Reply::History { peer: peer.id, part: Part::Latest { older: lines.len() >= PAGE }, lines }).await;
                if let Ok(Some(taken)) = timeout(WAIT, taken(&client, peer)).await {
                    let _ = say(Reply::Taken(peer.id, taken)).await;
                }
            }
            Ok(Err(e)) => drop(say(Reply::Failed(why(&e))).await),
            Err(_) => drop(say(Reply::Failed(NETWORK.into())).await),
        },
        Request::Older(peer, before) => {
            // Without an answer the window asks again at the next scroll.
            let (lines, more) = match timeout(WAIT, history(&client, peer, Some(before as i32))).await {
                Ok(Ok(lines)) => (lines, None),
                _ => (Vec::new(), Some(true)),
            };
            let _ = say(Reply::History { peer: peer.id, part: Part::Older { before, more: more.unwrap_or(lines.len() >= PAGE) }, lines }).await;
        }
        Request::Newer(peer, after) => {
            let (lines, more) = match timeout(WAIT, after_it(&client, peer, after as i32, PAGE)).await {
                Ok(Ok(lines)) => (lines, None),
                _ => (Vec::new(), Some(true)),
            };
            let _ = say(Reply::History { peer: peer.id, part: Part::Newer { after, more: more.unwrap_or(lines.len() >= PAGE) }, lines }).await;
        }
        Request::Around(peer, id) => {
            let both = async { tokio::try_join!(history(&client, peer, Some(id as i32 + 1)), after_it(&client, peer, id as i32, PAGE)) };
            match timeout(WAIT, both).await {
                Ok(Ok((mut lines, after))) => {
                    let part = Part::Around { id, older: lines.len() >= PAGE, newer: after.len() >= PAGE };
                    lines.extend(after);
                    let _ = say(Reply::History { peer: peer.id, part, lines }).await;
                }
                Ok(Err(e)) => drop(say(Reply::Failed(why(&e))).await),
                Err(_) => drop(say(Reply::Failed(NETWORK.into())).await),
            }
        }
        Request::Search { peer, words, before } => {
            let search = async {
                let mut found = client.search_messages(peer).query(&words).offset_id(before.unwrap_or_default() as i32).limit(PAGE);
                let mut ids = Vec::new();
                while let Some(m) = found.next().await? {
                    ids.push(i64::from(m.id()));
                }
                let total = found.total().await?;
                Ok::<_, InvocationError>((ids, total))
            };
            match timeout(WAIT, search).await {
                Ok(Ok((ids, total))) => drop(say(Reply::Searched { peer: peer.id, words, before, ids, total }).await),
                Ok(Err(e)) => drop(say(Reply::Failed(why(&e))).await),
                Err(_) => drop(say(Reply::Failed(NETWORK.into())).await),
            }
        }
        Request::React { peer, id, emoji } => {
            let new = emoji.map_or_else(InputReactions::remove, InputReactions::emoticon);
            if let Err(e) = client.send_reactions(peer, id as i32, new).await {
                let _ = say(Reply::Failed(why(&e))).await;
            }
            // The window has shown it already. This is what is there in the end.
            if let Some(m) = one(&client, peer, id).await {
                let _ = say(Reply::Reactions { peer: peer.id, id, reactions: line(&m).reactions, glance: false }).await;
            }
        }
        Request::Forward { from, id, to } => match timeout(WAIT, client.forward_messages(to, &[id as i32], from)).await {
            Ok(Ok(sent)) => drop(say(Reply::Forwarded { to: to.id, line: sent.into_iter().next().flatten().map(|m| line(&m)) }).await),
            Ok(Err(e)) => drop(say(Reply::Failed(why(&e))).await),
            Err(_) => drop(say(Reply::Failed(NETWORK.into())).await),
        },
        Request::Read(peer) => drop(client.mark_as_read(peer).await),
        Request::Edit { peer, id, text } => {
            if let Err(e) = client.edit_message(peer, id as i32, InputMessage::new().text(text)).await {
                let _ = say(Reply::Failed(why(&e))).await;
            } else if let Some(new) = one(&client, peer, id).await {
                let _ = say(Reply::Changed(peer.id, line(&new))).await;
            }
        }
        Request::Delete(peer, id) => match client.delete_messages(peer, &[id as i32]).await {
            Ok(_) => drop(say(Reply::Deleted((peer.id.kind() == PeerKind::Channel).then_some(peer.id), vec![id])).await),
            Err(e) => drop(say(Reply::Failed(why(&e))).await),
        },
        Request::Typing(peer) => {
            let _ = client
                .invoke(&tl::functions::messages::SetTyping { peer: peer.into(), top_msg_id: None, action: tl::enums::SendMessageAction::SendMessageTypingAction })
                .await;
        }
        Request::Mute(peer, on) => {
            let settings = tl::types::InputPeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: Some(if on { i32::MAX } else { 0 }),
                sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_sound: None,
            };
            let peer = tl::types::InputNotifyPeer { peer: peer.into() };
            if let Err(e) = client.invoke(&tl::functions::account::UpdateNotifySettings { peer: peer.into(), settings: settings.into() }).await {
                let _ = say(Reply::Failed(why(&e))).await;
            }
        }
        Request::Pin(peer, on) => {
            let peer = tl::types::InputDialogPeer { peer: peer.into() };
            if let Err(e) = client.invoke(&tl::functions::messages::ToggleDialogPin { pinned: on, peer: peer.into() }).await {
                let _ = say(Reply::Failed(why(&e))).await;
            }
        }
        Request::Picture { peer, id, whole } => {
            let _turn = few.acquire().await;
            let bytes = async {
                let Some(media::Media::Photo(photo)) = one(&client, peer, id).await?.media() else { return None };
                let sizes = sizes(&photo);
                let fits = |(_, w, h): &&(String, i32, i32)| whole || w.max(h) <= &800;
                let kind = &sizes.iter().rev().find(fits).or(sizes.first())?.0;
                let size = photo.thumbs().into_iter().find(|s| s.photo_type() == *kind)?;
                download(&client, &size, 32 << 20).await
            }
            .await;
            let _ = say(Reply::Picture { peer: peer.id, id, whole, bytes }).await;
        }
        Request::Face(peer, photo) => {
            let _turn = few.acquire().await;
            let place = tl::types::InputPeerPhotoFileLocation { big: false, peer: peer.into(), photo_id: photo };
            if let Some(bytes) = download(&client, &Face(place), 1 << 20).await {
                let _ = say(Reply::Face(peer.id, bytes)).await;
            }
        }
        Request::Save(peer, id, place) => {
            let path = async {
                let media = one(&client, peer, id).await?.media()?;
                let name = match &media {
                    media::Media::Photo(_) => format!("Picture {id}.jpg"),
                    media::Media::Document(file) => match file.name().filter(|n| !n.is_empty()) {
                        Some(name) => name.to_owned(),
                        None => format!("Message {id}.{}", ending(file.mime_type().unwrap_or_default())),
                    },
                    _ => return None,
                };
                let (part, path) = match place {
                    // What is there goes to the trash only once the new file is whole.
                    Some(path) => (free(path.parent()?, "Saving.part"), path),
                    None => {
                        let folder = downloads()?;
                        std::fs::create_dir_all(&folder).ok()?;
                        let path = free(&folder, &name);
                        (path.clone(), path)
                    }
                };
                if client.download_media(&media, &part).await.is_err() {
                    let _ = std::fs::remove_file(&part);
                    return None;
                }
                if part != path {
                    Bin::user().ok()?.land(&part, &path).ok()?;
                }
                Some(path)
            }
            .await;
            let _ = say(Reply::Saved(path)).await;
        }
        Request::Find(words) => {
            let found = timeout(WAIT, find(&client, &words)).await.ok().flatten().unwrap_or_default();
            let _ = say(Reply::Found(words, found)).await;
        }
        _ => {}
    }
    // A file may live in a data center this computer had not met yet.
    let session = Session::of(&*session);
    if session != known && let Some(session) = session {
        let _ = say(Reply::Session(session)).await;
    }
}

fn ending(kind: &str) -> &str {
    match kind {
        "audio/ogg" => "ogg",
        "audio/mpeg" => "mp3",
        "image/jpeg" => "jpg",
        "video/quicktime" => "mov",
        "application/pdf" => "pdf",
        "" => "bin",
        other => other.rsplit('/').next().filter(|e| e.len() < 6 && e.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin"),
    }
}

struct Face(tl::types::InputPeerPhotoFileLocation);

impl Downloadable for Face {
    fn to_raw_input_location(&self) -> Option<tl::enums::InputFileLocation> {
        Some(self.0.clone().into())
    }
}

async fn download<D: Downloadable>(client: &Client, what: &D, most: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut parts = client.iter_download(what);
    while let Some(part) = parts.next().await.ok()? {
        bytes.extend(part);
        if bytes.len() > most {
            return None;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

async fn one(client: &Client, peer: PeerRef, id: i64) -> Option<Message> {
    client.get_messages_by_id(peer, &[id as i32]).await.ok()?.into_iter().next()?
}

async fn list(client: &Client) -> Result<Vec<Chat>, InvocationError> {
    let mut dialogs = client.iter_dialogs().limit(CHATS);
    let mut chats = Vec::new();
    while let Some(d) = dialogs.next().await? {
        chats.extend(listed(&d));
    }
    chats.sort_by_key(|c| !c.pinned);
    Ok(chats)
}

async fn history(client: &Client, peer: PeerRef, before: Option<i32>) -> Result<Vec<Line>, InvocationError> {
    let mut messages = client.iter_messages(peer).limit(PAGE);
    if let Some(id) = before {
        messages = messages.offset_id(id);
    }
    let mut lines = Vec::new();
    while let Some(m) = messages.next().await? {
        lines.push(line(&m));
    }
    lines.reverse();
    Ok(lines)
}

/// The lines that follow one, from the oldest.
async fn after_it(client: &Client, peer: PeerRef, id: i32, most: usize) -> Result<Vec<Line>, InvocationError> {
    let mut messages = client.iter_messages(peer).offset_id(id).reverse(true).limit(most);
    let mut lines = Vec::new();
    while let Some(m) = messages.next().await? {
        lines.push(line(&m));
    }
    Ok(lines)
}

/// The reactions a group or a channel takes, when it does not take them all.
async fn taken(client: &Client, peer: PeerRef) -> Option<Vec<String>> {
    let full = match peer.id.kind() {
        PeerKind::Channel => client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await,
        PeerKind::Chat => client.invoke(&tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id()? }).await,
        _ => return None,
    };
    let tl::enums::messages::ChatFull::Full(full) = full.ok()?;
    let some = match full.full_chat {
        tl::enums::ChatFull::Full(c) => c.available_reactions,
        tl::enums::ChatFull::ChannelFull(c) => c.available_reactions,
        _ => return None,
    };
    match some {
        Some(tl::enums::ChatReactions::All(_)) => None,
        Some(tl::enums::ChatReactions::Some(some)) => Some(some.reactions.iter().filter_map(emoji).collect()),
        _ => Some(Vec::new()),
    }
}

async fn find(client: &Client, words: &str) -> Option<Vec<Chat>> {
    let request = tl::functions::contacts::Search { broadcasts: false, bots: false, q: words.to_owned(), limit: 12 };
    let tl::enums::contacts::Found::Found(found) = client.invoke(&request).await.ok()?;
    let people = found.users.into_iter().map(|u| Peer::User(grammers_client::peer::User::from_raw(client, u)));
    let groups = found.chats.into_iter().map(|c| Peer::from_raw(client, c));
    let mut chats = Vec::new();
    for peer in people.chain(groups) {
        if let Ok(Some(reference)) = peer.to_ref().await {
            chats.push(chat(&peer, reference));
        }
    }
    Some(chats)
}

async fn deliver(client: &Client, letter: Letter) -> Result<Line, String> {
    let mut message = InputMessage::new().text(letter.text).reply_to(letter.reply.map(|id| id as i32));
    let lost = |e: io::Error| if e.kind() == io::ErrorKind::NotFound { "This file is no longer there.".to_owned() } else { "This file could not be sent.".into() };
    message = match &letter.parcel {
        Some(Parcel::File(path)) => {
            let file = client.upload_file(path).await.map_err(lost)?;
            if picture(path) { message.photo(file) } else { message.file(file) }
        }
        Some(Parcel::Picture(image)) => {
            let mut bytes = io::Cursor::new(image.bytes());
            message.photo(client.upload_stream(&mut bytes, image.bytes().len(), "picture.png".into()).await.map_err(lost)?)
        }
        None => message,
    };
    client.send_message(letter.peer, message).await.map(|m| line(&m)).map_err(|e| why(&e))
}

/// Shown in the conversation, not as a file.
pub fn picture(path: &Path) -> bool {
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    matches!(ending.as_deref(), Some("jpg" | "jpeg" | "png" | "webp")) && path.metadata().is_ok_and(|m| m.len() < 10 << 20)
}

async fn listen(client: Client, updates: mpsc::Receiver<UpdatesLike>, replies: Sender<Reply>) {
    let Ok(mut stream) = client.stream_updates(updates, UpdatesConfiguration { catch_up: false }).await else { return };
    let user = PeerId::user;
    loop {
        let reply = match stream.next().await {
            Ok(Update::NewMessage(m)) => Reply::Arrived(m.peer_id(), line(&m)),
            Ok(Update::MessageEdited(m)) => Reply::Changed(m.peer_id(), line(&m)),
            Ok(Update::MessageDeleted(gone)) => Reply::Deleted(gone.channel_id().and_then(PeerId::channel), gone.messages().iter().map(|id| i64::from(*id)).collect()),
            Ok(Update::Raw(raw)) => {
                use tl::enums::Update as U;
                let reply = match &raw.raw {
                    U::ReadHistoryInbox(u) => Some(Reply::Unread(u.peer.clone().into(), u.still_unread_count)),
                    U::ReadHistoryOutbox(u) => Some(Reply::Seen(u.peer.clone().into(), u.max_id)),
                    U::ReadChannelInbox(u) => PeerId::channel(u.channel_id).map(|id| Reply::Unread(id, u.still_unread_count)),
                    U::ReadChannelOutbox(u) => PeerId::channel(u.channel_id).map(|id| Reply::Seen(id, u.max_id)),
                    U::MessageReactions(u) => {
                        let (reactions, glance) = reactions(&u.reactions);
                        Some(Reply::Reactions { peer: u.peer.clone().into(), id: u.msg_id.into(), reactions, glance })
                    }
                    U::UserTyping(u) => user(u.user_id).map(Reply::Typing),
                    U::ChatUserTyping(u) => PeerId::chat(u.chat_id).map(Reply::Typing),
                    U::ChannelUserTyping(u) => PeerId::channel(u.channel_id).map(Reply::Typing),
                    _ => None,
                };
                match reply {
                    Some(reply) => reply,
                    None => continue,
                }
            }
            Ok(_) => continue,
            Err(_) => {
                let _ = replies.send(Reply::Online(false)).await;
                sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        if replies.send(reply).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_follow_telegrams_units() {
        let text = "Hi 😀 bold and here";
        let bold = tl::types::MessageEntityBold { offset: 6, length: 4 }.into();
        let link = tl::types::MessageEntityTextUrl { offset: 15, length: 4, url: "https://example.org/".into() }.into();
        let beyond = tl::types::MessageEntityBold { offset: 90, length: 4 }.into();
        let marks = marks(text, &[bold, link, beyond]);
        assert_eq!(marks.len(), 2);
        assert_eq!((&text[marks[0].0.clone()], &marks[0].1), ("bold", &Mark::Bold));
        assert_eq!((&text[marks[1].0.clone()], &marks[1].1), ("here", &Mark::Link("https://example.org/".into(), true)));
    }

    #[test]
    fn reactions_keep_whose_they_are() {
        let count = |reaction, count, chosen_order| tl::types::ReactionCount { chosen_order, reaction, count }.into();
        let results = vec![count(tl::types::ReactionEmoji { emoticon: "👍".into() }.into(), 3, Some(0)), count(tl::enums::Reaction::Paid, 9, None)];
        let all = tl::types::MessageReactions { min: true, can_see_list: false, reactions_as_tags: false, results, recent_reactions: None, top_reactors: None }.into();
        let one = |emoji: Option<&str>, count, mine| Reaction { emoji: emoji.map(str::to_owned), count, mine };
        assert_eq!(reactions(&all), (vec![one(Some("👍"), 3, true), one(None, 9, false)], true));
    }

    #[test]
    fn refusals_say_what_to_do() {
        let refused = |code, text: &str| why(&InvocationError::Rpc(tl::types::RpcError { error_code: code, error_message: text.into() }.into()));
        assert_eq!(refused(420, "FLOOD_WAIT_31"), "Telegram asks to wait 31 seconds before trying again.");
        assert_eq!(refused(420, "FLOOD_WAIT_7200"), "Telegram asks to wait 2 hours before trying again.");
        assert!(refused(403, "CHAT_WRITE_FORBIDDEN").starts_with("You are not allowed"));
        assert_eq!(why(&InvocationError::Dropped("")), NETWORK);
        assert_eq!((ending("video/mp4"), ending("audio/ogg"), ending("x/../y-z")), ("mp4", "ogg", "bin"));
    }
}

//! Invented people instead of Telegram: `cargo run -p varco-chat --features demo` shows the whole window without an
//! account. Nothing here is a real person, and nothing leaves the computer.
use std::time::Duration;

use async_channel::{Receiver, Sender};
use grammers_session::types::{PeerAuth, PeerId, PeerRef};

use crate::service::{Chat, Kind, Line, Mark, Media, Part, Reaction, Reply, Request, State, Step, downloads, free, react};
use varco_documents::trash::Bin;

const HOUR: i64 = 3600;
const PAGE: usize = 50;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

struct Talk {
    chat: Chat,
    lines: Vec<Line>,
}

fn line(id: i64, author: &str, text: &str, ago: i64) -> Line {
    Line {
        id,
        mine: author.is_empty(),
        author: author.into(),
        text: text.into(),
        marks: Vec::new(),
        date: now() - ago,
        edited: false,
        reply: None,
        forwarded: None,
        media: None,
        reactions: Vec::new(),
        held: false,
        event: false,
        state: State::Sent,
    }
}

fn mark(line: &mut Line, words: &str, mark: Mark) {
    if let Some(at) = line.text.find(words) {
        line.marks.push((at..at + words.len(), mark));
    }
}

fn answered(line: &mut Line, with: &[(&str, i32, bool)]) {
    line.reactions = with.iter().map(|(emoji, count, mine)| Reaction { emoji: Some((*emoji).into()), count: *count, mine: *mine }).collect();
}

/// Months of rehearsals, for the search and the way back.
fn choir() -> Vec<Line> {
    let said = [
        ("Ada Winter", "Rehearsal moves to Thursday"),
        ("Leo Marsh", "I can bring the scores"),
        ("", "Fine for me"),
        ("Nadia Brandt", "Who has the key of the small hall?"),
        ("", "I do, I open at seven"),
        ("Ada Winter", "Please look at bar 40 before we meet"),
        ("Leo Marsh", "The lantern song still runs away from me"),
    ];
    let count = 401;
    (0..count).map(|i| line(100 + i, said[i as usize % 7].0, said[i as usize % 7].1, 55 * HOUR + (count - 1 - i) * 9 * HOUR)).collect()
}

fn talks() -> Vec<Talk> {
    let mut number = 0;
    let mut talk = |name: &str, kind: Kind, lines: Vec<Line>, unread: i32, pinned: bool, muted: bool| {
        number += 1;
        let id = match kind {
            Kind::Channel => PeerId::channel(number),
            Kind::Group => PeerId::chat(number),
            _ => PeerId::user(number),
        };
        let last = lines.last().cloned();
        Talk {
            chat: Chat {
                peer: PeerRef { id: id.unwrap(), auth: PeerAuth::from_hash(0) },
                name: name.into(),
                preview: last.as_ref().map(|l| l.listed(kind)).unwrap_or_default(),
                date: last.map_or(0, |l| l.date),
                unread,
                kind,
                writable: kind != Kind::Channel,
                pinned,
                muted,
                seen: 900,
                photo: None,
            },
            lines,
        }
    };
    let mut climb = vec![
        line(10, "Marta Lindqvist", "Morning! Are we still on for the ridge walk?", 27 * HOUR),
        line(11, "", "Yes, I would not miss it", 27 * HOUR - 120),
        line(12, "Tomas Reyes", "The forecast says clear until four, then clouds.", 26 * HOUR),
        line(13, "Marta Lindqvist", "Then we start early. Here is the way up: https://example.org/ridge", 26 * HOUR - 60),
        line(14, "Marta Lindqvist", "Bring water, there is none after the hut", 26 * HOUR - 30),
        line(15, "", "Got it. I made a list of what we need, tell me if something is missing", 5 * HOUR),
        line(16, "", "", 5 * HOUR - 20),
        line(17, "Tomas Reyes", "Looks complete. I bring the stove.", 4 * HOUR),
        line(18, "Ines Moreau", "This is from last year, same spot", 3 * HOUR),
        line(19, "Marta Lindqvist", "What a light. Let us be there by nine", 2 * HOUR),
        line(20, "", "Nine it is. I pick up Ines on the way", HOUR),
        line(21, "Tomas Reyes", "See you at the station, seven sharp", 600),
    ];
    mark(&mut climb[3], "https://example.org/ridge", Mark::Link("https://example.org/ridge".into(), false));
    mark(&mut climb[4], "Bring water", Mark::Bold);
    climb[6].media = Some(Media::File { name: "Packing list.pdf".into(), size: 84_210 });
    climb[7].reply = Some(16);
    climb[8].media = Some(Media::Picture { width: 1280, height: 800 });
    climb[8].reactions.push(Reaction { emoji: None, count: 1, mine: false });
    answered(&mut climb[9], &[("❤", 2, true), ("🔥", 1, false)]);
    answered(&mut climb[11], &[("👍", 3, false)]);
    climb[10].reply = Some(19);
    climb[10].edited = true;
    let mut news = vec![line(30, "", "The new reading room opens on Monday, from eight to eight. Everyone is welcome.", 30 * HOUR), line(31, "", "This week: three new maps, and the winter opening hours are here.", 7 * HOUR)];
    news.iter_mut().for_each(|l| (l.mine, l.author, l.held) = (false, "City library".into(), true));
    mark(&mut news[1], "here", Mark::Link("https://example.org/hours".into(), true));
    let june = vec![line(40, "June Okafor", "Did you try the recipe?", 50 * HOUR), line(41, "", "Twice. The second time it even looked like the picture", 49 * HOUR), line(42, "June Okafor", "Ha! The secret is waiting ten minutes before cutting it", 48 * HOUR), line(43, "June Okafor", "Next time I write down the one with lemon", 90)];
    vec![
        talk("Ridge walk", Kind::Group, climb, 1, true, false),
        talk("June Okafor", Kind::Person, june, 2, false, false),
        talk("City library", Kind::Channel, news, 5, false, true),
        talk("Saved messages", Kind::Saved, vec![line(50, "", "Bike lock: ask at the counter for the spare key", 28 * HOUR)], 0, false, false),
        talk("Paolo Conti", Kind::Person, vec![line(60, "Paolo Conti", "The parcel arrived, thank you", 32 * HOUR), line(61, "", "Great, enjoy it", 31 * HOUR)], 0, false, false),
        talk("Choir, second voices", Kind::Group, choir(), 0, false, true),
        talk("Nadia Brandt", Kind::Person, vec![line(80, "", "See you on Friday then", 100 * HOUR)], 0, false, false),
        talk("Workshop keys", Kind::Group, vec![line(90, "Leo Marsh", "I left them in the blue box", 200 * HOUR)], 0, false, false),
    ]
}

/// A sky over two ridges.
fn picture() -> Vec<u8> {
    const W: usize = 960;
    const H: usize = 600;
    let mut bytes = Vec::with_capacity(54 + W * H * 3);
    bytes.extend(b"BM");
    bytes.extend((54 + (W * H * 3) as u32).to_le_bytes());
    bytes.extend([0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
    bytes.extend((W as i32).to_le_bytes());
    bytes.extend((H as i32).to_le_bytes());
    bytes.extend([1, 0, 24, 0]);
    bytes.extend([0; 24]);
    // Rows go from the bottom up, colors are blue, green, red.
    for y in 0..H {
        for x in 0..W {
            let (h, t) = (y as f32 / H as f32, x as f32 / W as f32);
            let far = 0.46 + 0.10 * (t * 7.).sin() + 0.03 * (t * 23.).sin();
            let near = 0.26 + 0.09 * (t * 5. + 2.).sin() + 0.02 * (t * 31.).sin();
            let [r, g, b] = if h < near {
                [38., 62., 74.]
            } else if h < far {
                [84., 112., 138.]
            } else {
                let up = ((h - 0.45) / 0.55).clamp(0., 1.);
                [250. - 120. * up, 196. - 30. * up, 150. + 70. * up]
            };
            bytes.extend([b as u8, g as u8, r as u8]);
        }
    }
    bytes
}

/// `VARCO_CHAT_DEMO_SIGN_IN=1` begins with the sign-in instead.
pub fn known() -> bool {
    std::env::var_os("VARCO_CHAT_DEMO_SIGN_IN").is_none()
}

pub fn start() -> (Sender<Request>, Receiver<Reply>) {
    let (tx, requests) = async_channel::unbounded::<Request>();
    let (replies, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let mut talks = talks();
        let mut next = 1000;
        let say = |reply| drop(replies.send_blocking(reply));
        while let Ok(request) = requests.recv_blocking() {
            let talk = |talks: &mut Vec<Talk>, id: PeerId| talks.iter().position(|t| t.chat.peer.id == id);
            match request {
                Request::Connect { .. } if known() => say(Reply::SignedIn),
                Request::Connect { .. } => say(Reply::Step(Step::Phone)),
                Request::Phone { .. } => say(Reply::Step(Step::Code)),
                Request::Code(_) | Request::Password(_) => say(Reply::SignedIn),
                Request::List => say(Reply::Chats(talks.iter().map(|t| t.chat.clone()).collect())),
                Request::Open(peer) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        let all = &talks[i].lines;
                        let from = all.len().saturating_sub(PAGE);
                        say(Reply::History { peer: peer.id, lines: all[from..].to_vec(), part: Part::Latest { older: from > 0 } });
                        if talks[i].chat.kind == Kind::Channel {
                            say(Reply::Taken(peer.id, vec!["👍".into(), "❤".into(), "🎉".into()]));
                        }
                    }
                }
                Request::Older(peer, before) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        let to = talks[i].lines.partition_point(|l| l.id < before);
                        let from = to.saturating_sub(PAGE);
                        say(Reply::History { peer: peer.id, lines: talks[i].lines[from..to].to_vec(), part: Part::Older { before, more: from > 0 } });
                    }
                }
                Request::Newer(peer, after) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        let from = talks[i].lines.partition_point(|l| l.id <= after);
                        let to = (from + PAGE).min(talks[i].lines.len());
                        say(Reply::History { peer: peer.id, lines: talks[i].lines[from..to].to_vec(), part: Part::Newer { after, more: to < talks[i].lines.len() } });
                    }
                }
                Request::Around(peer, id) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        let at = talks[i].lines.partition_point(|l| l.id < id);
                        let (from, to) = (at.saturating_sub(PAGE), (at + PAGE).min(talks[i].lines.len()));
                        say(Reply::History { peer: peer.id, lines: talks[i].lines[from..to].to_vec(), part: Part::Around { id, older: from > 0, newer: to < talks[i].lines.len() } });
                    }
                }
                Request::Search { peer, words, before } => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        let has = |l: &&Line| l.text.to_lowercase().contains(&words.to_lowercase());
                        let total = talks[i].lines.iter().filter(has).count();
                        let ids = talks[i].lines.iter().rev().filter(has).map(|l| l.id).filter(|id| before.is_none_or(|b| *id < b)).take(20).collect();
                        say(Reply::Searched { peer: peer.id, words, before, ids, total });
                    }
                }
                Request::React { peer, id, emoji } => {
                    if let Some(i) = talk(&mut talks, peer.id) && let Some(line) = talks[i].lines.iter_mut().find(|l| l.id == id) {
                        let mine = line.reactions.iter().find(|r| r.mine).and_then(|r| r.emoji.clone());
                        if let Some(change) = emoji.or(mine) {
                            react(&mut line.reactions, &change);
                        }
                        say(Reply::Reactions { peer: peer.id, id, reactions: line.reactions.clone(), glance: false });
                    }
                }
                Request::Forward { from, id, to } => {
                    let line = talk(&mut talks, from.id).and_then(|i| talks[i].lines.iter().find(|l| l.id == id).cloned());
                    if let (Some(line), Some(i)) = (line, talk(&mut talks, to.id)) {
                        next += 1;
                        let author = if line.author.is_empty() { "Robin Vale".into() } else { line.author.clone() };
                        let sent = Line { id: next, mine: true, author: String::new(), date: now(), forwarded: Some(author), reply: None, reactions: Vec::new(), ..line };
                        talks[i].lines.push(sent.clone());
                        (talks[i].chat.preview, talks[i].chat.date) = (sent.listed(talks[i].chat.kind), sent.date);
                        say(Reply::Forwarded { to: to.id, line: Some(sent) });
                    }
                }
                Request::Read(peer) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        talks[i].chat.unread = 0;
                    }
                }
                Request::Send(letter) => {
                    std::thread::sleep(Duration::from_millis(400));
                    let peer = letter.peer.id;
                    if letter.text.contains("fail") {
                        say(Reply::NotSent { peer, id: letter.id, why: "Telegram does not answer. Check the connection and try again.".into() });
                        continue;
                    }
                    next += 1;
                    let mut sent = line(next, "", &letter.text, 0);
                    sent.reply = letter.reply;
                    if let Some(i) = talk(&mut talks, peer) {
                        talks[i].lines.push(sent.clone());
                        (talks[i].chat.preview, talks[i].chat.date) = (sent.listed(talks[i].chat.kind), sent.date);
                    }
                    say(Reply::Sent { peer, id: letter.id, line: sent });
                    say(Reply::Typing(peer));
                }
                Request::Edit { peer, id, text } => {
                    if let Some(i) = talk(&mut talks, peer.id) && let Some(line) = talks[i].lines.iter_mut().find(|l| l.id == id) {
                        (line.text, line.edited) = (text, true);
                        line.marks.clear();
                        say(Reply::Changed(peer.id, line.clone()));
                    }
                }
                Request::Delete(peer, id) => {
                    if let Some(i) = talk(&mut talks, peer.id) {
                        talks[i].lines.retain(|l| l.id != id);
                        say(Reply::Deleted(None, vec![id]));
                    }
                }
                Request::Picture { peer, id, whole } => say(Reply::Picture { id, peer: peer.id, whole, bytes: Some(picture()) }),
                Request::Save(_, _, place) => {
                    let path = place.or_else(|| Some(free(&downloads()?, "Packing list.pdf"))).filter(|path| {
                        let part = free(path.parent().unwrap_or(path), "Saving.part");
                        std::fs::write(&part, picture()).and_then(|()| Bin::user()?.land(&part, path)).is_ok()
                    });
                    say(Reply::Saved(path));
                }
                Request::Find(words) => say(Reply::Found(words, Vec::new())),
                Request::SignOut => say(Reply::SignedOut),
                _ => {}
            }
        }
    });
    (tx, rx)
}

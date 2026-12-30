//! What the window asks and what comes back, whoever answers.
use std::{ops::Range, path::PathBuf, sync::Arc};

use grammers_session::types::{PeerId, PeerRef};

use crate::vault::Session;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Step {
    Phone,
    Code,
    /// With the hint the person left for themselves.
    Password(Option<String>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Person,
    Saved,
    Group,
    Channel,
}

#[derive(Clone)]
pub struct Chat {
    pub peer: PeerRef,
    pub name: String,
    pub preview: String,
    pub date: i64,
    pub unread: i32,
    pub kind: Kind,
    pub writable: bool,
    pub pinned: bool,
    pub muted: bool,
    /// The last of one's own messages the other side has seen.
    pub seen: i32,
    /// Its picture, when it has one.
    pub photo: Option<i64>,
}

impl varco_chat_core::Conversation for Chat {
    type Id = PeerId;

    fn id(&self) -> PeerId {
        self.peer.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn set_preview(&mut self, text: String) {
        self.preview = text;
    }

    fn set_read(&mut self) {
        self.unread = 0;
    }

    fn pinned(&self) -> bool {
        self.pinned
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Underlined,
    Struck,
    /// Hidden until it is asked for.
    Spoiler,
    /// Where it goes, and whether the text says something else.
    Link(String, bool),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Media {
    Picture { width: i32, height: i32 },
    File { name: String, size: usize },
    /// Something this window can only name.
    Other(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Sent,
    Leaving,
    Failed,
}

#[derive(Clone)]
pub struct Line {
    /// Telegram's. What is still leaving has one above all of them.
    pub id: i64,
    pub mine: bool,
    pub author: String,
    pub text: String,
    /// In bytes of the text, in any order.
    pub marks: Vec<(Range<usize>, Mark)>,
    pub date: i64,
    pub edited: bool,
    pub reply: Option<i64>,
    pub forwarded: Option<String>,
    pub media: Option<Media>,
    /// Something that happened, not something said.
    pub event: bool,
    pub state: State,
}

impl varco_chat_core::Line for Line {
    fn text(&self) -> &str {
        &self.text
    }

    fn id(&self) -> i64 {
        self.id
    }
}

impl Line {
    /// In a few words, for the list, an answer or a notification.
    pub fn summary(&self) -> String {
        if !self.text.trim().is_empty() {
            return varco_chat_core::preview(self.text.trim());
        }
        match &self.media {
            Some(Media::Picture { .. }) => "Picture".into(),
            Some(Media::File { name, .. }) => name.clone(),
            Some(Media::Other(what)) => what.clone(),
            None => "Message".into(),
        }
    }
}

impl Line {
    /// As the list shows it, with who said it where that is not plain.
    pub fn listed(&self, kind: Kind) -> String {
        let said = self.summary();
        match kind {
            _ if self.event => said,
            Kind::Person | Kind::Group if self.mine => format!("You: {said}"),
            Kind::Group if !self.author.is_empty() => format!("{}: {said}", self.author.split(' ').next().unwrap_or_default()),
            _ => said,
        }
    }
}

/// Something to send that is not words.
#[derive(Clone)]
pub enum Parcel {
    File(PathBuf),
    /// Pasted, and in no file.
    Picture(Arc<gpui_kit::Image>),
}

impl Parcel {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Self::Picture(_) => "Pasted picture".into(),
        }
    }
}

pub struct Letter {
    pub peer: PeerRef,
    /// The id its line has until Telegram gives it one.
    pub id: i64,
    pub text: String,
    pub reply: Option<i64>,
    pub parcel: Option<Parcel>,
}

pub enum Request {
    Connect { api_id: i32, session: Option<Session> },
    Phone { number: String, api_hash: String },
    Code(String),
    Password(String),
    List,
    Open(PeerRef),
    Older(PeerRef, i64),
    Read(PeerRef),
    Send(Letter),
    Edit { peer: PeerRef, id: i64, text: String },
    Delete(PeerRef, i64),
    Typing(PeerRef),
    Mute(PeerRef, bool),
    Pin(PeerRef, bool),
    /// To look at, small in the conversation or whole.
    Picture { peer: PeerRef, id: i64, whole: bool },
    Save(PeerRef, i64),
    Face(PeerRef, i64),
    Find(String),
    SignOut,
}

pub enum Reply {
    Step(Step),
    SignedIn,
    SignedOut,
    /// What to keep to be known the next time.
    Session(Session),
    Chats(Vec<Chat>),
    History { peer: PeerId, lines: Vec<Line>, older: bool, more: bool },
    Arrived(PeerId, Line),
    Changed(PeerId, Line),
    /// From a channel, or from any of the others.
    Deleted(Option<PeerId>, Vec<i64>),
    /// Read here, on another device: how many are left.
    Unread(PeerId, i32),
    Seen(PeerId, i32),
    Typing(PeerId),
    Sent { peer: PeerId, id: i64, line: Line },
    NotSent { peer: PeerId, id: i64, why: String },
    Picture { id: i64, peer: PeerId, whole: bool, bytes: Option<Vec<u8>> },
    Saved(Option<PathBuf>),
    Face(PeerId, Vec<u8>),
    Found(String, Vec<Chat>),
    Online(bool),
    Failed(String),
}

/// A name in the folder that nothing there has.
pub fn free(folder: &std::path::Path, name: &str) -> PathBuf {
    let name: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
    let name = match name.trim_start_matches('.').trim() {
        "" => "file",
        name => name,
    };
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    (1..).map(|n| folder.join(if n == 1 { name.to_owned() } else { format!("{stem} ({n}){ending}") })).find(|p| p.symlink_metadata().is_err()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_file_never_replaces_another_nor_leaves_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let name = |n: &str| free(tmp.path(), n).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name("plan.pdf"), "plan.pdf");
        std::fs::write(tmp.path().join("plan.pdf"), "").unwrap();
        assert_eq!(name("plan.pdf"), "plan (2).pdf");
        assert_eq!(name("../../.profile"), "_.._.profile");
        assert_eq!((name(".."), name("a\nb")), ("file".into(), "a_b".into()));
    }
}

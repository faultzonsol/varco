//! What a chat window keeps, apart from how it draws and which service it talks to: the list, the open conversation,
//! its lines and a draft for each. The host has its own types for a conversation and a line, and its own connection.
use std::{collections::HashMap, hash::Hash};

/// The most a Telegram message holds, in the UTF-16 units Telegram counts.
pub const MAX_TEXT: usize = 4096;
const PREVIEW: usize = 100;

/// A conversation in the list.
pub trait Conversation {
    /// Names it across refreshes, whatever its place in the list.
    type Id: Clone + Eq + Hash;
    fn id(&self) -> Self::Id;
    fn name(&self) -> &str;
    /// Its last line changed.
    fn set_preview(&mut self, text: String);
    /// Everything in it has been seen.
    fn set_read(&mut self);
    /// Stays above the others whatever arrives.
    fn pinned(&self) -> bool {
        false
    }

    fn matches(&self, query: &str) -> bool {
        self.name().to_lowercase().contains(&query.trim().to_lowercase())
    }
}

/// A message in the open conversation.
pub trait Line {
    fn text(&self) -> &str;
    /// Its place in the conversation, growing with time. A host that only ever shows whole histories needs none.
    fn id(&self) -> i64 {
        0
    }
}

pub struct Inbox<C: Conversation, L> {
    pub chats: Vec<C>,
    pub current: Option<C::Id>,
    pub messages: Vec<L>,
    drafts: HashMap<C::Id, String>,
}

impl<C: Conversation, L> Default for Inbox<C, L> {
    fn default() -> Self {
        Self {
            chats: Vec::new(),
            current: None,
            messages: Vec::new(),
            drafts: HashMap::new(),
        }
    }
}

impl<C: Conversation, L: Line> Inbox<C, L> {
    pub fn selected(&self) -> Option<&C> {
        self.chats.iter().find(|c| Some(c.id()) == self.current)
    }

    /// The conversation Enter opens from the search field.
    pub fn first_match(&self, query: &str) -> Option<&C> {
        self.chats.iter().find(|c| c.matches(query))
    }

    /// A fresh list. Closes the open conversation, keeping `written` as its draft, when it is no longer there:
    /// the answer is whether it did.
    pub fn set_chats(&mut self, chats: Vec<C>, written: String) -> bool {
        self.chats = chats;
        let gone = self.current.is_some() && self.selected().is_none();
        if gone {
            self.save_draft(written);
            self.current = None;
            self.messages.clear();
        }
        gone
    }

    /// Moves to another conversation: `written` stays with the one left, and the answer is what was being written in
    /// the new one. None when it is the open one already.
    pub fn switch(&mut self, id: C::Id, written: String) -> Option<String> {
        if self.current.as_ref() == Some(&id) {
            return None;
        }
        self.save_draft(written);
        self.messages.clear();
        let draft = self.drafts.remove(&id).unwrap_or_default();
        self.current = Some(id);
        Some(draft)
    }

    pub fn set_history(&mut self, id: C::Id, lines: Vec<L>, read: bool) {
        self.messages = lines;
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id() == id) {
            if read {
                chat.set_read();
            }
            if let Some(last) = self.messages.last() {
                chat.set_preview(preview(last.text()));
            }
        }
        self.current = Some(id);
    }

    /// A line that arrived or changed: it takes the place of the one with its id, or its own among the others.
    /// The answer is where it is, and whether it is new.
    pub fn put(&mut self, line: L) -> (usize, bool) {
        match self.messages.binary_search_by_key(&line.id(), L::id) {
            Ok(at) => {
                self.messages[at] = line;
                (at, false)
            }
            Err(at) => {
                self.messages.insert(at, line);
                (at, true)
            }
        }
    }

    /// Lines from before the ones here. The answer is how many were not here already.
    pub fn put_older(&mut self, mut lines: Vec<L>) -> usize {
        if let Some(first) = self.messages.first().map(L::id) {
            lines.retain(|l| l.id() < first);
        }
        let added = lines.len();
        self.messages.splice(0..0, lines);
        added
    }

    /// Brings a conversation where something happened to the top, under the pinned ones.
    pub fn raise(&mut self, id: &C::Id) {
        let Some(from) = self.chats.iter().position(|c| c.id() == *id) else { return };
        if self.chats[from].pinned() {
            return;
        }
        let to = self.chats.iter().take_while(|c| c.pinned()).count();
        if to < from {
            self.chats[to..=from].rotate_right(1);
        }
    }

    pub fn save_draft(&mut self, draft: String) {
        if let Some(id) = self.current.clone() {
            if draft.is_empty() {
                self.drafts.remove(&id);
            } else {
                self.drafts.insert(id, draft);
            }
        }
    }

    pub fn draft(&self, id: &C::Id) -> Option<&str> {
        self.drafts.get(id).map(String::as_str)
    }
}

/// The first line of a message, as the list shows it.
pub fn preview(text: &str) -> String {
    text.lines().next().unwrap_or_default().chars().take(PREVIEW).collect()
}

/// The sender of a line, when saying it adds something: in a group, on the lines of others.
pub fn named<'a>(mine: bool, author: &'a str, chat: &str) -> Option<&'a str> {
    (!mine && !author.is_empty() && author != chat).then_some(author)
}

/// Whether Telegram takes it in one message.
pub fn fits(text: &str) -> bool {
    text.encode_utf16().count() <= MAX_TEXT
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Chat(u8, u32, String);

    impl Conversation for Chat {
        type Id = u8;
        fn id(&self) -> u8 {
            self.0
        }
        fn name(&self) -> &str {
            ["Nobody", "Caffè 1", "Caffè 2"][self.0 as usize]
        }
        fn set_preview(&mut self, text: String) {
            self.2 = text;
        }
        fn set_read(&mut self) {
            self.1 = 0;
        }
    }

    impl Line for &str {
        fn text(&self) -> &str {
            self
        }
    }

    fn chats(ids: &[u8]) -> Vec<Chat> {
        ids.iter().map(|id| Chat(*id, 2, String::new())).collect()
    }

    #[test]
    fn draft_and_read_status_follow_the_conversation_even_after_sorting() {
        let mut inbox: Inbox<Chat, &str> = Inbox { chats: chats(&[1, 2]), ..Default::default() };
        assert_eq!(inbox.first_match(" CAFFÈ 2 ").unwrap().0, 2);
        assert!(!inbox.chats[0].matches("2"));
        assert_eq!(inbox.switch(1, "lost".into()), Some(String::new()));
        inbox.set_history(1, vec!["one", "two\nmore"], true);
        inbox.chats.reverse();
        let open = inbox.selected().unwrap();
        assert_eq!((open.1, open.2.as_str()), (0, "two"));
        assert_eq!(inbox.switch(2, "Draft".into()), Some(String::new()));
        inbox.set_history(2, vec![], false);
        assert_eq!(inbox.selected().unwrap().1, 2);
        assert_eq!(inbox.draft(&1), Some("Draft"));
        assert_eq!(inbox.draft(&2), None);
        assert_eq!(inbox.switch(2, "typing".into()), None);
        assert_eq!(inbox.switch(1, "typing".into()).as_deref(), Some("Draft"));
        assert_eq!(inbox.draft(&2), Some("typing"));
    }

    #[test]
    fn a_conversation_no_longer_listed_closes_and_keeps_its_draft() {
        let mut inbox: Inbox<Chat, &str> = Inbox::default();
        inbox.set_history(1, vec!["one"], true);
        assert!(!inbox.set_chats(chats(&[2, 1]), "Draft".into()));
        assert_eq!(inbox.messages.len(), 1);
        assert!(inbox.set_chats(chats(&[2]), "Draft".into()));
        assert!(inbox.current.is_none() && inbox.messages.is_empty());
        assert_eq!(inbox.draft(&1), Some("Draft"));
    }

    struct Said(i64, &'static str);

    impl Line for Said {
        fn text(&self) -> &str {
            self.1
        }
        fn id(&self) -> i64 {
            self.0
        }
    }

    #[test]
    fn lines_find_their_place_and_a_conversation_rises() {
        let mut inbox: Inbox<Chat, Said> = Inbox { chats: chats(&[0, 1, 2]), ..Default::default() };
        assert_eq!(inbox.put(Said(5, "five")), (0, true));
        assert_eq!(inbox.put(Said(9, "nine")), (1, true));
        assert_eq!(inbox.put(Said(7, "seven")), (1, true));
        assert_eq!(inbox.put(Said(9, "edited")), (2, false));
        assert_eq!(inbox.put_older(vec![Said(3, "three"), Said(5, "again")]), 1);
        assert_eq!(inbox.messages.iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(3, "three"), (5, "five"), (7, "seven"), (9, "edited")]);
        inbox.raise(&2);
        assert_eq!(inbox.chats.iter().map(|c| c.0).collect::<Vec<_>>(), [2, 0, 1]);
    }

    #[test]
    fn length_counts_as_telegram_does_and_names_only_where_they_help() {
        assert!(fits(&"a".repeat(MAX_TEXT)));
        assert!(!fits(&"😀".repeat(MAX_TEXT / 2 + 1)));
        assert_eq!(preview(&"é".repeat(200)).chars().count(), PREVIEW);
        assert_eq!(named(false, "Ann", "Team"), Some("Ann"));
        assert_eq!(named(false, "Ann", "Ann"), None);
        assert_eq!(named(true, "Ann", "Team"), None);
    }
}

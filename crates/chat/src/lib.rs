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

    fn matches(&self, query: &str) -> bool {
        self.name().to_lowercase().contains(&query.trim().to_lowercase())
    }
}

/// A message in the open conversation.
pub trait Line {
    fn text(&self) -> &str;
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

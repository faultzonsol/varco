//! The Activity inbox (`/api/inbox`, the `inbox` plugin): one list, newest
//! first, of what needs the person on the Desk: chats of theirs whose turn
//! ended (with a preview of the reply), open questions and plans, tasks in
//! Needs you, chats that failed. Read, unread and cleared are kept by hq per
//! person, so the web, the app and the phone show the same dot. The live
//! stream says one of the person's windows changed them with an update of type
//! `inbox` ([`crate::DeskUpdate::Other`]); a turn that ends, a failure and an
//! ask move it too.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::Client;
use crate::de;
use crate::error::Result;
use crate::models::{Ask, RunId, RunStatus, Timestamp};
use crate::stream::DeskUpdate;

/// What an entry is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// A chat's turn ended.
    #[default]
    Done,
    Failed,
    Question,
    Plan,
    /// A task in Needs you.
    Task,
    #[serde(other)]
    Other,
}

impl InboxKind {
    /// In words, as the web and the phone say it.
    pub fn label(self) -> &'static str {
        match self {
            InboxKind::Done => "Done",
            InboxKind::Failed => "Failed",
            InboxKind::Question => "Asks you",
            InboxKind::Plan => "Plan to approve",
            InboxKind::Task => "Needs you",
            InboxKind::Other => "",
        }
    }

    /// Something to answer or decide (rather than to read).
    pub fn to_answer(self) -> bool {
        matches!(
            self,
            InboxKind::Question | InboxKind::Plan | InboxKind::Task
        )
    }
}

/// The bot whose chat it is.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InboxBot {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub picture: String,
}

/// The task of a Needs-you entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InboxItem {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub priority: u8,
}

/// One entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InboxEntry {
    /// `run:<id>`, `ask:<id>` or `item:<id>`: what read, unread and clear name.
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    pub kind: InboxKind,
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    /// A line of what it says: the reply's first sentence, the error, the
    /// question, the plan's title.
    #[serde(deserialize_with = "de::nullable")]
    pub preview: String,
    /// The chat to open (a task's: the chat that owns it, if any).
    pub run: Option<RunId>,
    pub bot: Option<InboxBot>,
    /// The question or plan, to answer in place.
    pub ask: Option<Ask>,
    pub item: Option<InboxItem>,
    #[serde(deserialize_with = "de::flag")]
    pub unread: bool,
    /// Its chat is private now.
    #[serde(deserialize_with = "de::flag")]
    pub private: bool,
}

/// `GET /api/inbox`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Inbox {
    #[serde(deserialize_with = "de::nullable")]
    pub entries: Vec<InboxEntry>,
    #[serde(deserialize_with = "de::nullable")]
    pub unread: u64,
}

/// What a mark does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxOp {
    Read,
    Unread,
    /// Off the list until something new happens to it.
    Clear,
}

/// The stream updates after which a client reads the inbox again: a turn
/// that ends, a run that fails, a question that comes or goes, a plugin
/// turned on or off, and the person's own marks from another window.
pub fn moves_inbox(u: &DeskUpdate) -> bool {
    match u {
        DeskUpdate::Run(r) => matches!(r.status, RunStatus::Waiting | RunStatus::Failed),
        DeskUpdate::Ask(_) | DeskUpdate::Plugins(_) => true,
        DeskUpdate::Other { kind, .. } => kind == "inbox",
        _ => false,
    }
}

impl InboxEntry {
    /// The chat whose own entry this is (its finished turn or failure; not a
    /// question or a task).
    pub fn chat_run(&self) -> Option<RunId> {
        self.key.strip_prefix("run:").and_then(|n| n.parse().ok())
    }
}

impl Client {
    /// `GET /api/inbox`: what needs this person, newest first.
    pub async fn inbox(&self) -> Result<Inbox> {
        self.get("/api/inbox", &[]).await
    }

    /// `POST /api/inbox`: read, unread or clear entries by key; with no keys
    /// and `Read` or `Clear`, every entry. Returns the inbox after.
    pub async fn inbox_mark(&self, op: InboxOp, keys: &[String]) -> Result<Inbox> {
        let body = if keys.is_empty() {
            json!({ "op": op, "all": true })
        } else {
            json!({ "op": op, "keys": keys })
        };
        self.post("/api/inbox", &body).await
    }

    /// `POST /api/inbox/runs/<id>/read`: a chat was opened, its finished
    /// turn and its questions are read.
    pub async fn inbox_read_run(&self, run: RunId) -> Result<Inbox> {
        self.post(&format!("/api/inbox/runs/{run}/read"), &json!({}))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_from_hq() {
        let b: Inbox = serde_json::from_value(json!({
            "unread": 2,
            "entries": [
                { "key": "ask:7", "kind": "question", "at": "2026-12-08T09:00:00.000Z", "title": "Partners page", "project": "demo.example",
                  "preview": "Which image?", "run": 41, "bot": null, "item": null, "unread": true,
                  "ask": { "id": 7, "run": 41, "kind": "question", "status": "open", "questions": [{ "question": "Which image?", "options": [{ "label": "Logo" }] }],
                           "created_by": "owner", "created_at": "2026-12-08T09:00:00.000Z", "project": "demo.example", "run_title": "Partners page" } },
                { "key": "item:3", "kind": "task", "at": "2026-12-08T08:00:00.000Z", "title": "Stop-loss", "project": "team.example", "preview": "2% or 3%?",
                  "run": null, "bot": { "id": 1, "name": "Ops", "picture": "🤖" }, "ask": null, "item": { "id": 3, "title": "Stop-loss", "status": "needs_you", "priority": 1 }, "unread": false },
                { "key": "run:40", "kind": "done", "at": "2026-12-08T07:00:00.000Z", "title": "Notes", "project": null, "preview": "Done", "run": 40, "unread": true },
                { "key": "run:9", "kind": "someday", "title": "?" }
            ]
        }))
        .unwrap();
        assert_eq!(b.unread, 2);
        let ask = b.entries[0].ask.as_ref().unwrap();
        assert_eq!(
            (ask.id, ask.questions.len(), b.entries[0].kind.label()),
            (7, 1, "Asks you")
        );
        assert_eq!(b.entries[1].item.as_ref().unwrap().id, 3);
        assert!(b.entries[1].kind.to_answer() && !b.entries[2].kind.to_answer());
        assert_eq!(b.entries[3].kind, InboxKind::Other);
        assert_eq!(
            (b.entries[2].chat_run(), b.entries[0].chat_run()),
            (Some(40), None)
        );
    }

    #[test]
    fn what_moves_the_inbox() {
        let run = |status| {
            DeskUpdate::Run(Box::new(crate::Run {
                status,
                ..Default::default()
            }))
        };
        assert!(moves_inbox(&run(RunStatus::Waiting)));
        assert!(moves_inbox(&run(RunStatus::Failed)));
        assert!(!moves_inbox(&run(RunStatus::Running)));
        assert!(moves_inbox(&DeskUpdate::Other {
            kind: "inbox".into(),
            raw: json!({})
        }));
        assert!(!moves_inbox(&DeskUpdate::Other {
            kind: "bot".into(),
            raw: json!({})
        }));
    }
}

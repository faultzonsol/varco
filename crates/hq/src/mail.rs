//! hq's team mail (`/api/mail`): one mailbox per project address, threads in
//! folders, sending held five seconds so it can be undone. Every call
//! answers with the whole snapshot again, so the caller just swaps it in.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::client::{Client, New};
use crate::de;
use crate::error::Result;
use crate::models::Timestamp;

/// Everything the mail page shows, in one read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MailSnapshot {
    #[serde(deserialize_with = "de::nullable")]
    pub mailboxes: Vec<Mailbox>,
    #[serde(deserialize_with = "de::nullable")]
    pub labels: Vec<MailLabel>,
    #[serde(deserialize_with = "de::nullable")]
    pub teammates: Vec<MailTeammate>,
    /// Newest first (by last change).
    #[serde(deserialize_with = "de::nullable")]
    pub threads: Vec<MailThread>,
    /// After a send: the thread it went into.
    #[serde(deserialize_with = "de::opt_string")]
    pub focus: Option<String>,
    /// After a send: the message still held (undoable for five seconds).
    #[serde(rename = "lastHeld", deserialize_with = "de::opt_string")]
    pub last_held: Option<String>,
    /// After an undo: the draft the message came from.
    pub compose: Option<MailDraft>,
}

/// An address hq reads and sends as, owned by a project.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mailbox {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub project_name: String,
    /// `#rrggbb`.
    #[serde(deserialize_with = "de::nullable")]
    pub color: String,
    #[serde(deserialize_with = "de::nullable")]
    pub address: String,
    #[serde(deserialize_with = "de::nullable")]
    pub display_name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub signature: String,
    #[serde(deserialize_with = "de::flag")]
    pub can_send: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MailLabel {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MailTeammate {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub email: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MailThread {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub mailbox_id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub subject: String,
    /// `inbox`, `sent`, `drafts`, `archive`, `spam`, `trash`, `snoozed`.
    #[serde(deserialize_with = "de::nullable")]
    pub folder: String,
    #[serde(deserialize_with = "de::flag")]
    pub unread: bool,
    #[serde(deserialize_with = "de::flag")]
    pub starred: bool,
    #[serde(deserialize_with = "de::ts")]
    pub snooze_until: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub labels: Vec<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub assignee_id: Option<String>,
    /// A reply or a new mail being written in it.
    pub draft: Option<MailDraft>,
    /// Oldest first.
    #[serde(deserialize_with = "de::nullable")]
    pub messages: Vec<MailMessage>,
}

impl MailThread {
    pub fn last(&self) -> Option<&MailMessage> {
        self.messages.iter().rev().find(|m| m.kind != "note")
    }

    /// When anything last arrived or went out in it.
    pub fn at(&self) -> Option<Timestamp> {
        self.messages.iter().filter_map(|m| m.at).max()
    }

    /// The time its row shows and is sorted by, as on the web: when a snoozed
    /// one comes back, else [`Self::at`].
    pub fn listed_at(&self) -> Option<Timestamp> {
        self.snooze_until.filter(|_| self.folder == "snoozed").or_else(|| self.at())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MailMessage {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    /// `mail`, or `note` (a teammate's note on the thread, never sent).
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    pub from: MailPerson,
    #[serde(deserialize_with = "de::nullable")]
    pub to: Vec<MailPerson>,
    #[serde(deserialize_with = "de::nullable")]
    pub cc: Vec<MailPerson>,
    #[serde(deserialize_with = "de::nullable")]
    pub bcc: Vec<MailPerson>,
    /// Who the sender asks to answer, when it is somebody else.
    #[serde(deserialize_with = "de::nullable")]
    pub reply_to: Vec<MailPerson>,
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub body: String,
    #[serde(deserialize_with = "de::flag")]
    pub outbound: bool,
    /// Outbound: how each recipient's copy is doing.
    #[serde(deserialize_with = "de::nullable")]
    pub delivery: Vec<MailDelivery>,
    #[serde(deserialize_with = "de::nullable")]
    pub attachments: Vec<MailAttachment>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MailPerson {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub email: String,
}

impl MailPerson {
    /// The name, or the address when there is none.
    pub fn label(&self) -> &str {
        // Display names arrive quoted, sometimes half (`Support"`).
        let name = self
            .name
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim();
        if name.is_empty() || name == self.email {
            &self.email
        } else {
            name
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MailDelivery {
    #[serde(deserialize_with = "de::nullable")]
    pub email: String,
    /// `held`, `sending`, `queued`, `accepted`, `delivered`, `deferred`,
    /// `bounced`, `rejected`, `complaint`, or `unknown`: it may or may not
    /// have gone out, and the act `send-again` (`message`) sends it again.
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MailAttachment {
    /// `GET /api/mail/files/{id}`; none: hq did not keep it, and `size`
    /// says why. A draft names its files by it.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub size: String,
    /// In a draft: the file itself.
    #[serde(deserialize_with = "de::opt_string", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A mail being written: what `/api/mail/send` takes, and what a draft
/// keeps (same shape as hq's web).
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MailDraft {
    /// `new`, `reply`, `replyAll`, `forward` or `note`.
    #[serde(deserialize_with = "de::nullable")]
    pub mode: String,
    /// The mailbox it goes out from.
    #[serde(deserialize_with = "de::nullable")]
    pub from_id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub to: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub cc: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub bcc: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub subject: String,
    #[serde(deserialize_with = "de::nullable")]
    pub body: String,
    #[serde(deserialize_with = "de::flag")]
    pub show_cc: bool,
    #[serde(deserialize_with = "de::flag")]
    pub show_bcc: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub attachments: Vec<MailAttachment>,
}

impl Client {
    /// `GET /api/mail`: every mailbox and the last 500 threads, whole.
    pub async fn mail(&self, etag: Option<&str>) -> Result<New<MailSnapshot>> {
        self.get_new("/api/mail", &[], etag).await
    }

    /// `POST /api/mail/act`: `{op, ids, ...}`, where op is `star` (toggles
    /// all of `ids`), `read` (`unread`), `move` (`folder`), `label`
    /// (`labelId`), `assign`, `delete`, `draft` (`draft`, `threadId`) or
    /// `discard-draft` (`threadId`).
    pub async fn mail_act(&self, action: &Value) -> Result<MailSnapshot> {
        self.post("/api/mail/act", action).await
    }

    /// `POST /api/mail/send`: held five seconds (see [`Client::mail_undo`]),
    /// then sent; a reply goes into `thread`. The draft it was `written_in`
    /// goes once it is sent; one that cannot go stays, the mail went.
    pub async fn mail_send(
        &self,
        draft: &MailDraft,
        thread: Option<&str>,
        written_in: Option<&str>,
    ) -> Result<MailSnapshot> {
        let sent: MailSnapshot = self
            .post(
                "/api/mail/send",
                &json!({ "draft": draft, "threadId": thread }),
            )
            .await?;
        let Some(id) = written_in else {
            return Ok(sent);
        };
        let discard = json!({ "op": "discard-draft", "threadId": id });
        Ok(match self.mail_act(&discard).await {
            Ok(snap) => MailSnapshot {
                last_held: sent.last_held,
                focus: sent.focus,
                ..snap
            },
            Err(_) => sent,
        })
    }

    /// `POST /api/mail/undo`: takes back a message still held.
    pub async fn mail_undo(&self, message: &str) -> Result<MailSnapshot> {
        self.post("/api/mail/undo", &json!({ "messageId": message }))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snoozed_thread_is_listed_when_it_comes_back() {
        let mut t: MailThread = serde_json::from_value(json!({
            "id": "t1", "folder": "snoozed", "snoozeUntil": "2026-12-27T08:00:00Z",
            "messages": [{ "id": "m1", "kind": "mail", "at": "2026-12-20T08:00:00Z" }]
        }))
        .unwrap();
        assert_eq!(t.listed_at(), t.snooze_until);
        // Back in the inbox its last message counts.
        t.folder = "inbox".into();
        assert_eq!(t.listed_at(), t.at());
    }
}

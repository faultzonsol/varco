//! Bots (`/api/bots`, the `bots` plugin): agents with a name, a purpose and a
//! memory of their own, beside the Desk's dispatcher (which stays as it is).
//! Each keeps a Home Chat, a dispatch run that is never closed for idle time
//! ([`Bot::home`]); [`Client::bot_chat`] opens it (or a new one, or a side
//! chat). Who it is and what it remembers are hq notes (`bots/<slug>/soul`,
//! `bots/<slug>/memory`). A bot's chats carry `bot_id` ([`crate::Run::bot_id`])
//! and are never the Desk's own conversation. The live stream says a bot
//! changed with an update of type `bot` ([`crate::DeskUpdate::Other`]).

use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::client::Client;
use crate::de;
use crate::error::Result;
use crate::models::{Run, RunId, Timestamp};

/// One bot, as `GET /api/bots` lists it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Bot {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub slug: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// An emoji, or an https image address; empty: its initial.
    #[serde(deserialize_with = "de::nullable")]
    pub picture: String,
    #[serde(deserialize_with = "de::nullable")]
    pub purpose: String,
    /// `None`: the whole workspace.
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub agent: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub model: Option<String>,
    /// agent | report
    #[serde(deserialize_with = "de::nullable")]
    pub access: String,
    #[serde(deserialize_with = "de::flag")]
    pub paused: bool,
    /// new | idle | working | asking | paused
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    /// Its open Home Chat, if it has one.
    pub home: Option<BotChat>,
    /// What it is doing, in plain words, for its sidebar row ("Replying",
    /// "Waiting for 2 agents", "Waiting for your answer", "Idle", "Paused").
    #[serde(deserialize_with = "de::nullable")]
    pub line: String,
    /// What waits for the person: open questions and plans of its runs, and
    /// tasks in Needs you.
    #[serde(deserialize_with = "de::nullable")]
    pub needs_you: u64,
    /// Its open Suggestions (look-around).
    #[serde(deserialize_with = "de::nullable")]
    pub suggestions: u64,
    /// The agents its chats started that are at work.
    #[serde(deserialize_with = "de::nullable")]
    pub workers: u64,
    /// When one of its chats last moved.
    #[serde(deserialize_with = "de::ts")]
    pub active_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// Seen by a teammate on its "who can ask" list: [`Bot::home`] is their
    /// own latest chat with it, and they cannot change it.
    #[serde(deserialize_with = "de::flag")]
    pub guest: bool,
    /// Its look-around: how often, when it looked, whether it is looking now.
    pub look: BotLook,
}

/// A bot's look-around (`look` in [`Bot`]): on weekdays between 08 and 20,
/// every `every` hours (0: off), a read-only run that writes Suggestions.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotLook {
    #[serde(deserialize_with = "de::nullable")]
    pub every: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub focus: String,
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub next: Option<Timestamp>,
    #[serde(deserialize_with = "de::flag")]
    pub working: bool,
}

/// One Suggestion of a bot: Start sends `ask` to its Home Chat
/// ([`Client::bot_suggestion`]); Dismiss is never suggested again.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotSuggestion {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub why: String,
    #[serde(deserialize_with = "de::nullable")]
    pub ask: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub link: Option<String>,
}

/// What [`Client::bot_suggestion`] did: `run` is the Home Chat a Start went to.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SuggestionDone {
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    pub run: Option<RunId>,
}

/// A chat of a bot, in [`Bot::home`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotChat {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
}

impl Bot {
    /// What it is doing, in plain words, for its row.
    pub fn state_label(&self) -> &'static str {
        match self.state.as_str() {
            "paused" => "Paused",
            "asking" => "Asking you",
            "working" => "Working",
            "idle" => "Ready",
            _ => "No chat yet",
        }
    }

    /// Its row's status line: hq's, else the state in a word (an hq from
    /// before the line).
    pub fn status_line(&self) -> &str {
        if self.line.is_empty() {
            self.state_label()
        } else {
            &self.line
        }
    }

    /// Its picture as text: the emoji, else its initial (an image address
    /// reads as the initial too).
    pub fn face(&self) -> String {
        let p = self.picture.trim();
        if !p.is_empty() && !p.starts_with("https://") {
            return p.to_owned();
        }
        self.name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default()
    }
}

/// Which chat [`Client::bot_chat`] opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BotChatKind {
    /// Its Home Chat, opened when it has none.
    #[default]
    Home,
    /// Ends the Home Chat and opens a fresh one (it rereads soul and memory).
    New,
    /// A side chat beside the Home Chat.
    Side,
}

impl Client {
    /// `GET /api/bots`: every bot this login can see, by name.
    pub async fn bots(&self) -> Result<Vec<Bot>> {
        self.get("/api/bots", &[]).await
    }

    /// `POST /api/bots/<slug>/chat`: the run of the chat it opened (or of the
    /// Home Chat already open).
    pub async fn bot_chat(&self, slug: &str, kind: BotChatKind) -> Result<Run> {
        let body = match kind {
            BotChatKind::Home => json!({}),
            BotChatKind::New => json!({ "new": true }),
            BotChatKind::Side => json!({ "side": true }),
        };
        self.post(
            &format!("/api/bots/{}/chat", crate::client::encode_component(slug)),
            &body,
        )
        .await
    }

    /// `POST /api/bots/<slug>/look`: it looks around now (a read-only run).
    pub async fn bot_look(&self, slug: &str) -> Result<Run> {
        self.post(
            &format!("/api/bots/{}/look", crate::client::encode_component(slug)),
            &json!({}),
        )
        .await
    }

    /// `POST /api/bots/<slug>/suggestions/<id>`: Start (`start`: its ask goes
    /// to the Home Chat) or Dismiss.
    pub async fn bot_suggestion(&self, slug: &str, id: u64, start: bool) -> Result<SuggestionDone> {
        self.post(
            &format!(
                "/api/bots/{}/suggestions/{id}",
                crate::client::encode_component(slug)
            ),
            &json!({ "action": if start { "start" } else { "dismiss" } }),
        )
        .await
    }

    /// `POST /api/bots/<slug>/chat` with `text`: a message to its Home Chat
    /// (opened when it has none); the run of that chat.
    pub async fn bot_message(&self, slug: &str, text: &str, files: Vec<String>) -> Result<Run> {
        let mut body = json!({ "text": text });
        if !files.is_empty() {
            body["files"] = json!(files);
        }
        self.post(
            &format!("/api/bots/{}/chat", crate::client::encode_component(slug)),
            &body,
        )
        .await
    }
}

/// A bot's right panel (`GET /api/bots/<slug>/panel`, reference/orca-study
/// B2): its open questions and plans, its tasks by state, Suggestions, what
/// comes next, its workers and its chats.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotPanel {
    #[serde(deserialize_with = "de::nullable")]
    pub bot: String,
    /// The login sets it up (else a teammate on its list: no upkeep).
    #[serde(deserialize_with = "de::flag")]
    pub owner: bool,
    #[serde(deserialize_with = "de::flag")]
    pub paused: bool,
    /// Open questions and plans of its runs (relays left out), answered in
    /// place.
    #[serde(deserialize_with = "de::nullable")]
    pub asks: Vec<crate::models::Ask>,
    pub tasks: BotTasks,
    #[serde(deserialize_with = "de::nullable")]
    pub suggestions: Vec<BotSuggestion>,
    #[serde(deserialize_with = "de::ts")]
    pub looked_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::flag")]
    pub looking: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub upcoming: Vec<BotUpcoming>,
    /// The agents its chats started: the ones at work first, then the latest
    /// ended.
    #[serde(deserialize_with = "de::nullable")]
    pub workers: Vec<BotWorker>,
    #[serde(deserialize_with = "de::nullable")]
    pub working: u64,
    /// Its chats: Home Chat first, then the open ones, then the closed.
    #[serde(deserialize_with = "de::nullable")]
    pub chats: Vec<BotPanelChat>,
}

/// Its tasks (the ones its runs own or work on), by state.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotTasks {
    #[serde(deserialize_with = "de::nullable")]
    pub needs_you: Vec<BotTask>,
    #[serde(deserialize_with = "de::nullable")]
    pub in_progress: Vec<BotTask>,
    /// Waiting (each with what it waits on) first, then todo and backlog.
    #[serde(deserialize_with = "de::nullable")]
    pub planned: Vec<BotTask>,
    /// The latest closed.
    #[serde(deserialize_with = "de::nullable")]
    pub closed: Vec<BotTask>,
    #[serde(deserialize_with = "de::nullable")]
    pub closed_total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotTask {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub project: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub wait_note: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub snoozed_until: Option<Timestamp>,
    #[serde(deserialize_with = "de::opt_string")]
    pub done_means: Option<String>,
    /// The agent at work on it.
    pub run: Option<RunId>,
    #[serde(deserialize_with = "de::nullable")]
    pub prs: Vec<BotTaskPr>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub closed_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotTaskPr {
    #[serde(deserialize_with = "de::nullable")]
    pub url: String,
    /// open | merged | closed
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
}

/// What it does next: a look-around, a memory tidy.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotUpcoming {
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub what: String,
    /// look | tidy
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
}

/// An agent one of its chats started: Stop with [`Client::stop`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotWorker {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    pub chat: Option<RunId>,
    #[serde(deserialize_with = "de::opt_string")]
    pub branch: Option<String>,
    /// Its progress note while it works.
    #[serde(deserialize_with = "de::opt_string")]
    pub note: Option<String>,
    /// succeeded | failed, once it said.
    #[serde(deserialize_with = "de::opt_string")]
    pub outcome: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub changed: u64,
    /// Its last reply, cut, once it ended a turn.
    #[serde(deserialize_with = "de::opt_string")]
    pub result: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
}

impl BotWorker {
    pub fn is_live(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }
}

/// A chat of the bot, with the agents it started.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotPanelChat {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::flag")]
    pub home: bool,
    /// look | tidy: its upkeep's runs.
    #[serde(deserialize_with = "de::opt_string")]
    pub job: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub by: String,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub agents: Vec<BotPanelAgent>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotPanelAgent {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
}

/// Its soul and memory (`GET /api/bots/<slug>/notes`), for the Files tab.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotNotes {
    #[serde(deserialize_with = "de::flag")]
    pub may_edit: bool,
    pub soul: BotNote,
    pub memory: BotNote,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BotNote {
    #[serde(deserialize_with = "de::nullable")]
    pub slug: String,
    #[serde(deserialize_with = "de::nullable")]
    pub body: String,
    #[serde(deserialize_with = "de::nullable")]
    pub revision: u64,
    #[serde(deserialize_with = "de::opt_string")]
    pub updated_by: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
}

impl Client {
    /// `GET /api/bots/<slug>/panel`: its right panel.
    pub async fn bot_panel(&self, slug: &str) -> Result<BotPanel> {
        self.get(
            &format!("/api/bots/{}/panel", crate::client::encode_component(slug)),
            &[],
        )
        .await
    }

    /// `GET /api/bots/<slug>/notes`: its soul and memory.
    pub async fn bot_notes(&self, slug: &str) -> Result<BotNotes> {
        self.get(
            &format!("/api/bots/{}/notes", crate::client::encode_component(slug)),
            &[],
        )
        .await
    }

    /// `PUT /api/bots/<slug>/notes/<soul|memory>`: writes it, refused when
    /// it changed since `revision`.
    pub async fn save_bot_note(&self, slug: &str, which: &str, body: &str, revision: u64) -> Result<BotNotes> {
        self.send_body(
            Method::PUT,
            &format!(
                "/api/bots/{}/notes/{which}",
                crate::client::encode_component(slug)
            ),
            &json!({ "body": body, "revision": revision }),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_from_hq() {
        let b: Bot = serde_json::from_value(json!({
            "id": 3, "slug": "ops", "name": "Ops", "picture": "", "purpose": "Keeps the servers up.",
            "project": null, "agent": null, "model": null, "access": "agent", "paused": 0, "state": "idle",
            "home": { "id": 41, "title": "Ops", "status": "waiting", "home": true, "updated_at": "2026-12-08T09:00:00.000Z" },
            "notes": { "soul": "bots/ops/soul" }, "created_by": "admin"
        }))
        .unwrap();
        assert_eq!(
            (b.home.as_ref().unwrap().id, b.paused),
            (41, false)
        );
        assert_eq!((b.face(), b.state_label()), ("O".to_string(), "Ready"));
        assert_eq!((b.status_line(), b.needs_you), ("Ready", 0));
        let b: Bot = serde_json::from_value(json!({
            "slug": "ops", "name": "Ops", "state": "idle", "line": "Waiting for 2 agents",
            "needs_you": 1, "suggestions": 2, "workers": 2, "active_at": "2026-12-08T09:00:00.000Z"
        }))
        .unwrap();
        assert_eq!(
            (
                b.status_line(),
                b.needs_you,
                b.suggestions,
                b.workers,
                b.active_at.is_some()
            ),
            ("Waiting for 2 agents", 1, 2, 2, true)
        );
        let run: Run =
            serde_json::from_value(json!({ "id": 41, "mode": "dispatch", "bot_id": 3 })).unwrap();
        assert_eq!(run.bot_id, Some(3));
    }

    #[test]
    fn upkeep_from_hq() {
        let b: Bot = serde_json::from_value(json!({
            "slug": "ops", "name": "Ops",
            "look": { "every": 4, "focus": "", "timezone": "Europe/Rome", "next": "2026-12-08T11:00:00.000Z", "at": null, "run": null, "working": false }
        }))
        .unwrap();
        assert_eq!(
            (b.look.every, b.look.next.is_some(), b.look.at),
            (4, true, None)
        );
        // An hq from before the upkeep.
        let old: Bot = serde_json::from_value(json!({ "slug": "ops", "name": "Ops" })).unwrap();
        assert_eq!(old.look.every, 0);
        let done: SuggestionDone =
            serde_json::from_value(json!({ "ok": true, "status": "started", "run": 41 })).unwrap();
        assert_eq!(done.run, Some(41));
    }
    #[test]
    fn panel_from_hq() {
        let p: BotPanel = serde_json::from_value(json!({
            "bot": "ops", "owner": true, "paused": false,
            "asks": [{ "id": 4, "run": 41, "kind": "question", "status": "open", "questions": [{ "question": "Which?", "options": [{ "label": "A" }] }], "run_title": "Ops" }],
            "tasks": { "needs_you": [], "in_progress": [{ "id": 2, "project": "demo", "title": "Fix it", "status": "wip", "run": 43, "prs": [{ "url": "https://github.com/a/b/pull/1", "state": "open" }] }],
              "planned": [{ "id": 3, "title": "Bump", "status": "waiting", "wait_note": "PR merged" }], "closed": [], "closed_total": 4 },
            "suggestions": [{ "id": 7, "title": "Disk at 90%", "why": "df says so", "ask": "Free space.", "link": null, "created_at": "2026-12-08T09:00:00.000Z" }], "looked_at": null, "looking": false,
            "upcoming": [{ "at": "2026-12-08T11:00:00.000Z", "what": "Looks around", "kind": "look" }],
            "workers": [{ "id": 43, "title": "Fix it", "status": "running", "agent": "claude", "chat": 41, "note": "tests pass", "outcome": null, "changed": 0, "result": null }],
            "working": 1,
            "chats": [{ "id": 41, "title": "Ops", "status": "waiting", "home": true, "job": null, "by": "admin", "agents": [{ "id": 43, "title": "Fix it", "status": "running", "agent": "claude" }] }]
        }))
        .unwrap();
        assert_eq!((p.asks[0].id, p.asks[0].questions.len()), (4, 1));
        assert_eq!((p.tasks.in_progress[0].run, p.tasks.closed_total), (Some(43), 4));
        assert_eq!(p.tasks.planned[0].wait_note.as_deref(), Some("PR merged"));
        assert_eq!((p.workers[0].is_live(), p.workers[0].note.as_deref()), (true, Some("tests pass")));
        assert_eq!((p.chats[0].home, p.chats[0].agents.len()), (true, 1));
        assert!(p.upcoming[0].at.is_some());
        assert_eq!((p.suggestions[0].id, p.suggestions[0].link.clone()), (7, None));
        let n: BotNotes = serde_json::from_value(json!({ "may_edit": true, "soul": { "slug": "bots/ops/soul", "body": "# Ops", "revision": 2 }, "memory": { "slug": "bots/ops/memory", "body": "", "revision": 0 } })).unwrap();
        assert_eq!((n.soul.revision, n.memory.body.as_str()), (2, ""));
    }
}

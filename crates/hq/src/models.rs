//! Response models. Every struct is lenient: missing fields take defaults,
//! `null` strings/lists become empty, unknown enum values are kept in
//! `Other(..)`, and free-form JSON (`meta`, `open`, ...) stays a
//! [`serde_json::Value`].

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::de::{self, string_enum};

pub type RunId = u64;
pub type AskId = u64;
pub type Timestamp = DateTime<Utc>;

string_enum! {
    /// `done` is how a run is closed; `waiting` means its turn ended and it
    /// waits for a message (or an answer to an ask).
    pub enum RunStatus {
        Queued = "queued",
        Running = "running",
        Waiting = "waiting",
        Done = "done",
        Failed = "failed",
        Stopped = "stopped",
        Interrupted = "interrupted",
    }
}

impl RunStatus {
    /// What `GET /api/desk/runs?open=1` returns: not done, failed or stopped.
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Waiting | Self::Interrupted
        )
    }

    /// The agent is working right now.
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }

    /// In the Desk's words; what a waiting run asks comes before them
    /// (`brains_desk::status_label`).
    pub fn label(&self) -> &'static str {
        match self {
            Self::Queued => "Waiting to start",
            Self::Running => "Working",
            Self::Waiting => "Turn ended",
            Self::Done => "Closed",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
            Self::Interrupted => "Interrupted",
            Self::Other(_) => "Unknown",
        }
    }
}

/// A task's status in words, the web's own (`STATUS_LABEL`, web/state.ts).
pub fn task_status_label(status: &str) -> &str {
    match status {
        "backlog" => "Later",
        "todo" => "To do",
        "wip" => "In progress",
        "needs_you" => "Needs you",
        "waiting" => "Waiting",
        "review" => "In review",
        "done" => "Done",
        "dropped" => "Dropped",
        other => other,
    }
}

/// A task's priority in words.
pub fn task_priority_label(priority: i64) -> &'static str {
    match priority {
        0 => "Urgent",
        1 => "High",
        2 => "Normal",
        _ => "Low",
    }
}

string_enum! {
    /// `work`: an agent on a task. `dispatch`: a Desk conversation that
    /// starts and steers other runs.
    pub enum RunMode { Work = "work", Dispatch = "dispatch" }
}

string_enum! {
    /// `agent`: full permissions. `report`: read only.
    pub enum Access { Agent = "agent", Report = "report" }
}

string_enum! {
    /// `desk`: started from the Desk/API. Any other value lands in `Other`
    /// (older hqs also had `session`, CLI sessions mirrored onto the Desk).
    pub enum Origin { Desk = "desk" }
}

string_enum! {
    pub enum EventKind {
        User = "user",
        Text = "text",
        Tool = "tool",
        Output = "output",
        /// The model's thinking, where its harness hands it out.
        Thinking = "thinking",
        Result = "result",
        Status = "status",
        Switch = "switch",
        Note = "note",
        Error = "error",
    }
}

string_enum! {
    pub enum AskKind { Question = "question", Plan = "plan" }
}

string_enum! {
    pub enum AskStatus { Open = "open", Answered = "answered", Closed = "closed" }
}

string_enum! {
    pub enum Decision { Approve = "approve", Change = "change", Reject = "reject" }
}

/// `GET /releases/manifest.json`: the newest release of the desktop app
/// (written by the brainscodes repo's `scripts/release.ps1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub notes: Option<String>,
    /// Package name (`brains-<version>-windows-x86_64.zip`) → its hash.
    #[serde(default)]
    pub files: std::collections::BTreeMap<String, ReleaseFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReleaseFile {
    pub sha256: String,
    #[serde(default)]
    pub size: Option<u64>,
}

/// `GET /health`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    #[serde(deserialize_with = "de::flag")]
    pub ok: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub version: String,
}

/// `GET /api/me`. `projects`/`harnesses` are `None` when unrestricted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Me {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub scopes: Vec<String>,
    pub projects: Option<Vec<String>>,
    pub harnesses: Option<Vec<String>>,
    /// The plugins on in this hq (`mail`…); `None` from an hq that has no
    /// plugins yet, where everything is on.
    pub plugins: Option<Vec<String>>,
    /// The conversations that count as every dev's in the Desk (empty from
    /// an hq without the setting).
    pub shared: DeskShared,
    /// This hq's name and public address (#2964); `None` from an hq from
    /// before names.
    pub hq: Option<HqIdentity>,
    /// Their Desk runs use only the AI accounts they add themself (#3245):
    /// they manage those on the Agents page without being admin.
    pub own_accounts: bool,
}

/// `hq` in `GET /api/me`: what this hq is called (`None`: no name, its
/// address shows) and the address people reach it by, whichever address
/// this app signed in with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HqIdentity {
    #[serde(deserialize_with = "de::opt_string")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub url: String,
}

/// `GET /api/desk/settings/shared`: the projects (team.example, handled by more
/// than one dev) and the keys (the hq's own `admin`, the one CLI, MCP and
/// agents use) whose conversations count as every dev's in the Desk's
/// sidebar, not only their starter's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeskShared {
    #[serde(deserialize_with = "de::nullable")]
    pub projects: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub owners: Vec<String>,
}

impl Me {
    /// hq's `can` (`src/domain/core.ts`): the scope, on a project they see.
    pub fn can(&self, scope: &str, project: Option<&str>) -> bool {
        let has = |s: &str| self.scopes.iter().any(|x| x == s);
        has("admin")
            || has(scope)
                && match (project, &self.projects) {
                    (Some(p), Some(mine)) => mine.iter().any(|m| m == p),
                    _ => true,
                }
    }

    /// An activity entry or a comment they may change: their own, or
    /// anyone's for an admin.
    pub fn can_change(&self, author: &str, project: Option<&str>) -> bool {
        self.can("write", project) && (author == self.name || self.can("admin", None))
    }

    /// A Desk chat, or a message in it, they may delete: one they started,
    /// or anyone's for an admin (`src/domain/deskdelete.ts`).
    pub fn can_delete_run(&self, run: &Run) -> bool {
        // One an agent started is of whoever that agent's chat is of (hq's chatOf).
        let of = run.meta["chat_of"].as_str().unwrap_or(&run.created_by);
        of == self.name || self.can("admin", None)
    }

    /// A plugin is on in this hq (an hq from before plugins has every one on).
    pub fn has_plugin(&self, id: &str) -> bool {
        self.plugins
            .as_ref()
            .is_none_or(|on| on.iter().any(|p| p == id))
    }
}

/// One of hq's plugins (`GET /api/plugins`): a feature an admin turns on or
/// off for the whole hq.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plugin {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// What it does, in plain words.
    #[serde(deserialize_with = "de::nullable")]
    pub summary: String,
    #[serde(deserialize_with = "de::flag")]
    pub on: bool,
}

/// One entry of `GET /api/projects?all=1`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    #[serde(deserialize_with = "de::nullable")]
    pub slug: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub tagline: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub summary: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub repo: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub modules: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub position: i64,
    /// Open work item counts, e.g. `{"todo": 14, "wip": 1}`.
    pub open: Value,
    #[serde(deserialize_with = "de::opt_string")]
    pub icon: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub created_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub last_activity: Option<Timestamp>,
}

/// A harness/model/effort choice, as in a run's `fallback` list and
/// `switches`. A bare string is read as the agent name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PickRepr")]
pub struct AgentPick {
    pub agent: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PickRepr {
    Name(String),
    Full {
        #[serde(default, deserialize_with = "de::nullable")]
        agent: String,
        #[serde(default, deserialize_with = "de::opt_string")]
        model: Option<String>,
        #[serde(default, deserialize_with = "de::opt_string")]
        effort: Option<String>,
    },
    Junk(#[allow(dead_code)] serde::de::IgnoredAny),
}

impl From<PickRepr> for AgentPick {
    fn from(r: PickRepr) -> Self {
        match r {
            PickRepr::Name(agent) => AgentPick {
                agent,
                ..Default::default()
            },
            PickRepr::Full {
                agent,
                model,
                effort,
            } => AgentPick {
                agent,
                model,
                effort,
            },
            PickRepr::Junk(_) => AgentPick::default(),
        }
    }
}

/// A switch of harness/model during a run (quota, refusal, ...).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switch {
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    pub from: AgentPick,
    pub to: AgentPick,
    /// e.g. `quota`, `refusal`.
    #[serde(deserialize_with = "de::nullable")]
    pub trigger: String,
    #[serde(deserialize_with = "de::nullable")]
    pub reason: String,
}

/// The latest event of a run, as included in the run list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunLast {
    pub kind: EventKind,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
}

/// A file uploaded to the Desk (`POST /api/desk/files`), also found in
/// `meta.files` of runs and `user` events, and of `text` and `result`
/// events for the images an agent showed (hq's runner uploads them).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileRef {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// MIME type.
    #[serde(rename = "type", deserialize_with = "de::nullable")]
    pub content_type: String,
    #[serde(deserialize_with = "de::nullable")]
    pub size: u64,
}

fn files_in(meta: &Value) -> Vec<FileRef> {
    meta.get("files")
        .and_then(|f| serde_json::from_value(f.clone()).ok())
        .unwrap_or_default()
}

/// How much of the current model's context window the last turn used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub window_tokens: u64,
    pub percent: u32,
}

/// A Desk run.
///
/// From `GET /api/desk/runs` it also carries `last` and its *open* asks;
/// from `GET /api/desk/runs/:id` (see [`RunDetail`]) *all* its asks; from the
/// live stream neither.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub runner: String,
    /// `None`: the whole workspace.
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    /// Harness, e.g. `claude-kernel`, `codex-kernel`, `grok-kernel`.
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub model: Option<String>,
    /// Null until the harness reports both a token count and a window.
    pub context_usage: Option<ContextUsage>,
    #[serde(deserialize_with = "de::opt_string")]
    pub effort: Option<String>,
    pub mode: RunMode,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub brief: String,
    pub status: RunStatus,
    #[serde(deserialize_with = "de::opt_string")]
    pub session_id: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub worktree: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub branch: Option<String>,
    /// The agent's last answer.
    #[serde(deserialize_with = "de::nullable")]
    pub result: String,
    /// Free-form (reason, closed_by, files, host, cwd, ...).
    pub meta: Value,
    /// Work item id, when the run works on one.
    #[serde(deserialize_with = "de::opt_id")]
    pub item: Option<u64>,
    /// The run that started this one; reports go back to it.
    #[serde(deserialize_with = "de::opt_id")]
    pub parent: Option<RunId>,
    /// Report back to the parent when done.
    #[serde(deserialize_with = "de::flag")]
    pub notify: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub depth: u32,
    pub access: Access,
    pub origin: Origin,
    /// Harnesses to fall back to, in order.
    #[serde(deserialize_with = "de::nullable")]
    pub fallback: Vec<AgentPick>,
    #[serde(deserialize_with = "de::nullable")]
    pub switches: Vec<Switch>,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    #[serde(deserialize_with = "de::ts")]
    pub created_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub ended_at: Option<Timestamp>,
    /// Only in the run list.
    pub last: Option<RunLast>,
    #[serde(deserialize_with = "de::nullable")]
    pub asks: Vec<Ask>,
    /// Messages in its queue on the runner, not yet given to the agent:
    /// shown above the composer, changed or taken back until a turn takes them.
    #[serde(deserialize_with = "de::nullable")]
    pub pending: Vec<Queued>,
    /// The bot whose chat it is (the `bots` plugin): never the Desk's own
    /// conversation.
    #[serde(deserialize_with = "de::opt_id")]
    pub bot_id: Option<u64>,
    /// When it was pinned (#2053): a pinned chat sits on top of its
    /// project's section (#2109), and hq never closes it for idle time.
    #[serde(deserialize_with = "de::opt_string")]
    pub pinned_at: Option<String>,
    /// Its open waits (the `schedules` plugin): the ones it set or that wake
    /// it, still on and not fired, soonest first ("checks back in 23h").
    #[serde(deserialize_with = "de::nullable")]
    pub waits: Vec<RunWait>,
    /// Not for the list (#3086): an automation's precheck, which runs without
    /// an agent and opens no chat. hq leaves it out of
    /// `GET /api/desk/runs`; on the stream it takes the row away.
    #[serde(deserialize_with = "de::flag")]
    pub hidden: bool,
    /// Privacy (the `privacy` plugin): the private stretch it is in now,
    /// numbered from 1; 0: off. Each time it is turned on is a stretch of
    /// its own.
    #[serde(deserialize_with = "de::nullable")]
    pub private: u32,
    /// Its first message was written in private.
    #[serde(deserialize_with = "de::flag")]
    pub brief_private: bool,
    /// Its last private stretch that is over: the one Privacy can go on
    /// with ([`crate::Client::set_privacy`]). Not while it is in it.
    pub last_private: Option<LastPrivate>,
}

/// A private stretch that is over ([`Run::last_private`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastPrivate {
    pub n: u32,
    /// When it was left.
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
}

/// An open wait of a run ([`Run::waits`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunWait {
    /// The automation's id.
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// pr | at | event | mail | cron
    #[serde(deserialize_with = "de::nullable")]
    pub trigger: String,
    /// What it waits for, in words ("When acme/shop#12 has checks finish").
    #[serde(deserialize_with = "de::nullable")]
    pub when: String,
    /// Its deadline or next time; `None`: only an event wakes it.
    #[serde(deserialize_with = "de::ts")]
    pub next_at: Option<Timestamp>,
    /// The task it was set for.
    #[serde(deserialize_with = "de::opt_id")]
    pub item: Option<u64>,
}

/// A message waiting in a run's queue (`Run::pending`); `id` is its steer command.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queued {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::opt_string")]
    pub from: Option<String>,
    /// How many files go with it.
    #[serde(deserialize_with = "de::nullable")]
    pub files: u32,
    /// Those files (runners from #3015 on): an edit of the card brings them
    /// back.
    #[serde(default, deserialize_with = "de::nullable")]
    pub attached: Vec<FileRef>,
    /// It answers a question: the answer alone, which the card shows and
    /// Edit puts in the prompt (`text` is what the agent will read).
    #[serde(deserialize_with = "de::opt_string")]
    pub answer: Option<String>,
}

impl Run {
    /// Files attached to the brief (`meta.files`).
    pub fn files(&self) -> Vec<FileRef> {
        files_in(&self.meta)
    }

    /// The first event number of the run (`meta.events_from`): after its
    /// brief was rewritten ([`crate::Client::rewind`]) its events start after
    /// the ones dropped, so the brief shows before that one, not before 1.
    pub fn events_from(&self) -> u64 {
        self.meta
            .get("events_from")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1)
    }

    /// When its messages were last rewritten and last deleted (`meta`): a
    /// change says that events held from before are not all there any more.
    pub(crate) fn rewritten(&self) -> (Option<&Value>, Option<&Value>) {
        (self.meta.get("rewound_upto"), self.meta.get("forgot_at"))
    }

    pub(crate) fn keep_rewritten(&mut self, old: &Run) {
        let Some(meta) = self.meta.as_object_mut() else { return };
        for key in ["rewound_upto", "forgot_at"] {
            match old.meta.get(key) {
                Some(v) => meta.insert(key.to_owned(), v.clone()),
                None => meta.remove(key),
            };
        }
    }

    /// `meta.reason` (why it stopped/was closed), when present.
    pub fn reason(&self) -> Option<&str> {
        self.meta.get("reason").and_then(Value::as_str)
    }

    /// The automation that started it (`meta.automation`), if one did.
    pub fn automation(&self) -> Option<RunAutomation> {
        serde_json::from_value(self.meta.get("automation")?.clone())
            .ok()
            .filter(|a: &RunAutomation| a.id > 0)
    }

    /// The line the run wrote on where its work is (`meta.note`, hq_desk_act
    /// note), cleared when a turn starts.
    pub fn progress_note(&self) -> Option<&str> {
        self.meta
            .get("note")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    /// The message the person would likely write next, as the harness wrote it
    /// after the turn (`meta.suggestion`, Claude Code), cleared when a turn
    /// starts.
    pub fn suggestion(&self) -> Option<&str> {
        self.meta
            .get("suggestion")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// What filled the context at the end of the last turn, by kind, largest
    /// first (`meta.context`, Claude Code); empty when its harness does not
    /// say.
    pub fn context_parts(&self) -> Vec<(String, u64)> {
        let mut parts: Vec<(String, u64)> = self
            .meta
            .get("context")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p.get("name")?.as_str()?.to_owned(), p.get("tokens")?.as_u64()?)))
            .filter(|(_, tokens)| *tokens > 0)
            .collect();
        parts.sort_by_key(|(_, tokens)| std::cmp::Reverse(*tokens));
        parts
    }

    /// How the run said its work ended (`meta.outcome`): `succeeded` | `failed`.
    pub fn outcome(&self) -> Option<&str> {
        self.meta.get("outcome").and_then(Value::as_str)
    }

    /// The files its branch changed, as the runner saw them at the turn's end
    /// (`meta.changed`).
    pub fn changed_files(&self) -> Vec<String> {
        self.meta
            .get("changed")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default()
    }

    /// Whether its last turn ended quiet (`[quiet]`: nobody waits for it).
    pub fn quiet(&self) -> bool {
        self.meta.get("quiet").and_then(Value::as_bool).unwrap_or(false)
    }
}

/// The automation a run was started by ([`Run::automation`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunAutomation {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// scheduled | manual | event | mail
    #[serde(deserialize_with = "de::nullable")]
    pub trigger: String,
    /// On events or mail: how many it was started for.
    #[serde(deserialize_with = "de::nullable")]
    pub count: u64,
}

impl RunAutomation {
    /// "on a schedule", "by hand", "for 3 events", "for a message".
    pub fn why(&self) -> String {
        let n = self.count.max(1);
        match self.trigger.as_str() {
            "manual" => "by hand".into(),
            "event" if n > 1 => format!("for {n} events"),
            "event" => "for an event".into(),
            "mail" if n > 1 => format!("for {n} messages"),
            "mail" => "for a message".into(),
            _ => "on its schedule".into(),
        }
    }
}

/// `GET /api/desk/runs/:id`: the run, a page of its events, and all its asks
/// (in `run.asks`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunDetail {
    #[serde(flatten)]
    pub run: Run,
    #[serde(deserialize_with = "de::nullable")]
    pub events: Vec<Event>,
    #[serde(deserialize_with = "de::nullable")]
    pub total_events: u64,
    #[serde(deserialize_with = "de::flag")]
    pub runner_online: bool,
    /// The changes the run made to tasks, oldest first (its chat shows them
    /// as lines of chips).
    #[serde(deserialize_with = "de::nullable")]
    pub tasks: Vec<TaskChange>,
}

/// One change a Desk run made to a task (`tasks` of a run, the stream's
/// `task` update): `did` is `added`, `moved` (to `to`), `asked`, `closed`,
/// `dropped`, `linked`, `commented`, `pr` or `changed`; `status` is the
/// task's status now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskChange {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub item: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub did: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub to: Option<String>,
}

/// `POST /api/desk/runs`: the new run, plus a warning (e.g. the runner is
/// offline) when there is one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatedRun {
    #[serde(flatten)]
    pub run: Run,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub warning: Option<String>,
}

/// One entry of a run's transcript. `seq` is per run, from 1, contiguous.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub seq: u64,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
    pub kind: EventKind,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
    /// Kind-specific: `status` → `{status, reason?, worktree?, branch?}`;
    /// `user` → `{from, ask?, files?}`; `tool`/`output` → `{call, code?,
    /// failed?}`; `result` → `{ok, cost_usd?, turns?, duration_ms?, usage?,
    /// agent?}`; `switch` → `{from, to, trigger, reason, detail?}`.
    pub meta: Value,
    /// The private stretch it was said in ([`Run::private`]); 0: none.
    #[serde(deserialize_with = "de::nullable")]
    pub private: u32,
}

impl Event {
    /// For `status` events: the new run status.
    pub fn status(&self) -> Option<RunStatus> {
        self.meta
            .get("status")
            .and_then(Value::as_str)
            .map(RunStatus::from)
    }

    /// For `user` events: who wrote it (`admin`, `hq` for reports, ...).
    pub fn from(&self) -> Option<&str> {
        self.meta.get("from").and_then(Value::as_str)
    }

    /// For `user` events that carry the answer to an ask.
    pub fn ask_id(&self) -> Option<AskId> {
        self.meta.get("ask").and_then(de::id_of)
    }

    /// Files attached to a `user` event.
    pub fn files(&self) -> Vec<FileRef> {
        files_in(&self.meta)
    }
}

/// A choice offered by a question.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskOption {
    #[serde(deserialize_with = "de::nullable")]
    pub label: String,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// The option the asking agent recommends (`hq_desk_ask recommended`).
    #[serde(
        deserialize_with = "de::flag",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub recommended: bool,
    /// Markdown shown under the option while it is picked.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    #[serde(deserialize_with = "de::nullable")]
    pub question: String,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub header: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub options: Vec<AskOption>,
    /// Several options may be chosen.
    #[serde(deserialize_with = "de::flag")]
    pub multi: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub title: Option<String>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub summary: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub steps: Vec<String>,
}

/// The answer to one question: chosen labels and/or free text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuestionAnswer {
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub choices: Vec<String>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub other: Option<String>,
    /// No answer on purpose: this question is left to the agent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dismiss: bool,
}

/// A comment on one step of a plan (`step` is 1-based).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepComment {
    #[serde(deserialize_with = "de::nullable")]
    pub step: u32,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
}

/// How an ask was answered (or why it was closed).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskReply {
    /// Question asks: one entry per question, in order.
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub answers: Vec<QuestionAnswer>,
    /// Plan asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub comments: Vec<StepComment>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub comment: Option<String>,
    /// Answered with a plain message instead.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub message: Option<String>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub text: Option<String>,
    /// Set when the ask was closed without an answer: the reason.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub closed: Option<String>,
}

/// A question or plan an agent put on the Desk.
///
/// The server sends `questions` (question asks) or `plan` (plan asks) at the
/// top level; a `content` object holding either is accepted too.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "AskRepr")]
pub struct Ask {
    pub id: AskId,
    pub run: RunId,
    pub kind: AskKind,
    pub status: AskStatus,
    /// The run's last event seq when the ask was made (place it after that).
    pub after_seq: Option<u64>,
    /// e.g. `tool`.
    pub source: Option<String>,
    /// The child ask this one relays to a parent run.
    pub relay_of: Option<AskId>,
    /// The run that originally asked, for relayed asks.
    pub from_run: Option<RunId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    pub reply: Option<AskReply>,
    pub created_by: String,
    pub answered_by: Option<String>,
    pub created_at: Option<Timestamp>,
    pub answered_at: Option<Timestamp>,
    /// The run stopped until the answer (`wait`); otherwise it goes on
    /// meanwhile.
    pub wait: bool,
    /// The asking run's project, title, agent and status: sent by
    /// `GET /api/desk/asks` and `GET /api/desk/asks/:id`, not on the stream.
    pub project: Option<String>,
    pub run_title: Option<String>,
    pub agent: Option<String>,
    pub run_status: Option<String>,
    /// The private stretch it was asked in ([`Run::private`]); 0: none.
    pub private: u32,
}

impl Ask {
    pub fn is_open(&self) -> bool {
        self.status == AskStatus::Open
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AskRepr {
    #[serde(deserialize_with = "de::opt_id")]
    id: Option<u64>,
    #[serde(deserialize_with = "de::opt_id")]
    run: Option<u64>,
    kind: AskKind,
    status: AskStatus,
    #[serde(deserialize_with = "de::opt_id")]
    after_seq: Option<u64>,
    #[serde(deserialize_with = "de::opt_string")]
    source: Option<String>,
    #[serde(deserialize_with = "de::opt_id")]
    relay_of: Option<u64>,
    #[serde(deserialize_with = "de::opt_id")]
    from_run: Option<u64>,
    #[serde(deserialize_with = "de::nullable")]
    questions: Vec<Question>,
    plan: Option<Plan>,
    content: Value,
    reply: Option<AskReply>,
    #[serde(deserialize_with = "de::nullable")]
    created_by: String,
    #[serde(deserialize_with = "de::opt_string")]
    answered_by: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    created_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    answered_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::flag")]
    wait: bool,
    #[serde(deserialize_with = "de::opt_string")]
    project: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    run_title: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    agent: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    run_status: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    private: u32,
}

impl From<AskRepr> for Ask {
    fn from(r: AskRepr) -> Self {
        let mut questions = r.questions;
        let mut plan = r.plan;
        if questions.is_empty() && plan.is_none() && r.content.is_object() {
            if let Some(q) = r.content.get("questions") {
                questions = serde_json::from_value(q.clone()).unwrap_or_default();
            } else if r.content.get("steps").is_some() {
                plan = serde_json::from_value(r.content.clone()).ok();
            }
        }
        Ask {
            id: r.id.unwrap_or_default(),
            run: r.run.unwrap_or_default(),
            kind: r.kind,
            status: r.status,
            after_seq: r.after_seq,
            source: r.source,
            relay_of: r.relay_of,
            from_run: r.from_run,
            questions,
            plan,
            reply: r.reply,
            created_by: r.created_by,
            answered_by: r.answered_by,
            created_at: r.created_at,
            answered_at: r.answered_at,
            wait: r.wait
                || r.content
                    .get("wait")
                    .is_some_and(|w| w.as_bool() == Some(true)),
            project: r.project,
            run_title: r.run_title,
            agent: r.agent,
            run_status: r.run_status,
            private: r.private,
        }
    }
}

/// `GET /api/desk/runs/:id/deletion`: what deleting a chat takes with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deletion {
    /// The agents under it, which go too.
    #[serde(deserialize_with = "de::nullable")]
    pub agents: u64,
    /// Those of them, and itself, at work now.
    #[serde(deserialize_with = "de::nullable")]
    pub working: Vec<DeletionRun>,
    /// The waits and automations that would wake it: they go too.
    #[serde(deserialize_with = "de::nullable")]
    pub waits: Vec<String>,
    /// The folders that stay on their machine: work that is not on GitHub, or
    /// that git cannot tell about.
    #[serde(deserialize_with = "de::nullable")]
    pub kept: Vec<KeptFolder>,
    /// The machines that did not answer.
    #[serde(deserialize_with = "de::nullable")]
    pub unknown: Vec<String>,
    /// Where the terminal session it was taken over from stays.
    #[serde(deserialize_with = "de::nullable")]
    pub terminal: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeletionRun {
    #[serde(deserialize_with = "de::nullable")]
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptFolder {
    #[serde(deserialize_with = "de::nullable")]
    pub path: String,
    #[serde(deserialize_with = "de::nullable")]
    pub why: String,
    #[serde(deserialize_with = "de::nullable")]
    pub runner: String,
}

/// `POST /api/desk/runs/:id/steer`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteerResult {
    #[serde(deserialize_with = "de::flag")]
    pub ok: bool,
}

/// `POST /api/desk/asks/:id/answer`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnswerResult {
    #[serde(deserialize_with = "de::flag")]
    pub ok: bool,
    pub ask: Option<Ask>,
    /// The run the answer went to.
    #[serde(deserialize_with = "de::opt_id")]
    pub run: Option<RunId>,
    /// The message the agent receives.
    #[serde(deserialize_with = "de::opt_string")]
    pub text: Option<String>,
}

/// A usage window of a harness subscription (e.g. the weekly limit).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageWindow {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    pub used_percent: Option<f64>,
    #[serde(deserialize_with = "de::ts")]
    pub resets_at: Option<Timestamp>,
}

/// A harness subscription's usage, as the runner last read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessUsage {
    #[serde(deserialize_with = "de::opt_string")]
    pub plan: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub windows: Vec<UsageWindow>,
    #[serde(deserialize_with = "de::flag")]
    pub limited: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub note: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub checked_at: Option<Timestamp>,
    /// The account of the subscription new runs start on, when the runner
    /// holds several (hq's `runner/logins.ts`): the figures above are its.
    #[serde(deserialize_with = "de::opt_string")]
    pub login: Option<String>,
    /// Every account of the subscription on the runner, in the order runs
    /// use them; empty from a runner with one account (or from before).
    #[serde(deserialize_with = "de::nullable")]
    pub logins: Vec<LoginUsage>,
    /// Why it cannot take a run now, as the runner says (`at its limit`,
    /// `hit a limit: …`, `signed out`); `None` when it can (hq's
    /// `runner/usage.ts` accountState, #2610).
    #[serde(deserialize_with = "de::opt_string")]
    pub blocked: Option<String>,
    /// When it comes back: the reset its provider gave.
    #[serde(deserialize_with = "de::ts")]
    pub back_at: Option<Timestamp>,
    /// When the runner tries it again, the provider having said no time.
    #[serde(deserialize_with = "de::ts")]
    pub retry_at: Option<Timestamp>,
}

/// What is left of one account of a subscription on a runner, as the runner
/// last read it (one entry of [`HarnessUsage::logins`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoginUsage {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    /// How people name it: its label, else "main" or "account 2".
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub plan: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub windows: Vec<UsageWindow>,
    #[serde(deserialize_with = "de::flag")]
    pub limited: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub note: Option<String>,
    /// Why it cannot take a run now, as the runner says (`at its limit`,
    /// `hit a limit: …`, `signed out`); `None` when it can (hq's
    /// `runner/usage.ts` accountState, #2610).
    #[serde(deserialize_with = "de::opt_string")]
    pub blocked: Option<String>,
    /// When it comes back: the reset its provider gave.
    #[serde(deserialize_with = "de::ts")]
    pub back_at: Option<Timestamp>,
    /// When the runner tries it again, the provider having said no time.
    #[serde(deserialize_with = "de::ts")]
    pub retry_at: Option<Timestamp>,
}

/// The id of a subscription's first account on a runner: the CLI's own home
/// (`~/.codex`, `~/.claude`…), which cannot be removed from hq.
pub const MAIN_LOGIN: &str = "main";

/// How a sign-in on one account is told apart from the others of the same
/// CLI: the CLI's name for the main account (as before there were several),
/// `cli#id` for another (`codex#a2`). [`split_login_key`] reads it back.
pub fn login_key(cli: &str, login: Option<&str>) -> String {
    match login {
        Some(id) if id != MAIN_LOGIN && !id.is_empty() => format!("{cli}#{id}"),
        _ => cli.to_owned(),
    }
}

/// The CLI and the account of a [`login_key`] (`None`: the main one).
pub fn split_login_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('#') {
        Some((cli, id)) => (cli, Some(id)),
        None => (key, None),
    }
}

/// One account of a harness's subscription on a runner, as hq's catalog and
/// usage show it (hq's `runner/logins.ts`): a run starts on the first with
/// room in this order and, when its account hits its limit, goes on with
/// the next one of the same harness before any other way out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessLogin {
    /// [`MAIN_LOGIN`], or the id the runner gave it (`a2`, `a3`…).
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub label: Option<String>,
    /// How people name it: its label, else "main" or "account 2".
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::flag")]
    pub signed_in: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub detail: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub problem: Option<String>,
    /// How to sign it in from a terminal on the machine, for the CLIs the
    /// Desk cannot sign in (Claude, Antigravity), while it is signed out.
    #[serde(deserialize_with = "de::opt_string")]
    pub terminal: Option<String>,
    /// Percent left of its plan; `None` when unknown.
    pub left: Option<f64>,
    #[serde(deserialize_with = "de::flag")]
    pub limited: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub plan: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub windows: Vec<UsageWindow>,
    /// The account new runs start on.
    #[serde(deserialize_with = "de::flag")]
    pub current: bool,
    /// Why it cannot take a run now, as the runner says (`at its limit`,
    /// `hit a limit: …`, `signed out`); `None` when it can (hq's
    /// `runner/usage.ts` accountState, #2610).
    #[serde(deserialize_with = "de::opt_string")]
    pub blocked: Option<String>,
    /// When it comes back: the reset its provider gave.
    #[serde(deserialize_with = "de::ts")]
    pub back_at: Option<Timestamp>,
    /// When the runner tries it again, the provider having said no time.
    #[serde(deserialize_with = "de::ts")]
    pub retry_at: Option<Timestamp>,
}

impl HarnessLogin {
    pub fn is_main(&self) -> bool {
        self.id == MAIN_LOGIN
    }
}

impl HarnessUsage {
    /// Percent left in the tightest window, when known.
    pub fn percent_left(&self) -> Option<f64> {
        self.windows
            .iter()
            .filter_map(|w| w.used_percent)
            .reduce(f64::max)
            .map(|used| (100.0 - used).max(0.0))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// Thinking efforts this model accepts (may be empty).
    #[serde(deserialize_with = "de::nullable")]
    pub efforts: Vec<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub default_effort: Option<String>,
    /// The model's canonical key, the same on every harness that offers it
    /// (`claude-opus-5`), when hq sends one.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub key: Option<String>,
    /// Who makes the model (`anthropic`, `openai`, `xai`…), when hq sends it.
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub vendor: Option<String>,
}

/// One harness offering a [`CatalogModel`]: the harness and the id it knows
/// the model by (`xai/grok-4.7` on a pay-per-use host, `opus` on a CLI).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogOffer {
    #[serde(alias = "harness", deserialize_with = "de::nullable")]
    pub agent: String,
    #[serde(alias = "model", deserialize_with = "de::nullable")]
    pub id: String,
    /// The offer's own thinking levels; `None`: the harness's model entry's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<String>,
}

/// A runner's catalog seen model-first (hq's `models`, when it sends them):
/// one entry per model, whichever harnesses offer it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogModel {
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub vendor: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub offers: Vec<CatalogOffer>,
}

/// One harness on a runner, from `GET /api/desk/catalog`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Harness {
    #[serde(deserialize_with = "de::flag")]
    pub signed_in: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub problem: Option<String>,
    pub usage: Option<HarnessUsage>,
    #[serde(deserialize_with = "de::opt_string")]
    pub default_model: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub note: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub models: Vec<ModelInfo>,
    /// The accounts of its subscription on the runner, in the order runs use
    /// them; empty for the API family or from an hq from before.
    #[serde(deserialize_with = "de::nullable")]
    pub logins: Vec<HarnessLogin>,
}

impl Harness {
    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }
}

/// One runner of `GET /api/desk/catalog`: what can be started there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogRunner {
    #[serde(deserialize_with = "de::nullable")]
    pub runner: String,
    #[serde(deserialize_with = "de::flag")]
    pub online: bool,
    /// Access levels allowed on this runner.
    #[serde(deserialize_with = "de::nullable")]
    pub access: Vec<Access>,
    /// agent name → harness, in the server's order.
    #[serde(with = "de::ordered_map")]
    pub harnesses: Vec<(String, Harness)>,
    /// The same harnesses model-first, when hq sends it (empty otherwise).
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub models: Vec<CatalogModel>,
}

impl CatalogRunner {
    pub fn harness(&self, agent: &str) -> Option<&Harness> {
        self.harnesses
            .iter()
            .find(|(a, _)| a == agent)
            .map(|(_, h)| h)
    }
}

/// `left` of a [`AgentUsage`]: a readable summary of what is left.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageLeft {
    /// Percent left; `None` when unknown.
    pub left: Option<f64>,
    #[serde(deserialize_with = "de::flag")]
    pub limited: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub plan: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub note: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub checked_at: Option<Timestamp>,
    /// Why it cannot take a run now, as the runner says (`at its limit`,
    /// `hit a limit: …`, `signed out`); `None` when it can (hq's
    /// `runner/usage.ts` accountState, #2610).
    #[serde(deserialize_with = "de::opt_string")]
    pub blocked: Option<String>,
    /// When it comes back: the reset its provider gave.
    #[serde(deserialize_with = "de::ts")]
    pub back_at: Option<Timestamp>,
    /// When the runner tries it again, the provider having said no time.
    #[serde(deserialize_with = "de::ts")]
    pub retry_at: Option<Timestamp>,
}

/// Spend over a period.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spent {
    #[serde(deserialize_with = "de::nullable")]
    pub runs: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub turns: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub agent_minutes: f64,
    #[serde(deserialize_with = "de::nullable")]
    pub cost_usd: f64,
}

/// One entry of `GET /api/desk/usage`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentUsage {
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    #[serde(deserialize_with = "de::flag")]
    pub signed_in: bool,
    pub left: Option<UsageLeft>,
    #[serde(deserialize_with = "de::nullable")]
    pub windows: Vec<UsageWindow>,
    pub spent_day: Option<Spent>,
    pub spent_week: Option<Spent>,
    /// The accounts of its subscription on the main runner, in the order runs
    /// use them.
    #[serde(deserialize_with = "de::nullable")]
    pub logins: Vec<HarnessLogin>,
}

/// A harness account on a runner machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerAccount {
    #[serde(deserialize_with = "de::flag")]
    pub installed: bool,
    #[serde(deserialize_with = "de::flag")]
    pub signed_in: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub detail: Option<String>,
    /// The last quota or sign-in error a run of it hit (with several
    /// accounts: only when every signed-in one has one).
    #[serde(deserialize_with = "de::opt_string")]
    pub problem: Option<String>,
    /// Its subscription's accounts on the machine, in the order runs use
    /// them; empty from a runner from before.
    #[serde(deserialize_with = "de::nullable")]
    pub logins: Vec<RunnerLogin>,
}

/// One account of a harness's subscription on a runner machine
/// ([`RunnerAccount::logins`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerLogin {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub label: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::flag")]
    pub signed_in: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub detail: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub problem: Option<String>,
    /// How to sign it in from a terminal on the machine (Claude, Antigravity).
    #[serde(deserialize_with = "de::opt_string")]
    pub terminal: Option<String>,
}

/// One account in the answer of the accounts calls
/// ([`crate::Client::order_runner_accounts`]): its id and the name an admin
/// gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountEntry {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub label: Option<String>,
}

/// The answer of the accounts calls: what the runner did, and the CLI's
/// accounts in the order runs use them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountsReply {
    #[serde(deserialize_with = "de::opt_string")]
    pub text: Option<String>,
    /// The CLI the accounts are of (`codex` for `codex-kernel`).
    #[serde(deserialize_with = "de::nullable")]
    pub cli: String,
    #[serde(deserialize_with = "de::nullable")]
    pub logins: Vec<AccountEntry>,
    /// The account just added.
    #[serde(deserialize_with = "de::opt_string")]
    pub login: Option<String>,
}

/// Subscriptions whose accounts live on a runner (hq's `runner/logins.ts`):
/// more than one each, used in order.
pub const ACCOUNT_CLIS: [&str; 5] = ["claude", "codex", "grok", "kimi", "antigravity"];

/// Harnesses an admin can sign in on a runner from hq
/// ([`crate::Client::runner_login`]); Antigravity's sign-in needs a
/// terminal on the machine. Claude's ends with a code its page shows, sent
/// back with [`crate::Client::runner_login_code`] ([`LoginUpdate::paste`]).
pub const LOGIN_AGENTS: [&str; 4] = ["claude", "codex", "grok", "kimi"];

/// Body of `POST /api/tokens` (admin).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NewToken {
    pub name: String,
    pub scopes: Vec<String>,
}

impl NewToken {
    /// The token a runner machine dials hq with: scope `runner`, named
    /// `runner:<name>`.
    pub fn runner(name: &str) -> Self {
        NewToken {
            name: format!("runner:{name}"),
            scopes: vec!["runner".into()],
        }
    }

    /// The hq login of a runner machine's agents: hq's tools and runs of
    /// their own (read, write, agents), named `agents:<name>`.
    pub fn agents(name: &str) -> Self {
        NewToken {
            name: format!("agents:{name}"),
            scopes: vec!["read".into(), "write".into(), "agents".into()],
        }
    }
}

/// `POST /api/tokens`: the new token, its value shown this once. `Debug`
/// leaves the value out, so it never lands in a log.
#[derive(Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CreatedToken {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub scopes: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub token: String,
}

impl std::fmt::Debug for CreatedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedToken")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("scopes", &self.scopes)
            .field("token", &"<hidden>")
            .finish()
    }
}

/// Where a sign-in started with [`crate::Client::runner_login`] stands, as
/// the stream reports it (`{type:"login",…}`, admins only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoginUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub runner: String,
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    /// The account signed in ([`MAIN_LOGIN`] when the runner says none).
    #[serde(deserialize_with = "de::opt_string")]
    pub login: Option<String>,
    /// `open` (the link and code to use are here), `done` or `failed`.
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub url: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub code: Option<String>,
    /// The sign-in waits for the code the link's page shows at the end
    /// (Claude's): [`crate::Client::runner_login_code`] takes it to the CLI.
    #[serde(deserialize_with = "de::flag")]
    pub paste: bool,
    /// How it ended (the CLI's last words), on `done`/`failed`.
    #[serde(deserialize_with = "de::opt_string")]
    pub text: Option<String>,
}

impl LoginUpdate {
    /// Reads the raw payload of [`crate::DeskUpdate::Login`].
    pub fn from_value(v: &Value) -> Option<Self> {
        serde_json::from_value(v.clone()).ok()
    }
}

/// What a runner reports about itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerInfo {
    #[serde(deserialize_with = "de::opt_string")]
    pub host: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub agents: Vec<String>,
    /// Folder holding the project checkouts.
    #[serde(deserialize_with = "de::opt_string")]
    pub workspace: Option<String>,
    pub max_parallel: Option<u32>,
    #[serde(deserialize_with = "de::flag")]
    pub updating: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub running: u32,
    #[serde(deserialize_with = "de::nullable")]
    pub waiting: u32,
    pub mem_available_mb: Option<u64>,
    #[serde(with = "de::ordered_map")]
    pub accounts: Vec<(String, RunnerAccount)>,
    /// agent → usage, as raw JSON (same shape as [`HarnessUsage`]).
    pub usage: Value,
    /// agent → models, as raw JSON (use [`crate::Client::catalog`] instead).
    pub catalog: Value,
    /// The agents' CLIs installed there (claude, codex, grok…) and their
    /// versions; empty from a runner from before.
    #[serde(with = "de::ordered_map")]
    pub clis: Vec<(String, RunnerCli)>,
}

/// An agent's CLI on a runner machine ([`RunnerInfo::clis`]): hq sets
/// `outdated` when it knows a newer version (`newest`), which the runner
/// installs between runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerCli {
    #[serde(deserialize_with = "de::opt_string")]
    pub version: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub newest: Option<String>,
    #[serde(deserialize_with = "de::flag")]
    pub outdated: bool,
    #[serde(deserialize_with = "de::flag")]
    pub updating: bool,
    /// The last update that did not work.
    #[serde(deserialize_with = "de::opt_string")]
    pub update_error: Option<String>,
}

/// One entry of `GET /api/desk/runners` (also pushed live).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Runner {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::flag")]
    pub online: bool,
    #[serde(deserialize_with = "de::ts")]
    pub last_seen: Option<Timestamp>,
    pub info: RunnerInfo,
    /// What the team set it up for (hq's `hq_runner_save`).
    pub profile: RunnerProfile,
}

/// What a runner is for, as the team set it up: the main one (where a run
/// nobody placed goes), its uses (what to send it), a line on the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerProfile {
    #[serde(deserialize_with = "de::flag")]
    pub main: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub uses: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub summary: String,
}

/// `GET /api/setup` and `GET /api/setup/projects/<slug>`: the setup's steps,
/// each with what hq holds for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Setup {
    #[serde(deserialize_with = "de::flag")]
    pub done: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub next: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub steps: Vec<SetupStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SetupStep {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::flag")]
    pub done: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    /// `app` (the owner, in the launchpad) or `agent`.
    #[serde(deserialize_with = "de::nullable")]
    pub by: String,
}

// ---- a project's overview (the web's project page) ----

/// `GET /api/dashboards/<project>/main`: a project's overview page as the
/// web shows it, each widget with the data hq resolved for it. The widget
/// list is the owner's custom layout, else hq's automatic one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Dashboard {
    #[serde(deserialize_with = "de::nullable")]
    pub project: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub widgets: Vec<Widget>,
}

/// One tile of a [`Dashboard`]: `kind` is hq's widget type (`kpi`, `chart`,
/// `items`, `board`, `roadmap`, `events`, `finance`, `metrics`, `notes`,
/// ...); `data` is read with the typed accessors below. A widget hq could
/// not resolve carries `{"error": ...}` as its data.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Widget {
    #[serde(rename = "type", deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub title: Option<String>,
    /// Width in columns, 1 to 4 (`None`: the type's default).
    #[serde(deserialize_with = "de::opt_num")]
    pub w: Option<f64>,
    /// A chart's `line`, `area` or `bar`.
    #[serde(deserialize_with = "de::opt_string")]
    pub style: Option<String>,
    /// An items list's `closed` (latest finished first).
    #[serde(deserialize_with = "de::opt_string")]
    pub sort: Option<String>,
    pub data: Value,
}

impl Widget {
    /// What hq reported instead of the widget's data.
    pub fn error(&self) -> Option<&str> {
        self.data.get("error").and_then(Value::as_str)
    }

    fn read<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    pub fn kpi(&self) -> Kpi {
        Self::read(&self.data)
    }

    /// A chart's series.
    pub fn series(&self) -> Vec<SeriesData> {
        self.data.get("series").map(Self::read).unwrap_or_default()
    }

    /// An `items`, `board` or `roadmap` widget's tasks.
    pub fn items(&self) -> Vec<Item> {
        Self::read(&self.data)
    }

    pub fn events(&self) -> Vec<HqEvent> {
        Self::read(&self.data)
    }

    pub fn finance(&self) -> Finance {
        Self::read(&self.data)
    }

    /// A `metrics` widget's table.
    pub fn metrics(&self) -> Vec<SeriesMeta> {
        Self::read(&self.data)
    }

    pub fn notes(&self) -> Vec<NoteMeta> {
        Self::read(&self.data)
    }
}

/// One number over a range (`30d`), with the previous range's and the
/// change (`7.5` = up 7.5 times the previous; `0.3` = up 30%).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Kpi {
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub unit: String,
    #[serde(deserialize_with = "de::nullable")]
    pub range: String,
    #[serde(deserialize_with = "de::opt_num")]
    pub value: Option<f64>,
    #[serde(deserialize_with = "de::opt_num")]
    pub previous: Option<f64>,
    #[serde(deserialize_with = "de::opt_num")]
    pub change: Option<f64>,
    #[serde(deserialize_with = "de::points")]
    pub points: Vec<(f64, f64)>,
}

/// A metric's points over time, bucketed (`day`, `week`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SeriesData {
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub unit: String,
    #[serde(deserialize_with = "de::points")]
    pub points: Vec<(f64, f64)>,
}

/// A metric with its latest value (`GET /api/metrics`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SeriesMeta {
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub unit: String,
    #[serde(deserialize_with = "de::opt_num")]
    pub last_value: Option<f64>,
    #[serde(deserialize_with = "de::ts")]
    pub last_ts: Option<Timestamp>,
}

/// A work item: a task, bug, epic or milestone (`GET /api/items`). Its body
/// is left out.
/// One hit of `GET /api/search`: a task (`kind` "item", `id` its number), a
/// note or a logged event, with the words matched in `«»` in `snippet`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchHit {
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(rename = "ref", deserialize_with = "de::opt_id")]
    pub id: Option<u64>,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub snippet: Option<String>,
}

/// `GET /api/desk/disk/:runner` (plugin `cleanup`): what fills a runner's
/// disk, and what of it may go.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskScan {
    pub disk: DiskSpace,
    pub items: Vec<DiskItem>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskSpace {
    pub total: u64,
    pub free: u64,
}

/// One folder the Desk left on a machine.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskItem {
    #[serde(deserialize_with = "de::nullable")]
    pub path: String,
    /// `worktree`, `lane`, `build` or `tmp`.
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::opt_id")]
    pub run: Option<u64>,
    #[serde(deserialize_with = "de::nullable")]
    pub size: u64,
    /// Last change, epoch millis.
    pub used_at: Option<f64>,
    /// Why it is not offered (a run works in it).
    #[serde(deserialize_with = "de::opt_string")]
    pub busy: Option<String>,
    /// What is lost with it (work not on GitHub).
    #[serde(deserialize_with = "de::opt_string")]
    pub warn: Option<String>,
}

/// `GET /api/desk/runs/:id/mcp`: the tool servers a run's agent has.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RunMcp {
    pub servers: Vec<McpServer>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct McpServer {
    pub name: String,
    pub what: String,
    /// Not running, it starts with the next message.
    pub running: bool,
}

/// `GET /api/desk/disk/:runner/rules`: the rules the machine cleans its own
/// disk by, what it never deletes and the log of what went, newest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskRules {
    pub disk: DiskSpace,
    /// Nearly full: the rules do not wait.
    pub low: bool,
    /// A pass is at work.
    pub running: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub last: Option<String>,
    pub rules: Vec<DiskRule>,
    pub log: Vec<DiskLog>,
    pub protections: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskRule {
    pub id: String,
    pub title: String,
    pub text: String,
    pub on: bool,
}

/// One pass of the rules: what went and how much it freed.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskLog {
    pub ts: String,
    /// "by itself", "asked by ada".
    pub why: String,
    pub freed: u64,
    pub removed: Vec<DiskGone>,
    pub kept: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskGone {
    pub rule: String,
    pub path: String,
    pub size: u64,
}

/// `GET /api/desk/disk/:runner/preview?rule=`: what a rule would delete now,
/// and what it keeps and why.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskPreview {
    pub matches: Vec<DiskMatch>,
    pub kept: Vec<DiskRefused>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskMatch {
    pub path: String,
    pub size: u64,
    pub note: String,
}

/// `POST /api/desk/disk/:runner/free`: what went, what stayed and why.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskFreed {
    pub removed: Vec<String>,
    pub refused: Vec<DiskRefused>,
    pub freed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskRefused {
    pub path: String,
    pub why: String,
}

/// A saved prompt (`GET /api/desk/prompts`): a text sent often, for
/// every project (`project` None) or for one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SavedPrompt {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
}

/// `GET /api/desk/search`: a conversation with a message matching the
/// query, its best one (`seq`), the words found marked «so» in `snippet`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DeskHit {
    #[serde(deserialize_with = "de::nullable")]
    pub run: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub seq: u64,
    /// `user` (written by a person) or `text` (the agent's answer).
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    #[serde(deserialize_with = "de::opt_id")]
    pub parent: Option<u64>,
    #[serde(deserialize_with = "de::nullable")]
    pub snippet: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Item {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub project: String,
    /// `task`, `bug`, `epic`, `milestone`, ...
    #[serde(rename = "type", deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    /// `backlog`, `todo`, `wip`, `needs_you` (the person must answer),
    /// `waiting` (on what `wait_note` says), `review`, `done`, `dropped`.
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    /// 0 urgent, 1 high, 2 normal, 3 low.
    #[serde(deserialize_with = "de::nullable")]
    pub priority: i64,
    #[serde(deserialize_with = "de::opt_string")]
    pub assignee: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub labels: Vec<String>,
    #[serde(deserialize_with = "de::opt_id")]
    pub parent_id: Option<u64>,
    #[serde(deserialize_with = "de::ts")]
    pub created_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub closed_at: Option<Timestamp>,
    /// A goal's share done, 0 to 1 (roadmap rows only).
    #[serde(deserialize_with = "de::opt_num")]
    pub progress: Option<f64>,
    /// What "done" is, checked before closing.
    #[serde(deserialize_with = "de::nullable")]
    pub done_means: String,
    /// Status `waiting`: what it waits for and what will wake it.
    #[serde(deserialize_with = "de::nullable")]
    pub wait_note: String,
    /// Out of the open lists until then.
    #[serde(deserialize_with = "de::opt_string")]
    pub snoozed_until: Option<String>,
}

/// One line of a project's activity.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct HqEvent {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub actor: String,
    /// The project it happened in (`None`: hq itself).
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    /// `deploy`, `decision`, `incident`, `change`, `session`, ...
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::nullable")]
    pub summary: String,
    /// The doc it tells of (a decision, an incident): people read this title.
    #[serde(deserialize_with = "de::opt_string")]
    pub note_title: Option<String>,
}

/// A project's monthly P&L in its base currency.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Finance {
    #[serde(deserialize_with = "de::nullable")]
    pub base: String,
    #[serde(deserialize_with = "de::nullable")]
    pub months: Vec<FinanceMonth>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FinanceMonth {
    /// `2026-11`.
    #[serde(deserialize_with = "de::nullable")]
    pub month: String,
    /// `None` when a currency has no exchange rate.
    #[serde(deserialize_with = "de::opt_num")]
    pub income_base: Option<f64>,
    #[serde(deserialize_with = "de::opt_num")]
    pub expense_base: Option<f64>,
}

/// A knowledge note in a list.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NoteMeta {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::ts")]
    pub updated_at: Option<Timestamp>,
}

/// One work item whole (`GET /api/items/:id`): the row, its body, its
/// children and what happened to it, newest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ItemDetail {
    #[serde(flatten)]
    pub item: Item,
    #[serde(deserialize_with = "de::nullable")]
    pub body: String,
    /// The body without the comments it holds too (they are in `history`);
    /// `None` from an hq before 22-12-2026.
    #[serde(deserialize_with = "de::opt_string")]
    pub text: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub branch: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub created_by: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub children: Vec<Item>,
    #[serde(deserialize_with = "de::nullable")]
    pub history: Vec<ItemHistory>,
    /// What carries its work besides runs: pull requests, automations,
    /// addresses, files.
    #[serde(deserialize_with = "de::nullable")]
    pub links: Vec<ItemLink>,
    /// The Desk runs started on it, newest first.
    #[serde(deserialize_with = "de::nullable")]
    pub runs: Vec<ItemRun>,
    /// The open questions asked on it (options, the recommended one).
    #[serde(deserialize_with = "de::nullable")]
    pub asks: Vec<Ask>,
}

/// A link on a task (`item_links`): `kind` `pr` (with `state` `open`,
/// `merged`, `closed`), `automation` (`on`, `off`, `gone`), `url`, `file`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ItemLink {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(rename = "ref", deserialize_with = "de::nullable")]
    pub target: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub state: Option<String>,
    /// An automation: what it waits for, in words ("When acme/shop#12 has a
    /// review"); `state` is on | off | woke (a wait that fired) | gone.
    #[serde(deserialize_with = "de::nullable")]
    pub when: String,
    /// An automation's deadline.
    #[serde(deserialize_with = "de::ts")]
    pub by: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub next_run_at: Option<Timestamp>,
    /// When a wait woke.
    #[serde(deserialize_with = "de::ts")]
    pub fired_at: Option<Timestamp>,
    /// The chat it wakes.
    pub wakes: Option<u64>,
}

/// A Desk run started on a task.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ItemRun {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub agent: String,
    #[serde(deserialize_with = "de::ts")]
    pub created_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
}

/// One line of an item's history.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ItemHistory {
    /// The entry, to change or delete it (`None` from an hq before 22-12-2026).
    #[serde(deserialize_with = "de::opt_id")]
    pub id: Option<u64>,
    /// `item` for the task's own changes and comments; else what logged it.
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    /// Who changed its words since.
    #[serde(deserialize_with = "de::opt_string")]
    pub edited: Option<String>,
    #[serde(deserialize_with = "de::ts")]
    pub ts: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub actor: String,
    #[serde(deserialize_with = "de::nullable")]
    pub summary: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub details: Option<String>,
    /// What the change did (see [`TaskChange`]); `answered` too.
    #[serde(deserialize_with = "de::nullable")]
    pub did: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub to: Option<String>,
    /// The Desk run that made it.
    #[serde(deserialize_with = "de::opt_id")]
    pub run: Option<u64>,
}

/// hq's home page in one read (`GET /api/overview`): every project with its
/// last seven days and headline numbers, what is being worked on, what is
/// urgent, and the news.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Overview {
    #[serde(deserialize_with = "de::nullable")]
    pub projects: Vec<OverviewProject>,
    /// Open items in `wip` or `review`.
    #[serde(deserialize_with = "de::nullable")]
    pub wip: Vec<Item>,
    /// Open items at priority 0.
    #[serde(deserialize_with = "de::nullable")]
    pub urgent: Vec<Item>,
    #[serde(deserialize_with = "de::nullable")]
    pub events: Vec<HqEvent>,
    pub week: WeekCounts,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OverviewProject {
    #[serde(flatten)]
    pub project: Project,
    pub week: WeekCounts,
    /// Its headline numbers, the first the most telling.
    #[serde(deserialize_with = "de::nullable")]
    pub numbers: Vec<HeadlineNumber>,
}

/// What the last seven days did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WeekCounts {
    #[serde(deserialize_with = "de::nullable")]
    pub done: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub created: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub releases: u64,
}

/// A project's headline number over 30 days, with its daily points.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct HeadlineNumber {
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub unit: String,
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::opt_num")]
    pub value: Option<f64>,
    #[serde(deserialize_with = "de::opt_num")]
    pub change: Option<f64>,
    #[serde(deserialize_with = "de::points")]
    pub points: Vec<(f64, f64)>,
}

// ---- pay per use and the plan-out rule (admins) ----

/// One model of a pay-per-use [`Endpoint`], as the runner keeps it. Empty
/// fields are left out when it is sent back, so the runner reads them from
/// the provider.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointModel {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "String::is_empty"
    )]
    pub name: String,
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub efforts: Vec<String>,
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<String>,
    /// $ per million tokens: input, cached input, output (and cache write).
    #[serde(
        deserialize_with = "de::nullable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub prices: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// `adaptive` or `budget` (Anthropic-compatible endpoints).
    #[serde(
        deserialize_with = "de::opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub thinking: Option<String>,
}

/// The runner's last check of an endpoint's key against its provider.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointCheck {
    #[serde(deserialize_with = "de::flag")]
    pub ok: bool,
    #[serde(deserialize_with = "de::opt_string")]
    pub error: Option<String>,
}

/// A runner's pay-per-use endpoint (`GET /api/desk/runners/:name/endpoints`):
/// an OpenAI- or Anthropic-compatible address with its models. The key
/// stays on the machine: only whether there is one comes back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Endpoint {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    /// `openai` or `anthropic`.
    #[serde(deserialize_with = "de::nullable")]
    pub protocol: String,
    #[serde(deserialize_with = "de::nullable")]
    pub base_url: String,
    /// `chat` or `responses`, OpenAI-compatible only.
    #[serde(deserialize_with = "de::opt_string")]
    pub api: Option<String>,
    /// An SSH host the runner reaches the address through.
    #[serde(deserialize_with = "de::opt_string")]
    pub via: Option<String>,
    #[serde(deserialize_with = "de::flag")]
    pub has_key: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub models: Vec<EndpointModel>,
    pub check: Option<EndpointCheck>,
}

impl Endpoint {
    /// Whether runs on it can't work as it stands: no key where one is
    /// needed, or the provider refused the key.
    pub fn broken(&self) -> bool {
        let keyless = self.via.as_deref().is_some_and(|v| !v.is_empty())
            || self.base_url.starts_with("http://");
        (!self.has_key && !keyless) || self.check.as_ref().is_some_and(|c| !c.ok)
    }
}

/// hq's answer to removing a server: its name and the conversations it
/// closed with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerRemoved {
    #[serde(deserialize_with = "de::nullable")]
    pub removed: String,
    #[serde(deserialize_with = "de::nullable")]
    pub closed: Vec<i64>,
}

/// The runner's answer to an endpoints request: what it said and its
/// endpoints now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointsReply {
    #[serde(deserialize_with = "de::opt_string")]
    pub text: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub endpoints: Vec<Endpoint>,
    /// The runner's free model; `None` from a runner (or an hq) from before
    /// it.
    pub free: Option<FreeModel>,
}

/// The endpoint name every runner keeps for its free model (`free/auto`).
pub const FREE_ENDPOINT: &str = "free";

/// The free model on one runner (hq's `runner/free.ts`): public models that
/// need no account or key, behind one model, `free/auto`. Turned on by
/// saving the endpoint [`FREE_ENDPOINT`], off by removing it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeModel {
    #[serde(deserialize_with = "de::flag")]
    pub enabled: bool,
    /// How many free models the runner's last look at the lists found.
    #[serde(deserialize_with = "de::nullable")]
    pub models: u32,
    /// When it last read the lists (it does every few hours by itself).
    #[serde(deserialize_with = "de::ts")]
    pub read_at: Option<Timestamp>,
}

/// Body of `PUT /api/desk/runners/:name/endpoints/:endpoint`: what changes.
/// A field left `None` stays as the runner has it; `key` goes to the runner
/// once and is never shown again; `models: Some(vec![])` reads them from
/// the provider.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EndpointSave {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<EndpointModel>>,
}
/// What a run on a subscription does when its plan is used up
/// (`GET /api/desk/settings/fallback`): `mode` is `api` (go on pay per
/// use), `cli` (another plan), `ask` or `off`; `targets`, per subscription
/// harness, the pay-per-use model it goes on with (`endpoint/model`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanOut {
    #[serde(deserialize_with = "de::nullable")]
    pub mode: String,
    #[serde(with = "de::ordered_map")]
    pub targets: Vec<(String, String)>,
    #[serde(deserialize_with = "de::nullable")]
    pub modes: Vec<String>,
    /// The subscription harnesses a target can be set for.
    #[serde(deserialize_with = "de::nullable")]
    pub harnesses: Vec<String>,
}

impl PlanOut {
    pub fn target(&self, agent: &str) -> Option<&str> {
        self.targets
            .iter()
            .find(|(a, _)| a == agent)
            .map(|(_, t)| t.as_str())
    }
}

/// Body of `PUT /api/desk/settings/fallback` (admin): the mode, and targets

/// to set (an empty one is removed).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlanOutChange {
    #[serde(skip_serializing_if = "Option::is_none")]

    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<std::collections::BTreeMap<String, String>>,
}

/// After how long without activity hq compacts a conversation by itself
/// (`GET /api/desk/settings/compact`): `minutes`, 0 for never; `default`,
/// hq's own value when nobody changed it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCompact {
    pub minutes: u32,
    pub default: u32,
}

/// `GET /api/desk/preview?url=` (plugin "previews"): what a link in the chat
/// is, for the card shown on hover. hq answers `null` when it has nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkPreview {
    pub url: String,
    /// "github" or "web".
    pub kind: String,
    pub site: String,
    pub title: String,
    pub description: Option<String>,
    pub image: Option<String>,
    /// GitHub: "open", "closed", "merged" or "draft".
    pub state: Option<String>,
    pub author: Option<String>,
    /// GitHub: "Pull request #12 · owner/repo", "Repository"…
    pub label: Option<String>,
}

/// `GET /api/desk/board`: every agent run in one column of the board of runs
/// (Needs you / Working / Done / Idle), newest first. hq decides the column,
/// so the web and the app show the same board.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Board {
    #[serde(deserialize_with = "de::nullable")]
    pub runs: Vec<BoardRun>,
}

/// A run on the board: the run as in the list, its column and its pull request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardRun {
    #[serde(flatten)]
    pub run: Run,
    /// `needs_you`, `working`, `done` or `idle`.
    #[serde(default)]
    pub column: String,
    #[serde(default)]
    pub pr: Option<BoardPr>,
}

/// The pull request of a run's branch, read on GitHub.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardPr {
    #[serde(deserialize_with = "de::nullable")]
    pub number: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub url: String,
    /// `open`, `draft`, `merged` or `closed`.
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    /// `approved`, `changes_requested`, `review_required`, or none.
    #[serde(deserialize_with = "de::opt_string")]
    pub review: Option<String>,
    /// Its checks counted; `None` when it has none.
    pub checks: Option<CheckCounts>,
}

/// A pull request's checks counted: passed, failing and still running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckCounts {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

impl CheckCounts {
    /// What they add up to: `fail`, `pending` or `pass`.
    pub fn tone(&self) -> &'static str {
        if self.failed > 0 {
            "fail"
        } else if self.pending > 0 {
            "pending"
        } else {
            "pass"
        }
    }
}

/// `GET /api/desk/prs`: the pull request of each run on the side, by run id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunPrs {
    #[serde(deserialize_with = "de::nullable")]
    pub prs: std::collections::HashMap<String, BoardPr>,
}
/// A result shared as a public link (`POST /api/shares`, plugin `shares`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Share {
    #[serde(deserialize_with = "de::nullable")]
    pub id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    /// The page anyone opens without signing in.
    #[serde(deserialize_with = "de::nullable")]
    pub url: String,
}

/// `GET /api/desk/runs/:id/checks`: the pull request of a run's branch and
/// its checks, as `gh pr checks` lists them (failing first).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunChecks {
    #[serde(deserialize_with = "de::nullable")]
    pub repo: String,
    #[serde(deserialize_with = "de::nullable")]
    pub branch: String,
    pub pr: Option<ChecksPr>,
    #[serde(deserialize_with = "de::nullable")]
    pub checks: Vec<PrCheck>,
    /// How the repository lets pull requests merge; `None` when GitHub did
    /// not say.
    pub merge: Option<MergeOptions>,
}

/// The merge methods a repository allows (`squash`, `merge`, `rebase`) and
/// whether it allows auto-merge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MergeOptions {
    #[serde(deserialize_with = "de::nullable")]
    pub methods: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub auto: bool,
}

/// The pull request on the Checks surface.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChecksPr {
    #[serde(deserialize_with = "de::nullable")]
    pub number: u64,

    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub url: String,

    /// `open`, `draft`, `merged` or `closed`.
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    /// GitHub merges it by itself once its checks and reviews allow.
    #[serde(deserialize_with = "de::nullable")]
    pub auto_merge: bool,
    /// GitHub's `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: Option<String>,
}

/// What can be done to a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrAction {
    Merge,
    Auto,
    AutoOff,
    Ready,
    Draft,
    Close,
    Reopen,
}

impl PrAction {
    /// Its name in hq's `POST /api/desk/runs/:id/pr`.
    pub fn word(self) -> &'static str {
        match self {
            PrAction::Merge => "merge",
            PrAction::Auto => "auto",
            PrAction::AutoOff => "auto_off",
            PrAction::Ready => "ready",
            PrAction::Draft => "draft",
            PrAction::Close => "close",
            PrAction::Reopen => "reopen",
        }
    }
}

impl ChecksPr {
    /// It cannot merge until its conflicts with the base are solved.
    pub fn conflicts(&self) -> bool {
        self.mergeable.as_deref() == Some("CONFLICTING")
    }

    /// What its state and the repository allow now, the main one first
    /// (Merge also with conflicts: each app says so in its own way).
    pub fn actions(&self, merge: Option<&MergeOptions>) -> Vec<PrAction> {
        match self.state.as_str() {
            "draft" => vec![PrAction::Ready, PrAction::Close],
            "open" => {
                let mut out = Vec::new();
                if let Some(m) = merge.filter(|m| !m.methods.is_empty()) {
                    out.push(PrAction::Merge);
                    if m.auto {
                        out.push(if self.auto_merge { PrAction::AutoOff } else { PrAction::Auto });
                    }
                }
                out.extend([PrAction::Draft, PrAction::Close]);
                out
            }
            "closed" => vec![PrAction::Reopen],
            _ => Vec::new(),
        }
    }
}

/// A merge method's name on its chip.
pub fn merge_method_label(method: &str) -> &str {
    match method {
        "squash" => "Squash",
        "merge" => "Merge commit",
        "rebase" => "Rebase",
        other => other,
    }
}

/// One check of a pull request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrCheck {
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub workflow: Option<String>,
    /// `pass`, `fail`, `pending`, `skipping` or `cancel`.
    #[serde(deserialize_with = "de::nullable")]
    pub state: String,
    #[serde(deserialize_with = "de::opt_string")]
    pub url: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub started_at: Option<String>,
    #[serde(deserialize_with = "de::opt_string")]
    pub completed_at: Option<String>,
}

#[cfg(test)]
mod board_tests {
    use super::*;

    #[test]
    fn a_board_reads_its_runs_columns_and_pull_requests() {
        let json = r#"{"columns":["needs_you","working","done","idle"],"runs":[
            {"id":7,"runner":"vm-dev","project":"demo","agent":"claude-kernel","mode":"work","title":"Add search",
             "brief":"add search","status":"running","branch":"desk/7","meta":{},"notify":1,"access":"agent","origin":"desk",
             "created_at":"2026-12-08T10:00:00.000Z","updated_at":"2026-12-08T11:00:00.000Z","ended_at":null,
             "last":{"kind":"text","text":"reading","ts":"2026-12-08T11:00:00.000Z"},"asks":[],
             "column":"working","pr":{"number":12,"url":"https://github.com/o/r/pull/12","state":"open","review":"approved"}},
            {"id":8,"runner":"vm-dev","project":null,"agent":"codex-kernel","mode":"work","title":"","brief":"x","status":"waiting",
             "meta":{},"created_at":"2026-12-08T10:00:00.000Z","updated_at":"2026-12-08T11:00:00.000Z","column":"done","pr":null}]}"#;
        let b: Board = serde_json::from_str(json).unwrap();
        assert_eq!(b.runs.len(), 2);
        assert_eq!(b.runs[0].run.id, 7);
        assert_eq!(b.runs[0].run.branch.as_deref(), Some("desk/7"));
        assert_eq!(b.runs[0].run.last.as_ref().unwrap().text, "reading");
        assert_eq!(b.runs[0].column, "working");
        let pr = b.runs[0].pr.as_ref().unwrap();
        assert_eq!((pr.number, pr.state.as_str(), pr.review.as_deref()), (12, "open", Some("approved")));
        assert_eq!(b.runs[1].column, "done");
        assert!(b.runs[1].pr.is_none());
        assert!(pr.checks.is_none());
    }

    #[test]
    fn checks_and_prs_read_what_hq_sends() {
        let c: RunChecks = serde_json::from_str(r#"{"repo":"o/r","branch":"desk/7","pr":{"number":3,"title":"Add","url":"u","state":"open"},
            "checks":[{"name":"test","workflow":"ci","state":"fail","url":"https://github.com/o/r/actions/runs/1/job/2","started_at":null,"completed_at":null}]}"#).unwrap();
        assert_eq!(c.pr.as_ref().unwrap().number, 3);
        assert_eq!((c.checks[0].name.as_str(), c.checks[0].state.as_str(), c.checks[0].workflow.as_deref()), ("test", "fail", Some("ci")));
        let none: RunChecks = serde_json::from_str(r#"{"repo":"o/r","branch":"x","pr":null,"checks":[]}"#).unwrap();
        assert!(none.pr.is_none());
        let p: RunPrs = serde_json::from_str(r#"{"prs":{"7":{"number":12,"url":"u","state":"open","review":null,"checks":{"passed":2,"failed":1,"pending":0}}}}"#).unwrap();
        assert_eq!(p.prs["7"].checks.unwrap().tone(), "fail");
    }
}

//! Automations (`/api/desk/schedules`, the `schedules` plugin): a job that
//! comes to a chat on its own, as the person who saved it, with each time's
//! outcome. It comes due on a cron schedule (times missed while hq was down are
//! caught up once, within the grace minutes; the older ones read as missed), on
//! hq's events, or on mail coming in. Each time goes as a message to an open
//! chat of its project, free or at work; only when none is open does a new one
//! start (#3664, [`Schedule::goes_to`]). A precheck on the runner may find
//! nothing to do: no chat hears of that time, which reads as skipped. Each line
//! carries the agent's report of the turn that took it; a chat an automation
//! opened says so in its meta ([`crate::Run::automation`]). A draft is previewed
//! before it is saved ([`Client::preview_schedule`]).

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::Client;
use crate::de;
use crate::error::Result;
use crate::models::Timestamp;

/// One schedule, with its last outcome (and its history from
/// [`Client::schedule`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    pub project: Option<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub brief: String,
    /// The harness; `None`: the Desk's default.
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub runner: Option<String>,
    /// agent; report only for a wait a read-only run set.
    #[serde(deserialize_with = "de::nullable")]
    pub access: String,
    /// cron | event | mail | pr (a pull request) | at (a reminder); empty
    /// from an hq older than automations: cron. pr and at are waits.
    #[serde(deserialize_with = "de::nullable")]
    pub trigger: String,
    /// Five cron fields (empty unless the trigger is cron).
    #[serde(deserialize_with = "de::nullable")]
    pub cron: String,
    #[serde(deserialize_with = "de::nullable")]
    pub timezone: String,
    pub grace_minutes: u64,
    /// The shell command the runner runs first: exit 0 gives the chat what it
    /// printed, 1 skips.
    pub precheck: Option<String>,
    /// On events or mail: times in 24 hours, at most.
    pub max_per_day: u64,
    /// What an automation on events or mail looks for.
    #[serde(deserialize_with = "de::nullable")]
    pub watch: Watch,
    #[serde(deserialize_with = "de::flag")]
    pub enabled: bool,
    #[serde(deserialize_with = "de::ts")]
    pub next_run_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub last_run_at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// The trigger in words: "Weekdays at 09:00", "cron …", "On item events
    /// mentioning \"bug\"", "On mail to support@…".
    #[serde(deserialize_with = "de::nullable")]
    pub when: String,
    pub last: Option<ScheduleRun>,
    #[serde(deserialize_with = "de::nullable")]
    pub history: Vec<ScheduleRun>,
    /// The last 14 times in short (status, run, run status), newest first:
    /// the list's strip.
    #[serde(deserialize_with = "de::nullable")]
    pub recent: Vec<ScheduleRun>,
    /// A wait: fires once and turns itself off ([`Schedule::fired_at`]).
    #[serde(deserialize_with = "de::flag")]
    pub once: bool,
    /// When a wait fired.
    #[serde(deserialize_with = "de::ts")]
    pub fired_at: Option<Timestamp>,
    /// A wait fires then if nothing came (a reminder: its time); any other
    /// automation ends then.
    #[serde(deserialize_with = "de::ts")]
    pub deadline: Option<Timestamp>,
    /// The chat a wait goes back to.
    pub wake_run: Option<u64>,
    /// The task it was set for (linked on it).
    pub item: Option<u64>,
    /// The run whose agent set it; `None`: a person ([`Schedule::created_by`]).
    pub set_by_run: Option<RunBrief>,
    /// The chat it goes back to ([`Schedule::wake_run`]), with its title.
    pub wakes: Option<RunBrief>,
    /// The chat a time would go to now: an open one of its project, or the
    /// one a wait wakes. `None`: none is open, a new one starts.
    pub chat: Option<ScheduleChat>,
    /// The chat picked for it, which takes it while it is open; `None`:
    /// whichever of the project's is open.
    pub picked: Option<u64>,
}

/// Where an automation goes now ([`Schedule::chat`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScheduleChat {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::flag")]
    pub pinned: bool,
}

/// A run named by an automation: the one that set it, or the one it wakes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RunBrief {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    /// The run's status (empty: the run is gone).
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub runner: String,
}

impl Schedule {
    /// A wait an agent set (on a pull request, or a reminder): people see,
    /// pause and delete it, but do not change it in the editor.
    pub fn is_wait(&self) -> bool {
        matches!(self.trigger.as_str(), "pr" | "at")
    }

    /// Set by an agent (a run), rather than by a person.
    pub fn by_agent(&self) -> bool {
        self.set_by_run.is_some()
    }

    /// A wait that has fired.
    pub fn woke(&self) -> bool {
        self.once && !self.enabled && self.fired_at.is_some()
    }

    /// Starts at set times (a cron), rather than on events or mail.
    pub fn on_time(&self) -> bool {
        self.trigger.is_empty() || self.trigger == "cron"
    }

    /// Where the next time goes, in the web page's words: "goes to Router
    /// work", "goes to a new chat, none is open". `None`: it wakes the chat
    /// that set it ([`Schedule::wakes`]).
    pub fn goes_to(&self) -> Option<String> {
        if self.wake_run.is_some() {
            return None;
        }
        Some(match &self.chat {
            Some(c) => format!("goes to {}", c.title),
            None => "goes to a new chat, none is open".to_owned(),
        })
    }
}

/// What an automation on events or mail looks for: on events, kinds (any of
/// them) and a text in the summary or details; on mail, one mailbox (none:
/// any) and a text in the subject, the sender or the body.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watch {
    #[serde(deserialize_with = "de::nullable")]
    pub kinds: Vec<String>,
    #[serde(rename = "match")]
    pub matches: Option<String>,
    pub mailbox: Option<String>,
    /// On mail: one thread only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// A PR watch: the pull request's address, and what wakes it (checks,
    /// conflict, closed, review, comment; empty: all).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    #[serde(deserialize_with = "de::nullable", skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
}

/// One time an automation came due, saw events or mail, or was run by hand.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScheduleRun {
    pub id: u64,
    #[serde(deserialize_with = "de::ts")]
    pub scheduled_for: Option<Timestamp>,
    /// scheduled | manual | event | mail | pr | deadline
    #[serde(deserialize_with = "de::nullable")]
    pub trigger: String,
    /// started (a new chat) | sent (a message to an open one) | missed |
    /// skipped | failed
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    pub run_id: Option<u64>,
    /// The run's own status now, when it started one or sent to one.
    pub run_status: Option<String>,
    /// That run's title: for one it was sent to, someone else's work.
    pub run_title: Option<String>,
    pub error: Option<String>,
    /// The agent's answer at the end of the turn that took it (cut at 600
    /// characters); `None` until that turn ends.
    pub report: Option<String>,
    /// Missed occurrences folded into this line; on events or mail, how many it
    /// was started for.
    pub count: u64,
    #[serde(deserialize_with = "de::ts")]
    pub created_at: Option<Timestamp>,
}

impl ScheduleRun {
    /// "3 events" or "2 messages" when it was started for more than one.
    pub fn items(&self) -> Option<String> {
        let noun = match self.trigger.as_str() {
            "event" => "events",
            "mail" => "messages",
            _ => return None,
        };
        (self.count > 1).then(|| format!("{} {noun}", self.count))
    }

    /// The report's first line that says something (a heading's `#` and
    /// emphasis dropped), for a one-line summary.
    pub fn report_line(&self) -> Option<String> {
        let text = self.report.as_deref()?;
        text.lines()
            .map(|l| l.trim().trim_start_matches('#').trim().replace("**", ""))
            .find(|l| !l.is_empty() && l != "---")
    }

    /// How it went, for a dot: `ok`, `working` (its run is at it), `failed`
    /// (no run, or its run failed), `missed` or `skipped`.
    pub fn outcome(&self) -> &'static str {
        match self.status.as_str() {
            "failed" => "failed",
            "missed" => "missed",
            "skipped" => "skipped",
            _ => match self.run_status.as_deref() {
                Some("failed" | "interrupted") => "failed",
                Some("queued" | "running") => "working",
                _ => "ok",
            },
        }
    }

    /// Went as it should: started a run or reached one.
    pub fn ok(&self) -> bool {
        matches!(self.status.as_str(), "started" | "sent")
    }

    /// "Started", "Sent", "Missed ×3", "Skipped", "Failed" (also a run it
    /// started or reached that then failed).
    pub fn label(&self) -> String {
        let mut s = match self.status.as_str() {
            "started" | "sent" if self.outcome() == "failed" => "Failed".to_owned(),
            "started" => "Started".to_owned(),
            "sent" => "Sent".to_owned(),
            "missed" => "Missed".to_owned(),
            "skipped" => "Skipped".to_owned(),
            "failed" => "Failed".to_owned(),
            other => other.to_owned(),
        };
        if self.count > 1 && self.items().is_none() {
            s.push_str(&format!(" ×{}", self.count));
        }
        s
    }
}

/// A new schedule or a change: only the fields set are sent; an empty text
/// clears a field (project, agent, model, effort, runner, precheck, match,
/// mailbox).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ScheduleSave {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grace_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The chat picked for it, an open one, whose project it then takes;
    /// `Some(None)`: whichever of the project's is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<Option<u64>>,
    /// cron | event | mail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// On events: the kinds that start it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
    /// On events or mail: a text it must mention.
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    pub matches: Option<String>,
    /// On mail: the address it watches (empty: any).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mailbox: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precheck: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_per_day: Option<u64>,
}

impl ScheduleSave {
    /// Every field of `s`, to save it again (changed) or as a copy.
    pub fn from_schedule(s: &Schedule) -> Self {
        ScheduleSave {
            name: Some(s.name.clone()),
            brief: Some(s.brief.clone()),
            project: Some(s.project.clone().unwrap_or_default()),
            agent: Some(s.agent.clone().unwrap_or_default()),
            cron: (s.on_time()).then(|| s.cron.clone()),
            timezone: Some(s.timezone.clone()).filter(|t| !t.is_empty()),
            grace_minutes: Some(s.grace_minutes),
            enabled: Some(s.enabled),
            chat: Some(s.picked),
            trigger: Some(if s.trigger.is_empty() { "cron".into() } else { s.trigger.clone() }),
            model: Some(s.model.clone().unwrap_or_default()),
            effort: Some(s.effort.clone().unwrap_or_default()),
            runner: Some(s.runner.clone().unwrap_or_default()),
            kinds: (s.trigger == "event").then(|| s.watch.kinds.clone()),
            matches: Some(s.watch.matches.clone().unwrap_or_default()),
            mailbox: Some(s.watch.mailbox.clone().unwrap_or_default()),
            precheck: Some(s.precheck.clone().unwrap_or_default()),
            max_per_day: (s.max_per_day > 0).then_some(s.max_per_day),
        }
    }
}

/// What a draft would do (`POST /api/desk/schedules/preview`), saved or not.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SchedulePreview {
    /// The trigger in words, as the list shows it.
    #[serde(deserialize_with = "de::nullable")]
    pub when: String,
    /// On a cron: the next five times.
    #[serde(deserialize_with = "de::nullable")]
    pub next: Vec<Timestamp>,
    /// On events or mail: what matched in the last days.
    pub matched: Option<PreviewMatched>,
    /// The open chat it would reach now (`None`: a new one; a closed chat is
    /// never reopened, #2301).
    pub goes_to: Option<PreviewRun>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PreviewMatched {
    pub total: u64,
    pub days: u64,
    /// The latest, newest first.
    #[serde(deserialize_with = "de::nullable")]
    pub latest: Vec<PreviewItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PreviewItem {
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PreviewRun {
    pub run_id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    pub project: Option<String>,
}

impl Client {
    /// `GET /api/desk/schedules`: every schedule this login can see.
    pub async fn schedules(&self) -> Result<Vec<Schedule>> {
        self.get("/api/desk/schedules", &[]).await
    }

    /// `GET /api/desk/schedules/<id>`: one, with its latest history first.
    pub async fn schedule(&self, id: u64) -> Result<Schedule> {
        self.get(&format!("/api/desk/schedules/{id}"), &[]).await
    }

    /// `POST /api/desk/schedules` (no id) or `PUT /api/desk/schedules/<id>`.
    pub async fn save_schedule(&self, id: Option<u64>, save: &ScheduleSave) -> Result<Schedule> {
        match id {
            Some(id) => {
                self.send_body(Method::PUT, &format!("/api/desk/schedules/{id}"), save)
                    .await
            }
            None => self.post("/api/desk/schedules", save).await,
        }
    }

    /// `POST /api/desk/schedules/preview`: what `save` would do (as a change
    /// of `id`, or new), with nothing saved.
    pub async fn preview_schedule(&self, id: Option<u64>, save: &ScheduleSave) -> Result<SchedulePreview> {
        #[derive(Serialize)]
        struct Draft<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            id: Option<u64>,
            #[serde(flatten)]
            save: &'a ScheduleSave,
        }
        self.post("/api/desk/schedules/preview", &Draft { id, save }).await
    }

    /// Turns a schedule on or off (on again: it counts from now).
    pub async fn set_schedule_enabled(&self, id: u64, on: bool) -> Result<Schedule> {
        self.send_body(
            Method::PUT,
            &format!("/api/desk/schedules/{id}"),
            &json!({ "enabled": on }),
        )
        .await
    }

    /// `POST /api/desk/schedules/<id>/run`: a time by hand, now.
    pub async fn run_schedule(&self, id: u64) -> Result<Schedule> {
        self.post(&format!("/api/desk/schedules/{id}/run"), &json!({}))
            .await
    }

    /// `DELETE /api/desk/schedules/<id>`, with its history.
    pub async fn delete_schedule(&self, id: u64) -> Result<serde_json::Value> {
        self.delete(&format!("/api/desk/schedules/{id}")).await
    }
}

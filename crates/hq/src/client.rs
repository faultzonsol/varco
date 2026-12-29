use std::sync::Arc;
use std::time::Duration;

use futures::stream::BoxStream;
use reqwest::{Method, RequestBuilder, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::models::*;
use crate::stream::{self, StreamEvent};

/// Most events one `GET /api/desk/runs/:id` returns.
const MAX_EVENTS_PAGE: u32 = 2000;
/// Most runs one `GET /api/desk/runs` returns.
pub const MAX_RUNS_PAGE: u32 = 500;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Says a person is at the app, with their key: hq shows them the private
/// stretches of a chat, which agents and scripts with a key never get.
const APP_HEADER: &str = "x-hq-app";
const FILE_TIMEOUT: Duration = Duration::from_secs(300);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// An answer with the tag to ask again with; `None` while hq still answers
/// what it did at the tag asked with.
pub type New<T> = Option<(T, Option<String>)>;

/// Async client for hq's Desk API. Cheap to clone (one `Arc`).
///
/// All futures need a tokio runtime (reqwest's), e.g. via `gpui_tokio`.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    http: reqwest::Client,
    config: Config,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("url", &self.inner.config.url)
            .finish_non_exhaustive()
    }
}

/// Filters for [`Client::runs`]. Everything is optional; the server returns
/// newest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunsQuery {
    /// Any of these statuses (empty: all).
    pub status: Vec<RunStatus>,
    pub project: Option<String>,
    /// Only open runs (queued, running, waiting, interrupted).
    pub open: bool,
    pub origin: Option<Origin>,
    /// At most [`MAX_RUNS_PAGE`].
    pub limit: Option<u32>,
}

impl RunsQuery {
    pub fn open() -> Self {
        RunsQuery {
            open: true,
            ..Default::default()
        }
    }

    pub fn limit(mut self, n: u32) -> Self {
        self.limit = Some(n);
        self
    }

    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut q = Vec::new();
        if !self.status.is_empty() {
            let csv = self
                .status
                .iter()
                .map(RunStatus::as_str)
                .collect::<Vec<_>>()
                .join(",");
            q.push(("status", csv));
        }
        if let Some(p) = &self.project {
            q.push(("project", p.clone()));
        }
        if self.open {
            q.push(("open", "1".into()));
        }
        if let Some(o) = &self.origin {
            q.push(("origin", o.as_str().into()));
        }
        if let Some(l) = self.limit {
            q.push(("limit", l.clamp(1, MAX_RUNS_PAGE).to_string()));
        }
        q
    }
}

/// Which events [`Client::run_page`] returns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventsQuery {
    /// Only events with `seq > after`, oldest first. Without it the server
    /// returns the *latest* `limit` events (default 400).
    pub after: Option<u64>,
    /// At most [`MAX_EVENTS_PAGE`].
    pub limit: Option<u32>,
}

impl EventsQuery {
    /// The first `limit` events after `after`.
    pub fn after(after: u64, limit: u32) -> Self {
        EventsQuery {
            after: Some(after),
            limit: Some(limit),
        }
    }

    /// The latest `limit` events.
    pub fn last(limit: u32) -> Self {
        EventsQuery {
            after: None,
            limit: Some(limit),
        }
    }

    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut q = Vec::new();
        if let Some(a) = self.after {
            q.push(("after", a.to_string()));
        }
        if let Some(l) = self.limit {
            q.push(("limit", l.clamp(1, MAX_EVENTS_PAGE).to_string()));
        }
        q
    }
}

/// Body of `PUT /api/projects/:slug`: a new project, or changes to one. Only
/// what is set is sent, so what is left out stays (a new project takes hq's
/// defaults: status `active`, branch `main`, modules work, knowledge, code).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProjectSave {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One plain line for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tagline: Option<String>,
    /// For agents: what it is, how it is built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modules: Option<Vec<String>>,
}

/// Body of `POST /api/desk/runs`. Only `brief` is required; `None` fields
/// are left to the server's defaults. `project: None` is sent as `null`
/// (the whole workspace), like the CLI does.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NewRun {
    pub brief: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<RunMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<Access>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Work item id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    /// Ids from [`Client::upload_file`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Started in Privacy (the `privacy` plugin): it reads neither hq nor
    /// memory, only this conversation.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
}

impl NewRun {
    pub fn new(brief: impl Into<String>) -> Self {
        NewRun {
            brief: brief.into(),
            ..Default::default()
        }
    }
}

/// Continue on another harness/model (the `use` field of a steer).
/// `model`/`effort` `None` is the harness's default. The app never moves a
/// conversation to another project: hq's `use.project` is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UseAgent {
    pub agent: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Body of `POST /api/desk/runs/:id/use`: what a run that is not at work goes
/// on with, set without a message. A field left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RunUse {
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub use_agent: Option<UseAgent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<UseFallback>,
}

/// The harnesses a run goes on with when its own cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UseFallback {
    /// None: it stays on its harness, and never goes on pay per use.
    Off,
    /// hq's chain for the run's model.
    Default,
}

/// Body of `POST /api/desk/runs/:id/steer`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Steer {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub use_agent: Option<UseAgent>,
    /// The message's own id, minted where it was written: hq takes one
    /// message per key and run, so a send tried again is not sent twice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl Steer {
    pub fn text(text: impl Into<String>) -> Self {
        Steer {
            text: text.into(),
            ..Default::default()
        }
    }
}

/// Body of `POST /api/desk/runs/:id/rewind`: the message at `seq` (0: the
/// brief) rewritten as `text`, with `files` and a switch as a steer has them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rewind {
    pub seq: u64,
    /// Also put back the files the run's turns changed from that message on
    /// (the runner's snapshots of its folder).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub restore: bool,
    #[serde(flatten)]
    pub steer: Steer,
}

/// How [`Client::close`] closes a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAs {
    Done,
    Stopped,
}

/// Body of `POST /api/desk/asks/:id/answer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskAnswer {
    /// Question asks: one answer per question, in order.
    Answers(Vec<QuestionAnswer>),
    /// Plan asks.
    Plan {
        decision: Decision,
        /// Per-step comments (1-based steps), mostly with `Change`.
        comments: Vec<StepComment>,
        comment: Option<String>,
    },
    /// Any ask: answer with a plain message.
    Text(String),
    /// Any ask: not answered, left to the run to decide by itself.
    Dismiss,
}

impl Serialize for AskAnswer {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(None)?;
        match self {
            AskAnswer::Answers(a) => m.serialize_entry("answers", a)?,
            AskAnswer::Plan {
                decision,
                comments,
                comment,
            } => {
                m.serialize_entry("decision", decision)?;
                if !comments.is_empty() {
                    m.serialize_entry("comments", comments)?;
                }
                if let Some(c) = comment {
                    m.serialize_entry("comment", c)?;
                }
            }
            AskAnswer::Text(t) => m.serialize_entry("text", t)?,
            AskAnswer::Dismiss => m.serialize_entry("dismiss", &true)?,
        }
        m.end()
    }
}

impl Client {
    pub fn new(config: Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(concat!("brains-hq/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Client {
            inner: Arc::new(Inner { http, config }),
        })
    }

    /// [`Config::load`] + [`Client::new`].
    pub fn from_config() -> Result<Self> {
        Self::new(Config::load()?)
    }

    pub fn base_url(&self) -> &str {
        &self.inner.config.url
    }

    /// The login this client uses (hq's address and token).
    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    // ---- service ----

    /// `GET /health` (no auth needed, but sent anyway).
    pub async fn health(&self) -> Result<Health> {
        self.get("/health", &[]).await
    }

    /// `GET /api/me`: who the token belongs to.
    pub async fn me(&self) -> Result<Me> {
        self.get("/api/me", &[]).await
    }

    /// `GET /api/plugins`: every plugin of this hq, on or off.
    pub async fn plugins(&self) -> Result<Vec<Plugin>> {
        self.get("/api/plugins", &[]).await
    }

    /// `PUT /api/plugins/<id>` (admins): turns a plugin on or off for the
    /// whole hq. Returns every plugin, as [`Client::plugins`].
    pub async fn set_plugin(&self, id: &str, on: bool) -> Result<Vec<Plugin>> {
        self.send_body(Method::PUT, &format!("/api/plugins/{id}"), &serde_json::json!({ "on": on }))
            .await
    }

    /// `GET /api/projects?all=1`
    pub async fn projects(&self) -> Result<Vec<Project>> {
        self.get("/api/projects", &[("all", "1".into())]).await
    }

    /// `PUT /api/projects/<slug>` (write): creates the project, or changes
    /// the fields set when `slug` is one hq has; the answer is the project as
    /// hq holds it now (its counts and favicon come with the next
    /// [`Client::projects`]).
    pub async fn save_project(&self, slug: &str, save: &ProjectSave) -> Result<Project> {
        let path = format!("/api/projects/{}", encode_component(slug));
        self.send_body(Method::PUT, &path, save).await
    }

    /// `GET /api/projects/<slug>/icon?v=<hash>`: the project's favicon, as hq
    /// read it from the project's site: its content type and bytes.
    pub async fn project_icon(&self, project: &str, hash: &str) -> Result<(String, Vec<u8>)> {
        let path = format!("/api/projects/{}/icon", encode_component(project));
        let rb = self.request(Method::GET, &path).query(&[("v", hash)]);
        let resp = check(rb.send().await?).await?;
        let mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        Ok((mime, resp.bytes().await?.to_vec()))
    }

    /// `GET /api/overview`: every project at a glance, what is in progress,
    /// what is urgent, the news (hq's home page).
    pub async fn overview(&self, etag: Option<&str>) -> Result<New<Overview>> {
        self.get_new("/api/overview", &[], etag).await
    }

    /// `GET /api/search`: full-text hits over tasks, notes and activity, the
    /// best first; `kinds` narrows them (`item`, `note`, `event`).
    pub async fn search(&self, q: &str, kinds: &[&str], limit: u32) -> Result<Vec<SearchHit>> {
        let mut query = vec![("q", q.to_owned()), ("limit", limit.to_string())];
        if !kinds.is_empty() {
            query.push(("kinds", kinds.join(",")));
        }
        self.get("/api/search", &query).await
    }

    /// `GET /api/desk/search`: the conversations whose messages match `q`
    /// (what people wrote and what the agents answered), one hit each.
    pub async fn search_desk(&self, q: &str, limit: u32) -> Result<Vec<DeskHit>> {
        self.get(
            "/api/desk/search",
            &[("q", q.to_owned()), ("limit", limit.to_string())],
        )
        .await
    }

    /// `GET /api/desk/disk/:runner` (plugin `cleanup`, admins): what fills
    /// the runner's disk and what may go.
    pub async fn disk_scan(&self, runner: &str) -> Result<DiskScan> {
        self.get(&format!("/api/desk/disk/{}", encode_component(runner)), &[])
            .await
    }

    /// `POST /api/desk/disk/:runner/free`: deletes the folders the person
    /// confirmed; the runner keeps those a fresh list no longer offers.
    pub async fn disk_free(&self, runner: &str, paths: &[String]) -> Result<DiskFreed> {
        self.send_body(
            Method::POST,
            &format!("/api/desk/disk/{}/free", encode_component(runner)),
            &serde_json::json!({ "paths": paths }),
        )
        .await
    }

    /// `GET /api/desk/disk/:runner/rules`: the rules a machine cleans its own
    /// disk by, and the log of what went (admins).
    pub async fn disk_rules(&self, runner: &str) -> Result<DiskRules> {
        self.get(&format!("/api/desk/disk/{}/rules", encode_component(runner)), &[])
            .await
    }

    /// `POST /api/desk/disk/:runner/rules`: switches one rule.
    pub async fn disk_set_rule(&self, runner: &str, rule: &str, on: bool) -> Result<DiskRules> {
        self.send_body(
            Method::POST,
            &format!("/api/desk/disk/{}/rules", encode_component(runner)),
            &serde_json::json!({ "rule": rule, "on": on }),
        )
        .await
    }

    /// `GET /api/desk/disk/:runner/preview`: what a rule would delete now.
    pub async fn disk_preview(&self, runner: &str, rule: &str) -> Result<DiskPreview> {
        self.get(&format!("/api/desk/disk/{}/preview", encode_component(runner)), &[("rule", rule.to_owned())])
            .await
    }

    /// `POST /api/desk/disk/:runner/run`: starts a pass of the rules; it goes
    /// on after the answer ([`DiskRules::running`]).
    pub async fn disk_run(&self, runner: &str) -> Result<DiskRules> {
        self.send_body(
            Method::POST,
            &format!("/api/desk/disk/{}/run", encode_component(runner)),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/desk/write`: a commit message (`what` "commit") or a pull
    /// request's text ("pr", its title on the first line) for the folder
    /// `cwd` on `runner`, written by the runner's agents from its changes.
    pub async fn write_message(&self, runner: &str, cwd: &str, what: &str) -> Result<String> {
        let got: serde_json::Value = self
            .send_body(
                Method::POST,
                "/api/desk/write",
                &serde_json::json!({ "runner": runner, "cwd": cwd, "what": what }),
            )
            .await?;
        Ok(got
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_owned())
    }

    /// `GET /api/desk/prompts`: the saved prompts for every project, and
    /// with `project` that project's (first). Plugin `prompts`.
    pub async fn prompts(&self, project: Option<&str>) -> Result<Vec<SavedPrompt>> {
        let query: Vec<(&str, String)> = project
            .map(|p| vec![("project", p.to_owned())])
            .unwrap_or_default();
        self.get("/api/desk/prompts", &query).await
    }

    /// `POST /api/desk/prompts` (a new one) or `PATCH /api/desk/prompts/:id`:
    /// `{"title", "text", "project"}` (project null: every project).
    pub async fn save_prompt(
        &self,
        id: Option<u64>,
        prompt: &serde_json::Value,
    ) -> Result<SavedPrompt> {
        match id {
            Some(id) => {
                self.send_body(Method::PATCH, &format!("/api/desk/prompts/{id}"), prompt)
                    .await
            }
            None => {
                self.send_body(Method::POST, "/api/desk/prompts", prompt)
                    .await
            }
        }
    }

    /// `DELETE /api/desk/prompts/:id`.
    pub async fn delete_prompt(&self, id: u64) -> Result<serde_json::Value> {
        self.delete(&format!("/api/desk/prompts/{id}")).await
    }

    /// `GET /api/items/:id`: one work item whole (body, children, history).
    pub async fn item(&self, id: u64) -> Result<ItemDetail> {
        self.get(&format!("/api/items/{id}"), &[]).await
    }

    /// Create a task on the selected project, using hq's priority defaults.
    pub async fn create_task(&self, project: &str, title: &str) -> Result<Item> {
        self.post("/api/items", &serde_json::json!({
            "project": project, "title": title, "type": "task", "status": "todo"
        })).await
    }

    /// `PATCH /api/items/:id`: change a work item (`{"status": "wip"}`,
    /// `{"comment": "…"}`, …); hq answers with the item as it is now.
    pub async fn update_item(&self, id: u64, change: &serde_json::Value) -> Result<Item> {
        self.send_body(Method::PATCH, &format!("/api/items/{id}"), change)
            .await
    }

    /// `DELETE /api/items/:id`: the task with its comments and links; its
    /// subtasks and its chats stay.
    pub async fn delete_item(&self, id: u64) -> Result<serde_json::Value> {
        self.delete(&format!("/api/items/{id}")).await
    }

    /// `PATCH /api/events/:id`: new words for an activity entry or a comment
    /// (`{"summary": "…"}`, `{"details": "…"}`; a task's comment is its
    /// `details`, empty takes it off the change it was on).
    pub async fn edit_event(&self, id: u64, change: &serde_json::Value) -> Result<HqEvent> {
        self.send_body(Method::PATCH, &format!("/api/events/{id}"), change)
            .await
    }

    /// `DELETE /api/events/:id`: an activity entry, or a comment.
    pub async fn delete_event(&self, id: u64) -> Result<serde_json::Value> {
        self.delete(&format!("/api/events/{id}")).await
    }

    /// `GET /api/dashboards/<project>/main`: the project's overview page
    /// (project slugs are `[a-z0-9._-]`: no escaping needed).
    pub async fn dashboard(&self, project: &str) -> Result<Dashboard> {
        self.get(&format!("/api/dashboards/{project}/main"), &[])
            .await
    }

    /// `GET /api/items?project=<slug>&open=1`: every open item of a project.
    pub async fn open_items(&self, project: &str) -> Result<Vec<Item>> {
        self.get(
            "/api/items",
            &[
                ("project", project.into()),
                ("open", "1".into()),
                ("limit", "1000".into()),
            ],
        )
        .await
    }

    /// `GET /api/items?status=…&limit=1000`: the open work of every project
    /// the key sees, without the backlog, in hq's order (needs you, in
    /// progress, waiting, review, to do; then priority).
    pub async fn open_work(&self, etag: Option<&str>) -> Result<New<Vec<Item>>> {
        self.get_new(
            "/api/items",
            &[
                ("status", "needs_you,wip,review,waiting,todo".to_owned()),
                ("limit", "1000".to_owned()),
            ],
            etag,
        )
        .await
    }

    /// `GET /api/items?status=<a,b>&limit=<n>`: the items of every project
    /// the key sees in those statuses, hq's order (needs you, in progress,
    /// waiting, review, to do; then priority).
    pub async fn items_in(&self, statuses: &[&str], limit: u32) -> Result<Vec<Item>> {
        self.get(
            "/api/items",
            &[
                ("status", statuses.join(",")),
                ("limit", limit.to_string()),
            ],
        )
        .await
    }

    // ---- runs ----

    /// `GET /api/desk/board`: the board of runs, each with its column and
    /// pull request.
    pub async fn board(&self, etag: Option<&str>) -> Result<New<Board>> {
        self.get_new("/api/desk/board", &[], etag).await
    }

    /// `GET /api/desk/runs`: newest first, each with `last` and its open asks.
    pub async fn runs(&self, query: &RunsQuery) -> Result<Vec<Run>> {
        self.get("/api/desk/runs", &query.pairs()).await
    }

    /// `POST /api/desk/runs`: starts a run.
    pub async fn create_run(&self, new: &NewRun) -> Result<CreatedRun> {
        self.post("/api/desk/runs", new).await
    }

    /// `GET /api/desk/runs/:id` with the server's default page (the latest
    /// 400 events).
    pub async fn run(&self, id: RunId) -> Result<RunDetail> {
        self.run_page(id, EventsQuery::default()).await
    }

    /// `GET /api/desk/runs/:id?after=&limit=`
    pub async fn run_page(&self, id: RunId, query: EventsQuery) -> Result<RunDetail> {
        self.get(&format!("/api/desk/runs/{id}"), &query.pairs())
            .await
    }

    /// Every event with `seq > after`, paging by [`MAX_EVENTS_PAGE`] until
    /// the server has no more. The returned detail is the last page's run
    /// state with all the pages' events. `after = 0` loads the whole run.
    pub async fn run_since(&self, id: RunId, after: u64) -> Result<RunDetail> {
        let mut cursor = after;
        let mut events = Vec::new();
        loop {
            let mut page = self
                .run_page(id, EventsQuery::after(cursor, MAX_EVENTS_PAGE))
                .await?;
            let n = page.events.len();
            let last = page.events.last().map(|e| e.seq);
            events.append(&mut page.events);
            match last {
                Some(seq) if n >= MAX_EVENTS_PAGE as usize && seq > cursor => cursor = seq,
                _ => {
                    page.events = events;
                    return Ok(page);
                }
            }
        }
    }

    /// Every event with `seq < before`, oldest first, paging by
    /// [`MAX_EVENTS_PAGE`]: what comes before a tail
    /// ([`EventsQuery::last`]). The returned detail is the last page's run
    /// state with all the pages' events.
    pub async fn run_before(&self, id: RunId, before: u64) -> Result<RunDetail> {
        let mut cursor = 0;
        let mut events = Vec::new();
        loop {
            let want = before.saturating_sub(1).saturating_sub(cursor);
            let limit = u32::try_from(want)
                .unwrap_or(MAX_EVENTS_PAGE)
                .min(MAX_EVENTS_PAGE);
            let mut page = self
                .run_page(id, EventsQuery::after(cursor, limit.max(1)))
                .await?;
            page.events.retain(|e| e.seq < before);
            let n = page.events.len();
            let last = page.events.last().map(|e| e.seq);
            events.append(&mut page.events);
            match last {
                Some(seq) if n >= limit as usize && seq > cursor && seq + 1 < before => {
                    cursor = seq
                }
                _ => {
                    page.events = events;
                    return Ok(page);
                }
            }
        }
    }

    /// Up to `count` events before `before`, oldest first, and the `after`
    /// they were read from: a page back from what a feed holds. Messages
    /// rewritten or deleted leave a hole in the numbers: it steps over it.
    pub async fn run_older(&self, id: RunId, before: u64, count: u32) -> Result<(u64, RunDetail)> {
        let mut to = before.saturating_sub(1);
        let mut size = count.clamp(1, MAX_EVENTS_PAGE);
        loop {
            let after = to.saturating_sub(size.into());
            let mut page = self.run_page(id, EventsQuery::after(after, size)).await?;
            page.events.retain(|e| e.seq <= to);
            if after == 0 || !page.events.is_empty() {
                return Ok((after, page));
            }
            to = after;
            size = (size * 2).min(MAX_EVENTS_PAGE);
        }
    }

    /// `POST /api/desk/runs/:id/steer`: a message to the run, its next turn
    /// if it is busy, a follow-up if it is waiting.
    pub async fn steer(&self, id: RunId, steer: &Steer) -> Result<SteerResult> {
        self.post(&format!("/api/desk/runs/{id}/steer"), steer)
            .await
    }

    /// `POST /api/desk/runs/:id/use`: sets the run's harness and fallback and
    /// starts nothing. The run's runner applies it: until then the run read
    /// back is still on its old harness. A runner too old for it is a 409.
    pub async fn set_use(&self, id: RunId, change: &RunUse) -> Result<Run> {
        self.post(&format!("/api/desk/runs/{id}/use"), change).await
    }

    /// `POST /api/desk/runs/:id/rewind`: one of the run's messages
    /// rewritten. hq drops it and everything after it (the stream says so
    /// with [`crate::DeskUpdate::Rewind`]); the agent goes on in a fresh
    /// session that has only what came before, then gets the new text.
    pub async fn rewind(&self, id: RunId, rewind: &Rewind) -> Result<SteerResult> {
        self.post(&format!("/api/desk/runs/{id}/rewind"), rewind)
            .await
    }

    /// `GET /api/desk/runs/:id/deletion`: what deleting the chat takes with
    /// it, to say before asking.
    pub async fn deletion(&self, id: RunId) -> Result<Deletion> {
        self.get(&format!("/api/desk/runs/{id}/deletion"), &[]).await
    }

    /// `DELETE /api/desk/runs/:id`: the chat and the agents under it, for
    /// good. Only whoever started it, or an admin.
    pub async fn delete_run(&self, id: RunId) -> Result<serde_json::Value> {
        self.delete(&format!("/api/desk/runs/{id}")).await
    }

    /// `DELETE /api/desk/runs/:id/messages/:seqs`: one message of the chat
    /// (an agent's answer can be several events). Not while its agent works
    /// (409).
    pub async fn delete_messages(&self, id: RunId, seqs: &[u64]) -> Result<serde_json::Value> {
        let seqs: Vec<String> = seqs.iter().map(u64::to_string).collect();
        self.delete(&format!("/api/desk/runs/{id}/messages/{}", seqs.join(","))).await
    }

    /// `POST /api/desk/runs/:id/fix`: failing checks and review comments,
    /// steered into the run or started as a new one.
    pub async fn fix(&self, id: RunId) -> Result<serde_json::Value> {
        self.post(&format!("/api/desk/runs/{id}/fix"), &serde_json::json!({}))
            .await
    }

    /// `GET /api/desk/runs/:id/checks`: the run's pull request and its
    /// checks (`gh pr checks` of its branch, read by hq).
    /// With `pr` (a pull request's address the run's conversation names),
    /// that pull request instead of the one of the run's branch: it can be
    /// in another repository than the run's project.
    pub async fn checks(&self, id: RunId, pr: Option<&str>) -> Result<RunChecks> {
        let query: Vec<(&str, String)> = pr.map(|pr| ("pr", pr.to_owned())).into_iter().collect();
        self.get(&format!("/api/desk/runs/{id}/checks"), &query).await
    }

    /// `GET /api/desk/runs/:id/mcp`: the tool servers the run's agent has.
    pub async fn mcp(&self, id: RunId) -> Result<RunMcp> {
        self.get(&format!("/api/desk/runs/{id}/mcp"), &[]).await
    }

    /// `POST /api/desk/runs/:id/pr`: `action` on the run's pull request
    /// (`ready`, `draft`, `close`, `reopen`, `merge`, `auto`, `auto_off`;
    /// `method` `squash`, `merge` or `rebase` for the merges). Answers its
    /// checks as they are after it.
    pub async fn pr_action(
        &self,
        id: RunId,
        action: &str,
        method: Option<&str>,
        pr: Option<&str>,
    ) -> Result<RunChecks> {
        self.post(
            &format!("/api/desk/runs/{id}/pr"),
            &serde_json::json!({ "action": action, "method": method, "pr": pr }),
        )
        .await
    }

    /// `POST /api/desk/runs/:id/checks/rerun`: the failed GitHub Actions jobs
    /// of the run's pull request run again.
    pub async fn rerun_checks(&self, id: RunId, pr: Option<&str>) -> Result<serde_json::Value> {
        self.post(&format!("/api/desk/runs/{id}/checks/rerun"), &serde_json::json!({ "pr": pr }))
            .await
    }

    /// `POST /api/shares` (plugin `shares`): `body`, Markdown, becomes a
    /// page anyone with its link opens without signing in.
    pub async fn share(
        &self,
        body: &str,
        project: Option<&str>,
        run: Option<RunId>,
    ) -> Result<Share> {
        self.post(
            "/api/shares",
            &serde_json::json!({ "body": body, "project": project, "run": run }),
        )
        .await
    }

    /// `GET /api/desk/prs`: the pull request of each run on the side.
    pub async fn run_prs(&self) -> Result<RunPrs> {
        self.get("/api/desk/prs", &[]).await
    }

    /// `GET /api/desk/preview`: the card for a link in the chat (plugin
    /// "previews"); `None` when hq has nothing to show for it.
    pub async fn link_preview(&self, url: &str) -> Result<Option<LinkPreview>> {
        self.get("/api/desk/preview", &[("url", url.to_string())])
            .await
    }

    /// `DELETE /api/desk/runs/:id/queued/:cmd`: takes a queued message back.
    pub async fn unqueue(&self, id: RunId, cmd: u64) -> Result<Run> {
        self.delete(&format!("/api/desk/runs/{id}/queued/{cmd}")).await
    }

    /// `PATCH /api/desk/runs/:id/queued/:cmd`: a queued message says `text`
    /// instead, with `files` (hq ids); of an answer, `text` is the new answer
    /// alone ([`crate::Queued::answer`]).
    pub async fn edit_queued(&self, id: RunId, cmd: u64, text: &str, files: &[String]) -> Result<Run> {
        let body = serde_json::json!({ "text": text, "files": files });
        self.send_body(Method::PATCH, &format!("/api/desk/runs/{id}/queued/{cmd}"), &body)
            .await
    }

    /// `POST /api/desk/runs/:id/queued/:cmd/now`: a queued message goes now;
    /// the runner ends the turn at work so the next one starts with it.
    pub async fn send_queued_now(&self, id: RunId, cmd: u64) -> Result<Run> {
        let path = format!("/api/desk/runs/{id}/queued/{cmd}/now");
        let rb = self.request(Method::POST, &path);
        self.send_json(rb, &format!("POST {path}")).await
    }

    /// `PUT /api/desk/runs/:id/queued`: the order the queued messages go in,
    /// every one of them by its command id.
    pub async fn reorder_queued(&self, id: RunId, order: &[u64]) -> Result<Run> {
        let body = serde_json::json!({ "order": order });
        self.send_body(Method::PUT, &format!("/api/desk/runs/{id}/queued"), &body)
            .await
    }

    /// `POST /api/desk/runs/:id/compact`: the next message starts a fresh session;
    /// the receiving agent can recover relevant context from the previous transcript.
    pub async fn compact(&self, id: RunId) -> Result<serde_json::Value> {
        self.post(
            &format!("/api/desk/runs/{id}/compact"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/desk/runs/:id/uncompact`: undoes a compaction whose fresh
    /// session has not started yet; the run goes on in its previous session.
    pub async fn uncompact(&self, id: RunId) -> Result<serde_json::Value> {
        self.post(
            &format!("/api/desk/runs/{id}/uncompact"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/desk/runs/:id/privacy`: on, the agent's session is set
    /// aside and it starts from nothing, without hq or memory; off, that
    /// session is back as it was. Only a person at the app or the web may.
    /// `resume`: on with its last private stretch ([`Run::last_private`]),
    /// which the agent remembers, in place of a new one.
    pub async fn set_privacy(&self, id: RunId, on: bool, resume: Option<u32>) -> Result<Run> {
        let mut body = serde_json::json!({ "on": on });
        if let Some(n) = resume {
            body["resume"] = n.into();
        }
        self.post(&format!("/api/desk/runs/{id}/privacy"), &body).await
    }

    /// `POST /api/desk/runs/:id/adopt`: run `to` takes over sub-agent `id`
    /// that another chat started; its reports, questions and plans reach
    /// `to` from then on.
    pub async fn adopt(&self, id: RunId, to: RunId) -> Result<serde_json::Value> {
        self.post(
            &format!("/api/desk/runs/{id}/adopt"),
            &serde_json::json!({ "to": to }),
        )
        .await
    }

    /// `POST /api/desk/runs/:id/stop`
    pub async fn stop(&self, id: RunId) -> Result<Run> {
        self.post(&format!("/api/desk/runs/{id}/stop"), &serde_json::json!({}))
            .await
    }

    /// `POST /api/desk/runs/:id/reopen`: a closed conversation open again
    /// (waiting for a message; its runner takes it back). An open one comes
    /// back as it is.
    pub async fn reopen(&self, id: RunId) -> Result<Run> {
        self.post(&format!("/api/desk/runs/{id}/reopen"), &serde_json::json!({}))
            .await
    }

    /// `POST /api/desk/runs/:id/pin`: pins a chat (`on`) or unpins it
    /// (#2053). Pinned, it stays on top of its project and is never closed for idle time.
    pub async fn pin(&self, id: RunId, on: bool) -> Result<Run> {
        self.post(&format!("/api/desk/runs/{id}/pin"), &serde_json::json!({ "on": on }))
            .await
    }

    /// `GET /api/desk/closed`: how many closed conversations each project
    /// has (`""`: the whole workspace), for the sidebar's "Closed (N)".
    pub async fn closed_counts(&self) -> Result<std::collections::HashMap<String, u32>> {
        #[derive(serde::Deserialize)]
        struct Counts {
            counts: std::collections::HashMap<String, u32>,
        }
        let c: Counts = self.get("/api/desk/closed", &[]).await?;
        Ok(c.counts)
    }

    /// `POST /api/desk/runs/:id/close` (`None`: the server's default, done).
    pub async fn close(&self, id: RunId, status: Option<CloseAs>) -> Result<Run> {
        let body = match status {
            Some(s) => serde_json::json!({ "status": s }),
            None => serde_json::json!({}),
        };
        self.post(&format!("/api/desk/runs/{id}/close"), &body)
            .await
    }

    /// `PATCH /api/desk/runs/:id`: a new title (one line, not empty).
    pub async fn rename(&self, id: RunId, title: &str) -> Result<Run> {
        let body = serde_json::json!({ "title": title });
        self.send_body(Method::PATCH, &format!("/api/desk/runs/{id}"), &body)
            .await
    }

    // ---- files ----

    /// `POST /api/desk/files`: uploads bytes; attach the returned id to
    /// [`NewRun::files`] or [`Steer::files`].
    pub async fn upload_file(
        &self,
        name: &str,
        content_type: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<FileRef> {
        self.upload("/api/desk/files", name, content_type, bytes)
            .await
    }

    /// A file as the body, its name in `x-file-name`.
    pub(crate) async fn upload<T: DeserializeOwned>(
        &self,
        path: &str,
        name: &str,
        content_type: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<T> {
        let rb = self
            .request(Method::POST, path)
            .timeout(FILE_TIMEOUT)
            .header("x-file-name", encode_component(name))
            .header(
                reqwest::header::CONTENT_TYPE,
                content_type.unwrap_or("application/octet-stream"),
            )
            .body(bytes);
        self.send_json(rb, &format!("POST {path}")).await
    }

    /// `GET /api/desk/files/:id/:name`: the file's bytes.
    pub async fn download_file(&self, id: &str, name: &str) -> Result<Vec<u8>> {
        let path = self.file_path(id, name);
        let rb = self.request(Method::GET, &path).timeout(FILE_TIMEOUT);
        let resp = check(rb.send().await?).await?;
        Ok(resp.bytes().await?.to_vec())
    }

    /// Where [`Self::download_file`] reads from and the `Authorization` it
    /// sends, for a player of the phone that reads only what it needs of a
    /// video.
    pub fn file_address(&self, id: &str, name: &str) -> (String, String) {
        (
            format!("{}{}", self.base_url(), self.file_path(id, name)),
            format!("Bearer {}", self.inner.config.token),
        )
    }

    fn file_path(&self, id: &str, name: &str) -> String {
        format!(
            "/api/desk/files/{}/{}",
            encode_component(id),
            encode_component(name)
        )
    }

    // ---- releases of the desktop app ----

    /// `GET /releases/manifest.json`: the newest release of the desktop app
    /// (no auth needed, but sent anyway); `None` while hq has none.
    pub async fn latest_release(&self) -> Result<Option<Release>> {
        match self.get("/releases/manifest.json", &[]).await {
            Ok(release) => Ok(Some(release)),
            Err(err) if err.is_not_found() => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// `GET /releases/:file`: one of a release's packages, as it arrives.
    pub async fn release_file(&self, file: &str) -> Result<BoxStream<'static, Result<Vec<u8>>>> {
        use futures::StreamExt as _;
        let path = format!("/releases/{}", encode_component(file));
        let rb = self.request(Method::GET, &path).timeout(RELEASE_TIMEOUT);
        let resp = check(rb.send().await?).await?;
        Ok(resp
            .bytes_stream()
            .map(|chunk| chunk.map(|b| b.to_vec()).map_err(Error::from))
            .boxed())
    }

    // ---- asks ----

    /// `GET /api/desk/asks`: open asks across runs, each with its run's
    /// project, title, agent and status.
    pub async fn asks(&self) -> Result<Vec<Ask>> {
        self.get("/api/desk/asks", &[]).await
    }

    /// `GET /api/desk/asks/:id`: one ask, open or not (an `ask #12` link).
    pub async fn ask(&self, ask: AskId) -> Result<Ask> {
        self.get(&format!("/api/desk/asks/{ask}"), &[]).await
    }

    /// `POST /api/desk/asks/:id/answer`. An ask answered meanwhile gives a
    /// 409 ([`Error::is_conflict`]).
    pub async fn answer(&self, ask: AskId, answer: &AskAnswer) -> Result<AnswerResult> {
        self.post(&format!("/api/desk/asks/{ask}/answer"), answer)
            .await
    }

    // ---- runners ----

    /// `GET /api/desk/catalog`: per runner, the harnesses and models that
    /// can be started.
    pub async fn catalog(&self) -> Result<Vec<CatalogRunner>> {
        self.get("/api/desk/catalog", &[]).await
    }

    /// `GET /api/setup`: the hq's setup steps, each with what hq holds.
    pub async fn setup(&self) -> Result<Setup> {
        self.get("/api/setup", &[]).await
    }

    /// `GET /api/desk/usage`: subscription usage and spend per harness.
    pub async fn usage(&self) -> Result<Vec<AgentUsage>> {
        self.get("/api/desk/usage", &[]).await
    }

    /// `GET /api/desk/runners`
    pub async fn runners(&self) -> Result<Vec<Runner>> {
        self.get("/api/desk/runners", &[]).await
    }

    /// `PUT /api/desk/runners/:name/profile` with `{main: true}` (write):
    /// `runner` becomes hq's main server (where a run nobody placed goes),
    /// the others lose the mark. The answer is the runner as hq holds it now;
    /// every window gets the new list on the stream.
    pub async fn make_main_runner(&self, runner: &str) -> Result<Runner> {
        let path = format!("/api/desk/runners/{}/profile", encode_component(runner));
        self.send_body(Method::PUT, &path, &serde_json::json!({ "main": true }))
            .await
    }

    /// `DELETE /api/desk/runners/:name` (admin): a server hq no longer has
    /// leaves it — its open conversations closed, the commands it never ran
    /// dropped. Only an offline one (409 while it is connected); every
    /// window gets the new list on the stream.
    pub async fn remove_runner(&self, runner: &str) -> Result<RunnerRemoved> {
        self.delete(&format!("/api/desk/runners/{}", encode_component(runner))).await
    }

    /// `POST /api/desk/runners/:name/login` (admin): starts `agent`'s
    /// sign-in on the runner's machine (one of [`LOGIN_AGENTS`]), on one of
    /// its accounts (`login`; `None`: the main one). The link and code to
    /// open arrive on the stream as a [`LoginUpdate`]; a runner that is
    /// offline answers 409.
    pub async fn runner_login(&self, runner: &str, agent: &str, login: Option<&str>) -> Result<()> {
        let path = format!("/api/desk/runners/{}/login", encode_component(runner));
        let body = match login {
            Some(id) => serde_json::json!({ "agent": agent, "login": id }),
            None => serde_json::json!({ "agent": agent }),
        };
        self.post::<serde_json::Value, _>(&path, &body)
            .await
            .map(drop)
    }

    /// `POST /api/desk/runners/:name/login/code` (admin): the code the
    /// sign-in page showed, for a sign-in that waits for one
    /// ([`LoginUpdate::paste`]). How it ends arrives on the stream.
    pub async fn runner_login_code(
        &self,
        runner: &str,
        agent: &str,
        login: Option<&str>,
        code: &str,
    ) -> Result<()> {
        let path = format!("/api/desk/runners/{}/login/code", encode_component(runner));
        let mut body = serde_json::json!({ "agent": agent, "code": code });
        if let Some(id) = login {
            body["login"] = id.into();
        }
        self.post::<serde_json::Value, _>(&path, &body)
            .await
            .map(drop)
    }

    /// `POST /api/desk/runners/:name/accounts/:agent` (admin): another
    /// account of the subscription, signed out until someone signs it in;
    /// `label` names it. The answer's `login` is its id.
    pub async fn add_runner_account(
        &self,
        runner: &str,
        agent: &str,
        label: Option<&str>,
    ) -> Result<AccountsReply> {
        self.post(
            &accounts_path(runner, agent, None),
            &serde_json::json!({ "label": label }),
        )
        .await
    }

    /// `PUT /api/desk/runners/:name/accounts/:agent/order` (admin): the
    /// order runs use the accounts in, by id.
    pub async fn order_runner_accounts(
        &self,
        runner: &str,
        agent: &str,
        order: &[String],
    ) -> Result<AccountsReply> {
        let path = format!("{}/order", accounts_path(runner, agent, None));
        self.send_body(Method::PUT, &path, &serde_json::json!({ "order": order }))
            .await
    }

    /// `DELETE /api/desk/runners/:name/accounts/:agent/:login` (admin): the
    /// account and its sign-in leave the machine (not the main one; refused
    /// while a run is at work on it).
    pub async fn remove_runner_account(
        &self,
        runner: &str,
        agent: &str,
        login: &str,
    ) -> Result<AccountsReply> {
        self.delete(&accounts_path(runner, agent, Some(login))).await
    }

    /// `GET /api/desk/runners/:name/endpoints` (admin): the runner's
    /// pay-per-use endpoints, asked of the runner (409 when it is offline).
    pub async fn endpoints(&self, runner: &str) -> Result<EndpointsReply> {
        self.get(&endpoints_path(runner, None), &[]).await
    }

    /// `PUT /api/desk/runners/:name/endpoints/:endpoint` (admin): adds or
    /// changes one. A key refused by the provider is still saved: the
    /// answer's `endpoints` say so in their `check`.
    pub async fn save_endpoint(
        &self,
        runner: &str,
        name: &str,
        save: &EndpointSave,
    ) -> Result<EndpointsReply> {
        self.send_body(Method::PUT, &endpoints_path(runner, Some(name)), save)
            .await
    }

    /// `DELETE /api/desk/runners/:name/endpoints/:endpoint` (admin): the
    /// endpoint and its key go from the runner's machine.
    pub async fn remove_endpoint(&self, runner: &str, name: &str) -> Result<EndpointsReply> {
        self.delete(&endpoints_path(runner, Some(name))).await
    }

    /// `POST /api/desk/runners/:name/endpoints/:endpoint/refresh` (admin):
    /// reads its models again from the provider (names, thinking and prices
    /// set by hand stay).
    pub async fn refresh_endpoint(&self, runner: &str, name: &str) -> Result<EndpointsReply> {
        let path = format!("{}/refresh", endpoints_path(runner, Some(name)));
        self.post(&path, &serde_json::json!({})).await
    }

    /// `GET /api/desk/settings/fallback`: what a run on a subscription does
    /// when its plan is used up.
    pub async fn plan_out(&self) -> Result<PlanOut> {
        self.get("/api/desk/settings/fallback", &[]).await
    }

    /// `PUT /api/desk/settings/fallback` (admin): changes it; the answer is
    /// the setting now.
    pub async fn set_plan_out(&self, change: &PlanOutChange) -> Result<PlanOut> {
        self.send_body(Method::PUT, "/api/desk/settings/fallback", change)
            .await
    }

    /// `GET /api/desk/settings/compact`: after how many minutes without
    /// activity hq compacts a conversation by itself (0: never).
    pub async fn auto_compact(&self) -> Result<AutoCompact> {
        self.get("/api/desk/settings/compact", &[]).await
    }

    /// `PUT /api/desk/settings/compact` (admin): `minutes`, 0 or 5 to a week;
    /// the answer is the setting now.
    pub async fn set_auto_compact(&self, minutes: u32) -> Result<AutoCompact> {
        let body = serde_json::json!({ "minutes": minutes });
        self.send_body(Method::PUT, "/api/desk/settings/compact", &body)
            .await
    }

    /// hq's installer for hq-runner (`GET /runner/install.sh`, public): run
    /// on a machine as `curl -fsSL <url> | HQ_RUNNER_NAME=<name> bash`.
    pub fn runner_installer_url(&self) -> String {
        format!("{}/runner/install.sh", self.base_url())
    }

    // ---- tokens ----

    /// `POST /api/tokens` (admin): a new token. Its value is in the answer
    /// this once; hq keeps only its hash.
    pub async fn create_token(&self, new: &NewToken) -> Result<CreatedToken> {
        self.post("/api/tokens", new).await
    }

    // ---- live ----

    /// `GET /api/desk/stream` as a never-ending stream that reconnects by
    /// itself (2 s backoff doubling to 30 s; also when the server goes quiet
    /// for longer than 50 s). After every
    /// [`StreamEvent::Connected`], refill what you follow (see
    /// [`crate::RunFeed`]): the stream does not replay what was missed.
    /// Drop it to disconnect.
    pub fn stream(&self) -> BoxStream<'static, StreamEvent> {
        stream::desk_stream(self.clone())
    }

    /// Opens the Desk's live stream (status checked).
    pub(crate) async fn open_stream(&self) -> Result<Response> {
        self.open_sse(&format!("{}/api/desk/stream", self.base_url())).await
    }

    /// Opens an SSE response at `url` (status checked).
    pub(crate) async fn open_sse(&self, url: &str) -> Result<Response> {
        let rb = self
            .inner
            .http
            .get(url)
            .bearer_auth(&self.inner.config.token)
            .header(APP_HEADER, "1")
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            // Every other answer may come gzipped; a compressed stream could
            // sit in a buffer instead of reaching us event by event.
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
        check(rb.send().await?).await
    }

    // ---- plumbing ----

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.inner
            .http
            .request(method, format!("{}{path}", self.base_url()))
            .bearer_auth(&self.inner.config.token)
            .header(APP_HEADER, "1")
            .timeout(REQUEST_TIMEOUT)
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let mut rb = self.request(Method::GET, path);
        if !query.is_empty() {
            rb = rb.query(query);
        }
        self.send_json(rb, &format!("GET {path}")).await
    }

    /// [`New`] since `etag`: hq does not send again what it did then.
    pub(crate) async fn get_new<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        etag: Option<&str>,
    ) -> Result<New<T>> {
        let mut rb = self.request(Method::GET, path);
        if !query.is_empty() {
            rb = rb.query(query);
        }
        if let Some(etag) = etag {
            rb = rb.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let resp = rb.send().await?;
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        let resp = check(resp).await?;
        let etag = resp.headers().get(reqwest::header::ETAG).and_then(|t| t.to_str().ok()).map(str::to_owned);
        Ok(Some((decode(resp, &format!("GET {path}")).await?, etag)))
    }

    pub(crate) async fn post<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        self.send_body(Method::POST, path, body).await
    }

    pub(crate) async fn delete<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send_json(self.request(Method::DELETE, path), &format!("DELETE {path}"))
            .await
    }

    /// `method path` with `body` as JSON.
    pub(crate) async fn send_body<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let what = format!("{method} {path}");
        let rb = self.request(method, path).json(body);
        self.send_json(rb, &what).await
    }

    async fn send_json<T: DeserializeOwned>(&self, rb: RequestBuilder, what: &str) -> Result<T> {
        decode(check(rb.send().await?).await?, what).await
    }
}

/// The JSON of an answer to `what`.
async fn decode<T: DeserializeOwned>(resp: Response, what: &str) -> Result<T> {
    let bytes = resp.bytes().await?;
    serde_json::from_slice(&bytes).map_err(|source| Error::Decode {
        what: what.to_owned(),
        source,
    })
}

/// Turns a non-2xx response into [`Error::Api`] with the server's `{error}`.
async fn check(resp: Response) -> Result<Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    let (message, from_hq) = error_message(status, &body);
    Err(Error::Api { status: status.as_u16(), message, from_hq })
}

/// What went wrong, and whether hq says so (its `{error}`).
fn error_message(status: reqwest::StatusCode, body: &str) -> (String, bool) {
    let from_json = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| match v.get("error") {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(other) if !other.is_null() => Some(other.to_string()),
            _ => None,
        });
    let from_hq = from_json.is_some();
    let text = from_json.unwrap_or_else(|| body.trim().chars().take(300).collect());
    let text = if text.is_empty() { status.canonical_reason().unwrap_or("error").to_owned() } else { text };
    (text, from_hq)
}

/// `/api/desk/runners/:name/endpoints[/:endpoint]`, both encoded.
fn accounts_path(runner: &str, agent: &str, login: Option<&str>) -> String {
    let base = format!(
        "/api/desk/runners/{}/accounts/{}",
        encode_component(runner),
        encode_component(agent)
    );
    match login {
        Some(l) => format!("{base}/{}", encode_component(l)),
        None => base,
    }
}

fn endpoints_path(runner: &str, endpoint: Option<&str>) -> String {
    let base = format!("/api/desk/runners/{}/endpoints", encode_component(runner));
    match endpoint {
        Some(e) => format!("{base}/{}", encode_component(e)),
        None => base,
    }
}

/// Percent-encodes like JavaScript's `encodeURIComponent`.
pub(crate) fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(
            encode_component("Screenshot 17.37.47.png"),
            "Screenshot%2017.37.47.png"
        );
        assert_eq!(encode_component("a/b?c&d=é"), "a%2Fb%3Fc%26d%3D%C3%A9");
        assert_eq!(encode_component("it's (ok)!~*"), "it's%20(ok)!~*");
    }

    #[test]
    fn runs_query_pairs() {
        let q = RunsQuery {
            status: vec![RunStatus::Running, RunStatus::Waiting],
            project: Some("p".into()),
            open: true,
            origin: Some(Origin::Desk),
            limit: Some(9999),
        };
        assert_eq!(
            q.pairs(),
            vec![
                ("status", "running,waiting".to_string()),
                ("project", "p".into()),
                ("open", "1".into()),
                ("origin", "desk".into()),
                ("limit", "500".into()),
            ]
        );
        assert!(RunsQuery::default().pairs().is_empty());
        assert_eq!(
            EventsQuery::after(7, 5000).pairs(),
            vec![("after", "7".into()), ("limit", "2000".into())]
        );
        assert_eq!(EventsQuery::last(20).pairs(), vec![("limit", "20".into())]);
    }

    #[test]
    fn new_run_body() {
        let minimal = serde_json::to_value(NewRun::new("do it")).unwrap();
        assert_eq!(minimal, json!({"brief": "do it", "project": null}));

        let full = NewRun {
            brief: "b".into(),
            agent: Some("codex".into()),
            mode: Some(RunMode::Dispatch),
            model: Some("m".into()),
            effort: Some("high".into()),
            project: Some("proj".into()),
            access: Some(Access::Report),
            title: Some("t".into()),
            runner: Some("r".into()),
            item: Some(12),
            files: vec!["f1".into()],
            private: true,
        };
        assert_eq!(
            serde_json::to_value(full).unwrap(),
            json!({"brief":"b","agent":"codex","mode":"dispatch","model":"m","effort":"high","project":"proj",
                   "access":"report","title":"t","runner":"r","item":12,"files":["f1"],"private":true})
        );
    }

    #[test]
    fn steer_body() {
        assert_eq!(
            serde_json::to_value(Steer::text("hi")).unwrap(),
            json!({"text": "hi"})
        );
        let s = Steer {
            text: "go on".into(),
            files: vec!["abc".into()],
            use_agent: Some(UseAgent {
                agent: "codex".into(),
                model: Some("m".into()),
                effort: None,
            }),
            key: Some("k1".into()),
        };
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            json!({"text":"go on","files":["abc"],"use":{"agent":"codex","model":"m","effort":null},"key":"k1"})
        );
    }

    #[test]
    fn answer_bodies() {
        let a = AskAnswer::Answers(vec![
            QuestionAnswer {
                choices: vec!["Notes".into(), "Activity".into()],
                other: Some("and Home".into()),
                ..Default::default()
            },
            QuestionAnswer {
                other: Some("free text".into()),
                ..Default::default()
            },
            QuestionAnswer {
                dismiss: true,
                ..Default::default()
            },
        ]);
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            json!({"answers":[{"choices":["Notes","Activity"],"other":"and Home"},{"other":"free text"},{"dismiss":true}]})
        );
        let p = AskAnswer::Plan {
            decision: Decision::Change,
            comments: vec![StepComment {
                step: 2,
                text: "keep newest".into(),
            }],
            comment: Some("Monday".into()),
        };
        assert_eq!(
            serde_json::to_value(p).unwrap(),
            json!({"decision":"change","comments":[{"step":2,"text":"keep newest"}],"comment":"Monday"})
        );
        let approve = AskAnswer::Plan {
            decision: Decision::Approve,
            comments: vec![],
            comment: None,
        };
        assert_eq!(
            serde_json::to_value(approve).unwrap(),
            json!({"decision":"approve"})
        );
        assert_eq!(
            serde_json::to_value(AskAnswer::Text("hi".into())).unwrap(),
            json!({"text":"hi"})
        );
    }

    #[test]
    fn error_messages() {
        let s = reqwest::StatusCode::NOT_FOUND;
        assert_eq!(
            error_message(s, r#"{"error":"run 9 not found"}"#),
            ("run 9 not found".into(), true)
        );
        assert_eq!(
            error_message(s, "<html>gateway</html>"),
            ("<html>gateway</html>".into(), false)
        );
        assert_eq!(error_message(s, ""), ("Not Found".into(), false));
    }
}

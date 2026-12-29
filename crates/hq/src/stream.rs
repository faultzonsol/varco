//! The live Desk stream: `GET /api/desk/stream`, one global SSE feed of
//! `data: <json>` lines, parsed into [`DeskUpdate`]s, reconnecting forever.

use std::collections::VecDeque;
use std::time::Duration;

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::Client;
use crate::de;
use crate::models::{Access, Ask, Event, Run, RunId, Runner, TaskChange};
use crate::sse::{SseMessage, SseParser};

/// First reconnect delay; doubles on each failed attempt up to [`MAX_BACKOFF`].
const INITIAL_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// The server comments `: beat` every 20 s; this long without a byte means
/// the connection is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(50);

/// What [`Client::stream`] yields.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    /// (Re)connected. Anything that happened while disconnected is not
    /// replayed: refill followed runs now.
    Connected,
    Update(DeskUpdate),
    /// The connection failed or dropped (the reason); a reconnect follows.
    Disconnected(String),
    /// As `Disconnected`, because hq does not take the token (any more).
    Refused(String),
}

/// One payload of the live stream.
#[derive(Debug, Clone, PartialEq)]
pub enum DeskUpdate {
    /// A run row changed (no `last`/`asks` here).
    Run(Box<Run>),
    /// A new event of a run.
    Event(Box<EventUpdate>),
    /// An ask was created, answered or closed.
    Ask(Box<AskUpdate>),
    /// A message of a run was rewritten: its events from `seq` on are gone,
    /// with the asks made since.
    Rewind(Box<RewindUpdate>),
    /// A chat was deleted for good, with everything in it.
    Deleted(Box<DeletedUpdate>),
    /// Messages of a run were deleted, one by one: the others stay.
    Forgot(Box<ForgotUpdate>),
    /// The message a run's agent is writing, the whole text so far (hq does
    /// not store it): the run's next event replaces it.
    Partial(Box<PartialUpdate>),
    /// The runners' state.
    Runners(Vec<Runner>),
    /// `{type:"login",…}` (raw).
    Login(Value),
    /// An admin turned a plugin on or off: the ids of the plugins on now.
    Plugins(Vec<String>),
    /// A run changed a task (its chat shows the change as a chip).
    Task(Box<TaskUpdate>),
    /// An automation or a wait was saved, deleted, fired or turned off:
    /// views read the list again (and the runs whose waits it was).
    Schedules { id: u64, project: Option<String> },
    /// A project was created, changed, renamed or removed: clients read
    /// their list of projects again.
    Projects,
    /// A type this client does not know.
    Other { kind: String, raw: Value },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    pub event: Event,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    pub ask: Ask,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    pub task: TaskChange,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RewindUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// The first event dropped (the rewritten message; 0: the brief).
    #[serde(deserialize_with = "de::nullable")]
    pub seq: u64,
    /// The last event the run had: the next one comes after it.
    #[serde(deserialize_with = "de::nullable")]
    pub upto: u64,
    /// The private stretch it was in ([`crate::Run::private`]): only that
    /// one's events are gone.
    #[serde(deserialize_with = "de::nullable")]
    pub private: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeletedUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// Said once, on connecting: the last chats deleted, some of which may
    /// have gone while this client was off (`run` is 0 then).
    #[serde(deserialize_with = "de::nullable")]
    pub runs: Vec<RunId>,
}

impl DeletedUpdate {
    /// Every chat it says is gone.
    pub fn all(&self) -> impl Iterator<Item = RunId> + '_ {
        (self.run > 0).then_some(self.run).into_iter().chain(self.runs.iter().copied())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForgotUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// The events that are gone.
    #[serde(deserialize_with = "de::nullable")]
    pub seqs: Vec<u64>,
    /// The ones that repeated them among other words, with the words left.
    #[serde(deserialize_with = "de::nullable")]
    pub texts: Vec<(u64, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartialUpdate {
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    #[serde(deserialize_with = "de::opt_string")]
    pub project: Option<String>,
    pub access: Access,
    #[serde(deserialize_with = "de::nullable")]
    pub created_by: String,
    /// The run's last event when the text was sent.
    #[serde(deserialize_with = "de::nullable")]
    pub seq: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub text: String,
}

impl DeskUpdate {
    /// Parses one `data:` payload.
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        // Read the tag first, then the payload straight from the text (a
        // `Value` detour would reorder objects).
        #[derive(Deserialize)]
        struct Tag {
            #[serde(rename = "type", default, deserialize_with = "de::nullable")]
            kind: String,
        }
        #[derive(Deserialize)]
        struct RunMsg {
            #[serde(default)]
            run: Run,
        }
        #[derive(Deserialize)]
        struct RunnersMsg {
            #[serde(default, deserialize_with = "de::nullable")]
            runners: Vec<Runner>,
        }
        #[derive(Deserialize)]
        struct PluginsMsg {
            #[serde(default, deserialize_with = "de::nullable")]
            plugins: Vec<String>,
        }
        #[derive(Deserialize)]
        struct SchedulesMsg {
            #[serde(default, deserialize_with = "de::nullable")]
            id: u64,
            #[serde(default, deserialize_with = "de::opt_string")]
            project: Option<String>,
        }
        let Tag { kind } = serde_json::from_str(json)?;
        Ok(match kind.as_str() {
            "run" => DeskUpdate::Run(Box::new(serde_json::from_str::<RunMsg>(json)?.run)),
            "event" => DeskUpdate::Event(Box::new(serde_json::from_str(json)?)),
            "ask" => DeskUpdate::Ask(Box::new(serde_json::from_str(json)?)),
            "partial" => DeskUpdate::Partial(Box::new(serde_json::from_str(json)?)),
            "rewind" => DeskUpdate::Rewind(Box::new(serde_json::from_str(json)?)),
            "deleted" => DeskUpdate::Deleted(Box::new(serde_json::from_str(json)?)),
            "forgot" => DeskUpdate::Forgot(Box::new(serde_json::from_str(json)?)),
            "runners" => DeskUpdate::Runners(serde_json::from_str::<RunnersMsg>(json)?.runners),
            "login" => DeskUpdate::Login(serde_json::from_str(json)?),
            "plugins" => DeskUpdate::Plugins(serde_json::from_str::<PluginsMsg>(json)?.plugins),
            "projects" => DeskUpdate::Projects,
            "task" => DeskUpdate::Task(Box::new(serde_json::from_str(json)?)),
            "schedules" => {
                let m: SchedulesMsg = serde_json::from_str(json)?;
                DeskUpdate::Schedules { id: m.id, project: m.project }
            }
            _ => DeskUpdate::Other {
                kind,
                raw: serde_json::from_str(json)?,
            },
        })
    }

    /// The run this update is about, if any.
    pub fn run_id(&self) -> Option<RunId> {
        match self {
            DeskUpdate::Run(r) => Some(r.id),
            DeskUpdate::Event(e) => Some(e.run),
            DeskUpdate::Ask(a) => Some(a.run),
            DeskUpdate::Partial(p) => Some(p.run),
            DeskUpdate::Rewind(r) => Some(r.run),
            DeskUpdate::Deleted(d) => (d.run > 0).then_some(d.run),
            DeskUpdate::Forgot(f) => Some(f.run),
            DeskUpdate::Task(t) => Some(t.run),
            _ => None,
        }
    }
}

enum Phase {
    Connect,
    Sleep(Duration),
    /// The response body, already run through an [`SseParser`]: each item
    /// is the messages one chunk completed.
    Open(BoxStream<'static, reqwest::Result<Vec<SseMessage>>>),
}

struct Machine {
    client: Client,
    phase: Phase,
    backoff: Duration,
    queue: VecDeque<StreamEvent>,
}

impl Machine {
    fn drop_connection(&mut self, reason: String) -> StreamEvent {
        self.phase = Phase::Sleep(self.backoff);
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        tracing::debug!("hq stream: {reason}");
        StreamEvent::Disconnected(reason)
    }

    async fn next(&mut self) -> StreamEvent {
        loop {
            if let Some(ev) = self.queue.pop_front() {
                return ev;
            }
            match &mut self.phase {
                Phase::Sleep(d) => {
                    tokio::time::sleep(*d).await;
                    self.phase = Phase::Connect;
                }
                Phase::Connect => match self.client.open_stream().await {
                    Ok(resp) => {
                        self.backoff = INITIAL_BACKOFF;
                        let mut parser = SseParser::new();
                        let body = resp
                            .bytes_stream()
                            .map(move |chunk| chunk.map(|c| parser.push(&c)));
                        self.phase = Phase::Open(body.boxed());
                        return StreamEvent::Connected;
                    }
                    Err(e) if e.is_unauthorized() => {
                        self.drop_connection(e.to_string());
                        return StreamEvent::Refused(e.to_string());
                    }
                    Err(e) => return self.drop_connection(e.to_string()),
                },
                Phase::Open(body) => match tokio::time::timeout(IDLE_TIMEOUT, body.next()).await {
                    Ok(Some(Ok(messages))) => {
                        for msg in messages {
                            match DeskUpdate::parse(&msg.data) {
                                Ok(u) => self.queue.push_back(StreamEvent::Update(u)),
                                Err(e) => tracing::warn!("hq stream: unreadable payload: {e}"),
                            }
                        }
                    }
                    Ok(Some(Err(e))) => {
                        return self.drop_connection(format!("stream read failed: {e}"));
                    }
                    Ok(None) => return self.drop_connection("stream closed by the server".into()),
                    Err(_) => {
                        return self
                            .drop_connection(format!("no data for {} s", IDLE_TIMEOUT.as_secs()));
                    }
                },
            }
        }
    }
}

pub(crate) fn desk_stream(client: Client) -> BoxStream<'static, StreamEvent> {
    let machine = Machine {
        client,
        phase: Phase::Connect,
        backoff: INITIAL_BACKOFF,
        queue: VecDeque::new(),
    };
    stream::unfold(machine, |mut m| async move {
        let ev = m.next().await;
        Some((ev, m))
    })
    .boxed()
}

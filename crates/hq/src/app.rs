//! Agents use the Brains app (`/api/app`, hq's `app` plugin): an agent in a
//! Desk chat asks hq (`hq_app`) to open a page beside its chat, read it, take
//! a screenshot, click, type, run a command in a terminal or open a file. hq
//! sends each request down this desktop app's [`Client::app_requests`]
//! stream; the app does it and answers with [`Client::app_reply`].

use std::collections::VecDeque;
use std::time::Duration;

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde::Deserialize;
use serde_json::Value;

use crate::client::Client;
use crate::de;
use crate::error::Result;
use crate::models::RunId;
use crate::sse::SseParser;

const INITIAL_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// The plugin is off (404): ask again this much later.
const OFF_WAIT: Duration = Duration::from_secs(300);
const IDLE_TIMEOUT: Duration = Duration::from_secs(50);

/// One request of an agent (`{type: "request", …}` on the stream).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppRequest {
    #[serde(deserialize_with = "de::nullable")]
    pub id: u64,
    /// The run that asks.
    #[serde(deserialize_with = "de::nullable")]
    pub run: RunId,
    /// The chat it belongs to (its root run): what it opens goes beside it.
    #[serde(deserialize_with = "de::nullable")]
    pub chat: RunId,
    /// `open`, `read`, `shot`, `click`, `type`, `key`, `scroll`, `back`,
    /// `forward`, `reload`, `eval`, `close`, `tabs`, `terminal`,
    /// `terminal_read`, `file`.
    #[serde(deserialize_with = "de::nullable")]
    pub action: String,
    /// `url`, `tab`, `ref`, `selector`, `x`, `y`, `text`, `enter`, `key`,
    /// `dy`, `js`, `command`, `path`, as the agent gave them.
    pub args: Value,
}

impl AppRequest {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.args.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        self.args.get(key).and_then(Value::as_f64)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.args.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// Parses one `data:` payload; `None` for anything but a request.
    pub fn parse(json: &str) -> Option<AppRequest> {
        #[derive(Deserialize)]
        struct Tag {
            #[serde(rename = "type", default)]
            kind: String,
        }
        let tag: Tag = serde_json::from_str(json).ok()?;
        (tag.kind == "request")
            .then(|| serde_json::from_str(json).ok())
            .flatten()
    }
}

impl Client {
    /// `GET /api/app/stream?host=&os=`: the agents' requests for this app,
    /// reconnecting forever (every few minutes while the plugin is off).
    pub fn app_requests(&self, host: &str, os: &str) -> BoxStream<'static, AppRequest> {
        let url = format!(
            "{}/api/app/stream?host={}&os={}",
            self.base_url(),
            crate::client::encode_component(host),
            crate::client::encode_component(os)
        );
        struct State {
            client: Client,
            url: String,
            body: Option<BoxStream<'static, reqwest::Result<Vec<crate::sse::SseMessage>>>>,
            backoff: Duration,
            queue: VecDeque<AppRequest>,
        }
        let state = State {
            client: self.clone(),
            url,
            body: None,
            backoff: INITIAL_BACKOFF,
            queue: VecDeque::new(),
        };
        stream::unfold(state, |mut s| async move {
            loop {
                if let Some(request) = s.queue.pop_front() {
                    return Some((request, s));
                }
                let Some(body) = s.body.as_mut() else {
                    match s.client.open_sse(&s.url).await {
                        Ok(resp) => {
                            s.backoff = INITIAL_BACKOFF;
                            let mut parser = SseParser::new();
                            s.body = Some(
                                resp.bytes_stream()
                                    .map(move |chunk| chunk.map(|c| parser.push(&c)))
                                    .boxed(),
                            );
                        }
                        Err(e) => {
                            let wait = if e.status() == Some(404) { OFF_WAIT } else { s.backoff };
                            tracing::debug!("app requests: {e}");
                            s.backoff = (s.backoff * 2).min(MAX_BACKOFF);
                            tokio::time::sleep(wait).await;
                        }
                    }
                    continue;
                };
                match tokio::time::timeout(IDLE_TIMEOUT, body.next()).await {
                    Ok(Some(Ok(messages))) => {
                        s.queue.extend(messages.iter().filter_map(|m| AppRequest::parse(&m.data)));
                    }
                    _ => {
                        s.body = None;
                        tokio::time::sleep(s.backoff).await;
                    }
                }
            }
        })
        .boxed()
    }

    /// `POST /api/app/requests/:id`: what the app did for request `id`
    /// (`{ok, error?, image?: {data, mime}, …}`).
    pub async fn app_reply(&self, id: u64, reply: &Value) -> Result<Value> {
        self.post(&format!("/api/app/requests/{id}"), reply).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_parses_and_anything_else_is_skipped() {
        let r = AppRequest::parse(
            r#"{"type":"request","id":7,"run":12,"chat":10,"action":"click","args":{"ref":3,"enter":true,"url":"https://a.b"}}"#,
        )
        .unwrap();
        assert_eq!((r.id, r.run, r.chat, r.action.as_str()), (7, 12, 10, "click"));
        assert_eq!(r.num("ref"), Some(3.0));
        assert!(r.flag("enter"));
        assert_eq!(r.str("url"), Some("https://a.b"));
        assert_eq!(r.str("selector"), None);
        assert!(AppRequest::parse(r#"{"type":"hello"}"#).is_none());
        assert!(AppRequest::parse("not json").is_none());
    }
}

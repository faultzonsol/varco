//! The chats kept on a machine (`/api/desk/runners/:name/chats`, the `chats`
//! plugin, admins only): the Claude Code and Codex sessions its runner finds
//! on its disk, those started outside hq too, newest first. Resume takes one
//! over as a Desk run in its folder, with its conversation shown; the next
//! message goes on with the same session.

use serde::{Deserialize, Serialize};

use crate::client::{Client, encode_component};
use crate::de;
use crate::error::Result;
use crate::models::{CreatedRun, RunId, Timestamp};

/// One chat on a runner's disk.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MachineChat {
    /// claude | codex
    #[serde(deserialize_with = "de::nullable")]
    pub harness: String,
    #[serde(deserialize_with = "de::nullable")]
    pub session: String,
    /// The folder it was started in, where it goes on.
    #[serde(deserialize_with = "de::nullable")]
    pub cwd: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    #[serde(deserialize_with = "de::ts", skip_serializing)]
    pub updated: Option<Timestamp>,
    /// Its folder is no longer on the machine: it cannot go on there.
    #[serde(deserialize_with = "de::flag")]
    pub gone: bool,
    /// The project of its folder, when hq recognises one.
    pub project: Option<String>,
    /// The newest Desk run on this session.
    #[serde(skip_serializing)]
    pub run: Option<ChatRun>,
}

impl MachineChat {
    /// The CLI's name as people know it.
    pub fn cli(&self) -> &'static str {
        if self.harness == "codex" {
            "Codex"
        } else {
            "Claude Code"
        }
    }

    /// The Desk run that has it open (not closed): Open, not Resume.
    pub fn open_run(&self) -> Option<RunId> {
        self.run
            .as_ref()
            .filter(|r| r.status != "done")
            .map(|r| r.id)
    }
}

/// The Desk run a chat has been on.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ChatRun {
    pub id: RunId,
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ChatsReply {
    chats: Vec<MachineChat>,
}

impl Client {
    /// `GET /api/desk/runners/:name/chats`: the newest chats on the machine
    /// (`q` searches title, folder and session id; `harness` claude or codex).
    pub async fn machine_chats(
        &self,
        runner: &str,
        q: &str,
        harness: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MachineChat>> {
        let mut query = vec![("q", q.to_owned()), ("limit", limit.to_string())];
        if let Some(h) = harness {
            query.push(("harness", h.to_owned()));
        }
        let path = format!("/api/desk/runners/{}/chats", encode_component(runner));
        let reply: ChatsReply = self.get(&path, &query).await?;
        Ok(reply.chats)
    }

    /// `POST /api/desk/runners/:name/chats/resume`: the chat taken over as a
    /// Desk run on its own CLI.
    pub async fn resume_chat(&self, runner: &str, chat: &MachineChat) -> Result<CreatedRun> {
        let path = format!(
            "/api/desk/runners/{}/chats/resume",
            encode_component(runner)
        );
        self.post(&path, chat).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_reads_from_hq_and_goes_back_without_what_hq_added() {
        let chat: MachineChat = serde_json::from_value(serde_json::json!({
            "harness": "codex", "session": "00000000-0000-4000-8000-000000000001", "cwd": "/home/user/projects/demo.example",
            "title": "Add CSV export", "updated": "2026-12-08T00:55:13.217Z", "size": 690, "gone": false,
            "project": "demo.example", "run": { "id": 12, "status": "waiting", "title": "Add CSV export" }
        }))
        .unwrap();
        assert_eq!(chat.cli(), "Codex");
        assert_eq!(chat.open_run(), Some(12));
        assert!(chat.updated.is_some());
        let sent = serde_json::to_value(&chat).unwrap();
        assert_eq!(sent["project"], "demo.example");
        assert!(sent.get("run").is_none() && sent.get("updated").is_none());
        let closed = MachineChat {
            run: Some(ChatRun {
                id: 3,
                status: "done".into(),
                title: String::new(),
            }),
            ..chat
        };
        assert_eq!(closed.open_run(), None);
    }
}

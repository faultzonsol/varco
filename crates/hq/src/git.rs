//! hq's git plugin (`/api/git/commits`): the commit timeline across every
//! project the token reads.

use serde::{Deserialize, Serialize};

use crate::client::Client;
use crate::de;
use crate::error::Result;
use crate::models::Timestamp;

/// One commit of the timeline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitCommit {
    #[serde(deserialize_with = "de::nullable")]
    pub project: String,
    #[serde(deserialize_with = "de::nullable")]
    pub sha: String,
    #[serde(deserialize_with = "de::nullable")]
    pub author: String,
    #[serde(deserialize_with = "de::ts")]
    pub at: Option<Timestamp>,
    #[serde(deserialize_with = "de::nullable")]
    pub subject: String,
    /// Reached from the project's main branch (false: only on a branch).
    #[serde(deserialize_with = "de::flag")]
    pub on_main: bool,
}

/// `GET /api/git/commits`: a page of the timeline, newest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GitCommits {
    #[serde(deserialize_with = "de::nullable")]
    pub commits: Vec<GitCommit>,
    /// The offset of the next page; `None` at the end.
    #[serde(deserialize_with = "de::opt_id")]
    pub next_offset: Option<u64>,
}

impl Client {
    /// `GET /api/git/commits`: the timeline, newest first; `project` narrows
    /// it to one project, `offset` is the previous page's `next_offset`.
    pub async fn git_commits(
        &self,
        project: Option<&str>,
        offset: u64,
        limit: u32,
    ) -> Result<GitCommits> {
        let mut q = vec![("limit", limit.to_string())];
        if let Some(p) = project {
            q.push(("project", p.to_string()));
        }
        if offset > 0 {
            q.push(("offset", offset.to_string()));
        }
        self.get("/api/git/commits", &q).await
    }
}

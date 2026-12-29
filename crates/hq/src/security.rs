//! hq's security watch (`/api/security`, the `security` plugin, admins only):
//! what it found on the servers and sites, worst first. hq only reports; the
//! one thing a person does here is say a finding was seen, resolved, or that a
//! server's current state is its normal.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::{Client, New, encode_component};
use crate::de;
use crate::error::Result;
use crate::models::Timestamp;

/// Everything the Security page shows, in one read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecuritySnapshot {
    /// The state in one plain sentence.
    #[serde(deserialize_with = "de::nullable")]
    pub sentence: String,
    pub counts: SecurityCounts,
    /// Open and acknowledged findings, worst first.
    #[serde(deserialize_with = "de::nullable")]
    pub findings: Vec<SecurityFinding>,
    #[serde(deserialize_with = "de::nullable")]
    pub servers: Vec<SecurityServer>,
    #[serde(deserialize_with = "de::nullable")]
    pub sites: Vec<SecuritySite>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityCounts {
    pub servers: u64,
    pub watched: u64,
    pub silent: u64,
    pub sites: u64,
    pub up: u64,
    pub down: u64,
    /// Findings still open (not acknowledged).
    pub open: u64,
    /// critical | high | medium | low, of the worst finding.
    pub worst: Option<String>,
}

/// Something that needs a look on a server or a site.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityFinding {
    pub id: u64,
    /// `host:<resource id>` or a site's origin.
    #[serde(deserialize_with = "de::nullable")]
    pub target: String,
    /// The server's name or the site's host.
    #[serde(deserialize_with = "de::nullable")]
    pub r#where: String,
    /// server | site
    #[serde(deserialize_with = "de::nullable")]
    pub kind: String,
    #[serde(deserialize_with = "de::nullable")]
    pub check_id: String,
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    /// critical | high | medium | low
    #[serde(deserialize_with = "de::nullable")]
    pub severity: String,
    #[serde(deserialize_with = "de::nullable")]
    pub title: String,
    /// open | acknowledged
    #[serde(deserialize_with = "de::nullable")]
    pub status: String,
    pub count: u64,
    #[serde(deserialize_with = "de::ts")]
    pub first_seen: Option<Timestamp>,
    #[serde(deserialize_with = "de::ts")]
    pub last_seen: Option<Timestamp>,
    /// The bug item a critical finding opened.
    pub item_id: Option<u64>,
}

impl SecurityFinding {
    /// A check about what the server has now (ports, accounts, keys, files):
    /// "accept as normal" applies to it.
    pub fn acceptable(&self) -> bool {
        self.kind == "server"
            && matches!(
                self.check_id.as_str(),
                "port" | "user" | "sudoer" | "key" | "file" | "dpkg"
            )
    }
}

/// A server or vm hq knows, watched by a sensor or not.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityServer {
    pub id: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::flag")]
    pub watched: bool,
    #[serde(deserialize_with = "de::ts")]
    pub last_report: Option<Timestamp>,
    #[serde(deserialize_with = "de::flag")]
    pub silent: bool,
    pub open: u64,
    pub worst: Option<String>,
    pub day: SecurityDay,
    #[serde(deserialize_with = "de::nullable")]
    pub ports: Vec<SecurityPort>,
    pub updates: Option<SecurityUpdates>,
}

/// The last 24 hours of a server.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityDay {
    pub failed: u64,
    pub logins: u64,
    pub sudo: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityPort {
    /// `tcp/22`
    #[serde(deserialize_with = "de::nullable")]
    pub key: String,
    pub process: Option<String>,
    /// Published by Docker: advice, not a finding.
    #[serde(deserialize_with = "de::flag")]
    pub container: bool,
    /// In the server's baseline.
    #[serde(deserialize_with = "de::flag")]
    pub expected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecurityUpdates {
    pub security: u64,
    pub other: u64,
    /// How old the server's package lists are: "up to date" is as of then.
    pub lists_days: Option<u64>,
    #[serde(deserialize_with = "de::flag")]
    pub reboot: bool,
}

impl SecurityUpdates {
    /// "2 security · needs a restart · lists 40 days old", the last over a week.
    pub fn label(&self) -> String {
        let mut label = match self.security {
            0 => "up to date".to_owned(),
            n => format!("{n} security"),
        };
        if self.reboot {
            label.push_str(" · needs a restart");
        }
        if let Some(days) = self.lists_days.filter(|&days| days > 7) {
            label.push_str(&format!(" · lists {days} days old"));
        }
        label
    }
}

/// A site hq probes from outside.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecuritySite {
    #[serde(deserialize_with = "de::nullable")]
    pub origin: String,
    #[serde(deserialize_with = "de::nullable")]
    pub host: String,
    pub project: Option<String>,
    /// `None` until first probed.
    pub up: Option<bool>,
    #[serde(deserialize_with = "de::flag")]
    pub down: bool,
    pub ms: Option<u64>,
    pub cert_days: Option<i64>,
    /// Security headers it lacks (advice, never alerted).
    #[serde(deserialize_with = "de::nullable")]
    pub advice: Vec<String>,
}

/// What a person does with a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingAction {
    Acknowledge,
    Resolve,
    Reopen,
}

impl Client {
    /// `GET /api/security` (admins, plugin `security`): the whole page.
    pub async fn security(&self, etag: Option<&str>) -> Result<New<SecuritySnapshot>> {
        self.get_new("/api/security", &[], etag).await
    }

    /// `POST /api/security/findings/<id>`: acknowledge, resolve or reopen.
    pub async fn security_act(&self, id: u64, action: FindingAction) -> Result<serde_json::Value> {
        self.post(
            &format!("/api/security/findings/{id}"),
            &json!({ "action": action }),
        )
        .await
    }

    /// `POST /api/security/hosts/<name>/accept`: the server's current ports,
    /// accounts, keys and files become its normal.
    pub async fn security_accept(&self, server: &str) -> Result<serde_json::Value> {
        let name = encode_component(server);
        self.post(&format!("/api/security/hosts/{name}/accept"), &json!({}))
            .await
    }
}

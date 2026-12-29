//! hq's phone notifications (`/api/push`, the `push` plugin): a phone gives hq
//! its APNs or FCM token, and hq tells it when one of the person's
//! conversations asks them something, has a plan to approve, or ends its turn.
//! Opening a run on one phone takes its notification off the others.

use serde::Serialize;
use serde_json::{Value, json};

use crate::client::{Client, encode_component};
use crate::error::Result;

/// A phone's push token (`POST /api/push/devices`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PushDevice {
    /// `ios` or `android`.
    pub platform: String,
    /// The APNs device token (hex) or the FCM registration token.
    pub token: String,
    /// APNs only: `sandbox` for a development build, else `production`.
    pub env: String,
    /// The phone's name, for the person's list of devices.
    pub label: String,
}

impl Client {
    /// `POST /api/push/devices`: this phone gets the person's notifications
    /// (registering again only refreshes it).
    pub async fn register_push(&self, device: &PushDevice) -> Result<Value> {
        self.post("/api/push/devices", device).await
    }

    /// `DELETE /api/push/devices/:token`: this phone no longer gets them.
    pub async fn unregister_push(&self, token: &str) -> Result<Value> {
        self.delete(&format!("/api/push/devices/{}", encode_component(token)))
            .await
    }

    /// `POST /api/push/seen/:run`: the run is open on this phone, its
    /// notification goes from the person's other phones.
    pub async fn push_seen(&self, run: u64) -> Result<Value> {
        self.post(&format!("/api/push/seen/{run}"), &json!({})).await
    }
}

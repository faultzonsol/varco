//! varco-hq: async client for the hq server's Desk API, the chat that
//! starts and steers coding-agent runs.
//!
//! - [`Config::load`] reads `HQ_URL`/`HQ_TOKEN` or `~/.config/hq/config.json`.
//! - [`Client`] has one typed method per route (runs, steer/stop/close,
//!   files, asks, catalog, usage, runners).
//! - [`Client::stream`] is the live SSE feed, reconnecting by itself.
//! - [`RunFeed`] keeps one run's events complete and ordered across fetches,
//!   live events and reconnects.
//!
//! Everything runs on tokio (reqwest); in gpui, spawn through `gpui_tokio`.

mod accounts;
mod analytics;
mod app;
mod bots;
mod business;
mod chats;
mod client;
mod config;
mod de;
mod error;
mod feed;
mod git;
mod inbox;
mod mail;
mod models;
mod push;
mod schedules;
mod security;
pub mod sse;
mod stream;

pub use accounts::*;
pub use analytics::*;
pub use app::AppRequest;
pub use bots::*;
pub use business::*;
pub use chats::*;
pub use client::{
    AskAnswer, Client, CloseAs, EventsQuery, MAX_RUNS_PAGE, New, NewRun, ProjectSave, Rewind,
    RunUse, RunsQuery, Steer, UseAgent, UseFallback,
};
pub use config::Config;
pub use error::{Error, Result};
pub use feed::{Applied, OPEN_TAIL, RunFeed};
pub use git::*;
pub use inbox::*;
pub use mail::*;
pub use models::*;
pub use push::*;
pub use schedules::*;
pub use security::*;
pub use stream::{
    AskUpdate, DeletedUpdate, DeskUpdate, EventUpdate, ForgotUpdate, PartialUpdate, RewindUpdate,
    StreamEvent, TaskUpdate,
};

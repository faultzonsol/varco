//! A browser engine for Rust apps. The optional `native` module renders trusted local HTML.
//! The default `servo` backend handles web content as described below.
//!
//! `Browser::start` runs Servo on a thread of its own: every tab is a
//! Servo `WebView` rendering into an offscreen framebuffer, and each new
//! frame reaches the app as BGRA pixels (one in flight per tab, paced by
//! [`Command::FrameShown`]). The app draws them as images: the page is
//! part of its UI (rounded corners, menus over it), not a native window on
//! top.
//!
//! Servo starts once per process (SpiderMonkey initialises once, and so does
//! winit, whose hidden window gives Servo its GL context, but on macOS):
//! the engine lives from the first page to the app's exit. The pages run in
//! processes of their own on Linux and Windows, closed (`page_process`):
//! one that crashes takes with it only its tab. On macOS they
//! run in the app's, and one that crashes leaves the browser stopped until
//! the app restarts.
//!
//! What the two say to each other, [`Command`], [`Event`] and [`Frame`], is
//! the crate `varco-api`, which this one gives out whole.

pub use varco_api::*;

#[cfg(feature = "native")]
pub mod native;

#[cfg(all(feature = "reader", target_os = "linux"))]
pub mod reader;

#[cfg(feature = "servo")]
mod apart;
#[cfg(all(feature = "servo", target_os = "linux"))]
mod card;
#[cfg(feature = "servo")]
pub use varco_player as decode;
#[cfg(feature = "servo")]
mod distant;
#[cfg(feature = "servo")]
mod engine;
#[cfg(all(feature = "servo", target_os = "macos"))]
mod mac;
#[cfg(feature = "servo")]
mod media;
#[cfg(all(feature = "servo", target_os = "linux"))]
mod moving;
#[cfg(feature = "servo")]
mod mse;
#[cfg(feature = "servo")]
mod sound;
#[cfg(feature = "servo")]
pub mod steps;
#[cfg(all(feature = "servo", not(target_os = "macos")))]
mod winit_loop;

#[cfg(feature = "servo")]
use std::collections::HashMap;
#[cfg(feature = "servo")]
use std::path::PathBuf;

#[cfg(feature = "servo")]
pub use apart::{page_process, page_program};
#[cfg(feature = "servo")]
pub use net::request_interceptor::{ResourceFilter, set_resource_filter};

/// The running engine. Commands are cheap to send; dropping it shuts Servo
/// down (cookies and site storage flushed), waiting a moment for that.
#[cfg(feature = "servo")]
pub struct Browser {
    inner: engine::Handle,
}

#[cfg(feature = "servo")]
impl Browser {
    /// Start Servo, keeping cookies and site storage in `profile` when
    /// given, and playing the pages' videos and sounds with the `ffmpeg`
    /// program when given ([`Event::NoPlayer`] tells of a page that wants it).
    /// On Linux `varco-video` in the same folder, when `ffmpeg` is a full path,
    /// decodes videos on the graphics card.
    /// `on_incoming` runs on the engine's thread for every event and
    /// frame, and once with [`Incoming::Exited`] if the engine stops on its
    /// own. Once per process: a second start is an error, and so is one without
    /// [`page_process`] at the start of `main`.
    pub fn start(
        profile: Option<PathBuf>,
        ffmpeg: Option<PathBuf>,
        on_incoming: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Browser> {
        Self::start_as(None, profile, ffmpeg, on_incoming)
    }

    /// The same, and what the browser calls itself to sites, in requests and to scripts (`User-Agent`): for an
    /// app that has a name of its own, not to pass for another browser. `None` is Varco's: Servo's, with the word
    /// Firefox that Servo has in it, and then `Varco/` and the version.
    pub fn start_as(
        user_agent: Option<String>,
        profile: Option<PathBuf>,
        ffmpeg: Option<PathBuf>,
        on_incoming: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Browser> {
        if user_agent.as_ref().is_some_and(|name| name.is_empty() || !name.bytes().all(|b| (b' '..=b'~').contains(&b))) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a user agent is one line of plain ASCII"));
        }
        Ok(Browser {
            inner: engine::Handle::start(user_agent, profile, ffmpeg, on_incoming)?,
        })
    }

    /// Queue a command (dropped silently once the engine has stopped: the
    /// app hears [`Incoming::Exited`] for that).
    pub fn send(&self, command: Command) {
        self.inner.send(command);
    }

    /// Replace the app's user stylesheet for future page loads in every tab.
    pub fn set_user_style(&self, css: Option<String>) {
        self.inner.style(css);
    }

    /// The person's answers to the sites that asked to show notifications, by origin
    /// (`https://site.example`): what the pages read as `Notification.permission`. In private
    /// tabs it is always denied.
    pub fn set_notify_choices(&self, choices: HashMap<String, bool>) {
        script::set_notification_choices(choices);
    }
}

/// Pick mode's probe (inspect.js) for the point `x`, `y` (CSS pixels).
#[cfg(feature = "servo")]
fn inspect_script(x: f32, y: f32, pick: bool) -> String {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    include_str!("inspect.js")
        .replace("__X__", &format!("{:.2}", finite(x)))
        .replace("__Y__", &format!("{:.2}", finite(y)))
        .replace("__PICK__", if pick { "true" } else { "false" })
}

/// Find in the page (find.js), which answers what [`found`] reads.
#[cfg(feature = "servo")]
fn find_script(text: &str, forward: bool, again: bool, match_case: bool) -> String {
    let asked = serde_json::json!({ "text": text, "forward": forward, "again": again, "matchCase": match_case });
    include_str!("find.js").trim_end().replace("__ASKED__", &asked.to_string())
}

/// "3/12": the one shown, and how many there are.
#[cfg(feature = "servo")]
fn found(answer: &str) -> (usize, usize) {
    let number = |text: &str| text.parse().unwrap_or(0);
    answer.split_once('/').map_or((0, 0), |(which, all)| (number(which), number(all)))
}

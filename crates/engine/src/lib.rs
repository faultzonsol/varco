//! A browser engine for Rust apps: Servo, inside the app (on macOS WebKit, the
//! system's own: [`mac`]).
//!
//! [`Browser::start`] runs Servo on a thread of its own: every tab is a
//! Servo `WebView` rendering into an offscreen framebuffer, and each new
//! frame reaches the app as BGRA pixels (one in flight per tab, paced by
//! [`Command::FrameShown`]). The app draws them as images: the page is
//! part of its UI (rounded corners, menus over it), not a native window on
//! top.
//!
//! Servo starts once per process (SpiderMonkey initialises once, and winit,
//! whose hidden window gives Servo its GL context, allows one event loop):
//! the engine lives from the first page to the app's exit, and a page that
//! brings it down leaves the browser stopped until the app restarts.
//!
//! What the two say to each other, [`Command`], [`Event`] and [`Frame`], is
//! the crate `varco-api`, which this one gives out whole.

#[cfg(target_os = "linux")]
mod card;
pub mod decode;
#[cfg(not(target_os = "macos"))]
mod engine;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(not(target_os = "macos"))]
mod media;
#[cfg(target_os = "linux")]
mod moving;
#[cfg(not(target_os = "macos"))]
mod mse;
#[cfg(not(target_os = "macos"))]
mod sound;
pub mod steps;

use std::collections::HashMap;
use std::path::PathBuf;

pub use varco_api::*;

/// The running engine. Commands are cheap to send; dropping it shuts Servo
/// down (cookies and site storage flushed), waiting a moment for that.
pub struct Browser {
    #[cfg(not(target_os = "macos"))]
    inner: engine::Handle,
    #[cfg(target_os = "macos")]
    inner: mac::Handle,
}

impl Browser {
    /// Start Servo, keeping cookies and site storage in `profile` when
    /// given, and playing the pages' videos and sounds with the `ffmpeg`
    /// program when given ([`Event::NoPlayer`] tells of a page that wants it).
    /// On Linux `varco-video` in the same folder, when `ffmpeg` is a full path,
    /// decodes videos on the graphics card.
    /// `on_incoming` runs on the engine's thread for every event and
    /// frame, and once with [`Incoming::Exited`] if the engine stops on its
    /// own. Once per process: a second start is an error. On macOS call it,
    /// and everything else here, on the main thread: events come on it.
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
        #[cfg(not(target_os = "macos"))]
        {
            Ok(Browser {
                inner: engine::Handle::start(user_agent, profile, ffmpeg, on_incoming)?,
            })
        }
        #[cfg(target_os = "macos")]
        {
            // WebKit keeps cookies and site storage in the app's own store.
            let _ = (profile, ffmpeg);
            Ok(Browser {
                inner: mac::Handle::start(user_agent, on_incoming),
            })
        }
    }

    /// Queue a command (dropped silently once the engine has stopped: the
    /// app hears [`Incoming::Exited`] for that).
    pub fn send(&self, command: Command) {
        self.inner.send(command);
    }

    /// The person's answers to the sites that asked to show notifications, by origin
    /// (`https://site.example`): what the pages read as `Notification.permission`. In private
    /// tabs it is always denied.
    pub fn set_notify_choices(&self, choices: HashMap<String, bool>) {
        #[cfg(not(target_os = "macos"))]
        script::set_notification_choices(choices);
        #[cfg(target_os = "macos")]
        self.inner.set_notify_choices(choices);
    }

    /// Lay the tab's page over `place` in `window` (macOS: the page is a
    /// native view there, not a [`Frame`]).
    #[cfg(target_os = "macos")]
    pub fn place(
        &self,
        tab: TabId,
        window: &impl raw_window_handle::HasWindowHandle,
        place: mac::Place,
    ) -> std::io::Result<()> {
        self.inner.place(tab, window, place)
    }

    /// Hide every page but those of `keep` (macOS).
    #[cfg(target_os = "macos")]
    pub fn hide(&self, keep: &[TabId]) {
        self.inner.hide(keep);
    }
}

/// Pick mode's probe (inspect.js) for the point `x`, `y` (CSS pixels).
fn inspect_script(x: f32, y: f32, pick: bool) -> String {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    include_str!("inspect.js")
        .replace("__X__", &format!("{:.2}", finite(x)))
        .replace("__Y__", &format!("{:.2}", finite(y)))
        .replace("__PICK__", if pick { "true" } else { "false" })
}

/// Find in the page (find.js), which answers what [`found`] reads.
fn find_script(text: &str, forward: bool, again: bool, match_case: bool) -> String {
    let asked = serde_json::json!({ "text": text, "forward": forward, "again": again, "matchCase": match_case });
    include_str!("find.js").trim_end().replace("__ASKED__", &asked.to_string())
}

/// "3/12": the one shown, and how many there are.
fn found(answer: &str) -> (usize, usize) {
    let number = |text: &str| text.parse().unwrap_or(0);
    answer.split_once('/').map_or((0, 0), |(which, all)| (number(which), number(all)))
}

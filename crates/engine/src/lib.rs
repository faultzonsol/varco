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

pub mod decode;
#[cfg(not(target_os = "macos"))]
mod engine;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(not(target_os = "macos"))]
mod media;
#[cfg(not(target_os = "macos"))]
mod mse;
#[cfg(not(target_os = "macos"))]
mod sound;
pub mod steps;

use std::path::PathBuf;

pub use varco_api::*;

/// The mark servoparser puts before the title of what it can't show.
const FILE_MARK: &str = "\u{2063}engine-file ";

/// The type and the address of a file the engine can't show, from the
/// title servoparser gave its stand-in page.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn unshown_file(title: &str) -> Option<(String, String)> {
    let rest = title.strip_prefix(FILE_MARK)?;
    let (mime, url) = rest.trim().rsplit_once(' ')?;
    Some((mime.trim().to_owned(), url.to_owned()))
}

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
    /// program when given. `on_incoming` runs on the engine's thread for every event and
    /// frame, and once with [`Incoming::Exited`] if the engine stops on its
    /// own. Once per process: a second start is an error. On macOS call it,
    /// and everything else here, on the main thread: events come on it.
    pub fn start(
        profile: Option<PathBuf>,
        ffmpeg: Option<PathBuf>,
        on_incoming: impl Fn(Incoming) + Send + 'static,
    ) -> std::io::Result<Browser> {
        #[cfg(not(target_os = "macos"))]
        {
            Ok(Browser {
                inner: engine::Handle::start(profile, ffmpeg, on_incoming)?,
            })
        }
        #[cfg(target_os = "macos")]
        {
            // WebKit keeps cookies and site storage in the app's own store.
            let _ = (profile, ffmpeg);
            Ok(Browser {
                inner: mac::Handle::start(on_incoming),
            })
        }
    }

    /// Queue a command (dropped silently once the engine has stopped: the
    /// app hears [`Incoming::Exited`] for that).
    pub fn send(&self, command: Command) {
        self.inner.send(command);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_in_title_names_the_file() {
        assert_eq!(
            unshown_file("\u{2063}engine-file application/pdf https://x.example/dl/a.pdf?b=1&c=2"),
            Some(("application/pdf".into(), "https://x.example/dl/a.pdf?b=1&c=2".into()))
        );
        assert_eq!(
            unshown_file("\u{2063}engine-file text/x; charset=utf-8 file:///tmp/a.x"),
            Some(("text/x; charset=utf-8".into(), "file:///tmp/a.x".into()))
        );
        assert_eq!(unshown_file("A page about engine-file"), None);
    }
}

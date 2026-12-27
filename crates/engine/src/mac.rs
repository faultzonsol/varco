//! macOS: windows, and winit's event loop, are the main thread's, which is the app's. The engine needs
//! neither: Servo's GL has a surface of its own, and what wakes the thread comes through a channel.

use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SendError, Sender, channel};
use std::time::Instant;

use objc2_core_graphics::{CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
use servo::WindowRenderingContext;

use crate::engine::{App, Wake};

/// What the app and Servo's threads wake the engine's thread with.
#[derive(Clone)]
pub(crate) struct Proxy(Sender<Wake>);

impl Proxy {
    pub(crate) fn send_event(&self, wake: Wake) -> Result<(), SendError<Wake>> {
        self.0.send(wake)
    }
}

pub(crate) fn event_loop() -> io::Result<(Receiver<Wake>, Proxy)> {
    let (sender, wakes) = channel();
    Ok((wakes, Proxy(sender)))
}

pub(crate) fn run(wakes: Receiver<Wake>, app: &mut App) -> io::Result<()> {
    // What the system's libraries leave to be freed goes at the end of each turn: nobody else does it on
    // a thread that is not the main one.
    if !objc2::rc::autoreleasepool(|_| app.start(gl)) {
        return Ok(());
    }
    while objc2::rc::autoreleasepool(|_| turn(&wakes, app)) {}
    Ok(())
}

/// Wait for something and do all there is to do; false once the app is done with the engine.
fn turn(wakes: &Receiver<Wake>, app: &mut App) -> bool {
    let first = match app.rest() {
        Some(next) => match wakes.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(RecvTimeoutError::Timeout) => return true,
            Ok(wake) => Some(wake),
            Err(RecvTimeoutError::Disconnected) => None,
        },
        None => wakes.recv().ok(),
    };
    app.wake(first.unwrap_or(Wake::Gone)) && wakes.try_iter().all(|wake| app.wake(wake))
}

fn gl() -> Result<(WindowRenderingContext, Screen), String> {
    let gl = WindowRenderingContext::windowless(dpi::PhysicalSize::new(64, 64))
        .map_err(|e| format!("The browser has no GL: {e:?}"))?;
    Ok((gl, Screen))
}

/// The main monitor.
pub(crate) struct Screen;

impl Screen {
    /// Its size in device pixels, for the pages' `screen`.
    pub(crate) fn size(&self) -> Option<(i32, i32)> {
        let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
        let mode = mode.as_deref()?;
        let size = (CGDisplayMode::pixel_width(Some(mode)) as i32, CGDisplayMode::pixel_height(Some(mode)) as i32);
        (size.0 > 0 && size.1 > 0).then_some(size)
    }
}

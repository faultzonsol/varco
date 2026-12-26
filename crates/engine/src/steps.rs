//! The engine's steps by name, for an app that keeps a log of its own: where it was when
//! something went wrong. Never what a page holds, nor its address.

use std::sync::OnceLock;

use varco_api::TabId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    EngineStarting,
    EventLoopFailed,
    GlStarting,
    ServoStarting,
    EngineReady,
    EngineFailed,
    EngineStopping,
    EngineStopped,
    EnginePanicked,
    TabOpening,
    TabOpened,
    TabClosing,
    Navigate,
    Back,
    Forward,
    Reload,
    Click,
    Evaluation,
    EvaluationReturned,
    EvaluationFailed,
    UrlChanged,
    LoadStarted,
    HeadParsed,
    LoadComplete,
    LoadStopped,
    FirstPaint,
    FirstFrameReadback,
    PopupRequested,
    PopupNavigated,
    PageCrashed,
}

type Listener = fn(Step, Option<TabId>);

static LISTENER: OnceLock<Listener> = OnceLock::new();

/// `listener` hears each step from now on, on the engine's thread. The first one stays.
pub fn listen(listener: Listener) {
    let _ = LISTENER.set(listener);
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn tell(step: Step, tab: impl Into<Option<TabId>>) {
    if let Some(listener) = LISTENER.get() {
        listener(step, tab.into());
    }
}

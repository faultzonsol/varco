//! What the window asks of the compositor in the Varco session. Outside it, fall back to the platform's own.

#[cfg(target_os = "linux")]
use varco_windows::Session;

/// Whether the compositor puts windows side by side for us.
pub fn places() -> bool {
    #[cfg(target_os = "linux")]
    return Session::current().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

/// How round the compositor makes the corners of a window.
pub(crate) fn corner() -> f32 {
    #[cfg(target_os = "linux")]
    if matches!(Session::current(), Some(Session::Niri)) {
        return crate::theme::size::FLOAT;
    }
    0.0
}

/// This window, which has the focus, over half of the screen.
pub fn half(right: bool) {
    #[cfg(target_os = "linux")]
    if let Some(session) = Session::current() {
        let _ = session.snap(right);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = right;
}

/// Closes this window as the panel does: the application may still ask.
pub fn close() {
    #[cfg(target_os = "linux")]
    if let Some(session) = Session::current()
        && let Ok(tasks) = session.tasks()
        && let Some(task) = tasks.iter().find(|task| task.focused)
    {
        let _ = session.close(task.id);
    }
}

pub fn minimize() -> bool {
    #[cfg(target_os = "linux")]
    if let Some(session) = Session::current() {
        return session.minimize_own().is_ok();
    }
    false
}

pub fn maximize() -> bool {
    // niri handles the standard xdg_toplevel maximize and restore requests.
    #[cfg(target_os = "linux")]
    if let Some(session @ Session::Sway) = Session::current() {
        return session.fullscreen_own().is_ok();
    }
    false
}

//! Fall back to the platform's window controls outside the Varco session.
pub fn minimize() -> bool {
    #[cfg(target_os = "linux")]
    if let Some(session) = varco_windows::Session::current() {
        return session.minimize_own().is_ok();
    }
    false
}

pub fn maximize() -> bool {
    // niri handles the standard xdg_toplevel maximize and restore requests.
    #[cfg(target_os = "linux")]
    if let Some(session @ varco_windows::Session::Sway) = varco_windows::Session::current() {
        return session.fullscreen_own().is_ok();
    }
    false
}

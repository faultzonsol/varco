//! Covers every display until the password of the lock screen is typed. The compositor keeps the
//! session locked even if this program ends. `--watch` waits, and locks after the minutes without a
//! key or the mouse that are chosen in Settings, and before the computer sleeps.
#[cfg(target_os = "linux")]
mod canvas;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod watch;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        None => screen::lock(),
        Some("--watch") => watch::run(),
        Some(other) => Err(format!("Unknown option: {other}. Known: --watch").into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Lock needs a Linux Wayland session.");
}

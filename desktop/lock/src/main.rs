//! Covers every display until the password of the lock screen is typed. The compositor keeps the
//! session locked even if this program ends. `--watch` waits, and locks after the minutes without a
//! key or the mouse that are chosen in Settings, and before the computer sleeps. `--login` is the same screen
//! before there is a session: it asks for the password of the account and has greetd open it.
#[cfg(target_os = "linux")]
mod canvas;
#[cfg(target_os = "linux")]
mod login;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod watch;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        None => screen::lock(None),
        Some("--login") => screen::lock(Some(login::person().ok_or("There is no account to open")?)),
        Some("--watch") => watch::run(),
        Some(other) => Err(format!("Unknown option: {other}. Known: --watch, --login").into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Lock needs a Linux Wayland session.");
}

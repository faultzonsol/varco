//! Varco's panel and wallpaper are separate Wayland layer surfaces on the VM display.
#[cfg(target_os = "linux")]
mod notice;
#[cfg(target_os = "linux")]
mod paint;
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(action) = std::env::args().nth(1) {
        let session = varco_windows::Session::current().ok_or("Missing Varco session")?;
        match action.as_str() {
            "--minimize" => session.minimize_focused()?,
            "--show-desktop" => session.show_desktop()?,
            "--snap-left" | "--snap-right" => session.snap(action == "--snap-right")?,
            _ => return Err(format!("Unknown panel operation: {action}").into()),
        }
        return Ok(());
    }
    wayland::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Panel needs a Linux Wayland session.");
}

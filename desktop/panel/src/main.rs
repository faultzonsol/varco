//! Varco's panel and wallpaper are separate Wayland layer surfaces on the VM display.
#[cfg(target_os = "linux")]
mod notice;
#[cfg(target_os = "linux")]
mod paint;
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    wayland::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Panel needs a Linux Wayland session.");
}

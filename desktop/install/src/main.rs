//! Puts Varco OS on a disk of the computer. This window asks; `varco-setup` writes, as root, only once all was said.
#[cfg(target_os = "linux")]
mod window;
#[cfg(target_os = "linux")]
mod zones;

#[cfg(target_os = "linux")]
fn main() { window::run() }

#[cfg(not(target_os = "linux"))]
fn main() { eprintln!("The installer is a part of Varco OS."); }

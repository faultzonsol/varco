//! Settings of the desktop and of the computer. Each change holds at once: the panel follows the
//! file, the services answer for the rest.

#[cfg(target_os = "linux")]
mod about;
#[cfg(target_os = "linux")]
mod defaults;
#[cfg(target_os = "linux")]
mod devices;
#[cfg(target_os = "linux")]
mod displays;
#[cfg(target_os = "linux")]
mod notes;
#[cfg(target_os = "linux")]
mod pages;
#[cfg(target_os = "linux")]
mod time;
#[cfg(target_os = "linux")]
mod window;

#[cfg(target_os = "linux")]
fn main() { window::run(std::env::args().nth(1).unwrap_or_default()) }

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Settings needs a Linux desktop.");
}

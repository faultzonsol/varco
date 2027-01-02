//! The Varco desktop in one process: the panel and the background of every display, Start, quick
//! settings, notifications and what floats for a moment. Applications are processes of their own.
#[cfg(target_os = "linux")]
mod agent;
#[cfg(target_os = "linux")]
mod ask;
#[cfg(target_os = "linux")]
mod bar;
#[cfg(target_os = "linux")]
mod bus;
#[cfg(target_os = "linux")]
mod center;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod float;
#[cfg(target_os = "linux")]
mod popup;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod quick;
#[cfg(target_os = "linux")]
mod wall;

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(action) = std::env::args().nth(1) else {
        if varco_windows::talk::ask("panel", "shown").is_ok() { return Err("The panel is already running".into()) }
        desk::run();
        return Ok(());
    };
    // Windows first: they answer even without a panel.
    let session = || varco_windows::Session::current().ok_or("Missing Varco session");
    match action.as_str() {
        "--shown" => println!("{}", varco_windows::talk::ask("panel", "shown")?),
        "--minimize" => session()?.minimize_focused()?,
        "--show-desktop" => session()?.show_desktop()?,
        "--snap-left" | "--snap-right" => session()?.snap(action == "--snap-right")?,
        _ => match action.strip_prefix("--").filter(|name| desk::COMMANDS.contains(name)) {
            // Ends when what it opens has the keyboard: until then the compositor keeps what is typed.
            Some(command) if std::env::args().nth(2).as_deref() == Some("--wait") => { varco_windows::talk::ask("panel", command)?; }
            Some(command) => varco_windows::talk::tell("panel", command)?,
            None => return Err(format!("Unknown panel operation: {action}. Known: {}", desk::COMMANDS.join(", ")).into()),
        },
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Panel needs a Linux Wayland session.");
}

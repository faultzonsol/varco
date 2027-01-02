//! What a window asks, done as root. It reads one question, and leaves its answer beside it. On an installed system that
//! had another before, it also looks after the start of the computer: `varco-setup start`.
#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use varco_setup::{Ask, State, before::Before, disks, leave, old, talk, write};
    if std::env::args().nth(1).as_deref() == Some("start") {
        let before = Before::default();
        return match before.go_on().and_then(|()| before.watch()) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => { eprintln!("varco-setup: {error}"); std::process::ExitCode::FAILURE }
        };
    }
    let asked = varco_setup::read::<Ask>("ask");
    // It may have a password in it.
    let _ = std::fs::remove_file(talk("ask"));
    // The disks are written from a stick, and the system before is removed from the one that took its place.
    let stick = std::fs::read_to_string("/proc/cmdline").unwrap_or_default().split_whitespace().any(|word| word == "varco.live");
    let _ = std::fs::remove_file(talk("stop"));
    let over = |words: &str, result: Result<State, Box<dyn std::error::Error>>| {
        let state = result.unwrap_or_else(|error| {
            eprintln!("{error}");
            State { error: Some(error.to_string()), ..Default::default() }
        });
        if state.done { eprintln!("Varco OS: {words}"); }
        leave("state", &state)
    };
    let done = || State { done: true, part: 1., ..Default::default() };
    let result = match asked {
        Ok(Ask::Look) if stick => write::Medium::open().and_then(|medium| medium.sizes()).and_then(|(system, start)| {
            let mut all = disks::all()?;
            for disk in &mut all { disk.linux = old::on(disk, system, start); }
            Ok(leave("disks", &all)?)
        }).map_err(|error| std::io::Error::other(error.to_string())),
        Ok(Ask::Check { part }) if stick => over("checked", write::check(&part).map(|()| done())),
        Ok(Ask::Install(choice)) if stick => over("installed", write::install(&choice)),
        Ok(Ask::Replace(choice)) if stick => over("installed", write::replace(&choice)),
        Ok(Ask::Before) if !stick => Before::default().look().and_then(|left| Ok(leave("before", &left)?)).map_err(|error| std::io::Error::other(error.to_string())),
        Ok(Ask::Start) if !stick => disks::said("bootctl", &["--no-pager", "set-oneshot", "varco-before.conf"]).and_then(|_| disks::said("systemctl", &["reboot"])).map(|_| ()),
        Ok(Ask::Remove { keep }) if !stick => over("the system before is gone", Before::default().leave(&keep).map(|()| done())),
        Ok(_) => Err(std::io::Error::other("That is not done here.")),
        Err(error) => Err(error),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("varco-setup: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() { eprintln!("varco-setup is a part of Varco OS."); }

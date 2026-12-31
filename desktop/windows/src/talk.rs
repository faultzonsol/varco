//! One line from a program to another that is running in the same session: a key for the panel, a
//! page for the window of Settings that is already open.
use std::{env, fs, io::{self, BufRead, BufReader, Read, Write}, os::unix::net::{UnixListener, UnixStream}, path::PathBuf};

fn path(who: &str) -> io::Result<PathBuf> {
    let missing = || io::Error::other("This is not a Wayland session");
    // Beside the display's own socket: two sessions of one person have two panels.
    let display = PathBuf::from(env::var_os("WAYLAND_DISPLAY").ok_or_else(missing)?);
    let name = display.file_name().ok_or_else(missing)?.to_string_lossy().into_owned();
    Ok(PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or_else(missing)?).join(format!("varco-{who}.{name}")))
}

/// Fails when `who` is not running.
pub fn tell(who: &str, line: &str) -> io::Result<()> {
    UnixStream::connect(path(who)?)?.write_all(format!("{line}\n").as_bytes())
}

/// The answer to a question, one line.
pub fn ask(who: &str, line: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(path(who)?)?;
    stream.write_all(format!("{line}\n").as_bytes())?;
    let mut answer = String::new();
    BufReader::new(stream.take(4096)).read_line(&mut answer)?;
    Ok(answer.trim().to_owned())
}

/// Waits for lines on this thread and sends back what `heard` answers, which may take its time: the
/// next line does not wait for it. The folder of the socket is this person's alone.
pub fn listen<A: FnOnce() -> String + Send + 'static>(who: &str, mut heard: impl FnMut(String) -> A) -> io::Result<()> {
    let path = path(who)?;
    if UnixStream::connect(&path).is_ok() { return Err(io::Error::other(format!("{who} is already running"))) }
    let _ = fs::remove_file(&path);
    for stream in UnixListener::bind(path)?.incoming() {
        let mut line = String::new();
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
        if BufReader::new((&stream).take(4096)).read_line(&mut line).is_ok() {
            let answer = heard(line.trim().to_owned());
            // Who told and left does not wait for this.
            std::thread::spawn(move || writeln!(stream, "{}", answer()));
        }
    }
    Ok(())
}

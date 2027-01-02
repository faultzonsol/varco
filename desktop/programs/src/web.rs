//! The network through curl, which the system keeps up to date: only over HTTPS, redirects included.
use std::{io, path::Path, process::{Command, Stdio}, time::Duration};

fn curl() -> Command {
    let mut command = Command::new("curl");
    command.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "15", "--retry", "2", "-A", "Varco OS"]).stdin(Stdio::null());
    command
}

fn failed(words: &[u8]) -> io::Error {
    let words = String::from_utf8_lossy(words);
    // curl: (6) Could not resolve host: example.org
    let said = words.lines().last().and_then(|line| line.split_once(") ")).map_or("", |(_, said)| said);
    io::Error::other(if said.is_empty() || said.starts_with("Could not resolve") || said.starts_with("Failed to connect") { "The network does not answer.".to_owned() } else { format!("{said}.") })
}

pub fn get(url: &str) -> io::Result<Vec<u8>> {
    let done = curl().args(["--max-time", "60", "--max-filesize", "67108864", "--", url]).output()?;
    if done.status.success() { Ok(done.stdout) } else { Err(failed(&done.stderr)) }
}

pub fn post(url: &str, json: &str) -> io::Result<Vec<u8>> {
    let done = curl().args(["--max-time", "60", "--max-filesize", "67108864", "-H", "content-type: application/json", "--data-binary", json, "--", url]).output()?;
    if done.status.success() { Ok(done.stdout) } else { Err(failed(&done.stderr)) }
}

/// Writes what is at `url` to `file`, which is as long as `whole` at the end.
pub fn download(url: &str, file: &Path, whole: u64, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    let mut child = curl().args(["--speed-limit", "1", "--speed-time", "60", "--max-filesize", &whole.to_string(), "-o"]).arg(file).args(["--", url]).stderr(Stdio::piped()).spawn()?;
    while child.try_wait()?.is_none() {
        std::thread::sleep(Duration::from_millis(200));
        let now = file.metadata().map_or(0, |about| about.len());
        progress((now as f32 / whole.max(1) as f32).min(1.));
    }
    let done = child.wait_with_output()?;
    if done.status.success() { Ok(()) } else { Err(failed(&done.stderr)) }
}

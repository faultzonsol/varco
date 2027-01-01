//! Window management for the single-output Varco session.
//! Keep compositor identifiers separate from the (untrusted) window captions.
#![cfg(target_os = "linux")]

pub mod talk;

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub focused: bool,
    pub minimized: bool,
}

/// The session of Varco, on niri with our patch.
#[derive(Clone, Copy, Debug)]
pub struct Session(());

const LIMIT: u64 = 4 * 1024 * 1024;

fn socket(name: &str) -> io::Result<UnixStream> {
    let path = std::env::var_os(name).ok_or_else(|| io::Error::other(name.to_owned()))?;
    let stream = UnixStream::connect(path)?;
    let timeout = Some(Duration::from_millis(250));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    Ok(stream)
}

fn niri(request: Value) -> io::Result<Value> {
    let mut stream = socket("NIRI_SOCKET")?;
    let mut buf = serde_json::to_vec(&request)?;
    buf.push(b'\n');
    stream.write_all(&buf)?;
    buf.clear();
    BufReader::new(stream).take(LIMIT).read_until(b'\n', &mut buf)?;
    let mut reply: Value = serde_json::from_slice(&buf)?;
    reply.get_mut("Ok").map(Value::take).ok_or_else(|| io::Error::other(reply.to_string()))
}

fn task(window: &Value, minimized: bool) -> Option<Task> {
    let app = window["app_id"].as_str()?;
    let title = window["title"].as_str().unwrap_or(app);
    Some(Task {
        id: window["id"].as_u64()?,
        app: app.to_owned(),
        title: title.chars().filter(|c| !c.is_control()).take(128).collect(),
        focused: window["is_focused"] == true,
        minimized,
    })
}

fn niri_tasks(workspaces: &Value, windows: &Value, own: bool) -> io::Result<Vec<Task>> {
    let hidden = workspaces["Workspaces"].as_array()
        .and_then(|list| list.iter().find(|ws| ws["name"] == "Minimized"))
        .and_then(|ws| ws["id"].as_u64());
    let windows = windows["Windows"].as_array().ok_or_else(|| io::Error::other("Missing niri windows"))?;
    Ok(windows.iter().filter(|w| !own || w["pid"] == std::process::id()).filter_map(|w| {
        let minimized = hidden.is_some() && w["workspace_id"].as_u64() == hidden;
        task(w, minimized)
    }).collect())
}

/// The name of every display that is on, and its size as windows see it.
fn niri_displays(outputs: &Value) -> io::Result<Vec<(String, (u32, u32))>> {
    let outputs = outputs["Outputs"].as_object().ok_or_else(|| io::Error::other("Missing niri outputs"))?;
    let side = |place: &Value, name: &str| place[name].as_u64().and_then(|side| u32::try_from(side).ok()).filter(|side| *side > 0);
    let mut all: Vec<_> = outputs.iter().filter_map(|(name, output)| {
        let place = &output["logical"];
        Some((name.clone(), (side(place, "width")?, side(place, "height")?)))
    }).collect();
    all.sort();
    Ok(all)
}

/// Waits on the compositor's own event stream and calls `changed` for every message about windows,
/// until it says to stop or the connection ends.
fn niri_events(changed: &mut dyn FnMut() -> bool) -> io::Result<()> {
    let mut stream = socket("NIRI_SOCKET")?;
    stream.write_all(b"\"EventStream\"\n")?;
    stream.set_read_timeout(None)?;
    let mut lines = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        if lines.by_ref().take(LIMIT).read_until(b'\n', &mut line)? == 0 { return Err(io::ErrorKind::UnexpectedEof.into()) }
        if line.starts_with(b"{\"W") && !changed() { return Ok(()) }
    }
}

impl Session {
    pub fn current() -> Option<Self> {
        std::env::var_os("VARCO_SESSION")?;
        std::env::var_os("NIRI_SOCKET").map(|_| Self(()))
    }

    fn list(self, own: bool) -> io::Result<Vec<Task>> {
        let mut tasks = niri_tasks(&niri(json!("Workspaces"))?, &niri(json!("Windows"))?, own)?;
        tasks.sort_by_key(|task| task.id);
        Ok(tasks)
    }

    /// Every window that is open, oldest first.
    pub fn tasks(self) -> io::Result<Vec<Task>> { self.list(false) }

    /// Every display that is on, by name, with its size as windows see it.
    pub fn displays(self) -> io::Result<Vec<(String, (u32, u32))>> {
        niri_displays(&niri(json!("Outputs"))?)
    }

    /// Calls `changed` on this thread whenever windows open, close, move or take the focus, and
    /// again after a lost connection. Ends when it returns false.
    pub fn watch(self, mut changed: impl FnMut() -> bool) {
        let mut going = true;
        while going {
            let mut tell = || { going = changed(); going };
            if niri_events(&mut tell).is_ok() { return }
            going = changed();
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Brings the last window of an application forward.
    pub fn show(self, app: &str) -> io::Result<()> {
        match self.tasks()?.iter().rfind(|task| task.app == app) {
            Some(task) => self.raise(task),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Changes the keyboard layout, one of xkeyboard-config's names. niri reads it from `file`,
    /// which its configuration includes.
    pub fn keyboard(self, layout: &str, file: &std::path::Path) -> io::Result<()> {
        if layout.is_empty() || !layout.bytes().all(|c| c.is_ascii_lowercase()) { return Err(io::Error::other("Unknown keyboard layout")) }
        let text = format!("// Written by Varco Settings.\ninput {{ keyboard {{ xkb {{ layout \"{layout}\"; }}; }}; }}\n");
        if std::fs::read_to_string(file).is_ok_and(|now| now == text) { return Ok(()) }
        if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
        std::fs::write(file, text)
    }

    pub fn close(self, id: u64) -> io::Result<()> {
        niri(json!({"Action":{"CloseWindow":{"id":id}}})).map(drop)
    }

    /// Ends the session. The compositor may leave before it answers.
    pub fn quit(self) {
        let _ = niri(json!({"Action":{"Quit":{"skip_confirmation":true}}}));
    }

    /// Lets the person choose a part of the screen. The picture goes to the clipboard and to the
    /// folder in the compositor's configuration.
    pub fn screenshot(self) -> io::Result<()> {
        niri(json!({"Action":{"Screenshot":{"show_pointer":false,"path":null}}})).map(drop)
    }

    pub fn minimize_focused(self) -> io::Result<()> {
        if let Some(task) = self.tasks()?.iter().find(|t| t.focused) { self.hide(task.id)?; }
        Ok(())
    }

    fn own_id(self) -> io::Result<u64> {
        self.list(true)?.iter().find(|t| t.focused).map(|t| t.id)
            .ok_or_else(|| io::Error::other("Window lost focus"))
    }

    pub fn minimize_own(self) -> io::Result<()> { self.hide(self.own_id()?) }

    pub fn hide(self, id: u64) -> io::Result<()> { move_window(id, "Minimized") }

    fn raise(self, task: &Task) -> io::Result<()> {
        if task.minimized { move_window(task.id, "Desktop")?; }
        niri(json!({"Action":{"FocusWindow":{"id":task.id}}})).map(drop)
    }

    pub fn activate(self, id: u64) -> io::Result<()> {
        if let Some(task) = self.tasks()?.iter().find(|task| task.id == id) {
            if task.focused && !task.minimized { self.hide(id)?; }
            else { self.raise(task)?; }
        }
        Ok(())
    }

    /// Puts the window in use on the left or the right half of the screen.
    pub fn snap(self, right: bool) -> io::Result<()> {
        let Some(id) = self.tasks()?.iter().find(|t| t.focused).map(|t| t.id) else { return Ok(()) };
        // Our patch to niri knows the halves: it puts there what is dragged to an edge too. In two steps,
        // as an application that is no longer maximized first takes the size it had.
        for action in [json!({"MoveWindowToFloating":{"id":id}}), if right { json!({"SwapWindowRight":{}}) } else { json!({"SwapWindowLeft":{}}) }] {
            niri(json!({"Action":action}))?;
        }
        Ok(())
    }

    /// From now no key and no click reaches a window, until the lock screen that is about to start is
    /// there: it gets the keys. `false` when it could not start: the compositor has the panel say so.
    /// It does both by itself after ten seconds.
    pub fn hold_for_lock(self, hold: bool) -> io::Result<()> {
        niri(json!({"Action": {"HoldForLock": {"hold": hold}}})).map(drop)
    }

    pub fn show_desktop(self) -> io::Result<()> {
        let tasks = self.tasks()?;
        if tasks.iter().any(|task| !task.minimized) {
            for task in tasks.iter().filter(|task| !task.minimized) { self.hide(task.id)?; }
        } else {
            for task in &tasks { self.raise(task)?; }
        }
        Ok(())
    }
}

// niri has no minimize action. Park live windows on a named workspace without
// moving keyboard focus there. The taskbar can reconstruct this state on restart.
fn move_window(id: u64, name: &str) -> io::Result<()> {
    niri(json!({"Action":{"MoveWindowToWorkspace":{
        "window_id": id, "reference":{"Name":name}, "focus":false
    }}}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niri_tracks_distinct_windows() {
        let spaces = json!({"Workspaces":[{"id":91,"name":"Minimized"}]});
        let windows = json!({"Windows":[
            {"id":7,"workspace_id":1,"app_id":"varco","title":"A\nB","is_focused":true,"pid":std::process::id()},
            {"id":8,"workspace_id":91,"app_id":"varco","title":"Second"}
        ]});
        let tasks = niri_tasks(&spaces, &windows, false).unwrap();
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].focused && !tasks[0].minimized);
        assert_eq!(tasks[0].title, "AB");
        assert!(tasks[1].minimized);
        assert_eq!(niri_tasks(&spaces, &windows, true).unwrap(), tasks[..1]);
    }

    #[test]
    fn displays_have_the_size_that_windows_see() {
        let niri = json!({"Outputs":{
            "eDP-1":{"modes":[{"width":2880,"height":1800}],"current_mode":0,"logical":{"x":0,"y":0,"width":1440,"height":900,"scale":2.0}},
            "DP-1":{"modes":[],"current_mode":null,"logical":null}
        }});
        assert_eq!(niri_displays(&niri).unwrap(), [("eDP-1".to_owned(), (1440, 900))]);
        assert!(niri_displays(&json!([])).is_err());
    }
}

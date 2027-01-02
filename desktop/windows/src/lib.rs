//! Window management for the Varco session.
//! Keep compositor identifiers separate from the (untrusted) window captions.
#![cfg(target_os = "linux")]

pub mod displays;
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
    let parked: Vec<_> = workspaces["Workspaces"].as_array().into_iter().flatten().filter(|ws| parking(ws)).filter_map(|ws| ws["id"].as_u64()).collect();
    let windows = windows["Windows"].as_array().ok_or_else(|| io::Error::other("Missing niri windows"))?;
    Ok(windows.iter().filter(|w| !own || w["pid"] == std::process::id()).filter_map(|w| {
        let minimized = w["workspace_id"].as_u64().is_some_and(|id| parked.contains(&id));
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

    /// niri has no such action. Live windows wait on a workspace of their own display that is never
    /// shown, without moving the keyboard there. The panel can tell them from it after a restart.
    pub fn hide(self, id: u64) -> io::Result<()> {
        let (spaces, output) = around(id)?;
        let here = |ws: &&Value| ws["output"] == output;
        if let Some(place) = spaces.iter().filter(here).find(|ws| parking(ws)) { return move_window(id, &place["id"]) }
        // The last workspace of a display is always an empty one.
        let last = spaces.iter().filter(here).max_by_key(|ws| ws["idx"].as_u64()).ok_or_else(|| io::Error::other("The window is on no display"))?;
        move_window(id, &last["id"])?;
        let name = format!("{PARKING} {}", output.as_str().unwrap_or_default());
        niri(json!({"Action":{"SetWorkspaceName":{"name": name, "workspace": {"Id": last["id"]}}}})).map(drop)
    }

    fn raise(self, task: &Task) -> io::Result<()> {
        if task.minimized {
            let (spaces, output) = around(task.id)?;
            // Back on the display where it was, or the one that took its place.
            let open = |ws: &&Value| ws["is_active"] == true && !parking(ws);
            let place = spaces.iter().filter(open).find(|ws| ws["output"] == output).or_else(|| spaces.iter().find(open));
            move_window(task.id, &place.ok_or_else(|| io::Error::other("No display for the window"))?["id"])?;
        }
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

/// The start of the name of the workspaces where minimized windows wait.
const PARKING: &str = "Minimized";

fn parking(workspace: &Value) -> bool { workspace["name"].as_str().is_some_and(|name| name.starts_with(PARKING)) }

/// Every workspace, and the display that the window is on.
fn around(id: u64) -> io::Result<(Vec<Value>, Value)> {
    let mut spaces = niri(json!("Workspaces"))?;
    let windows = niri(json!("Windows"))?;
    let window = windows["Windows"].as_array().and_then(|all| all.iter().find(|window| window["id"] == id)).ok_or(io::ErrorKind::NotFound)?;
    let Value::Array(spaces) = spaces["Workspaces"].take() else { return Err(io::Error::other("Missing niri workspaces")) };
    let output = spaces.iter().find(|ws| ws["id"] == window["workspace_id"]).map_or(Value::Null, |ws| ws["output"].clone());
    Ok((spaces, output))
}

fn move_window(id: u64, workspace: &Value) -> io::Result<()> {
    niri(json!({"Action":{"MoveWindowToWorkspace":{
        "window_id": id, "reference":{"Id":workspace}, "focus":false
    }}}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niri_tracks_distinct_windows() {
        let spaces = json!({"Workspaces":[{"id":90,"name":"Desktop"},{"id":1,"name":null},{"id":91,"name":"Minimized DP-2"}]});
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

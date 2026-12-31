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

#[derive(Clone, Copy, Debug)]
pub enum Session { Niri, Sway }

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

// Sway uses the i3 IPC header and native-endian u32 fields.
fn sway(kind: u32, payload: &str) -> io::Result<Value> {
    let mut stream = socket("SWAYSOCK")?;
    sway_send(&mut stream, kind, payload)?;
    let (answered, bytes) = sway_read(&mut stream)?;
    if answered != kind { return Err(io::Error::other("Invalid Sway reply")) }
    Ok(serde_json::from_slice(&bytes)?)
}

fn sway_send(stream: &mut UnixStream, kind: u32, payload: &str) -> io::Result<()> {
    let mut header = [0; 14];
    header[..6].copy_from_slice(b"i3-ipc");
    header[6..10].copy_from_slice(&(payload.len() as u32).to_ne_bytes());
    header[10..].copy_from_slice(&kind.to_ne_bytes());
    stream.write_all(&header)?;
    stream.write_all(payload.as_bytes())
}

fn sway_read(stream: &mut UnixStream) -> io::Result<(u32, Vec<u8>)> {
    let mut header = [0; 14];
    stream.read_exact(&mut header)?;
    let len = u32::from_ne_bytes(header[6..10].try_into().unwrap());
    if &header[..6] != b"i3-ipc" || u64::from(len) > LIMIT {
        return Err(io::Error::other("Invalid Sway reply"));
    }
    let mut bytes = vec![0; len as usize];
    stream.read_exact(&mut bytes)?;
    Ok((u32::from_ne_bytes(header[10..].try_into().unwrap()), bytes))
}

fn sway_action(id: u64, command: &str) -> io::Result<()> {
    let response = sway(0, &format!("[con_id={id}] {command}"))?;
    if response[0]["success"] != true {
        return Err(io::Error::other(response.to_string()));
    }
    Ok(())
}

fn task(window: &Value, minimized: bool, niri: bool) -> Option<Task> {
    let app = window["app_id"].as_str()?;
    let title = window[if niri { "title" } else { "name" }].as_str().unwrap_or(app);
    Some(Task {
        id: window["id"].as_u64()?,
        app: app.to_owned(),
        title: title.chars().filter(|c| !c.is_control()).take(128).collect(),
        focused: window[if niri { "is_focused" } else { "focused" }] == true,
        minimized,
    })
}

fn sway_tasks(node: &Value, hidden: bool, tasks: &mut Vec<Task>, own: bool) {
    let hidden = hidden || (node["type"] == "workspace" && node["name"] == "__i3_scratch");
    if (!own || node["pid"] == std::process::id()) && let Some(t) = task(node, hidden, false) {
        tasks.push(t);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node[key].as_array() {
            for child in children { sway_tasks(child, hidden, tasks, own); }
        }
    }
}

fn niri_tasks(workspaces: &Value, windows: &Value, own: bool) -> io::Result<Vec<Task>> {
    let hidden = workspaces["Workspaces"].as_array()
        .and_then(|list| list.iter().find(|ws| ws["name"] == "Minimized"))
        .and_then(|ws| ws["id"].as_u64());
    let windows = windows["Windows"].as_array().ok_or_else(|| io::Error::other("Missing niri windows"))?;
    Ok(windows.iter().filter(|w| !own || w["pid"] == std::process::id()).filter_map(|w| {
        let minimized = hidden.is_some() && w["workspace_id"].as_u64() == hidden;
        task(w, minimized, true)
    }).collect())
}

/// The name of every display that is on, and its size as windows see it.
fn sizes<'a>(outputs: impl Iterator<Item = (Option<&'a str>, &'a Value)>) -> Vec<(String, (u32, u32))> {
    let side = |place: &Value, name: &str| place[name].as_u64().and_then(|side| u32::try_from(side).ok()).filter(|side| *side > 0);
    let mut all: Vec<_> = outputs.filter_map(|(name, place)| Some((name?.to_owned(), (side(place, "width")?, side(place, "height")?)))).collect();
    all.sort();
    all
}

fn niri_displays(outputs: &Value) -> io::Result<Vec<(String, (u32, u32))>> {
    let outputs = outputs["Outputs"].as_object().ok_or_else(|| io::Error::other("Missing niri outputs"))?;
    Ok(sizes(outputs.iter().map(|(name, output)| (Some(name.as_str()), &output["logical"]))))
}

fn sway_displays(outputs: &Value) -> io::Result<Vec<(String, (u32, u32))>> {
    let outputs = outputs.as_array().ok_or_else(|| io::Error::other("Missing Sway outputs"))?;
    Ok(sizes(outputs.iter().filter(|output| output["active"] == true).map(|output| (output["name"].as_str(), &output["rect"]))))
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

fn sway_events(changed: &mut dyn FnMut() -> bool) -> io::Result<()> {
    let mut stream = socket("SWAYSOCK")?;
    sway_send(&mut stream, 2, r#"["window","workspace"]"#)?;
    stream.set_read_timeout(None)?;
    // The first message is the reply to the subscription.
    loop {
        sway_read(&mut stream)?;
        if !changed() { return Ok(()) }
    }
}

impl Session {
    pub fn current() -> Option<Self> {
        std::env::var_os("VARCO_SESSION")?;
        if std::env::var_os("NIRI_SOCKET").is_some() { Some(Self::Niri) }
        else { std::env::var_os("SWAYSOCK").map(|_| Self::Sway) }
    }

    fn list(self, own: bool) -> io::Result<Vec<Task>> {
        let mut tasks = match self {
            Self::Niri => niri_tasks(&niri(json!("Workspaces"))?, &niri(json!("Windows"))?, own)?,
            Self::Sway => {
                let mut tasks = Vec::new();
                sway_tasks(&sway(4, "")?, false, &mut tasks, own);
                tasks
            }
        };
        tasks.sort_by_key(|task| task.id);
        Ok(tasks)
    }

    /// Every window that is open, oldest first.
    pub fn tasks(self) -> io::Result<Vec<Task>> { self.list(false) }

    /// Every display that is on, by name, with its size as windows see it.
    pub fn displays(self) -> io::Result<Vec<(String, (u32, u32))>> {
        match self {
            Self::Niri => niri_displays(&niri(json!("Outputs"))?),
            Self::Sway => sway_displays(&sway(3, "")?),
        }
    }

    /// The same with the place where Start was when it was a window.
    pub fn desktop(self) -> io::Result<(Vec<Task>, Option<u64>)> { Ok((self.tasks()?, None)) }

    /// Calls `changed` on this thread whenever windows open, close, move or take the focus, and
    /// again after a lost connection. Ends when it returns false.
    pub fn watch(self, mut changed: impl FnMut() -> bool) {
        let mut going = true;
        while going {
            let mut tell = || { going = changed(); going };
            let ended = match self {
                Self::Niri => niri_events(&mut tell),
                Self::Sway => sway_events(&mut tell),
            };
            if ended.is_ok() { return }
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
        match self {
            Self::Niri => {
                let text = format!("// Written by Varco Settings.\ninput {{ keyboard {{ xkb {{ layout \"{layout}\"; }}; }}; }}\n");
                if std::fs::read_to_string(file).is_ok_and(|now| now == text) { return Ok(()) }
                if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
                std::fs::write(file, text)
            }
            Self::Sway => {
                let response = sway(0, &format!("input type:keyboard xkb_layout {layout}"))?;
                if response[0]["success"] == true { Ok(()) } else { Err(io::Error::other(response.to_string())) }
            }
        }
    }

    pub fn close(self, id: u64) -> io::Result<()> {
        match self {
            Self::Niri => { niri(json!({"Action":{"CloseWindow":{"id":id}}}))?; Ok(()) }
            Self::Sway => sway_action(id, "kill"),
        }
    }

    /// Ends the session. The compositor may leave before it answers.
    pub fn quit(self) {
        let _ = match self {
            Self::Niri => niri(json!({"Action":{"Quit":{"skip_confirmation":true}}})),
            Self::Sway => sway(0, "exit"),
        };
    }

    /// Lets the person choose a part of the screen, where the compositor can. The picture goes to
    /// the clipboard and to the folder in its configuration.
    pub fn screenshot(self) -> io::Result<()> {
        match self {
            Self::Niri => { niri(json!({"Action":{"Screenshot":{"show_pointer":false,"path":null}}}))?; Ok(()) }
            Self::Sway => Err(io::Error::other("This session has no screenshot tool")),
        }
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

    pub fn fullscreen_own(self) -> io::Result<()> {
        sway_action(self.own_id()?, "fullscreen toggle")
    }

    pub fn hide(self, id: u64) -> io::Result<()> {
        match self {
            Self::Niri => move_window(id, "Minimized")?,
            Self::Sway => sway_action(id, "move scratchpad")?,
        }
        Ok(())
    }

    fn raise(self, task: &Task) -> io::Result<()> {
        let id = task.id;
        match self {
            Self::Niri => {
                if task.minimized { move_window(id, "Desktop")?; }
                niri(json!({"Action":{"FocusWindow":{"id":id}}}))?;
            }
            Self::Sway => sway_action(id, if task.minimized { "scratchpad show" } else { "focus" })?,
        }
        Ok(())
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
        match self {
            Self::Sway => sway_action(id, &format!("resize set width 50 ppt height 100 ppt, move position {} ppt 0 ppt", if right { 50 } else { 0 })),
            Self::Niri => {
                // Our patch to niri knows the halves: it puts there what is dragged to an edge too. In two steps,
                // as an application that is no longer maximized first takes the size it had.
                for action in [json!({"MoveWindowToFloating":{"id":id}}), if right { json!({"SwapWindowRight":{}}) } else { json!({"SwapWindowLeft":{}}) }] {
                    niri(json!({"Action":action}))?;
                }
                Ok(())
            }
        }
    }

    /// From now no key and no click reaches a window, until the lock screen that is about to start is
    /// there: it gets the keys. `false` when it could not start: the compositor has the panel say so.
    /// It does both by itself after ten seconds. Sway has no such thing.
    pub fn hold_for_lock(self, hold: bool) -> io::Result<()> {
        match self {
            Self::Niri => niri(json!({"Action": {"HoldForLock": {"hold": hold}}})).map(drop),
            Self::Sway => Err(io::Error::other("Sway does not keep the keys for the lock screen")),
        }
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
        let sway = json!([
            {"name":"HEADLESS-1","active":true,"rect":{"x":0,"y":0,"width":720,"height":900}},
            {"name":"HEADLESS-2","active":false,"rect":{"x":0,"y":0,"width":0,"height":0}}
        ]);
        assert_eq!(sway_displays(&sway).unwrap(), [("HEADLESS-1".to_owned(), (720, 900))]);
        assert!(niri_displays(&sway).is_err() && sway_displays(&niri).is_err());
    }

    #[test]
    fn sway_tracks_hidden_and_floating_windows() {
        let tree = json!({"nodes":[
            {"type":"workspace","name":"__i3_scratch","floating_nodes":[{"id":8,"app_id":"varco-terminal"}]},
            {"type":"workspace","name":"1","floating_nodes":[{"id":10,"app_id":"varco-files","focused":true}]}
        ]});
        let mut tasks = Vec::new();
        sway_tasks(&tree, false, &mut tasks, false);
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].minimized && !tasks[1].minimized && tasks[1].focused);
    }
}

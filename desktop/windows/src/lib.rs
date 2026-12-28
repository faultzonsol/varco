//! Window management for the single-output Varco session.
//! Keep compositor identifiers separate from the (untrusted) window captions.
#![cfg(target_os = "linux")]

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
    let mut header = [0; 14];
    header[..6].copy_from_slice(b"i3-ipc");
    header[6..10].copy_from_slice(&(payload.len() as u32).to_ne_bytes());
    header[10..].copy_from_slice(&kind.to_ne_bytes());
    stream.write_all(&header)?;
    stream.write_all(payload.as_bytes())?;
    stream.read_exact(&mut header)?;
    let len = u32::from_ne_bytes(header[6..10].try_into().unwrap());
    if &header[..6] != b"i3-ipc" || header[10..] != kind.to_ne_bytes() || u64::from(len) > LIMIT {
        return Err(io::Error::other("Invalid Sway reply"));
    }
    let mut bytes = vec![0; len as usize];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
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

fn separate_start(tasks: &mut Vec<Task>) -> Option<u64> {
    let menu = tasks.iter().find(|t| t.app == "varco-shell").map(|t| t.id);
    tasks.retain(|t| t.app != "varco-shell");
    menu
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

    /// Start is a popup. It must never acquire a running-app button.
    pub fn desktop(self) -> io::Result<(Vec<Task>, Option<u64>)> {
        let mut tasks = self.list(false)?;
        let menu = separate_start(&mut tasks);
        Ok((tasks, menu))
    }

    fn tasks(self) -> io::Result<Vec<Task>> { self.desktop().map(|(tasks, _)| tasks) }

    pub fn dismiss_start(self) -> io::Result<()> {
        if let (_, Some(id)) = self.desktop()? {
            match self {
                Self::Niri => { niri(json!({"Action":{"CloseWindow":{"id":id}}}))?; }
                Self::Sway => sway_action(id, "kill")?,
            }
        }
        Ok(())
    }

    pub fn place_start(self, id: u64, bottom: bool) -> io::Result<()> {
        match self {
            Self::Niri if bottom => {} // The window rule places it at the bottom by default.
            Self::Niri => {
                niri(json!({"Action":{"MoveFloatingWindow":{
                    "id":id, "x":{"SetFixed":8}, "y":{"SetFixed":8}
                }}}))?;
            }
            Self::Sway => {
                let workspaces = sway(1, "")?;
                let height = workspaces.as_array().and_then(|list| list.iter().find(|w| w["focused"] == true))
                    .and_then(|w| w["rect"]["height"].as_i64()).ok_or_else(|| io::Error::other("Missing workspace"))?;
                let y = if bottom { (height - 424 - 8).max(0) } else { 8 };
                sway_action(id, &format!("move position 8 px {y} px"))?;
            }
        }
        Ok(())
    }

    pub fn minimize_focused(self) -> io::Result<()> {
        if let Some(task) = self.tasks()?.iter().find(|t| t.focused) { self.hide(task.id)?; }
        else { self.dismiss_start()?; }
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

    fn hide(self, id: u64) -> io::Result<()> {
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

    pub fn snap(self, right: bool) -> io::Result<()> {
        let Some(id) = self.tasks()?.iter().find(|t| t.focused).map(|t| t.id) else { return Ok(()) };
        let x = if right { 50 } else { 0 };
        match self {
            Self::Sway => sway_action(id, &format!("resize set width 50 ppt height 100 ppt, move position {x} ppt 0 ppt")),
            Self::Niri => {
                for action in [
                    json!({"MoveWindowToFloating":{"id":id}}),
                    json!({"SetWindowWidth":{"id":id, "change":{"SetProportion":50}}}),
                    json!({"SetWindowHeight":{"id":id, "change":{"SetProportion":100}}}),
                    json!({"MoveFloatingWindow":{"id":id, "x":{"SetProportion":x}, "y":{"SetFixed":0}}}),
                ] {
                    niri(json!({"Action":action}))?;
                }
                Ok(())
            }
        }
    }

    pub fn show_desktop(self) -> io::Result<()> {
        self.dismiss_start()?;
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
    fn niri_tracks_distinct_windows_and_excludes_start() {
        let spaces = json!({"Workspaces":[{"id":91,"name":"Minimized"}]});
        let windows = json!({"Windows":[
            {"id":5,"workspace_id":1,"app_id":"varco-shell"},
            {"id":7,"workspace_id":1,"app_id":"varco","title":"A\nB","is_focused":true,"pid":std::process::id()},
            {"id":8,"workspace_id":91,"app_id":"varco","title":"Second"}
        ]});
        let mut tasks = niri_tasks(&spaces, &windows, false).unwrap();
        assert_eq!(separate_start(&mut tasks), Some(5));
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].focused && !tasks[0].minimized);
        assert_eq!(tasks[0].title, "AB");
        assert!(tasks[1].minimized);
        assert_eq!(niri_tasks(&spaces, &windows, true).unwrap(), tasks[..1]);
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

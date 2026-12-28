//! Both compositors expose a JSON window list. Only a numeric window ID enters a command.
use serde_json::Value;
use std::process::Command;

fn launcher_state(node: &Value) -> Option<bool> {
    if node["app_id"] == "varco-shell" {
        return node["focused"].as_bool();
    }
    ["floating_nodes", "nodes"].iter().find_map(|key| node[key].as_array()?.iter().find_map(launcher_state))
}

fn sway(command: &str) {
    if !Command::new("swaymsg").args(["-q", command]).status().is_ok_and(|s| s.success()) {
        eprintln!("Varco could not run the Sway action: {command}");
    }
}

fn niri_launcher(windows: &Value) -> Option<(u64, bool)> {
    let window = windows.as_array()?.iter().find(|win| win["app_id"] == "varco-shell")?;
    Some((window["id"].as_u64()?, window["is_focused"].as_bool()?))
}

pub fn toggle_launcher() {
    if std::env::var_os("NIRI_SOCKET").is_some() {
        let windows = Command::new("niri").args(["msg", "--json", "windows"]).output();
        let state = windows.ok().and_then(|p| serde_json::from_slice(&p.stdout).ok()).as_ref().and_then(niri_launcher);
        let mut command = Command::new("niri");
        command.arg("msg");
        if let Some((id, focused)) = state {
            let action = if focused { "close-window" } else { "focus-window" };
            command.args(["action", action, "--id"]).arg(id.to_string());
        } else {
            command.args(["action", "spawn", "--", "varco-shell"]);
        }
        if !command.status().is_ok_and(|s| s.success()) {
            eprintln!("Varco could not toggle the launcher");
        }
        return;
    }
    let tree = Command::new("swaymsg").args(["-r", "-t", "get_tree"]).output();
    let state = tree.ok().and_then(|p| serde_json::from_slice(&p.stdout).ok()).as_ref().and_then(launcher_state);
    sway(match state {
        Some(true) => r#"[app_id="^varco-shell$"] kill"#,
        Some(false) => r#"[app_id="^varco-shell$"] focus"#,
        None => "exec varco-shell",
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_launcher_is_toggled() {
        let mut windows = json!([{"app_id":"varco-terminal","id":1,"is_focused":true}]);
        assert_eq!(niri_launcher(&windows), None);
        windows[0]["app_id"] = "varco-shell".into();
        assert_eq!(niri_launcher(&windows), Some((1, true)));
    }

    #[test]
    fn the_floating_launcher_can_be_focused_or_closed() {
        let mut tree = json!({"nodes":[{"floating_nodes":[{"app_id":"varco-shell", "focused":false}]}]});
        assert_eq!(launcher_state(&tree), Some(false));
        tree["nodes"][0]["floating_nodes"][0]["focused"] = true.into();
        assert_eq!(launcher_state(&tree), Some(true));
        assert_eq!(launcher_state(&Value::Null), None);
    }
}

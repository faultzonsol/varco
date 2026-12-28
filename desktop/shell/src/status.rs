//! The live session uses Sway's bar to place the controls on each output.
//! Its click stream selects fixed actions. No text from an event enters a command.

use chrono::{Local, Timelike};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::process::Command;
use std::time::Duration;

fn persistent(mounts: &str) -> bool {
    mounts.lines().any(|line| line.split_ascii_whitespace().nth(4) == Some("/home/varco"))
}

fn blocks(saved: bool, clock: &str) -> Value {
    let control = |name: &str, text: &str, color: &str, background: &str| {
        json!({"name": name, "full_text": text, "color": color, "background": background,
               "separator": false, "separator_block_width": 8})
    };
    json!([
        control("apps", "  ▦  Apps  ", "#ffffff", "#3659c9"),
        control("files", "  Files  ", "#eef2ff", "#28314a"),
        control("terminal", "  Terminal  ", "#eef2ff", "#28314a"),
        {"full_text": if saved { "  Persistent home  " } else { "  Temporary home  " },
         "short_text": if saved { "Saved" } else { "Live" }, "color": "#aebddb"},
        {"full_text": clock, "color": "#ffffff", "separator": false, "separator_block_width": 16},
        control("exit", "  End session  ", "#ffd8d2", "#372a38"),
    ])
}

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

pub fn toggle_launcher() {
    let tree = Command::new("swaymsg").args(["-r", "-t", "get_tree"]).output();
    let state = tree.ok().and_then(|p| serde_json::from_slice(&p.stdout).ok()).as_ref().and_then(launcher_state);
    sway(match state {
        Some(true) => r#"[app_id="^varco-shell$"] kill"#,
        Some(false) => r#"[app_id="^varco-shell$"] focus"#,
        None => "exec varco-shell",
    });
}

fn action(line: &str) -> Option<&'static str> {
    // Each event after the first starts with an array separator.
    let event: Value = serde_json::from_str(line.trim().trim_start_matches(',')).ok()?;
    if event["button"] != 1 {
        return None;
    }
    match event["name"].as_str()? {
        "apps" => Some("exec varco-shell --toggle"),
        "files" => Some(r#"exec xdg-open "$HOME""#),
        "terminal" => Some("exec x-terminal-emulator"),
        "exit" => Some(r#"exec swaynag -t warning -m "End the Varco session?" -b "Log out" "swaymsg exit""#),
        _ => None,
    }
}

pub fn run() {
    let saved = std::fs::read_to_string("/proc/self/mountinfo").is_ok_and(|mounts| persistent(&mounts));
    // Swaybar reads a never-ending JSON array and closes stdin on exit.
    println!("{}", json!({"version": 1, "click_events": true}));
    println!("[");
    std::thread::spawn(move || {
        let mut prefix = "";
        loop {
            let now = Local::now();
            let clock = now.format("%a %d %b    %H:%M").to_string();
            if writeln!(io::stdout(), "{prefix}{}", blocks(saved, &clock)).is_err() {
                break;
            }
            prefix = ",";
            std::thread::sleep(Duration::from_secs(60 - now.second() as u64));
        }
    });
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(command) = action(&line) {
            sway(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_home_mount_changes_the_indicator() {
        let root = "1 0 0:1 / / rw - rootfs rootfs rw";
        assert!(!persistent(root));
        assert!(!persistent("2 1 1:0 / /home/varco/tmp rw - tmpfs tmpfs rw"));
        assert!(persistent(&format!("{root}\n2 1 1:0 / /home/varco rw - ext4 /dev/vdb rw")));
        assert_ne!(blocks(false, "12:00")[3], blocks(true, "12:00")[3]);
    }

    #[test]
    fn only_primary_clicks_dispatch_known_controls() {
        assert_eq!(action("["), None);
        assert_eq!(action(r#",{"button":1,"name":"terminal"}"#), Some("exec x-terminal-emulator"));
        assert_eq!(action(r#"{"button":3,"name":"exit"}"#), None);
        assert_eq!(action(r#"{"button":1,"name":"other"}"#), None);
        for block in blocks(false, "12:00").as_array().unwrap() {
            if let Some(name) = block["name"].as_str() {
                assert!(action(&json!({"button":1, "name":name}).to_string()).is_some());
            }
        }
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

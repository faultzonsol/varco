//! What this computer is.
use std::{fs, process::Command};

use varco_system::power;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    /// The number of this version of Varco OS, where that is the system.
    pub version: Option<String>,
    pub notes: Option<String>,
    pub rows: Vec<(&'static str, String)>,
    pub temporary: Option<bool>,
    /// The system that this one took the place of, while it is still on the disk.
    pub before: Option<String>,
}

/// `NAME="value"` of os-release.
fn named(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).map(|value| value.trim_matches('"').to_owned())
}

fn after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find(|line| line.starts_with(name))?.split_once(':').map(|(_, value)| value.trim())
}

fn size(kilobytes: u64) -> String {
    let gigabytes = kilobytes as f64 / 1024. / 1024.;
    if gigabytes < 10. { format!("{gigabytes:.1} GB") } else { format!("{gigabytes:.0} GB") }
}

/// Used and whole, from `df -kP`.
fn disk(text: &str) -> Option<String> {
    let mut words = text.lines().nth(1)?.split_ascii_whitespace().skip(1);
    let (all, used): (u64, u64) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
    Some(format!("{} used of {}", size(used), size(all)))
}

impl About {
    pub fn read() -> Self {
        let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
        let home = std::env::home_dir().unwrap_or_default();
        let df = Command::new("df").arg("-kP").arg(&home).output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
        let memory = after(&read("/proc/meminfo"), "MemTotal").and_then(|value| value.split(' ').next()?.parse().ok()).map(size);
        let processor = read("/proc/cpuinfo");
        let system = read("/etc/os-release");
        let version = named(&system, "VERSION_ID").filter(|_| named(&system, "IMAGE_ID").as_deref() == Some("varco"));
        let rows = [
            ("System", named(&system, "PRETTY_NAME").filter(|_| version.is_none())),
            ("Kernel", Some(read("/proc/sys/kernel/osrelease").trim().to_owned())),
            ("Computer", Some(read("/etc/hostname").trim().to_owned())),
            ("Processor", after(&processor, "model name").map(|name| format!("{name}, {} threads", processor.matches("\nprocessor").count() + 1))),
            ("Memory", memory),
            ("Home folder", disk(&df)),
            ("Battery", power::battery().map(|battery| battery.words())),
        ];
        Self {
            notes: Some(read("/usr/share/doc/varco-os/notes.md")).filter(|notes| version.is_some() && !notes.is_empty()),
            version,
            rows: rows.into_iter().filter_map(|(name, value)| Some((name, value.filter(|value| !value.is_empty())?))).collect(),
            before: varco_setup::before(),
            temporary: varco_preferences::live().then(varco_preferences::temporary),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answers_of_the_system_in_words() {
        assert_eq!(named("NAME=\"Debian\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n", "PRETTY_NAME").unwrap(), "Debian GNU/Linux 13 (trixie)");
        assert_eq!(after("processor\t: 0\nmodel name\t: Some CPU @ 3 GHz\n", "model name"), Some("Some CPU @ 3 GHz"));
        assert_eq!(disk("Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/vdb 1048576 262144 700000 26% /home/varco\n").unwrap(), "0.2 GB used of 1.0 GB");
        assert_eq!(disk(""), None);
    }
}

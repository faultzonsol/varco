//! Resource limits for applications launched from the Varco session.
//! Its service sets up the parent and a fixed set of leaves before
//! starting the desktop. Outside the image, leave host policy alone.

use std::{
    env,
    fs::OpenOptions,
    io::{self, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
};

fn group(id: &str) -> &str {
    // Desktop file IDs can come from the user's home directory.
    match id {
        "varco" | "varco-terminal" | "varco-files" | "varco-settings" | "varco-viewer"
        | "varco-monitor" | "varco-notepad" | "varco-mail" | "varco-chat" => id,
        _ => "external",
    }
}

pub(crate) fn prepare(command: &mut Command, id: &str) -> io::Result<()> {
    // Where the groups are: os/live/app-groups made them for this session.
    if let Some(root) = env::var_os("VARCO_APP_GROUPS") {
        attach(
            command,
            &Path::new(&root).join(group(id)).join("cgroup.procs"),
        )?;
    }
    Ok(())
}

fn attach(command: &mut Command, path: &Path) -> io::Result<()> {
    // Open before fork. Writing 0 in the child moves only that child,
    // before exec and before it can create any descendants. A failed
    // write aborts the launch and is reported to the calling UI.
    let mut procs = OpenOptions::new().write(true).open(path)?;
    // SAFETY: the child performs only a one-byte write(2) on an open file
    // descriptor. No allocation, locks or access to the environment.
    unsafe {
        command.pre_exec(move || match procs.write(b"0")? {
            1 => Ok(()),
            _ => Err(io::Error::from(io::ErrorKind::WriteZero)),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_software_selects_a_leaf() {
        for name in ["varco", "varco-terminal", "varco-files", "varco-monitor"] {
            assert_eq!(group(name), name);
        }
        for name in ["", "../desktop", "/tmp", "varco-lock", "isolated", "other"] {
            assert_eq!(group(name), "external");
        }
    }

    #[test]
    fn the_child_joins_before_exec_and_cannot_continue_on_failure() {
        let mut command = Command::new("/bin/true");
        attach(&mut command, Path::new("/dev/full")).unwrap();
        assert!(command.spawn().is_err());
        let mut command = Command::new("/bin/true");
        attach(&mut command, Path::new("/dev/null")).unwrap();
        assert!(command.status().unwrap().success());
    }
}

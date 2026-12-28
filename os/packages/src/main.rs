//! User-local Debian commands. APT verifies downloads, dpkg-deb unpacks
//! a fresh prefix, and only links owned by this package are removed.
use std::env;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

fn valid(name: &str) -> bool {
    name.len() >= 2 && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b))
        && !name.ends_with(['+', '-'])
}

fn run(command: &mut Command) -> io::Result<()> {
    let status = command.status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("{command:?} failed ({status})"))) }
}

#[cfg(unix)]
fn link_commands(root: &Path, bin: &Path) -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let commands = root.join("usr/bin");
    if !commands.is_dir() || !commands.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(io::Error::other("Package has no standalone commands in /usr/bin"));
    }
    fs::create_dir_all(bin)?;
    let mut created = Vec::new();
    let result = (|| {
        for entry in fs::read_dir(commands)? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 { continue }
            let link = bin.join(entry.file_name());
            symlink(entry.path(), &link).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", link.display())))?;
            created.push(link);
        }
        if created.is_empty() { return Err(io::Error::other("No executable files in /usr/bin")) }
        Ok(())
    })();
    for link in created {
        if result.is_err() { let _ = fs::remove_file(link); }
        else { println!("Installed {}", link.display()); }
    }
    result
}

#[cfg(unix)]
fn install(local: &Path, name: &str) -> io::Result<()> {
    let base = local.join("share/varco/packages");
    fs::create_dir_all(&base)?;
    let destination = base.join(name);
    if destination.symlink_metadata().is_ok() {
        return Err(io::Error::other("Already present. Remove the package first to replace it."));
    }
    let stage = tempfile::tempdir_in(&base)?;
    let mut apt = Command::new("apt-get");
    apt.env("LC_ALL", "C").args(["--simulate", "--no-install-recommends", "--no-remove", "install", name]);
    let plan = apt.output()?;
    if !plan.status.success() {
        return Err(io::Error::other(format!("{}Try apt-get update first.", String::from_utf8_lossy(&plan.stderr))));
    }
    // A standalone prefix cannot supply system services or missing libraries.
    check_plan(name, &String::from_utf8_lossy(&plan.stdout))?;
    run(Command::new("apt-get").current_dir(stage.path()).args(["download", name]))?;
    let mut contents = fs::read_dir(stage.path())?;
    let file = contents.next().transpose()?.ok_or_else(|| io::Error::other("No archive"))?.path();
    if contents.next().is_some() || !file.is_file() || file.extension().is_none_or(|s| s != "deb") {
        return Err(io::Error::other("Expected exactly one Debian archive"));
    }
    let payload = stage.path().join("payload");
    run(Command::new("dpkg-deb").arg("--extract").arg(file).arg(&payload))?;
    // Never remove an unrelated directory from a persistent home.
    fs::File::create_new(payload.join(".varco-package"))?;
    fs::rename(payload, &destination)?;
    if let Err(e) = link_commands(&destination, &local.join("bin")) {
        fs::remove_dir_all(&destination)?;
        return Err(e);
    }
    Ok(())
}

fn check_plan(name: &str, plan: &str) -> io::Result<()> {
    let mut found = false;
    for line in plan.lines().filter_map(|s| s.strip_prefix("Inst ")) {
        if line.split_whitespace().next() != Some(name) {
            return Err(io::Error::other(format!("Additional system package required: {line}")));
        }
        found = true;
    }
    if !found { return Err(io::Error::other("No new standalone package to install")) }
    Ok(())
}

fn remove(local: &Path, name: &str) -> io::Result<()> {
    let root = local.join("share/varco/packages").join(name);
    if !root.symlink_metadata()?.is_dir() || !root.join(".varco-package").symlink_metadata()?.is_file() {
        return Err(io::Error::other("Invalid package directory"));
    }
    let bin = local.join("bin");
    if bin.is_dir() {
        for entry in fs::read_dir(&bin)? {
            let entry = entry?;
            if fs::read_link(entry.path()).is_ok_and(|p| p == root.join("usr/bin").join(entry.file_name())) {
                fs::remove_file(entry.path())?;
            }
        }
    }
    fs::remove_dir_all(root)
}

fn main() -> io::Result<()> {
    let local = env::home_dir().ok_or_else(|| io::Error::other("No home directory"))?.join(".local");
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "list" => {
            let base = local.join("share/varco/packages");
            if base.is_dir() {
                for entry in fs::read_dir(base)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() && valid(&entry.file_name().to_string_lossy())
                        && entry.path().join(".varco-package").is_file()
                    {
                        println!("{}", entry.file_name().to_string_lossy());
                    }
                }
            }
            Ok(())
        }
        #[cfg(unix)]
        [cmd, name] if cmd == "install" && valid(name) => install(&local, name),
        [cmd, name] if cmd == "remove" && valid(name) => remove(&local, name),
        _ => {
            eprintln!("Run apt-get update first, then varco-pkg install NAME | remove NAME | list");
            if args.is_empty() || args == ["--help"] { Ok(()) }
            else { Err(io::Error::other("Expected a single Debian package name")) }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_plain_names_can_select_packages_and_directories() {
        for name in ["tree", "hello", "libstdc++6", "python3.13"] { assert!(valid(name)); }
        for name in ["", "a", ".", "..", "../hello", "/tmp/file", "-o", "hi-", "one two", "hello=1"] {
            assert!(!valid(name));
        }
    }

    #[test]
    fn require_a_single_new_package() {
        assert!(check_plan("hello", "Inst hello (2.10-5 Debian)\nConf apt (3.0.4)").is_ok());
        assert!(check_plan("hello", "Inst libfoo (1.0)\nInst hello (2.10)").is_err());
        assert!(check_plan("hello", "Conf bash (5.2)").is_err());
    }

    #[test]
    fn links_never_replace_personal_files_and_remove_preserves_replacements() {
        let home = tempfile::tempdir().unwrap();
        let local = home.path();
        let package = local.join("share/varco/packages/demo");
        let bin = local.join("bin");
        fs::create_dir_all(package.join("usr/bin")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        assert!(remove(local, "demo").is_err());
        fs::File::create_new(package.join(".varco-package")).unwrap();
        for name in ["alpha", "beta"] {
            let path = package.join("usr/bin").join(name);
            fs::write(&path, "tool").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let alpha = bin.join("alpha");
        fs::write(&alpha, "mine").unwrap();
        assert!(link_commands(&package, &bin).is_err());
        assert_eq!(fs::read_to_string(&alpha).unwrap(), "mine");
        assert!(!bin.join("beta").is_symlink());
        fs::remove_file(&alpha).unwrap();
        link_commands(&package, &bin).unwrap();
        assert_eq!(fs::read_to_string(&alpha).unwrap(), "tool");
        fs::remove_file(&alpha).unwrap();
        fs::write(&alpha, "personal").unwrap();
        remove(local, "demo").unwrap();
        assert_eq!(fs::read_to_string(alpha).unwrap(), "personal");
        assert!(!bin.join("beta").is_symlink());
        assert!(!package.exists());
    }
}

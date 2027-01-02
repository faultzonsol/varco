//! The system that was on the disk before Varco OS. It can be started until the person says that all is well. Then its
//! own folders go, and what may be the person's goes to a folder in their home. Each step can be cut and done again.
use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

use crate::{Result, disks::{self, said}, fail, old::weight, plan::{Left, Linux}, write::{firmware, remove}};

const NOTICE: &str = "/run/varco-before-notice";

/// What was decided, kept until it is done.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Leaving { keep: Vec<String> }

/// The file system and the partition of the start, as the running system has them.
pub struct Before { disk: PathBuf, boot: PathBuf }

impl Default for Before {
    fn default() -> Self { Self { disk: "/data".into(), boot: "/boot".into() } }
}

/// The folders of a system, on the disk's root. What has another name there is not known, so it may be theirs.
const OWN: &[&str] = &[
    "bin", "boot", "cdrom", "dev", "lib", "lib32", "lib64", "libx32", "proc", "run", "sbin", "snap", "sys", "tmp", "usr", "var",
    "bin.usr-is-merged", "lib.usr-is-merged", "sbin.usr-is-merged", "swapfile", "swap.img", "vmlinuz", "vmlinuz.old", "initrd.img", "initrd.img.old",
];
/// Never looked into, whatever a file says.
const NEVER: &[&str] = &["home", "varco", "lost+found"];
/// The folders of /var that only the system writes.
const PASSING: &[&str] = &["backups", "cache", "crash", "lock", "log", "metrics", "run", "tmp", "lib", "spool", "mail"];
/// Folders that packages bring and people fill.
const FILLED: &[&str] = &[
    "containerd", "containers", "docker", "flatpak", "gitea", "grafana", "incus", "influxdb", "jellyfin", "jenkins", "libvirt", "lxc", "lxd", "machines",
    "minidlna", "mongodb", "mysql", "nextcloud", "plexmediaserver", "portables", "postgresql", "redis", "sqlite", "tomcat10", "waydroid",
];
/// Those that the system makes by itself, which no package lists.
const MADE: &[&str] = &[
    "AccountsService", "NetworkManager", "PackageKit", "apt", "bluetooth", "boltd", "colord", "command-not-found", "dbus", "dhcp", "dkms", "dpkg", "fwupd", "gdm3",
    "ghostscript", "grub", "initramfs-tools", "logrotate", "man-db", "misc", "os-prober", "pam", "plymouth", "polkit-1", "power-profiles-daemon", "private", "python",
    "samba", "sddm", "sgml-base", "shells.state", "shim-signed", "snapd", "sudo", "swcatalog", "systemd", "ubuntu-advantage", "ubuntu-drivers-common", "ubuntu-release-upgrader",
    "ucf", "udisks2", "update-manager", "update-notifier", "upower", "usb_modeswitch", "usbutils", "vim", "xkb", "xml-core",
];

impl Before {
    fn plan(&self) -> PathBuf { self.disk.join("varco/leaving.json") }

    /// The system before, where there is still one.
    pub fn linux(&self) -> Option<Linux> { serde_json::from_slice(&fs::read(self.disk.join("varco/before.json")).ok()?).ok() }

    pub fn look(&self) -> Result<Left> {
        let Some(linux) = self.linux() else { return Ok(Left::default()) };
        let theirs: Vec<_> = self.theirs()?.into_iter().map(|place| Ok((weight(&self.disk.join(&place))?, place))).collect::<Result<Vec<_>>>()?;
        let mut all = 0;
        for name in names(&self.disk)? { if !NEVER.contains(&name.as_str()) { all += weight(&self.disk.join(name))?; } }
        Ok(Left {
            name: linux.name, own: all.saturating_sub(theirs.iter().map(|(size, _)| size).sum()), theirs: theirs.into_iter().map(|(size, place)| (place, size)).collect(),
            notice: fs::read_to_string(NOTICE).ok(), leaving: self.plan().exists(),
        })
    }

    /// What lies outside the home folders and may be the person's.
    fn theirs(&self) -> Result<Vec<String>> {
        let listed = self.listed();
        let mut all = Vec::new();
        for name in names(&self.disk)? {
            match name.as_str() {
                never if NEVER.contains(&never) => {}
                "opt" | "srv" | "mnt" | "media" => all.extend(names(&self.disk.join(&name))?.into_iter().map(|inner| format!("{name}/{inner}"))),
                "usr" => all.push("usr/local".into()),
                "var" => for inner in names(&self.disk.join("var"))? {
                    match inner.as_str() {
                        "lib" => all.extend(names(&self.disk.join("var/lib"))?.into_iter().filter(|name| FILLED.contains(&name.as_str()) || !MADE.contains(&name.as_str()) && !listed.contains(name)).map(|name| format!("var/lib/{name}"))),
                        "spool" => all.push("var/spool/cron".into()),
                        "mail" => all.push("var/mail".into()),
                        passing if PASSING.contains(&passing) => {}
                        _ => all.push(format!("var/{inner}")),
                    }
                },
                own if OWN.contains(&own) => {}
                _ => all.push(name),
            }
        }
        all.retain(|place| holds(&self.disk.join(place)));
        Ok(all)
    }

    /// The folders of /var/lib that come with the old system's packages.
    fn listed(&self) -> BTreeSet<String> {
        fs::read_dir(self.disk.join("var/lib/dpkg/info")).into_iter().flatten().flatten().filter(|file| file.path().extension().is_some_and(|end| end == "list"))
            .filter_map(|file| fs::read_to_string(file.path()).ok()).flat_map(|text| text.lines().filter_map(|line| line.strip_prefix("/var/lib/")?.split('/').next().map(str::to_owned)).collect::<Vec<_>>()).collect()
    }

    /// The person said that all is well.
    pub fn leave(&self, keep: &[String]) -> Result<()> {
        if self.linux().is_none() { return fail("There is no system before this one.") }
        let theirs = self.theirs()?;
        let keep: Vec<_> = theirs.into_iter().filter(|place| keep.contains(place)).collect();
        crate::old::secret(&self.plan(), &serde_json::to_vec(&Leaving { keep })?)?;
        said("sync", &[])?;
        self.go_on()
    }

    /// Does what is left to do of it, from wherever it was cut.
    pub fn go_on(&self) -> Result<()> {
        let Ok(text) = fs::read(self.plan()) else { return Ok(()) };
        let Leaving { keep } = serde_json::from_slice(&text)?;
        let linux = self.linux().ok_or("What was there before is not written down.")?;
        self.stop_starting(&linux)?;
        let gone = self.disk.join("varco/old");
        fs::create_dir_all(&gone)?;
        let home = self.disk.join(linux.person.home.trim_start_matches('/'));
        let folder = home.join(format!("From {}", linux.name.replace(['/', '\0', '\n'], " ")));
        for place in &keep {
            let (from, to) = (self.disk.join(place), folder.join(place));
            if !known(place) { return fail(format!("{place} is not a place of the old system.")) }
            if from.symlink_metadata().is_err() { continue }
            fs::create_dir_all(to.parent().ok_or("a folder")?)?;
            // Theirs before it moves: cut in between, it is done again.
            said("chown", &["--recursive", "--no-dereference", &format!("{}:{}", linux.person.number, linux.person.group), &from.to_string_lossy()])?;
            fs::rename(from, to)?;
        }
        if folder.is_dir() { said("chown", &["--recursive", "--no-dereference", &format!("{}:{}", linux.person.number, linux.person.group), &folder.to_string_lossy()])?; }
        for name in names(&self.disk)? {
            if NEVER.contains(&name.as_str()) { continue }
            let to = gone.join(&name);
            if to.symlink_metadata().is_ok() { remove(&to)?; }
            fs::rename(self.disk.join(&name), to)?;
        }
        said("sync", &[])?;
        // Some files can have been locked against a change.
        let _ = said("chattr", &["-R", "-f", "-i", "-a", &gone.to_string_lossy()]);
        remove(&gone)?;
        remove(&self.disk.join("varco/before.json"))?;
        remove(&self.plan())
    }

    /// The boot menu, the partition of the start and the firmware forget it.
    fn stop_starting(&self, linux: &Linux) -> Result<()> {
        // A computer that forgets its list starts this one.
        let (fresh, last) = (self.boot.join("EFI/BOOT/varco.new"), self.boot.join("EFI/BOOT/BOOTX64.EFI"));
        fs::create_dir_all(self.boot.join("EFI/BOOT"))?;
        fs::copy(self.boot.join("EFI/systemd/systemd-bootx64.efi"), &fresh)?;
        fs::File::open(&fresh)?.sync_all()?;
        fs::rename(fresh, last)?;
        remove(&self.boot.join("loader/entries/varco-before.conf"))?;
        let Some(folder) = own_folder(&linux.loader) else { return fail("How the old system starts is not written down as it should be.") };
        for line in said("efibootmgr", &["--verbose"])?.lines() {
            let Some((id, rest)) = entry(line) else { continue };
            let rest = rest.to_lowercase().replace('\\', "/");
            if rest.contains(&linux.start.to_lowercase()) && rest.contains(&format!("/efi/{}/", folder.to_lowercase())) { said("efibootmgr", &["--quiet", "--bootnum", id, "--delete-bootnum"])?; }
        }
        remove(&self.boot.join("EFI").join(folder))
    }

    /// The old system writes the start of the computer too, with its own updates. Ours is put first again, and what
    /// cannot be put right is said.
    pub fn watch(&self) -> Result<()> {
        let Some(linux) = self.linux() else { return Ok(()) };
        let listed = said("efibootmgr", &[])?;
        let order = listed.lines().find_map(|line| line.strip_prefix("BootOrder:")).unwrap_or_default().trim().to_owned();
        let mut notices = Vec::new();
        match ours(&listed) {
            None => {
                let (disk, number) = disks::all()?.into_iter().find_map(|disk| Some((disk.path.clone(), disk.parts.iter().find(|part| part.id.eq_ignore_ascii_case(&linux.start))?.number))).ok_or("The partition of the start is gone.")?;
                firmware(&disk, &number.to_string())?;
                notices.push(format!("{} had taken Varco OS out of the list of the computer's firmware. It is there again.", linux.name));
            }
            Some(id) => if let Some(order) = first(&order, &id) {
                said("efibootmgr", &["--quiet", "--bootorder", &order])?;
                notices.push(format!("{} had put itself first. Varco OS starts first again.", linux.name));
            }
        }
        if let Some(missing) = missing(&self.boot)? { notices.push(format!("The partition of the start was changed: {missing} is missing or empty. Start from a stick with Varco OS before you remove {}.", linux.name)); }
        if notices.is_empty() { return Ok(()) }
        for notice in &notices { eprintln!("{notice}"); }
        Ok(fs::write(NOTICE, notices.join(" "))?)
    }
}

fn names(folder: &Path) -> io::Result<Vec<String>> {
    let mut all: Vec<_> = fs::read_dir(folder)?.map(|file| Ok(file?.file_name().to_string_lossy().into_owned())).collect::<io::Result<_>>()?;
    all.sort();
    Ok(all)
}

/// Whether there is a file in it, at any depth.
fn holds(path: &Path) -> bool {
    let Ok(info) = path.symlink_metadata() else { return false };
    if !info.is_dir() { return !info.is_symlink() }
    fs::read_dir(path).into_iter().flatten().flatten().any(|file| holds(&file.path()))
}

/// A place that the plan may name: inside the disk, and never a home folder or ours.
fn known(place: &str) -> bool {
    let parts: Vec<_> = place.split('/').collect();
    !parts.iter().any(|part| matches!(*part, "" | "." | "..")) && !NEVER.contains(&parts[0])
}

/// `neon` out of `/EFI/neon/shimx64.efi`.
fn own_folder(loader: &str) -> Option<&str> {
    let parts: Vec<_> = loader.trim_start_matches('/').split('/').collect();
    let [efi, folder, _] = parts[..] else { return None };
    (efi.eq_ignore_ascii_case("efi") && !matches!(folder.to_lowercase().as_str(), "" | "." | ".." | "boot" | "systemd")).then_some(folder)
}

/// `Boot0003* Varco OS  HD(...)`: the number and the rest.
fn entry(line: &str) -> Option<(&str, &str)> {
    let (id, rest) = line.strip_prefix("Boot")?.split_at_checked(4)?;
    id.chars().all(|c| c.is_ascii_hexdigit()).then(|| (id, rest.trim_start_matches(['*', ' '])))
}

fn ours(listed: &str) -> Option<String> { listed.lines().filter_map(entry).find(|(_, rest)| rest.starts_with("Varco OS")).map(|(id, _)| id.to_owned()) }

/// The order with this one first. Nothing if it is so already.
fn first(order: &str, id: &str) -> Option<String> {
    let all: Vec<_> = order.split(',').map(str::trim).filter(|id| !id.is_empty()).collect();
    if all.first() == Some(&id) { return None }
    Some([id].into_iter().chain(all.into_iter().filter(|other| *other != id)).collect::<Vec<_>>().join(","))
}

/// A file that the boot menu needs and is not there.
fn missing(boot: &Path) -> Result<Option<String>> {
    let mut needed = vec!["/EFI/systemd/systemd-bootx64.efi".to_owned()];
    for file in names(&boot.join("loader/entries"))?.into_iter().filter(|name| name.starts_with("varco-os_")) {
        let text = fs::read_to_string(boot.join("loader/entries").join(file))?;
        needed.extend(text.lines().filter_map(|line| line.strip_prefix("linux ").or_else(|| line.strip_prefix("initrd "))).map(|path| path.trim().to_owned()));
    }
    Ok(needed.into_iter().find(|path| !boot.join(path.trim_start_matches('/')).metadata().is_ok_and(|info| info.len() > 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, name: &str) {
        fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
        fs::write(root.join(name), "x").unwrap();
    }

    #[test]
    fn what_may_be_the_persons_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "home/zoe/a", "varco/before.json", "usr/bin/ls", "usr/local/bin/mine", "etc/fstab", "opt/app/run", "srv/www/index.html", "projects/plan.txt", "root/notes", "swapfile",
            "var/lib/mysql/ibdata1", "var/lib/dpkg/status", "var/lib/dpkg/info/foo.list", "var/lib/foo/state", "var/lib/own-thing/data", "var/log/syslog", "var/www/html/index.html", "var/cache/apt/a.deb",
        ] { put(dir.path(), name); }
        fs::write(dir.path().join("var/lib/dpkg/info/foo.list"), "/.\n/var/lib/foo\n").unwrap();
        for empty in ["mnt", "media/zoe", "opt/empty", "lost+found"] { fs::create_dir_all(dir.path().join(empty)).unwrap(); }
        let before = Before { disk: dir.path().into(), boot: dir.path().join("boot") };
        assert_eq!(before.theirs().unwrap(), ["etc", "opt/app", "projects", "root", "srv/www", "usr/local", "var/lib/mysql", "var/lib/own-thing", "var/www"]);
    }

    #[test]
    fn nothing_outside_the_old_system_can_be_named() {
        for no in ["home/zoe", "varco", "../x", "var/../home", "", "/etc", "lost+found/a"] { assert!(!known(no), "{no}"); }
        assert!(known("var/lib/mysql"));
        for no in ["", "/EFI/BOOT/BOOTX64.EFI", "/EFI/systemd/a.efi", "/EFI/../x.efi", "/EFI/shimx64.efi", "neon"] { assert_eq!(own_folder(no), None, "{no}"); }
        assert_eq!(own_folder("/EFI/neon/shimx64.efi"), Some("neon"));
    }

    #[test]
    fn varco_is_put_first_again() {
        let listed = "BootCurrent: 0004\nBootOrder: 0001,0004,0002\nBoot0001* neon\tHD(1)\nBoot0002* UEFI disk\nBoot0004* Varco OS\tHD(1)\n";
        assert_eq!(ours(listed).as_deref(), Some("0004"));
        assert_eq!(first("0001,0004,0002", "0004").as_deref(), Some("0004,0001,0002"));
        assert_eq!(first("0004,0001", "0004"), None);
        assert_eq!(first("", "0004").as_deref(), Some("0004"));
    }

    #[test]
    fn a_start_that_lost_a_file_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["EFI/systemd/systemd-bootx64.efi", "varco/varco-os_0.1.0.vmlinuz", "varco/varco-os_0.1.0.initrd", "loader/entries/varco-os_0.1.0.conf"] { put(dir.path(), name); }
        fs::write(dir.path().join("loader/entries/varco-os_0.1.0.conf"), "title Varco OS\nlinux /varco/varco-os_0.1.0.vmlinuz\ninitrd /varco/varco-os_0.1.0.initrd\n").unwrap();
        assert_eq!(missing(dir.path()).unwrap(), None);
        fs::write(dir.path().join("varco/varco-os_0.1.0.initrd"), "").unwrap();
        assert_eq!(missing(dir.path()).unwrap().as_deref(), Some("/varco/varco-os_0.1.0.initrd"));
    }
}

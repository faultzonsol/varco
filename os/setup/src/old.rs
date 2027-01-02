//! The Linux that is on a disk already, for who wants Varco OS in its place with their files where they are. This only
//! reads: the file system is mounted for reading, without its journal, and only if it was left clean.
use std::{fs, os::unix::fs::{MetadataExt, symlink}, path::{Path, PathBuf}, process::{Command, Stdio}};

use serde_json::Value;

use crate::{Result, disks::said, fail, plan::{Disk, Linux, Part, Person, START_KIND, words}};

const LOOK: &str = "/run/varco-setup-look";
const START_LOOK: &str = "/run/varco-setup-look-start";
/// Besides the two versions: what the system writes in its first months.
const SPARE: u64 = 2 << 30;

/// A file system mounted for a moment.
pub struct Mounted(pub PathBuf);

impl Mounted {
    pub fn at(part: &Path, kind: &str, options: &str, path: &str) -> Result<Self> {
        fs::create_dir_all(path)?;
        said("mount", &["-t", kind, "-o", options, &part.to_string_lossy(), path])?;
        Ok(Self(path.into()))
    }
}

impl Drop for Mounted {
    fn drop(&mut self) { if let Err(error) = said("umount", &[&self.0.to_string_lossy()]) { eprintln!("{error}"); } }
}

pub fn by_id(id: &str) -> PathBuf { Path::new("/dev/disk/by-partuuid").join(id.to_lowercase()) }

/// A file of the old system. A link in it may be absolute, and then it is meant from its own root.
fn inside(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    match fs::read_link(&path) { Ok(to) if to.is_absolute() => root.join(to.strip_prefix("/").unwrap_or(&to)), _ => path }
}

fn text(root: &Path, name: &str) -> String { fs::read_to_string(inside(root, name)).unwrap_or_default() }

/// `KEY="value"` in the files that shells read.
fn value(text: &str, key: &str) -> String {
    text.lines().filter_map(|line| line.trim().strip_prefix(key)?.strip_prefix('=')).next_back().unwrap_or_default().trim().trim_matches(['"', '\'']).to_owned()
}

/// The Linux on this disk, if there is one to speak of.
pub fn on(disk: &Disk, system: u64, start: u64) -> Option<Linux> {
    if disk.ours || disk.read_only || disk.installed() { return None }
    let linux: Vec<_> = disk.parts.iter().filter(|part| matches!(part.holds.as_str(), "ext4" | "btrfs" | "xfs" | "crypto_LUKS" | "LVM2_member" | "f2fs" | "ext3")).collect();
    let part = *linux.first()?;
    let refuse = |why: &str| Some(Linux { name: "The Linux on this disk".into(), refused: Some(why.into()), ..Default::default() });
    if let Some(why) = layout(disk, &linux) { return refuse(&why) }
    let found = clean(&by_id(&part.id)).and_then(|()| read(disk, part, system, start));
    match found {
        Ok(linux) => linux,
        Err(error) => refuse(&error.to_string()),
    }
}

/// One ext4 with all of it, and the partition of the start. Anything else has its own way to go wrong.
fn layout(disk: &Disk, linux: &[&Part]) -> Option<String> {
    let only = "Varco OS can take the place of a Linux that is whole on one ext4 partition.";
    if disk.table.as_deref() != Some("gpt") { return Some(format!("{only} This disk has a table of the old kind (MBR).")) }
    if let Some(part) = disk.parts.iter().find(|part| matches!(part.holds.as_str(), "ntfs" | "BitLocker") || part.kind.eq_ignore_ascii_case("E3C9E316-0B5C-4DB8-817D-F92DF00215AE")) {
        return Some(format!("{only} This disk has Windows on it too (partition {}).", part.number));
    }
    if let Some(part) = linux.iter().find(|part| part.holds != "ext4") {
        let what = match part.holds.as_str() { "crypto_LUKS" => "encrypted", "LVM2_member" => "a part of an LVM group", kind => kind };
        return Some(format!("{only} Partition {} is {what}.", part.number));
    }
    if linux.len() > 1 { return Some(format!("{only} There are {} here.", linux.len())) }
    let starts = disk.parts.iter().filter(|part| part.kind.eq_ignore_ascii_case(START_KIND)).count();
    if starts != 1 { return Some(format!("The disk has {starts} partitions for the start, and one is needed.")) }
    disk.parts.iter().find(|part| !part.kind.eq_ignore_ascii_case(START_KIND) && !matches!(part.holds.as_str(), "ext4" | "swap"))
        .map(|part| format!("{only} Partition {} holds something else.", part.number))
}

/// What the file system says of itself, without opening it.
fn clean(part: &Path) -> Result<()> {
    let head = said("dumpe2fs", &["-h", &part.to_string_lossy()])?;
    match unclean(&head) { None => Ok(()), Some(why) => fail(why) }
}

fn unclean(head: &str) -> Option<String> {
    let field = |name: &str| head.lines().find_map(|line| line.strip_prefix(name)).map(str::trim).unwrap_or_default();
    let again = "Start the system that is there, let it end, turn the computer off from its menu, and come back.";
    if field("Filesystem state:") != "clean" { return Some(format!("The file system was not left clean, or has errors. {again}")) }
    let features = field("Filesystem features:");
    if features.contains("needs_recovery") { return Some(format!("The system that is there was not turned off: it is asleep, or the power went. {again}")) }
    if !matches!(field("FS Error count:"), "" | "0") { return Some("The file system has noted errors. Repair it first, with a copy of your files at hand.".into()) }
    None
}

fn read(disk: &Disk, part: &Part, system: u64, start: u64) -> Result<Option<Linux>> {
    let root = Mounted::at(&by_id(&part.id), "ext4", "ro,noload,nosuid,nodev", LOOK)?;
    let root = root.0.as_path();
    let about = ["etc/os-release", "usr/lib/os-release"].iter().map(|name| text(root, name)).find(|text| !text.is_empty()).unwrap_or_default();
    if about.is_empty() || !root.join("home").is_dir() { return Ok(None) }
    let first = disk.parts.iter().find(|part| part.kind.eq_ignore_ascii_case(START_KIND)).ok_or("no start")?;
    let mut linux = Linux {
        name: Some(value(&about, "PRETTY_NAME")).filter(|name| !name.is_empty()).unwrap_or_else(|| "Linux".into()),
        part: part.id.clone(), start: first.id.clone(), id: said("blkid", &["-p", "-s", "UUID", "-o", "value", &by_id(&part.id).to_string_lossy()])?.trim().into(),
        size: part.size, needs: 2 * system + SPARE, host: text(root, "etc/hostname").trim().to_owned(), ..Default::default()
    };
    linux.free = free(root)?;
    linux.health = match health(&disk.path) { Ok(words) => words, Err(error) => { linux.refused = Some(error.to_string()); String::new() } };
    if let Err(error) = person(root, &mut linux) { linux.refused.get_or_insert(error.to_string()); }
    elsewhere(&text(root, "etc/fstab"), &mut linux);
    let keys = text(root, "etc/default/keyboard");
    (linux.keyboard, linux.variant) = (value(&keys, "XKBLAYOUT"), value(&keys, "XKBVARIANT"));
    // The desktop of KDE has its own, if the person chose one there.
    let own = fs::read_to_string(root.join(linux.person.home.trim_start_matches('/')).join(".config/kxkbrc")).unwrap_or_default();
    if value(&own, "Use") == "true" && !value(&own, "LayoutList").is_empty() { (linux.keyboard, linux.variant) = (value(&own, "LayoutList"), value(&own, "VariantList")); }
    linux.zone = fs::read_link(root.join("etc/localtime")).ok().and_then(|to| to.to_string_lossy().split_once("zoneinfo/").map(|(_, zone)| zone.to_owned())).unwrap_or_else(|| text(root, "etc/timezone").trim().to_owned());
    linux.language = value(&text(root, "etc/default/locale"), "LANG");
    if let Ok(found) = connections(root) {
        for (_, text) in found {
            let name = value(&text, "id");
            // 1 is for a password that only the old desktop knows.
            if text.lines().any(|line| matches!(line.trim(), "psk-flags=1" | "password-flags=1")) { linux.asked_again.push(name.clone()); }
            linux.networks.push(name);
        }
    }
    let esp = Mounted::at(&by_id(&first.id), "vfat", "ro", START_LOOK)?;
    linux.loader = loader(&esp.0, &first.id, &value(&about, "ID"));
    let room = free(&esp.0)?;
    let ours = weight(&esp.0.join("varco"))?;
    let refusal = if root.join("varco/started").exists() { Some("Varco OS is on it already.".into()) }
        else if esp.0.join("loader/entries").is_dir() && ours == 0 { Some("It starts with systemd-boot, and Varco OS would change the menu of it.".into()) }
        else if linux.loader.is_empty() { Some("How it starts was not found, so it could not be started again.".into()) }
        else if linux.free + weight(&root.join("varco"))? + weight(&root.join("varco.new"))? < linux.needs { Some(format!("It has {} free, and {} are needed.", words(linux.free), words(linux.needs))) }
        else if room + ours < start { Some(format!("Its partition for the start has {} free, and two versions of Varco OS need {}.", words(room), words(start))) }
        else if fs::read_to_string("/proc/swaps").unwrap_or_default().contains(&disk.path) { Some("A part of this disk is in use.".into()) }
        else { None };
    if linux.refused.is_none() { linux.refused = refusal; }
    Ok(Some(linux))
}

/// What can be written by anyone: what the file system keeps for root is not counted.
pub fn free(path: &Path) -> Result<u64> {
    let out = said("stat", &["--file-system", "--format=%a %S", &path.to_string_lossy()])?;
    let (blocks, size) = out.trim().split_once(' ').ok_or("stat")?;
    Ok(blocks.parse::<u64>()? * size.parse::<u64>()?)
}

/// What a folder takes on the disk. One that is not there takes nothing.
pub fn weight(path: &Path) -> Result<u64> {
    if path.symlink_metadata().is_err() { return Ok(0) }
    let out = said("du", &["--summarize", "--one-file-system", "--block-size=1", &path.to_string_lossy()])?;
    Ok(out.split_whitespace().next().ok_or("du")?.parse()?)
}

fn person(root: &Path, linux: &mut Linux) -> Result<()> {
    if root.join("home/.ecryptfs").exists() { return fail("A home folder on it is encrypted (eCryptfs).") }
    let (accounts, groups, secrets) = (text(root, "etc/passwd"), text(root, "etc/group"), text(root, "etc/shadow"));
    let mut people = people(&accounts, &groups, &secrets);
    if people.is_empty() { return fail("There is no account of a person on it.") }
    linux.person = people.remove(0);
    linux.others = people.into_iter().map(|person| person.account).collect();
    let home = root.join(linux.person.home.trim_start_matches('/'));
    let info = home.symlink_metadata().map_err(|_| "The home folder is not on this partition.")?;
    if !info.is_dir() || info.uid() != linux.person.number { return fail("The home folder is not on this partition, or is not of its person.") }
    Ok(())
}

/// Who administers the computer first, then by number.
fn people(accounts: &str, groups: &str, secrets: &str) -> Vec<Person> {
    let admins: Vec<&str> = groups.lines().filter(|line| ["sudo:", "wheel:", "admin:"].iter().any(|group| line.starts_with(group))).filter_map(|line| line.rsplit(':').next()).flat_map(|names| names.split(',')).collect();
    let mut all: Vec<_> = accounts.lines().filter_map(|line| {
        let fields: Vec<_> = line.split(':').collect();
        let [account, _, number, group, about, home, shell] = fields[..] else { return None };
        let (number, group): (u32, u32) = (number.parse().ok()?, group.parse().ok()?);
        if !(1000..60000).contains(&number) || home != format!("/home/{account}") || shell.ends_with("nologin") || shell.ends_with("false") { return None }
        let secret = secrets.lines().find_map(|line| line.strip_prefix(account)?.strip_prefix(':')).and_then(|rest| rest.split(':').next()).unwrap_or_default();
        let name = about.split(',').next().unwrap_or_default().trim();
        Some(Person { name: if name.is_empty() { account.into() } else { name.into() }, account: account.into(), number, group, home: home.into(), shell: shell.into(), has_password: secret.starts_with('$') })
    }).collect();
    all.sort_by_key(|person| (!admins.contains(&person.account.as_str()), person.number));
    all
}

/// The other places that the old system opened. Home and the system's own folders have to be here.
fn elsewhere(fstab: &str, linux: &mut Linux) {
    for line in fstab.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [what, at, kind, ..] = fields[..] else { continue };
        if matches!(at, "/" | "/boot/efi" | "/tmp" | "none" | "swap") || matches!(kind, "swap" | "tmpfs" | "proc") { continue }
        if at == "/home" || at.starts_with(&linux.person.home) || ["/usr", "/var", "/boot", "/etc", "/opt", "/srv", "/root"].iter().any(|own| at == *own || at.starts_with(&format!("{own}/"))) {
            linux.refused.get_or_insert(format!("Its folder {at} is on another partition or disk ({what})."));
        } else { linux.mounts.push(format!("{at} ({what})")); }
    }
}

/// How the disk is. One that is failing is no place to go on writing.
fn health(path: &str) -> Result<String> {
    // Its exit code has a bit for each thing it found: what it says counts.
    let out = Command::new("smartctl").args(["--json", "--health", "--attributes", path]).stdin(Stdio::null()).output()?;
    judge(&serde_json::from_slice(&out.stdout).unwrap_or_default())
}

fn judge(said: &Value) -> Result<String> {
    let passed = said["smart_status"]["passed"].as_bool();
    let log = &said["nvme_smart_health_information_log"];
    let number = |name: &str| log[name].as_u64().unwrap_or(0);
    let attribute = |id: u64| said["ata_smart_attributes"]["table"].as_array().into_iter().flatten().find(|line| line["id"] == id).and_then(|line| line["raw"]["value"].as_u64()).unwrap_or(0);
    if passed == Some(false) || number("critical_warning") != 0 { return fail("The disk says that it is failing. Copy your files to another one now, and do not go on with this.") }
    let lost = number("media_errors") + attribute(197) + attribute(198);
    if lost > 0 { return fail(format!("The disk has {lost} places that it can no longer read. Copy your files to another one, and do not go on with this.")) }
    Ok(match passed {
        None => "It does not say".into(),
        Some(_) if log.is_object() => format!("Good, {}% of its life used", number("percentage_used")),
        Some(_) => "Good".into(),
    })
}

/// The networks as NetworkManager writes them, each with the name of its file. Ubuntu keeps them for netplan, whose
/// own tool there turns them into these, closed in with nothing but its own files to read.
pub fn connections(root: &Path) -> Result<Vec<(String, String)>> {
    let work = tempfile::Builder::new().prefix("varco-networks").tempdir_in("/run")?;
    let run = work.path().join("run");
    fs::create_dir(&run)?;
    if fs::read_dir(root.join("etc/netplan")).is_ok_and(|mut files| files.next().is_some()) && root.join("usr/libexec/netplan/generate").exists() {
        let out = Command::new("bwrap").args(["--unshare-all", "--die-with-parent", "--clearenv", "--ro-bind"]).arg(root).arg("/").arg("--bind").arg(&run)
            .args(["/run", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "/usr/libexec/netplan/generate"]).stdin(Stdio::null()).output()?;
        if !out.status.success() { eprintln!("The networks of netplan: {}", String::from_utf8_lossy(&out.stderr).trim()); }
    }
    let mut all = Vec::new();
    for folder in [root.join("etc/NetworkManager/system-connections"), run.join("NetworkManager/system-connections")] {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().trim_end_matches(".nmconnection").to_owned();
            if !file.file_type()?.is_file() { continue }
            let text = fs::read_to_string(file.path())?;
            if !value(&text, "id").is_empty() && !all.iter().any(|(_, had): &(String, String)| value(had, "uuid") == value(&text, "uuid")) { all.push((format!("{name}.nmconnection"), text)); }
        }
    }
    all.sort();
    Ok(all)
}

/// What the firmware starts of it: the first of its list on this partition, or else what has its name there.
fn loader(esp: &Path, id: &str, own: &str) -> String {
    let listed = said("efibootmgr", &["--verbose"]).unwrap_or_default();
    from_firmware(&listed, id).into_iter().chain([own, "ubuntu", "neon", "debian"].iter().flat_map(|name| ["shimx64.efi", "grubx64.efi"].map(|file| format!("/EFI/{name}/{file}"))))
        .find(|path| esp.join(path.trim_start_matches('/')).is_file()).unwrap_or_default()
}

/// The programs on the partition with this id, in the order the firmware tries them.
fn from_firmware(listed: &str, id: &str) -> Vec<String> {
    let order = listed.lines().find_map(|line| line.strip_prefix("BootOrder:")).unwrap_or_default();
    order.split(',').filter_map(|number| {
        let line = listed.lines().find(|line| line.strip_prefix("Boot").is_some_and(|rest| rest.starts_with(number.trim())))?;
        if !line.to_lowercase().contains(&id.to_lowercase()) { return None }
        let from = line.to_uppercase().rfind(r"\EFI\")?;
        let path = &line[from..from + line[from..].to_lowercase().find(".efi")? + 4];
        let path = path.replace('\\', "/");
        (!path.to_lowercase().starts_with("/efi/systemd") && !path.to_lowercase().starts_with("/efi/boot")).then_some(path)
    }).collect()
}

/// The programs that only the old system knows, by the names of their menu entries.
pub fn programs(root: &Path) -> Vec<String> {
    let mut all: Vec<_> = ["usr/share/applications", "usr/local/share/applications", "var/lib/snapd/desktop/applications", "var/lib/flatpak/exports/share/applications"].iter()
        .flat_map(|folder| fs::read_dir(root.join(folder)).into_iter().flatten().flatten()).map(|file| file.file_name().to_string_lossy().into_owned()).filter(|name| name.ends_with(".desktop")).collect();
    all.sort();
    all.dedup();
    all
}

/// What of its /etc and /var goes over: the networks, the devices paired with Bluetooth, the printers, the language.
pub fn bring(root: &Path, linux: &Linux, target: &Path) -> Result<()> {
    let etc = target.join("etc");
    let folder = etc.join("NetworkManager/system-connections");
    fs::create_dir_all(&folder)?;
    for (name, text) in connections(root)? { secret(&folder.join(name), text.as_bytes())?; }
    // Ubuntu has the printers in a package of its own kind. Some old ones are sent a firmware that only their maker gives.
    for (from, to) in [
        ("var/lib/bluetooth", "var/lib/bluetooth"),
        ("var/snap/cups/common/etc/cups/printers.conf", "etc/cups/printers.conf"), ("var/snap/cups/common/etc/cups/ppd", "etc/cups/ppd"),
        ("etc/cups/printers.conf", "etc/cups/printers.conf"), ("etc/cups/ppd", "etc/cups/ppd"),
        ("usr/share/foo2zjs/firmware", "var/lib/varco/printer-firmware"), ("usr/lib/firmware/hp", "var/lib/varco/printer-firmware"),
    ] {
        let (from, to) = (root.join(from), target.join(to));
        if from.symlink_metadata().is_err() { continue }
        fs::create_dir_all(to.parent().ok_or("a folder")?)?;
        said("cp", &["-a", "-T", &from.to_string_lossy(), &to.to_string_lossy()])?;
    }
    // The groups have other numbers here.
    if etc.join("cups").is_dir() { let _ = said("chroot", &[&target.to_string_lossy(), "chown", "-R", "root:lp", "/etc/cups"]); }
    if linux.host.len() < 64 && !linux.host.is_empty() && linux.host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')) { fs::write(etc.join("hostname"), format!("{}\n", linux.host))?; }
    if !linux.language.is_empty() && linux.language.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '@')) {
        fs::write(etc.join("locale.conf"), format!("LANG={}\n", linux.language))?;
        let old = etc.join("default/locale");
        if old.symlink_metadata().is_err() { fs::create_dir_all(etc.join("default"))?; symlink("../locale.conf", old)?; }
    }
    Ok(())
}

pub fn secret(path: &Path, data: &[u8]) -> Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(data)?;
    Ok(file.sync_all()?)
}

/// The line of the person's password in the old system, as it is kept there: it is not their password.
pub fn kept_password(root: &Path, account: &str) -> Option<String> {
    text(root, "etc/shadow").lines().find_map(|line| line.strip_prefix(account)?.strip_prefix(':')?.split(':').next().map(str::to_owned)).filter(|secret| secret.starts_with('$'))
}

/// The groups of people that the person was in, and their numbers: files may be shared with them.
pub fn groups(root: &Path, account: &str) -> Vec<(String, u32)> {
    text(root, "etc/group").lines().filter_map(|line| {
        let fields: Vec<_> = line.split(':').collect();
        let [name, _, number, members] = fields[..] else { return None };
        let number: u32 = number.parse().ok()?;
        ((1000..60000).contains(&number) && members.split(',').any(|member| member == account)).then(|| (name.to_owned(), number))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_clean_file_system_is_opened() {
        let head = |state: &str, features: &str, more: &str| format!("Filesystem features:      has_journal ext_attr {features}extent\nFilesystem state:         {state}\n{more}");
        assert_eq!(unclean(&head("clean", "", "")), None);
        assert!(unclean(&head("not clean", "", "")).is_some() && unclean(&head("clean with errors", "", "")).is_some() && unclean("").is_some());
        assert!(unclean(&head("clean", "needs_recovery ", "")).is_some() && unclean(&head("clean", "", "FS Error count:           3\n")).is_some());
    }

    #[test]
    fn a_layout_that_is_not_known_is_refused() {
        let part = |number, kind: &str, holds: &str| Part { number, kind: kind.into(), holds: holds.into(), ..Default::default() };
        let data = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
        let check = |table: &str, parts: Vec<Part>| {
            let disk = Disk { table: Some(table.into()), parts, ..Default::default() };
            layout(&disk, &disk.parts.iter().filter(|part| !matches!(part.holds.as_str(), "vfat" | "swap" | "ntfs" | "")).collect::<Vec<_>>())
        };
        let start = || part(1, START_KIND, "vfat");
        assert_eq!(check("gpt", vec![start(), part(2, data, "ext4")]), None);
        assert_eq!(check("gpt", vec![start(), part(2, data, "ext4"), part(3, data, "swap")]), None);
        for no in [
            vec![start(), part(2, data, "btrfs")], vec![start(), part(2, data, "crypto_LUKS")], vec![start(), part(2, data, "LVM2_member")],
            vec![start(), part(2, data, "ext4"), part(3, data, "ext4")], vec![start(), part(2, data, "ext4"), part(3, data, "ntfs")],
            vec![start(), part(2, data, "ext4"), part(3, data, "")], vec![part(2, data, "ext4")], vec![start(), part(3, START_KIND, "vfat"), part(2, data, "ext4")],
        ] { assert!(check("gpt", no.clone()).is_some(), "{no:?}"); }
        assert!(check("dos", vec![start(), part(2, data, "ext4")]).is_some());
    }

    #[test]
    fn the_person_is_who_administers_it() {
        let accounts = "root:x:0:0::/root:/bin/bash\nguest:x:1000:1000::/home/guest:/bin/bash\nzoe:x:1001:1001:Zoe Vale,,,:/home/zoe:/bin/zsh\nsvc:x:1002:1002::/home/svc:/usr/sbin/nologin\nfar:x:1003:1003::/srv/far:/bin/bash\n";
        let people = people(accounts, "sudo:x:27:zoe\n", "guest:!:1::::::\nzoe:$y$j9T$abc:1::::::\n");
        assert_eq!(people.iter().map(|person| (person.account.as_str(), person.name.as_str(), person.number, person.has_password)).collect::<Vec<_>>(), [("zoe", "Zoe Vale", 1001, true), ("guest", "guest", 1000, false)]);
    }

    #[test]
    fn a_home_that_is_elsewhere_is_refused_and_other_disks_are_told() {
        let mut linux = Linux { person: Person { home: "/home/zoe".into(), ..Default::default() }, ..Default::default() };
        elsewhere("# a comment\nUUID=1 / ext4 defaults 0 1\nUUID=2 /boot/efi vfat umask=0077 0 1\n/swapfile none swap sw 0 0\nUUID=3 /mnt/music ext4 defaults 0 2\n", &mut linux);
        assert_eq!((linux.refused.clone(), linux.mounts.clone()), (None, vec!["/mnt/music (UUID=3)".to_owned()]));
        elsewhere("UUID=4 /home ext4 defaults 0 2\n", &mut linux);
        assert!(linux.refused.is_some());
    }

    #[test]
    fn a_disk_that_fails_is_refused() {
        assert_eq!(judge(&json!({})).unwrap(), "It does not say");
        assert_eq!(judge(&json!({ "smart_status": { "passed": true }, "nvme_smart_health_information_log": { "critical_warning": 0, "media_errors": 0, "percentage_used": 7 } })).unwrap(), "Good, 7% of its life used");
        assert!(judge(&json!({ "smart_status": { "passed": false } })).is_err());
        assert!(judge(&json!({ "smart_status": { "passed": true }, "nvme_smart_health_information_log": { "critical_warning": 0, "media_errors": 2 } })).is_err());
        assert!(judge(&json!({ "smart_status": { "passed": true }, "ata_smart_attributes": { "table": [{ "id": 197, "raw": { "value": 8 } }] } })).is_err());
    }

    #[test]
    fn how_it_starts_as_the_firmware_says_it() {
        let id = "b2b1a0c4-0000-4000-8000-000000000001";
        let listed = format!("BootCurrent: 0003\nBootOrder: 0003,0001,0002\nBoot0001* neon\tHD(1,GPT,{id},0x800,0x96000)/File(\\EFI\\neon\\shimx64.efi)\nBoot0002* ubuntu\tHD(1,GPT,{id},0x800,0x96000)/\\EFI\\ubuntu\\grubx64.efi\nBoot0003* UEFI stick\tHD(1,GPT,00000000-0000-4000-8000-000000000009,0x800,0x1000)/\\EFI\\BOOT\\BOOTX64.EFI\n");
        assert_eq!(from_firmware(&listed, id), ["/EFI/neon/shimx64.efi", "/EFI/ubuntu/grubx64.efi"]);
        assert!(from_firmware(&listed, "00000000-0000-4000-8000-000000000008").is_empty());
    }

    #[test]
    fn the_files_of_shells_are_read() {
        assert_eq!(value("XKBMODEL=\"pc105\"\n XKBLAYOUT='it,us'\n", "XKBLAYOUT"), "it,us");
        assert_eq!(value("PRETTY_NAME=\"KDE neon 6.2\"", "PRETTY_NAME"), "KDE neon 6.2");
        assert_eq!(value("", "LANG"), "");
    }
}

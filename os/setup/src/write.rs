//! Writes the system to the space that was chosen. Every step goes to new partitions only, and their names say that
//! they are not finished until all of them are. Cut short at any point, the disk starts what it started before.
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::{fd::AsRawFd, unix::fs::symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use sha2::{Digest, Sha256};

use crate::{Choice, Replace, Result, State, disks::{self, said}, fail, leave, old::{self, by_id}, plan::{self, Disk, Linux, Person, Piece}, talk, wrong};

const MEDIUM: &str = "/run/varco-setup-medium";
const TARGET: &str = "/run/varco-setup-target";
/// The file system with the person's files, as it is, and the partition of the start.
const FILES: &str = "/run/varco-setup-files";
const START: &str = "/run/varco-setup-start";
const LOCKED: &str = "varco-setup-files";

/// Says where it is, and stops where the person asked to.
struct Progress(State);

impl Progress {
    fn say(&mut self, step: &str, part: f32) -> Result<()> {
        if talk("stop").exists() { return fail("Stopped. Nothing that was on the disk has changed.") }
        if self.0.step != step { eprintln!("{step}"); }
        (self.0.step, self.0.part) = (step.into(), part);
        Ok(leave("state", &self.0)?)
    }
}

/// Runs a command with something to read, which may be a secret: it is never on a command line.
fn tell(program: &str, args: &[&str], input: &[u8]) -> Result<String> {
    let mut child = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|error| format!("{program}: {error}"))?;
    child.stdin.take().ok_or("no input")?.write_all(input)?;
    let out = child.wait_with_output()?;
    if out.status.success() { return Ok(String::from_utf8_lossy(&out.stdout).into_owned()) }
    fail(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
}

fn new_id() -> io::Result<String> { Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")?.trim().to_uppercase()) }

/// The lines sfdisk reads for the new partitions.
fn script(pieces: &[Piece], ids: &[String], sector: u64) -> String {
    pieces.iter().zip(ids).map(|(piece, id)| format!("start={}, size={}, type={}, uuid={id}, name=\"{}\"\n", piece.start / sector, piece.size / sector, piece.kind, piece.name)).collect()
}

/// The disks as they are now, and among them the one that was chosen, if nothing about it changed meanwhile.
fn chosen(choice: &Choice) -> Result<Disk> {
    let all = disks::all()?;
    if let Some(disk) = all.iter().find(|disk| disk.installed()) { return fail(format!("Varco OS is already on {} ({}).", disk.name, disk.path)) }
    let Some(disk) = all.into_iter().find(|disk| disk.path == choice.disk) else { return fail("The disk is no longer there.") };
    if disk.mark() != choice.seen { return fail("The disk changed after you chose it. Look at it again.") }
    Ok(disk)
}

fn settle(disk: &str) {
    // The kernel reads the table again when sfdisk ends; this is for a disk where something else was in use.
    let _ = said("partx", &["--update", disk]);
    let _ = said("udevadm", &["settle", "--timeout=30"]);
}

pub fn install(choice: &Choice) -> Result<State> {
    let mut progress = Progress(State::default());
    if let Some(why) = wrong(choice) { return fail(why) }
    if !Path::new("/sys/firmware/efi").exists() { return fail("This computer did not start with UEFI, which Varco OS needs. Look for it in the settings of the firmware.") }
    progress.say("Looking at the disk", 0.)?;
    let disk = chosen(choice)?;
    let room = disk.room()?;
    let medium = Medium::open()?;
    let ids = [new_id()?, new_id()?];
    let result = write(choice, &disk, &plan::pieces(room), &ids, &medium, &mut progress);
    unmount();
    if result.is_err() {
        // Only the partitions made here, by their ids.
        if let Err(error) = take_away(&disk.path, &ids) { eprintln!("What was begun is still on the disk: {error}"); }
    }
    result?;
    progress.0.done = true;
    progress.0.part = 1.;
    Ok(progress.0)
}

fn take_away(disk: &str, ids: &[String]) -> Result<()> {
    let now = disks::all()?.into_iter().find(|now| now.path == disk).ok_or("the disk is gone")?;
    let numbers: Vec<_> = now.parts.iter().filter(|part| ids.iter().any(|id| id.eq_ignore_ascii_case(&part.id))).map(|part| part.number.to_string()).collect();
    if numbers.is_empty() { return Ok(()) }
    let mut args = vec!["--quiet", "--no-reread", "--wipe", "never", "--delete", disk];
    args.extend(numbers.iter().map(String::as_str));
    said("sfdisk", &args)?;
    settle(disk);
    Ok(())
}

fn write(choice: &Choice, disk: &Disk, pieces: &[Piece; 2], ids: &[String; 2], medium: &Medium, progress: &mut Progress) -> Result<()> {
    progress.say("Making room", 0.01)?;
    partitions(disk, pieces, ids)?;
    let [start, files] = [0, 1].map(|i| by_id(&ids[i]));

    progress.say("Preparing the place for your files", 0.02)?;
    let mut inside = files.clone();
    let device = files.to_str().ok_or("a path")?;
    if choice.encrypt {
        let key = choice.password.as_bytes();
        tell("cryptsetup", &["luksFormat", "--type", "luks2", "--batch-mode", "--label", "varco-locked", "--key-file", "-", device], key)?;
        tell("cryptsetup", &["open", "--key-file", "-", device, LOCKED], key)?;
        inside = Path::new("/dev/mapper").join(LOCKED);
        let out = Command::new("systemd-cryptenroll").args(["--recovery-key", device]).env("PASSWORD", &choice.password).stdin(Stdio::null()).stderr(Stdio::piped()).output()?;
        if !out.status.success() { return fail(format!("systemd-cryptenroll: {}", String::from_utf8_lossy(&out.stderr).trim())) }
        progress.0.recovery = Some(String::from_utf8(out.stdout)?.trim().to_owned());
    }
    said("mkfs.ext4", &["-q", "-F", "-m", "1", "-L", "varco-data", inside.to_str().ok_or("a path")?])?;

    mount(&inside, "ext4", "noatime", FILES)?;
    fs::create_dir(Path::new(FILES).join("home"))?;
    system(medium, progress, |target| {
        account(choice)?;
        zone(target, &choice.zone)?;
        keyboard(target, &choice.keyboard, "")?;
        // Settings shows the same one.
        let person = Person { account: choice.account.clone(), number: 1000, group: 1000, home: format!("/home/{}", choice.account), ..Default::default() };
        prefer(&person, &choice.keyboard)
    })?;

    progress.say("Writing the start", 0.94)?;
    said("mkfs.vfat", &["-F", "32", "-n", "VARCO", start.to_str().ok_or("a path")?])?;
    mount(&start, "vfat", "umask=0077", START)?;
    let boot = Path::new(START);
    let loader = medium.copy_start(boot, &machine(&choice.keyboard, "", &ids[1], &ids[0])?)?;
    fs::create_dir_all(boot.join("EFI/BOOT"))?;
    put(&boot.join("EFI/BOOT/BOOTX64.EFI"), &loader)?;
    unmount();
    // No stop from here on: a few names, and the system is there.
    said("sync", &[])?;
    let number = |id: &String| -> Result<String> {
        let now = disks::all()?.into_iter().find(|now| now.path == disk.path).ok_or("the disk is gone")?;
        Ok(now.parts.iter().find(|part| part.id.eq_ignore_ascii_case(id)).ok_or("a partition is gone")?.number.to_string())
    };
    for (id, name) in ids.iter().zip(["varco-start", "varco-data"]) { said("sfdisk", &["--quiet", "--no-reread", "--part-label", &disk.path, &number(id)?, name])?; }
    settle(&disk.path);
    untouched(disk, ids)?;
    if let Err(error) = firmware(&disk.path, &number(&ids[0])?) {
        eprintln!("The firmware did not take the new system: {error}");
        progress.0.note = Some("The computer's firmware did not take Varco OS into its list. Choose the disk in the start menu of the computer.".into());
    }
    Ok(())
}

/// Adds the partitions, where the first thing to go is what a cut installation left.
fn partitions(disk: &Disk, pieces: &[Piece], ids: &[String]) -> Result<()> {
    let left: Vec<_> = disk.leftovers().iter().map(|part| part.number.to_string()).collect();
    if !left.is_empty() {
        let mut args = vec!["--quiet", "--no-reread", "--wipe", "never", "--delete", &disk.path];
        args.extend(left.iter().map(String::as_str));
        said("sfdisk", &args)?;
    }
    let lines = script(pieces, ids, disk.sector);
    // A new table only where there is no mark of anybody: `blank` looked for it.
    let (input, more): (String, &[&str]) = if disk.blank() { (format!("label: gpt\n{lines}"), &[]) } else { (lines, &["--append"]) };
    let mut args = vec!["--quiet", "--no-reread", "--wipe", "never", "--wipe-partitions", "always"];
    args.extend(more);
    args.push(&disk.path);
    tell("sfdisk", &args, input.as_bytes())?;
    settle(&disk.path);
    untouched(disk, ids)?;
    for id in ids { if !by_id(id).exists() { return fail("The new partitions did not appear.") } }
    Ok(())
}

/// Every partition of others is where it was.
fn untouched(before: &Disk, ids: &[String]) -> Result<()> {
    let now = disks::all()?.into_iter().find(|now| now.path == before.path).ok_or("the disk is gone")?;
    let place = |part: &plan::Part| (part.number, part.start, part.size, part.kind.clone(), part.id.clone(), part.name.clone());
    let ours = |part: &&plan::Part| ids.iter().any(|id| id.eq_ignore_ascii_case(&part.id));
    let (was, is): (Vec<_>, Vec<_>) = (before.others().into_iter().map(place).collect(), now.parts.iter().filter(|part| !ours(part)).map(place).collect());
    if was == is { Ok(()) } else { fail("The table of the disk is not as it should be. Do not go on: the other partitions may have moved.") }
}

fn mount(what: &Path, kind: &str, options: &str, at: &str) -> Result<()> {
    fs::create_dir_all(at)?;
    said("mount", &["-t", kind, "-o", options, &what.to_string_lossy(), at])?;
    Ok(())
}

/// Writes the system in a folder of its own on the file system at `FILES`, and lets `fill` write in it as it will be
/// when it runs. The folder has its name only once all of it is there.
fn system(medium: &Medium, progress: &mut Progress, fill: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let files = Path::new(FILES);
    let fresh = files.join("varco.new");
    fs::create_dir(&fresh)?;
    for (name, mode) in [("", 0o755), ("system", 0o755), ("var", 0o755), ("root", 0o700), ("etc", 0o755), ("etc-work", 0o755)] {
        let folder = fresh.join(name);
        fs::create_dir_all(&folder)?;
        fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    }
    let file = fresh.join("system").join(format!("varco-os_{}.squashfs", medium.version));
    medium.copy_system(&file, |part| progress.say("Copying the system", 0.03 + part * 0.82))?;
    // Nobody else gets the room of the next version: an update takes this away first.
    said("fallocate", &["--length", &(file.metadata()?.len() / 4 * 5).to_string(), &fresh.join("room").to_string_lossy()])?;

    progress.say("Writing your account", 0.88)?;
    let target = Path::new(TARGET);
    let text = |path: &Path| path.to_string_lossy().into_owned();
    mount(&file, "squashfs", "ro,loop", TARGET)?;
    // As os/initrd/usr/lib/varco/data puts them together at each start.
    for (from, to) in [(files.join("home"), "home"), (fresh.join("var"), "var"), (fresh.join("root"), "root")] { said("mount", &["--bind", &text(&from), &text(&target.join(to))])?; }
    let etc = format!("lowerdir={TARGET}/etc,upperdir={0}/etc,workdir={0}/etc-work,index=off,metacopy=off,redirect_dir=off", text(&fresh));
    said("mount", &["-t", "overlay", "-o", &etc, "varco-etc", &text(&target.join("etc"))])?;
    let done = fill(target);
    unmount_target();
    done?;
    said("sync", &[])?;
    fs::rename(&fresh, files.join("varco"))?;
    said("sync", &[])?;
    Ok(())
}

fn leave_mount(path: &Path) {
    if said("mountpoint", &["--quiet", &path.to_string_lossy()]).is_ok() && let Err(error) = said("umount", &[&path.to_string_lossy()]) { eprintln!("{error}"); }
}

fn unmount_target() { for name in ["etc", "root", "var", "home", ""] { leave_mount(&Path::new(TARGET).join(name)); } }

/// What is mounted for the writing, the last one first. A second call finds nothing.
fn unmount() {
    unmount_target();
    for path in [START, FILES] { leave_mount(Path::new(path)); }
    if Path::new("/dev/mapper").join(LOCKED).exists() && let Err(error) = said("cryptsetup", &["close", LOCKED]) { eprintln!("{error}"); }
}

/// Reads all of the file system, and writes nothing. 
pub fn check(part: &str) -> Result<()> {
    let out = Command::new("e2fsck").args(["-f", "-n"]).arg(by_id(part)).env("LC_ALL", "C").stdin(Stdio::null()).output()?;
    if out.status.success() { return Ok(()) }
    eprintln!("{}", String::from_utf8_lossy(&out.stdout));
    fail("The file system has damage. Nothing was changed. Start the system that is there and have it repaired first, with a copy of your files at hand.")
}

/// Puts Varco OS beside the Linux that is there, on its file system, and makes the computer start it.
pub fn replace(choice: &Replace) -> Result<State> {
    let mut progress = Progress(State::default());
    progress.say("Looking at the disk", 0.)?;
    let medium = Medium::open()?;
    let (system, start) = medium.sizes()?;
    let Some(disk) = disks::all()?.into_iter().find(|disk| disk.path == choice.disk) else { return fail("The disk is no longer there.") };
    let linux = old::on(&disk, system, start).ok_or("The system that was there is gone.")?;
    if let Some(why) = linux.refused { return fail(why) }
    if linux.mark() != choice.seen { return fail("The system that is there changed after you chose it. Look at it again.") }
    let result = beside(choice, &disk, &linux, &medium, &mut progress);
    if result.is_err() && let Err(error) = forget() { eprintln!("What was begun is still on the disk: {error}"); }
    unmount();
    result?;
    (progress.0.done, progress.0.part) = (true, 1.);
    Ok(progress.0)
}

/// Takes away what was written here and never started. All of it is ours, by its place.
fn forget() -> Result<()> {
    unmount_target();
    let (files, boot) = (Path::new(FILES), Path::new(START));
    if files.join("varco/started").exists() { return fail("Varco OS is on it already.") }
    for folder in ["varco", "varco.new"] { remove(&files.join(folder))?; }
    // Ours is made first and goes last: without it the rest is somebody else's.
    if boot.join("varco").exists() { for folder in ["EFI/systemd", "loader", "varco"] { remove(&boot.join(folder))?; } }
    said("sync", &[])?;
    Ok(())
}

pub fn remove(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        Ok(info) if info.is_dir() => Ok(fs::remove_dir_all(path)?),
        Ok(_) => Ok(fs::remove_file(path)?),
    }
}

fn beside(choice: &Replace, disk: &Disk, linux: &Linux, medium: &Medium, progress: &mut Progress) -> Result<()> {
    mount(&by_id(&linux.part), "ext4", "noatime", FILES)?;
    mount(&by_id(&linux.start), "vfat", "umask=0077", START)?;
    let (files, boot) = (Path::new(FILES), Path::new(START));
    // A cut one left files only: the computer went on starting the old system.
    forget()?;
    if old::free(files)? < linux.needs { return fail("The disk has less room than before. Look at it again.") }
    let (layout, variant) = keys(linux);
    system(medium, progress, |target| {
        taken_over(linux, choice, files)?;
        zone(target, if linux.zone.is_empty() { &choice.zone } else { &linux.zone })?;
        keyboard(target, &layout, &variant)?;
        old::bring(files, linux, target)?;
        put(&files.join("varco.new/before.json"), &serde_json::to_vec_pretty(linux)?)
    })?;
    // For the first session, which offers the programs of the old one.
    as_person(&linux.person, ".local/state/varco", "moved", old::programs(files).join("\n").as_bytes())?;
    if variant.is_empty() && varco_keyboard(&layout) { prefer(&linux.person, &layout)?; }

    progress.say("Writing the start", 0.94)?;
    medium.copy_start(boot, &machine(&layout, &variant, &linux.part, &linux.start)?)?;
    // In the boot menu after ours: the space bar shows it.
    put(&boot.join("loader/entries/varco-before.conf"), format!("title {}\nsort-key zz\nefi {}\n", linux.name.replace(['\n', '\r'], " "), linux.loader).as_bytes())?;
    said("sync", &[])?;
    let number = disk.parts.iter().find(|part| part.id.eq_ignore_ascii_case(&linux.start)).ok_or("a partition is gone")?.number;
    progress.say("Telling the firmware", 0.98)?;
    // The last step, and the one that counts: until here the computer starts the old system.
    firmware(&disk.path, &number.to_string()).map_err(|error| format!("The computer's firmware did not take Varco OS into its list, so nothing was changed. {error}"))?;
    Ok(())
}

/// The layouts of the old system, if their names are ones that can be written in a file of settings.
fn keys(linux: &Linux) -> (String, String) {
    let good = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '-' | '_'));
    if linux.keyboard.is_empty() || !good(&linux.keyboard) || !good(&linux.variant) { return ("us".into(), String::new()) }
    (linux.keyboard.clone(), if linux.variant.chars().all(|c| c == ',') { String::new() } else { linux.variant.clone() })
}

fn varco_keyboard(layout: &str) -> bool { layout.len() == 2 }

/// The account as it was: name, number, groups, home and password.
fn taken_over(linux: &Linux, choice: &Replace, files: &Path) -> Result<()> {
    let person = &linux.person;
    let (number, group) = (person.number.to_string(), person.group.to_string());
    let shell = if Path::new(TARGET).join(person.shell.trim_start_matches('/')).exists() { person.shell.as_str() } else { "/bin/bash" };
    let has = |id: &str| said("chroot", &[TARGET, "getent", "group", id]).is_ok();
    if !has(&group) { said("chroot", &[TARGET, "groupadd", "--gid", &group, &person.account])?; }
    said("chroot", &[TARGET, "useradd", "--badname", "--uid", &number, "--gid", &group, "--no-create-home", "--home-dir", &person.home, "--shell", shell, "--comment", &person.name, "--groups", GROUPS, &person.account])?;
    for (name, number) in old::groups(files, &person.account) {
        if !has(&number.to_string()) && !has(&name) { said("chroot", &[TARGET, "groupadd", "--gid", &number.to_string(), &name])?; }
        if has(&name) { said("chroot", &[TARGET, "usermod", "--append", "--groups", &name, &person.account])?; }
    }
    match (old::kept_password(files, &person.account), &choice.password) {
        // As it was kept there: nobody has to know it.
        (Some(kept), _) => tell("chroot", &[TARGET, "chpasswd", "--encrypted"], format!("{}:{kept}\n", person.account).as_bytes())?,
        (None, Some(new)) if new.chars().count() >= 6 && !new.chars().any(char::is_control) => tell("chroot", &[TARGET, "chpasswd", "--crypt-method", "YESCRYPT"], format!("{}:{new}\n", person.account).as_bytes())?,
        _ => return fail("The account has no password. Choose one of six characters or more."),
    };
    Ok(())
}

/// Writes a file in the home of this person with their own rights, so a link there leads nowhere that they cannot go.
/// One that is there already stays.
fn as_person(person: &Person, folder: &str, name: &str, data: &[u8]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let folder = Path::new(FILES).join(person.home.trim_start_matches('/')).join(folder);
    let mut child = Command::new("/bin/sh").args(["-c", r#"umask 077; mkdir -p "$1" && if [ -e "$1/$2" ]; then cat > /dev/null; else cat > "$1/$2"; fi"#, "sh"]).arg(folder).arg(name)
        .uid(person.number).gid(person.group).stdin(Stdio::piped()).spawn()?;
    child.stdin.take().ok_or("no input")?.write_all(data)?;
    if child.wait()?.success() { Ok(()) } else { fail("A file could not be written in the home folder.") }
}

fn prefer(person: &Person, keyboard: &str) -> Result<()> {
    as_person(person, ".config/varco", "desktop.json", &serde_json::to_vec_pretty(&serde_json::json!({ "keyboard": keyboard }))?)
}

/// The groups of who administers the computer and uses what is attached to it.
const GROUPS: &str = "sudo,adm,cdrom,audio,video,plugdev,users,dialout";

fn account(choice: &Choice) -> Result<()> {
    said("chroot", &[TARGET, "useradd", "--uid", "1000", "--create-home", "--shell", "/bin/bash", "--comment", choice.name.trim(), "--groups", GROUPS, &choice.account])?;
    // Without the modules of PAM, which want more of a running system.
    tell("chroot", &[TARGET, "chpasswd", "--crypt-method", "YESCRYPT"], format!("{}:{}\n", choice.account, choice.password).as_bytes())?;
    Ok(())
}

fn zone(target: &Path, name: &str) -> Result<()> {
    let zone = Path::new("/usr/share/zoneinfo").join(name);
    if name.contains("..") || !zone.is_file() { return fail("There is no such time zone.") }
    let here = target.join("etc/localtime");
    remove(&here)?;
    symlink(&zone, here)?;
    Ok(fs::write(target.join("etc/timezone"), format!("{name}\n"))?)
}

/// For the login, for a session that chose no other, and for the programs that ask Debian's file.
fn keyboard(target: &Path, layout: &str, variant: &str) -> Result<()> {
    let etc = target.join("etc");
    fs::create_dir_all(etc.join("varco"))?;
    fs::write(etc.join("varco/keyboard.kdl"), format!("input {{ keyboard {{ xkb {{ layout \"{layout}\"; variant \"{variant}\"; }} }} }}\n"))?;
    fs::create_dir_all(etc.join("default"))?;
    Ok(fs::write(etc.join("default/keyboard"), format!("XKBMODEL=\"pc105\"\nXKBLAYOUT=\"{layout}\"\nXKBVARIANT=\"{variant}\"\n"))?)
}

/// What the first part of the start has to know of this computer: which disk, and the keyboard for the password of an
/// encrypted one. The boot menu gives this file to every version.
fn machine(layout: &str, variant: &str, disk: &str, start: &str) -> Result<Vec<u8>> {
    let first = |names: &str| names.split(',').next().unwrap_or_default().to_owned();
    let keys = said("ckbcomp", &["-layout", &first(layout), "-variant", &first(variant)])?;
    let id = |id: &str| format!("{}\n", id.to_lowercase());
    Ok(archive(&[("etc", None), ("etc/varco", None), ("etc/varco/disk", Some(id(disk).as_bytes())), ("etc/varco/start", Some(id(start).as_bytes())), ("etc/varco/keys.map", Some(keys.as_bytes()))]))
}

/// A cpio archive as the kernel reads it at the start.
fn archive(files: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
    let mut all = Vec::new();
    let mut add = |name: &str, mode: u32, data: &[u8], number: usize| {
        all.extend(format!("070701{number:08X}{mode:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}", 0, 0, 1, 0, data.len(), 0, 0, 0, 0, name.len() + 1, 0).bytes());
        for part in [[name.as_bytes(), &[0]].concat().as_slice(), data] {
            all.extend(part);
            while !all.len().is_multiple_of(4) { all.push(0); }
        }
    };
    for (i, (name, data)) in files.iter().enumerate() { add(name, if data.is_some() { 0o100644 } else { 0o040755 }, data.unwrap_or_default(), i + 1); }
    add("TRAILER!!!", 0, &[], 0);
    all
}

pub fn firmware(disk: &str, number: &str) -> Result<()> {
    // One that an earlier installation left would start nothing.
    for line in said("efibootmgr", &[])?.lines() {
        if let Some((id, rest)) = line.strip_prefix("Boot").and_then(|rest| rest.split_at_checked(4)) && id.chars().all(|c| c.is_ascii_hexdigit()) && rest.trim_start_matches(['*', ' ']).starts_with("Varco OS") {
            said("efibootmgr", &["--quiet", "--bootnum", id, "--delete-bootnum"])?;
        }
    }
    said("efibootmgr", &["--quiet", "--create", "--disk", disk, "--part", number, "--loader", r"\EFI\systemd\systemd-bootx64.efi", "--label", "Varco OS"])?;
    Ok(())
}

/// The stick, or whatever this session runs from.
pub struct Medium { version: String, system: PathBuf, files: serde_json::Value }

impl Medium {
    pub fn open() -> Result<Self> {
        fs::create_dir_all(MEDIUM)?;
        if said("mountpoint", &["--quiet", MEDIUM]).is_err() { said("mount", &["-t", "vfat", "-o", "ro", "/dev/disk/by-partlabel/varco-live-start", MEDIUM])?; }
        let about: serde_json::Value = serde_json::from_slice(&fs::read(Path::new(MEDIUM).join("varco/version.json"))?)?;
        let version = about["version"].as_str().ok_or("The disk you started from does not say its version.")?.to_owned();
        Ok(Self { system: Path::new("/dev/disk/by-partlabel").join(format!("varco-live_{version}")), files: about["files"].clone(), version })
    }

    /// What a version of the system takes, and two of their start.
    pub fn sizes(&self) -> Result<(u64, u64)> {
        let size = |end: &str| Ok::<_, Box<dyn std::error::Error>>(self.expected(&format!("varco-os_{}.{end}", self.version))?.0);
        // The next version may be a little larger, and the menu is there too.
        Ok((size("squashfs")?, 2 * (size("vmlinuz")? + size("initrd")?) / 10 * 11 + (2 << 20)))
    }

    fn expected(&self, name: &str) -> Result<(u64, String)> {
        let file = &self.files[name];
        Ok((file["size"].as_u64().ok_or("a size is missing")?, file["sha256"].as_str().ok_or("a sum is missing")?.to_owned()))
    }

    /// Byte for byte, and read again from the disk at the end.
    fn copy_system(&self, to: &Path, mut say: impl FnMut(f32) -> Result<()>) -> Result<()> {
        let (size, sum) = self.expected(&format!("varco-os_{}.squashfs", self.version))?;
        let mut target = File::options().read(true).write(true).create_new(true).open(to)?;
        let all = size as f32;
        let found = copied(&mut File::open(&self.system)?, Some(&mut target), size, |at| say(at as f32 / all * 0.7))?;
        if found != sum { return fail("The disk you started from is damaged: download it and write it again.") }
        target.sync_all()?;
        // What is still in memory does not say what is on the disk.
        // SAFETY: a call about an open file, without pointers.
        unsafe { libc::posix_fadvise(target.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        target.rewind()?;
        if copied(&mut target, None, size, |at| say(0.7 + at as f32 / all * 0.3))? != sum { return fail("The disk did not keep what was written. It may be failing.") }
        Ok(())
    }

    /// The boot menu and this version in it. It gives back the program that the firmware starts.
    fn copy_start(&self, boot: &Path, machine: &[u8]) -> Result<Vec<u8>> {
        for folder in ["varco", "EFI/systemd", "loader/entries"] { fs::create_dir_all(boot.join(folder))?; }
        put(&boot.join("varco/machine.cpio"), machine)?;
        for (end, to) in [("vmlinuz", "varco"), ("initrd", "varco"), ("conf", "loader/entries")] {
            let name = format!("varco-os_{}.{end}", self.version);
            let (_, sum) = self.expected(&name)?;
            let data = fs::read(Path::new(MEDIUM).join("varco").join(&name))?;
            if hex(&Sha256::digest(&data)) != sum { return fail("The disk you started from is damaged: download it and write it again.") }
            put(&boot.join(to).join(&name), &data)?;
        }
        put(&boot.join("loader/loader.conf"), b"timeout 0\neditor no\n")?;
        // Last: before it the partition starts nothing.
        let loader = fs::read("/usr/lib/systemd/boot/efi/systemd-bootx64.efi")?;
        put(&boot.join("EFI/systemd/systemd-bootx64.efi"), &loader)?;
        Ok(loader)
    }
}

impl Drop for Medium {
    fn drop(&mut self) { let _ = said("umount", &[MEDIUM]); }
}

fn put(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create(path)?;
    file.write_all(data)?;
    Ok(file.sync_all()?)
}

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() }

/// The sum of `size` bytes, written to `to` on the way.
fn copied(from: &mut impl Read, mut to: Option<&mut File>, size: u64, mut at: impl FnMut(u64) -> Result<()>) -> Result<String> {
    let (mut sum, mut left, mut buffer) = (Sha256::new(), size, vec![0; 4 << 20]);
    while left > 0 {
        let part = &mut buffer[..left.min(4 << 20) as usize];
        from.read_exact(part)?;
        sum.update(&*part);
        if let Some(to) = &mut to {
            to.write_all(part)?;
            // A slow disk is waited for here, a little at a time, and not at the end.
            if (size - left) % (64 << 20) == 0 { to.sync_data()?; }
        }
        left -= part.len() as u64;
        at(size - left)?;
    }
    Ok(hex(&sum.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::START_KIND;
    use crate::plan::{Room, pieces};

    #[test]
    fn sfdisk_reads_what_was_planned() {
        let pieces = pieces(Room { start: 1 << 30, size: plan::LEAST });
        let ids: Vec<_> = (0..2).map(|i| format!("0000000{i}-0000-4000-8000-000000000000")).collect();
        let text = script(&pieces, &ids, 4096);
        assert_eq!(text.lines().count(), 2);
        assert_eq!(text.lines().next().unwrap(), format!("start=262144, size=262144, type={START_KIND}, uuid={}, name=\"varco-unfinished-start\"", ids[0]));
    }

    #[test]
    fn the_sum_is_that_of_the_bytes_asked_for() {
        let data = vec![7; (4 << 20) + 5];
        assert_eq!(copied(&mut data.as_slice(), None, 3, |_| Ok(())).unwrap(), hex(&Sha256::digest([7, 7, 7])));
        assert_eq!(copied(&mut data.as_slice(), None, data.len() as u64, |_| Ok(())).unwrap(), hex(&Sha256::digest(&data)));
        assert!(copied(&mut data.as_slice(), None, data.len() as u64 + 1, |_| Ok(())).is_err());
        assert!(copied(&mut data.as_slice(), None, 9, |_| fail("stop")).is_err());
    }

    #[test]
    fn cpio_reads_the_archive() {
        let dir = std::env::temp_dir().join(format!("varco-setup-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let data = archive(&[("etc", None), ("etc/keys.map", Some(b"keycode 1 = a\n"))]);
        let Ok(mut cpio) = Command::new("cpio").args(["--extract", "--quiet"]).current_dir(&dir).stdin(Stdio::piped()).spawn() else { return };
        cpio.stdin.take().unwrap().write_all(&data).unwrap();
        assert!(cpio.wait().unwrap().success());
        assert_eq!(fs::read(dir.join("etc/keys.map")).unwrap(), b"keycode 1 = a\n");
        fs::remove_dir_all(dir).unwrap();
    }
}

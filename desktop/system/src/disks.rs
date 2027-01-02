//! Disks and sticks with files on them, through udisks2, which mounts them for who is at the computer.
use std::{collections::HashMap, ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};
use zbus::zvariant::{OwnedObjectPath, Value};

use crate::{Properties, Result, patient, proxy, system, take};

const SERVICE: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILES: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const PART: &str = "org.freedesktop.UDisks2.Partition";
/// The partition the computer starts from: nothing for a person is there.
const BOOT: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub name: String,
    pub bytes: u64,
    /// Where its files are. `None` until it is mounted.
    pub path: Option<PathBuf>,
    /// It can be taken away: a stick, a card, a disk on a cable.
    pub away: bool,
    block: OwnedObjectPath,
    drive: Option<OwnedObjectPath>,
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn size(bytes: u64) -> String {
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 999.5 && unit < 4 { value /= 1000.; unit += 1; }
    let unit = ["B", "KB", "MB", "GB", "TB"][unit];
    if value < 10. && unit == "TB" { format!("{value:.1} {unit}") } else { format!("{value:.0} {unit}") }
}

fn found(mut objects: Objects) -> Vec<Disk> {
    let drives: HashMap<_, _> = objects.iter_mut().filter_map(|(path, all)| {
        let mut drive = all.remove(DRIVE)?;
        let away = take::<bool>(&mut drive, "Removable").unwrap_or_default() || take::<String>(&mut drive, "ConnectionBus").is_some_and(|bus| ["usb", "sdio"].contains(&bus.as_str()));
        Some((path.clone(), away))
    }).collect();
    let mut disks: Vec<_> = objects.into_iter().filter_map(|(block, mut all)| {
        let mut files = all.remove(FILES)?;
        let mut about = all.remove(BLOCK)?;
        if take::<bool>(&mut about, "HintIgnore").unwrap_or_default() || take::<String>(&mut about, "IdUsage")? != "filesystem" { return None }
        if all.remove(PART).and_then(|mut part| take::<String>(&mut part, "Type")).is_some_and(|kind| kind == BOOT) { return None }
        let places: Vec<PathBuf> = take::<Vec<Vec<u8>>>(&mut files, "MountPoints").unwrap_or_default().into_iter()
            .map(|path| PathBuf::from(OsStr::from_bytes(path.strip_suffix(&[0]).unwrap_or(&path)))).collect();
        // What the system itself runs from is under Computer.
        let for_people = |path: &PathBuf| ["/media", "/run/media", "/mnt"].iter().any(|root| path.starts_with(root));
        if !places.is_empty() && !places.iter().any(for_people) { return None }
        let bytes = take::<u64>(&mut about, "Size").unwrap_or_default();
        let label = take::<String>(&mut about, "IdLabel").filter(|label| !label.trim().is_empty());
        let drive = take::<OwnedObjectPath>(&mut about, "Drive").filter(|drive| drives.contains_key(drive));
        Some(Disk {
            name: label.unwrap_or_else(|| format!("{} disk", size(bytes))), bytes, path: places.into_iter().find(for_people),
            away: drive.as_ref().is_some_and(|drive| drives[drive]), block, drive,
        })
    }).collect();
    disks.sort_by(|a, b| (!a.away, &a.name, a.block.as_str()).cmp(&(!b.away, &b.name, b.block.as_str())));
    disks
}

pub fn read() -> Vec<Disk> {
    let all = || -> Result<Objects> { Ok(proxy(&system()?, SERVICE, "/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())?) };
    all().map(found).unwrap_or_default()
}

impl Disk {
    /// Makes its files reachable. A disk inside the computer may want a password first.
    pub fn open(&self) -> Result<PathBuf> {
        if let Some(path) = &self.path { return Ok(path.clone()) }
        let none = HashMap::<&str, Value>::new();
        let path: String = proxy(&patient()?, SERVICE, &self.block, FILES)?.call("Mount", &(none,))?;
        Ok(path.into())
    }

    /// Writes what is left to write and lets it go: then it can be unplugged.
    pub fn eject(&self) -> Result<()> {
        let bus = patient()?;
        let none = HashMap::<&str, Value>::new;
        // All that is on the same stick, or it would still be in use.
        for disk in read().iter().filter(|disk| disk.path.is_some() && (disk.block == self.block || disk.drive.is_some() && disk.drive == self.drive)) {
            proxy(&bus, SERVICE, &disk.block, FILES)?.call::<_, _, ()>("Unmount", &(none(),))?;
        }
        let Some(drive) = self.drive.as_ref().filter(|_| self.away) else { return Ok(()) };
        let drive = proxy(&bus, SERVICE, drive, DRIVE)?;
        // A card reader stays, without the card.
        if drive.get_property("CanPowerOff").unwrap_or(false) { drive.call::<_, _, ()>("PowerOff", &(none(),))?; }
        else if drive.get_property("Ejectable").unwrap_or(false) { drive.call::<_, _, ()>("Eject", &(none(),))?; }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::OwnedValue;

    fn value<'a>(value: impl Into<Value<'a>>) -> OwnedValue { value.into().try_to_owned().unwrap() }

    #[test]
    fn sticks_first_and_nothing_of_the_system() {
        let path = |name: &str| OwnedObjectPath::try_from(format!("/org/freedesktop/UDisks2/{name}")).unwrap();
        let block = |name: &str, label: &str, usage: &str, drive: &str, mounted: &[&str]| {
            (path(name), HashMap::from([
                (BLOCK.to_owned(), HashMap::from([("IdUsage".to_owned(), value(usage)), ("IdLabel".to_owned(), value(label)), ("Size".to_owned(), value(1_000_204_886_016u64)), ("Drive".to_owned(), value(path(drive)))])),
                (FILES.to_owned(), HashMap::from([("MountPoints".to_owned(), value(mounted.iter().map(|path| [path.as_bytes(), b"\0"].concat()).collect::<Vec<_>>()))])),
            ]))
        };
        let drive = |name: &str, removable: bool| (path(name), HashMap::from([(DRIVE.to_owned(), HashMap::from([("Removable".to_owned(), value(removable))]))]));
        let mut boot = block("e", "EFI", "filesystem", "in", &[]);
        boot.1.insert(PART.to_owned(), HashMap::from([("Type".to_owned(), value(BOOT))]));
        let all = found(HashMap::from([
            drive("in", false), drive("out", true), boot,
            block("a", "", "filesystem", "in", &[]), block("b", "Holidays", "filesystem", "out", &["/media/me/Holidays"]),
            block("c", "root", "filesystem", "in", &["/"]), block("d", "", "other", "in", &[]),
        ]));
        assert_eq!(all.iter().map(|disk| (disk.name.as_str(), disk.away, disk.path.clone())).collect::<Vec<_>>(),
            [("Holidays", true, Some("/media/me/Holidays".into())), ("1.0 TB disk", false, None)]);
        assert_eq!((size(31_900_000_000), size(999_900_000)), ("32 GB".to_owned(), "1 GB".to_owned()));
    }
}

//! Where there is room for Varco OS, and how it is divided. Nothing here touches a disk.
use serde::{Deserialize, Serialize};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The start: the boot menu, and for each version the kernel and the first part of the start.
pub const START: u64 = GIB;
/// What a disk needs to be offered: the start, two versions of the system, and something for the person's files.
pub const LEAST: u64 = 20 * GIB;

pub const START_KIND: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
pub const FILES_KIND: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";

/// While they are written the partitions have these names. The last one to get its own is that of the files:
/// without it the system does not start, so a disk that has this one holds nothing of anybody.
pub const UNFINISHED: &str = "varco-unfinished";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub number: u32,
    /// In bytes.
    pub start: u64,
    pub size: u64,
    pub kind: String,
    pub id: String,
    pub name: String,
    /// The file system and its name, for the person.
    pub holds: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub path: String,
    pub name: String,
    pub serial: String,
    pub size: u64,
    pub sector: u64,
    pub usb: bool,
    pub read_only: bool,
    /// The one this session runs from.
    pub ours: bool,
    /// `gpt`, `dos`, or nothing.
    pub table: Option<String>,
    /// The first and the last byte that partitions may take, by the table.
    pub first: u64,
    pub last: u64,
    /// Marks of a file system, a volume group or the like, on the disk itself.
    pub marked: bool,
    pub parts: Vec<Part>,
    /// The Linux that Varco OS can take the place of.
    #[serde(default)]
    pub linux: Option<Linux>,
}

/// What is there and would go over to Varco OS. Nothing in it is secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linux {
    /// `KDE neon 6.2`.
    pub name: String,
    /// The id of its partition and of the one it starts from, and of the file system.
    pub part: String,
    pub start: String,
    pub id: String,
    /// How the firmware starts it, on the partition of the start: `/EFI/ubuntu/shimx64.efi`.
    pub loader: String,
    pub size: u64,
    pub free: u64,
    pub needs: u64,
    pub person: Person,
    /// Other accounts of people: their files stay, they get no account.
    pub others: Vec<String>,
    /// As xkeyboard-config names them, separated by commas.
    pub keyboard: String,
    pub variant: String,
    pub zone: String,
    pub host: String,
    pub language: String,
    /// The networks by name, and those whose password the old desktop kept for itself.
    pub networks: Vec<String>,
    pub asked_again: Vec<String>,
    /// Other disks that it opened by itself.
    pub mounts: Vec<String>,
    /// What the disk says of itself.
    pub health: String,
    /// Why it cannot be replaced, in words for the person.
    pub refused: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person { pub name: String, pub account: String, pub number: u32, pub group: u32, pub home: String, pub shell: String, pub has_password: bool }

impl Linux {
    /// Whether it is still what the person saw.
    pub fn mark(&self) -> String { format!("{}|{}|{}|{}|{}|{}|{}", self.part, self.start, self.id, self.size, self.name, self.person.account, self.person.number) }
}

/// What is left of the system before, seen from Varco OS.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    pub name: String,
    /// What the system's own folders take.
    pub own: u64,
    /// What lies outside the home folders and may be the person's: its place and what it takes.
    pub theirs: Vec<(String, u64)>,
    /// What it did to the start of the computer since.
    pub notice: Option<String>,
    /// It is being removed.
    pub leaving: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room { pub start: u64, pub size: u64 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece { pub name: &'static str, pub kind: &'static str, pub start: u64, pub size: u64 }

impl Disk {
    /// Changes whenever the table does.
    pub fn mark(&self) -> String {
        format!("{}|{}|{}|{:?}|{}|{}", self.path, self.serial, self.size, self.table, self.marked,
            self.parts.iter().map(|part| format!("{}:{}:{}:{}:{}", part.number, part.start, part.size, part.id, part.name)).collect::<Vec<_>>().join(","))
    }

    /// What an installation that was cut short left. Only where its files never got their name.
    pub fn leftovers(&self) -> Vec<&Part> {
        if !self.parts.iter().any(|part| part.name == format!("{UNFINISHED}-files")) || self.installed() { return Vec::new() }
        self.parts.iter().filter(|part| part.name.starts_with(UNFINISHED) || part.name == "varco-start").collect()
    }

    pub fn installed(&self) -> bool { self.parts.iter().any(|part| part.name == "varco-data") }

    /// What stays as it is.
    pub fn others(&self) -> Vec<&Part> {
        let left: Vec<_> = self.leftovers().iter().map(|part| part.number).collect();
        self.parts.iter().filter(|part| !left.contains(&part.number)).collect()
    }

    /// Whether the disk gets a table of its own: only one without any mark of anybody.
    pub fn blank(&self) -> bool { self.table.is_none() && !self.marked && self.parts.is_empty() }

    /// The largest space that nobody has, or why Varco OS cannot go on this disk.
    pub fn room(&self) -> Result<Room, String> {
        if self.ours { return Err("You started the computer from it".into()) }
        if self.read_only { return Err("It cannot be written".into()) }
        if self.installed() { return Err("Varco OS is on it already".into()) }
        let (first, last) = if self.blank() {
            // A table of its own: 1 MiB at both ends.
            (MIB, self.size.saturating_sub(MIB))
        } else {
            match self.table.as_deref() {
                Some("gpt") => (self.first, self.last + 1),
                Some(_) => return Err("Its table of partitions is of the old kind (MBR)".into()),
                None => return Err("It is used whole, without partitions".into()),
            }
        };
        let mut taken: Vec<_> = self.others().iter().map(|part| (part.start, part.start + part.size)).collect();
        taken.push((last, last));
        taken.sort();
        let (mut at, mut best) = (first, Room { start: 0, size: 0 });
        for (start, end) in taken {
            let from = at.next_multiple_of(MIB);
            let to = start.min(last) / MIB * MIB;
            if to > from && to - from > best.size { best = Room { start: from, size: to - from }; }
            at = at.max(end);
        }
        if best.size >= LEAST { return Ok(best) }
        Err(if self.size < LEAST { format!("It is too small: {} are needed", words(LEAST)) }
            else { format!("It has {} free in one piece, and {} are needed", words(best.size), words(LEAST)) })
    }
}

/// The two partitions, one after the other. All but the start is for the files, and the system is among them.
pub fn pieces(room: Room) -> [Piece; 2] {
    [
        Piece { name: "varco-unfinished-start", kind: START_KIND, start: room.start, size: START },
        Piece { name: "varco-unfinished-files", kind: FILES_KIND, start: room.start + START, size: room.size - START },
    ]
}

/// As the makers of disks count: 500 GB, not 466.
pub fn words(bytes: u64) -> String {
    let gigabytes = bytes as f64 / 1e9;
    if gigabytes >= 1000. { format!("{:.1} TB", gigabytes / 1000.) } else if gigabytes >= 10. { format!("{gigabytes:.0} GB") }
    else if gigabytes >= 1. { format!("{gigabytes:.1} GB") } else { format!("{:.0} MB", bytes as f64 / 1e6) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(number: u32, start: u64, size: u64, name: &str) -> Part {
        Part { number, start: start * GIB, size: size * GIB, name: name.into(), kind: FILES_KIND.into(), ..Default::default() }
    }

    fn disk(size: u64, parts: Vec<Part>) -> Disk {
        Disk { path: "/dev/vda".into(), size: size * GIB, sector: 512, table: Some("gpt".into()), first: MIB, last: size * GIB - MIB - 1, parts, ..Default::default() }
    }

    #[test]
    fn room_is_only_where_nobody_is() {
        let empty = Disk { table: None, ..disk(100, vec![]) };
        assert!(empty.blank());
        assert_eq!(empty.room(), Ok(Room { start: MIB, size: 100 * GIB - 2 * MIB }));
        // Another system in front, and one in the middle: the larger of two spaces.
        let beside = disk(500, vec![part(1, 1, 99, "other")]);
        assert_eq!(beside.room(), Ok(Room { start: 100 * GIB, size: 400 * GIB - MIB }));
        let between = disk(500, vec![part(2, 300, 200, "b"), part(1, 1, 99, "a")]);
        assert_eq!(between.room(), Ok(Room { start: 100 * GIB, size: 200 * GIB }));
        // Full, old, whole, read only, ours, too small.
        for no in [
            disk(500, vec![part(1, 1, 490, "other")]), Disk { table: Some("dos".into()), ..disk(500, vec![]) },
            Disk { table: None, marked: true, ..disk(500, vec![]) }, Disk { read_only: true, ..disk(500, vec![]) },
            Disk { ours: true, ..disk(500, vec![]) }, disk(10, vec![]), disk(500, vec![part(1, 1, 9, "varco-data")]),
        ] { assert!(no.room().is_err(), "{no:?}"); }
    }

    #[test]
    fn the_pieces_stay_in_the_room_and_touch_nobody() {
        for room in [Room { start: MIB, size: LEAST }, Room { start: 100 * GIB, size: 400 * GIB - MIB }] {
            let pieces = pieces(room);
            assert_eq!(pieces[0].start, room.start);
            assert_eq!(pieces[0].start + pieces[0].size, pieces[1].start);
            assert_eq!(pieces[1].start + pieces[1].size, room.start + room.size);
            assert!(pieces.iter().all(|piece| piece.start % MIB == 0));
        }
    }

    #[test]
    fn what_was_cut_short_is_room_again_and_what_is_finished_never_is() {
        let cut = disk(200, vec![part(1, 1, 99, "other"), part(2, 100, 1, "varco-start"), part(3, 101, 90, "varco-unfinished-files")]);
        assert_eq!(cut.leftovers().iter().map(|part| part.number).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(cut.others().len(), 1);
        assert_eq!(cut.room().unwrap().start, 100 * GIB);
        // With the files named the system may have started: nothing of it is taken.
        let mut whole = cut.clone();
        whole.parts[2].name = "varco-data".into();
        assert!(whole.leftovers().is_empty() && whole.room().is_err());
        // Nor is anything of a disk that only has names like ours.
        assert!(disk(200, vec![part(1, 1, 5, "varco-start"), part(2, 10, 5, "next")]).leftovers().is_empty());
    }

    #[test]
    fn another_table_has_another_mark() {
        let one = disk(200, vec![part(1, 1, 99, "other")]);
        let mut two = one.clone();
        two.parts[0].size += MIB;
        assert_ne!(one.mark(), two.mark());
        assert_eq!(one.mark(), one.clone().mark());
    }

    #[test]
    fn sizes_are_those_on_the_box() {
        assert_eq!([words(500_107_862_016), words(2_000_398_934_016), words(GIB), words(300 * MIB)], ["500 GB", "2.0 TB", "1.1 GB", "315 MB"]);
    }
}

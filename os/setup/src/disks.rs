//! What the disks hold, read with the tools of util-linux. Nothing is mounted: even reading a file system
//! another way could change it.
use std::{io, process::{Command, Stdio}};

use serde_json::Value;

use crate::plan::{Disk, Part};

/// What a command says. Its name and its own words, when it fails.
pub fn said(program: &str, args: &[&str]) -> io::Result<String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).output().map_err(|error| io::Error::other(format!("{program}: {error}")))?;
    if out.status.success() { return Ok(String::from_utf8_lossy(&out.stdout).into_owned()) }
    Err(io::Error::other(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim())))
}

fn json(program: &str, args: &[&str]) -> io::Result<Value> { Ok(serde_json::from_str(&said(program, args)?)?) }

fn text(value: &Value, name: &str) -> String { value[name].as_str().unwrap_or_default().trim().to_owned() }

/// Every disk of the computer, in the order of their names.
pub fn all() -> io::Result<Vec<Disk>> {
    let seen = json("lsblk", &["--json", "--bytes", "--nodeps", "--output", "PATH,TYPE,SIZE,MODEL,VENDOR,SERIAL,TRAN,RO,LOG-SEC"])?;
    let mut disks = Vec::new();
    for device in seen["blockdevices"].as_array().into_iter().flatten() {
        let size = device["size"].as_u64().unwrap_or(0);
        if device["type"] != "disk" || size == 0 || ["/dev/zram", "/dev/fd", "/dev/nbd"].iter().any(|not| text(device, "path").starts_with(not)) { continue }
        disks.push(disk(device, size)?);
    }
    disks.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(disks)
}

fn disk(device: &Value, size: u64) -> io::Result<Disk> {
    let path = text(device, "path");
    let model = [text(device, "vendor"), text(device, "model")].join(" ").trim().replace('_', " ");
    let mut disk = Disk {
        name: if model.is_empty() { "Disk".into() } else { model }, serial: text(device, "serial"), size, sector: device["log-sec"].as_u64().unwrap_or(512).max(512),
        usb: device["tran"] == "usb", read_only: device["ro"] == true, ..Default::default()
    };
    let marks = json("wipefs", &["--json", "--no-act", &path])?;
    let marks: Vec<_> = marks["signatures"].as_array().into_iter().flatten().map(|mark| text(mark, "type")).collect();
    disk.marked = marks.iter().any(|kind| !matches!(kind.as_str(), "gpt" | "PMBR" | "dos"));
    if marks.iter().any(|kind| matches!(kind.as_str(), "gpt" | "PMBR" | "dos")) {
        let table = &json("sfdisk", &["--json", &path])?["partitiontable"];
        table_into(&mut disk, table);
        let holds = json("lsblk", &["--json", "--bytes", "--output", "PATH,FSTYPE,LABEL", &path])?;
        let mut all = Vec::new();
        flat(&holds["blockdevices"], &mut all);
        for (part, node) in disk.parts.iter_mut().zip(table["partitions"].as_array().into_iter().flatten()) {
            if let Some(found) = all.iter().find(|found| found["path"] == node["node"]) { (part.holds, part.label) = (text(found, "fstype"), text(found, "label")); }
        }
    }
    disk.ours = disk.parts.iter().any(|part| part.name.starts_with("varco-live"));
    disk.path = path;
    Ok(disk)
}

fn flat<'a>(devices: &'a Value, all: &mut Vec<&'a Value>) {
    for device in devices.as_array().into_iter().flatten() {
        all.push(device);
        flat(&device["children"], all);
    }
}

fn table_into(disk: &mut Disk, table: &Value) {
    let sector = table["sectorsize"].as_u64().unwrap_or(disk.sector);
    let sectors = |value: &Value| value.as_u64().unwrap_or(0) * sector;
    disk.table = table["label"].as_str().map(str::to_owned);
    disk.sector = sector;
    disk.first = sectors(&table["firstlba"]);
    disk.last = (sectors(&table["lastlba"]) + sector).saturating_sub(1);
    disk.parts = table["partitions"].as_array().into_iter().flatten().map(|part| Part {
        number: number(&text(part, "node")), start: sectors(&part["start"]), size: sectors(&part["size"]),
        kind: text(part, "type"), id: text(part, "uuid"), name: text(part, "name"), ..Default::default()
    }).collect();
}

/// `/dev/nvme0n1p12` is 12.
fn number(node: &str) -> u32 { node.rsplit(|c: char| !c.is_ascii_digit()).next().and_then(|digits| digits.parse().ok()).unwrap_or(0) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_as_sfdisk_says_it() {
        let table: Value = serde_json::from_str(r#"{"label":"gpt","id":"X","device":"/dev/nvme0n1","unit":"sectors","firstlba":2048,"lastlba":209715166,"sectorsize":512,
            "partitions":[{"node":"/dev/nvme0n1p1","start":2048,"size":614400,"type":"C12A7328-F81F-11D2-BA4B-00A0C93EC93B","uuid":"A","name":"EFI"},
            {"node":"/dev/nvme0n1p12","start":616448,"size":100000000,"type":"0FC63DAF-8483-4772-8E79-3D69D8477DE4","uuid":"B"}]}"#).unwrap();
        let mut disk = Disk { size: 209715200 * 512, ..Default::default() };
        table_into(&mut disk, &table);
        assert_eq!(disk.parts.iter().map(|part| part.number).collect::<Vec<_>>(), [1, 12]);
        assert_eq!((disk.first, disk.last, disk.parts[0].size), (1 << 20, 209715167 * 512 - 1, 300 << 20));
        assert_eq!(disk.room().unwrap().start, (616448 + 100000000u64).next_multiple_of(2048) * 512);
    }
}

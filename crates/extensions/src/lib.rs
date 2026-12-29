//! Varco's built-in and local declarative extensions. The browser chooses which
//! lists to enable. Reading a manifest never runs code or fetches a resource.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;

pub mod network;
pub mod volume;

pub const ADBLOCK: &str = "adblock";
const MAX_LOCAL: usize = 32;
const MAX_MANIFEST: usize = 16 * 1024;
const MAX_LIST: usize = 8 * 1024 * 1024;
const MAX_TOTAL: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Extension {
    /// The folder name is the key for settings. Display names can change.
    pub id: String,
    pub name: String,
    pub filters: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    manifest_version: u32,
    name: String,
    permissions: Vec<String>,
    filters: String,
}

/// The built-in list comes first. Skip malformed local extensions individually.
pub fn load(profile: &Path, adblock: &'static str) -> Vec<Extension> {
    let mut extensions = vec![Extension { id: ADBLOCK.into(), name: "AdBlock".into(), filters: adblock.into() }];
    let root = profile.join("extensions");
    if !directory(&root) {
        return extensions;
    }
    let Ok(entries) = fs::read_dir(&root) else { return extensions };

    // Bound the set of candidates even in a directory with many entries.
    // File system enumeration order must not decide which lists fit.
    let mut ids = BTreeSet::new();
    for entry in entries.flatten() {
        let Ok(id) = entry.file_name().into_string() else { continue };
        if id != ADBLOCK && valid_id(&id) && directory(&entry.path()) {
            ids.insert(id);
            if ids.len() > MAX_LOCAL {
                ids.pop_last();
            }
        }
    }
    let mut remaining = MAX_TOTAL;
    for id in ids {
        if let Some(extension) = local(&root.join(&id), id, remaining) {
            remaining -= extension.filters.len();
            extensions.push(extension);
        }
    }
    extensions
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) &&
        id.as_bytes()[0].is_ascii_alphanumeric() &&
        id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

fn local(dir: &Path, id: String, remaining: usize) -> Option<Extension> {
    let text = read(&dir.join("manifest.json"), MAX_MANIFEST)?;
    let manifest: Manifest = serde_json::from_str(&text).ok()?;
    let name = manifest.name.trim();
    if manifest.manifest_version != 1 || manifest.permissions != ["networkFilter"] ||
        name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) ||
        !valid_id(manifest.filters.strip_suffix(".txt")?)
    {
        return None;
    }
    let filters = read(&dir.join(manifest.filters), remaining.min(MAX_LIST))?;
    if filters.trim().is_empty() || filters.contains('\0') {
        return None;
    }
    Some(Extension { id, name: name.into(), filters })
}

fn metadata(path: &Path) -> Option<fs::Metadata> {
    let info = fs::symlink_metadata(path).ok()?;
    // A Windows junction can be a directory without being a symbolic link.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    Some(info)
}

fn directory(path: &Path) -> bool {
    metadata(path).is_some_and(|info| info.is_dir())
}

fn read(path: &Path, limit: usize) -> Option<String> {
    let info = metadata(path)?;
    if !info.is_file() || info.len() > limit as u64 {
        return None;
    }
    // The file could grow between the size check and the read.
    let mut text = String::new();
    fs::File::open(path).ok()?.take(limit as u64 + 1).read_to_string(&mut text).ok()?;
    (text.len() <= limit).then_some(text)
}

#[cfg(test)]
mod tests;

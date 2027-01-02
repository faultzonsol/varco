//! What opens each kind of file and link. The choice is where every desktop keeps it
//! (`mimeapps.list` of freedesktop.org), so the programs of others follow it too.

use std::{env, fs, io, path::{Path, PathBuf}, process::Command};

/// The kinds a person chooses for: name, sign, and the types of each, the one that stands for it first.
pub const KINDS: &[(&str, &str, &[&str])] = &[
    ("Web", "globe", &["x-scheme-handler/https", "x-scheme-handler/http", "text/html", "application/xhtml+xml"]),
    ("Mail", "mail", &["x-scheme-handler/mailto"]),
    ("Pictures", "image", &["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp", "image/tiff", "image/svg+xml"]),
    ("Video", "film", &["video/mp4", "video/webm", "video/x-matroska", "video/quicktime", "video/x-msvideo"]),
    ("Music", "music", &["audio/mpeg", "audio/mp4", "audio/aac", "audio/ogg", "audio/flac", "audio/x-wav"]),
    ("PDF", "file", &["application/pdf"]),
    ("Text", "file-text", &["text/plain", "text/markdown", "text/csv", "application/json"]),
];

fn file() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()).or_else(|| env::home_dir().map(|home| home.join(".config")))?;
    Some(base.join("mimeapps.list"))
}

fn read(list: &str, kind: &str) -> Option<String> {
    let chosen = list.lines().map(str::trim).skip_while(|line| *line != "[Default Applications]").skip(1).take_while(|line| !line.starts_with('['))
        .find_map(|line| line.split_once('=').filter(|(known, _)| known.trim() == kind))?.1;
    let first = chosen.split(';').map(str::trim).find(|id| !id.is_empty())?;
    Some(first.trim_end_matches(".desktop").to_owned())
}

/// The program the person chose for a type, by the name of its desktop file. `None` is Varco's own.
pub fn chosen(kind: &str) -> Option<String> { read(&fs::read_to_string(file()?).ok()?, kind) }

/// Whether a file goes to a program the person chose, and not to Varco's own for it.
pub fn elsewhere(path: &Path) -> bool {
    let end = path.extension().and_then(|end| end.to_str()).unwrap_or_default().to_lowercase();
    let kind = match end.as_str() {
        "html" | "htm" => "text/html",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/x-wav",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        _ => return false,
    };
    chosen(kind).is_some_and(|id| !id.starts_with("varco"))
}

/// From now on `id` opens these types.
pub fn choose(id: &str, kinds: &[String]) -> io::Result<()> {
    for kind in kinds {
        let done = Command::new("gio").args(["mime", kind, &format!("{id}.desktop")]).output()?;
        if !done.status.success() { return Err(io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned())) }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_read_from_its_group() {
        let list = "[Added Associations]\nimage/png=no.desktop;\n\n[Default Applications]\nimage/png=org.gimp.GIMP.desktop;other.desktop\ntext/plain = varco-notepad.desktop\n[Removed Associations]\ntext/html=x.desktop\n";
        assert_eq!(read(list, "image/png").as_deref(), Some("org.gimp.GIMP"));
        assert_eq!(read(list, "text/plain").as_deref(), Some("varco-notepad"));
        assert_eq!(read(list, "text/html"), None);
        assert_eq!(read("", "text/html"), None);
    }
}

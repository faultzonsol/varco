//! Files on the clipboard, which carries text between programs: the paths, one on each line, so that
//! a terminal or an editor gets something of use. A cut, or a name that would not survive as a line,
//! is written the way other Linux file managers write it.

use std::path::{Path, PathBuf};
use varco_documents::trash::{decode, encode};

const MARK: &str = "x-special/nautilus-clipboard";

pub fn write(paths: &[PathBuf], cut: bool) -> String {
    let plain: Option<Vec<&str>> = paths.iter().map(|path| path.to_str().filter(|text| !text.contains(['\n', '\r']))).collect();
    match plain {
        Some(lines) if !cut => lines.join("\n"),
        _ => {
            let lines = paths.iter().map(|path| format!("file://{}\n", encode(path)));
            format!("{MARK}\n{}\n{}", if cut { "cut" } else { "copy" }, lines.collect::<String>())
        }
    }
}

/// The files that the text names, if it names nothing else, and whether they were cut.
pub fn read(text: &str) -> Option<(Vec<PathBuf>, bool)> {
    let mut lines = text.lines().filter(|line| !line.is_empty()).peekable();
    let marked = lines.next_if_eq(&MARK).is_some();
    let cut = marked && lines.next()? == "cut";
    let paths: Option<Vec<PathBuf>> = lines.map(|line| match line.strip_prefix("file://") {
        Some(address) => Some(decode(address)),
        None => Some(PathBuf::from(line)),
    }.filter(|path| path.is_absolute() && path != Path::new("/"))).collect();
    paths.filter(|paths| !paths.is_empty()).map(|paths| (paths, cut))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn files_come_back_from_the_clipboard() {
        let plain = vec![PathBuf::from("/home/me/a b"), "/tmp/100%25".into()];
        assert_eq!(write(&plain, false), "/home/me/a b\n/tmp/100%25");
        assert_eq!(read(&write(&plain, false)), Some((plain.clone(), false)));
        let odd = vec![PathBuf::from("/a\nb"), std::ffi::OsStr::from_bytes(b"/bad\xff").into()];
        for (paths, cut) in [(&plain, true), (&odd, true), (&odd, false)] {
            assert_eq!(read(&write(paths, cut)), Some((paths.clone(), cut)));
        }
        for text in ["", "hello", "/a\nhello", "/", "https://a.b/c"] { assert_eq!(read(text), None, "{text}") }
    }
}

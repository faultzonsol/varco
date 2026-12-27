//! The browser that opens the links of other programs: whether it is this one, and how it
//! becomes it.
//!
//! On Linux the system's `xdg-mime` does it. On Windows only the person can, in the system's
//! settings: this browser says there that it is one, and opens them.

use gpui_kit::App;

use crate::store::store;

/// What came of asking.
pub enum Made {
    Done,
    /// The person chooses in the system's settings, at this address.
    #[cfg_attr(not(windows), allow(dead_code))]
    Choose(&'static str),
    Failed(String),
}

/// Whether it is this one, looked up again. (Not on a Mac: there it takes a bundle.)
pub fn check(cx: &mut App) {
    if cfg!(target_os = "macos") {
        return;
    }
    let asked = cx.background_executor().spawn(async { system::is_default() });
    cx.spawn(async move |cx| {
        let is = Some(asked.await);
        cx.update(|cx| {
            store(cx).update(cx, |store, cx| {
                if store.is_default != is {
                    store.is_default = is;
                    cx.notify();
                }
            })
        });
    })
    .detach();
}

pub use system::{make, refresh};

#[cfg(target_os = "linux")]
mod system {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::Made;
    use crate::brand;
    use crate::store::home;

    const FILE: &str = "varco.desktop";
    /// In the file made here, not in the package's.
    const MARK: &str = "X-Varco-Made=true";

    fn under_home(var: &str, or: &str) -> PathBuf {
        std::env::var_os(var).filter(|dir| !dir.is_empty()).map_or_else(|| home().join(or), PathBuf::from)
    }

    fn own_file() -> PathBuf {
        under_home("XDG_DATA_HOME", ".local/share").join("applications").join(FILE)
    }

    /// The file by which the desktop starts the browser: the person's own before the system's.
    fn found() -> Option<String> {
        let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let shared = dirs.split(':').map(|dir| Path::new(dir).join("applications").join(FILE));
        std::iter::once(own_file()).chain(shared).find_map(|file| fs::read_to_string(file).ok())
    }

    fn this() -> io::Result<PathBuf> {
        std::env::current_exe()?.canonicalize()
    }

    /// Whether the file starts this program, and not another copy of it.
    fn starts_this(file: &str) -> bool {
        let Ok(this) = this() else { return false };
        if file.contains(MARK) {
            return file.contains(&format!("Exec={} %U", quoted(&this)));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let named = std::env::split_paths(&path).map(|dir| dir.join(brand::ID)).find(|file| file.is_file());
        named.and_then(|file| file.canonicalize().ok()) == Some(this)
    }

    /// A path in an `Exec` line, where some characters mean something. Only one that needs
    /// quotes has them: `xdg-open` does not know them.
    fn quoted(path: &Path) -> String {
        let plain = |c: char| c.is_alphanumeric() || "/._-+".contains(c);
        if path.to_string_lossy().chars().all(plain) {
            return path.to_string_lossy().into_owned();
        }
        let mut out = String::from('"');
        for c in path.to_string_lossy().chars() {
            match c {
                '\\' => out.push_str(r"\\\\"),
                '"' | '`' | '$' => {
                    out.push_str(r"\\");
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    fn write_own() -> io::Result<()> {
        let this = this()?;
        let icon = this.with_file_name("varco.svg");
        let icon = if icon.is_file() { icon.to_string_lossy().replace('\\', r"\\") } else { brand::ID.into() };
        let file = include_str!("../../../packaging/varco.desktop")
            .replace("Exec=varco", &format!("Exec={}", quoted(&this)))
            .replace("Icon=varco", &format!("Icon={icon}\n{MARK}"));
        if let Some(dir) = own_file().parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(own_file(), file)
    }

    fn xdg_mime(args: &[&str]) -> io::Result<String> {
        let out = Command::new("xdg-mime").args(args).output()?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        if out.status.success() { Ok(text(&out.stdout)) } else { Err(io::Error::other(text(&out.stderr))) }
    }

    pub fn is_default() -> bool {
        let opens = |kind: &str| xdg_mime(&["query", "default", kind]).is_ok_and(|name| name == FILE);
        opens("x-scheme-handler/http") && opens("x-scheme-handler/https") && found().is_some_and(|file| starts_this(&file))
    }

    pub fn make() -> Made {
        let ready = if found().is_some_and(|file| starts_this(&file)) { Ok(()) } else { write_own() };
        // xdg-mime writes there, and does not make the folder.
        let _ = fs::create_dir_all(under_home("XDG_CONFIG_HOME", ".config"));
        match ready.and_then(|()| xdg_mime(&["default", FILE, "x-scheme-handler/http", "x-scheme-handler/https", "text/html", "application/xhtml+xml"])) {
            Ok(_) if is_default() => Made::Done,
            Ok(_) => Made::Failed("Your desktop did not take the change.".into()),
            Err(why) if why.kind() == io::ErrorKind::NotFound => Made::Failed("Your desktop has no xdg-mime: install the package xdg-utils.".into()),
            Err(why) => Made::Failed(format!("Your desktop did not take the change: {why}")),
        }
    }

    /// The program was moved: links go on finding it.
    pub fn refresh() {
        if fs::read_to_string(own_file()).is_ok_and(|file| file.contains(MARK) && !starts_this(&file))
            && let Err(why) = write_own()
        {
            eprintln!("{} could not be written: {why}", own_file().display());
        }
    }

    #[cfg(test)]
    mod tests {
        use core::prelude::v1::test;

        use super::*;

        #[test]
        fn a_path_with_anything_in_it() {
            assert_eq!(quoted(Path::new("/usr/lib/varco/varco")), "/usr/lib/varco/varco");
            assert_eq!(quoted(Path::new("/opt/my apps/varco")), r#""/opt/my apps/varco""#);
            assert_eq!(quoted(Path::new(r#"/a"b$c\d%e"#)), r#""/a\\"b\\$c\\\\d%%e""#);
        }
    }
}

#[cfg(windows)]
mod system {
    use std::path::PathBuf;

    use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    use windows::core::{PWSTR, w};
    use windows_registry::CURRENT_USER;

    use super::Made;
    use crate::brand;

    /// What the system knows the browser by, for links and pages.
    const LINKS: &str = r"Software\Classes\VarcoURL";
    const CLIENT: &str = r"Software\Clients\StartMenuInternet\Varco";

    fn this() -> Option<String> {
        Some(std::env::current_exe().ok()?.to_string_lossy().into_owned())
    }

    fn write() -> windows_registry::Result<()> {
        let this = this().unwrap_or_default();
        let set = |key: &str, name: &str, value: &str| CURRENT_USER.create(key)?.set_string(name, value);
        for (key, open) in [(LINKS, format!("\"{this}\" \"%1\"")), (CLIENT, format!("\"{this}\""))] {
            set(key, "", brand::NAME)?;
            set(&format!(r"{key}\DefaultIcon"), "", &format!("{this},0"))?;
            set(&format!(r"{key}\shell\open\command"), "", &open)?;
        }
        set(LINKS, "URL Protocol", "")?;
        let can = format!(r"{CLIENT}\Capabilities");
        set(&can, "ApplicationName", brand::NAME)?;
        set(&can, "ApplicationIcon", &format!("{this},0"))?;
        set(&can, "ApplicationDescription", "Web browser")?;
        for scheme in ["http", "https"] {
            set(&format!(r"{can}\URLAssociations"), scheme, "VarcoURL")?;
        }
        for kind in [".htm", ".html", ".xhtml"] {
            set(&format!(r"{can}\FileAssociations"), kind, "VarcoURL")?;
        }
        set(r"Software\RegisteredApplications", brand::NAME, &can)?;
        // SAFETY: it takes nothing.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
        Ok(())
    }

    pub fn is_default() -> bool {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        // SAFETY: `len` is how much there is in `path`, which lives until the end.
        let got = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, w!("https"), w!("open"), Some(PWSTR(path.as_mut_ptr())), &mut len) };
        let opens = PathBuf::from(String::from_utf16_lossy(&path[..(len as usize).saturating_sub(1).min(path.len())]));
        got.is_ok() && this().is_some_and(|this| opens.as_os_str().eq_ignore_ascii_case(&this))
    }

    pub fn make() -> Made {
        match write() {
            Ok(()) => Made::Choose("ms-settings:defaultapps?registeredAppUser=Varco"),
            Err(why) => Made::Failed(format!("Windows did not take the change: {why}")),
        }
    }

    /// The program was moved: links go on finding it.
    pub fn refresh() {
        let known = CURRENT_USER.open(format!(r"{CLIENT}\shell\open\command")).and_then(|key| key.get_string(""));
        if known.is_ok_and(|open| this().is_some_and(|this| open != format!("\"{this}\"")))
            && let Err(why) = write()
        {
            eprintln!("the registry could not be written: {why}");
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    pub fn is_default() -> bool {
        false
    }

    pub fn make() -> super::Made {
        super::Made::Failed(String::new())
    }

    pub fn refresh() {}
}

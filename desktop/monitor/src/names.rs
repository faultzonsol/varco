//! The name a person knows a program by: the one Start shows.
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};
use varco_shell::apps::{self, Program};

pub struct Names(Vec<(Program, Option<PathBuf>)>);

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder a program has for itself, as /opt/draw: whatever runs from there is part of it.
fn folder(program: &str) -> Option<PathBuf> {
    let file = if program.starts_with('/') { program.into() } else { env::split_paths(&env::var_os("PATH")?).map(|dir| dir.join(program)).find(|file| file.is_file())? };
    own_folder(&file.canonicalize().ok()?)
}

fn own_folder(file: &Path) -> Option<PathBuf> {
    let folder = file.parent()?;
    let shared = ["bin", "sbin", "lib", "libexec", "games", "opt"].iter().any(|name| folder.ends_with(name));
    (!shared && (folder.starts_with("/opt") || folder.starts_with("/usr"))).then(|| folder.to_owned())
}

impl Names {
    pub fn read() -> Self {
        Self::new(apps::all())
    }

    fn new(apps: Vec<Program>) -> Self {
        Self(apps.into_iter().map(|app| { let folder = app.run.first().and_then(|run| folder(run)); (app, folder) }).collect())
    }

    /// The application a process belongs to, by its name, its file and its command.
    pub fn of(&self, name: &str, file: Option<&Path>, command: &[OsString]) -> Option<&Program> {
        let words: Vec<_> = command.iter().map(|word| word.to_string_lossy()).collect();
        let exe = file.and_then(|file| file.file_name()).map(|name| name.to_string_lossy());
        let known = [Some(name), exe.as_deref(), words.first().map(|word| last(word))];
        // A script or a page that an entry names must be there: python3 alone is not that program.
        let has = |word: &String| words.iter().skip(1).any(|w| w == word);
        let fits = |app: &Program| app.run.iter().skip(1).filter(|word| !word.starts_with('-')).all(has);
        let called: Vec<_> = self.0.iter().map(|(app, _)| app).filter(|app| app.run.first().is_some_and(|run| known.contains(&Some(last(run)))) && fits(app)).collect();
        let near = || self.0.iter().filter(|(app, folder)| folder.as_ref().is_some_and(|folder| file.is_some_and(|file| file.starts_with(folder))) && fits(app)).map(|(app, _)| app).collect();
        let found: Vec<&Program> = if called.is_empty() { near() } else { called };
        // Several entries may run one program, each in its own way: the one that says most of this command.
        let whole = found.iter().filter(|app| app.run.iter().skip(1).all(has)).max_by_key(|app| app.run.len());
        whole.or(found.first().filter(|_| found.len() == 1)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_have_the_name_of_their_entry() {
        let entry = |name: &str, run: &str| Program { name: name.into(), run: run.split(' ').map(Into::into).collect(), ..Default::default() };
        let mut names = Names::new(vec![
            entry("Notepad", "varco-notepad"),
            entry("Notes", "python3 /opt/notes/main.py"),
            entry("Office", "office"),
            entry("Office Tables", "office --tables"),
            entry("Web", "/usr/bin/web-stable --new"),
        ]);
        names.0[4].1 = Some("/opt/web".into());
        let of = |name: &str, file: &str, command: &str| {
            let command: Vec<OsString> = command.split(' ').map(Into::into).collect();
            names.of(name, Some(Path::new(file)), &command).map(|app| app.name.clone())
        };
        assert_eq!(of("varco-notepad", "/usr/bin/varco-notepad", "varco-notepad list.txt").as_deref(), Some("Notepad"));
        assert_eq!(of("python3", "/usr/bin/python3.13", "python3 /opt/notes/main.py").as_deref(), Some("Notes"));
        assert_eq!(of("python3", "/usr/bin/python3.13", "python3 other.py"), None);
        assert_eq!(of("office", "/usr/bin/office", "office").as_deref(), Some("Office"));
        assert_eq!(of("office", "/usr/bin/office", "office --tables").as_deref(), Some("Office Tables"));
        assert_eq!(of("Web Content", "/opt/web/web", "/opt/web/web --type=page").as_deref(), Some("Web"));
        assert_eq!(of("varco-panel", "/usr/bin/varco-panel", "varco-panel"), None);
        assert_eq!(own_folder(Path::new("/usr/bin/web")), None);
        assert_eq!(own_folder(Path::new("/home/ada/web")), None);
        assert_eq!(own_folder(Path::new("/usr/lib/web/web")), Some("/usr/lib/web".into()));
    }
}

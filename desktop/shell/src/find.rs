//! What a search in Start finds beside the applications: a sum, files by name, pages of Settings.

use std::{fs, path::{Path, PathBuf}, time::SystemTime};

/// Name, page for `varco-settings`, words people look for.
pub const SETTINGS: &[(&str, &str, &str)] = &[
    ("Appearance", "appearance", "dark light theme background wallpaper colours night"),
    ("Panel and desktop", "panel", "taskbar position clock seconds pins desktop files"),
    ("Displays", "displays", "monitor screen resolution scale refresh rate hertz arrange main brightness rotate second"),
    ("Notifications", "notifications", "do not disturb alerts messages mute"),
    ("Sound", "sound", "volume speaker headphones microphone audio"),
    ("Network", "network", "wi-fi wifi internet ethernet password"),
    ("Bluetooth", "bluetooth", "headphones mouse keyboard pair device"),
    ("Lock screen", "lock", "password idle security"),
    ("Default apps", "defaults", "open with browser mail links files program"),
    ("Keyboard", "keyboard", "layout language shortcuts keys hotkeys help"),
    ("Date and time", "time", "clock zone timezone hour network"),
    ("About", "about", "version system memory disk computer"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: PathBuf,
    pub name: String,
    pub changed: SystemTime,
    pub folder: bool,
}

const DEPTH: usize = 6;
const MOST: usize = 20_000;

/// What is in the home folder, hidden files and folders of dependencies left out.
pub fn files(home: &Path) -> Vec<File> {
    let mut found = Vec::new();
    let mut open = std::collections::VecDeque::from([(home.to_owned(), 0)]);
    while let Some((dir, depth)) = open.pop_front() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Links are not followed: they may lead out of the home folder, or in a circle.
            let Ok(kind) = entry.file_type() else { continue };
            if name.starts_with('.') || !(kind.is_dir() || kind.is_file()) || (kind.is_dir() && matches!(name.as_str(), "node_modules" | "target" | "__pycache__")) { continue }
            let changed = entry.metadata().and_then(|about| about.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            if kind.is_dir() && depth + 1 < DEPTH { open.push_back((entry.path(), depth + 1)); }
            found.push(File { path: entry.path(), name, changed, folder: kind.is_dir() });
            if found.len() == MOST { return found }
        }
    }
    found
}

/// The files changed last.
pub fn recent(files: &[File], most: usize) -> Vec<File> {
    let mut files: Vec<_> = files.iter().filter(|file| !file.folder).collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.changed));
    files.into_iter().take(most).cloned().collect()
}

/// Names that contain every word, those that begin with the first one before the others.
pub fn named(files: &[File], query: &str, most: usize) -> Vec<File> {
    let query = query.trim().to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let Some(first) = words.first().filter(|_| query.chars().count() > 1) else { return Vec::new() };
    let mut hits: Vec<_> = files.iter().filter_map(|file| {
        let name = file.name.to_lowercase();
        words.iter().all(|word| name.contains(word)).then(|| (!name.starts_with(first), std::cmp::Reverse(file.changed), file))
    }).collect();
    hits.sort_by_key(|(later, changed, _)| (*later, *changed));
    hits.into_iter().take(most).map(|(_, _, file)| file.clone()).collect()
}

/// `~/Documents/Trip`, for the folder a file is in.
pub fn place(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "Home".into(),
        Ok(rest) => rest.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

struct Sum<'a> { rest: &'a [u8], signs: usize, depth: usize }

impl Sum<'_> {
    fn next(&mut self) -> Option<u8> {
        while self.rest.first() == Some(&b' ') { self.rest = &self.rest[1..]; }
        self.rest.first().copied()
    }

    fn eat(&mut self, among: &[u8]) -> Option<u8> {
        let sign = self.next().filter(|sign| among.contains(sign))?;
        self.rest = &self.rest[1..];
        self.signs += 1;
        Some(sign)
    }

    fn add(&mut self) -> Option<f64> {
        let mut left = self.times()?;
        while let Some(sign) = self.eat(b"+-") {
            let right = self.times()?;
            left = if sign == b'+' { left + right } else { left - right };
        }
        Some(left)
    }

    fn times(&mut self) -> Option<f64> {
        let mut left = self.power()?;
        while let Some(sign) = self.eat(b"*/") {
            let right = self.power()?;
            left = if sign == b'*' { left * right } else { left / right };
        }
        Some(left)
    }

    fn power(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 100 { return None }
        let minus = self.eat(b"-").is_some();
        let base = self.one()?;
        let value = if self.eat(b"^").is_some() { base.powf(self.power()?) } else { base };
        self.depth -= 1;
        Some(if minus { -value } else { value })
    }

    fn one(&mut self) -> Option<f64> {
        if self.eat(b"(").is_some() {
            self.depth += 1;
            if self.depth > 100 { return None }
            let value = self.add()?;
            self.depth -= 1;
            return self.eat(b")").map(|_| value);
        }
        self.next()?;
        let length = self.rest.iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
        let value: f64 = std::str::from_utf8(&self.rest[..length]).ok()?.parse().ok()?;
        self.rest = &self.rest[length..];
        Some(if self.eat(b"%").is_some() { value / 100. } else { value })
    }
}

/// The result of `12 * (3 + 4.5)`. A number alone is not a sum.
pub fn sum(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('=').replace(['×', '·'], "*").replace('÷', "/").replace(',', ".");
    let mut sum = Sum { rest: text.as_bytes(), signs: 0, depth: 0 };
    let value = sum.add()?;
    if sum.next().is_some() || sum.signs == 0 || !value.is_finite() { return None }
    // Twelve digits hide what binary fractions add at the end of 0.1 + 0.2.
    let digits = 12 - (value.abs().max(1.).log10().floor() as i32).clamp(0, 12);
    let shown = format!("{value:.*}", digits as usize);
    let shown = if shown.contains('.') { shown.trim_end_matches('0').trim_end_matches('.') } else { &shown };
    Some(if shown == "-0" { "0".into() } else { shown.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums() {
        for (text, result) in [("2+2", "4"), ("12 * (3 + 4,5) =", "90"), ("0.1 + 0.2", "0.3"), ("2^3^2", "512"), ("-3^2", "-9"), ("7 / 2", "3.5"),
            ("20% * 50", "10"), ("1/3", "0.333333333333"), ("3 - 3", "0"), ("1000000 * 1000000", "1000000000000"), ("(1+2)*-3", "-9")] {
            assert_eq!(sum(text).as_deref(), Some(result), "{text}");
        }
        for text in ["", "42", "2+", "1/0", "varco", "2 2", "(1+2", "1.2.3+1", "3 apples + 2"] {
            assert_eq!(sum(text), None, "{text}");
        }
        assert_eq!(sum(&"(".repeat(100_000)), None);
        assert_eq!(sum(&"-".repeat(100_000)), None);
    }

    #[test]
    fn files_are_found_by_name_and_by_age() {
        let home = tempfile::tempdir().unwrap();
        let make = |path: &str| {
            let path = home.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        };
        for path in ["Documents/Trip to Rome.txt", "Documents/romance.pdf", ".secret/rome", "code/node_modules/rome.js", "Rome/map.png"] { make(path); }
        std::os::unix::fs::symlink(home.path(), home.path().join("Rome loop")).unwrap();
        let all = files(home.path());
        let names = |query| named(&all, query, 10).into_iter().map(|file| file.name).collect::<Vec<_>>();
        assert_eq!(names("rome").len(), 2);
        assert_eq!(names("rome")[0], "Rome");
        assert_eq!(names("trip rome"), ["Trip to Rome.txt"]);
        assert!(names("r").is_empty());
        let recent = recent(&all, 2);
        assert_eq!(recent.len(), 2);
        assert!(recent.iter().all(|file| !file.folder));
        assert_eq!(place(&home.path().join("Documents"), home.path()), "Documents");
        assert_eq!(place(home.path(), home.path()), "Home");
    }
}

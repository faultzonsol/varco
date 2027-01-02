//! The time zones by their places, and the one that goes with a keyboard.
use std::fs;

pub struct Zone { pub name: String, country: String }

impl Zone {
    /// `America/Argentina/Buenos_Aires` is `Buenos Aires, Argentina`.
    pub fn words(&self) -> String {
        let mut parts: Vec<_> = self.name.split('/').map(|part| part.replace('_', " ")).collect();
        parts.reverse();
        parts.join(", ")
    }
}

pub fn all() -> Vec<Zone> { read(&fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default()) }

fn read(table: &str) -> Vec<Zone> {
    let mut all: Vec<_> = table.lines().filter(|line| !line.starts_with('#')).filter_map(|line| {
        let mut parts = line.split('\t');
        let country = parts.next()?.to_owned();
        Some(Zone { country, name: parts.nth(1)?.to_owned() })
    }).collect();
    all.push(Zone { name: "Etc/UTC".into(), country: String::new() });
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// Where a country has one zone, its keyboard says which. Most names of keyboards are those of countries.
pub fn of_keyboard(all: &[Zone], keyboard: &str) -> Option<String> {
    let mut found = all.iter().filter(|zone| zone.country.eq_ignore_ascii_case(keyboard));
    found.next().filter(|_| found.next().is_none()).map(|zone| zone.name.clone())
}

/// Those that have every word in their name.
pub fn found<'a>(all: &'a [Zone], query: &str) -> Vec<&'a Zone> {
    let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    all.iter().filter(|zone| { let name = zone.name.replace('_', " ").to_lowercase(); words.iter().all(|word| name.contains(word)) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_found_by_its_name_or_by_the_keyboard() {
        let all = read("# a table\nES\t+4024-00341\tEurope/Madrid\nUS\t+404251-0740023\tAmerica/New_York\tEastern\nUS\t+415100-0873900\tAmerica/Chicago\tCentral\n");
        assert_eq!(of_keyboard(&all, "es").as_deref(), Some("Europe/Madrid"));
        assert_eq!(of_keyboard(&all, "us"), None);
        assert_eq!(found(&all, "new york").first().unwrap().words(), "New York, America");
        assert_eq!(found(&all, "").len(), 4);
    }
}

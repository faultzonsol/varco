//! What the address field offers while one types: the pages known, the tabs open, a search, what
//! the browser itself can do, a sum. All of it from this computer: nothing typed leaves it before
//! Enter.

use std::ops::Range;

use crate::address::{self, Engine};
use crate::store::{Known, now};

const MOST: usize = 7;
const DAY: f32 = 86_400.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Suggestion {
    Go(String),
    Search { engine: Engine, words: String },
    Page(Known),
    /// A tab already on that page.
    Tab { id: u64, title: String, url: String },
    /// Something the browser does.
    Act(Act),
    /// Where to look: `@keyword` goes in the field, for the words to follow.
    Scope { keyword: String, name: String },
    /// What a sum makes.
    Answer(String),
}

/// What can be done from the address field by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    PrivateWindow,
    SearchTabs,
    ReopenTab,
    History,
    Bookmarks,
    Downloads,
    Settings,
    ClearData,
    Dark,
    Light,
    BookmarksBar,
    Shortcuts,
}

/// Each with its icon, its name, and the other words one may look for it by.
pub const ACTS: &[(Act, &str, &str, &str)] = &[
    (Act::PrivateWindow, "eye-off", "New private window", "incognito inprivate"),
    (Act::SearchTabs, "layers", "Search open tabs", "find switch"),
    (Act::ReopenTab, "undo-2", "Reopen closed tab", "undo restore last"),
    (Act::History, "history", "Open history", "visited pages"),
    (Act::Bookmarks, "star", "Open bookmarks", "favorites favourites"),
    (Act::Downloads, "download", "Open downloads", "files"),
    (Act::Settings, "settings", "Open settings", "preferences options"),
    (Act::ClearData, "eraser", "Clear browsing data", "delete history cookies cache"),
    (Act::Dark, "moon", "Use the dark theme", "night mode black"),
    (Act::Light, "sun", "Use the light theme", "day mode white"),
    (Act::BookmarksBar, "panel-top", "Show or hide the bookmarks bar", "toggle favorites"),
    (Act::Shortcuts, "keyboard", "Keyboard shortcuts", "keys help"),
];

/// What `@tabs`, `@bookmarks` and `@history` look in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf {
    Tabs,
    Bookmarks,
    History,
}

const SHELVES: &[(Shelf, &str, &str)] = &[(Shelf::Tabs, "tabs", "open tabs"), (Shelf::Bookmarks, "bookmarks", "bookmarks"), (Shelf::History, "history", "history")];

/// How much a page is likely to be the one: visited often, and lately; a bookmark is one more
/// reason.
fn weight(known: &Known, now: i64) -> f32 {
    let days = (now - known.last).max(0) as f32 / DAY;
    let visits = (known.visits as f32).ln_1p() / (1.0 + days / 14.0);
    visits + if known.bookmark { 1.5 } else { 0.0 }
}

/// Every word is in the address or in the title; more if a part of the site's name begins with
/// it, or a word of
/// the title does.
fn fits(words: &[String], known: &Known) -> Option<f32> {
    let (url, title) = (address::short(&known.url).to_lowercase(), known.title.to_lowercase());
    let mut score = 0.0;
    for word in words {
        let host = url.split('/').next().unwrap_or_default();
        score += if url.starts_with(word.as_str()) || host.split('.').any(|part| part.starts_with(word.as_str())) {
            4.0
        } else if title.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word.as_str())) {
            2.0
        } else if url.contains(word.as_str()) || title.contains(word.as_str()) {
            0.5
        } else {
            return None;
        };
    }
    Some(score / words.len().max(1) as f32)
}

/// Where `typed` is in `text`: where a word begins with it, or else the first place.
pub fn marks(typed: &str, text: &str) -> Vec<Range<usize>> {
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut found: Vec<Range<usize>> = Vec::new();
    for word in words(typed) {
        let all: Vec<usize> = lower.match_indices(word.as_str()).map(|(at, _)| at).collect();
        let begins = |at: &usize| !lower[..*at].chars().next_back().is_some_and(char::is_alphanumeric);
        let mut at: Vec<usize> = all.iter().copied().filter(begins).collect();
        if at.is_empty() {
            at.extend(all.first());
        }
        found.extend(at.into_iter().map(|at| at..at + word.len()));
    }
    found.retain(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
    found.sort_by_key(|r| r.start);
    found.dedup_by(|next, last| {
        let over = next.start < last.end;
        if over {
            last.end = last.end.max(next.end);
        }
        over
    });
    found
}

fn words(typed: &str) -> Vec<String> {
    let typed = typed.trim().to_lowercase();
    let typed = typed.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
    typed.split_whitespace().map(str::to_owned).collect()
}

/// The first is what Enter does with what is typed; the others are below it, best first.
/// `engines` begins with the one words are searched with.
pub fn suggest<'a>(typed: &str, known: impl Iterator<Item = &'a Known>, tabs: &[(u64, String, String)], engines: &[Engine]) -> Vec<Suggestion> {
    let words = words(typed);
    let now = now();
    let Some(engine) = engines.first().filter(|_| !words.is_empty()) else { return Vec::new() };
    let tab_on = |url: &str| tabs.iter().find(|(_, _, tab)| tab == url).map(|(id, title, url)| Suggestion::Tab { id: *id, title: title.clone(), url: url.clone() });
    let search = |engine: &Engine, words: &str| Suggestion::Search { engine: engine.clone(), words: words.to_owned() };
    if let Some(scoped) = typed.trim_start().strip_prefix('@') {
        let (name, rest) = scoped.split_once(char::is_whitespace).unwrap_or((scoped, ""));
        let (name, rest, chosen) = (name.to_lowercase(), rest.trim(), scoped.contains(char::is_whitespace));
        let shelf = SHELVES.iter().find(|(_, keyword, _)| *keyword == name).filter(|_| chosen);
        if let Some((shelf, ..)) = shelf {
            return look_in(*shelf, rest, known, tabs);
        }
        if let Some(engine) = engines.iter().find(|engine| engine.keyword == name).filter(|_| chosen) {
            return if rest.is_empty() { Vec::new() } else { vec![search(engine, rest)] };
        }
        if !chosen {
            let shelves = SHELVES.iter().map(|(_, keyword, name)| ((*keyword).to_owned(), (*name).to_owned()));
            let mut engines: Vec<_> = engines.iter().map(|engine| (engine.keyword.clone(), engine.name.clone())).collect();
            engines.sort();
            let scopes: Vec<_> = shelves.chain(engines).filter(|(keyword, _)| keyword.starts_with(&name)).map(|(keyword, name)| Suggestion::Scope { keyword, name }).collect();
            if !scopes.is_empty() {
                return scopes;
            }
        }
    }
    let first = match address::as_url(typed) {
        Some(url) => Suggestion::Go(url),
        None => search(engine, typed.trim().trim_start_matches('?').trim()),
    };
    let mut all = vec![first.clone()];
    all.extend(answer(typed).map(Suggestion::Answer));
    let acts = acts(&words);
    let most = MOST - acts.len();
    for page in best(&words, known, now) {
        if all.len() >= most {
            break;
        }
        if matches!(&first, Suggestion::Go(url) if *url == page.url) {
            continue;
        }
        all.push(tab_on(&page.url).unwrap_or_else(|| Suggestion::Page(page.clone())));
    }
    all.extend(acts.into_iter().map(Suggestion::Act));
    if matches!(first, Suggestion::Go(_)) {
        all.push(search(engine, typed.trim()));
    }
    all
}

/// The pages `words` fit, best first. How well they fit comes first: no number of visits puts a
/// word of a title before a site's name.
fn best<'a>(words: &[String], known: impl Iterator<Item = &'a Known>, now: i64) -> Vec<&'a Known> {
    let mut pages: Vec<(f32, f32, &Known)> = known.filter_map(|k| Some((fits(words, k)?, weight(k, now), k))).collect();
    pages.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| a.2.url.len().cmp(&b.2.url.len())));
    pages.into_iter().map(|(_, _, page)| page).collect()
}

/// Only what is on that shelf; all of it before there are words.
fn look_in<'a>(shelf: Shelf, typed: &str, known: impl Iterator<Item = &'a Known>, tabs: &[(u64, String, String)]) -> Vec<Suggestion> {
    let words = words(typed);
    if shelf == Shelf::Tabs {
        let fits = |text: &str| words.iter().all(|word| text.contains(word.as_str()));
        let found = tabs.iter().filter(|(_, title, url)| fits(&format!("{title} {url}").to_lowercase()));
        return found.take(MOST).map(|(id, title, url)| Suggestion::Tab { id: *id, title: title.clone(), url: url.clone() }).collect();
    }
    let kept = known.filter(|k| if shelf == Shelf::Bookmarks { k.bookmark } else { k.visits > 0 });
    let mut found: Vec<&Known> = if words.is_empty() { kept.collect() } else { best(&words, kept, now()) };
    if words.is_empty() {
        found.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.title.cmp(&b.title)));
    }
    found.into_iter().take(MOST).map(|page| Suggestion::Page(page.clone())).collect()
}

/// The pages gone to most, for a field nothing is typed in yet.
pub fn usual<'a>(known: impl Iterator<Item = &'a Known>, tabs: &[(u64, String, String)], here: &str) -> Vec<Suggestion> {
    let now = now();
    let mut pages: Vec<(f32, &Known)> = known.filter(|k| k.url != here && (k.visits > 1 || k.bookmark)).map(|k| (weight(k, now), k)).collect();
    pages.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.url.cmp(&b.1.url)));
    let tab = |url: &str| tabs.iter().find(|(_, _, tab)| tab == url).map(|(id, title, url)| Suggestion::Tab { id: *id, title: title.clone(), url: url.clone() });
    pages.into_iter().take(MOST - 1).map(|(_, page)| tab(&page.url).unwrap_or_else(|| Suggestion::Page(page.clone()))).collect()
}

/// What the browser can do that all the words begin the name of; two at most, and not from the
/// first letters, when one is still typing a site.
fn acts(words: &[String]) -> Vec<Act> {
    if words.iter().map(String::len).max().unwrap_or(0) < 3 {
        return Vec::new();
    }
    let named = |(_, _, name, more): &&(Act, &str, &str, &str)| {
        let name = format!("{} {more}", name.to_lowercase());
        words.iter().all(|word| name.split_whitespace().any(|part| part.starts_with(word.as_str())))
    };
    ACTS.iter().filter(named).take(2).map(|(act, ..)| *act).collect()
}

/// What `typed` makes, if it is a sum: `12.5 * (3 + 1)`. A date, a range or a fraction written
/// without spaces is none.
pub fn answer(typed: &str) -> Option<String> {
    let clear = typed.contains(['+', '*', '^', '×', '÷']) || [" - ", " / "].iter().any(|sign| typed.contains(sign));
    if !clear || !typed.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let marks: Vec<char> = typed.chars().filter(|c| !c.is_whitespace() && *c != '=').collect();
    let mut sum = Sum { marks: &marks, at: 0, deep: 0 };
    let value = sum.terms().filter(|value| sum.at == marks.len() && value.is_finite())?;
    let written = if value != 0.0 && !(1e-6..1e15).contains(&value.abs()) { format!("{value:e}") } else { format!("{value:.10}") };
    let short = if written.contains('.') && !written.contains('e') { written.trim_end_matches('0').trim_end_matches('.') } else { &written };
    Some(if short == "-0" { "0".to_owned() } else { short.to_owned() })
}

struct Sum<'a> {
    marks: &'a [char],
    at: usize,
    deep: usize,
}

impl Sum<'_> {
    fn sign(&mut self, signs: &[char]) -> Option<char> {
        let sign = self.marks.get(self.at).copied().filter(|c| signs.contains(c))?;
        self.at += 1;
        Some(sign)
    }

    fn terms(&mut self) -> Option<f64> {
        let mut value = self.factors()?;
        while let Some(sign) = self.sign(&['+', '-']) {
            let next = self.factors()?;
            value = if sign == '+' { value + next } else { value - next };
        }
        Some(value)
    }

    fn factors(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        while let Some(sign) = self.sign(&['*', '×', '/', '÷']) {
            let next = self.power()?;
            value = if matches!(sign, '*' | '×') { value * next } else { value / next };
        }
        Some(value)
    }

    fn power(&mut self) -> Option<f64> {
        // Each step into the sum: one of a thousand brackets is no sum.
        self.deep += 1;
        if self.deep > 200 {
            return None;
        }
        if self.sign(&['-']).is_some() {
            return Some(-self.power()?);
        }
        let mut base = if self.sign(&['(']).is_some() {
            let value = self.terms()?;
            self.sign(&[')'])?;
            value
        } else {
            let from = self.at;
            while self.marks.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                self.at += 1;
            }
            self.marks[from..self.at].iter().collect::<String>().parse().ok()?
        };
        if self.sign(&['%']).is_some() {
            base /= 100.0;
        }
        if self.sign(&['^']).is_some() { Some(base.powf(self.power()?)) } else { Some(base) }
    }
}

/// The rest of the site's name `typed` begins, the most visited one's: what the field adds as
/// one types, selected; and the site's address, as the person knows it (with its `www.`).
pub fn complete<'a>(typed: &str, known: impl Iterator<Item = &'a Known>) -> Option<(String, String)> {
    let lower = typed.to_lowercase();
    if lower.len() < 2 || lower.contains(['/', ' ', '?', ':']) {
        return None;
    }
    let now = now();
    known
        .filter(|k| k.visits > 1 || k.bookmark)
        .map(|k| (weight(k, now), address::shown(&k.url).0, k))
        .filter(|(_, host, _)| host.starts_with(&lower) && host.len() > lower.len())
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, host, k)| (host[lower.len()..].to_owned(), format!("{}/", address::origin(&k.url))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engines() -> Vec<Engine> {
        address::engines(&[])
    }

    fn known(url: &str, title: &str, visits: u32, days: i64) -> Known {
        Known { url: url.into(), title: title.into(), visits, last: now() - days * 86_400, bookmark: false }
    }

    #[test]
    fn the_page_one_means_comes_first() {
        let pages = [
            known("https://news.example.com/", "Example News", 40, 0),
            known("https://servo.org/", "Servo, the embeddable engine", 5, 1),
            known("https://github.com/servo/servo", "servo/servo", 12, 0),
            known("https://old.example.org/servo", "Old", 1, 300),
        ];
        let tabs = [(9, "servo/servo".to_owned(), "https://github.com/servo/servo".to_owned())];
        let all = suggest("servo", pages.iter(), &tabs, &engines());
        assert_eq!(all[0], Suggestion::Search { engine: engines().remove(0), words: "servo".into() });
        assert!(matches!(&all[1], Suggestion::Page(p) if p.url == "https://servo.org/"));
        assert!(matches!(all[2], Suggestion::Tab { id: 9, .. }));
        assert_eq!(all.len(), 4);
        assert_eq!(suggest("servo.org", pages.iter(), &tabs, &engines())[0], Suggestion::Go("https://servo.org/".into()));
        assert!(suggest("  ", pages.iter(), &tabs, &engines()).is_empty());
        // The site of that name before a page that only speaks of it.
        let pages = [known("https://servo.org/", "Servo, written in Rust", 9, 0), known("https://www.rust-lang.org/", "Rust", 4, 0)];
        let all = suggest("rust", pages.iter(), &[], &engines());
        assert!(matches!(&all[1], Suggestion::Page(p) if p.title == "Rust"), "{all:?}");
        let pages = [known("https://github.com/servo/servo", "With an engine", 4000, 0), known("https://en.wikipedia.org/wiki/Arch", "Arch", 3, 0)];
        let all = suggest("wi", pages.iter(), &[], &engines());
        assert!(matches!(&all[1], Suggestion::Page(p) if p.title == "Arch"), "{all:?}");
    }

    #[test]
    fn a_place_to_look_in_is_named_with_an_at() {
        let mut kept = known("https://servo.org/", "Servo", 0, 0);
        kept.bookmark = true;
        let pages = [kept, known("https://rust-lang.org/", "Rust", 3, 0)];
        let tabs = [(4, "Servo on GitHub".to_owned(), "https://github.com/servo".to_owned())];
        let all = |typed: &str| suggest(typed, pages.iter(), &tabs, &engines());
        assert!(all("@").len() > SHELVES.len());
        assert_eq!(all("@bo"), [Suggestion::Scope { keyword: "bookmarks".into(), name: "bookmarks".into() }]);
        assert!(matches!(&all("@bookmarks ")[..], [Suggestion::Page(page)] if page.title == "Servo"));
        assert!(all("@bookmarks rust").is_empty());
        assert!(matches!(&all("@history rust")[..], [Suggestion::Page(page)] if page.title == "Rust"));
        assert!(matches!(&all("@tabs servo")[..], [Suggestion::Tab { id: 4, .. }]));
        assert!(matches!(&all("@wikipedia roman arch")[..], [Suggestion::Search { engine, words }] if engine.name == "Wikipedia" && words == "roman arch"));
        // Somebody's name on a site is words like any other.
        assert!(matches!(&all("@servodev news")[0], Suggestion::Search { words, .. } if words == "@servodev news"));
    }

    #[test]
    fn what_the_browser_does_is_found_by_its_name() {
        let all = |typed: &str| suggest(typed, [].into_iter(), &[], &engines());
        assert_eq!(all("incog").last(), Some(&Suggestion::Act(Act::PrivateWindow)));
        assert_eq!(all("clear hist").last(), Some(&Suggestion::Act(Act::ClearData)));
        assert_eq!(all("se").len(), 1);
        assert_eq!(all("dark matter").len(), 1);
    }

    #[test]
    fn sums() {
        for (typed, value) in [("2+2", "4"), ("12.5 * (3 + 1) =", "50"), ("1/3 + 1", "1.3333333333"), ("-2^2 + 1", "-3"), ("15% * 80", "12"), ("10 / 4", "2.5"), ("0.1+0.2", "0.3")] {
            assert_eq!(answer(typed).as_deref(), Some(value), "{typed}");
        }
        for typed in ["2026-12-30", "24/7", "c++", "1 / 0", "a + 1", "2 +", "(1+2", "3.14", "+39 06"] {
            assert_eq!(answer(typed), None, "{typed}");
        }
        assert_eq!(answer(&"(".repeat(100_000)), None);
        assert_eq!(answer(&format!("1+{}1", "(".repeat(100_000))), None);
    }

    #[test]
    fn what_was_typed_is_marked() {
        for (query, text, expected) in [
            ("wi", "Triumphal arch - Wikipedia", 17..19),
            ("ew", "a view", 4..6),
            ("ser servo", "Servo", 0..5),
        ] {
            assert_eq!(marks(query, text), [expected], "{query} in {text}");
        }
        assert_eq!(marks("wi", "a view with wit"), [7..9, 12..14]);
        assert!(marks("è", "caffe").is_empty());
    }

    #[test]
    fn a_site_is_completed_from_its_first_letters() {
        let pages = [known("https://www.wikipedia.org/", "", 3, 0), known("https://wiki.example/", "", 1, 0)];
        let site = || "https://www.wikipedia.org/".to_owned();
        assert_eq!(complete("wi", pages.iter()), Some(("kipedia.org".into(), site())));
        assert_eq!(complete("Wiki", pages.iter()), Some(("pedia.org".into(), site())));
        assert_eq!(complete("w", pages.iter()), None);
        assert_eq!(complete("wikipedia.org", pages.iter()), None);
    }
}

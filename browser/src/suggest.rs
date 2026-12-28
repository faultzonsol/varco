//! What the address field offers while one types: the pages known, the tabs open, a search.
//! All of it from this computer: nothing typed leaves it before Enter.

use std::ops::Range;

use crate::address;
use crate::store::{Known, now};

const MOST: usize = 7;
const DAY: f32 = 86_400.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Suggestion {
    Go(String),
    Search(String),
    Page(Known),
    /// A tab already on that page.
    Tab { id: u64, title: String, url: String },
}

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
pub fn suggest<'a>(typed: &str, known: impl Iterator<Item = &'a Known>, tabs: &[(u64, String, String)]) -> Vec<Suggestion> {
    let words = words(typed);
    let now = now();
    if words.is_empty() {
        return Vec::new();
    }
    let first = match address::as_url(typed) {
        Some(url) => Suggestion::Go(url),
        None => Suggestion::Search(typed.trim().trim_start_matches('?').trim().to_owned()),
    };
    // How well it fits comes first: no number of visits puts a word of a title before a site's name.
    let mut pages: Vec<(f32, f32, &Known)> = known.filter_map(|k| Some((fits(&words, k)?, weight(k, now), k))).collect();
    pages.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| a.2.url.len().cmp(&b.2.url.len())));
    let mut all = vec![first.clone()];
    for (_, _, page) in pages {
        if all.len() >= MOST {
            break;
        }
        if matches!(&first, Suggestion::Go(url) if *url == page.url) {
            continue;
        }
        all.push(match tabs.iter().find(|(_, _, url)| *url == page.url) {
            Some((id, title, url)) => Suggestion::Tab { id: *id, title: title.clone(), url: url.clone() },
            None => Suggestion::Page(page.clone()),
        });
    }
    if matches!(first, Suggestion::Go(_)) {
        all.push(Suggestion::Search(typed.trim().to_owned()));
    }
    all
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
        let all = suggest("servo", pages.iter(), &tabs);
        assert_eq!(all[0], Suggestion::Search("servo".into()));
        assert!(matches!(&all[1], Suggestion::Page(p) if p.url == "https://servo.org/"));
        assert!(matches!(all[2], Suggestion::Tab { id: 9, .. }));
        assert_eq!(all.len(), 4);
        assert_eq!(suggest("servo.org", pages.iter(), &tabs)[0], Suggestion::Go("https://servo.org/".into()));
        assert!(suggest("  ", pages.iter(), &tabs).is_empty());
        // The site of that name before a page that only speaks of it.
        let pages = [known("https://servo.org/", "Servo, written in Rust", 9, 0), known("https://www.rust-lang.org/", "Rust", 4, 0)];
        let all = suggest("rust", pages.iter(), &[]);
        assert!(matches!(&all[1], Suggestion::Page(p) if p.title == "Rust"), "{all:?}");
        let pages = [known("https://github.com/servo/servo", "With an engine", 4000, 0), known("https://en.wikipedia.org/wiki/Arch", "Arch", 3, 0)];
        let all = suggest("wi", pages.iter(), &[]);
        assert!(matches!(&all[1], Suggestion::Page(p) if p.title == "Arch"), "{all:?}");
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

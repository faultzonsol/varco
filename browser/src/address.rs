//! What is typed in the address field: where it goes, and what it may mean.

use serde::{Deserialize, Serialize};
use url::Url;

/// A site one searches with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Engine {
    pub name: String,
    /// `@keyword words` in the address field searches there.
    pub keyword: String,
    /// The address with `%s` for the words.
    pub url: String,
}

impl Engine {
    /// The search for `words`.
    pub fn search(&self, words: &str) -> String {
        let words: String = url::form_urlencoded::byte_serialize(words.trim().as_bytes()).collect();
        self.url.replace("%s", &words)
    }

    /// One the person adds, or why it can't be. `url` may come without its scheme.
    pub fn made(name: &str, keyword: &str, url: &str) -> Result<Engine, &'static str> {
        let (name, keyword, url) = (name.trim(), keyword.trim().trim_start_matches('@').to_lowercase(), url.trim());
        if name.is_empty() {
            return Err("Give it a name");
        }
        if !url.contains("%s") {
            return Err("Put %s in the address, where the words go");
        }
        let url = if url.contains("://") { url.to_owned() } else { format!("https://{url}") };
        // The words are never part of the site's name.
        let site = Url::parse(&url.replace("%s", "words")).ok().filter(|u| matches!(u.scheme(), "http" | "https") && !u.host_str().unwrap_or_default().contains("words"));
        if site.is_none() {
            return Err("That is not a web address");
        }
        let keyword = if keyword.is_empty() { name.to_lowercase() } else { keyword };
        Ok(Engine { name: name.to_owned(), keyword: keyword.split_whitespace().collect(), url })
    }
}

/// The engines that are always there: the name, the keyword, and the address with `%s` for the words.
pub const SEARCH: &[(&str, &str, &str)] = &[
    #[cfg(all(feature = "reader", not(feature = "engine"), target_os = "linux"))]
    ("DuckDuckGo", "duckduckgo", "https://html.duckduckgo.com/html/?q=%s"),
    #[cfg(not(all(feature = "reader", not(feature = "engine"), target_os = "linux")))]
    ("DuckDuckGo", "duckduckgo", "https://duckduckgo.com/?q=%s"),
    ("Google", "google", "https://www.google.com/search?q=%s"),
    ("Bing", "bing", "https://www.bing.com/search?q=%s"),
    ("Brave Search", "brave", "https://search.brave.com/search?q=%s"),
    ("Startpage", "startpage", "https://www.startpage.com/do/search?q=%s"),
    ("Ecosia", "ecosia", "https://www.ecosia.org/search?q=%s"),
    ("Wikipedia", "wikipedia", "https://en.wikipedia.org/w/index.php?search=%s"),
];

/// Those, and then the person's own.
pub fn engines(own: &[Engine]) -> Vec<Engine> {
    let ours = SEARCH.iter().map(|(name, keyword, url)| Engine { name: (*name).into(), keyword: (*keyword).into(), url: (*url).into() });
    ours.chain(own.iter().cloned()).collect()
}

/// The address `typed` is, if it is one; words to search for are not. `localhost`, an IP address
/// and a name with a port go over plain HTTP, as nothing else would answer there; any other name
/// over HTTPS.
pub fn as_url(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.starts_with('?') {
        return None;
    }
    if typed.starts_with("about:") || typed.starts_with("data:") {
        return Some(typed.to_owned());
    }
    if typed.contains("://") {
        return Url::parse(typed).ok().filter(|u| u.has_host() || u.scheme() == "file").map(|u| u.to_string());
    }
    if typed.contains(char::is_whitespace) {
        return None;
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or(typed);
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (name, true),
        Some(_) if !host.starts_with('[') => return None,
        _ => (host, false),
    };
    let ip = name.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok();
    let local = name == "localhost" || name.ends_with(".localhost") || ip;
    let last = name.rsplit('.').next().unwrap_or_default();
    let domain = name.contains('.') && !name.starts_with('.') && last.len() > 1 && last.chars().all(|c| c.is_alphabetic() || c == '-');
    if !(local || port || domain) {
        return None;
    }
    let scheme = if local || (port && !domain) { "http" } else { "https" };
    Url::parse(&format!("{scheme}://{typed}")).ok().map(|u| u.to_string())
}

/// Where `typed` goes: an address, or a search with `engine`.
pub fn resolve(typed: &str, engine: &Engine) -> String {
    as_url(typed).unwrap_or_else(|| engine.search(typed.trim().trim_start_matches('?')))
}

/// The site's name, without `www.`; "" for none.
pub fn host(url: &str) -> String {
    let host = Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
    host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
}

/// Scheme, host and port: what a permission is for.
pub fn origin(url: &str) -> String {
    Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
}

/// An address as the field shows it at rest: the site, and the rest of it, dimmer.
pub fn shown(url: &str) -> (String, String) {
    let Ok(parsed) = Url::parse(url) else { return (url.to_owned(), String::new()) };
    if !matches!(parsed.scheme(), "http" | "https") {
        return (url.to_owned(), String::new());
    }
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let rest = match &parsed[url::Position::BeforePath..] {
        "/" => String::new(),
        rest => percent(rest),
    };
    (format!("{}{port}", host(url)), rest)
}

/// A page's address in a list: without the scheme, `www.` and the last slash.
pub fn short(url: &str) -> String {
    let (host, rest) = shown(url);
    format!("{host}{}", rest.trim_end_matches('/'))
}

/// `%C3%A8` as `è`, where that is text.
fn percent(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        let hex = || u8::from_str_radix(std::str::from_utf8(after.get(..2)?).ok()?, 16).ok();
        // Only what is not ASCII: a `%2F` or a `%20` means something else once written out.
        match (b == b'%').then(hex).flatten().filter(|b| *b >= 0x80) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(b);
                rest = after;
            }
        }
    }
    let Ok(read) = String::from_utf8(bytes) else { return text.to_owned() };
    // What is not seen, or turns the order of the letters round, stays as it is written: beside
    // the site's name it could pass for another.
    let hidden = |c: char| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180e}')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}')
            || matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let mut out = String::with_capacity(read.len());
    for c in read.chars() {
        if hidden(c) {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out += &format!("%{b:02X}"));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_searches() {
        let url = |t: &str| as_url(t);
        assert_eq!(url("servo.org").as_deref(), Some("https://servo.org/"));
        assert_eq!(url("en.wikipedia.org/wiki/Arch#Types").as_deref(), Some("https://en.wikipedia.org/wiki/Arch#Types"));
        assert_eq!(url("localhost:3000/a").as_deref(), Some("http://localhost:3000/a"));
        assert_eq!(url("192.168.1.1").as_deref(), Some("http://192.168.1.1/"));
        assert_eq!(url("[::1]:8080").as_deref(), Some("http://[::1]:8080/"));
        assert_eq!(url("nas:5000").as_deref(), Some("http://nas:5000/"));
        assert_eq!(url("http://a.b/c d").as_deref(), Some("http://a.b/c%20d"));
        for words in ["rust", "what is servo.org", "3.14", "a.b.", "std::vec", "?servo.org", "", "note: this"] {
            assert_eq!(url(words), None, "{words}");
        }
        let search = if cfg!(all(feature = "reader", not(feature = "engine"), target_os = "linux")) {
            "https://html.duckduckgo.com/html/"
        } else {
            "https://duckduckgo.com/"
        };
        let engine = |n: usize| engines(&[]).swap_remove(n);
        assert_eq!(resolve("caffè & tè", &engine(0)), format!("{search}?q=caff%C3%A8+%26+t%C3%A8"));
        assert_eq!(resolve("?servo.org", &engine(1)), "https://www.google.com/search?q=servo.org");
    }

    #[test]
    fn a_search_engine_of_ones_own() {
        let crates = Engine::made(" Crates ", "@Cr", "crates.io/search?q=%s").unwrap();
        assert_eq!((crates.name.as_str(), crates.keyword.as_str()), ("Crates", "cr"));
        assert_eq!(crates.search("web view"), "https://crates.io/search?q=web+view");
        assert_eq!(Engine::made("My Docs", "", "http://nas:80/?q=%s").unwrap().keyword, "mydocs");
        for (name, url) in [("", "https://a.org/%s"), ("A", "https://a.org/"), ("A", "https://%s.org/"), ("A", "file:///%s"), ("A", "javascript://%s")] {
            assert!(Engine::made(name, "", url).is_err(), "{name} {url}");
        }
    }

    #[test]
    fn addresses_as_they_are_read() {
        assert_eq!(shown("https://www.example.com/"), ("example.com".into(), "".into()));
        assert_eq!(shown("https://it.wikipedia.org/wiki/Citt%C3%A0?a=%2F"), ("it.wikipedia.org".into(), "/wiki/Città?a=%2F".into()));
        assert_eq!(short("http://localhost:3000/docs/"), "localhost:3000/docs");
        assert_eq!(origin("https://x.com/home"), "https://x.com");
    }

    #[test]
    fn what_hides_in_an_address_is_seen() {
        assert_eq!(shown("https://a.org/caff%C3%A8").1, "/caffè");
        assert_eq!(shown("https://a.org/%E2%80%AEgro.knab").1, "/%E2%80%AEgro.knab");
        assert_eq!(shown("https://a.org/%E3%85%A4%C2%A0x").1, "/%E3%85%A4%C2%A0x");
    }
}

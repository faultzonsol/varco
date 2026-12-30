//! What a message says, as Markdown a window can draw: links stay links, and nothing is fetched. Pictures, scripts and
//! styles are left out, so opening a message tells its sender nothing.
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// Deeper than any real message: past it only the text is kept.
const DEPTH: usize = 160;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub body: String,
    /// The earlier messages a reply carries at its end.
    pub quoted: Option<String>,
}

impl Rendered {
    fn new(body: String, quoted: String) -> Self {
        let (body, quoted) = (body.trim().to_owned(), quoted.trim().to_owned());
        // A message that is all quote is shown whole.
        if body.is_empty() { Self { body: quoted, quoted: None } } else { Self { body, quoted: (!quoted.is_empty()).then_some(quoted) } }
    }
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '&' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
}

/// What would start a list or a heading at the start of a line.
fn escape_line(text: &str, out: &mut String) {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if text.starts_with(['-', '+', '=']) {
        out.push('\\');
        escape(text, out);
    } else if digits > 0 && text[digits..].starts_with(['.', ')']) {
        out.push_str(&text[..digits]);
        out.push('\\');
        escape(&text[digits..], out);
    } else {
        escape(text, out);
    }
}

/// Only these open from a message.
pub fn allowed(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|scheme| url.starts_with(scheme))
}

fn target(url: &str) -> String {
    url.trim().chars().filter(|c| !c.is_control()).map(|c| match c {
        '<' => "%3C".into(),
        '>' => "%3E".into(),
        '\\' => "%5C".into(),
        ' ' => "%20".into(),
        c => c.to_string(),
    }).collect()
}

/// The site an address opens, read as a browser does: it forgives a tab in the name, a third slash and a backslash.
fn host(url: &str) -> Option<String> {
    let url = url::Url::parse(url.trim()).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

/// The sites a text names, with or without `https://`.
fn named(text: &str) -> impl Iterator<Item = String> {
    // What is not seen does not make another name.
    let text: String = text.chars().filter(|c| !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}')).collect();
    let words: Vec<String> = text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned()).collect();
    words.into_iter().filter_map(|word| {
        let site = if word.contains("://") { host(&word) } else { host(&format!("https://{word}")) }?;
        let (name, end) = site.rsplit_once('.')?;
        // A file's name is not a site.
        let file = ["pdf", "docx", "xlsx", "pptx", "txt", "csv", "jpg", "jpeg", "png", "gif", "js", "html"].contains(&end);
        (!name.is_empty() && end.len() > 1 && !file && !end.bytes().all(|b| b.is_ascii_digit())).then_some(site)
    })
}

/// Whether a page has more than its plain text: styles, links under words, pictures.
pub(crate) fn says_more(source: &str, shown: &Rendered, text: &str) -> bool {
    // The two break lines and mark quotes in their own ways.
    let bare = |r: &Rendered| [Some(&r.body), r.quoted.as_ref()].into_iter().flatten().flat_map(|t| t.chars()).filter(|c| !c.is_whitespace() && !matches!(c, '\\' | '>')).collect::<String>();
    source.to_ascii_lowercase().contains("<img") || bare(shown) != bare(&plain(text))
}

fn link(label: &str, url: &str, out: &mut String) {
    out.push('[');
    escape(label, out);
    out.push_str("](<");
    out.push_str(&target(url));
    out.push_str(">)");
    // A link that names one site and opens another says so.
    if let Some(real) = host(&target(url))
        && named(label).any(|shown| shown != real && !real.ends_with(&format!(".{shown}")))
    {
        out.push_str(" (opens ");
        escape(&real, out);
        out.push(')');
    }
}

fn plain_line(line: &str, out: &mut String) {
    let indent = line.len() - line.trim_start().len();
    out.extend(line[..indent].chars().map(|_| '\u{a0}'));
    let mut rest = &line[indent..];
    let mut start = true;
    while let Some(at) = ["https://", "http://"].iter().filter_map(|s| rest.find(s)).min() {
        let (before, url) = rest.split_at(at);
        let end = url.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).unwrap_or(url.len());
        let mut url = &url[..end];
        while let Some(last) = url.chars().last()
            && (matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | ']') || last == ')' && !url.contains('('))
        {
            url = &url[..url.len() - last.len_utf8()];
        }
        if start { escape_line(before, out) } else { escape(before, out) }
        link(url, url, out);
        start = false;
        rest = &rest[at + url.len()..];
    }
    if start { escape_line(rest, out) } else { escape(rest, out) }
}

fn plain_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut before = None;
    for line in lines {
        let mut depth = 0;
        let mut text = *line;
        while let Some(rest) = text.strip_prefix('>') {
            depth += 1;
            text = rest.strip_prefix(' ').unwrap_or(rest);
        }
        let marks = "> ".repeat(depth.min(8));
        if before.is_some_and(|d| d != depth) {
            out.push('\n');
        }
        before = Some(depth);
        out.push_str(&marks);
        if !text.trim().is_empty() {
            plain_line(text.trim_end(), &mut out);
            out.push_str("  ");
        }
        out.push('\n');
    }
    out
}

pub fn plain(text: &str) -> Rendered {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let last = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
    let mut from = last;
    while from > 0 && (lines[from - 1].starts_with('>') || lines[from - 1].trim().is_empty()) {
        from -= 1;
    }
    if !lines[from..last].iter().any(|l| l.starts_with('>')) {
        from = last;
    }
    // The line that introduces the quote goes with it.
    if from < last && from > 0 && lines[from - 1].trim_end().ends_with(':') {
        from -= 1;
        if from > 0 && !lines[from].trim_start().starts_with("On ") && lines[from - 1].starts_with("On ") {
            from -= 1;
        }
    }
    Rendered::new(plain_lines(&lines[..from]), plain_lines(&lines[from..last]))
}

#[derive(Default)]
struct Out {
    text: String,
    /// 0 none, 1 a new line, 2 a new paragraph.
    pending: u8,
    space: bool,
}

impl Out {
    fn gap(&mut self, level: u8) {
        if !self.text.is_empty() {
            self.pending = self.pending.max(level);
        }
        self.space = false;
    }

    fn settle(&mut self) -> bool {
        let start = self.text.is_empty() || self.pending > 0;
        match std::mem::take(&mut self.pending) {
            0 if self.space && !self.text.is_empty() => self.text.push(' '),
            0 => {}
            1 => self.text.push_str("  \n"),
            _ => self.text.push_str("\n\n"),
        }
        self.space = false;
        start
    }

    fn words(&mut self, text: &str) {
        let mut first = true;
        for word in text.split(|c: char| c.is_whitespace() && c != '\u{a0}').filter(|w| !w.is_empty()) {
            // Invisible padding that newsletters put after their first line.
            let word: String = word.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{34f}' | '\u{ad}' | '\u{feff}' | '\u{2060}')).collect();
            if word.trim_matches('\u{a0}').is_empty() {
                self.space = true;
                continue;
            }
            self.space |= !first || text.starts_with(char::is_whitespace);
            first = false;
            if self.settle() { escape_line(&word, &mut self.text) } else { escape(&word, &mut self.text) }
        }
        self.space |= text.ends_with(char::is_whitespace);
    }

    /// Markdown made apart, put in as a piece of the line.
    fn inline(&mut self, piece: &str) {
        if !piece.is_empty() {
            self.settle();
            self.text.push_str(piece);
        }
    }

    fn block(&mut self, piece: &str) {
        if !piece.trim().is_empty() {
            self.gap(2);
            self.settle();
            self.text.push_str(piece.trim_end());
            self.gap(2);
        }
    }
}

struct Html {
    quoted: String,
    bold: bool,
}

fn attribute(node: &Handle, wanted: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else { return None };
    attrs.borrow().iter().find(|a| &*a.name.local == wanted).map(|a| a.value.to_string())
}

fn hidden(node: &Handle) -> bool {
    attribute(node, "style").is_some_and(|style| {
        let style: String = style.to_lowercase().split_whitespace().collect();
        style.contains("display:none") || style.contains("visibility:hidden")
    }) || attribute(node, "hidden").is_some()
}

fn text_of(node: &Handle, depth: usize, out: &mut String) {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow()),
        NodeData::Element { name, .. } if matches!(&*name.local, "script" | "style" | "head" | "title" | "template") => return,
        NodeData::Element { name, .. } if &*name.local == "img" => out.push_str(&attribute(node, "alt").unwrap_or_default()),
        NodeData::Element { name, .. } if matches!(&*name.local, "br" | "div" | "p" | "td" | "tr" | "li") => out.push(' '),
        _ => {}
    }
    if depth < DEPTH {
        for child in node.children.borrow().iter() {
            text_of(child, depth + 1, out);
        }
    }
}

impl Html {
    fn children(&mut self, node: &Handle, depth: usize, out: &mut Out) {
        for child in node.children.borrow().iter() {
            self.node(child, depth + 1, out);
        }
    }

    fn apart(&mut self, node: &Handle, depth: usize) -> String {
        let mut out = Out::default();
        self.children(node, depth, &mut out);
        out.text
    }

    fn node(&mut self, node: &Handle, depth: usize, out: &mut Out) {
        if depth > DEPTH {
            return;
        }
        let tag = match &node.data {
            NodeData::Text { contents } => return out.words(&contents.borrow()),
            NodeData::Element { name, .. } => name.local.to_string(),
            NodeData::Document => return self.children(node, depth, out),
            _ => return,
        };
        if hidden(node) {
            return;
        }
        match tag.as_str() {
            "script" | "style" | "head" | "title" | "template" | "noscript" | "svg" | "object" | "iframe" | "select" | "button" | "input" | "textarea" => {}
            "br" => out.gap(if out.pending == 1 { 2 } else { 1 }),
            "hr" => out.block("---"),
            "a" => match attribute(node, "href").filter(|url| allowed(url)) {
                Some(url) => {
                    let mut label = String::new();
                    text_of(node, depth, &mut label);
                    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !label.is_empty() {
                        let mut piece = String::new();
                        link(&label, &url, &mut piece);
                        out.inline(&piece);
                    }
                }
                None => self.children(node, depth, out),
            },
            "b" | "strong" if !self.bold => {
                self.bold = true;
                let piece = self.apart(node, depth);
                self.bold = false;
                if piece.contains('\n') || piece.is_empty() { out.inline(&piece) } else { out.inline(&format!("**{piece}**")) }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.bold = true;
                let piece = self.apart(node, depth).split_whitespace().collect::<Vec<_>>().join(" ");
                self.bold = false;
                if !piece.is_empty() {
                    let marks = if matches!(tag.as_str(), "h1" | "h2") { "###" } else { "####" };
                    out.block(&format!("{marks} {piece}"));
                }
            }
            "ul" | "ol" => {
                let mut list = String::new();
                for (i, item) in node.children.borrow().iter().filter(|n| matches!(&n.data, NodeData::Element { name, .. } if &*name.local == "li")).enumerate() {
                    let piece = self.apart(item, depth);
                    if piece.trim().is_empty() {
                        continue;
                    }
                    let mark = if tag == "ol" { format!("{}. ", i + 1) } else { "- ".into() };
                    let indent = " ".repeat(mark.len());
                    for (n, line) in piece.trim().lines().enumerate() {
                        list.push_str(if n == 0 { &mark } else if line.is_empty() { "" } else { &indent });
                        list.push_str(line);
                        list.push('\n');
                    }
                }
                out.block(&list);
            }
            "pre" => {
                let mut text = String::new();
                text_of(node, depth, &mut text);
                out.block(&plain_lines(&text.lines().collect::<Vec<_>>()));
            }
            "blockquote" => {
                let piece = self.apart(node, depth);
                let quote: String = piece.trim().lines().map(|l| format!("> {l}\n")).collect();
                if attribute(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("cite")) && !quote.is_empty() {
                    self.quoted.push_str(&quote);
                    self.quoted.push('\n');
                } else {
                    out.block(&quote);
                }
            }
            "div" if attribute(node, "class").is_some_and(|c| c.split_whitespace().any(|c| c == "gmail_quote")) => {
                let piece = self.apart(node, depth);
                self.quoted.insert_str(0, "\n\n");
                self.quoted.insert_str(0, &piece);
            }
            "p" | "table" | "section" | "article" | "header" | "footer" | "dl" | "figure" | "center" => {
                out.gap(2);
                self.children(node, depth, out);
                out.gap(2);
            }
            "div" | "tr" | "dt" | "dd" | "li" | "address" | "main" => {
                out.gap(1);
                self.children(node, depth, out);
                out.gap(1);
            }
            "td" | "th" => {
                out.space = true;
                self.children(node, depth, out);
                out.space = true;
            }
            _ => self.children(node, depth, out),
        }
    }
}

/// Whether tags lie in each other far beyond what any page does. Reading those takes the parser time that grows with the
/// square of their number: such a message is made to stop Mail, and only its words are taken.
fn abusive(source: &str) -> bool {
    let (mut open, bytes) = (0usize, source.as_bytes());
    for (at, _) in bytes.iter().enumerate().filter(|(_, b)| **b == b'<') {
        match bytes.get(at + 1) {
            Some(b'/') => open = open.saturating_sub(1),
            // These two hold nothing, and a long message has thousands.
            _ if bytes[at..].get(1..3).is_some_and(|tag| tag.eq_ignore_ascii_case(b"br") || tag.eq_ignore_ascii_case(b"im")) => {}
            Some(c) if c.is_ascii_alphabetic() => open += 1,
            _ => {}
        }
        if open > 6000 {
            return true;
        }
    }
    false
}

pub fn html(source: &str) -> Rendered {
    if abusive(source) {
        return plain(&mail_parser::html_to_text(source));
    }
    let dom = parse_document(RcDom::default(), Default::default()).one(source);
    let mut html = Html { quoted: String::new(), bold: false };
    let mut out = Out::default();
    html.node(&dom.document, 0, &mut out);
    Rendered::new(out.text, html.quoted)
}

/// The words of a page without its links, for a preview.
pub(crate) fn html_words(source: &str) -> String {
    if abusive(source) {
        return mail_parser::html_to_text(source);
    }
    let dom = parse_document(RcDom::default(), Default::default()).one(source);
    let mut out = String::new();
    visible(&dom.document, 0, &mut out);
    out
}

fn visible(node: &Handle, depth: usize, out: &mut String) {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow()),
        NodeData::Element { name, .. } if matches!(&*name.local, "script" | "style" | "head" | "title" | "template") => return,
        NodeData::Element { name, .. } if !matches!(&*name.local, "a" | "b" | "strong" | "i" | "em" | "span" | "font" | "u") => out.push(' '),
        _ => {}
    }
    if depth < DEPTH {
        for child in node.children.borrow().iter() {
            visible(child, depth + 1, out);
        }
    }
}

/// The start of a message, on one line, for a list.
pub fn preview(text: &str) -> String {
    let mut out = String::new();
    for word in text.lines().filter(|l| !l.starts_with('>')).flat_map(str::split_whitespace) {
        let word: String = word.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{34f}' | '\u{ad}' | '\u{feff}')).collect();
        if word.is_empty() || word.chars().all(|c| matches!(c, '-' | '=' | '_' | '*')) {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
        if out.chars().count() >= 160 {
            break;
        }
    }
    out.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_keeps_its_lines_links_and_quotes() {
        let got = plain("Hi *Ada*,\r\n\r\n1. see https://example.org/a_b.\r\n- done\r\n\r\nOn Monday Bob wrote:\r\n> old\r\n>> older\r\n");
        assert_eq!(got.body, "Hi \\*Ada\\*,  \n\n1\\. see [https://example.org/a\\_b](<https://example.org/a_b>).  \n\\- done");
        assert_eq!(got.quoted.as_deref(), Some("On Monday Bob wrote:  \n\n> old  \n\n> > older"));
        assert_eq!(plain("> only a quote").quoted, None);
    }

    #[test]
    fn html_keeps_links_and_structure_and_drops_what_calls_home() {
        let got = html(
            "<style>p{}</style><div style='display: none'>preheader</div><h1>Your <b>order</b></h1><p>It ships <b>today</b>,&nbsp;Ada.<br>Bye</p>\
             <table><tr><td><img src='https://t.example/x.gif'><a href='https://shop.example/o?a=1&amp;b=2'>Track <i>it</i></a></td></tr></table>\
             <ul><li>one</li><li>two<ul><li>deep</li></ul></li></ul><script>x()</script><blockquote type=cite><p>before</p></blockquote>",
        );
        assert_eq!(
            got.body,
            "### Your order\n\nIt ships **today**,\u{a0}Ada.  \nBye\n\n[Track it](<https://shop.example/o?a=1&b=2>)\n\n- one\n- two\n\n  - deep"
        );
        assert_eq!(got.quoted.as_deref(), Some("> before"));
    }

    #[test]
    fn a_link_that_pretends_to_be_another_site_says_where_it_goes() {
        assert!(html("<a href='https://evil.example/'>www.bank.example</a>").body.ends_with("(opens evil.example)"));
        assert!(!html("<a href='https://login.bank.example/'>bank.example</a>").body.contains("opens"));
        for url in ["https://evil.example/x", "https://evil.example\t/x", "https:///evil.example/x", "https://bank.example@evil.example/"] {
            for said in ["www.bank.example", "Go to bank.example now", "https://bank.example/login", "bank\u{200b}.example"] {
                let got = html(&format!("<a href=\"{url}\">{said}</a>")).body;
                assert!(got.contains("(opens evil"), "{said:?} to {url:?} is shown as {got}");
            }
        }
        assert!(!html("<a href='https://example.org/'>See plan.pdf, version 2.10</a>").body.contains("opens"));
        assert_eq!(html("<a href='javascript:x()'>press</a>").body, "press");
        assert!(allowed(" HTTPS://a.example") && !allowed("file:///etc/passwd"));
    }

    #[test]
    fn nesting_beyond_reason_does_not_overflow() {
        assert_eq!(html(&format!("{}Hello", "<div><b>".repeat(20_000))).body.trim(), "Hello");
        assert_eq!(preview("Hello\u{200c} \u{200c}\n> quoted\n----\n  world"), "Hello world");
    }
}

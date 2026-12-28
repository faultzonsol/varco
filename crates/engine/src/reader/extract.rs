//! Read a single token stream. No DOM, tree walk, scripts or subresource requests.

use super::form::{Form, Forms};
use html5ever::LocalName;
use html5ever::tokenizer::states::{Rawtext, Rcdata, ScriptData};
use html5ever::tokenizer::{BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer};
use url::Url;

pub(super) const MAX_BLOCKS: usize = 512;
pub(super) const MAX_BYTES: usize = 128 * 1024;
pub(super) const MAX_TEXT: usize = 4096;
pub(super) const MAX_LABEL: usize = 512;
pub(super) const MAX_URL: usize = 2048;
pub(super) const MAX_LINKS: usize = 128;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Block {
    Title(String),
    Heading(String),
    Text(String),
    Link { label: String, url: String },
    Form(Form),
}

impl Block {
    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Title(s) | Self::Heading(s) | Self::Text(s) => s.len(),
            Self::Link { label, url } => label.len() + url.len(),
            Self::Form(form) => form.bytes(),
        }
    }
}

pub(super) fn extract(html: &str, base: &Url) -> Vec<Block> {
    if html.len() > super::BODY_LIMIT { return Vec::new() }
    let mut input = BufferQueue::default();
    input.push_back(html.into());
    let mut tokenizer = Tokenizer::new(Reader {
        base, blocks: Vec::new(), bytes: 0, skip: None, in_head: false,
        kind: Kind::Text, text: String::new(), outside_link: false,
        anchor: None, links: Vec::new(), link_count: 0, forms: Forms::default(),
    }, Default::default());
    let _ = tokenizer.feed(&mut input);
    tokenizer.end();
    tokenizer.sink.blocks
}

enum Kind {
    Title,
    Heading,
    Text,
}

struct Anchor {
    url: String,
    label: String,
    fallback: String,
}

struct Reader<'a> {
    base: &'a Url,
    blocks: Vec<Block>,
    bytes: usize,
    // Only the outermost skipped element and nested occurrences of its name matter.
    skip: Option<(LocalName, usize)>,
    in_head: bool,
    kind: Kind,
    text: String,
    outside_link: bool,
    anchor: Option<Anchor>,
    links: Vec<Block>,
    link_count: usize,
    forms: Forms,
}

pub(super) fn attr<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attrs.iter().find(|a| &*a.name.local == name).map(|a| &*a.value)
}

fn hidden(tag: &Tag) -> bool {
    attr(tag, "hidden").is_some() || attr(tag, "inert").is_some()
        || (&*tag.name == "fieldset" && attr(tag, "disabled").is_some())
        || attr(tag, "aria-hidden").is_some_and(|s| s.trim().eq_ignore_ascii_case("true"))
        || attr(tag, "style").is_some_and(|style| style.split(';').any(|rule| {
            let Some((key, value)) = rule.split_once(':') else { return false };
            let value = value.split('!').next().unwrap_or_default().trim();
            (key.trim().eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none"))
                || (key.trim().eq_ignore_ascii_case("visibility") && value.eq_ignore_ascii_case("hidden"))
        }))
}

// Character references and inline markup can split a word across tokenizer calls.
pub(super) fn append(text: &mut String, input: &str, limit: usize) {
    for mut ch in input.chars() {
        if ch.is_whitespace() {
            if text.is_empty() || text.ends_with(' ') { continue }
            ch = ' ';
        } else if ch.is_control() {
            continue;
        }
        if text.len() + ch.len_utf8() > limit { break }
        text.push(ch);
    }
}

fn anchor(tag: &Tag, base: &Url) -> Option<Anchor> {
    let href = attr(tag, "href")?.trim();
    if href.is_empty() || href.starts_with('#') || href.len() > MAX_URL { return None }
    let url = super::checked(base.join(href).ok()?).ok()?;
    let mut fallback = String::new();
    if let Some(label) = attr(tag, "aria-label").or_else(|| attr(tag, "title")) {
        append(&mut fallback, label, MAX_LABEL);
    }
    Some(Anchor { url: url.into(), label: String::new(), fallback })
}

impl Reader<'_> {
    fn push(&mut self, block: Block) {
        let bytes = block.bytes();
        if self.blocks.len() < MAX_BLOCKS && self.bytes + bytes <= MAX_BYTES {
            self.bytes += bytes;
            self.blocks.push(block);
        }
    }

    fn finish_link(&mut self) {
        if let Some(Anchor { url, label, fallback }) = self.anchor.take() {
            let mut label = if label.is_empty() { fallback } else { label };
            if label.ends_with(' ') { label.pop(); }
            if !label.is_empty() {
                self.links.push(Block::Link { label, url });
                self.link_count += 1;
            }
        }
    }

    fn flush(&mut self) {
        // Keep a sentence intact. Its links follow it, without duplicating a list of bare links.
        let mut text = std::mem::take(&mut self.text);
        if text.ends_with(' ') { text.pop(); }
        if !text.is_empty() {
            match self.kind {
                Kind::Title => self.push(Block::Title(text)),
                Kind::Heading => self.push(Block::Heading(text)),
                Kind::Text if self.outside_link => self.push(Block::Text(text)),
                Kind::Text => {}
            }
        }
        for link in std::mem::take(&mut self.links) {
            self.push(link);
        }
        self.outside_link = false;
        self.kind = Kind::Text;
    }

    fn tag(&mut self, tag: Tag) -> TokenSinkResult<()> {
        let name = &*tag.name;
        let start = tag.kind == StartTag;
        // A '<' in script or CSS must never be treated as the start of another tag.
        let mode = if start {
            match name {
                "script" => TokenSinkResult::RawData(ScriptData),
                "style" | "noscript" | "iframe" | "noembed" | "xmp" => TokenSinkResult::RawData(Rawtext),
                "title" | "textarea" => TokenSinkResult::RawData(Rcdata),
                _ => TokenSinkResult::Continue,
            }
        } else {
            TokenSinkResult::Continue
        };
        // In HTML, a trailing slash does not close a script, style or other raw-text element.
        let closed = tag.self_closing && matches!(mode, TokenSinkResult::Continue);
        if let Some((outer, depth)) = &mut self.skip {
            if *outer == tag.name {
                if start && !closed { *depth += 1 }
                else if !start {
                    *depth -= 1;
                    if *depth == 0 { self.skip = None }
                }
            }
            return mode;
        }
        if name == "head" {
            self.in_head = start;
        } else if start && !matches!(name, "html" | "base" | "link" | "meta" | "title" | "noscript" | "style" | "script" | "template") {
            self.in_head = false;
        }
        let void = matches!(name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link"
            | "meta" | "param" | "source" | "track" | "wbr");
        if start && (hidden(&tag) || matches!(name, "script" | "style" | "template" | "noscript" | "iframe"
            | "svg" | "math" | "canvas" | "audio" | "video" | "object" | "noembed" | "textarea" | "select" | "xmp"))
        {
            if !void && !closed { self.skip = Some((tag.name, 1)) }
            return mode;
        }

        match name {
            "form" => {
                self.finish_link();
                self.flush();
                if start {
                    self.forms.start(&tag, self.base);
                } else if let Some(form) = self.forms.finish() {
                    self.push(Block::Form(form));
                }
            }
            "input" | "button" => self.forms.control(&tag),
            "a" => {
                self.finish_link();
                if start && self.link_count < MAX_LINKS {
                    self.anchor = anchor(&tag, self.base);
                }
            }
            "img" if start => {
                if let Some(link) = &mut self.anchor && link.fallback.is_empty() && let Some(alt) = attr(&tag, "alt") {
                    append(&mut link.fallback, alt, MAX_LABEL);
                }
            }
            "title" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                if start {
                    self.kind = if name == "title" { Kind::Title } else { Kind::Heading };
                }
            }
            "body" | "address" | "article" | "aside" | "blockquote" | "br" | "dd" | "div" | "dt" | "figcaption"
            | "figure" | "footer" | "header" | "hr" | "li" | "main" | "nav" | "p" | "pre" | "section"
            | "table" | "td" | "th" | "tr" => self.flush(),
            _ => {}
        }
        mode
    }
}

impl TokenSink for Reader<'_> {
    type Handle = ();

    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        if self.blocks.len() == MAX_BLOCKS || self.bytes == MAX_BYTES { return TokenSinkResult::Continue }
        match token {
            Token::TagToken(tag) => return self.tag(tag),
            Token::CharacterTokens(data) if self.skip.is_none() && (!self.in_head || matches!(self.kind, Kind::Title)) => {
                if self.forms.button_text(&data) { return TokenSinkResult::Continue }
                let limit = if matches!(self.kind, Kind::Text) { MAX_TEXT } else { MAX_LABEL };
                append(&mut self.text, &data, limit);
                if let Some(link) = &mut self.anchor {
                    append(&mut link.label, &data, MAX_LABEL);
                } else if !data.trim().is_empty() {
                    self.outside_link = true;
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }

    fn end(&mut self) {
        self.finish_link();
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Block::{Heading, Link, Text, Title};

    fn read(html: &str) -> Vec<Block> {
        extract(html, &Url::parse("https://example.org/news/today").unwrap())
    }

    #[test]
    fn inline_markup_entities_and_links_keep_sentences_intact() {
        let html = r#"<head><title>Caffè &amp; tè</title></head>
            <h2>  An&nbsp;ex<em>am</em>ple </h2>
            <p>Read   <a href="../one?q=a&amp;b=c" title="ignored">this <strong>story</strong></a>
            today.</p>More<br>text"#;
        assert_eq!(read(html), [
            Title("Caffè & tè".into()),
            Heading("An example".into()),
            Text("Read this story today.".into()),
            Link { label: "this story".into(), url: "https://example.org/one?q=a&b=c".into() },
            Text("More".into()), Text("text".into()),
        ]);
    }

    #[test]
    fn linked_images_and_standalone_navigation_have_one_label_each() {
        let html = r#"<nav>
            <a href="//example.net/path"><img alt="Next" src="/image"></a>
            <a href="./" aria-label=" Back  to   news "></a>
            <a href="/abc"><span>Index</span></a>
        </nav>"#;
        assert_eq!(read(html), [
            Link { label: "Next".into(), url: "https://example.net/path".into() },
            Link { label: "Back to news".into(), url: "https://example.org/news/".into() },
            Link { label: "Index".into(), url: "https://example.org/abc".into() },
        ]);
    }

    #[test]
    fn skips_raw_text_hidden_subtrees_and_inert_content() {
        let html = r#"<head><script>document.write('<a href="/bad">bad</a>')</script>
            <style/>p:before { content: '<p>bad'; }</style>
            <p>Here <span hidden><span>nothing</span> nothing</span> is
            <template><div>nothing</div></template><input hidden>
            <svg><title>unrelated</title></svg><svg/>
            <div aria-hidden="true"><div>inside</div>outside</div>
            <div style="color: red; display: none !important">hidden</div>
            <noscript>message</noscript><!-- comment --><p>the end"#;
        assert_eq!(read(html), [Text("Here is".into()), Text("the end".into())]);
    }

    #[test]
    fn unusable_destinations_leave_readable_text_without_actions() {
        for href in ["", "#top", "http://example.org/", "javascript:void(0)", "data:text/plain,x", "file:///tmp/a",
            "mailto:example@example.org", "//u@example.org/", "https://u:pw@example.org", "https://:pw@example.org"]
        {
            assert_eq!(read(&format!(r#"<p><a href="{href}">Article</a></p>"#)), [Text("Article".into())]);
        }
        let huge = "x".repeat(MAX_URL);
        assert_eq!(read(&format!(r#"<a href="{huge}">Long</a>"#)), [Text("Long".into())]);
    }

    #[test]
    fn handles_missing_end_tags_and_deeply_nested_input_without_a_tree() {
        let html = format!("<head><title>Title</title><p>{}ok<p>next<a href='/'>home", "<span>".repeat(100_000));
        assert_eq!(read(&html), [
            Title("Title".into()), Text("ok".into()), Text("nexthome".into()),
            Link { label: "home".into(), url: "https://example.org/".into() },
        ]);
    }

    #[test]
    fn bounds_block_count_labels_text_and_total_output_in_bytes() {
        assert_eq!(read(&"<p>item".repeat(2000)).len(), MAX_BLOCKS);
        let text = "語".repeat(MAX_TEXT);
        let blocks = read(&format!("<title>{text}</title><h1>{text}</h1><a href='/'>{text}</a><p>{text}"));
        assert!(matches!(&blocks[..], [Title(t), Heading(h), Link { label: l, .. }, Text(p)]
            if t.len() <= MAX_LABEL && h.len() <= MAX_LABEL && l.len() <= MAX_LABEL && p.len() <= MAX_TEXT));
        let many = read(&format!("<p>{}", "a".repeat(MAX_TEXT)).repeat(100));
        assert_eq!(many.iter().map(Block::bytes).sum::<usize>(), MAX_BYTES);
        assert!(read(&"x".repeat(2 * 1024 * 1024 + 1)).is_empty());
    }
}

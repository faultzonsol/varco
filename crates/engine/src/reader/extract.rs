//! Read a single token stream. No DOM, tree walk, scripts or subresource requests.

mod elements;
mod resources;

use elements::{Containers, Meta};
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
pub(super) const MAX_IMAGES: usize = 8;
pub(super) const MAX_STYLESHEETS: usize = 2;
pub(super) const MAX_STYLE_BYTES: usize = 32 * 1024;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Block {
    Policy,
    Title(String),
    Heading(String),
    Text(String),
    Link { label: String, url: String },
    Form(Form),
    Image { url: String, alt: String, width: Option<u32>, height: Option<u32>, link: Option<String> },
    Stylesheet(String),
    Style(String),
    Element {
        tag: String, id: String, class: String, style: String,
        text: Option<String>, url: Option<String>,
    },
    End(String),
}

impl Block {
    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Policy => 0,
            Self::Title(s) | Self::Heading(s) | Self::Text(s) => s.len(),
            Self::Link { label, url } => label.len() + url.len(),
            Self::Form(form) => form.bytes(),
            Self::Image { url, alt, link, .. } => url.len() + alt.len() + link.as_ref().map_or(0, String::len),
            Self::Stylesheet(url) => url.len(),
            Self::Style(css) => css.len(),
            Self::Element { tag, id, class, style, text, url } =>
                tag.len() + id.len() + class.len() + style.len()
                    + text.as_ref().map_or(0, String::len) + url.as_ref().map_or(0, String::len),
            Self::End(tag) => tag.len(),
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
        images: 0, sheets: 0, css: None, style_bytes: 0,
        containers: Containers::default(), meta: None,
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
    image_alt: Option<String>,
    meta: Option<Meta>,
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
    images: usize,
    sheets: usize,
    css: Option<String>,
    style_bytes: usize,
    containers: Containers,
    meta: Option<Meta>,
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

fn anchor(tag: &Tag, base: &Url, meta: Option<Meta>) -> Option<Anchor> {
    let href = attr(tag, "href")?.trim();
    if href.is_empty() || href.starts_with('#') || href.len() > MAX_URL { return None }
    let url = super::checked(base.join(href).ok()?).ok()?;
    let mut fallback = String::new();
    if let Some(label) = attr(tag, "aria-label").or_else(|| attr(tag, "title")) {
        append(&mut fallback, label, MAX_LABEL);
    }
    Some(Anchor { url: url.into(), label: String::new(), fallback, image_alt: None, meta })
}

impl Reader<'_> {
    fn text_limit(&self) -> usize {
        if matches!(self.kind, Kind::Text) { MAX_TEXT } else { MAX_LABEL }
    }

    fn accepts(&self, count: usize, bytes: usize) -> bool {
        self.blocks.len() + self.containers.ends + count <= MAX_BLOCKS && self.bytes + bytes <= MAX_BYTES
    }

    fn push(&mut self, mut block: Block) {
        // Link metadata can wait in a paragraph while other styles are emitted.
        if let Block::Element { style, .. } = &mut block && self.style_bytes + style.len() > MAX_STYLE_BYTES {
            style.clear();
        }
        let bytes = block.bytes();
        if self.accepts(1, bytes) {
            if let Block::Style(style) | Block::Element { style, .. } = &block {
                self.style_bytes += style.len();
            }
            self.bytes += bytes;
            self.blocks.push(block);
        }
    }

    fn finish_link(&mut self) {
        if let Some(Anchor { url, label, fallback, image_alt, meta }) = self.anchor.take() {
            let mut label = if label.is_empty() && image_alt.is_none() { fallback } else { label };
            if label.ends_with(' ') { label.pop(); }
            if !label.is_empty() && image_alt.as_ref() != Some(&label) && self.link_count < MAX_LINKS {
                self.links.push(if let Some(meta) = meta {
                    meta.element(Some(label), Some(url))
                } else {
                    Block::Link { label, url }
                });
                self.link_count += 1;
            }
        }
    }

    fn flush(&mut self) {
        // Keep a sentence intact. Its links follow it, without duplicating a list of bare links.
        let mut text = std::mem::take(&mut self.text);
        if text.ends_with(' ') { text.pop(); }
        let meta = self.meta.take();
        if !text.is_empty() && (self.outside_link || !matches!(self.kind, Kind::Text)) {
            let block = if let Some(meta) = meta {
                meta.element(Some(text), None)
            } else {
                match self.kind {
                    Kind::Title => Block::Title(text),
                    Kind::Heading => Block::Heading(text),
                    Kind::Text => Block::Text(text),
                }
            };
            self.push(block);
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
                    if *depth == 0 {
                        self.skip = None;
                        if name == "style" { self.finish_style() }
                    }
                }
            }
            return mode;
        }
        if start && name == "meta" && attr(&tag, "http-equiv")
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("content-security-policy"))
            && !self.blocks.contains(&Block::Policy) {
            self.push(Block::Policy);
        }
        if name == "head" {
            self.in_head = start;
        } else if start && !matches!(name, "html" | "base" | "link" | "meta" | "title" | "noscript" | "style" | "script" | "template") {
            self.in_head = false;
        }
        let void = matches!(name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link"
            | "meta" | "param" | "source" | "track" | "wbr");
        let invisible = start && hidden(&tag);
        if start && name == "style" && !invisible {
            self.start_style(&tag);
        }
        if start && (invisible || matches!(name, "script" | "style" | "template" | "noscript" | "iframe"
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
                    self.anchor = anchor(&tag, self.base, self.metadata(&tag));
                }
            }
            "link" if start => self.stylesheet(&tag),
            "img" if start => self.image(&tag),
            "title" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                if start && name == "title" {
                    self.kind = Kind::Title;
                } else if start {
                    self.meta = self.metadata(&tag);
                    if name != "p" { self.kind = Kind::Heading }
                }
            }
            "article" | "aside" | "div" | "footer" | "header" | "main" | "nav" | "section" => {
                self.flush();
                if start { self.open(&tag) }
                if !start || closed { self.close(&tag.name) }
            }
            "body" | "address" | "blockquote" | "br" | "dd" | "dt" | "figcaption"
            | "figure" | "hr" | "li" | "pre" | "table" | "td" | "th" | "tr" => self.flush(),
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
            Token::CharacterTokens(data) if self.css.is_some() => {
                let css = self.css.as_mut().unwrap();
                let remaining = MAX_STYLE_BYTES - self.style_bytes - css.len();
                css.push_str(&data[..data.floor_char_boundary(remaining)]);
            }
            Token::CharacterTokens(data) if self.skip.is_none() && (!self.in_head || matches!(self.kind, Kind::Title)) => {
                if self.forms.button_text(&data) { return TokenSinkResult::Continue }
                let limit = self.text_limit();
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
        self.close_to(0);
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
            Block::Image { url: "https://example.org/image".into(), alt: "Next".into(), width: None, height: None,
                link: Some("https://example.net/path".into()) },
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
        let p = |s: &str| Block::Element {
            tag: "p".into(), id: String::new(), class: String::new(), style: String::new(), text: Some(s.into()), url: None,
        };
        assert_eq!(read(html), [
            Block::Style("p:before { content: '<p>bad'; }".into()), p("Here is"), p("the end"),
        ]);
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
    #[test]
    fn only_bounded_visible_same_origin_images_are_candidates() {
        let html = r#"<img src="../photo.JpEg?size=2&amp;crop=yes#x" width="640" height="480" alt="Mare &amp; sole">
            <img src="/other.png" hidden><div aria-hidden="true"><img src="/other.png"></div>
            <img src="p.png" width=1><img src="p.png" height=0><img src="/p" style="width: 1px !important">
            <img src="p.webp" style="opacity:0"><img src="p.webp" style="display:none">
            <img src="photo.webp"><img src="./photo.webp"><img src="photo.jpg"><img src="photo.png">"#;
        let blocks = read(html);
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[0], Block::Image {
            url: "https://example.org/photo.JpEg?size=2&crop=yes".into(), alt: "Mare & sole".into(),
            width: Some(640), height: Some(480), link: None,
        });
        for src in ["javascript:x", "//example.org:444/a", "//evil.test/a.jpg", "//u@example.org/p",
            "http://example.org/photo", "data:image/png;base64,abc", "file:///a", "/image.gif", "/image.svg", "#fragment", ""]
        {
            assert_eq!(read(&format!(r#"<img src="{src}" alt="A   B">"#)), [Text("A B".into())], "{src}");
        }
        let html = (0..10).map(|i| format!(r#"<img src="/img/{i}" alt="alt{i}">"#)).collect::<String>();
        let blocks = read(&html);
        assert_eq!(blocks.iter().filter(|b| matches!(b, Block::Image { .. })).count(), MAX_IMAGES);
        assert_eq!(blocks.last(), Some(&Text("alt8 alt9".into())));
    }

    #[test]
    fn rejected_images_keep_a_single_clickable_fallback() {
        assert_eq!(read(r#"<a href="../page"><img src="//cdn.example.org/x" alt="Page"></a>"#),
            [Link { label: "Page".into(), url: "https://example.org/page".into() }]);
        let linked = read(r#"<a title="Back" href="../page"><img src="/chevron" alt="Back"></a>"#);
        assert!(matches!(&linked[..], [Block::Image { link: Some(s), alt, .. }]
            if s == "https://example.org/page" && alt == "Back"));
        assert_eq!(read(r#"<a href="../page"><img src="/chevron" alt="Back">Back</a>"#), linked);
        assert_eq!(read(r#"<a href="../page" aria-label="Back"><img src="/chevron"></a>"#), linked);
    }

    #[test]
    fn stylesheet_candidates_are_same_origin_unique_and_limited_to_screen_content() {
        let html = r#"<head>
            <link rel="alternate stylesheet" href="/unused"><link rel="stylesheet" media=print href="/unused">
            <link rel="stylesheet" disabled href="/unused"><link rel="stylesheet" href="//other.org/a">
            <link rel="stylesheet" href="http://example.org/a"><link rel="stylesheet" href="//u@example.org/a">
            <link rel="sTyLeShEeT" href="/styles/base.css"><link rel="stylesheet" href="/styles/base.css#dup">
            <style media=print>not on screen</style><style>p { color: red }</style>
            <link rel=stylesheet media=screen href="theme"><link rel=stylesheet href="third">
            </head><script>'<style>not css</style>'</script>
            <template><link rel=stylesheet href="/x"><style>template</style></template>
            <svg><style>svg</style></svg><noscript><style>fallback</style></noscript>"#;
        assert_eq!(read(html), [
            Block::Stylesheet("https://example.org/styles/base.css".into()),
            Block::Style("p { color: red }".into()),
            Block::Stylesheet("https://example.org/news/theme".into()),
        ]);
    }

    #[test]
    fn structured_blocks_preserve_metadata_and_close_at_the_output_boundary() {
        let html = r#"<article class="story" id="one" style="padding: 8px"><section class="lead">
            <h2 class="heading">Hello</h2><p id="body">Read <a href="/news" class="more">more</a></p></article>"#;
        let blocks = read(html);
        assert!(matches!(&blocks[..], [
            Block::Element { tag, id, class, style, text: None, url: None },
            Block::Element { tag: section, text: None, .. },
            Block::Element { tag: heading, text: Some(title), .. },
            Block::Element { tag: p, id: body, text: Some(sentence), .. },
            Block::Element { tag: a, class: more, text: Some(label), url: Some(link), .. },
            Block::End(inner), Block::End(outer),
        ] if tag == "article" && id == "one" && class == "story" && style == "padding: 8px"
            && section == "section" && heading == "h2" && title == "Hello" && p == "p" && body == "body"
            && sentence == "Read more" && a == "a" && more == "more" && label == "more"
            && link == "https://example.org/news" && inner == "section" && outer == "article"));
        for text in ["<p>more".repeat(MAX_BLOCKS), format!("<p>{}", "a".repeat(MAX_TEXT)).repeat(50)] {
            let blocks = read(&format!("{}{text}", "<div class=box>".repeat(1000)));
            assert_eq!(blocks.iter().filter(|b| matches!(b, Block::End(_))).count(), 8);
            assert!(blocks.iter().rev().take(8).all(|b| matches!(b, Block::End(tag) if tag == "div")));
            assert!(blocks.len() <= MAX_BLOCKS);
            assert!(blocks.iter().map(Block::bytes).sum::<usize>() <= MAX_BYTES);
        }
    }

    #[test]
    fn css_and_attributes_share_a_utf8_safe_style_budget() {
        let html = format!("<p id='{}' class='{}' style='color:red'>Safe</p><style>{}</style><style>extra</style>",
            "x".repeat(65), "y".repeat(257), "è".repeat(MAX_STYLE_BYTES));
        let blocks = read(&html);
        assert!(matches!(&blocks[0], Block::Element { id, class, style, .. }
            if id.is_empty() && class.is_empty() && style == "color:red"));
        let bytes: usize = blocks.iter().map(|b| match b {
            Block::Style(css) | Block::Element { style: css, .. } => css.len(),
            _ => 0,
        }).sum();
        assert_eq!(bytes, MAX_STYLE_BYTES);
    }
}

//! Revalidate the parser's output. Only fixed tags, escaped fields and rebuilt
//! CSS cross into the native renderer. Image indices are local to this page.
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use url::Url;

use super::extract::{Block, MAX_BLOCKS, MAX_BYTES, MAX_IMAGES, MAX_LABEL, MAX_LINKS, MAX_STYLE_BYTES, MAX_STYLESHEETS, MAX_TEXT};
use super::resources::{Kind, same_origin};
use super::{ADDRESS_ERROR, PARSE_ERROR, checked, escape, form, styles};
use crate::native::{LoadedDocument, Raster};

const MAX_RGBA: usize = 24 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

pub(super) enum Asset {
    Image(Raster),
    Css(String),
}

pub(super) type Fetch<'a> = dyn FnMut(&Url, Kind) -> Option<Asset> + 'a;

fn link(address: &str, count: &mut usize) -> Result<Url> {
    *count += 1;
    if *count > MAX_LINKS { return Err(PARSE_ERROR) }
    checked(Url::parse(address).map_err(|_| ADDRESS_ERROR)?)
}

fn anchor(content: &mut String, target: &Url, attributes: &str, label: &str) {
    write!(content, "<a href=\"{}\"{}>{}  ·  {}</a>", escape(target.as_str()),
        attributes, escape(label), escape(target.host_str().unwrap())).unwrap();
}

fn metadata(id: &str, class: &str, style: &str, visual: bool) -> Result<String> {
    if id.len() > 64 || class.len() > 256 || style.len() > 1024 { return Err(PARSE_ERROR) }
    let mut out = String::new();
    if visual {
        if styles::ident(id) { write!(out, " id=\"{id}\"").unwrap() }
        let classes = class.split_ascii_whitespace().filter(|c| styles::ident(c)).collect::<Vec<_>>().join(" ");
        if !classes.is_empty() { write!(out, " class=\"{classes}\"").unwrap() }
        let css = styles::inline(style);
        if !css.is_empty() { write!(out, " style=\"{}\"", escape(&css)).unwrap() }
    }
    Ok(out)
}

#[derive(Default)]
struct Images {
    decoded: Vec<Raster>,
    bytes: usize,
    cache: HashMap<Url, Option<usize>>,
}

impl Images {
    fn index(&mut self, url: Url, fetch: &mut Fetch<'_>) -> Option<usize> {
        if let Some(index) = self.cache.get(&url) { return *index }
        let mut index = None;
        if self.bytes < MAX_RGBA && let Some(Asset::Image(image)) = fetch(&url, Kind::Image)
            && image.valid() && image.rgba.len() <= MAX_RGBA - self.bytes {
            self.bytes += image.rgba.len();
            index = Some(self.decoded.len());
            self.decoded.push(image);
        }
        self.cache.insert(url, index);
        index
    }
}

pub(super) fn build(url: &Url, blocks: &[Block], mut fetch: Option<&mut Fetch<'_>>) -> Result<LoadedDocument> {
    if blocks.len() > MAX_BLOCKS || blocks.iter().map(Block::bytes).sum::<usize>() > MAX_BYTES {
        return Err(PARSE_ERROR);
    }
    // Decide before the first fetch, even if a policy follows a stylesheet.
    if blocks.contains(&Block::Policy) { fetch = None }
    let mut title = None;
    let mut content = String::new();
    let mut stack = Vec::new();
    let mut images = Images::default();
    let mut styles = styles::Styles::default();
    let mut imported = HashSet::new();
    let (mut links, mut forms, mut pictures, mut sheets) = (0, 0, 0, 0);
    let mut style_bytes = 0;
    let mut readable = false;
    for block in blocks {
        match block {
            Block::Policy => {}
            Block::Title(s) if s.len() <= MAX_LABEL => { title.get_or_insert(s.as_str()); }
            Block::Heading(s) if s.len() <= MAX_LABEL => {
                write!(content, "<h1>{}</h1>", escape(s)).unwrap();
                readable = true;
            }
            Block::Text(s) if s.len() <= MAX_TEXT => {
                write!(content, "<p>{}</p>", escape(s)).unwrap();
                readable = true;
            }
            Block::Link { label, url } if label.len() <= MAX_LABEL => {
                anchor(&mut content, &link(url, &mut links)?, "", label);
                readable = true;
            }
            Block::Form(form) if forms < form::MAX_FORMS => {
                forms += 1;
                content.push_str("<varco-form>");
                form.render(&mut content)?;
                content.push_str("</varco-form>");
                readable = true;
            }
            Block::Style(css) => {
                style_bytes += css.len();
                if style_bytes > MAX_STYLE_BYTES { return Err(PARSE_ERROR) }
                if fetch.is_some() { styles.add(css) }
            }
            Block::Stylesheet(address) if sheets < MAX_STYLESHEETS => {
                sheets += 1;
                if let Some(fetch) = fetch.as_mut() && let Some(src) = same_origin(url, address)
                    && imported.insert(src.clone()) && let Some(Asset::Css(css)) = fetch(&src, Kind::Stylesheet) {
                    styles.add(&css);
                }
            }
            Block::Element { tag, id, class, style, text, url } => {
                style_bytes += style.len();
                if style_bytes > MAX_STYLE_BYTES { return Err(PARSE_ERROR) }
                let attrs = metadata(id, class, style, fetch.is_some())?;
                match (tag.as_str(), text, url) {
                    ("div" | "section" | "article" | "main" | "nav" | "header" | "aside" | "footer", None, None)
                        if stack.len() < 8 => {
                        stack.push(tag);
                        write!(content, "<{tag}{attrs}>").unwrap();
                    }
                    ("a", Some(label), Some(target)) if label.len() <= MAX_LABEL => {
                        anchor(&mut content, &link(target, &mut links)?, &attrs, label);
                        readable = true;
                    }
                    ("p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6", Some(text), None)
                        if text.len() <= if tag == "p" { MAX_TEXT } else { MAX_LABEL } => {
                        write!(content, "<{tag}{attrs}>{}</{tag}>", escape(text)).unwrap();
                        readable = true;
                    }
                    _ => return Err(PARSE_ERROR),
                }
            }
            Block::End(tag) => {
                if stack.pop() != Some(tag) { return Err(PARSE_ERROR) }
                write!(content, "</{tag}>").unwrap();
            }
            Block::Image { url: address, alt, width, height, link: destination }
                if pictures < MAX_IMAGES && alt.len() <= MAX_LABEL => {
                pictures += 1;
                let target = destination.as_deref().map(|x| link(x, &mut links)).transpose()?;
                if [width, height].iter().any(|v| v.is_some_and(|n| !(2..=4096).contains(&n))) {
                    return Err(PARSE_ERROR);
                }
                let index = same_origin(url, address).and_then(|src| images.index(src, fetch.as_mut()?));
                if let Some(index) = index {
                    if let Some(t) = &target { write!(content, "<a href=\"{}\">", escape(t.as_str())).unwrap() }
                    write!(content, "<img data-varco-image=\"{index}\" alt=\"{}\"", escape(alt)).unwrap();
                    if let Some(w) = width { write!(content, " width=\"{w}\"").unwrap() }
                    if let Some(h) = height { write!(content, " height=\"{h}\"").unwrap() }
                    content.push('>');
                    if target.is_some() { content.push_str("</a>") }
                    readable = true;
                } else if let Some(target) = target {
                    anchor(&mut content, &target, "", alt);
                    readable = true;
                } else if !alt.is_empty() {
                    write!(content, "<p>{}</p>", escape(alt)).unwrap();
                    readable = true;
                }
            }
            _ => return Err(PARSE_ERROR),
        }
    }
    if !stack.is_empty() { return Err(PARSE_ERROR) }
    if !readable { return Err("No readable content found. This site may require JavaScript.") }
    let host = url.host_str().unwrap();
    let title = title.unwrap_or(host);
    if !blocks.iter().any(|b| match b {
        Block::Heading(s) => s == title,
        Block::Element { tag, text: Some(s), .. } => tag.starts_with('h') && s == title,
        _ => false,
    }) {
        content.insert_str(0, &format!("<h1>{}</h1>", escape(title)));
    }
    let mode = if fetch.is_some() { "Varco Reader" } else { "Text preview" };
    let html = format!(r#"<!doctype html>
<meta charset="utf-8"><title>{}</title>
<style>
  body {{ background: #eef2f8; color: #172241; padding: 28px }}
  varco-origin {{ background: #182548; padding: 18px; color: #87e2c3; font-weight: bold }}
  varco-page {{ padding: 18px; background: #ffffff }}
  h1 {{ font-size: 26px; font-weight: bold; padding: 10px }}
  p {{ font-size: 18px; padding: 10px; overflow-wrap: break-word }}
  a {{ font-size: 17px; color: #245ac6; font-weight: bold; padding: 10px; overflow-wrap: break-word }}
  img {{ display: block; max-width: 100%; margin: 10px auto; object-fit: contain }}
  {}
  varco-form {{ color: #172241; background: #ffffff; padding: 10px }}
  varco-destination {{ color: #172241; background: #ffffff; font-size: 16px }}
</style>
<body><varco-origin>{mode}  ·  {}</varco-origin><varco-page>{content}</varco-page></body>"#,
        escape(title), styles.css, escape(&url.origin().ascii_serialization()));
    Ok(LoadedDocument { url: url.to_string(), html, images: images.decoded })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Incoming, Picture, native::Browser, reader::extract::extract};
    use std::{sync::mpsc, time::Duration};

    const PAGE: &str = r#"<link href="/theme.css" rel="stylesheet">
        <article class="card"><h1 class="hero">News</h1>
        <p style="color: #123456; position: absolute">Today</p>
        <img src="/photo.png" alt="Photo"><img src="/photo.png#again" alt="Copy">
        <img src="https://elsewhere.org/image.jpg" alt="Other">
        <script>document.title="bad"</script></article>"#;

    fn base() -> Url { Url::parse("https://example.org:8443/news").unwrap() }

    #[test]
    fn resources_are_local_to_a_document_and_reach_the_frame() {
        let url = base();
        let mut requests = Vec::new();
        let page = build(&url, &extract(PAGE, &url), Some(&mut |src, kind| {
            assert_eq!(src.origin(), url.origin());
            requests.push(src.path().to_owned());
            Some(match kind {
                Kind::Stylesheet => Asset::Css(".hero {background:#123456} varco-origin {color:red}".into()),
                Kind::Image => Asset::Image(Raster { width: 16, height: 16, rgba: [1, 23, 45, 255].repeat(256) }),
            })
        })).unwrap();
        assert_eq!(requests, ["/theme.css", "/photo.png"]);
        assert_eq!(page.images.len(), 1);
        assert_eq!(page.html.matches(r#"data-varco-image="0""#).count(), 2);
        assert!(page.html.contains("varco-page .hero{background:#123456;}"));
        assert!(page.html.contains("https://example.org:8443</varco-origin>"));
        assert!(page.html.contains("Other"));
        for bad in ["varco-origin{color:red", "absolute", "document.title"] {
            assert!(!page.html.contains(bad));
        }

        let (sender, frames) = mpsc::channel();
        let browser = Browser::start_with_resources(
            |_| None,
            move |_| Ok(LoadedDocument { url: page.url.clone(), html: page.html.clone(), images: page.images.clone() }),
            false,
            move |event| {
                if let Incoming::Frame(frame) = event {
                    let mut picture = Picture::default();
                    picture.update(&frame);
                    let _ = sender.send(picture.bgra);
                }
            },
        ).unwrap();
        browser.send(Command::Open { tab: 1, width: 640, height: 480, scale: 1.0, private: false, url: url.into() });
        let pixels = frames.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(pixels.as_chunks::<4>().0.contains(&[45, 23, 1, 255]));
        assert!(pixels.as_chunks::<4>().0.contains(&[0x56, 0x34, 0x12, 255]));
    }

    #[test]
    fn policy_and_text_only_mode_skip_all_resources() {
        let url = base();
        let html = format!("<link rel=stylesheet href='/first.css'><meta http-equiv=Content-Security-Policy content=\"default-src 'none'\">{PAGE}");
        for page in [build(&url, &extract(PAGE, &url), None).unwrap(),
            build(&url, &extract(&html, &url), Some(&mut |_, _| panic!("unexpected fetch"))).unwrap()] {
            assert!(page.images.is_empty());
            assert!(page.html.contains("Photo"));
            assert!(!page.html.contains("#123456"));
        }
    }

    #[test]
    fn recheck_untrusted_blocks_and_fall_back_to_escaped_alt_text() {
        let url = base();
        let image = |src: &str| Block::Image {
            url: src.into(), alt: "<bad>".into(), width: None, height: None, link: None,
        };
        let blocks = [image("https://example.org/other-port.png"), image("https://example.org:8443/bad.png")];
        let page = build(&url, &blocks, Some(&mut |src, _| {
            assert_eq!(src.path(), "/bad.png");
            Some(Asset::Image(Raster { width: 12, height: 12, rgba: Vec::new() }))
        })).unwrap();
        assert!(page.images.is_empty());
        assert_eq!(page.html.matches("&lt;bad&gt;").count(), 2);
        assert!(build(&url, &[Block::End("article".into())], None).is_err());
        let mut blocks = extract("<p id=test>content</p>", &url);
        let Block::Element { tag, .. } = &mut blocks[0] else { panic!() };
        *tag = "script".into();
        assert!(build(&url, &blocks, None).is_err());
    }
}

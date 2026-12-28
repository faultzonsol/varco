//! Revalidate the parser's output. Only fixed tags, escaped fields and rebuilt
//! CSS cross into the native renderer. Image indices are local to this page.
use std::collections::HashMap;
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
    // Fragment navigation also works in text mode. HTML ids may include
    // Unicode and punctuation that our CSS selector grammar cannot express.
    if !id.is_empty() && !id.chars().any(|c| c.is_ascii_whitespace() || c.is_control()) {
        write!(out, " id=\"{}\"", escape(id)).unwrap();
    }
    if visual {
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
    let mut imported = HashMap::new();
    let (mut links, mut forms, mut pictures, mut sheets) = (0, 0, 0, 0);
    let mut style_bytes = 0;
    let mut readable = false;
    for block in blocks {
        match block {
            Block::Policy => {}
            Block::Target(id) => {
                let attrs = metadata(id, "", "", false)?;
                if !attrs.is_empty() {
                    write!(content, "<span{attrs} style=\"display:inline\"></span>").unwrap();
                }
            }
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
            Block::Style { css, media } => {
                style_bytes += css.len();
                if style_bytes > MAX_STYLE_BYTES { return Err(PARSE_ERROR) }
                if fetch.is_some() { styles.conditional(css, media) }
            }
            Block::Stylesheet { url: address, media } if sheets < MAX_STYLESHEETS => {
                sheets += 1;
                if !media.is_empty() && !crate::native::supported_media(media) { continue }
                if let Some(fetch) = fetch.as_mut() && let Some(src) = same_origin(url, address) {
                    let css = imported.entry(src).or_insert_with_key(|src| match fetch(src, Kind::Stylesheet) {
                        Some(Asset::Css(css)) => Some(css),
                        _ => None,
                    });
                    if let Some(css) = css { styles.conditional(css, media) }
                }
            }
            Block::Rich { tag, id, class, style, runs } => {
                let limit = match tag.as_str() {
                    "p" => MAX_TEXT,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => MAX_LABEL,
                    _ => return Err(PARSE_ERROR),
                };
                style_bytes += style.len();
                if style_bytes > MAX_STYLE_BYTES || runs.is_empty() || runs.len() > 2 * MAX_LINKS + 1
                    || runs.iter().map(|run| run.text.len()).sum::<usize>() > limit {
                    return Err(PARSE_ERROR);
                }
                let attrs = metadata(id, class, style, fetch.is_some())?;
                write!(content, "<{tag}{attrs}>").unwrap();
                for run in runs {
                    if let Some(address) = &run.url {
                        if run.text.len() > MAX_LABEL || run.text.trim().is_empty() { return Err(PARSE_ERROR) }
                        let target = link(address, &mut links)?;
                        // Keep the text of the sentence intact. The browser
                        // reports the full destination when hovering the link.
                        write!(content, "<a href=\"{}\" style=\"display:inline\">{}</a>",
                            escape(target.as_str()), escape(&run.text)).unwrap();
                    } else {
                        content.push_str(&escape(&run.text));
                    }
                }
                write!(content, "</{tag}>").unwrap();
                readable = true;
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
        Block::Rich { tag, runs, .. } if tag.starts_with('h') =>
            runs.iter().map(|r| r.text.as_str()).collect::<String>() == title,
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
  a {{ color: #245ac6; font-weight: bold; padding: 10px; overflow-wrap: break-word }}
  p a, h1 a, h2 a, h3 a, h4 a, h5 a, h6 a {{ padding: 0 }}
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
    fn sentences_survive_text_mode_and_only_validated_links_are_clickable() {
        let url = base();
        let blocks = extract(r##"<p>Read <a href="#café">today's news</a>, then continue.</p>
            <h2 id="café">Details</h2>"##, &url);
        let page = build(&url, &blocks, None).unwrap();
        assert_eq!(page.html.matches("today&#39;s news").count(), 1);
        assert!(page.html.contains(r#"<p>Read <a href="https://example.org:8443/news#caf%C3%A9" style="display:inline">today&#39;s news</a>, then continue.</p>"#));
        assert!(page.html.contains(r#"<h2 id="café">Details</h2>"#));
        let mut blocks = blocks;
        let Block::Rich { runs, .. } = &mut blocks[0] else { panic!() };
        runs[1].url = Some("javascript:alert(1)".to_owned());
        assert!(build(&url, &blocks, None).is_err());
    }

    #[test]
    fn media_attributes_filter_each_use_of_a_shared_stylesheet() {
        let url = base();
        let html = r#"<link rel="stylesheet" media="(min-width: 700px)" href="same.css">
            <link rel="stylesheet" media="(max-width: 480px)" href="same.css">
            <style media="screen and (min-width: 60em)">p {color:green}</style>
            <style media="(orientation: portrait)">p {color:yellow}</style><p>Guide</p>"#;
        let mut requests = 0;
        let page = build(&url, &extract(html, &url), Some(&mut |src, _| {
            assert_eq!(src.path(), "/same.css");
            requests += 1;
            Some(Asset::Css("p {color:red}".into()))
        })).unwrap();
        assert_eq!(requests, 1);
        assert!(page.html.contains("@media (min-width: 700px){varco-page p{color:red;}}"));
        assert!(page.html.contains("@media (max-width: 480px){varco-page p{color:red;}}"));
        assert!(page.html.contains("@media screen and (min-width: 60em){varco-page p{color:green;}}"));
        assert!(!page.html.contains("yellow"));

        let blocks = [
            Block::Stylesheet { url: url.to_string(), media: "screen{}</style>".into() },
            Block::Style { css: "p {color:red}".into(), media: "screen{}</style>".into() },
            Block::Text("safe".into()),
        ];
        let page = build(&url, &blocks, Some(&mut |_, _| panic!("invalid condition"))).unwrap();
        assert_eq!(page.html.matches("</style>").count(), 1);
        assert!(!page.html.contains("color:red"));
    }

    #[test]
    fn resizing_and_following_an_inline_fragment_reuse_the_loaded_document() {
        use crate::{MouseAction, MouseButton};
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let url = base();
        let html = format!(r##"<title>Guide</title><link rel="stylesheet" href="/reader.css">
            <p class="lead">See <a href="#section">details</a>.</p>{}
            <p id="details"><a name="section"></a>Target</p>{}<p id="end">End</p>"##,
            "<p>before</p>".repeat(12), "<p>after</p>".repeat(12));
        let blocks = extract(&html, &url);
        let loads = Arc::new(AtomicUsize::new(0));
        let count = loads.clone();
        let (sender, frames) = mpsc::channel();
        let browser = Browser::start_with_resources(
            |_| None,
            move |address| {
                count.fetch_add(1, Ordering::SeqCst);
                build(&Url::parse(address).unwrap(), &blocks, Some(&mut |_, _| {
                    Some(Asset::Css(".lead {background:#fffabc} #details {background:#ffeedd} #end {background:#112233}
                        @media (max-width: 500px) { .lead {background:#bbffcc} }".into()))
                })).map_err(str::to_string)
            },
            false,
            move |event| {
                if let Incoming::Frame(frame) = event { let _ = sender.send(frame); }
            },
        ).unwrap();
        let mut picture = Picture::default();
        let mut paint = |color| {
            let frame = frames.recv_timeout(Duration::from_secs(5)).unwrap();
            picture.update(&frame);
            browser.send(Command::FrameShown { tab: 1 });
            let pixels = picture.bgra.as_chunks::<4>().0;
            assert!(pixels.contains(&color));
            pixels.iter().position(|p| *p == [198, 90, 36, 255]).map(|index| {
                let width = frame.width as usize;
                ((index % width) as f32, (index / width) as f32)
            })
        };
        browser.send(Command::Open { tab: 1, width: 640, height: 300, scale: 1.0, private: false, url: url.into() });
        paint([188, 250, 255, 255]);
        browser.send(Command::Resize { tab: 1, width: 420, height: 300, scale: 1.0 });
        let (x, y) = paint([204, 255, 187, 255]).unwrap();
        for action in [MouseAction::Down, MouseAction::Up] {
            browser.send(Command::Mouse { tab: 1, action, button: MouseButton::Left, x, y, at: None });
        }
        paint([221, 238, 255, 255]);
        browser.send(Command::Back { tab: 1 });
        paint([204, 255, 187, 255]);
        let press = |key: &str| browser.send(Command::Key {
            tab: 1, key: key.into(), code: String::new(), modifiers: Default::default(), down: true, repeat: false,
        });
        press("End");
        paint([51, 34, 17, 255]);
        press("Home");
        paint([204, 255, 187, 255]);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }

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

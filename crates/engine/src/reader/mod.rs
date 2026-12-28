//! Linux HTTPS reader. The renderer only receives a local template with escaped
//! fields. The process that parses remote HTML has no file or network access.

mod extract;
mod form;
mod media;
mod resources;
mod styles;
mod template;

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use url::Url;

use crate::native::LoadedDocument;
use extract::{Block, MAX_BLOCKS, MAX_BYTES, MAX_TEXT, MAX_URL};
use resources::{Kind, Network};
use template::Asset;

/// Call before connecting to a display or opening a profile. Only the helper
/// invocations read HTML or encoded images from stdin and exit.
pub fn page_process() {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == media::DECODE) {
        media::decode_process();
        std::process::exit(0);
    }
    if std::env::args_os().nth(1).is_some_and(|arg| arg == EXTRACT) {
        extract_process();
        std::process::exit(0);
    }
}

/// Start the Servo-independent Linux backend. The embedding program must
/// dispatch [`page_process`] at startup so the reader can spawn its parser.
pub fn start(out: impl Fn(crate::Incoming) + Send + 'static) -> io::Result<crate::native::Browser> {
    let visual = std::env::var_os("VARCO_TEXT_ONLY").is_none_or(|v| v != "1");
    crate::native::Browser::start_with_resources(local, move |address| request(address, visual), true, out)
}

const EXTRACT: &str = "--varco-extract-html";
const BODY_LIMIT: usize = 2 * 1024 * 1024;
const ADDRESS_ERROR: &str = "Enter an HTTPS address without a username or password.";
const PARSE_ERROR: &str = "The reader could not extract text from this page.";

/// Resolve built-in pages without network access.
pub fn local(url: &str) -> Option<String> {
    if url == crate::native::DEMO_URL {
        Some(include_str!("home.html").to_owned())
    } else {
        crate::native::demo(url)
    }
}

fn checked(url: Url) -> Result<Url, &'static str> {
    if url.scheme() != "https" || !url.has_host() || !url.username().is_empty()
        || url.password().is_some() || url.as_str().len() > MAX_URL {
        return Err(ADDRESS_ERROR);
    }
    Ok(url)
}

fn redirect(base: &Url, location: &str) -> Result<Url, &'static str> {
    checked(base.join(location).map_err(|_| ADDRESS_ERROR)?)
}

/// Fetch only the text representation, without requesting additional resources.
/// Start the embedding executable with [`page_process`] to dispatch reader helpers.
pub fn load(address: &str) -> Result<(String, String), String> {
    let doc = request(address, false)?;
    Ok((doc.url, doc.html))
}

/// Fetch the page and its supported same-origin resources.
pub fn load_document(address: &str) -> Result<LoadedDocument, String> {
    request(address, true)
}

fn request(address: &str, visual: bool) -> Result<LoadedDocument, String> {
    let mut url = checked(Url::parse(address).map_err(|_| ADDRESS_ERROR)?)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(concat!("Varco/", env!("CARGO_PKG_VERSION"), " (Varco Reader)"))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build().into();
    let deadline = Instant::now() + Duration::from_secs(20);
    for _ in 0..=5 {
        let timeout = deadline.checked_duration_since(Instant::now()).ok_or("The site took too long to respond.")?;
        let mut request = url.clone();
        request.set_fragment(None);
        let mut response = agent.get(request.as_str())
            .header("Accept", if visual { "text/html, text/plain, image/png, image/jpeg, image/webp" } else { "text/html, text/plain" })
            .config().timeout_global(Some(timeout)).build()
            .call().map_err(|err| format!("HTTPS request failed. {err}"))?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            let location = response.headers().get("location").and_then(|v| v.to_str().ok())
                .ok_or("The site sent an invalid redirect.")?;
            url = redirect(&url, location)?;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!("The site returned HTTP {}.", response.status()));
        }
        let mime = response.body().mime_type().unwrap_or("").to_ascii_lowercase();
        if visual && resources::image_type(&mime) {
            let bytes = response.body_mut().with_config().limit(media::MAX_INPUT as u64).read_to_vec()
                .map_err(|_| "Could not read the image (3 MiB limit).")?;
            let image = media::decode(&bytes).map_err(|_| "Unsupported or oversized image.")?;
            let title = escape(url.path_segments().and_then(|mut s| s.next_back()).filter(|s| !s.is_empty()).unwrap_or("Image"));
            let html = format!(r#"<title>{title}</title><style>body{{background:#131b2b}}img{{display:block;max-width:100%;margin:16px auto}}</style><body><img data-varco-image="0" alt="{title}"></body>"#);
            return Ok(LoadedDocument { url: url.into(), html, images: vec![image] });
        }
        let html = match mime.as_str() {
            "text/html" => true,
            "text/plain" => false,
            _ => return Err("This document type is unavailable in the reader.".into()),
        };
        // ureq applies this limit after transparent gzip decompression.
        let body = response.body_mut().with_config().limit(BODY_LIMIT as u64).read_to_vec()
            .map_err(|err| format!("Could not read the page (2 MiB limit). {err}"))?;
        let blocks = if html {
            parse(&url, &body).map_err(|_| PARSE_ERROR)?
        } else {
            plain(&String::from_utf8_lossy(&body))
        };
        // Until policy directives are implemented, fall back to text on
        // responses with a Content-Security-Policy header.
        let visual = visual && html && !response.headers().contains_key("content-security-policy");
        let mut network = Network::new(&agent, deadline);
        let mut fetch = |url: &Url, kind| {
            let bytes = network.fetch(url, kind)?;
            match kind {
                Kind::Image => media::decode(&bytes).ok().map(Asset::Image),
                Kind::Stylesheet => String::from_utf8(bytes).ok().map(Asset::Css),
            }
        };
        return Ok(template::build(&url, &blocks, if visual { Some(&mut fetch) } else { None })?);
    }
    Err("Too many redirects.".into())
}

fn plain(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut remaining = MAX_BYTES;
    for mut line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        while !line.is_empty() {
            let n = line.floor_char_boundary(MAX_TEXT.min(remaining));
            if n == 0 || blocks.len() == MAX_BLOCKS { return blocks }
            blocks.push(Block::Text(line[..n].to_owned()));
            remaining -= n;
            line = &line[n..];
        }
    }
    blocks
}

// Send the address privately along with the body. The child reads to EOF
// before it writes, so neither end waits for space in the other's pipe.
fn parse(url: &Url, body: &[u8]) -> io::Result<Vec<Block>> {
    let mut child = Command::new(std::env::current_exe()?).arg(EXTRACT)
        .env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let result = (|| {
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{url}")?;
        input.write_all(body)?;
        drop(input);
        // Includes room for JSON escaping and block metadata.
        let mut output = Vec::new();
        child.stdout.take().unwrap().take(1024 * 1024).read_to_end(&mut output)?;
        Ok(serde_json::from_slice(&output)?)
    })();
    if result.is_err() { let _ = child.kill(); }
    if !child.wait()?.success() { return Err(io::Error::other(PARSE_ERROR)) }
    result
}

/// Child entry point. Close access to external resources before reading stdin.
fn extract_process() {
    varco_closed::let_go();
    // Bound the time spent tokenizing even for pathological documents.
    // close() applies to both threads before we read the first byte.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(8));
        varco_closed::end();
    });
    if varco_closed::close().is_err() { std::process::exit(1) }
    let mut bytes = Vec::new();
    if io::stdin().take((BODY_LIMIT + MAX_URL + 2) as u64).read_to_end(&mut bytes).is_err() { return }
    let Some(end) = bytes.iter().position(|&b| b == b'\n') else { return };
    let Some(base) = std::str::from_utf8(&bytes[..end]).ok().and_then(|s| Url::parse(s).ok()) else { return };
    let body = String::from_utf8_lossy(&bytes[end + 1..]);
    let blocks = extract::extract(&body, &base);
    let _ = serde_json::to_writer(io::stdout().lock(), &blocks);
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => (),
            c if c.is_control() => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
fn render(url: &Url, blocks: &[Block]) -> Result<String, &'static str> {
    template::build(url, blocks, None).map(|doc| doc.html)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://example.com/a/b").unwrap()
    }

    #[test]
    fn check_every_redirect_and_link() {
        assert_eq!(redirect(&base(), "../other").unwrap().as_str(), "https://example.com/other");
        for bad in ["http://example.org", "//u:p@example.org", "file:///etc/hosts", "javascript:void(0)", "data:text/html,test"] {
            assert!(redirect(&base(), bad).is_err());
            assert!(render(&base(), &[Block::Link { label: "go".into(), url: bad.into() }]).is_err());
        }
        assert!(redirect(&base(), &"a".repeat(MAX_URL)).is_err());
    }

    #[test]
    fn untrusted_fields_cannot_supply_markup() {
        let blocks = [
            Block::Title("</title><style>body{}</style>".into()),
            Block::Heading("<b>Heading</b>".into()),
            Block::Text("<a href='about:layout'>\u{202e}".into()),
            Block::Link { label: "A & B</a>".into(), url: "https://example.org/?a&b".into() },
        ];
        let page = render(&base(), &blocks).unwrap();
        assert_eq!(page.matches("<style>").count(), 1);
        assert_eq!(page.matches("<a ").count(), 1);
        assert!(!page.contains('\u{202e}'));
        assert!(page.contains("&lt;b&gt;Heading&lt;/b&gt;"));
        assert!(page.contains("href=\"https://example.org/?a&amp;b\">A &amp; B&lt;/a&gt;"));
    }

    #[test]
    fn reject_invalid_output_and_bound_plain_text_at_utf8_boundaries() {
        assert!(render(&base(), &[Block::Title("no content".into())]).is_err());
        assert!(render(&base(), &[Block::Text("x".repeat(MAX_TEXT + 1))]).is_err());
        let blocks = plain(&"€".repeat(MAX_BYTES));
        let size = blocks.iter().map(Block::bytes).sum::<usize>();
        assert!((MAX_BYTES - 2..=MAX_BYTES).contains(&size));
        assert!(render(&base(), &blocks).is_ok());
        assert_eq!(plain(&"a\n".repeat(2000)).len(), MAX_BLOCKS);
    }
}

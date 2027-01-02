/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: downloads. The answer to a page's navigation that is to be kept, not shown (its
//! `Content-Disposition` says attachment, or the link had `download`) is turned aside here: the
//! page hears of a 204, which leaves it where it is, and what comes goes to a file. It is the
//! very answer the navigation got, with its cookies, its referrer and its form, and it goes on
//! when the page is gone.
//!
//! The app hears it from [`listen`] and says where to with [`answer`]; until then what comes
//! waits in memory, or in a temporary file when it is much.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use content_security_policy as csp;
use http::{HeaderMap, StatusCode, header};
use net_traits::FetchTaskTarget;
use net_traits::http_status::HttpStatus;
use net_traits::page_process::answered;
use net_traits::request::{Download, Request};
use net_traits::response::Response;
use net_traits::{NetworkError, ResourceFetchTiming, ResourceTimingType};
use parking_lot::{Mutex, RwLock};
use servo_base::id::WebViewId;
use tempfile::SpooledTempFile;

use crate::fetch::methods::CancellationListener;

/// What happens to a download, by its number.
pub enum Told {
    /// There is one: wants an [`answer`].
    Asked {
        webview: Option<WebViewId>,
        id: u64,
        url: String,
        name: String,
        mime: String,
        size: Option<u64>,
    },
    Progress {
        id: u64,
        received: u64,
        total: Option<u64>,
    },
    /// All of it is in its file.
    Done { id: u64, size: u64 },
    Failed {
        id: u64,
        received: u64,
        reason: String,
    },
}

type Listener = Box<dyn Fn(Told) + Send + Sync>;

static LISTENER: RwLock<Option<Listener>> = RwLock::new(None);
static RUNNING: LazyLock<Mutex<HashMap<u64, Arc<Mutex<Writer>>>>> = LazyLock::new(Mutex::default);

/// What waits for its answer stays in memory up to here.
const IN_MEMORY: usize = 8 * 1024 * 1024;

/// Who hears of the downloads. Until there is one, nothing is turned into a download.
pub fn listen(listener: impl Fn(Told) + Send + Sync + 'static) {
    *LISTENER.write() = Some(Box::new(listener));
}

fn tell(told: Told) {
    if let Some(listener) = &*LISTENER.read() {
        listener(told);
    }
}

/// Where the download goes; `None` when it is not wanted. While it is on its way the file has
/// `.part` after its name.
pub fn answer(id: u64, path: Option<PathBuf>) {
    let Some(path) = path else {
        return cancel(id);
    };
    let writer = RUNNING.lock().get(&id).cloned();
    if let Some(writer) = writer {
        writer.lock().go_to(path);
    }
}

/// Stops a download, and deletes what there was of it.
pub fn cancel(id: u64) {
    let writer = RUNNING.lock().remove(&id);
    if let Some(writer) = writer {
        writer.lock().stop();
    }
}

struct Writer {
    id: u64,
    waiting: Option<SpooledTempFile>,
    path: Option<PathBuf>,
    file: Option<File>,
    received: u64,
    total: Option<u64>,
    ended: bool,
    over: bool,
    told: Option<Instant>,
    fetch: Arc<CancellationListener>,
}

fn part(path: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(".part");
    name.into()
}

/// The mark by which Windows asks before a program that came from the web runs. A disk that has no
/// place for it (FAT) goes without.
#[cfg(windows)]
fn from_the_web(path: &Path) {
    let mut mark = OsString::from(path);
    mark.push(":Zone.Identifier");
    let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

impl Writer {
    fn go_to(&mut self, path: PathBuf) {
        if self.over || self.path.is_some() {
            return;
        }
        let mut open = || -> io::Result<File> {
            let mut file = File::create(part(&path))?;
            if let Some(mut waiting) = self.waiting.take() {
                waiting.seek(SeekFrom::Start(0))?;
                io::copy(&mut waiting, &mut file)?;
            }
            Ok(file)
        };
        let opened = open();
        self.path = Some(path);
        match opened {
            Ok(file) => self.file = Some(file),
            Err(error) => return self.fail(error.to_string()),
        }
        if self.ended {
            self.finish();
        }
    }

    fn chunk(&mut self, chunk: &[u8]) {
        if self.over {
            return;
        }
        let written = match (&mut self.file, &mut self.waiting) {
            (Some(file), _) => file.write_all(chunk),
            (None, Some(waiting)) => waiting.write_all(chunk),
            (None, None) => return,
        };
        if let Err(error) = written {
            return self.fail(error.to_string());
        }
        self.received += chunk.len() as u64;
        // Not more often than somebody can read it.
        if self.path.is_some() &&
            self.told
                .is_none_or(|told| told.elapsed() > Duration::from_millis(100))
        {
            self.told = Some(Instant::now());
            tell(Told::Progress {
                id: self.id,
                received: self.received,
                total: self.total,
            });
        }
    }

    fn end(&mut self, error: Option<String>) {
        if self.over {
            return;
        }
        self.ended = true;
        // An answer cut short can say nothing of it.
        let short = self.total.is_some_and(|total| self.received < total);
        if let Some(error) = error.or(short.then(|| "the connection was cut".to_owned())) {
            self.fail(error);
        } else if self.path.is_some() {
            self.finish();
        }
    }

    fn finish(&mut self) {
        let path = self.path.clone().expect("a download ends in its file");
        let synced = self.file.take().map_or(Ok(()), |file| file.sync_all());
        #[cfg(windows)]
        from_the_web(&part(&path));
        if let Err(error) = synced.and_then(|()| std::fs::rename(part(&path), &path)) {
            return self.fail(error.to_string());
        }
        self.over = true;
        RUNNING.lock().remove(&self.id);
        tell(Told::Done {
            id: self.id,
            size: self.received,
        });
    }

    fn fail(&mut self, reason: String) {
        self.stop();
        RUNNING.lock().remove(&self.id);
        tell(Told::Failed {
            id: self.id,
            received: self.received,
            reason,
        });
    }

    fn stop(&mut self) {
        if self.over {
            return;
        }
        self.over = true;
        self.waiting = None;
        self.fetch.stop();
        if self.file.take().is_some() &&
            let Some(path) = &self.path
        {
            let _ = std::fs::remove_file(part(path));
        }
    }
}

/// Who waits for the answer to a page's navigation, unless it becomes a download.
pub(crate) struct OrDownload<T> {
    inner: T,
    /// `None` for what is not a page's navigation: never one.
    download: Option<Download>,
    /// The process of the page that goes there, when it is the page of a whole webview.
    page_process: Option<u64>,
    fetch: Arc<CancellationListener>,
    aside: Aside,
}

enum Aside {
    No,
    /// The page has been told it stays: nothing more is for it.
    Dropped,
    To(Arc<Mutex<Writer>>),
}

impl<T> OrDownload<T> {
    pub(crate) fn new(
        inner: T,
        download: Option<Download>,
        page_process: Option<u64>,
        fetch: Arc<CancellationListener>,
    ) -> Self {
        Self {
            inner,
            download,
            page_process,
            fetch,
            aside: Aside::No,
        }
    }

    /// The app's process keeps where the answer came from: what the page then says of it, of a
    /// certificate or of a file, is measured by that (page_process.rs).
    fn note(&self, request: &Request, response: &Response) {
        let (Some(process), Some(webview)) = (self.page_process, request.target_webview_id) else {
            return;
        };
        match response.get_network_error() {
            Some(NetworkError::SslValidation(_, certificate, shown_by)) => {
                answered(process, webview, shown_by, Some(certificate));
            },
            Some(_) => {},
            None => {
                let response = response.actual_response();
                // On to where it is.
                if !response.status.in_range(300..400) &&
                    let Some(url) = response.url()
                {
                    answered(process, webview, url, None);
                }
            },
        }
    }

    fn aside(&self, request: &Request, response: &Response) -> Option<Aside> {
        if LISTENER.read().is_none() {
            return None;
        }
        let download = self.download.as_ref()?;
        let wanted = match download {
            Download::Wanted(name) => Some(name),
            _ => None,
        };
        if response.get_network_error().is_some() {
            return wanted.map(|_| failed(request, "the server could not be reached".to_owned()));
        }
        let response = response.actual_response();
        // On to where it is.
        if response.status.in_range(300..400) {
            return None;
        }
        let url = response.url().cloned().unwrap_or_else(|| request.current_url());
        if !response.status.is_success() && matches!(url.scheme(), "http" | "https") {
            let status = response.status.raw_code();
            return wanted.map(|_| failed(request, format!("the server answered {status}")));
        }
        let disposition = response
            .headers
            .get(header::CONTENT_DISPOSITION)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .unwrap_or_default();
        if wanted.is_none() && !is_attachment(&disposition) {
            return None;
        }
        // <https://html.spec.whatwg.org/multipage/#allowed-to-download>
        if matches!(download, Download::Forbidden) {
            return Some(Aside::Dropped);
        }
        let name = named(&disposition)
            .or_else(|| wanted.cloned().filter(|name| !name.is_empty()))
            .or_else(|| {
                let last = url.path_segments()?.next_back()?;
                Some(percent_decode(last)).filter(|last| !last.is_empty())
            })
            .filter(|_| url.scheme() != "data" || wanted.is_some_and(|name| !name.is_empty()))
            .unwrap_or_default();
        let id = next();
        let size = length(&response.headers);
        let writer = Arc::new(Mutex::new(Writer {
            id,
            waiting: Some(SpooledTempFile::new(IN_MEMORY)),
            path: None,
            file: None,
            received: 0,
            total: size,
            ended: false,
            over: false,
            told: None,
            fetch: self.fetch.clone(),
        }));
        // The page that asked, or its thread, may go: this goes on. And the cache does not have
        // it whole.
        self.fetch.keep();
        response.aborted.store(true, Ordering::Release);
        RUNNING.lock().insert(id, writer.clone());
        tell(Told::Asked {
            webview: request.target_webview_id,
            id,
            url: url.as_str().to_owned(),
            name: safe_name(&name),
            mime: response
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .unwrap_or_default()
                .trim()
                .to_owned(),
            size,
        });
        Some(Aside::To(writer))
    }
}

fn next() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// One that ended before there was anything to keep.
fn failed(request: &Request, reason: String) -> Aside {
    let id = next();
    tell(Told::Asked {
        webview: request.target_webview_id,
        id,
        url: request.current_url().as_str().to_owned(),
        name: String::new(),
        mime: String::new(),
        size: None,
    });
    tell(Told::Failed {
        id,
        received: 0,
        reason,
    });
    Aside::Dropped
}

/// The size of the file, when the answer tells it: that of a compressed one is another.
fn length(headers: &HeaderMap) -> Option<u64> {
    if headers.contains_key(header::CONTENT_ENCODING) {
        return None;
    }
    headers.get(header::CONTENT_LENGTH)?.to_str().ok()?.trim().parse().ok()
}

/// <https://www.rfc-editor.org/rfc/rfc6266#section-4.2>: any type but `inline` is one, and one
/// with only parameters is not.
fn is_attachment(disposition: &str) -> bool {
    let kind = disposition.split(';').next().unwrap_or_default().trim();
    !kind.is_empty() && !kind.contains('=') && !kind.eq_ignore_ascii_case("inline")
}

/// The name in a `Content-Disposition`: `filename*` before `filename`.
fn named(disposition: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = disposition;
    while let Some(at) = rest.find(';') {
        rest = rest[at + 1..].trim_start();
        let Some(equals) = rest.find('=') else {
            break;
        };
        if rest.find(';').is_some_and(|next| next < equals) {
            continue;
        }
        let key = rest[..equals].trim().to_ascii_lowercase();
        rest = rest[equals + 1..].trim_start();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let mut value = String::new();
            let mut characters = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((at, character)) = characters.next() {
                match character {
                    '"' => {
                        end = at + 1;
                        break;
                    },
                    '\\' => value.extend(characters.next().map(|(_, escaped)| escaped)),
                    other => value.push(other),
                }
            }
            rest = &quoted[end..];
            value
        } else {
            let end = rest.find(';').unwrap_or(rest.len());
            let value = rest[..end].trim().to_owned();
            rest = &rest[end..];
            value
        };
        match key.as_str() {
            "filename*" => {
                let mut parts = value.splitn(3, '\'');
                let charset = parts.next().unwrap_or_default().to_ascii_lowercase();
                if let (Some(_), Some(text)) = (parts.next(), parts.next()) {
                    let bytes = percent_bytes(text);
                    return Some(if charset == "iso-8859-1" {
                        bytes.into_iter().map(char::from).collect()
                    } else {
                        String::from_utf8_lossy(&bytes).into_owned()
                    });
                }
            },
            // Many servers write it as in an address, and browsers read it.
            "filename" if plain.is_none() => plain = Some(percent_decode(&value)),
            _ => {},
        }
    }
    plain.filter(|name| !name.is_empty())
}

fn percent_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let digit = |at: usize| Some(char::from(*bytes.get(at)?).to_digit(16)? as u8);
        match (bytes[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high * 16 + low);
                at += 3;
            },
            (byte, ..) => {
                out.push(byte);
                at += 1;
            },
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    String::from_utf8(percent_bytes(text)).unwrap_or_else(|_| text.to_owned())
}

/// A name that is only a name, on any system: no folders, no hidden file, nothing a system keeps
/// for itself.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            // What turns the order of the letters round hides what the file is.
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "download".to_owned();
    }
    let (stem, extension) = match clean.rfind('.') {
        Some(at) if clean.len() - at <= 16 => clean.split_at(at),
        _ => (clean, ""),
    };
    // 255 bytes is the most a name has, and it may still get a number and ".part".
    let mut end = stem.len().min(200);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    let device = stem.split('.').next().unwrap_or_default().trim_end();
    let numbered = |name: &str| {
        device.len() == 4 &&
            device.get(..3).is_some_and(|start| start.eq_ignore_ascii_case(name)) &&
            device.ends_with(|c: char| c.is_ascii_digit())
    };
    let kept = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|name| device.eq_ignore_ascii_case(name)) ||
        numbered("COM") ||
        numbered("LPT");
    format!("{}{stem}{extension}", if kept { "_" } else { "" })
}

impl<T: FetchTaskTarget> FetchTaskTarget for OrDownload<T> {
    fn process_request_body(&mut self, request: &Request) {
        self.inner.process_request_body(request);
    }

    fn is_prefetch(&self) -> bool {
        self.inner.is_prefetch()
    }

    fn process_response(&mut self, request: &Request, response: &Response) {
        let Some(aside) = self.aside(request, response) else {
            self.note(request, response);
            return self.inner.process_response(request, response);
        };
        self.aside = aside;
        let mut stay = Response::new(
            request.current_url(),
            ResourceFetchTiming::new(ResourceTimingType::Navigation),
        );
        stay.status = HttpStatus::new(StatusCode::NO_CONTENT, Vec::new());
        self.inner.process_response(request, &stay);
        self.inner.process_response_eof(request, &stay);
    }

    fn process_response_chunk(&mut self, request: &Request, chunk: Bytes) {
        match &self.aside {
            Aside::No => self.inner.process_response_chunk(request, chunk),
            Aside::Dropped => {},
            Aside::To(writer) => writer.lock().chunk(&chunk),
        }
    }

    fn process_response_eof(&mut self, request: &Request, response: &Response) {
        match &self.aside {
            Aside::No => self.inner.process_response_eof(request, response),
            Aside::Dropped => {},
            Aside::To(writer) => {
                let error = response.get_network_error().map(|error| format!("{error:?}"));
                writer.lock().end(error);
            },
        }
    }

    fn process_csp_violations(&mut self, request: &Request, violations: Vec<csp::Violation>) {
        self.inner.process_csp_violations(request, violations);
    }

    fn process_response_length_hint(&mut self, request: &Request, length: usize) {
        if let Aside::No = self.aside {
            self.inner.process_response_length_hint(request, length);
        }
    }
}

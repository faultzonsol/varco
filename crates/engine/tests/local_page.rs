//! The engine on pages of our own: where a click inside an iframe lands, and `navigator.webdriver` in the
//! tabs an agent drives, the audio compressor and the screen's orientation, when and where on the screen a
//! click is and what the console runs of a page, a page left before its frames came, tabs that open while
//! another starts workers, videos that ended and whose pictures come in order or are not for the graphics
//! card, sandboxes, dead keys, input methods and dragged elements, and small_pages.json: a page for each
//! thing our patches add to layout and drawing, with what Firefox answers on it (measures by a script, and
//! the color of some pixels). Those that need an origin ("http": true) come from a small server, "mouse"
//! (where it is pressed, where it is let go and, if it is held, for how many milliseconds), "wheel" (where,
//! and how far) and "keys" come before its script runs, "dark" is for who prefers it, and "busy" is for how
//! many milliseconds the engine's thread hears nothing once the page has changed its title.
//!
//! It needs a display and GL, so it is asked for by name:
//! `xvfb-run -a cargo test -p varco-engine --test local_page -- --ignored`

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use varco_engine::{
    Browser, Command, DialogKind, DownloadState, EditAction, Event, Frame, Incoming, LoadState, Modifiers, MouseAction, MouseButton, NotifyNews, PermissionKind, Picture, TabId,
};
use serde_json::{Value, json};

const SMALL_PAGES: &str = include_str!("small_pages.json");

/// Fonts of our own that a canvas cannot draw, as a machine may have them: "Old Box" is in PostScript's
/// Type 1, and the letter of "Torn Box" is damaged. Both have an A that is a box.
#[cfg(target_os = "linux")]
const FONTS: [(&str, &[u8]); 2] = [("old.pfb", include_bytes!("fonts/old.pfb")), ("torn.ttf", include_bytes!("fonts/torn.ttf"))];

/// "busy" of the page being tried.
static BUSY: AtomicU64 = AtomicU64::new(0);

/// A program that ends with the part that started it, also when that fails: it holds the test's output open.
struct Stopped(std::process::Child);

impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Hosts that are this machine, for the engine (`HOST_FILE`). The last is one with HSTS, as every `.dev` is.
const HOSTS: [&str; 4] = ["one.test", "two.test", "three.test", "example.dev"];

const FRAME: &str = r#"<!doctype html><body style="margin:0">
<button id="b" style="position:absolute;left:30px;top:20px;width:100px;height:40px;border:2px solid;padding:0;transform:scale(2);transform-origin:0 0">x</button>
<script>
// Once painted: a click finds the frame only where it has been drawn.
requestAnimationFrame(() => requestAnimationFrame(() => parent.postMessage({ webdriver: navigator.webdriver }, '*')));
const at = {}, entered = [];
for (const t of ['pointerdown', 'mousedown', 'pointerup', 'mouseup']) addEventListener(t, e => { at[t] = e.timeStamp; }, true);
addEventListener('pointerenter', e => entered.push(e.target.nodeName), true);
b.addEventListener('click', e => parent.postMessage({ click: {
  held: Math.round(at.pointerup - at.pointerdown), entered,
  sameTime: [at.mousedown === at.pointerdown, at.mouseup === at.pointerup, e.timeStamp === at.pointerup],
  client: [e.clientX, e.clientY], screen: [e.screenX, e.screenY], offset: [e.offsetX, e.offsetY],
  layer: [e.layerX, e.layerY], made: new MouseEvent('click', { clientX: 5 }).layerX,
  trusted: e.isTrusted, pointer: e instanceof PointerEvent } }, '*'));
b.addEventListener('pointermove', e => parent.postMessage({ move: {
  detail: e.detail, last: e.getCoalescedEvents().slice(-1).map(c => [c.type, c.clientX, c.clientY, c.isTrusted, c.target === b]) } }, '*'));
</script>"#;

const PAGE: &str = r#"<!doctype html><body style="margin:0">
<iframe src="frame.html" style="position:absolute;left:200px;top:150px;width:300px;height:200px;border:0"></iframe>
<script>
window.seen = { webdriver: navigator.webdriver, edges: [] };
for (const t of ['pointerover', 'pointerenter', 'pointerout', 'pointerleave'])
  addEventListener(t, e => seen.edges.push([t, e.target.nodeName, e.relatedTarget && e.relatedTarget.nodeName].join(' ')), true);
// (A data: worker: the engine refuses a blob: one to a page from a file.)
new Worker('data:text/javascript,postMessage([navigator.userAgent, navigator.languages])')
  .onmessage = e => { seen.identity = [e.data, [navigator.userAgent, navigator.languages]]; };
addEventListener('message', e => {
  if ('webdriver' in e.data) seen.frame = e.data.webdriver;
  if (e.data.click) seen.click = e.data.click;
  if (e.data.move) seen.move = e.data.move;
});
seen.orientation = [screen.orientation.type, screen.orientation.angle, screen.width > screen.height];
// A second of a sine through a compressor (threshold -20 dB, ratio 4, no knee).
const compress = async amplitude => {
  const c = new OfflineAudioContext(1, 48000, 48000);
  const o = new OscillatorNode(c, { frequency: 440 }), g = new GainNode(c, { gain: amplitude });
  const d = new DynamicsCompressorNode(c, { threshold: -20, knee: 0, ratio: 4 });
  o.connect(g).connect(d).connect(c.destination);
  o.start();
  const out = (await c.startRendering()).getChannelData(0);
  return { first: out.findIndex(v => v), peak: Math.max(...out.slice(40000)), reduction: d.reduction };
};
const compressor = async () => { seen.compressor = [await compress(1), await compress(0.05)]; };
</script>"#;

/// A field for a date, one for files, a menu, a field for a color and one for a day and its time.
const FIELDS: &str = r##"<!doctype html><style>input,select{position:absolute;left:10px;box-sizing:border-box;width:200px;height:30px}</style>
<input type="date" id="d" value="2026-12-25" min="2026-12-01" style="top:10px"><input type="file" id="f" multiple style="top:50px"><select id="s" style="top:90px"><option>one<option>two</select><input type="color" id="c" value="#563d7c" style="top:130px"><input type="datetime-local" id="l" value="2026-12-25T15:05" style="top:170px">
<script>
window.seen = [];
for (const t of ['input', 'change'])
  addEventListener(t, e => seen.push([e.target.id, t, ...e.target.files ? [...e.target.files].map(f => f.name) : [e.target.value]].join(' ')), true);
</script>"##;

/// A video whose pictures say their number, in bars: those a page sees come in order.
const IN_ORDER: &str = r#"<!doctype html><video muted autoplay src="order.mp4"></video><canvas width="320" height="240"></canvas>
<script>
const video = document.querySelector('video'), seen = [];
const to = document.querySelector('canvas').getContext('2d', { willReadFrequently: true });
const look = () => {
  to.drawImage(video, 0, 0);
  const row = to.getImageData(0, 120, 320, 1).data;
  let number = 0;
  for (let bar = 0; bar < 8; bar++) number += row[(bar * 40 + 20) * 4] > 128 ? 1 << bar : 0;
  if (number !== seen.at(-1)) seen.push(number);
  if (!video.ended) return requestAnimationFrame(look);
  window.answer = JSON.stringify([seen.length > 20, seen.at(-1), seen.filter((n, i) => n < seen[i - 1]),
    told.length > 20, told.filter((it, i) => i && !(it.presentedFrames > told[i - 1].presentedFrames && it.mediaTime >= told[i - 1].mediaTime)),
    told.at(-1)?.width, told.at(-1)?.height, cancelled]);
};
// And the page is told of each.
const told = [];
let cancelled = true;
const tell = (now, it) => { told.push(it); video.requestVideoFrameCallback(tell); };
video.requestVideoFrameCallback(tell);
video.cancelVideoFrameCallback(video.requestVideoFrameCallback(() => cancelled = false));
video.addEventListener('playing', look, { once: true });
</script>"#;

/// A short video as a file and in pieces: what a page sees of each once it is over.
const PLAIN: &str = r#"<!doctype html><video muted></video><video muted></video><canvas width="320" height="240"></canvas>
<script>
const to = document.querySelector('canvas').getContext('2d', { willReadFrequently: true });
const [file, pieces] = document.querySelectorAll('video');
const seen = video => new Promise(async yes => {
  video.onerror = () => yes('error');
  video.onended = () => {
    to.clearRect(0, 0, 320, 240);
    to.drawImage(video, 0, 0);
    yes(to.getImageData(0, 0, 320, 240).data.some((n, i) => i % 4 < 3 && n > 128));
  };
  await video.play();
});
file.src = 'plain.mp4';
const source = new MediaSource();
source.onsourceopen = async () => {
  const buffer = source.addSourceBuffer('video/mp4; codecs="avc1.42000d"');
  buffer.onupdateend = () => source.endOfStream();
  buffer.appendBuffer(await (await fetch('pieces.mp4')).arrayBuffer());
};
pieces.src = URL.createObjectURL(source);
Promise.all([seen(file), seen(pieces)]).then(all => { window.answer = JSON.stringify(all); });
</script>"#;

/// Videos that play to their end and then again.
const ENDED: &str = r#"<!doctype html><video id="a" muted></video><video id="b" muted></video><video id="c" muted></video><video id="d" muted autoplay></video>
<script>
// What a video says once it ended, and once it plays again.
const next = (v, name) => new Promise((yes, no) => {
  v.addEventListener(name, yes, { once: true });
  setTimeout(() => no(Error('no ' + name)), 15000);
});
const state = v => [v.ended, v.paused, v.readyState, v.currentTime === v.duration];
const again = async (v, start) => {
  const ended = next(v, 'ended'), playing = next(v, 'playing');
  await start();
  await playing;
  const early = v.currentTime < v.duration - .3;
  await ended;
  return [early, ...state(v)];
};
const seek = async (v, time) => {
  const seeked = next(v, 'seeked');
  v.currentTime = time;
  await seeked;
  return [v.ended, v.paused, v.readyState > 2, v.currentTime];
};
const toEnd = async v => {
  const ended = next(v, 'ended');
  v.currentTime = v.duration;
  await ended;
  return state(v);
};
const file = async v => {
  v.src = 'clip.mp4';
  return {
    first: await again(v, () => v.play()),
    play: await again(v, () => v.play()),
    back: await seek(v, .2),
    'play from there': await again(v, () => v.play()),
    'to the end': await toEnd(v),
    'and play': await again(v, () => v.play()),
  };
};
const loop = async v => {
  v.src = 'clip.mp4';
  v.loop = true;
  await v.play();
  await next(v, 'seeked');
  await next(v, 'seeked');
  const looping = [v.ended, v.paused];
  v.loop = false;
  await next(v, 'ended');
  v.loop = true;
  await v.play();
  await next(v, 'seeked');
  await next(v, 'seeked');
  v.pause();
  const paused = [v.ended, v.paused];
  v.currentTime = v.duration;
  await next(v, 'seeked');
  await new Promise(yes => setTimeout(yes, 500));
  return [looping, ...paused, [v.ended, v.paused, v.currentTime === 0]];
};
const media = async v => {
  const source = new MediaSource();
  v.src = URL.createObjectURL(source);
  await next(source, 'sourceopen');
  const buffer = source.addSourceBuffer('video/webm; codecs="vp9"');
  buffer.appendBuffer(await (await fetch('clip.webm')).arrayBuffer());
  await next(buffer, 'updateend');
  source.endOfStream();
  return {
    first: await again(v, () => v.play()),
    play: await again(v, () => v.play()),
    back: await seek(v, .2),
    'play from there': await again(v, () => v.play()),
    'to the end': await toEnd(v),
    'and play': await again(v, () => v.play()),
  };
};
// One that began by itself, moved back after its end.
const autoplay = async v => {
  v.src = 'clip.mp4';
  await next(v, 'ended');
  const back = await seek(v, .2);
  await new Promise(yes => setTimeout(yes, 500));
  return [back.slice(0, 1), v.paused, v.currentTime < .3];
};
const seen = {};
const all = { file: [file, a], loop: [loop, b], 'media source': [media, c], autoplay: [autoplay, d] };
Promise.all(Object.entries(all).map(async ([name, [run, v]]) => {
  seen[name] = await run(v).catch(String);
})).then(() => { window.answer = JSON.stringify(seen); });
</script>"#;

fn ffmpeg() -> std::path::PathBuf {
    std::env::var_os("TEST_FFMPEG").unwrap_or("ffmpeg".into()).into()
}

/// The address of a file.
fn address(file: &std::path::Path) -> String {
    let path = file.display().to_string().replace('\\', "/");
    format!("file://{}{path}", if path.starts_with('/') { "" } else { "/" })
}

/// The files of `dir` on a port of this machine: its address.
fn serve(dir: std::path::PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let here = address.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]);
            let name = request.split(' ').nth(1).unwrap_or("/").trim_start_matches('/');
            let name = name.split('?').next().unwrap_or(name);
            let (status, body) = match std::fs::read(dir.join(name)) {
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 Not Found", Vec::new()),
            };
            let kind = match name.rsplit('.').next() {
                Some("mp4") => "video/mp4",
                Some("webm") => "video/webm",
                Some("pdf") => "application/pdf",
                Some("js" | "ahead") => "text/javascript",
                Some("css") => "text/css",
                Some("svg") => "image/svg+xml",
                _ => "text/html",
            };
            // "/cookies" gives five; "/sent" says which came with it to any site that asks, "/told"
            // to the page that holds it; "/timed" says how long the server took; "/boxed" is a sandboxed page that goes there. A file
            // named ".boxed.html" is a sandboxed page too, and one named ".own.html" takes things from its
            // own site alone. "/away/name", asked at another
            // name of this machine, sends back here.
            let sent = request.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("cookie: ").map(str::to_owned));
            let sent = sent.unwrap_or_default();
            let (status, body, extra) = match name {
                "cookies" => {
                    let set = ["strict=1; SameSite=Strict", "lax=1; SameSite=Lax", "plain=1", "bare=1; SameSite=None", "part=1; Partitioned"];
                    ("200 OK", Vec::new(), set.map(|cookie| format!("Set-Cookie: {cookie}\r\n")).concat())
                }
                "sent" => ("200 OK", sent.into_bytes(), String::new()),
                // Kept a minute by the cache, and a while in coming.
                "script.ahead" => {
                    std::thread::sleep(Duration::from_millis(100));
                    ("200 OK", b"window.ran = 1".to_vec(), "Cache-Control: max-age=60\r\n".into())
                }
                "worker.js" => ("200 OK", b"postMessage(1)".to_vec(), String::new()),
                // One sheet that imports another from the other name of this machine.
                "near.css" => ("200 OK", format!("@import url({}/one.css); p {{ color: red }}", here.replace("127.0.0.1", "localhost")).into_bytes(), String::new()),
                "far.css" => ("200 OK", format!("@import url({here}/one.css); p {{ color: red }}").into_bytes(), String::new()),
                "one.css" => ("200 OK", b"p { margin: 1px }".to_vec(), String::new()),
                "keep" => {
                    let name = "Content-Disposition: attachment; filename=\"x.txt\"; filename*=UTF-8''..%2Fna%C3%AFve%20file.txt\r\n";
                    ("200 OK", format!("kept {sent}").into_bytes(), name.into())
                }
                "locked" if request.to_ascii_lowercase().contains("authorization: basic zm94omrlbg==") => {
                    ("200 OK", b"<body>open".to_vec(), String::new())
                }
                "locked" => ("401 Unauthorized", b"<body>shut".to_vec(), "WWW-Authenticate: Basic realm=\"den\"\r\n".into()),
                "timed" => {
                    let times = "Server-Timing: db;dur=53.2;desc=\"my, db\", cache;desc=hit, x;dur=bad;dur=3\r\n";
                    ("200 OK", b"timed".to_vec(), times.into())
                }
                "told" => {
                    let tell = format!("window.out = '{sent}'; parent.postMessage({{ told: window.out }}, '*');");
                    ("200 OK", format!("<script>{tell}</script>").into_bytes(), String::new())
                }
                "boxed" => {
                    let go = "<script>location = '/told'</script>";
                    ("200 OK", go.into(), "Content-Security-Policy: sandbox allow-scripts\r\n".into())
                }
                // "/to/address" sends to any address.
                name if name.starts_with("to/") => ("302 Found", Vec::new(), format!("Location: {}\r\n", &name["to/".len()..])),
                name if name.starts_with("away/") => {
                    ("302 Found", Vec::new(), format!("Location: {here}/{}\r\n", &name["away/".len()..]))
                }
                name if name.ends_with(".own.html") || name.ends_with(".own.boxed.html") => {
                    let sandbox = if name.ends_with(".boxed.html") { "; sandbox allow-scripts" } else { "" };
                    let policy = "default-src 'self'; script-src 'unsafe-inline'; frame-src *";
                    (status, body, format!("Content-Security-Policy: {policy}{sandbox}\r\n"))
                }
                name if name.ends_with(".boxed.html") => {
                    (status, body, "Content-Security-Policy: sandbox allow-scripts allow-popups\r\n".into())
                }
                name if name.ends_with(".strict.html") => (status, body, "Content-Security-Policy: default-src 'none'\r\n".into()),
                _ => (status, body, String::new()),
            };
            let origin = request.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("origin: ").map(str::to_owned));
            let origin = origin.unwrap_or("*".into());
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Access-Control-Allow-Origin: {origin}\r\n\
                 Access-Control-Allow-Credentials: true\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(&body));
        }
    });
    address
}

/// Pages at both of this machine's names (two hosts, so a page and its frame live on
/// threads of their own): its port, and the frames of `/left` that have been asked for.
/// They are answered once `go` says so.
fn serve_late(go: Arc<AtomicBool>) -> (u16, Arc<AtomicUsize>) {
    const FRAME: &str = "<!doctype html><script>const say = () => parent.postMessage({ who: location.pathname, ancestors: [...location.ancestorOrigins] }, '*'); addEventListener('message', say); say()</script>";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (go, count) = (go.clone(), count.clone());
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let page = |frames: &[&str]| {
                    let frames: String =
                        frames.iter().map(|f| format!("<iframe src='http://localhost:{port}/{f}'></iframe>")).collect();
                    format!(
                        "<!doctype html><script>window.seen = {{}}; addEventListener('message', e => {{ \
                         seen[e.data.who] = e.data.ancestors }})</script>{frames}"
                    )
                };
                let (barred, body) = match request.split(' ').nth(1) {
                    Some("/left") => ("", page(&["late", "barred"])),
                    Some("/next") => ("", page(&[])),
                    Some("/late") => ("", FRAME.to_owned()),
                    Some("/barred") => ("Content-Security-Policy: frame-ancestors 'none'\r\n", FRAME.to_owned()),
                    _ => ("", FRAME.to_owned()),
                };
                if request.starts_with("GET /late ") || request.starts_with("GET /barred ") {
                    count.fetch_add(1, Ordering::SeqCst);
                    while !go.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{barred}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, asked)
}

const CONSOLE: &str = r#"(() => {
  let ran = new Set();
  const get = n => ({ get() { ran.add('get ' + n); return 'x'; }, enumerable: true });
  const call = n => () => { ran.add(n); return 1; };
  const all = o => {
    for (const k of ['stack', 'message', 'name', 'id', 'length', 'source', 'constructor', 'a', '0', Symbol.toStringTag])
      try { Object.defineProperty(o, k, get(String(k))); } catch (e) {}
    return Object.assign(o, { toString: call('toString'), valueOf: call('valueOf'), toSource: call('toSource'), toJSON: call('toJSON') });
  };
  const trap = () => new Proxy({}, { get(t, k) { return (...args) => { ran.add('trap ' + k); return Reflect[k](...args); }; } });
  const things = () => [all(new Error('e')), all({ in: all({}) }), all([1, 2]), all(() => 1), all(/a/), all(new Date(0)),
    all(new Map([[1, 2]])), all(Promise.resolve()), all(document.createElement('p')), document.querySelectorAll('body'),
    new DOMException('d'), new Proxy({}, trap()), Object.create(new Proxy({}, trap())), Symbol('s'), 1n, null];
  for (const m of ['log', 'debug', 'info', 'warn', 'error', 'dir', 'dirxml', 'table', 'trace', 'group'])
    for (const x of things()) { console[m](x); m == 'table' ? console.table([x]) : m == 'dir' || console[m]('%o %O', x, x); }
  for (const x of things()) { console.assert(false, x); console.groupEnd(); console.groupEnd(); }
  const plain = [...ran];
  ran = new Set();
  console.log('%s %d', all({}), all({}));
  const formats = [...ran];
  ran = new Set();
  Promise.reject(all(new Error('e')));
  Promise.reject(new Proxy({}, trap()));
  setTimeout(() => { seen.rejected = [...ran]; }, 200);
  return JSON.stringify({ plain, formats });
})()"#;

/// A page that asks for each of forty files twice at once, and some more times while the
/// first answer is on its way; that one ends when the second one comes. And for one more file
/// twice: the first time with a check that it doesn't pass.
fn serve_together() -> u16 {
    const PAGE: &str = "<!doctype html><script>const text = file => file.then(answer => answer.text()); let left = 41;
        const ask = async file => { const two = [fetch(file), fetch(file)]; await Promise.race(two);
            const more = [1, 2, 3, 4].map(() => text(fetch(file))); await new Promise(done => setTimeout(done, 30));
            fetch('/open' + file); await Promise.all([...two.map(text), ...more]); left--; };
        for (let i = 0; i < 40; i++) ask('/' + i);
        const refused = fetch('/40', { integrity: 'sha256-' + 'A'.repeat(43) + '=' }).catch(() => 0);
        setTimeout(() => { Promise.all([refused, text(fetch('/40'))]).then(() => left--); }, 300);
        setTimeout(() => fetch('/open/40'), 500)</script>";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let asked = asked.clone();
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let name = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let times = {
                    let mut asked = asked.lock().unwrap();
                    asked.push(name.clone());
                    asked.iter().filter(|other| **other == name).count()
                };
                let head = |length| {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: max-age=60\r\n\
                         Content-Length: {length}\r\nConnection: close\r\n\r\n"
                    )
                };
                let Ok(file) = name[1..].parse::<u64>() else {
                    let body = if name == "/" { PAGE } else { "" };
                    let _ = write!(stream, "{}{body}", head(body.len()));
                    return;
                };
                let body = " ".repeat(200_000);
                if times == 1 {
                    let _ = write!(stream, "{} ", head(body.len()));
                }
                while !asked.lock().unwrap().contains(&format!("/open{name}")) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if times == 1 {
                    let _ = write!(stream, "{}", &body[1..]);
                } else {
                    std::thread::sleep(Duration::from_micros(file * 50));
                    let _ = write!(stream, "{}{body}", head(body.len()));
                }
            });
        }
    });
    port
}

/// A page with two frames of another host: one that loads whole, and one whose second half
/// waits for `go`. The port, and what was asked for.
fn serve_half(go: Arc<AtomicBool>) -> (u16, Arc<Mutex<Vec<String>>>) {
    const DONE: &str = "<!doctype html><script>const born = Math.random(); let asked = 0; \
        const say = () => parent.postMessage({ who: 'done', born, asked }, '*'); addEventListener('message', () => { asked++; say() }); say()</script>";
    const FIRST: &str = "<!doctype html><script>const say = part => parent.postMessage({ who: 'half', part }, '*'); say(1)</script>";
    const SECOND: &str = "<script>say(2)</script>";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let list = asked.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (go, list) = (go.clone(), list.clone());
            std::thread::spawn(move || {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let name = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let again = {
                    let mut list = list.lock().unwrap();
                    list.push(name.clone());
                    list.iter().filter(|asked| **asked == name).count() > 1
                };
                // One that doesn't answer, or not the second time.
                if name.starts_with("/silent") || name == "/once" && again {
                    while !go.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n";
                let body = match name.as_str() {
                    "/holder" => format!(
                        "<!doctype html><script>window.seen = {{}}; addEventListener('message', e => {{ seen[e.data.who] = e.data }})</script>\
                         <iframe src='http://localhost:{port}/done'></iframe><iframe src='http://localhost:{port}/half'></iframe>"
                    ),
                    "/done" => DONE.to_owned(),
                    // Long enough for the engine to begin with it.
                    "/half" => format!("{FIRST}{}", " ".repeat(4000)),
                    _ => "<!doctype html>next".to_owned(),
                };
                let _ = write!(stream, "{head}{body}");
                if name == "/half" {
                    while !go.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let _ = write!(stream, "{SECOND}");
                }
            });
        }
    });
    (port, asked)
}

/// The app of `tests/app`, which keeps itself in its service worker. While `silent`, nobody
/// answers. `version` is the one of the worker's script.
fn serve_app(silent: Arc<AtomicBool>, version: Arc<AtomicUsize>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            if silent.load(Ordering::SeqCst) {
                continue;
            }
            let version = version.load(Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut request = [0; 8192];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let path = request.split(' ').nth(1).unwrap_or_default();
                let (html, script, plain) = ("200 OK\r\nContent-Type: text/html", "200 OK\r\nContent-Type: text/javascript", "200 OK\r\nContent-Type: text/plain");
                let (head, body) = match path.split('?').next().unwrap_or_default() {
                    "/app/" => (html, include_str!("app/index.html").to_owned()),
                    "/app/sw.js" => (script, include_str!("app/sw.js").to_owned()),
                    "/app/names.js" => (script, format!("const name = 'version {version}';")),
                    "/app/late.js" => (script, "window.late = 'server'".to_owned()),
                    "/app/data.txt" => (plain, "data".to_owned()),
                    "/app/network" => (plain, "from the server".to_owned()),
                    "/app/framed" => (html, "<p>A frame".to_owned()),
                    "/app/hop" => ("302 Found\r\nLocation: data.txt", String::new()),
                    _ => ("404 Not Found\r\nContent-Type: text/plain", "not here".to_owned()),
                };
                let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    port
}

struct Engine {
    browser: Browser,
    rx: Receiver<Incoming>,
    /// Each tab's picture, as its frames left it.
    pictures: RefCell<HashMap<TabId, Picture>>,
}

impl Engine {
    /// Frames acknowledged, until `found` answers.
    #[track_caller]
    fn until<T>(&self, what: &str, mut found: impl FnMut(&Event) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(20);
        let mut others = Vec::new();
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(Incoming::Frame(frame)) => self.shown(&frame),
                Ok(Incoming::Event(event)) => {
                    if let Some(value) = found(&event) {
                        return value;
                    }
                    others.push(format!("{event:?}").chars().take(160).collect::<String>());
                }
                Ok(Incoming::Exited(why)) => panic!("{why}"),
                Err(_) => break,
            }
        }
        panic!("no {what} in 20 s, but {others:#?}");
    }

    fn shown(&self, frame: &Frame) {
        self.browser.send(Command::FrameShown { tab: frame.tab });
        self.pictures.borrow_mut().entry(frame.tab).or_default().update(frame);
    }

    fn open(&self, tab: TabId, url: &str) {
        self.open_at(tab, url, 1.0);
    }

    fn open_at(&self, tab: TabId, url: &str, scale: f32) {
        self.browser.send(Command::Open { tab, url: url.into(), width: 800, height: 600, scale, private: false });
        self.until("load", |event| {
            matches!(event, Event::Load { tab: t, state: LoadState::Complete } if *t == tab).then_some(())
        });
    }

    #[track_caller]
    fn eval(&self, tab: TabId, script: &str) -> String {
        self.try_eval(tab, script).expect("the script runs")
    }

    #[track_caller]
    fn try_eval(&self, tab: TabId, script: &str) -> Result<String, String> {
        self.browser.send(Command::Eval { tab, id: 1, script: script.into() });
        self.until(&format!("answer to {script}"), |event| match event {
            Event::Evaluated { id: 1, result, .. } => Some(result.clone()),
            _ => None,
        })
    }

    /// The same without the answer, for what the page then does: that may come before it.
    fn run(&self, tab: TabId, script: &str) {
        self.browser.send(Command::Eval { tab, id: 0, script: script.into() });
    }

    /// Whether the tab shows these pixels (`[x, y, "rrggbb"]`), within a while: what
    /// it does show there.
    fn shows(&self, tab: TabId, pixels: &Value) -> Result<(), Value> {
        let pixels = pixels.as_array().unwrap();
        // A Mac without a graphics card takes seconds for what it draws for the first time.
        let end = Instant::now() + Duration::from_secs(20);
        let mut shown = Value::Null;
        let mut frames = 0;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            if let Some(picture) = self.pictures.borrow().get(&tab) {
                shown = pixels
                    .iter()
                    .map(|pixel| {
                        let (x, y) = (pixel[0].as_u64().unwrap(), pixel[1].as_u64().unwrap());
                        let at = (y as usize * picture.width as usize + x as usize) * 4;
                        let [b, g, r] = picture.bgra[at..at + 3] else { unreachable!() };
                        json!([x, y, format!("{r:02x}{g:02x}{b:02x}")])
                    })
                    .collect();
                if shown.as_array() == Some(pixels) {
                    return Ok(());
                }
            }
            if let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) {
                self.shown(&frame);
                frames += usize::from(frame.tab == tab);
            }
        }
        eprintln!("{frames} frames in the last 20 s of the page that is not as in Firefox");
        Err(shown)
    }

    /// Thin lines are all there, and all as thick, at any place between two pixels of the screen: an
    /// underline, a line through and a border of 1px at 60 heights, 1/60 of a pixel apart.
    fn thin_lines(&self, tab: TabId, dir: &std::path::Path) {
        let file = dir.join("thin-lines.html");
        std::fs::write(
            &file,
            "<!doctype html><meta charset=utf-8><style>body{margin:0}
             i{position:absolute;box-sizing:border-box;width:16px;height:20px;overflow:hidden;font:16px/20px sans-serif;
             color:transparent;text-decoration:1px red;text-decoration-skip-ink:none}</style><body><script>
             for (let kind = 0; kind < 3; kind++) for (let k = 0; k < 60; k++) {
               const i = document.createElement('i'); i.textContent = 'mm';
               i.style.left = (kind * 6 + Math.floor(k / 10)) * 20 + 'px'; i.style.top = 10 + k % 10 * 24 + k / 60 + 'px';
               if (kind < 2) i.style.textDecorationLine = ['underline', 'line-through'][kind]; else i.style.borderTop = '1px solid red';
               document.body.append(i);
             }</script>",
        )
        .unwrap();
        for (scale, thickness) in [(1.0, 1), (1.25, 1), (1.5, 1), (1.75, 1), (2.0, 2)] {
            self.open_at(tab, &address(&file), scale);
            let device = |length: usize| (length as f32 * scale) as usize;
            let end = Instant::now() + Duration::from_secs(5);
            let mut wrong = vec!["no picture".to_owned()];
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                if let Some(picture) = self.pictures.borrow().get(&tab) {
                    let red = |x: usize, y: usize| {
                        let at = (y * picture.width as usize + x) * 4;
                        picture.bgra[at..at + 3] == [0, 0, 255]
                    };
                    let tinted = |x: usize, y: usize| {
                        let at = (y * picture.width as usize + x) * 4;
                        picture.bgra[at..at + 3] != [255, 255, 255]
                    };
                    wrong.clear();
                    for (kind, name) in ["underline", "line through", "border"].iter().enumerate() {
                        for k in 0..60 {
                            let x = device((kind * 6 + k / 10) * 20 + 6);
                            let rows = device(10 + k % 10 * 24 - 2)..device(10 + k % 10 * 24 + 21);
                            let all = rows.clone().filter(|y| tinted(x, *y)).count();
                            let whole = rows.filter(|y| red(x, *y)).count();
                            if (all, whole) != (thickness, thickness) {
                                wrong.push(format!("{name} {k}: {whole} of {all}"));
                            }
                        }
                    }
                    if wrong.is_empty() {
                        break;
                    }
                }
                if let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) {
                    self.shown(&frame);
                }
            }
            self.browser.send(Command::Close { tab });
            assert!(wrong.is_empty(), "at {scale}: {}", wrong.join(", "));
        }
    }

    /// A key as a person presses it, "Shift+ArrowLeft" too, with the time a page has between
    /// one and the next.
    fn press(&self, tab: TabId, chord: &str) {
        let (held, key) = chord.rsplit_once('+').map_or((None, chord), |(held, key)| (Some(held), key));
        // What Ctrl does elsewhere is of Cmd on a Mac, and with the arrows and what deletes of Option.
        let held = match held {
            Some("Control") if cfg!(target_os = "macos") => Some(if key.len() == 1 { "Meta" } else { "Alt" }),
            held => held,
        };
        let send = |down: bool, key: &str, held: Option<&str>| {
            let code = match key {
                " " => "Space".to_owned(),
                "Shift" | "Control" | "Meta" | "Alt" => format!("{key}Left"),
                letter if letter.len() == 1 => format!("Key{}", letter.to_uppercase()),
                named => named.to_owned(),
            };
            let modifiers = Modifiers {
                shift: held == Some("Shift"),
                ctrl: held == Some("Control"),
                alt: held == Some("Alt"),
                meta: held == Some("Meta"),
                ..Default::default()
            };
            self.browser.send(Command::Key { tab, down, key: key.into(), code, modifiers, repeat: false });
            std::thread::sleep(Duration::from_millis(50));
        };
        if let Some(held) = held {
            send(true, held, Some(held));
        }
        send(true, key, held);
        if let Some(held) = held {
            send(false, held, None);
        }
        send(false, key, None);
    }

    /// The mouse pressed in one place and let go in another, or in the same: a click. Once the
    /// page is there to see: before, nothing is under the mouse.
    fn drag(&self, tab: TabId, from: (f32, f32), to: (f32, f32)) {
        self.hold(tab, from, to, 30);
    }

    /// The same, held for some milliseconds where it is pressed.
    fn hold(&self, tab: TabId, from: (f32, f32), to: (f32, f32), milliseconds: u64) {
        self.drawn(tab);
        // A short press is sent in one go: a busy machine wakes from 30 ms after 180, and two such
        // sleeps are a button that is really held, as the arrows of a number field then hear it.
        let short = milliseconds <= 30;
        for (action, (x, y), wait) in [
            (MouseAction::Move, from, 30),
            (MouseAction::Down, from, if short { 0 } else { milliseconds }),
            (MouseAction::Move, to, if short && from == to { 0 } else { 30 }),
            (MouseAction::Up, to, 30),
        ] {
            self.browser.send(Command::Mouse { tab, action, button: MouseButton::Left, x, y, at: None });
            std::thread::sleep(Duration::from_millis(wait));
        }
    }

    /// Waits for something to be on the page.
    fn drawn(&self, tab: TabId) {
        let end = Instant::now() + Duration::from_secs(5);
        while !self.pictures.borrow().get(&tab).is_some_and(|picture| picture.bgra.iter().any(|byte| *byte != 255)) {
            let left = end.checked_duration_since(Instant::now()).unwrap_or_else(|| {
                let size = self.pictures.borrow().get(&tab).map(|picture| (picture.width, picture.height));
                panic!("nothing is drawn in the page: {size:?}, {:?}", self.try_eval(tab, "document.documentElement.outerHTML.slice(0, 200)"))
            });
            if let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) {
                self.shown(&frame);
            }
        }
    }

    /// A page asks to show notifications only after a click in it, never for a frame of another
    /// site, and hears what becomes of the ones it shows.
    fn notifies(&self, tab: TabId, dir: &std::path::Path) {
        let here = serve(dir.to_owned());
        let there = here.replace("127.0.0.1", "localhost");
        let frame = "<script>parent.postMessage('frame ' + Notification.permission, '*'); \
                     onclick = () => Notification.requestPermission().then(s => parent.postMessage('frame asked ' + s, '*'))</script>";
        std::fs::write(dir.join("notify-frame.html"), format!("<body style='background:#eee;height:100px'>{frame}")).unwrap();
        std::fs::write(
            dir.join("notify.html"),
            format!(
                "<body style='margin:0'><button id=b style='width:200px;height:100px'>x</button>\
                 <iframe src='{here}/notify-frame.html' style='position:absolute;top:200px;left:0;width:200px;height:100px;border:0'></iframe>\
                 <script>var log = []; onmessage = e => log.push(e.data);
                 b.onclick = () => Notification.requestPermission(s => log.push('called ' + s)).then(s => log.push('asked ' + s));
                 function make(title, o) {{
                   window.n = new Notification(title, o);
                   for (const type of ['show', 'click', 'close', 'error']) n.addEventListener(type, e => log.push(title + ' ' + type + (type == 'click' ? ' ' + navigator.userActivation.isActive : '')));
                 }}</script>"
            ),
        )
        .unwrap();
        let page = format!("{there}/notify.html");
        // What the page heard since the last time, once it is all there.
        let heard = |wanted: &[&str]| {
            let mut log = String::new();
            for _ in 0..100 {
                log = self.eval(tab, "JSON.stringify(log)");
                if log == json!(wanted).to_string() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(log, json!(wanted).to_string());
            self.eval(tab, "log.length = 0; ''");
        };
        let choices = |all: &[(&str, bool)]| {
            self.browser.set_notify_choices(all.iter().map(|(site, allowed)| (site.to_string(), *allowed)).collect());
        };
        let asks = || {
            self.until("question", |event| match event {
                Event::NotifyAsk { tab: from, id, origin } => {
                    assert_eq!((*from, origin.as_str()), (tab, there.as_str()));
                    Some(*id)
                }
                _ => None,
            })
        };
        let shows = || {
            self.until("notification", |event| match event {
                Event::Notify { note, .. } => Some(note.clone()),
                _ => None,
            })
        };
        let closes = |id: u64| {
            self.until("end of a notification", |event| matches!(event, Event::NotifyClose { id: closed, .. } if *closed == id).then_some(()));
        };
        let click = |x: f32, y: f32| self.drag(tab, (x, y), (x, y));

        self.open(tab, &page);
        heard(&["frame denied"]);
        // Nobody clicked: no question. Service workers are there, push is not.
        self.eval(
            tab,
            "log.push([Notification.permission, typeof PushManager, 'serviceWorker' in navigator].join());
             navigator.permissions.query({ name: 'notifications' }).then(s => log.push(s.state))
               .then(() => navigator.permissions.query({ name: 'push' })).then(s => log.push(s.state))
               .then(() => Notification.requestPermission()).then(s => log.push(s))
               .then(() => { make('none'); n.close(); }); ''",
        );
        heard(&["default,undefined,true", "prompt", "denied", "default", "none error"]);
        // A click in the frame of another site: no question either (the next one is the page's).
        // The frame is drawn after the page around it, and before that it is not under the mouse.
        self.shows(tab, &json!([[100, 250, "eeeeee"]])).expect("the frame is drawn");
        click(100.0, 250.0);
        heard(&["frame asked denied"]);

        // Put away without an answer, then allowed, with two asking.
        click(100.0, 50.0);
        self.browser.send(Command::NotifyAsked { tab, id: asks() });
        heard(&["called default", "asked default"]);
        click(100.0, 50.0);
        let first = asks();
        click(100.0, 50.0);
        let second = asks();
        choices(&[(&there, true), (&here, true)]);
        for id in [first, second] {
            self.browser.send(Command::NotifyAsked { tab, id });
        }
        heard(&["called granted", "asked granted", "called granted", "asked granted"]);
        self.eval(tab, "log.push(Notification.permission); document.querySelector('iframe').src += '?'; ''");
        heard(&["granted", "frame denied"]);

        // (A moment later, out of the script's own turn.)
        let soon = |script: &str| self.run(tab, &format!("setTimeout(() => {{ {script} }}, 300); ''"));

        // Shown with its icon, clicked, put away; past that nothing more is heard.
        soon(
            "const c = document.createElement('canvas'); c.width = 400; c.height = 200; const g = c.getContext('2d'); \
             g.fillStyle = '#f00'; g.fillRect(0, 0, 400, 200); \
             make('A', { body: 'b', tag: 't', icon: c.toDataURL(), silent: true, requireInteraction: true });",
        );
        let note = shows();
        assert_eq!((note.origin.as_str(), note.title.as_str(), note.body.as_str(), note.tag.as_str()), (there.as_str(), "A", "b", "t"));
        assert!(note.silent && note.sticky && !note.renotify);
        let (width, height, rgba) = note.icon.expect("an icon");
        assert_eq!((width, height, rgba.len(), &rgba[..4]), (192, 96, 192 * 96 * 4, &[255, 0, 0, 255][..]));
        for news in [NotifyNews::Shown, NotifyNews::Clicked, NotifyNews::Closed, NotifyNews::Closed] {
            self.browser.send(Command::NotifyNews { tab, id: note.id, news });
        }
        heard(&["A show", "A click true", "A close"]);
        soon("n.close(); make('B', { icon: '/none.png' });");
        let note = shows();
        assert_eq!((note.title.as_str(), &note.icon), ("B", &None));
        self.browser.send(Command::NotifyNews { tab, id: note.id, news: NotifyNews::Shown });
        soon("n.close(); n.close();");
        closes(note.id);
        heard(&["B show", "B close"]);

        // One that the system refuses was never shown.
        soon("make('D');");
        let refused = shows().id;
        self.browser.send(Command::NotifyNews { tab, id: refused, news: NotifyNews::Failed });
        heard(&["D error"]);

        // A page that goes leaves its notification, which nobody hears any more, and takes its
        // question away.
        soon("make('C');");
        let left = shows().id;
        self.open(tab + 2, &page);
        self.browser.send(Command::Close { tab });
        self.browser.send(Command::NotifyNews { tab, id: left, news: NotifyNews::Clicked });
        choices(&[]);
        self.open(tab + 1, &page);
        let tab = tab + 1;
        self.drag(tab, (100.0, 50.0), (100.0, 50.0));
        let id = self.until("question", |event| match event {
            Event::NotifyAsk { id, .. } => Some(*id),
            _ => None,
        });
        self.browser.send(Command::Navigate { tab, url: format!("{there}/notify-frame.html") });
        self.until("question withdrawn", |event| matches!(event, Event::NotifyAskGone { id: gone, .. } if *gone == id).then_some(()));
        for tab in [tab, tab + 1] {
            self.browser.send(Command::Close { tab });
        }
    }

    /// A date's calendar, the dialog for files, a menu's options and the panel of colours are the
    /// app's: the page asks, and has what was chosen.
    fn fields_the_app_fills(&self, tab: TabId, dir: &std::path::Path) {
        std::fs::write(dir.join("fields.html"), FIELDS).unwrap();
        self.open(tab, &address(&dir.join("fields.html")));

        // The calendar's button is at the end of the field.
        self.drag(tab, (195.0, 25.0), (195.0, 25.0));
        let asked = self.until("the calendar", |event| match event {
            Event::Date { time, value, min, max, x, y, height, .. } => {
                Some((*time, value.clone(), min.clone(), max.clone(), *x, *y, *height))
            }
            _ => None,
        });
        assert_eq!(asked, (false, "2026-12-25".into(), "2026-12-01".into(), "".into(), 10, 10, 30));
        self.browser.send(Command::DateDone { tab, value: Some("2026-12-31".into()) });

        self.drag(tab, (20.0, 65.0), (20.0, 65.0));
        let asked = self.until("the dialog", |event| match event {
            Event::Files { multiple, directory, .. } => Some((*multiple, *directory)),
            _ => None,
        });
        assert_eq!(asked, (true, false));
        let files = ["one.txt", "two.txt"].map(|name| dir.join(name));
        for file in &files {
            std::fs::write(file, "text").unwrap();
        }
        self.browser.send(Command::FilesDone { tab, paths: Some(files.into()) });

        // The first click also gives the menu the focus, a moment later: the choice still counts.
        self.drag(tab, (20.0, 105.0), (20.0, 105.0));
        let asked = self.until("the menu", |event| match event {
            Event::Select { options, selected, .. } => Some((options.len(), *selected)),
            _ => None,
        });
        assert_eq!(asked, (2, Some(0)));
        std::thread::sleep(Duration::from_millis(300));
        self.browser.send(Command::SelectDone { tab, chosen: Some(1) });

        // The colours one goes over, and the last; then others, and Esc.
        let color = |value, done| self.browser.send(Command::Color { tab, value, done });
        for (opened, last) in [([0x56, 0x3d, 0x7c], Some([4, 5, 6])), ([4, 5, 6], None)] {
            self.drag(tab, (100.0, 145.0), (100.0, 145.0));
            let asked = self.until("the colours", |event| match event {
                Event::Color { value, x, y, height, .. } => Some((*value, *x, *y, *height)),
                _ => None,
            });
            assert_eq!(asked, (opened, 10, 130, 30));
            // The page is busy as they come: it has them in their order.
            self.eval(tab, "setTimeout(() => { const end = performance.now() + 500; while (performance.now() < end); }); ''");
            std::thread::sleep(Duration::from_millis(100));
            color(Some([1, 2, 3]), false);
            color(last, true);
        }

        // Another day, at the same hour of the afternoon.
        self.drag(tab, (195.0, 185.0), (195.0, 185.0));
        let asked = self.until("the calendar", |event| match event {
            Event::Date { half_days, .. } => Some(half_days.clone()),
            _ => None,
        });
        // How the field writes its times, for the list of them.
        assert_eq!(asked, Some(["{} AM", "{} PM"].map(String::from)));
        self.browser.send(Command::DateDone { tab, value: Some("2026-12-31".into()) });

        let end = Instant::now() + Duration::from_secs(5);
        let wanted = r##"["d input 2026-12-31","d change 2026-12-31","f input one.txt two.txt","f change one.txt two.txt","s input two","s change two","c input #010203","c input #040506","c change #040506","c input #010203","c input #040506","l input 2026-12-31T15:05","l change 2026-12-31T15:05"]"##;
        loop {
            let seen = self.eval(tab, "JSON.stringify(seen)");
            if seen == wanted {
                break;
            }
            assert!(Instant::now() < end, "{seen}");
            std::thread::sleep(Duration::from_millis(50));
        }
        self.browser.send(Command::Close { tab });
    }

    /// The pages of small_pages.json, as in Firefox.
    fn small_pages(&self, dir: &std::path::Path) {
        let pages: Vec<Value> = serde_json::from_str(SMALL_PAGES).unwrap();
        self.browser.send(Command::ClearData { cookies: true, storage: true, cache: true });
        let mut wrong = Vec::new();
        let served = serve(dir.to_owned());
        for (page, tab) in pages.iter().zip(100..) {
            let name = page["name"].as_str().unwrap();
            // Its answer has the height of lines in pixels, which Firefox rounds in another way elsewhere.
            if page["linux"] == true && !cfg!(target_os = "linux") || page["mac"] == false && cfg!(target_os = "macos") {
                continue;
            }
            let file = dir.join(format!("{tab}.html"));
            let html = page["html"].as_str().unwrap();
            let style = "*{margin:0}body{font:16px/20px sans-serif}";
            std::fs::write(&file, format!("<!doctype html><meta charset=utf-8><style>{style}</style>{html}")).unwrap();
            let at = if page["http"] == true { format!("{served}/{tab}.html") } else { address(&file) };
            BUSY.store(page["busy"].as_u64().unwrap_or(0), Ordering::Relaxed);
            self.open_at(tab, &at, page["scale"].as_f64().unwrap_or(1.0) as f32);
            if page["dark"] == true {
                self.browser.send(Command::Theme { tab, dark: true });
            }
            for drag in page["mouse"].as_array().into_iter().flatten() {
                let at: Vec<f32> = drag.as_array().unwrap().iter().map(|at| at.as_f64().unwrap() as f32).collect();
                self.hold(tab, (at[0], at[1]), (at[2], at[3]), at.get(4).map_or(30, |held| *held as u64));
            }
            for turn in page["wheel"].as_array().into_iter().flatten() {
                let turn: Vec<f64> = turn.as_array().unwrap().iter().map(|at| at.as_f64().unwrap()).collect();
                self.drawn(tab);
                self.browser.send(Command::Wheel { tab, dx: turn[2], dy: turn[3], x: turn[0] as f32, y: turn[1] as f32 });
                // Two in the same frame would be one.
                let end = Instant::now() + Duration::from_millis(300);
                while let Some(left) = end.checked_duration_since(Instant::now()) {
                    if let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) {
                        self.shown(&frame);
                    }
                }
            }
            for key in page["keys"].as_array().into_iter().flatten() {
                self.press(tab, key.as_str().unwrap());
            }
            // The key that `press` holds there in place of Ctrl.
            let firefox = match &page["firefox"] {
                Value::Array(list) if cfg!(target_os = "macos") => {
                    list.iter().map(|it| it.as_str().map_or(it.clone(), |it| it.replace("Control 17", "Meta 224").into())).collect()
                }
                it => it.clone(),
            };
            if let Some(script) = page["script"].as_str() {
                // What a page finds out by asking a server takes it a moment. One that goes
                // to another origin is refused its own window for an instant.
                let end = Instant::now() + Duration::from_secs(5);
                let answer = loop {
                    // One whose thread stopped does not hide what the others answer.
                    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.try_eval(tab, &format!("JSON.stringify({script})"))
                    }));
                    let answer = match asked {
                        Ok(Ok(answer)) => serde_json::from_str(&answer).unwrap_or_default(),
                        Ok(Err(error)) => Value::String(error),
                        Err(_) => break Value::String("no answer".into()),
                    };
                    if answer == firefox || Instant::now() > end {
                        break answer;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                if answer != firefox {
                    // Of two lists only what differs, or the end is cut.
                    let differ = match (answer.as_array(), firefox.as_array()) {
                        (Some(ours), Some(theirs)) if ours.len() == theirs.len() => {
                            let pairs = ours.iter().zip(theirs).enumerate().filter(|(_, (ours, theirs))| ours != theirs);
                            pairs.map(|(at, (ours, theirs))| format!("[{at}] {ours}, in Firefox {theirs}")).collect::<Vec<_>>().join("; ")
                        }
                        _ => format!("{answer}, in Firefox {firefox}"),
                    };
                    wrong.push(format!("{name}: {differ}"));
                }
            }
            if !page["pixels"].is_null() &&
                let Err(shown) = self.shows(tab, &page["pixels"])
            {
                wrong.push(format!("{name}: {shown}, in Firefox {}", page["pixels"]));
            }
            self.browser.send(Command::Close { tab });
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A video's pictures come in order: a decoder on the graphics card may write the next one
    /// over one that is still to be shown. `varco-video`, when it is beside the FFmpeg at
    /// hand and this machine has a card for it.
    fn pictures_in_order(&self, tab: TabId, dir: &std::path::Path) {
        let bars = (0..8)
            .map(|bar| format!("drawbox=x={}:w=40:h=240:color=white:t=fill:enable='mod(floor(n/{}),2)'", bar * 40, 1 << bar))
            .collect::<Vec<_>>();
        let made = std::process::Command::new(ffmpeg())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:size=320x240:rate=30:duration=5", "-vf", &bars.join(",")])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(dir.join("order.mp4"))
            .status();
        if !made.is_ok_and(|status| status.success()) {
            eprintln!("no ffmpeg here that makes H.264: the order of pictures is not tested");
            return;
        }
        std::fs::write(dir.join("order.html"), IN_ORDER).unwrap();
        self.open(tab, &format!("{}/order.html", serve(dir.to_owned())));
        assert_eq!(self.answer(tab), json!([true, 149, [], true, [], 320, 240, true]));
        self.browser.send(Command::Close { tab });
    }

    /// A drawing too large to be drawn where it is asked for is seen all the time that it moves, and moving:
    /// whether it moves by itself, a script starts it in a page where nothing else does, or a script moves a
    /// part of it for each frame.
    fn moving_drawings(&self, tab: TabId, dir: &std::path::Path) {
        for (width, height) in [(600, 120), (300, 300)] {
            for how in ["by itself", "begun by a script", "moved by a script"] {
                let what = format!("a drawing of {width}x{height}, {how}");
                let moving = match how {
                    "moved by a script" => format!(
                        "<g id=g transform='translate(-{width} 0)'><rect y=40 height=40 width={width} fill=#0000ff /></g></svg>\
                         <script>const step = now => {{ const at = Math.abs(now / 1000 % 2 - 1); \
                         g.setAttribute('transform', `translate(${{-{width} * at}} 0)`); requestAnimationFrame(step) }}; \
                         requestAnimationFrame(step)</script>"
                    ),
                    _ => format!(
                        "<rect y=40 height=40 width=0 fill=#0000ff><animate id=a attributeName=width values='0;{width};0' \
                         dur=2s begin={} repeatCount=indefinite /></rect></svg>",
                        if how == "by itself" { "0s" } else { "indefinite" }
                    ),
                };
                let file = dir.join("moving.html");
                std::fs::write(&file, format!(
                    "<!doctype html><style>*{{margin:0}}svg{{display:block}}</style><svg width={width} height={height}>\
                     <rect width={width} height=20 fill=#008000 />{moving}"
                )).unwrap();
                self.open(tab, &address(&file));
                if how == "begun by a script" {
                    self.shows(tab, &json!([[10, 10, "008000"], [100, 60, "ffffff"]])).expect(&what);
                    // The page has been still for a while.
                    std::thread::sleep(Duration::from_millis(500));
                    self.run(tab, "a.beginElement()");
                }
                self.shows(tab, &json!([[10, 10, "008000"], [100, 60, "0000ff"]])).expect(&what);
                let (mut turns, mut is_blue) = (0, true);
                let end = Instant::now() + Duration::from_secs(20);
                while turns < 4 {
                    let left = end.checked_duration_since(Instant::now()).unwrap_or_else(|| panic!("{what}: it stands still"));
                    let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) else { continue };
                    self.shown(&frame);
                    let pictures = self.pictures.borrow();
                    let picture = &pictures[&tab];
                    let at = |x: usize, y: usize| &picture.bgra[(y * picture.width as usize + x) * 4..][..3];
                    assert_eq!(at(10, 10), [0, 0x80, 0], "{what}: gone while it moves");
                    if (at(100, 60) == [0xff, 0, 0]) != is_blue {
                        is_blue = !is_blue;
                        turns += 1;
                    }
                }
            }
        }
        self.browser.send(Command::Close { tab });
    }

    /// H.264 of the plain Baseline kind, which cards do not take. After its first error the
    /// decoder leaves out the rest without another word, and a video that short is over by then:
    /// FFmpeg shows it.
    fn plain_baseline(&self, tab: TabId, dir: &std::path::Path) {
        for (name, how) in [("plain.mp4", "+faststart"), ("pieces.mp4", "+frag_keyframe+empty_moov+default_base_moof")] {
            let made = std::process::Command::new(ffmpeg())
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=0.8", "-c:v", "libx264"])
                .args(["-profile:v", "baseline", "-level", "1.3", "-pix_fmt", "yuv420p", "-movflags", how])
                .arg(dir.join(name))
                .status();
            if !made.is_ok_and(|status| status.success()) {
                eprintln!("no ffmpeg here that makes H.264: plain Baseline is not tested");
                return;
            }
            // x264 says that it keeps to the part which every decoder knows: here it does not.
            let mut file = std::fs::read(dir.join(name)).unwrap();
            for from in [&b"\x67\x42\xc0"[..], b"avcC\x01\x42\xc0"] {
                let at = file.windows(from.len()).position(|bytes| bytes == from).unwrap();
                file[at + from.len() - 1] = 0;
            }
            std::fs::write(dir.join(name), file).unwrap();
        }
        std::fs::write(dir.join("plain.html"), PLAIN).unwrap();
        self.open(tab, &format!("{}/plain.html", serve(dir.to_owned())));
        assert_eq!(self.answer(tab), json!([true, true]));
        self.browser.send(Command::Close { tab });
    }

    /// What a page leaves in `window.answer`, once its videos are done.
    fn answer(&self, tab: TabId) -> Value {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            let answer = self.eval(tab, "String(window.answer)");
            if answer != "undefined" {
                return serde_json::from_str(&answer).unwrap();
            }
            assert!(Instant::now() < end, "the videos never finished");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Videos play again after their end: files, one that loops, and a media
    /// source, as in Firefox. The clips are made by the FFmpeg at hand.
    fn ended_videos(&self, tab: TabId, dir: &std::path::Path) {
        for (name, codec) in [("clip.mp4", &["libx264", "-pix_fmt", "yuv420p"][..]), ("clip.webm", &["libvpx-vp9", "-g", "25"][..])] {
            let made = std::process::Command::new(ffmpeg())
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=25:duration=1.2", "-c:v"])
                .args(codec)
                .arg(dir.join(name))
                .status();
            if !made.is_ok_and(|status| status.success()) {
                eprintln!("no ffmpeg here that makes {name}: videos not tested");
                return;
            }
        }
        std::fs::write(dir.join("ended.html"), ENDED).unwrap();
        self.open(tab, &format!("{}/ended.html", serve(dir.to_owned())));
        let answer = self.answer(tab);
        let ended = json!([true, true, true, 2, true]);
        let back = json!([false, true, true, 0.2]);
        assert_eq!(
            answer,
            json!({
                "file": {
                    "first": ended, "play": ended, "back": back, "play from there": ended,
                    "to the end": [true, true, 2, true], "and play": ended,
                },
                "loop": [[false, false], false, true, [false, true, false]],
                "media source": {
                    "first": ended, "play": ended, "back": back, "play from there": ended,
                    "to the end": [true, true, 2, true], "and play": ended,
                },
                "autoplay": [[false], true, true],
            })
        );
        self.browser.send(Command::Close { tab });
    }

    /// A page left before its frames have come: the next one works, frames from
    /// the same host too; and after Back a frame knows who holds it, so one that no page
    /// may hold is still not shown.
    fn left_early(&self, tab: TabId) {
        let go = Arc::new(AtomicBool::new(false));
        let (port, asked) = serve_late(go.clone());
        let holder = format!("http://127.0.0.1:{port}");
        let open = |page| Command::Open { tab, url: format!("{holder}/{page}"), width: 800, height: 600, scale: 1.0, private: false };
        self.browser.send(open("left"));
        for _ in 0..200 {
            if asked.load(Ordering::SeqCst) == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 2, "the frames are asked for");
        self.browser.send(Command::Navigate { tab, url: format!("{holder}/next") });
        self.until("the next page", |event| {
            matches!(event, Event::Load { state: LoadState::Complete, .. }).then_some(())
        });
        go.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));
        let frame = format!("http://localhost:{port}/frame");
        self.eval(tab, &format!("document.body.append(Object.assign(document.createElement('iframe'), {{ src: '{frame}' }})); ''"));
        assert_eq!(self.seen(tab, "/frame")["/frame"], json!([holder]), "the next page's frame lives");

        self.browser.send(Command::Back { tab });
        self.until("the page left", |event| {
            matches!(event, Event::Url { url, .. } if url.ends_with("/left")).then_some(())
        });
        // Asked again and again: the page may still be the next one for a moment.
        let mut seen = Value::Null;
        for _ in 0..50 {
            self.eval(tab, "for (let i = 0; i < frames.length; i++) frames[i].postMessage('', '*'); ''");
            std::thread::sleep(Duration::from_millis(100));
            seen = serde_json::from_str(&self.eval(tab, "JSON.stringify(seen)")).unwrap();
            if !seen["/late"].is_null() {
                break;
            }
        }
        assert_eq!(seen, json!({ "/late": [holder] }), "who holds the late frame, and no barred one");
        self.browser.send(Command::Close { tab });
    }

    /// The documents and the bodies that a script makes are not a page that loads.
    fn makes_documents(&self, tab: TabId) {
        self.open(tab, "data:text/html,<title>before</title>");
        self.eval(
            tab,
            "setTimeout(() => { new DOMParser().parseFromString('<p>x', 'text/html'); \
             document.implementation.createHTMLDocument('y'); document.body = document.createElement('body'); \
             document.write('z') }, 200); setTimeout(() => document.title = 'after', 700); ''",
        );
        self.until("the title", |event| match event {
            Event::Load { state, .. } => panic!("a load is told: {state:?}"),
            Event::Title { title, .. } => (title.as_deref() == Some("after")).then_some(()),
            _ => None,
        });
        self.browser.send(Command::Close { tab });
    }

    /// A tab shown again, after a moment and after its graphics memory was given back, shows the page
    /// as it is now, and nothing white before it.
    fn hidden_for_a_while(&self, tab: TabId, dir: &std::path::Path) {
        let page = dir.join("hidden.html");
        std::fs::write(&page, "<!doctype html><body style='margin: 0; height: 100vh; background: #d2b48c'>A tab").unwrap();
        self.open(tab, &address(&page));
        self.shows(tab, &json!([[400, 300, "d2b48c"]])).unwrap();
        for (hidden, color) in [(1, "228b22"), (7, "4169e1")] {
            self.browser.send(Command::Show { tab, shown: false });
            std::thread::sleep(Duration::from_secs(hidden));
            self.eval(tab, &format!("document.body.style.background = '#{color}'; ''"));
            self.browser.send(Command::Show { tab, shown: true });
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let left = end.checked_duration_since(Instant::now()).expect("the page is shown again");
                let Ok(Incoming::Frame(frame)) = self.rx.recv_timeout(left) else {
                    continue;
                };
                self.shown(&frame);
                let picture = &self.pictures.borrow()[&tab];
                let at = (300 * picture.width as usize + 400) * 4;
                let [b, g, r] = picture.bgra[at..at + 3] else { unreachable!() };
                assert_ne!((r, g, b), (255, 255, 255), "white after {hidden} s");
                if format!("{r:02x}{g:02x}{b:02x}") == color {
                    break;
                }
            }
        }
    }

    /// A site that never answers doesn't hold the tab: another address, Back and Stop leave it,
    /// also when it is the tab's first page or a step in its history.
    fn silent_site(&self, tab: TabId) {
        let go = Arc::new(AtomicBool::new(false));
        let (port, asked) = serve_half(go.clone());
        let site = format!("http://127.0.0.1:{port}");
        let visit = |tab, name: &str| self.browser.send(Command::Navigate { tab, url: format!("{site}{name}") });
        let is_asked = |name: &str, times: usize| {
            for _ in 0..200 {
                if asked.lock().unwrap().iter().filter(|asked| *asked == name).count() >= times {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{name} is asked for: {:?}", asked.lock().unwrap());
        };
        let comes = |tab, name: &str| {
            for _ in 0..100 {
                if self.try_eval(tab, "location.pathname + document.readyState").is_ok_and(|at| at == format!("{name}complete")) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{name} comes in tab {tab}");
        };
        let first = |tab, name: &str| {
            self.browser.send(Command::Open { tab, url: format!("{site}{name}"), width: 800, height: 600, scale: 1.0, private: false });
            is_asked(name, 1);
        };

        // The tab's first page.
        first(tab, "/silent-first");
        visit(tab, "/once");
        comes(tab, "/once");
        let stopped = tab + 1;
        first(stopped, "/silent-stopped");
        self.browser.send(Command::Stop { tab: stopped });
        visit(stopped, "/next");
        comes(stopped, "/next");

        // From a page: another address, and Back.
        visit(tab, "/silent-left");
        is_asked("/silent-left", 1);
        visit(tab, "/a");
        comes(tab, "/a");
        visit(tab, "/b");
        comes(tab, "/b");
        visit(tab, "/silent-back");
        is_asked("/silent-back", 1);
        self.browser.send(Command::Back { tab });
        comes(tab, "/a");

        // A step in the history to a page the engine has let go of, which it asks for again.
        for name in ["/c", "/d", "/e", "/f"] {
            visit(tab, name);
            comes(tab, name);
        }
        let ends = |what: &str, wanted: (bool, bool)| {
            self.until(what, |event| match event {
                Event::History { back, forward, .. } => ((*back, *forward) == wanted).then_some(()),
                _ => None,
            });
        };
        self.browser.send(Command::Go { tab, delta: -5 });
        is_asked("/once", 2);
        ends("step back", (false, true));
        self.browser.send(Command::Stop { tab });
        ends("way back to the page", (true, false));
        comes(tab, "/f");
        self.browser.send(Command::Go { tab, delta: -5 });
        is_asked("/once", 3);
        self.browser.send(Command::Forward { tab });
        comes(tab, "/a");

        // Stop, and then the answers come.
        visit(tab, "/silent-stop");
        is_asked("/silent-stop", 1);
        self.browser.send(Command::Stop { tab });
        go.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));
        comes(tab, "/a");
        comes(stopped, "/next");
        for tab in [tab, stopped] {
            self.browser.send(Command::Close { tab });
        }
    }

    /// A page left with one frame loaded and one half way: after Back the first is
    /// as it was, and the other goes on from where it had stopped.
    fn left_half_way(&self, tab: TabId) {
        let go = Arc::new(AtomicBool::new(false));
        let (port, asked) = serve_half(go.clone());
        let holder = format!("http://127.0.0.1:{port}");
        self.browser.send(Command::Open { tab, url: format!("{holder}/holder"), width: 800, height: 600, scale: 1.0, private: false });
        for _ in 0..200 {
            if asked.lock().unwrap().iter().any(|name| name == "/half") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let so_far = asked.lock().unwrap().clone();
        assert!(so_far.iter().any(|name| name == "/half"), "the half frame is asked for: {so_far:?}");
        assert_eq!(self.seen(tab, "half")["half"]["part"], 1);
        let before = self.seen(tab, "done")["done"].clone();
        self.eval(tab, "window.typed = 'kept'; ''");

        self.browser.send(Command::Navigate { tab, url: format!("{holder}/next") });
        self.until("the next page", |event| {
            matches!(event, Event::Load { state: LoadState::Complete, .. }).then_some(())
        });
        std::thread::sleep(Duration::from_millis(500));
        go.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(1));

        self.browser.send(Command::Back { tab });
        self.until("the page left", |event| {
            matches!(event, Event::Url { url, .. } if url.ends_with("/holder")).then_some(())
        });
        let mut now = Value::Null;
        for _ in 0..50 {
            self.eval(tab, "if (window.typed) frames[0].postMessage('', '*'); ''");
            std::thread::sleep(Duration::from_millis(100));
            now = serde_json::from_str(&self.eval(tab, "JSON.stringify([window.typed, seen])")).unwrap();
            if now[1]["half"]["part"] == 2 && now[1]["done"]["asked"].as_u64() > Some(0) {
                break;
            }
        }
        assert_eq!((&now[0], &now[1]["done"]["born"]), (&json!("kept"), &before["born"]), "the same page and frame");
        assert!(now[1]["done"]["asked"].as_u64() > Some(0), "the loaded frame answers: {now}");
        assert_eq!(now[1]["half"]["part"], 2, "the other goes on");
        let mut asked = asked.lock().unwrap().clone();
        asked.retain(|name| name != "/favicon.ico");
        asked.sort();
        assert_eq!(asked, ["/done", "/half", "/holder", "/next"], "nothing is loaded again");
        self.browser.send(Command::Close { tab });
    }

    /// Tabs opened while a page keeps starting workers: each of them loads.
    fn beside_workers(&self, dir: &std::path::Path) {
        let page = dir.join("workers.html");
        let script = "setInterval(() => new Worker('data:text/javascript,close()'), 2)";
        std::fs::write(&page, format!("<!doctype html><script>{script}</script>")).unwrap();
        self.open(50, &address(&page));
        for tab in 51..81 {
            self.open(tab, &address(&dir.join("frame.html")));
            self.browser.send(Command::Close { tab });
        }
        self.browser.send(Command::Close { tab: 50 });
    }

    /// A file asked for again while it is on its way comes to all who asked, also when
    /// another answer takes its place in the cache as it ends, and when the one who
    /// asked first turns it down.
    fn asked_together(&self, tab: TabId) {
        self.open(tab, &format!("http://127.0.0.1:{}/", serve_together()));
        let mut left = String::new();
        for _ in 0..100 {
            left = self.eval(tab, "String(left)");
            if left == "0" {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(left, "0", "the files that never came whole");
        self.browser.send(Command::Close { tab });
    }

    /// A sandbox ends with the page that has it, but the window it opened keeps it for good,
    /// whoever writes its address, unless `allow-popups-to-escape-sandbox`. The answers
    /// are Firefox's.
    fn sandboxes(&self, tab: TabId, dir: &std::path::Path) {
        const OWN: &str = "own storage";
        const BOXED: &str = "null SecurityError";
        let here = serve(dir.to_owned());
        let there = here.replace("127.0.0.1", "localhost");
        let who = "const who = () => { let kept = 'storage'; try { sessionStorage.length } catch (e) { kept = e.name } \
                   return (self.origin == 'null' ? 'null ' : 'own ') + kept };";
        let page = |name: &str, body: &str| std::fs::write(dir.join(name), format!("<!doctype html><script>{who}</script>{body}")).unwrap();
        let frame = |sandbox: &str, script: &str| format!("<iframe {sandbox} srcdoc=\"<script>{script}</script>\"></iframe>");
        page("plain.html", "<script>parent.postMessage(who(), '*')</script>");
        page("again.html", "");
        page("still.html", "");
        page("still.boxed.html", "");
        page("goes.boxed.html", &format!("<script>location = '{there}/plain.html'</script>"));
        page("opens.boxed.html", &format!("<script>open('{there}/plain.html')</script>"));
        page("kept.html", &frame("sandbox='allow-scripts allow-popups'", &format!("open('{there}/plain.html')")));
        page("free.html", &frame("sandbox='allow-scripts allow-popups allow-popups-to-escape-sandbox'", &format!("open('{there}/plain.html')")));
        let told = "<script>onmessage = e => { window.told = e.data }</script>";
        page("inner.html", &format!("{told}{}", frame("sandbox='allow-scripts'", &format!("location = '{there}/plain.html'"))));
        page("step.html", "<script>onload = () => setTimeout(() => parent.postMessage(location.search + ' ' + who(), '*'), 20); onmessage = e => { location.search = e.data }</script>");
        for (name, sandbox) in [("past.html", "sandbox='allow-scripts'"), ("open.html", "")] {
            page(name, &format!("{told}<iframe {sandbox} src='{here}/step.html?1'></iframe>"));
        }
        page("outer.html", &format!("{told}<iframe src='{there}/goes.boxed.html'></iframe>"));
        // What a page that takes things from its own site alone has of its site, and of the other.
        let things = format!(
            "<link rel='stylesheet' href='{there}/one.css'><p>text</p><script>const had = {{}}; \
             const had_all = () => `${{getComputedStyle(document.querySelector('p')).marginTop}} ${{had.near}} ${{had.far}}`; \
             for (const [name, site] of [['near', '{there}'], ['far', '{here}']]) {{ const picture = new Image(); \
             picture.onload = () => had[name] = 'had'; picture.onerror = () => had[name] = 'kept out'; picture.src = site + '/dot.svg' }}</script>"
        );
        std::fs::write(dir.join("dot.svg"), "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>").unwrap();
        std::fs::write(dir.join("some.pdf"), "%PDF-1.4").unwrap();
        page("site.own.html", &things);
        page("site.own.boxed.html", &things);

        let wrong = RefCell::new(Vec::new());
        let is = |tab: TabId, script: &str, at: &str, wanted: &str, what: &str| {
            // (`location` says no to a page being left; one that has just come has not run yet.)
            let script = format!("document.URL.endsWith('{at}') && document.readyState == 'complete' ? String({script}) : 'at ' + document.URL");
            let mut answer = String::new();
            for _ in 0..100 {
                answer = self.eval(tab, &script);
                if answer == wanted {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            wrong.borrow_mut().push(format!("{what}: {answer}, in Firefox {wanted}"));
        };
        let go = |tab: TabId, page: &str| self.browser.send(Command::Navigate { tab, url: format!("{there}/{page}") });

        self.open(tab, &format!("{here}/goes.boxed.html"));
        is(tab, "who()", "/plain.html", OWN, "the page a sandboxed one goes to");
        go(tab, "still.boxed.html");
        is(tab, "who()", "/still.boxed.html", BOXED, "a page with a sandbox of its own");
        const ITS_SITE: &str = "1px had kept out";
        for (at, origin) in [("site.own.html", OWN), ("site.own.boxed.html", BOXED)] {
            go(tab, at);
            is(tab, "who()", at, origin, "a page with things of its own site alone");
            is(tab, "had_all()", at, ITS_SITE, &format!("the things of {at}"));
        }
        go(tab, "again.html");
        is(tab, "who()", "/again.html", OWN, "an address written after a sandboxed page");
        go(tab, "outer.html");
        is(tab, "window.told", "/outer.html", OWN, "in a frame, the page a sandboxed one goes to");
        go(tab, "inner.html");
        is(tab, "window.told", "/inner.html", BOXED, "the page a sandboxed frame goes to");
        // Back to a page the history has thrown away (it keeps three), with the sandbox the frame
        // has by then.
        for (at, before, change, after) in [
            ("past.html", BOXED, "", BOXED),
            ("past.html", BOXED, "document.querySelector('iframe').removeAttribute('sandbox');", OWN),
            ("open.html", OWN, "document.querySelector('iframe').sandbox = 'allow-scripts';", BOXED),
        ] {
            go(tab, "again.html");
            is(tab, "1", "/again.html", "1", "a page in between");
            go(tab, at);
            is(tab, "window.told", at, &format!("?1 {before}"), "the first page of a frame");
            for step in 2..=6 {
                self.eval(tab, &format!("document.querySelector('iframe').contentWindow.postMessage('?{step}', '*'); ''"));
                is(tab, "window.told", at, &format!("?{step} {before}"), "the next page of a frame");
            }
            self.eval(tab, &format!("{change} history.go(-5); ''"));
            is(tab, "window.told", at, &format!("?1 {after}"), &format!("a frame of {at} back at its first page, after «{change}»"));
        }
        self.browser.send(Command::Close { tab });

        for (opener, wanted) in [("kept.html", BOXED), ("opens.boxed.html", BOXED), ("free.html", OWN)] {
            // (Nobody clicks on this page: only an agent's opens a window by itself.)
            self.browser.send(Command::Automated { tab });
            self.browser.send(Command::Open { tab, url: format!("{here}/{opener}"), width: 800, height: 600, scale: 1.0, private: false });
            let (url, flags) = self.until("window", |event| match event {
                Event::OpenTab { url, sandbox, .. } => Some((url.clone(), *sandbox)),
                _ => None,
            });
            // As the app does.
            let window = tab + 1;
            if flags != 0 {
                self.browser.send(Command::Sandboxed { tab: window, flags });
            }
            self.open(window, &url);
            is(window, "who()", "/plain.html", wanted, &format!("the window opened by {opener}"));
            self.eval(window, "location = '/still.html'; ''");
            is(window, "who()", "/still.html", wanted, &format!("the window opened by {opener}, gone elsewhere"));
            go(window, "again.html");
            is(window, "who()", "/again.html", wanted, &format!("the window opened by {opener}, at a written address"));
            self.browser.send(Command::Reload { tab: window });
            std::thread::sleep(Duration::from_millis(300));
            is(window, "who()", "/again.html", wanted, &format!("the window opened by {opener}, loaded again"));
            go(window, "site.own.html");
            is(window, "who()", "/site.own.html", wanted, &format!("the window opened by {opener}, at a page with things of its site alone"));
            is(window, "had_all()", "/site.own.html", ITS_SITE, &format!("the things of that page, in the window opened by {opener}"));
            // A file is the app's to open here too.
            go(window, "some.pdf");
            let told = self.until("a file", |event| match event {
                Event::File { tab, url, mime, .. } if *tab == window => Some((url.clone(), mime.clone())),
                _ => None,
            });
            assert_eq!(told, (format!("{there}/some.pdf"), "application/pdf".into()));
            for tab in [tab, window] {
                self.browser.send(Command::Close { tab });
            }
        }
        assert!(wrong.borrow().is_empty(), "{}", wrong.borrow().join("\n"));
    }

    /// A page that comes from no server (`data:`, `blob:`, an empty one) takes things only from where
    /// the page that made it may, in a frame and in a window.
    fn policy_goes_along(&self, tab: TabId, dir: &std::path::Path) {
        let here = serve(dir.to_owned());
        let there = here.replace("127.0.0.1", "localhost");
        std::fs::write(dir.join("dot.svg"), "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>").unwrap();
        std::fs::write(dir.join("empty.html"), "<!doctype html>").unwrap();
        // What each page says: the picture of the first page's site, and that of the other.
        let script = format!(
            "const kid = name => `<!doctype html><body><script>const had = {{}}; \
             for (const [which, site] of [['near', '{there}'], ['far', '{here}']]) {{ const picture = new Image(); \
             const say = how => {{ had[which] = how; if (had.near && had.far) (opener || parent).postMessage(['${{name}}', had.near + ' ' + had.far], '*') }}; \
             picture.onload = () => say('had'); picture.onerror = () => say('kept out'); picture.src = site + '/dot.svg' }}<\\/script>`; \
             const data = name => 'data:text/html,' + encodeURIComponent(kid(name)); \
             const blob = name => URL.createObjectURL(new Blob([kid(name)], {{ type: 'text/html' }})); \
             const write = (page, name) => {{ page.document.write(kid(name)); page.document.close() }}; \
             window.told = {{}}; onmessage = e => {{ told[e.data[0]] = e.data[1] }}; \
             const frame = (src, then) => {{ const frame = document.createElement('iframe'); frame.name = 'f' + document.querySelectorAll('iframe').length; \
             frame.src = src; if (then) frame.onload = () => {{ frame.onload = null; then(frame.contentWindow, frame.name) }}; document.body.append(frame) }}; \
             const link = (href, target) => {{ const a = document.createElement('a'); a.href = href; a.target = target; document.body.append(a); a.click() }}; \
             const all = () => {{ frame(data('data')); frame(blob('blob')); \
             frame('/empty.html', page => {{ page.location = data('data, sent there') }}); \
             frame('/empty.html', page => {{ page.location = blob('blob, sent there') }}); \
             frame('/empty.html', (_, name) => link(data('data, by a link'), name)); \
             frame('/empty.html', (_, name) => open(blob('blob, by open'), name)) }};"
        );
        for (name, policy) in [("bound", "default-src 'self' 'unsafe-inline' data: blob:"), ("loose", "")] {
            let page = format!("<!doctype html><meta http-equiv='Content-Security-Policy' content=\"{policy}\"><body><script>{script}</script>");
            std::fs::write(dir.join(format!("{name}.html")), page).unwrap();
        }

        let mut wrong = Vec::new();
        self.browser.send(Command::Automated { tab });
        for (page, wanted) in [("bound", "had kept out"), ("loose", "had had")] {
            self.open(tab, &format!("{there}/{page}.html"));
            self.eval(tab, "all(); ''");
            let mut is = |name: &str| {
                let mut answer = String::new();
                for _ in 0..100 {
                    answer = self.eval(tab, &format!("String(told['{name}'])"));
                    if answer != "undefined" {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                if answer != wanted {
                    wrong.push(format!("{page}, {name}: {answer}, in Firefox {wanted}"));
                }
            };
            for name in ["data", "blob", "data, sent there", "blob, sent there", "data, by a link", "blob, by open"] {
                is(name);
            }
            for (name, script) in [("window, blob", "open(blob('window, blob'))"), ("window, empty", "write(open(''), 'window, empty')")] {
                // (After the answer: what comes before it is not looked at.)
                self.eval(tab, &format!("setTimeout(() => {script}, 200); ''"));
                let (url, number) = self.until("a window", |event| match event {
                    Event::OpenTab { url, window, .. } => Some((url.clone(), *window)),
                    _ => None,
                });
                let window = tab + 1;
                self.browser.send(Command::Window { tab: window, window: number });
                self.browser.send(Command::Open { tab: window, url, width: 800, height: 600, scale: 1.0, private: false });
                is(name);
                self.browser.send(Command::Close { tab: window });
            }
        }
        self.browser.send(Command::Close { tab });
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A page that says from where its frames may come (`frame-src`) is asked wherever they go, whoever sends
    /// them there: the frame itself, also by a redirect, the page, or another frame by the name.
    fn frames_stay_where_they_may(&self, tab: TabId, dir: &std::path::Path) {
        let far = serve(dir.to_owned());
        let near = far.replace("127.0.0.1", "localhost");
        let page = |name: &str, body: &str| std::fs::write(dir.join(name), format!("<!doctype html><body>{body}")).unwrap();
        page("empty.html", "");
        page("landed.html", "<script>top.postMessage(decodeURIComponent(location.search.slice(1)), '*')</script>");
        page("mover.html", "<script>location = decodeURIComponent(location.search.slice(1))</script>");
        page("clicker.html", "<script>const a = document.createElement('a'); a.href = decodeURIComponent(location.search.slice(1)); \
            document.body.append(a); a.click()</script>");
        page("namer.html", "<script>const [url, name] = location.search.slice(1).split('&'); open(decodeURIComponent(url), name)</script>");
        page("holder.html", "<script>const frame = document.createElement('iframe'); frame.src = '/mover.html' + location.search; \
            document.body.append(frame)</script>");
        for (name, policy) in [("bound", "frame-src 'self'"), ("loose", "")] {
            let all = format!(
                "<!doctype html><meta http-equiv='Content-Security-Policy' content=\"{policy}\"><body><script>window.told = {{}}; onmessage = e => {{ told[e.data] = 1 }}; \
                 const to = name => encodeURIComponent('{far}/landed.html?' + name); \
                 const frame = (src, then) => {{ const frame = document.createElement('iframe'); frame.name = 'f' + document.querySelectorAll('iframe').length; \
                 frame.src = src; if (then) frame.onload = () => {{ frame.onload = null; then(frame.contentWindow, frame.name) }}; document.body.append(frame) }}</script>"
            );
            std::fs::write(dir.join(format!("{name}.html")), all).unwrap();
        }
        let ways = [
            ("itself", "frame('/mover.html?' + to('itself'))".into()),
            ("a link in it", "frame('/clicker.html?' + to('a link in it'))".into()),
            ("a redirect", format!("frame('/mover.html?' + encodeURIComponent('{near}/to/{far}/landed.html'))")),
            ("data", "frame('/mover.html?' + encodeURIComponent(\"data:text/html,<script>top.postMessage('data', '*')<\\/script>\"))".into()),
            ("the page", "frame('/empty.html', page => { page.location = decodeURIComponent(to('the page')) })".into()),
            ("its name", "frame('/empty.html', (_, name) => open(decodeURIComponent(to('its name')), name))".into()),
            ("another frame", "frame('/empty.html', (_, name) => frame('/namer.html?' + to('another frame') + '&' + name))".into()),
            // These go: what is in a frame asks the page of the frame, and the page's own site may be there.
            ("deeper", "frame('/holder.html?' + to('deeper'))".into()),
            ("own site", format!("frame('/mover.html?' + encodeURIComponent('{near}/landed.html?own site'))")),
        ];
        let mut wrong = Vec::new();
        for page in ["loose", "bound"] {
            self.open(tab, &format!("{near}/{page}.html"));
            for (_, way) in &ways {
                self.eval(tab, &format!("{way}; ''"));
            }
            // The last to start are among those that go.
            let goes = |name: &str| page == "loose" || ["deeper", "own site"].contains(&name);
            let landed = |name: &str| self.eval(tab, &format!("String('{}' in told)", if name == "a redirect" { "" } else { name })) == "true";
            for _ in 0..200 {
                if ways.iter().all(|(name, _)| landed(name) || !goes(name)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(500));
            for (name, _) in &ways {
                if landed(name) != goes(name) {
                    wrong.push(format!("{page}, by {name}: it goes there is {}, in Firefox {}", landed(name), goes(name)));
                }
            }
        }
        self.browser.send(Command::Close { tab });
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A link, a form and a script send a window or a frame that shows a page of another site somewhere
    /// else by its name, and a page in a sandbox only as far as that lets it.
    fn named_windows(&self, tab: TabId, dir: &std::path::Path) {
        let here = serve(dir.to_owned());
        let there = here.replace("127.0.0.1", "localhost");
        let page = |name: &str, body: &str| std::fs::write(dir.join(name), format!("<!doctype html><body>{body}")).unwrap();
        // The page that is sent away says so if anyone runs a script in it.
        page("first.html", "<script>if (parent != window) parent.postMessage('first', '*')</script>");
        page("second.html", "<script>if (parent != window) parent.postMessage('second', '*')</script>");
        page("moves.html", "<body style='margin: 0'><script>onclick = e => { if (e.isTrusted) top.postMessage('clicked', '*') }; \
             onmessage = () => { const a = document.createElement('a'); a.href = location.search.slice(1); a.target = '_top'; document.body.append(a); a.click() }; \
             top.postMessage('ready', '*')</script>");
        // It gives a frame of its own the permission.
        page("lets.html", "<iframe sandbox='allow-scripts allow-top-navigation'></iframe><script>const inner = document.querySelector('iframe'); \
             onmessage = e => inner.contentWindow.postMessage(e.data, '*'); inner.src = 'moves.html' + location.search</script>");
        page("names.html", "<script>window.told = []; onmessage = e => told.push(e.data); \
             const link = (href, target) => { const a = document.createElement('a'); a.href = href; a.target = target; document.body.append(a); a.click() }; \
             const form = (action, target, method) => { const form = document.createElement('form'); form.action = action; form.target = target; form.method = method; \
             document.body.append(form); form.submit() }; \
             const frame = (src, sandbox) => { const frame = document.createElement('iframe'); frame.name = 'f'; if (sandbox) frame.sandbox = sandbox; frame.src = src; document.body.append(frame) }</script>");
        let (start, first, second) = (format!("{here}/names.html"), format!("{there}/first.html"), format!("{there}/second.html"));
        let mut wrong = Vec::new();
        let mut is = |tab: TabId, script: &str, wanted: &str, what: &str| {
            let mut answer = String::new();
            for _ in 0..100 {
                // (A page that is being left runs nothing.)
                answer = self.try_eval(tab, script).unwrap_or_default();
                if answer == wanted {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            wrong.push(format!("{what}: {answer}, wanted {wanted}"));
        };

        let window = tab + 1;
        for todo in [
            format!("open('{second}', 'w')"),
            format!("link('{second}', 'w')"),
            format!("form('{second}', 'w', 'post')"),
            format!("w.location = '{second}'"),
            format!("w.location.replace('{second}')"),
        ] {
            // (Nobody clicks on this page: only an agent's opens a window by itself.)
            self.browser.send(Command::Automated { tab });
            self.open(tab, &start);
            // (After the answer: what comes before it is not looked at.)
            self.eval(tab, &format!("setTimeout(() => window.w = open('{first}', 'w'), 200); ''"));
            let (url, number) = self.until("a window", |event| match event {
                Event::OpenTab { url, window, .. } => Some((url.clone(), *window)),
                _ => None,
            });
            self.browser.send(Command::Window { tab: window, window: number });
            self.browser.send(Command::Open { tab: window, url, width: 800, height: 600, scale: 1.0, private: false });
            is(window, "document.URL + document.readyState", &format!("{first}complete"), "the window");
            // A script is not for it, and a place in the page is no other page.
            self.eval(window, "window.stays = 'the same page'; ''");
            self.eval(tab, "open(\"javascript:window.stays = 'a script of the other'\", 'w'); ''");
            self.eval(tab, &format!("open('{first}#place', 'w'); ''"));
            is(window, "location.hash + ' ' + window.stays", "#place the same page", "a place in the page of the window");
            self.eval(tab, &format!("{todo}; ''"));
            is(window, "document.URL", &second, &todo);
            assert_eq!(self.eval(tab, "String(w.closed)"), "false", "{todo}");
            for tab in [window, tab] {
                self.browser.send(Command::Close { tab });
            }
        }

        for todo in [
            format!("open('{second}', 'f')"),
            format!("link('{second}', 'f')"),
            format!("form('{second}', 'f', 'post')"),
            format!("document.querySelector('iframe').contentWindow.location = '{second}'"),
        ] {
            self.open(tab, &start);
            self.eval(tab, &format!("frame('{first}'); ''"));
            is(tab, "told.join()", "first", "the frame");
            self.eval(tab, &format!("{todo}; ''"));
            is(tab, "told.join()", "first,second", &format!("in a frame, {todo}"));
        }

        self.browser.send(Command::Close { tab });
        // The page around a frame: one of another site sends it elsewhere only once the person has done something
        // in it, now or before, or if the page lets it; what the frame says of itself does not count.
        // To another page of its own site the page goes, whoever the frame is.
        let another = there.as_str();
        let (own, third) = (format!("{here}/second.html"), second.replace("localhost", "127.0.0.2"));
        let other_scheme = own.replace("http:", "https:");
        let cases = [
            (another, "moves.html", "", false, &second, &start),
            (another, "moves.html", "", true, &second, &second),
            (another, "moves.html", "", false, &own, &own),
            (another, "moves.html", "", false, &third, &start),
            (another, "moves.html", "", false, &other_scheme, &start),
            (&here, "moves.html", "", false, &second, &second),
            (another, "moves.html", "allow-scripts", true, &second, &start),
            (another, "moves.html", "allow-scripts", false, &own, &start),
            (another, "moves.html", "allow-scripts allow-top-navigation", false, &second, &second),
            (another, "moves.html", "allow-scripts allow-top-navigation-by-user-activation", false, &second, &start),
            (another, "lets.html", "", false, &second, &start),
            (another, "lets.html", "allow-scripts allow-top-navigation", false, &second, &second),
        ];
        // (Each in a tab of its own, that no word of the page before comes in between.)
        for (tab, (site, page, sandbox, clicks, to, wanted)) in (tab + 2..).zip(cases) {
            self.open(tab, &start);
            self.eval(tab, &format!("frame('{site}/{page}?{to}', '{sandbox}'); ''"));
            is(tab, "told.join()", "ready", "the frame");
            if clicks {
                self.drag(tab, (100.0, 75.0), (100.0, 75.0));
                is(tab, "told.join()", "ready,clicked", "the click in the frame");
                // The click is some time ago, more than a window may be opened after: it still counts.
                std::thread::sleep(Duration::from_millis(5500));
            }
            self.eval(tab, "document.querySelector('iframe').contentWindow.postMessage('go', '*'); ''");
            if wanted == &start {
                std::thread::sleep(Duration::from_millis(600));
            }
            is(tab, "document.URL", wanted, &format!("the page around {site}/{page}, sandbox «{sandbox}», click {clicks}, to {to}"));
            self.browser.send(Command::Close { tab });
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A dead key and an input method, in a field, in one of many lines and in an editable
    /// element, as the app says them. The order is Firefox's, but for the `input` it adds
    /// after `compositionend`, which the standard has not.
    fn composes(&self, tab: TabId, dir: &std::path::Path) {
        const PAGE: &str = "<!doctype html><meta charset=utf-8><input value=x><textarea>x</textarea>\
            <div contenteditable>x</div><input value=x readonly><script>
            const text = e => e.value ?? e.textContent, log = [];
            const [one, many, free, fixed] = document.querySelectorAll('input, textarea, div');
            for (const t of ['keydown', 'keypress', 'beforeinput', 'input', 'compositionstart', 'compositionupdate', 'compositionend'])
              addEventListener(t, e => log.push([t, e.key ?? e.data, e.inputType ?? '', e.isComposing ?? '', text(e.target)].join(' ')));
            const go = e => { e.focus(); e.value ? e.setSelectionRange(1, 1) : getSelection().collapse(e.firstChild, 1); log.length = 0; return ''; };
            </script>";
        std::fs::write(dir.join("composes.html"), PAGE).unwrap();
        self.open(tab, &address(&dir.join("composes.html")));
        let key = |down: bool, key: &str| {
            let (key, code) = (key.to_owned(), "Unidentified".to_owned());
            self.browser.send(Command::Key { tab, down, key, code, modifiers: Modifiers::default(), repeat: false });
        };
        let compose = |text: &str, done: bool| self.browser.send(Command::Compose { tab, text: text.into(), done });
        for field in ["one", "many", "free"] {
            self.eval(tab, &format!("go({field})"));
            // The accent, then the letter under it.
            key(true, "Dead");
            compose("´", false);
            key(false, "Dead");
            key(true, "é");
            compose("é", true);
            key(false, "é");
            compose("に", false);
            compose("日本", false);
            compose("日本", true);
            // Given up.
            compose("ご", false);
            compose("", true);
            let wanted = [
                "keydown Dead  false x",
                "compositionstart    x",
                "compositionupdate ´   x",
                "beforeinput ´ insertCompositionText true x",
                "input ´ insertCompositionText true x´",
                "keydown é  true x´",
                "compositionupdate é   x´",
                "beforeinput é insertCompositionText true x´",
                "input é insertCompositionText true xé",
                "compositionend é   xé",
                "compositionstart    xé",
                "compositionupdate に   xé",
                "beforeinput に insertCompositionText true xé",
                "input に insertCompositionText true xéに",
                "compositionupdate 日本   xéに",
                "beforeinput 日本 insertCompositionText true xéに",
                "input 日本 insertCompositionText true xé日本",
                "compositionend 日本   xé日本",
                "compositionstart    xé日本",
                "compositionupdate ご   xé日本",
                "beforeinput ご insertCompositionText true xé日本",
                "input ご insertCompositionText true xé日本ご",
                "compositionupdate    xé日本ご",
                "beforeinput  insertCompositionText true xé日本ご",
                "input  insertCompositionText true xé日本",
                "compositionend    xé日本",
            ];
            let end = Instant::now() + Duration::from_secs(5);
            let mut log = Vec::new();
            while log.len() < wanted.len() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
                log = serde_json::from_str::<Vec<String>>(&self.eval(tab, "JSON.stringify(log)")).unwrap();
            }
            assert_eq!(log, wanted, "in {field}");
            // What was composed is not selected: more goes after it.
            self.press(tab, "y");
            for _ in 0..40 {
                if self.eval(tab, &format!("text({field})")).ends_with('y') {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(self.eval(tab, &format!("text({field})")), "xé日本y", "in {field}");
        }
        self.eval(tab, "go(fixed)");
        compose("é", true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(self.eval(tab, "log.join() + text(fixed)"), "x", "in a field that is only read");
        self.browser.send(Command::Close { tab });
    }

    /// The arrows in an editable element, as in Firefox. Out of one they scroll the page.
    fn arrows(&self, tab: TabId, dir: &std::path::Path) {
        const PAGE: &str = "<!doctype html><style>p{margin:0;font:20px/24px DejaVu Sans Mono,monospace}#wide{width:11ch}</style>\
            <div contenteditable><p>ab <b>cd</b></p><p><br></p><p>one two</p><p id=wide>alpha beta gamma</p></div><p style='height:2000px'>";
        std::fs::write(dir.join("arrows.html"), PAGE).unwrap();
        self.open(tab, &address(&dir.join("arrows.html")));
        self.eval(tab, "const s = getSelection(); document.querySelector('div').focus(); s.collapse(document.querySelector('p').firstChild, 0); ''");
        let is = |wanted: &str, what: &str| {
            let mut at = String::new();
            for _ in 0..40 {
                at = self.eval(tab, "(s.focusNode.data ?? s.focusNode.nodeName) + ' ' + s.focusOffset + ' «' + s + '»'");
                if at == wanted {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{what}: {at}, in Firefox {wanted}");
        };
        let key = |key: &str, modifiers: Modifiers| {
            for down in [true, false] {
                let (key, code) = (key.to_owned(), key.to_owned());
                self.browser.send(Command::Key { tab, down, key, code, modifiers, repeat: false });
            }
        };
        let none = Modifiers::default();
        let shift = Modifiers { shift: true, ..none };
        // By words: with Option on a Mac.
        let control = Modifiers { ctrl: cfg!(not(target_os = "macos")), alt: cfg!(target_os = "macos"), ..none };
        for (name, modifiers, wanted) in [
            ("ArrowRight", none, "ab  1 «»"),
            ("End", none, "cd 2 «»"),
            ("ArrowRight", none, "P 0 «»"),
            ("ArrowDown", none, "one two 0 «»"),
            ("ArrowRight", control, "one two 3 «»"),
            ("ArrowLeft", shift, "one two 2 «e»"),
            ("ArrowLeft", shift, "one two 1 «ne»"),
            ("ArrowRight", none, "one two 3 «»"),
            ("ArrowDown", none, "alpha beta gamma 3 «»"),
            ("ArrowDown", none, "alpha beta gamma 14 «»"),
            ("ArrowUp", none, "alpha beta gamma 3 «»"),
            ("ArrowLeft", control, "alpha beta gamma 0 «»"),
            ("ArrowLeft", none, "one two 7 «»"),
            ("Home", none, "one two 0 «»"),
            ("ArrowUp", none, "P 0 «»"),
            ("ArrowUp", none, "ab  0 «»"),
        ] {
            key(name, modifiers);
            is(wanted, &format!("{name}, after which"));
        }
        assert_eq!(self.eval(tab, "String(scrollY)"), "0");
        self.browser.send(Command::Close { tab });
    }

    /// An element dragged onto another. The events are Firefox's; by the standard and
    /// not as there, the data is only read at the drop, a drag that ends over an element that
    /// does not want it leaves it, and the effect is "copy" unless the page says.
    fn drags(&self, tab: TabId, dir: &std::path::Path) {
        const PAGE: &str = "<!doctype html><style>*{margin:0}body{height:600px}\
            div{position:absolute;width:60px;height:60px;background:#ccc}</style>\
            <div id=a draggable=true style='left:20px;top:20px'>a</div><div id=b style='left:200px;top:20px'>b</div>\
            <div id=c style='left:20px;top:200px'>c</div><script>
            const log = [];
            for (const t of ['mousedown', 'mouseup', 'click', 'pointercancel', 'dragstart', 'drag', 'dragenter', 'dragleave', 'dragover', 'drop', 'dragend'])
              addEventListener(t, e => {
                const d = e.dataTransfer, wants = e.target === b && t != 'dragstart';
                if (t == 'dragstart') { if (window.no) e.preventDefault(); d.setData('text/plain', 'hi'); if (window.only) d.effectAllowed = only; }
                if (wants) e.preventDefault();
                const now = [t, e.target.id || e.target.nodeName, ...(d ? [d.getData('text/plain'), d.types.join(), d.dropEffect] : [])].join(' ');
                if (!log.includes(now)) log.push(now);
              });
            </script>";
        std::fs::write(dir.join("drags.html"), PAGE).unwrap();
        self.open(tab, &address(&dir.join("drags.html")));
        assert_eq!(
            self.eval(tab, "JSON.stringify([a.draggable, b.draggable, (b.draggable = true, b.getAttribute('draggable')), b.removeAttribute('draggable'), \
                new DragEvent('drop').dataTransfer, new DragEvent('drop', { clientX: 3, dataTransfer: new DataTransfer }).clientX])"),
            r#"[true,false,"true",null,null,3]"#
        );
        let mouse = |action: MouseAction, (x, y): (f32, f32)| {
            self.browser.send(Command::Mouse { tab, action, button: MouseButton::Left, x, y, at: None });
            std::thread::sleep(Duration::from_millis(60));
        };
        let drag = |to: (f32, f32)| {
            self.eval(tab, "log.length = 0; ''");
            let from = (50.0, 50.0);
            mouse(MouseAction::Move, from);
            mouse(MouseAction::Down, from);
            for step in 1..=6 {
                let part = step as f32 / 6.0;
                mouse(MouseAction::Move, (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part));
            }
            mouse(MouseAction::Up, to);
            std::thread::sleep(Duration::from_millis(200));
            serde_json::from_str::<Vec<String>>(&self.eval(tab, "JSON.stringify(log)")).unwrap()
        };
        let on_the_way = |effect: &str, to: &str| -> Vec<String> {
            [
                "mousedown a".to_owned(),
                "dragstart a hi text/plain none".into(),
                "pointercancel a".into(),
                "drag a  text/plain none".into(),
                format!("dragenter BODY  text/plain {effect}"),
                format!("dragover BODY  text/plain {effect}"),
                format!("dragenter {to}  text/plain {effect}"),
                "dragleave BODY  text/plain none".into(),
                format!("dragover {to}  text/plain {effect}"),
            ]
            .into()
        };
        let mut wanted = on_the_way("copy", "b");
        wanted.extend(["drop b hi text/plain copy".into(), "dragend a  text/plain copy".into()]);
        assert_eq!(drag((230.0, 50.0)), wanted);
        let mut wanted = on_the_way("copy", "c");
        wanted.extend(["dragleave c  text/plain none".into(), "dragend a  text/plain none".into()]);
        assert_eq!(drag((50.0, 230.0)), wanted);
        self.eval(tab, "window.only = 'move'; ''");
        let mut wanted = on_the_way("move", "b");
        wanted.extend(["drop b hi text/plain move".into(), "dragend a  text/plain move".into()]);
        assert_eq!(drag((230.0, 50.0)), wanted);
        // The page wants no drag: the mouse is a mouse.
        self.eval(tab, "window.no = 1; ''");
        assert_eq!(drag((230.0, 50.0)), ["mousedown a", "dragstart a hi text/plain none", "mouseup b"]);
        self.browser.send(Command::Close { tab });
    }

    /// What the page needs the person for, and what a browser shows of it: dialogs, sign-in,
    /// permissions, certificates, the menu, the icon, the address of a link, zoom, the whole
    /// screen and the way through the history.
    fn asks_the_person(&self, tab: TabId, dir: &std::path::Path) {
        const ICON: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQg0AD3oDfnfpf5cAAAAASUVORK5CYII=";
        let here = serve(dir.to_owned());
        let page = format!(
            "<!doctype html><link rel=icon href='data:image/png;base64,{ICON}'><style>body{{margin:0}}a,input,div{{position:absolute;\
             left:0;width:200px;height:40px;background:#ddd}}</style><a href='/again.html' style='top:0'>link</a>\
             <input id=i value='some words' style='top:50px'><div id=d style='top:100px'>x</div>\
             <div id=own oncontextmenu='return false' style='top:150px'>y</div>\
             <script>d.onclick = () => d.requestFullscreen(); history.replaceState(0, '')</script>"
        );
        std::fs::write(dir.join("asks.html"), page).unwrap();
        std::fs::write(dir.join("again.html"), "<!doctype html><body>again").unwrap();
        let url = format!("{here}/asks.html");
        self.browser.send(Command::Open { tab, url: url.clone(), width: 800, height: 600, scale: 1.0, private: false });
        let (mut icon, mut secure, mut complete) = (None, None, false);
        self.until("the icon and the end of the load", |event| {
            match event {
                Event::Icon { width, height, rgba, .. } if !rgba.is_empty() => icon = Some((*width, *height, rgba.clone())),
                Event::Security { secure: is, .. } => secure = Some(*is),
                Event::Load { state: LoadState::Complete, .. } => complete = true,
                _ => {}
            }
            (complete && icon.is_some()).then_some(())
        });
        assert_eq!(icon, Some((2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128])));
        assert_eq!(secure, Some(false));

        // Dialogs: the page waits for each.
        self.run(tab, "setTimeout(() => { window.said = [alert('a'), confirm('b'), confirm('c'), prompt('d', 'old'), prompt('e')] }, 300); ''");
        let old = || DialogKind::Prompt("old".into());
        for (kind, text, accept, answer) in [
            (DialogKind::Alert, "a", true, ""),
            (DialogKind::Confirm, "b", true, ""),
            (DialogKind::Confirm, "c", false, ""),
            (old(), "d", true, "new"),
            (DialogKind::Prompt(String::new()), "e", false, "no"),
        ] {
            let (id, asked) = self.until("dialog", |event| match event {
                Event::Dialog { id, kind, message, origin, .. } => Some((*id, (kind.clone(), message.clone(), origin.clone()))),
                _ => None,
            });
            assert_eq!(asked, (kind, text.to_owned(), here.clone()));
            self.browser.send(Command::DialogDone { tab, id, accept, text: answer.into() });
        }
        assert_eq!(self.eval(tab, "JSON.stringify(said)"), r#"[null,true,false,"new",null]"#);

        // Permissions, asked for and given.
        // (The page waits for the answer.)
        self.run(tab, "setTimeout(() => navigator.permissions.request({ name: 'geolocation' }).then(s => { window.may = s.state }), 300); ''");
        let (id, kind) = self.until("permission", |event| match event {
            Event::Permission { id, kind, .. } => Some((*id, *kind)),
            _ => None,
        });
        assert_eq!(kind, PermissionKind::Location);
        self.browser.send(Command::PermissionDone { tab, id, allow: true });
        self.becomes(tab, "String(window.may)", "granted");

        // The address of a link under the mouse, the menu, and the page that has its own.
        let click = |button: MouseButton, x: f32, y: f32| {
            for action in [MouseAction::Move, MouseAction::Down, MouseAction::Up] {
                self.browser.send(Command::Mouse { tab, action, button, x, y, at: None });
            }
        };
        let again = format!("{here}/again.html");
        self.drag(tab, (300.0, 300.0), (300.0, 300.0));
        self.browser.send(Command::Mouse { tab, action: MouseAction::Move, button: MouseButton::Left, x: 20.0, y: 20.0, at: None });
        self.until("the link's address", |event| matches!(event, Event::Hover { url: Some(url), .. } if *url == again).then_some(()));
        self.eval(tab, "i.focus(); i.setSelectionRange(0, 4); ''");
        let menu = || {
            self.until("menu", |event| match event {
                Event::Menu { x, y, link, selection, editable, .. } => {
                    Some(((*x, *y), link.clone(), selection.clone(), *editable))
                }
                _ => None,
            })
        };
        click(MouseButton::Right, 20.0, 160.0);
        click(MouseButton::Right, 20.0, 70.0);
        let (at, link, selection, editable) = menu();
        assert_eq!((at, link, editable), ((20, 70), None, true), "the first is the page's own");
        assert_eq!(selection, "some");
        click(MouseButton::Right, 20.0, 20.0);
        let (at, link, _, editable) = menu();
        assert_eq!((at, link, editable), ((20, 20), Some(again.clone()), false));
        // What Servo shows for a menu, or a page waits for, does not hold the next click.
        click(MouseButton::Middle, 20.0, 20.0);
        let opened = self.until("a tab behind", |event| match event {
            Event::OpenTab { url, background, .. } => Some((url.clone(), *background)),
            _ => None,
        });
        assert_eq!(opened, (again.clone(), true));

        // (The link has the focus since the clicks.)
        self.eval(tab, "i.focus(); ''");
        self.browser.send(Command::Edit { tab, action: EditAction::SelectAll });
        self.becomes(tab, "[i.selectionStart, i.selectionEnd].join()", "0,10");

        self.browser.send(Command::Zoom { tab, factor: 2.0 });
        self.becomes(tab, "[innerWidth, devicePixelRatio].join()", "400,2");
        self.browser.send(Command::Zoom { tab, factor: 1.0 });
        self.becomes(tab, "[innerWidth, devicePixelRatio].join()", "800,1");
        // The click goes to what is drawn: not to the page as it was at twice the size.
        self.eval(tab, "requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => window.drawn = 1, 300))); ''");
        self.becomes(tab, "String(window.drawn)", "1");

        let fullscreen = |wanted: bool| {
            self.until("the whole screen", |event| matches!(event, Event::Fullscreen { on, .. } if *on == wanted).then_some(()))
        };
        click(MouseButton::Left, 20.0, 120.0);
        fullscreen(true);
        self.browser.send(Command::LeaveFullscreen { tab });
        fullscreen(false);

        // Two pages on, two back, and no further than the first.
        for name in ["again.html", "again.html?2"] {
            self.browser.send(Command::Navigate { tab, url: format!("{here}/{name}") });
            self.becomes(tab, "location.pathname + location.search", &format!("/{name}"));
        }
        self.browser.send(Command::Go { tab, delta: -9 });
        self.becomes(tab, "location.pathname", "/asks.html");
        self.browser.send(Command::Go { tab, delta: 2 });
        self.becomes(tab, "location.search", "?2");

        // Name and password: given up, then given.
        // Sent there by another host, it is still this one that asks.
        let away = format!("{}/away/locked", here.replace("127.0.0.1", "localhost"));
        let there = format!("{here}/locked");
        for (from, with, shown) in [(away, None, "shut"), (there, Some(("fox".to_owned(), "den".to_owned())), "open")] {
            self.browser.send(Command::Navigate { tab, url: from });
            let (id, host, proxy) = self.until("sign-in", |event| match event {
                Event::SignIn { id, host, proxy, .. } => Some((*id, host.clone(), *proxy)),
                _ => None,
            });
            assert_eq!((format!("http://{host}"), proxy), (here.clone(), false));
            self.browser.send(Command::SignInDone { tab, id, with });
            self.becomes(tab, "document.body.textContent", shown);
        }

        // Nobody answers there.
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        self.browser.send(Command::Navigate { tab, url: format!("http://127.0.0.1:{nobody}/") });
        let failed = self.until("failure", |event| match event {
            Event::Failed { url, reason, .. } => Some((url.clone(), reason.clone())),
            _ => None,
        });
        assert_eq!(failed, (format!("http://127.0.0.1:{nobody}/"), "The site refused the connection.".into()));

        // A page that would rather not be left.
        self.browser.send(Command::Navigate { tab, url });
        self.becomes(tab, "location.pathname + document.readyState", "/asks.htmlcomplete");
        self.eval(tab, "onbeforeunload = e => { e.preventDefault(); return 'x' }; ''");
        click(MouseButton::Left, 20.0, 70.0);
        self.run(tab, "setTimeout(() => { location = '/again.html' }, 300); ''");
        let id = self.until("whether to leave", |event| match event {
            Event::Dialog { id, kind: DialogKind::Leave, .. } => Some(*id),
            _ => None,
        });
        self.browser.send(Command::DialogDone { tab, id, accept: true, text: String::new() });
        self.becomes(tab, "location.pathname", "/again.html");
        self.browser.send(Command::Close { tab });
    }

    /// Words of the page, over the bounds of its elements but not of its blocks, one after the other
    /// and round; and the sound of a video, where there are speakers.
    fn finds_and_hears(&self, tab: TabId, dir: &std::path::Path) {
        let page = "<!doctype html><p>One two\n  <b>T</b>wo</p><div>t</div><div>wo</div><p hidden>two</p><p style='margin-top:3000px'>TWO</p>";
        std::fs::write(dir.join("find.html"), page).unwrap();
        self.open(tab, &address(&dir.join("find.html")));
        let find = |text: &str, forward: bool, again: bool, match_case: bool| {
            self.browser.send(Command::Find { tab, text: text.into(), forward, again, match_case });
            let found = self.until("found", |event| match event {
                Event::Found { current, total, .. } => Some((*current, *total)),
                _ => None,
            });
            (found, self.eval(tab, "String(getSelection())"))
        };
        assert_eq!(find("tw", true, false, false), ((1, 3), "tw".into()));
        assert_eq!(find("two", true, false, false), ((1, 3), "two".into()));
        assert_eq!(find("two", true, true, false), ((2, 3), "Two".into()));
        assert_eq!(find("two", true, true, false), ((3, 3), "TWO".into()));
        assert_eq!(self.eval(tab, "String(scrollY > 1000)"), "true");
        assert_eq!(find("two", true, true, false), ((1, 3), "two".into()));
        assert_eq!(self.eval(tab, "String(scrollY < 1000)"), "true");
        assert_eq!(find("two", false, true, false), ((3, 3), "TWO".into()));
        assert_eq!(find("two", true, false, true), ((1, 1), "two".into()));
        assert_eq!(find("e two tw", true, false, false), ((1, 1), "e two\nTw".replace('\n', " ")));
        assert_eq!(find("three", true, false, false), ((0, 0), String::new()));

        use cpal::traits::{DeviceTrait, HostTrait};
        let speakers = cpal::default_host().default_output_device().is_some_and(|speakers| speakers.default_output_config().is_ok());
        let made = std::process::Command::new(ffmpeg())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=30", "-c:a", "aac"])
            .arg(dir.join("tone.mp4"))
            .status();
        if !speakers || !made.is_ok_and(|made| made.success()) {
            eprintln!("no speakers or no ffmpeg here: sound not tested");
        } else {
            let hears = |wanted: bool| self.until("sound", |event| matches!(event, Event::Audible { on, .. } if *on == wanted).then_some(()));
            std::fs::write(dir.join("tone.html"), "<!doctype html><audio id=a src=tone.mp4></audio>").unwrap();
            self.browser.send(Command::Navigate { tab, url: format!("{}/tone.html", serve(dir.to_owned())) });
            self.becomes(tab, "location.pathname + document.readyState", "/tone.htmlcomplete");
            self.browser.send(Command::Mute { tab, on: true });
            self.eval(tab, "a.play(); ''");
            hears(true);
            self.eval(tab, "a.pause(); ''");
            hears(false);
        }
        self.browser.send(Command::Close { tab });
    }

    /// What is under the mouse in a drawing: its links open, with a hand over them, and nothing beside them
    /// does. The targets are Firefox's.
    fn links_in_drawings(&self, tab: TabId, dir: &std::path::Path) {
        let page = r##"<!doctype html><style>body { margin: 0 } svg { display: block; width: 400px; height: 200px; border: 10px solid; padding: 5px }</style>
            <svg viewBox="0 0 100 50"><defs><symbol id="icon" viewBox="0 0 10 10"><path id="inner" d="M0 0H10V10H0z"/></symbol></defs>
            <a id="plain" href="#plain"><rect id="box" width="20" height="20"/></a>
            <a id="old" xlink:href="#old"><g transform="translate(30 0)"><circle id="round" cx="10" cy="10" r="10"/></g></a>
            <a id="used" href="#used"><use id="use" href="#icon" x="60" width="10" height="10"/></a>
            <a id="line" href="#line"><path id="stroke" d="M60 30H95" fill="none" stroke="red" stroke-width="4"/></a>
            <a id="hidden" href="#hidden"><rect id="clear" x="80" width="15" height="15" fill="transparent"/></a>
            <a id="busy" href="#busy" cursor="help"><rect id="asks" x="80" y="17" width="15" height="8"/></a>
            <text id="text" y="45" font-size="10">see <a id="word" href="#word">there</a></text>
            <rect id="over" width="100" height="50" fill="transparent" pointer-events="none"/></svg>
            <script>onmousedown = onmouseup = onclick = e => heard += e.type + ' ' + (e.target.id || e.target.nodeName) + ' '</script>"##;
        std::fs::write(dir.join("links.html"), page).unwrap();
        self.open(tab, &address(&dir.join("links.html")));
        self.drawn(tab);
        for (x, y, wanted, cursor) in [
            (10., 10., "box #plain", "pointer"),
            (31., 1., "svg ", "default"),
            (40., 10., "round #old", "pointer"),
            (70., 35., "svg ", "default"),
            (65., 5., "use #used", "pointer"),
            (85., 20., "asks #busy", "help"),
            (70., 31., "stroke #line", "pointer"),
            (5., 42., "text ", "default"),
            (85., 5., "clear #hidden", "pointer"),
            (50., 25., "svg ", "default"),
            (30., 42., "word #word", "pointer"),
        ] {
            self.eval(tab, "location.hash = ''; window.heard = ''");
            let (x, y) = (15. + 4. * x, 15. + 4. * y);
            self.browser.send(Command::Mouse { tab, action: MouseAction::Move, button: MouseButton::Left, x, y, at: None });
            // (Each differs from the one before, so each is said.)
            self.until(&format!("the cursor {cursor} over «{wanted}»"), |event| match event {
                Event::Cursor { cursor: over, .. } if over == cursor => Some(()),
                _ => None,
            });
            self.drag(tab, (x, y), (x, y));
            let (target, hash) = wanted.split_once(' ').unwrap();
            self.becomes(tab, "heard + location.hash", &format!("mousedown {target} mouseup {target} click {target} {hash}"));
        }
        self.browser.send(Command::Close { tab });
    }

    /// A page that hears that its font is here measures its text with it, also before the page's thread
    /// is told.
    fn font_that_comes_late(&self, tab: TabId, dir: &std::path::Path) {
        std::fs::write(dir.join("mono.ttf"), include_bytes!("../../ui/assets/fonts/JetBrainsMono-Regular.ttf")).unwrap();
        // The thread is busy from the first layout with the font, which asks for it, until it came.
        let page = "<!doctype html><style>@font-face { font-family: Late; src: url(mono.ttf) }</style>\
            <p><span id=text>iiii</span></p><div id=other>x</div><script>onload = () => { \
            const wide = () => Math.round(text.getBoundingClientRect().width); \
            text.style.font = '40px Late, serif'; window.first = wide(); \
            const [face] = document.fonts; face.load().then(() => window.had = first + ' ' + wide()); const end = Date.now() + 3000; \
            while (face.status != 'loaded' && Date.now() < end) { other.append('x'); other.offsetWidth } }</script>";
        std::fs::write(dir.join("late.html"), page).unwrap();
        self.open(tab, &format!("{}/late.html", serve(dir.to_owned())));
        self.becomes(tab, "String(window.had).split(' ').pop() + (window.first != 96)", "96true");
        // A private character is not looked for in the other fonts of the system: where the page's have none it
        // is as wide as one that no font has, as in Firefox.
        let wide = "(c, font) => { other.innerHTML = '<span>' + c + '</span>'; other.style.font = '40px ' + font; \
            return other.firstChild.getBoundingClientRect().width }";
        let same = format!("(wide => ['serif', 'Nope'].map(font => wide('\\uf000', font) == wide('\\uf8f0', font)).join())({wide})");
        self.becomes(tab, &same, "true,true");
        self.browser.send(Command::Close { tab });
    }

    /// A page that closes itself tells the app, which takes its tab away; one that was gone to from another
    /// page stays, whoever wrote it.
    fn closes_itself(&self, tab: TabId, dir: &std::path::Path) {
        for name in ["first.html", "second.html"] {
            std::fs::write(dir.join(name), "<!doctype html><title>x</title>").unwrap();
        }
        self.open(tab, &address(&dir.join("first.html")));
        self.eval(tab, "location = 'second.html'; ''");
        self.becomes(tab, "location.pathname.split('/').pop() + document.readyState + history.length", "second.htmlcomplete2");
        self.eval(tab, "close(); ''");
        assert_eq!(self.eval(tab, "String(closed)"), "false");

        self.open(tab + 1, &address(&dir.join("first.html")));
        self.browser.send(Command::Eval { tab: tab + 1, id: 0, script: "close(); ''".into() });
        let gone = self.until("a closed page", |event| match event {
            Event::Closed { tab } => Some(*tab),
            _ => None,
        });
        assert_eq!(gone, tab + 1);
        for tab in [tab, tab + 1] {
            self.browser.send(Command::Close { tab });
        }
    }

    /// The window that a page opens and the page know of each other, on one site and on two: signing in with
    /// another account goes this way. Each is loaded once. Not where a page asks for no link.
    fn windows(&self, tab: TabId, dir: &std::path::Path) {
        let inside = dir.join("windows");
        std::fs::create_dir_all(&inside).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let site = |name: &'static str| {
            let (inside, asked) = (inside.clone(), asked.clone());
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let mut request = [0; 4096];
                    let mut read = stream.read(&mut request).unwrap_or(0);
                    // What a form sends may come after the headers.
                    if request.starts_with(b"POST") && request[..read].ends_with(b"\r\n\r\n") {
                        read += stream.read(&mut request[read..]).unwrap_or(0);
                    }
                    let request = String::from_utf8_lossy(&request[..read]);
                    let path = request.split([' ', '?']).nth(1).unwrap_or_default();
                    let sent = request.starts_with("POST").then(|| request.rsplit('\n').next()).flatten().unwrap_or_default();
                    asked.lock().unwrap().push(format!("{name}{path}{sent}"));
                    let policy = match path {
                        "/apart.html" => "Cross-Origin-Opener-Policy: same-origin\r\n",
                        "/lets.html" => "Cross-Origin-Opener-Policy: same-origin-allow-popups\r\n",
                        _ => "",
                    };
                    let page = std::fs::read_to_string(inside.join(path.trim_start_matches('/'))).unwrap_or_default();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{policy}Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
                        page.len()
                    );
                }
            });
            address
        };
        let here = site("a");
        // (Two sites: an address and a name.)
        let there = site("b").replace("127.0.0.1", "localhost");
        let page = |name: &str, body: &str| std::fs::write(inside.join(name), format!("<!doctype html>{body}")).unwrap();
        let hears = "<script>window.said = []; onmessage = e => said.push(e.data + ' ' + (e.source === window.other))</script>";
        for name in ["app.html", "apart.html", "lets.html"] {
            page(name, &format!("{hears}<body style='background: tan; height: 100vh' onclick='other = (0, eval)(todo)'>"));
        }
        page("account.html", &format!("{hears}<script>onmessage = e => {{ opener.postMessage('token for ' + e.data, '*'); close() }}; \
             if (opener) opener.postMessage('ready', '*')</script>"));
        page("plain.html", "<title>plain</title>");
        page("saved.html", "<title>saved</title>");
        page("open.html", "<script src='plain.js'></script>");
        std::fs::write(inside.join("plain.js"), "window.came = 1").unwrap();
        let click = |todo: &str| {
            self.eval(tab, &format!("window.todo = {todo:?}; ''"));
            self.drag(tab, (300.0, 200.0), (300.0, 200.0));
            self.until(&format!("a window from {todo}"), |event| match event {
                Event::OpenTab { url, window, .. } => Some((url.clone(), *window)),
                _ => None,
            })
        };
        let go = |page: String| {
            self.browser.send(Command::Navigate { tab, url: page.clone() });
            self.becomes(tab, "location.href + document.readyState", &format!("{page}complete"));
            std::thread::sleep(Duration::from_millis(300));
        };
        let take = |new: TabId, url: &str, window: u64| {
            self.browser.send(Command::Window { tab: new, window });
            self.browser.send(Command::Open { tab: new, url: url.into(), width: 800, height: 600, scale: 1.0, private: false });
        };
        self.open(tab, &format!("{here}/plain.html"));
        let mut new = tab;

        // Signing in: the app's page opens the account's, they speak, and that one closes itself.
        for site in [&here, &there] {
            for open in [format!("open('{site}/account.html')"), format!("w = open('about:blank', 'signin', 'popup'); w.location = '{site}/account.html'; w")] {
                go(format!("{here}/app.html"));
                asked.lock().unwrap().clear();
                let (url, window) = click(&open);
                assert!(window != 0, "{open}");
                new += 1;
                take(new, &url, window);
                self.becomes(tab, "said.join()", "ready true");
                assert_eq!(self.eval(tab, "String(other.closed)"), "false");
                // (After the answer: what comes before it is not looked at.)
                self.eval(tab, "setTimeout(() => other.postMessage('ann', '*'), 300); ''");
                let gone = self.until("the window that closed", |event| match event {
                    Event::Closed { tab } => Some(*tab),
                    _ => None,
                });
                assert_eq!(gone, new);
                self.becomes(tab, "said.join() + ' ' + other.closed", "ready true,token for ann true true");
                self.browser.send(Command::Close { tab: new });
                let loads = asked.lock().unwrap().iter().filter(|path| path.ends_with("/account.html")).count();
                assert_eq!(loads, 1, "{open}");
            }

            // The page that opened it closes it.
            go(format!("{here}/app.html"));
            let (url, window) = click(&format!("open('{site}/plain.html', 'shown')"));
            new += 1;
            take(new, &url, window);
            self.becomes(new, "location.pathname + !!opener + name", "/plain.htmltrueshown");
            self.eval(tab, "setTimeout(() => other.close(), 300); ''");
            self.until("the window that was closed", |event| matches!(event, Event::Closed { tab } if *tab == new).then_some(()));
            self.becomes(tab, "String(other.closed)", "true");
            self.browser.send(Command::Close { tab: new });

            // Nobody is told who opened it.
            go(format!("{here}/app.html"));
            let (url, window) = click(&format!("w = open('about:blank'); w.opener = null; w.location = '{site}/plain.html'; w"));
            new += 1;
            take(new, &url, window);
            self.becomes(new, "location.pathname + opener", "/plain.htmlnull");
            self.browser.send(Command::Close { tab: new });
            for open in [
                format!("open('{site}/plain.html', '_blank', 'noopener')"),
                format!("a = document.createElement('a'); a.target = '_blank'; a.href = '{site}/plain.html'; a.click()"),
            ] {
                go(format!("{here}/app.html"));
                assert_eq!(click(&open), (format!("{site}/plain.html"), 0), "{open}");
            }
            // What a form sends comes, once.
            go(format!("{here}/app.html"));
            asked.lock().unwrap().clear();
            let (url, window) = click(&format!(
                "f = document.createElement('form'); f.method = 'post'; f.target = '_blank'; f.action = '{site}/saved.html'; \
                 f.innerHTML = '<input name=q value=ann>'; document.body.append(f); f.submit()"
            ));
            assert_eq!(window, 0);
            new += 1;
            take(new, &url, window);
            self.becomes(new, "location.pathname + opener", "/saved.htmlnull");
            self.browser.send(Command::Close { tab: new });
            let sent: Vec<_> = asked.lock().unwrap().iter().filter(|path| path.contains("/saved.html")).cloned().collect();
            assert!(matches!(&sent[..], [one] if one.ends_with("/saved.htmlq=ann")), "{sent:?}");

            // An opener policy comes between the two, whoever has it, but for a page that lets what it opens be.
            for (from, to, linked) in [("apart.html", "plain.html", false), ("app.html", "apart.html", false), ("lets.html", "plain.html", true)] {
                go(format!("{here}/{from}"));
                let (url, window) = click(&format!("open('{site}/{to}')"));
                new += 1;
                take(new, &url, window);
                self.becomes(new, "String(location.pathname + !!opener)", &format!("/{to}{linked}"));
                self.becomes(tab, "String(other.closed)", &(!linked).to_string());
                self.browser.send(Command::Close { tab: new });
            }
        }
        // A page of a site without encryption has its scripts, also when a page with it (this machine counts as
        // one) opened it.
        go(format!("{here}/app.html"));
        let (url, window) = click(&format!("open('{}/open.html')", there.replace("localhost", "one.test")));
        new += 1;
        take(new, &url, window);
        self.becomes(new, "String(isSecureContext) + window.came", "false1");
        self.browser.send(Command::Close { tab: new });
        // Two pages of one site with the same policy stay together.
        go(format!("{here}/apart.html"));
        let (url, window) = click("open('/apart.html?2')");
        new += 1;
        take(new, &url, window);
        self.becomes(new, "String(location.search + !!opener)", "?2true");

        // A number that is taken, or that is nobody's, does nothing: a new tab, at the address.
        for window in [window, window + 1000] {
            new += 1;
            take(new, &format!("{here}/plain.html"), window);
            self.becomes(new, "location.pathname + opener", "/plain.htmlnull");
            self.browser.send(Command::Close { tab: new });
        }

        // A window that no tab takes goes away, and never went to its address.
        go(format!("{here}/app.html"));
        asked.lock().unwrap().clear();
        click(&format!("open('{there}/plain.html')"));
        assert_eq!(self.eval(tab, "String(other.closed)"), "false");
        std::thread::sleep(Duration::from_secs(11));
        self.becomes(tab, "String(other.closed)", "true");
        assert!(!asked.lock().unwrap().iter().any(|path| path.starts_with('b')));

        // And one whose page goes before a tab takes it: the tab that comes for it is a new one.
        go(format!("{here}/app.html"));
        asked.lock().unwrap().clear();
        let (url, window) = click(&format!("open('{there}/plain.html')"));
        self.browser.send(Command::Close { tab });
        new += 1;
        take(new, &url, window);
        self.becomes(new, "location.pathname + opener", "/plain.htmlnull");
        assert_eq!(asked.lock().unwrap().iter().filter(|path| path.ends_with("/plain.html")).count(), 1);
        self.browser.send(Command::Close { tab: new });
        self.open(tab, &format!("{here}/plain.html"));
        go(format!("{here}/app.html"));

        // One that a page writes, and one of a private page, whose session it has.
        let (url, window) = click("w = open(''); w.document.write('<title>written</title>'); w.document.close(); w");
        assert_eq!(url, "about:blank");
        new += 1;
        take(new, &url, window);
        self.becomes(new, "document.title", "written");
        self.browser.send(Command::Close { tab });
        self.browser.send(Command::Close { tab: new });
        self.browser.send(Command::Open { tab, url: format!("{here}/app.html"), width: 800, height: 600, scale: 1.0, private: true });
        go(format!("{here}/app.html"));
        self.eval(tab, "localStorage.mine = 'private'; document.cookie = 'mine=private'; ''");
        let (url, window) = click("open('/plain.html')");
        new += 1;
        take(new, &url, window);
        // (Another private page of this address may have left cookies of its own.)
        let mine = "'' + localStorage.mine + document.cookie.includes('mine=private')";
        self.becomes(new, &format!("location.pathname + ({mine})"), "/plain.htmlprivatetrue");
        self.browser.send(Command::Close { tab });
        assert_eq!(self.eval(new, mine), "privatetrue");
        self.browser.send(Command::Close { tab: new });
        new += 1;
        self.open(new, &format!("{here}/plain.html"));
        assert_eq!(self.eval(new, mine), "undefinedfalse");
        self.browser.send(Command::Close { tab: new });
    }

    /// What a page of a site may not do: read a file of this computer or go to one, open a window that nobody
    /// clicked for, have the app open a file by its title, play a list of other files.
    fn kept_out(&self, tab: TabId, dir: &std::path::Path) {
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let page = |name: &str, body: &str| std::fs::write(inside.join(name), format!("<!doctype html>{body}")).unwrap();
        let file = |name: &str| address(&dir.join(name));
        std::fs::write(dir.join("secret.js"), "window.read = 1").unwrap();
        std::fs::write(dir.join("secret.svg"), "<svg xmlns='http://www.w3.org/2000/svg' width='5' height='5'/>").unwrap();
        std::fs::write(inside.join("some.pdf"), "%PDF-1.4").unwrap();
        std::fs::write(inside.join("list.mp4"), "ffconcat version 1.0\nfile other.mp4\n").unwrap();
        let reads = format!(
            "<img src='{}' onload='said.push(\"image\")' onerror='said.push(\"no image\")'>\
             <script src='{}' onload='said.push(\"script\")' onerror='said.push(\"no script\")'></script>",
            file("secret.svg"),
            file("secret.js"),
        );
        let said = "<script>window.said = []</script>";
        page("reads.html", &format!("{said}{reads}<a href='{}' style='position: fixed; inset: 0; background: tan'>x</a>", file("secret.svg")));
        std::fs::write(dir.join("reads.html"), format!("<!doctype html>{said}{reads}")).unwrap();
        let here = serve(inside.clone());

        // A page that is a file reads the files beside it, one of a site does not.
        self.open(tab, &file("reads.html"));
        self.becomes(tab, "said.sort().join()", "image,script");
        self.open(tab + 1, &format!("{here}/reads.html"));
        let tab = tab + 1;
        self.becomes(tab, "said.sort().join()", "no image,no script");
        self.eval(tab, &format!("location = '{}'; ''", file("secret.svg")));
        self.eval(tab, &format!("window.opened = open('{}'); ''", file("secret.svg")));
        assert_eq!(self.eval(tab, "String(window.opened)"), "null", "a window without a click");
        // Clicked, with either button: the page stays, and no tab opens.
        self.drag(tab, (300.0, 300.0), (300.0, 300.0));
        for action in [MouseAction::Down, MouseAction::Up] {
            self.browser.send(Command::Mouse { tab, action, button: MouseButton::Middle, x: 300.0, y: 300.0, at: None });
        }
        let quiet = |what: &str| {
            let end = Instant::now() + Duration::from_secs(1);
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match self.rx.recv_timeout(left) {
                    Ok(Incoming::Frame(frame)) => self.shown(&frame),
                    Ok(Incoming::Event(event @ (Event::OpenTab { .. } | Event::File { .. }))) => panic!("{what}: {event:?}"),
                    _ => {}
                }
            }
        };
        quiet("a file of this computer");
        assert_eq!(self.eval(tab, "location.pathname"), "/reads.html");

        // One window for a click, not two.
        page("opens.html", "<body style='background: tan; height: 100vh' onclick=\"window.open('/a.html'); window.second = window.open('/b.html')\">");
        self.browser.send(Command::Navigate { tab, url: format!("{here}/opens.html") });
        self.becomes(tab, "location.pathname + document.readyState", "/opens.htmlcomplete");
        std::thread::sleep(Duration::from_millis(300));
        self.drag(tab, (300.0, 200.0), (300.0, 200.0));
        let opened = self.until("a window", |event| match event {
            Event::OpenTab { url, .. } => Some(url.clone()),
            _ => None,
        });
        assert_eq!(opened, format!("{here}/a.html"));
        self.becomes(tab, "String(window.second)", "null");

        // What the app is told of a file comes from the engine, not from a title.
        page("title.html", "<title>\u{2063}engine-file application/pdf file:///etc/hosts</title>");
        self.browser.send(Command::Navigate { tab, url: format!("{here}/title.html") });
        self.until("the title", |event| match event {
            Event::File { .. } => panic!("a title: {event:?}"),
            Event::Title { title, .. } => title.as_ref().filter(|title| title.contains("engine-file")).map(|_| ()),
            _ => None,
        });
        quiet("a title");
        self.browser.send(Command::Navigate { tab, url: format!("{here}/some.pdf") });
        let told = self.until("a file", |event| match event {
            Event::File { url, mime, back, .. } => Some((url.clone(), mime.clone(), *back)),
            _ => None,
        });
        assert_eq!(told, (format!("{here}/some.pdf"), "application/pdf".into(), true));
        self.until("the end of its load", |event| matches!(event, Event::Load { state: LoadState::Complete, .. }).then_some(()));
        self.becomes(tab, "location.pathname", "/title.html");

        // A list for FFmpeg does not play; a video does, and each kind of sound.
        let mut plays = vec!["list.mp4", "other.mp4"];
        let made = |name: &str, args: &[&str]| {
            std::process::Command::new(ffmpeg())
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .args(args)
                .arg(inside.join(name))
                .status()
                .is_ok_and(|made| made.success())
        };
        if made("other.mp4", &["testsrc=size=64x48:rate=25:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p"]) {
            for (name, args) in [
                ("some.webm", &["testsrc=size=64x48:rate=25:duration=1", "-c:v", "libvpx-vp9"][..]),
                ("some.ogg", &["sine=duration=1", "-c:a", "libvorbis"]),
                ("some.mp3", &["sine=duration=1", "-c:a", "libmp3lame"]),
                ("some.aac", &["sine=duration=1", "-c:a", "aac"]),
                ("some.wav", &["sine=duration=1"]),
                ("some.flac", &["sine=duration=1", "-c:a", "flac"]),
            ] {
                if made(name, args) {
                    plays.push(name);
                }
            }
            let read = "(async () => { const out = []; for (const name of NAMES) out.push(name + ' ' + await new Promise(done => { \
                const v = document.createElement('video'); v.onloadedmetadata = () => done('plays'); v.onerror = () => done('no'); \
                setTimeout(() => done('nothing'), 10000); v.src = name })); window.played = out.join() })(); ''";
            self.eval(tab, &read.replace("NAMES", &json!(plays).to_string()));
            let wanted: Vec<_> = plays.iter().map(|name| format!("{name} {}", if *name == "list.mp4" { "no" } else { "plays" })).collect();
            self.becomes(tab, "String(window.played)", &wanted.join(","));
        } else {
            eprintln!("no ffmpeg here that makes a video: the list not tested");
        }
        self.browser.send(Command::Close { tab });
        self.browser.send(Command::Close { tab: tab - 1 });
    }

    /// Files to keep: what the server says is one, what the link says (from memory too, let go of at once),
    /// what the app asks for; refused, and gone wrong. The page stays where it is.
    fn downloads(&self, tab: TabId, dir: &std::path::Path) {
        std::fs::write(dir.join("again.html"), "<!doctype html><body>again").unwrap();
        let here = serve(dir.to_owned());
        self.open(tab, &format!("{here}/again.html"));
        self.eval(tab, "document.cookie = 'who=me'; window.still = 1; ''");
        let asked = |what: &str| {
            self.until(what, |event| match event {
                Event::Download { id, url, name, size, .. } => Some((*id, url.clone(), name.clone(), *size)),
                _ => None,
            })
        };
        let end = |id: u64| {
            self.until("end of the download", |event| match event {
                Event::DownloadProgress { id: of, state, received, .. } if *of == id && *state != DownloadState::Running => {
                    Some((state.clone(), *received))
                }
                _ => None,
            })
        };
        let keep = |id: u64, name: &str| {
            let path = dir.join(name);
            self.browser.send(Command::DownloadTo { tab, id, path: Some(path.clone()) });
            let (state, received) = end(id);
            assert_eq!(state, DownloadState::Done);
            let kept = std::fs::read_to_string(&path).unwrap();
            assert_eq!(kept.len() as u64, received);
            // Windows knows that it came from the web.
            #[cfg(windows)]
            assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap().contains("ZoneId=3"));
            assert!(!dir.join(format!("{name}.part")).exists());
            kept
        };
        self.run(tab, "location = '/keep'; ''");
        let (id, url, name, size) = asked("the file that the server calls one");
        assert_eq!((url, name, size), (format!("{here}/keep"), "naïve file.txt".into(), Some(11)));
        assert_eq!(keep(id, "one"), "kept who=me");

        let blob = "const u = URL.createObjectURL(new Blob(['from memory'])); \
            Object.assign(document.createElement('a'), { href: u, download: 'a/b:c.txt' }).click(); URL.revokeObjectURL(u); ''";
        self.run(tab, blob);
        let (id, _, name, _) = asked("the one from memory");
        assert_eq!(name, "b_c.txt");
        assert_eq!(keep(id, "two"), "from memory");

        self.browser.send(Command::Download { tab, url: format!("{here}/again.html") });
        let (id, _, name, _) = asked("the one the app asks for");
        assert_eq!(name, "again.html");
        assert_eq!(keep(id, "three"), "<!doctype html><body>again");

        // From a page that may ask for nothing: another site's, and one with `download` of its own.
        let strict = tab + 200;
        std::fs::write(dir.join("a.strict.html"), "<!doctype html><body>strict").unwrap();
        self.open(strict, &format!("{here}/a.strict.html"));
        self.browser.send(Command::Download { tab: strict, url: format!("{}/again.html", serve(dir.to_owned())) });
        assert_eq!(keep(asked("the one of a strict page").0, "four"), "<!doctype html><body>again");
        self.run(strict, "Object.assign(document.createElement('a'), { href: '/again.html', download: '' }).click(); ''");
        assert_eq!(keep(asked("the link of a strict page").0, "five"), "<!doctype html><body>again");
        self.browser.send(Command::Close { tab: strict });

        self.browser.send(Command::Download { tab, url: format!("{here}/keep") });
        let id = asked("the refused one").0;
        self.browser.send(Command::DownloadTo { tab, id, path: None });
        self.browser.send(Command::Download { tab, url: format!("{here}/nowhere.zip") });
        let id = asked("the one that is nowhere").0;
        assert_eq!(end(id), (DownloadState::Failed("the server answered 404".into()), 0));
        assert_eq!(self.eval(tab, "location.pathname + window.still"), "/again.html1");
        self.browser.send(Command::Close { tab });
    }

    /// A certificate that is not good: back; on all the same, for that host with that certificate, and no tab
    /// calls it secure; for a host with HSTS there is only back. HOSTS gives the names to this machine.
    fn bad_certificate(&self, tab: TabId, dir: &std::path::Path) {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let names = HOSTS.map(|name| format!("DNS:{name}")).join(",");
        let made = std::process::Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=one.test"])
            .args(["-addext", &format!("subjectAltName={names}"), "-keyout", "key.pem", "-out", "cert.pem"])
            .current_dir(dir)
            .output();
        if !made.is_ok_and(|made| made.status.success()) {
            assert!(std::env::var_os("CI").is_none(), "no openssl here");
            eprintln!("no openssl here: certificates not tested");
            return;
        }
        let server = std::process::Command::new("openssl")
            .args(["s_server", "-quiet", "-www", "-key", "key.pem", "-cert", "cert.pem", "-accept", &port.to_string()])
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let _server = Stopped(server);
        std::thread::sleep(Duration::from_secs(1));
        std::fs::write(dir.join("again.html"), "<!doctype html><body>again").unwrap();
        self.open(tab, &format!("{}/again.html", serve(dir.to_owned())));
        let [one, two, three, pinned] = HOSTS.map(|name| format!("https://{name}:{port}/"));
        let go = |tab: TabId, url: &str| self.browser.send(Command::Navigate { tab, url: url.into() });
        let asks = |on: TabId, wanted: &str| {
            self.until("certificate", |event| match event {
                Event::Certificate { tab, url, fatal, .. } if *tab == on && url == wanted => Some(*fatal),
                Event::Security { tab, secure: true } if *tab == on => panic!("{wanted} is called secure"),
                _ => None,
            })
        };
        let answer = |tab: TabId, proceed: bool| self.browser.send(Command::CertificateDone { tab, proceed });
        let opens = |on: TabId| {
            self.until("page", |event| match event {
                Event::Certificate { url, .. } => panic!("{url} asks again"),
                Event::Security { secure: true, .. } => panic!("called secure"),
                Event::Load { tab, state: LoadState::Complete } => (*tab == on).then_some(()),
                _ => None,
            });
            self.becomes(on, "String(document.body.textContent.includes('Ciphers'))", "true");
        };
        go(tab, &one);
        assert!(!asks(tab, &one));
        answer(tab, false);
        self.becomes(tab, "location.pathname", "/again.html");
        go(tab, &one);
        assert!(!asks(tab, &one));
        answer(tab, true);
        opens(tab);
        // Another tab has it too, and doesn't call it secure either.
        self.browser.send(Command::Open { tab: tab + 100, url: one.clone(), width: 800, height: 600, scale: 1.0, private: false });
        opens(tab + 100);
        // Another host with the same certificate does not, nor the same host in a private tab.
        go(tab, &two);
        assert!(!asks(tab, &two));
        self.browser.send(Command::Open { tab: tab + 101, url: one.clone(), width: 800, height: 600, scale: 1.0, private: true });
        assert!(!asks(tab + 101, &one));
        answer(tab + 101, true);
        opens(tab + 101);
        // The next private tab, after the last has closed, is somebody else: it asks again.
        self.browser.send(Command::Close { tab: tab + 101 });
        self.browser.send(Command::Open { tab: tab + 102, url: one.clone(), width: 800, height: 600, scale: 1.0, private: true });
        assert!(!asks(tab + 102, &one));
        // A page that nobody had to let pass gets nothing from that host.
        self.eval(tab + 100, &format!("fetch('{one}').then(() => window.got = 'yes', () => window.got = 'no'); ''"));
        self.becomes(tab + 100, "String(window.got)", "yes");
        let good = format!("{}/again.html", serve(dir.to_owned()));
        go(tab + 100, &good);
        self.becomes(tab + 100, "location.pathname + document.readyState", "/again.htmlcomplete");
        self.eval(tab + 100, &format!("fetch('{one}', {{ mode: 'no-cors' }}).then(() => window.got = 'yes', () => window.got = 'no'); ''"));
        self.becomes(tab + 100, "String(window.got)", "no");
        // After a redirect it is the site that showed the certificate that asks, and it alone is let pass:
        // not localhost, from which the pages of the other parts would get nothing any more.
        let first = serve(dir.to_owned());
        go(tab, &format!("{first}/to/{two}"));
        let host = self.until("certificate after a redirect", |event| match event {
            Event::Certificate { tab: on, url, host, .. } if *on == tab => Some((url.clone(), host.clone())),
            _ => None,
        });
        assert_eq!(host, (two.clone(), "two.test".into()));
        answer(tab, true);
        opens(tab);
        self.becomes(tab, "location.host", &format!("two.test:{port}"));
        let asked_for = format!("https://127.0.0.1:{port}/");
        go(tab, &asked_for);
        assert!(!asks(tab, &asked_for));
        // From http to https of one name.
        go(tab, &format!("{}/to/{three}", first.replace("127.0.0.1", "three.test")));
        assert!(!asks(tab, &three));
        answer(tab, true);
        opens(tab);
        self.becomes(tab, "location.host", &format!("three.test:{port}"));
        go(tab, &pinned);
        assert!(asks(tab, &pinned));
        answer(tab, true);
        self.browser.send(Command::Reload { tab });
        assert!(asks(tab, &pinned));
        // In a tab that a sandboxed frame opened the app is asked too, for who showed the certificate alone.
        let boxed = "<!doctype html><iframe sandbox='allow-scripts allow-popups' srcdoc=\"<script>open('/again.html')</script>\"></iframe>";
        std::fs::write(dir.join("boxes.html"), boxed).unwrap();
        // (Nobody clicks on this page: only an agent's opens a window by itself.)
        self.browser.send(Command::Automated { tab: tab + 103 });
        self.browser.send(Command::Open { tab: tab + 103, url: format!("{first}/boxes.html"), width: 800, height: 600, scale: 1.0, private: false });
        let (url, flags) = self.until("window", |event| match event {
            Event::OpenTab { url, sandbox, .. } => Some((url.clone(), *sandbox)),
            _ => None,
        });
        assert_ne!(flags, 0);
        self.browser.send(Command::Sandboxed { tab: tab + 104, flags });
        self.open(tab + 104, &url);
        self.becomes(tab + 104, "self.origin", "null");
        go(tab + 104, &format!("{first}/to/{asked_for}"));
        assert!(!asks(tab + 104, &asked_for));
        answer(tab + 104, false);
        for tab in [tab, tab + 100, tab + 102, tab + 103, tab + 104] {
            self.browser.send(Command::Close { tab });
        }
    }

    /// A site's service worker, through some visits, against Firefox's answers.
    fn app_with_a_worker(&self, tab: TabId) {
        let (silent, version) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(1)));
        let site = format!("http://127.0.0.1:{}/app/", serve_app(silent.clone(), version.clone()));
        let visits: Vec<Value> = serde_json::from_str(include_str!("app/visits.json")).unwrap();
        for (number, visit) in visits.iter().enumerate() {
            silent.store(visit["silent"] == true, Ordering::SeqCst);
            version.store(visit["version"].as_u64().unwrap_or(1) as usize, Ordering::SeqCst);
            if let Some(query) = visit["open"].as_str() {
                let url = format!("{site}{query}");
                if number == 0 {
                    self.open(tab, &url);
                } else {
                    self.browser.send(Command::Navigate { tab, url });
                }
                self.becomes(tab, "location.search + document.readyState", &format!("{query}complete"));
            }
            let (what, script) = (visit["what"].as_str().unwrap(), visit["script"].as_str().unwrap());
            self.eval(
                tab,
                &format!("window.out = ''; (async () => {{ {script} }})().then(all => out = JSON.stringify(all), error => out = JSON.stringify(String(error))); ''"),
            );
            let mut out = String::new();
            for _ in 0..200 {
                out = self.eval(tab, "out");
                if !out.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let out: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
            let empty = vec![];
            let (got, wanted) = (out.as_array().unwrap_or(&empty), visit["firefox"].as_array().unwrap());
            let wrong: Vec<_> = (0..wanted.len())
                .filter(|&i| got.get(i) != wanted.get(i))
                .map(|i| format!("[{i}] {}, in Firefox {}", got.get(i).unwrap_or(&Value::Null), wanted[i]))
                .collect();
            assert!(wrong.is_empty(), "{what}: {}{}", wrong.join("; "), if out.is_array() { String::new() } else { format!(" ({out})") });
        }
        // A private tab has none, and leaves none.
        self.browser.send(Command::Open { tab: tab + 1, url: site.clone(), width: 800, height: 600, scale: 1.0, private: true });
        self.becomes(tab + 1, "location.pathname + document.readyState", "/app/complete");
        self.eval(tab + 1, "window.out = ''; container.register('sw.js').then(() => out = 'done', error => out = error.name); ''");
        self.becomes(tab + 1, "out", "SecurityError");
        for tab in [tab, tab + 1] {
            self.browser.send(Command::Close { tab });
        }
    }

    /// What a private tab stores is its and the other private ones', until the last is closed;
    /// and what all the others have stored can be deleted.
    fn private_tabs(&self, tab: TabId, dir: &std::path::Path) {
        std::fs::write(dir.join("again.html"), "<!doctype html><body>again").unwrap();
        let url = format!("{}/again.html", serve(dir.to_owned()));
        const KEEP: &str = "document.cookie = 'c=' + who + '; max-age=600'; localStorage.l = who; \
            const asked = indexedDB.open('d', 1); asked.onupgradeneeded = () => asked.result.createObjectStore(who); \
            asked.onsuccess = async () => { asked.result.close(); await caches.open(who); window.kept = 1 }; ''";
        const KEPT: &str = "window.names ??= (indexedDB.open('d').onsuccess = e => { names = [...e.target.result.objectStoreNames].join(); \
            e.target.result.close() }, caches.keys().then(all => window.cached = all.join()), ''), [document.cookie, localStorage.l ?? '', names, window.cached].join('|')";
        let open = |tab: TabId, private: bool| {
            self.browser.send(Command::Open { tab, url: url.clone(), width: 800, height: 600, scale: 1.0, private });
            self.becomes(tab, "location.pathname + document.readyState", "/again.htmlcomplete");
        };
        let keep = |tab: TabId, who: &str| {
            self.eval(tab, &format!("window.who = '{who}'; {KEEP}"));
            self.becomes(tab, "String(window.kept)", "1");
        };
        let has = |tab: TabId, what: &str| self.becomes(tab, KEPT, what);
        // Nothing of the parts before.
        let forget = || self.browser.send(Command::ClearData { cookies: true, storage: true, cache: true });
        forget();
        open(tab, false);
        keep(tab, "all");
        open(tab + 1, true);
        self.becomes(tab + 1, "[document.cookie, localStorage.l ?? ''].join('|')", "|");
        keep(tab + 1, "me");
        open(tab + 2, true);
        has(tab + 2, "c=me|me|me|me");
        has(tab, "c=all|all|all|all");
        // Nor does one page hear of the other: channels, changes to the storage, locks, workers.
        std::fs::write(dir.join("shared.js"), "let pages = 0; onconnect = e => e.ports[0].postMessage(++pages)").unwrap();
        for tab in [tab, tab + 2] {
            self.eval(tab, "window.heard = []; new BroadcastChannel('b').onmessage = e => heard.push(e.data); onstorage = e => heard.push(e.key); ''");
        }
        self.eval(tab + 1, "new BroadcastChannel('b').postMessage('word'); localStorage.more = 1; navigator.locks.request('k', () => new Promise(() => {})); ''");
        self.becomes(tab + 2, "heard.sort().join()", "more,word");
        let held = "navigator.locks.query().then(all => window.held = all.held.length), String(window.held)";
        self.becomes(tab + 2, held, "1");
        self.becomes(tab, held, "0");
        // A shared worker is of a process: only where all the pages are in one do two tabs share it.
        let second = if cfg!(target_os = "macos") { "2" } else { "1" };
        for (tab, pages) in [(tab + 1, "1"), (tab + 2, second), (tab, "1")] {
            self.eval(tab, "window.shared = new SharedWorker('/shared.js'); shared.port.onmessage = e => window.pages = e.data; ''");
            self.becomes(tab, "String(window.pages)", pages);
        }
        assert_eq!(self.eval(tab, "heard.join()"), "");
        self.browser.send(Command::Close { tab: tab + 1 });
        self.browser.send(Command::Close { tab: tab + 2 });
        open(tab + 3, true);
        has(tab + 3, "|||");
        self.browser.send(Command::Close { tab: tab + 3 });
        open(tab + 4, false);
        has(tab + 4, "c=all|all|all|all");
        for tab in [tab, tab + 4] {
            self.browser.send(Command::Close { tab });
        }
        forget();
        open(tab + 5, false);
        has(tab + 5, "|||");
        self.browser.send(Command::Close { tab: tab + 5 });
        // One is still there when the engine stops.
        open(tab + 6, true);
        keep(tab + 6, "last");
    }

    /// Waits until `script` answers this.
    #[track_caller]
    fn becomes(&self, tab: TabId, script: &str, wanted: &str) {
        let mut answer = Ok(String::new());
        for _ in 0..100 {
            answer = self.try_eval(tab, script);
            if answer.as_deref() == Ok(wanted) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("{script} is {answer:?}, not {wanted}");
    }

    /// What the page has seen, once it has `key`.
    fn seen(&self, tab: TabId, key: &str) -> Value {
        let mut seen = Value::Null;
        for _ in 0..50 {
            seen = serde_json::from_str(&self.eval(tab, "JSON.stringify(seen)")).unwrap();
            if !seen[key].is_null() {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the page never saw {key}: {seen}");
    }
}

#[test]
#[ignore = "needs a display and GL"]
fn clicks_in_an_iframe_and_webdriver() {
    let dir = tempfile::tempdir().unwrap();
    let kept_aside = || {
        let folders = std::fs::read_dir(std::env::temp_dir()).unwrap();
        folders.filter(|folder| folder.as_ref().is_ok_and(|folder| folder.path().join("clientstorage").exists())).count()
    };
    let kept_before = kept_aside();
    std::fs::write(dir.path().join("frame.html"), FRAME).unwrap();
    std::fs::write(dir.path().join("page.html"), PAGE).unwrap();
    let url = address(&dir.path().join("page.html"));
    // In American English, as the Firefox that answered small_pages.json: dates and times are
    // written as the language does.
    // SAFETY: no other thread runs yet that could read the environment.
    unsafe { std::env::set_var("LANGUAGE", "en-US") };
    let hosts = dir.path().join("hosts");
    std::fs::write(&hosts, format!("127.0.0.1 localhost {}", HOSTS.join(" "))).unwrap();
    // SAFETY: as above.
    unsafe { std::env::set_var("HOST_FILE", hosts) };
    #[cfg(target_os = "linux")]
    {
        std::fs::create_dir(dir.path().join("fonts")).unwrap();
        for (name, font) in FONTS {
            std::fs::write(dir.path().join("fonts").join(name), font).unwrap();
        }
        // SAFETY: as above.
        unsafe { std::env::set_var("XDG_DATA_HOME", dir.path()) };
    }
    let (tx, rx) = channel();
    // In a folder above the one the tests are in.
    let tests = std::env::current_exe().unwrap();
    let program = Path::new("examples").join("page_process").with_extension(std::env::consts::EXE_EXTENSION);
    let pages = tests.ancestors().map(|folder| folder.join(&program)).find(|program| program.is_file());
    varco_engine::page_program(pages.expect("the program of examples/page_process.rs, built"));
    let browser = Browser::start(None, Some(ffmpeg()), move |incoming| {
        let is_title = matches!(incoming, Incoming::Event(Event::Title { .. }));
        let _ = tx.send(incoming);
        if is_title {
            // On the engine's thread: it hears nothing meanwhile, as while it paints on a slow machine.
            std::thread::sleep(Duration::from_millis(BUSY.load(Ordering::Relaxed)));
        }
    })
    .expect("start");
    let engine = Engine { browser, rx, pictures: RefCell::default() };

    // What Firefox answered in small_pages.json is with the fonts of a Linux: before anything is written.
    #[cfg(not(target_os = "linux"))]
    {
        engine.until("ready", |event| matches!(event, Event::Ready).then_some(()));
        let mut prefs = servo::prefs::get().clone();
        prefs.fonts_default = "DejaVu Serif".into();
        prefs.fonts_serif = "DejaVu Serif".into();
        prefs.fonts_sans_serif = "DejaVu Sans".into();
        prefs.fonts_monospace = "DejaVu Sans Mono".into();
        servo::prefs::set(prefs);
    }

    // A person's tab.
    engine.open(1, &url);
    let seen = engine.seen(1, "frame");
    assert_eq!((&seen["webdriver"], &seen["frame"]), (&json!(false), &json!(false)));

    // A worker says the same browser and languages as its page.
    let identity = &engine.seen(1, "identity")["identity"];
    assert_eq!(identity[0], identity[1]);

    // The button is at 230,170 in the page and 30,20 in its frame, twice its size: its own
    // space gives offsetX (from inside its 2px border), the screen's gives layerX.
    // The page begins at 120,130 on the screen. The button was held for 90 ms, though the
    // app sends it all at once.
    engine.browser.send(Command::Place { tab: 1, window: (100, 50, 1200, 900), page: (120, 130) });
    let held = Duration::from_millis(90);
    let begun = Instant::now().checked_sub(held);
    for (action, x, y, at) in [
        (MouseAction::Move, 100.0, 100.0, begun),
        (MouseAction::Move, 250.0, 180.0, begun),
        (MouseAction::Down, 250.0, 180.0, begun),
        (MouseAction::Up, 250.0, 180.0, begun.map(|at| at + held)),
    ] {
        engine.browser.send(Command::Mouse { tab: 1, action, button: MouseButton::Left, x, y, at });
    }
    assert_eq!(
        engine.seen(1, "click")["click"],
        json!({
            "client": [50, 30], "screen": [370, 310], "held": 90, "sameTime": [true, true, true],
            "entered": ["HTML", "BODY", "BUTTON"], "offset": [8, 3], "layer": [20, 10], "made": 0,
            "trusted": true, "pointer": true
        })
    );

    // The page saw the pointer pass from itself to its frame's element.
    assert_eq!(
        engine.seen(1, "edges")["edges"],
        json!([
            "pointerover HTML ", "pointerenter HTML ", "pointerout HTML IFRAME", "pointerover IFRAME HTML",
            "pointerenter BODY HTML", "pointerenter IFRAME HTML"
        ])
    );
    assert_eq!(engine.eval(1, "[screenX, screenY, outerWidth, outerHeight].join()"), "100,50,1200,900");

    // The move lists itself, and pointer events have no click count.
    assert_eq!(
        engine.seen(1, "move")["move"],
        json!({ "detail": 0, "last": [["pointermove", 50, 30, true, true]] })
    );

    // The console is closed: writing to it runs nothing of the page's, except what the
    // standard converts (%s, %d). Nor does a rejection that nobody handles.
    let ran = engine.eval(1, CONSOLE);
    assert_eq!(serde_json::from_str::<Value>(&ran).unwrap(), json!({ "plain": [], "formats": ["toString", "valueOf"] }));
    assert_eq!(engine.seen(1, "rejected")["rejected"], json!([]));
    assert_eq!(engine.eval(1, "Object.getOwnPropertyNames(window).filter(n => /^webdriver/.test(n)).join()"), "");

    engine.eval(1, "compressor(); ''");
    let seen = engine.seen(1, "compressor");
    // xvfb-run's screen is wider than tall; so is an ordinary monitor.
    assert_eq!(seen["orientation"], json!(["landscape-primary", 0, true]));
    // 6 ms of look-ahead (288 frames; a sine starts at 0). At 0 dB the gain goes down
    // by 15 dB at most (20 dB over the threshold become 5), less between the sine's
    // peaks. Below the threshold there is only the makeup gain, 15 * 0.6 = 9 dB.
    let (loud, quiet) = (&seen["compressor"][0], &seen["compressor"][1]);
    assert_eq!((&loud["first"], &quiet["first"]), (&json!(289), &json!(289)));
    let reduction = loud["reduction"].as_f64().unwrap();
    assert!((-15.0..-13.0).contains(&reduction), "{loud}");
    assert!((loud["peak"].as_f64().unwrap() - 0.53).abs() < 0.05, "{loud}");
    assert_eq!(quiet["reduction"], json!(0));
    assert!((quiet["peak"].as_f64().unwrap() - 0.05 * 10f64.powf(9.0 / 20.0)).abs() < 0.001, "{quiet}");

    // An agent takes it: true at once, the next page's frames included.
    engine.browser.send(Command::Automated { tab: 1 });
    assert_eq!(engine.eval(1, "String(navigator.webdriver)"), "true");
    engine.browser.send(Command::Navigate { tab: 1, url: format!("{url}?2") });
    engine.until("second load", |event| {
        matches!(event, Event::Load { state: LoadState::Complete, .. }).then_some(())
    });
    let seen = engine.seen(1, "frame");
    assert_eq!((&seen["webdriver"], &seen["frame"]), (&json!(true), &json!(true)));

    // A tab an agent opens says so from its first page; a person's next one doesn't.
    engine.browser.send(Command::Automated { tab: 2 });
    engine.open(2, &url);
    let seen = engine.seen(2, "frame");
    assert_eq!((&seen["webdriver"], &seen["frame"]), (&json!(true), &json!(true)));
    engine.open(3, &url);
    let seen = engine.seen(3, "frame");
    assert_eq!((&seen["webdriver"], &seen["frame"]), (&json!(false), &json!(false)));

    // Each part by itself: one that fails doesn't hide the next.
    let mut failed = Vec::new();
    let mut part = |name: &'static str, run: &dyn Fn()| {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err() {
            failed.push(name);
        }
    };
    part("asks_the_person", &|| engine.asks_the_person(9, dir.path()));
    part("bad_certificate", &|| engine.bad_certificate(40, dir.path()));
    part("finds_and_hears", &|| engine.finds_and_hears(31, dir.path()));
    part("kept_out", &|| engine.kept_out(60, dir.path()));
    part("downloads", &|| engine.downloads(30, dir.path()));
    part("private_tabs", &|| engine.private_tabs(20, dir.path()));
    part("app_with_a_worker", &|| engine.app_with_a_worker(90));
    part("windows", &|| engine.windows(200, dir.path()));
    part("named_windows", &|| engine.named_windows(140, dir.path()));
    part("links_in_drawings", &|| engine.links_in_drawings(120, dir.path()));
    part("font_that_comes_late", &|| engine.font_that_comes_late(122, dir.path()));
    part("closes_itself", &|| engine.closes_itself(110, dir.path()));
    part("sandboxes", &|| engine.sandboxes(8, dir.path()));
    part("policy_goes_along", &|| engine.policy_goes_along(130, dir.path()));
    part("frames_stay_where_they_may", &|| engine.frames_stay_where_they_may(132, dir.path()));
    part("composes", &|| engine.composes(10, dir.path()));
    part("notifies", &|| engine.notifies(14, dir.path()));
    part("arrows", &|| engine.arrows(12, dir.path()));
    part("drags", &|| engine.drags(11, dir.path()));
    part("beside_workers", &|| engine.beside_workers(dir.path()));
    part("asked_together", &|| engine.asked_together(7));
    part("left_early", &|| engine.left_early(4));
    part("makes_documents", &|| engine.makes_documents(4));
    part("hidden_for_a_while", &|| engine.hidden_for_a_while(70, dir.path()));
    part("silent_site", &|| engine.silent_site(80));
    part("left_half_way", &|| engine.left_half_way(6));
    part("pictures_in_order", &|| engine.pictures_in_order(15, dir.path()));
    part("moving_drawings", &|| engine.moving_drawings(17, dir.path()));
    part("plain_baseline", &|| engine.plain_baseline(16, dir.path()));
    part("ended_videos", &|| engine.ended_videos(5, dir.path()));
    part("fields_the_app_fills", &|| engine.fields_the_app_fills(8, dir.path()));
    part("thin_lines", &|| engine.thin_lines(90, dir.path()));
    part("small_pages", &|| engine.small_pages(dir.path()));
    assert!(failed.is_empty(), "failed: {failed:?}");
    // None of its windows is one that a program would close for the app's.
    #[cfg(windows)]
    {
        let ask = format!("(Get-Process -Id {}).MainWindowHandle", std::process::id());
        let window = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ask]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&window.stdout).trim(), "0");
    }
    // It stops by itself, all of it: an app that ended before would crash on its way out.
    let begun = Instant::now();
    drop(engine);
    assert!(begun.elapsed() < Duration::from_secs(9), "the engine does not stop");
    assert_eq!(kept_aside(), kept_before, "what private pages keep is gone");
    #[cfg(target_os = "linux")]
    {
        let left: Vec<String> = std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .map(|name| name.trim().to_owned())
            .filter(|name| name.starts_with("JS") || name.starts_with("Script"))
            .collect();
        assert!(left.is_empty(), "the engine left {left:?}");
    }
}

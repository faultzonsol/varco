//! Drive the engine without the app:
//! `cargo run --release -p varco-engine --example probe -- <url>`.
//! Opens one 1200×800 tab, acknowledges every frame, and prints what comes
//! back for ten seconds (`SECS` for longer). `RUST_LOG` prints the engine's log,
//! and `PROFILE` is a folder that keeps what sites store.
//!
//! `CYCLES=20` opens the page and closes its tab that many times instead,
//! and prints the memory after each (Linux): what a closed page leaves.
//! `DWELL` is the milliseconds a loaded page stays open (1000). With `NAV=1`
//! one tab goes through that many pages instead, and closes after the last.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use varco_engine::{Browser, Command, Event, Incoming, LoadState, Picture};

fn main() {
    varco_engine::page_process();
    if std::env::var_os("RUST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_writer(std::io::stderr)
            .init();
    }
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://example.com".into());
    let (tx, rx) = mpsc::channel();
    let browser = Browser::start(std::env::var_os("PROFILE").map(Into::into), std::env::var_os("FFMPEG").map(Into::into), move |incoming| {
        let _ = tx.send(incoming);
    })
    .expect("start");
    if let Some(cycles) = std::env::var("CYCLES").ok().and_then(|v| v.parse().ok()) {
        return cycle(&browser, &rx, &url, cycles);
    }
    let browser = std::sync::Arc::new(browser);
    let t0 = Instant::now();
    // The app's zoom: 0.9 at 90%.
    let scale = std::env::var("SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    browser.send(Command::Open {
        tab: 1,
        url,
        width: std::env::var("W")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1200),
        height: std::env::var("H")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(800),
        scale,
        private: false,
    });
    if std::env::var("RESIZE_FROM").is_ok() {
        std::thread::sleep(Duration::from_millis(300));
        browser.send(Command::Resize {
            tab: 1,
            width: 1064,
            height: 375,
            scale: 1.0,
        });
    }
    if let Ok(steps) = std::env::var("STEPS") {
        // `0:dark 500:900x700 3000:40,130 3500:click 4000:type=hello 4500:key=Enter 5000:hide`:
        // what a pane, a mouse and a keyboard do,
        // each step at its moment (ms after opening).
        let (browser, steps) = (browser.clone(), steps.clone());
        std::thread::spawn(move || {
            let mut mouse = (0.0, 0.0);
            for step in steps.split_whitespace() {
                let (at, what) = step.split_once(':').expect("STEPS=ms:what");
                let at = Duration::from_millis(at.parse().expect("ms"));
                std::thread::sleep(at.saturating_sub(t0.elapsed()));
                let num = |v: &str| v.parse::<u32>().expect("number");
                // `click` and `wheel` act where the mouse last went.
                if what == "click" {
                    for action in [varco_engine::MouseAction::Down, varco_engine::MouseAction::Up] {
                        let button = varco_engine::MouseButton::Left;
                        browser.send(Command::Mouse { tab: 1, action, button, x: mouse.0, y: mouse.1, at: None });
                    }
                    continue;
                }
                let keys: Option<Vec<String>> = what
                    .strip_prefix("key=")
                    .map(|key| vec![key.to_owned()])
                    .or_else(|| Some(what.strip_prefix("type=")?.chars().map(String::from).collect()));
                if let Some(keys) = keys {
                    for (key, down) in keys.into_iter().flat_map(|key| [(key.clone(), true), (key, false)]) {
                        browser.send(Command::Key {
                            tab: 1,
                            down,
                            code: key.clone(),
                            key,
                            modifiers: varco_engine::Modifiers::default(),
                            repeat: false,
                        });
                    }
                    continue;
                }
                if let Some((x, y)) = what.split_once(',') {
                    mouse = (num(x) as f32, num(y) as f32);
                }
                browser.send(if let Some((w, h)) = what.split_once('x') {
                    let (width, height) = (num(w), num(h));
                    Command::Resize { tab: 1, width, height, scale }
                } else if what.contains(',') {
                    Command::Mouse {
                        tab: 1,
                        action: varco_engine::MouseAction::Move,
                        button: varco_engine::MouseButton::Left,
                        x: mouse.0,
                        y: mouse.1,
                        at: None,
                    }
                } else if let Some(dy) = what.strip_prefix("wheel") {
                    let dy = dy.parse().expect("wheel-300");
                    Command::Wheel { tab: 1, dx: 0.0, dy, x: mouse.0, y: mouse.1 }
                } else if what == "hide" || what == "show" {
                    Command::Show { tab: 1, shown: what == "show" }
                } else {
                    Command::Theme { tab: 1, dark: what == "dark" }
                });
            }
        });
    }
    if let Ok(next) = std::env::var("THEN") {
        std::thread::sleep(Duration::from_millis(2500));
        browser.send(Command::Navigate { tab: 1, url: next });
    }
    if let Ok(dy) = std::env::var("WHEEL") {
        std::thread::sleep(Duration::from_millis(4000));
        browser.send(Command::Wheel {
            tab: 1,
            dx: 0.0,
            dy: dy.parse().unwrap_or(-300.0),
            x: 300.0,
            y: 300.0,
        });
    }
    if let Ok(at) = std::env::var("INSPECT") {
        // Pick mode at `x,y` (CSS pixels): the hover probe, then a pick.
        let (x, y) = at
            .split_once(',')
            .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
            .expect("INSPECT=x,y");
        std::thread::sleep(Duration::from_millis(3500));
        for pick in [false, true] {
            browser.send(Command::Inspect { tab: 1, x, y, pick });
        }
    }
    if let Ok(script) = std::env::var("EVAL") {
        // Asked each second; the answers are printed as events. The thread must not keep the
        // browser: the engine has to stop before `main` ends, or the exit pulls JavaScript's
        // locks from under it.
        let browser = std::sync::Arc::downgrade(&browser);
        std::thread::spawn(move || {
            for id in 1.. {
                std::thread::sleep(Duration::from_secs(1));
                let Some(browser) = browser.upgrade() else { break };
                browser.send(Command::Eval { tab: 1, id, script: script.clone() });
            }
        });
    }
    let mut frames = 0;
    let mut bytes = 0usize;
    let secs = std::env::var("SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let mut picture = Picture::default();
    while t0.elapsed() < Duration::from_secs(secs) {
        let Ok(incoming) = rx.recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        match incoming {
            Incoming::Event(Event::Ready) => println!("{:>6?} ready", t0.elapsed()),
            Incoming::Event(event) => println!("{:>6?} {event:?}", t0.elapsed()),
            Incoming::Frame(frame) => {
                frames += 1;
                bytes += frame.tiles.iter().map(|tile| tile.bgra.len()).sum::<usize>();
                picture.update(&frame);
                if frames <= 3 {
                    let center = (frame.height as usize / 2 * frame.width as usize
                        + frame.width as usize / 2)
                        * 4;
                    println!(
                        "{:>6?} frame {}x{} center bgra {:?}",
                        t0.elapsed(),
                        frame.width,
                        frame.height,
                        &picture.bgra[center..center + 4]
                    );
                }
                browser.send(Command::FrameShown { tab: frame.tab });
            }
            Incoming::Exited(why) => {
                println!("{:>6?} exited: {why}", t0.elapsed());
                break;
            }
        }
    }
    if let (Ok(path), true) = (std::env::var("SAVE"), frames > 0) {
        let Picture { width, height, bgra: mut pixels } = picture;
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        image::RgbaImage::from_raw(width, height, pixels)
            .expect("frame")
            .save(&path)
            .expect("save");
    }
    println!("{frames} frames, {} MB", bytes >> 20);
}

/// Open the page, let it load and live for `DWELL`, close its tab, wait for
/// the memory to settle; `cycles` times.
fn cycle(browser: &Browser, rx: &mpsc::Receiver<Incoming>, url: &str, cycles: u32) {
    let dwell = std::env::var("DWELL").ok().and_then(|v| v.parse().ok()).unwrap_or(1000);
    // Acknowledge frames until `until`, or until the page has loaded.
    let drain = |until: Instant, loaded: bool| {
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(Incoming::Frame(frame)) => browser.send(Command::FrameShown { tab: frame.tab }),
                Ok(Incoming::Event(Event::Load { state: LoadState::Complete, .. })) if loaded => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    };
    let nav = std::env::var("NAV").is_ok();
    for n in 1..=cycles {
        let tab = if nav { 1 } else { n };
        if nav && n > 1 {
            browser.send(Command::Navigate { tab, url: format!("{url}?{n}") });
        } else {
            browser.send(Command::Open { tab, url: url.into(), width: 1200, height: 800, scale: 1.0, private: false });
        }
        let loaded = drain(Instant::now() + Duration::from_secs(30), true);
        drain(Instant::now() + Duration::from_millis(dwell), false);
        let open = memory_mb();
        if nav && n == cycles {
            // `BACK=8`: that many steps back through the tab's history.
            for _ in 0..std::env::var("BACK").ok().and_then(|v| v.parse().ok()).unwrap_or(0) {
                browser.send(Command::Back { tab });
                let until = Instant::now() + Duration::from_secs(2);
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(left) {
                        Ok(Incoming::Frame(f)) => browser.send(Command::FrameShown { tab: f.tab }),
                        Ok(Incoming::Event(Event::Url { url, .. })) => println!("back {url}"),
                        _ => {}
                    }
                }
            }
        }
        if !nav || n == cycles {
            browser.send(Command::Close { tab });
        }
        // Settled: five readings in a row within 1 MB (at most 15 s).
        let (mut last, mut same) = (memory_mb(), 0);
        for _ in 0..60 {
            drain(Instant::now() + Duration::from_millis(250), false);
            let now = memory_mb();
            same = if now.0.abs_diff(last.0) <= 1 { same + 1 } else { 0 };
            last = now;
            if same == 5 {
                break;
            }
        }
        println!("cycle {n} loaded={loaded} open={}MB closed={}MB threads={}", open.0, last.0, last.1);
    }
}

/// This process's private memory in MB and its threads (`/proc`; 0 elsewhere).
fn memory_mb() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (field("RssAnon:") / 1024, field("Threads:"))
}

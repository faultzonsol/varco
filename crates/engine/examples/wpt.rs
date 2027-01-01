//! The engine for the web platform tests: their runner starts this program as it starts Servo's own browser, and
//! drives it by WebDriver (`crates/engine/wpt/run`). It answers a page as the browser does when nobody is there.

use std::collections::HashMap;
use std::sync::mpsc;

use varco_engine::{Browser, Command, DialogKind, Event, Incoming};

fn main() {
    varco_engine::page_process();
    if std::env::var_os("RUST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_writer(std::io::stderr)
            .init();
    }
    // Servo's arguments, of which these matter here.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("varco {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Servo's `--hard-fail`: a server of which a thread died would keep its port and answer no more.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        hook(panic);
        if std::thread::current().name().is_some_and(|name| name.starts_with("webdriver")) {
            std::process::exit(1);
        }
    }));
    let after = |name: &str| args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1));
    let port = args.iter().find_map(|arg| arg.strip_prefix("--webdriver=")).expect("--webdriver=PORT");
    let preferences: HashMap<_, _> = after("--prefs-file")
        .map(|file| serde_json::from_slice(&std::fs::read(file).expect("the preferences")).expect("JSON"))
        .unwrap_or_default();
    varco_engine::webdriver(port.parse().expect("a port"), after("--certificate-path").map(Into::into), preferences);

    let profile = tempfile::tempdir().expect("a folder");
    let (tx, rx) = mpsc::channel();
    let browser = Browser::start(Some(profile.path().into()), std::env::var_os("FFMPEG").map(Into::into), move |incoming| {
        let _ = tx.send(incoming);
    })
    .expect("start");
    let open = |tab, url| {
        browser.send(Command::Automated { tab });
        browser.send(Command::Open { tab, url, width: 800, height: 600, scale: 1.0, private: false });
    };
    open(1, "about:blank".into());
    // The engine numbers the runner's own tabs from the first free one.
    let mut opened = 1_000_000;
    for incoming in &rx {
        match incoming {
            Incoming::Frame(frame) => browser.send(Command::FrameShown { tab: frame.tab }),
            Incoming::Event(Event::OpenTab { url, sandbox, window, .. }) => {
                opened += 1;
                if sandbox != 0 {
                    browser.send(Command::Sandboxed { tab: opened, flags: sandbox });
                }
                if window != 0 {
                    browser.send(Command::Window { tab: opened, window });
                }
                open(opened, url);
            }
            Incoming::Event(Event::Dialog { tab, id, kind: DialogKind::Leave, .. }) => {
                browser.send(Command::DialogDone { tab, id, accept: true, text: String::new() });
            }
            Incoming::Event(Event::Permission { tab, id, .. }) => {
                browser.send(Command::PermissionDone { tab, id, allow: false });
            }
            // What opens over the page closes with nothing chosen.
            Incoming::Event(Event::Select { tab, .. }) => browser.send(Command::SelectDone { tab, chosen: None }),
            Incoming::Event(Event::Date { tab, .. }) => browser.send(Command::DateDone { tab, value: None }),
            Incoming::Event(Event::Color { tab, .. }) => browser.send(Command::Color { tab, value: None, done: true }),
            Incoming::Event(Event::Files { tab, .. }) => browser.send(Command::FilesDone { tab, paths: None }),
            Incoming::Event(Event::NotifyAsk { tab, id, .. }) => browser.send(Command::NotifyAsked { tab, id }),
            Incoming::Event(Event::SignIn { tab, id, .. }) => browser.send(Command::SignInDone { tab, id, with: None }),
            Incoming::Exited(_) => break,
            _ => {}
        }
    }
}

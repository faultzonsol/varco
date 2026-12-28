//! Exercise the same public commands, Firefox expectations and document sizes as local_page.rs.
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use serde_json::Value;
use varco_engine::{Command, Event, Incoming, LoadState, MouseAction, MouseButton, Picture, TabId};
use varco_engine::native::{Browser, demo};

struct Host {
    browser: Browser,
    events: Receiver<Incoming>,
    picture: Picture,
}

impl Host {
    fn new(html: &str) -> Self {
        let html = html.to_owned();
        let (sender, events) = mpsc::channel();
        let browser = Browser::start_scripted(move |url| match url {
            "about:test" => Some(html.clone()),
            _ => demo(url),
        }, |url| Ok((url.to_owned(), "<title>Remote</title><script>document.title='Bad'</script>".into())),
            move |e| { let _ = sender.send(e); }).unwrap();
        Self { browser, events, picture: Picture::default() }
    }

    fn next(&mut self) -> Option<Event> {
        match self.events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Incoming::Event(e) => Some(e),
            Incoming::Frame(frame) => {
                self.picture.update(&frame);
                self.browser.send(Command::FrameShown { tab: frame.tab });
                None
            }
            _ => panic!("engine stopped"),
        }
    }

    fn open(&mut self, tab: TabId, url: &str) -> Option<String> {
        self.browser.send(Command::Open { tab, url: url.into(), private: false, width: 800, height: 600, scale: 1.0 });
        let mut title = None;
        loop {
            match self.next() {
                Some(Event::Title { title: t, .. }) => title = t,
                Some(Event::Load { state: LoadState::Complete, .. }) => return title,
                Some(Event::Failed { reason, .. }) => panic!("{reason}"),
                _ => {}
            }
        }
    }

    fn eval(&mut self, tab: TabId, script: &str) -> Result<String, String> {
        self.browser.send(Command::Eval { tab, id: 22, script: script.into() });
        loop {
            if let Some(Event::Evaluated { tab: t, id: 22, result }) = self.next() {
                assert_eq!(tab, t);
                return result;
            }
        }
    }
}

#[test]
fn changes_to_the_live_dom_reflow_and_repaint() {
    let mut host = Host::new(r##"<title>Before</title><p id=p style="height:40px;width:50px"></p>
        <script>document.title='After'; const target = document.querySelector('#p');
        target.style.backgroundColor = '#ff0000'; target.textContent = 'Text';</script>"##);
    assert_eq!(host.open(1, "about:test").as_deref(), Some("After"));
    assert_eq!(host.eval(1, "[p.textContent, p === document.getElementById('p'), p.offsetWidth]").unwrap(), r#"["Text",true,50]"#);
    let at = (800 * 33 + 45) * 4;
    assert_eq!(&host.picture.bgra[at..at + 4], &[0, 0, 255, 255]);
    assert_eq!(host.eval(1, "p.style.width='30px'; p.offsetWidth").unwrap(), "30");
    assert_eq!(host.eval(1, "p.getBoundingClientRect().right").unwrap(), "30");
    assert_eq!(&host.picture.bgra[at..at + 4], &[255; 4]);
    assert_eq!(host.eval(1, "const n=document.createElement('span'); n.className='child'; n.append('!'); p.appendChild(n); p.textContent").unwrap(), "Text!");
    assert_eq!(host.eval(1, "document.querySelector('.child').remove(); p.textContent").unwrap(), "Text");
}

#[test]
fn the_demo_handles_physical_clicks_and_has_independent_tab_state() {
    let mut host = Host::new("");
    assert_eq!(host.open(1, "about:interactive").as_deref(), Some("Interactive demo"));
    let top = host.eval(1, "document.getElementById('add').offsetTop").unwrap().parse::<f32>().unwrap();
    for action in [MouseAction::Down, MouseAction::Up] {
        host.browser.send(Command::Mouse { tab: 1, action, button: MouseButton::Left, x: 90., y: top + 8., at: None });
    }
    assert_eq!(host.eval(1, "document.title").unwrap(), "1 click");
    host.open(2, "about:interactive");
    assert_eq!(host.eval(2, "clicks").unwrap(), "0");
    assert_eq!(host.eval(1, "clicks").unwrap(), "1");
    assert!(host.eval(1, "throw Error('test')").is_err());
    assert_eq!(host.eval(1, "clicks + 1").unwrap(), "2");
}

#[test]
fn background_documents_never_execute_code_or_reuse_a_realm() {
    let mut host = Host::new("<script>var secret=42;</script>");
    host.open(1, "about:test");
    assert_eq!(host.eval(1, "secret").unwrap(), "42");
    assert_eq!(host.open(1, "https://example.org").as_deref(), Some("Remote"));
    assert!(host.eval(1, "1+1").is_err());
    host.open(1, "about:layout");
    assert_eq!(host.eval(1, "typeof secret").unwrap(), "undefined");
}

#[test]
fn shared_firefox_expectations() {
    let pages: Vec<Value> = serde_json::from_str(include_str!("small_pages.json")).unwrap();
    let mut failures = Vec::new();
    for name in [
        "line-clamp",
        "overflow-wrap",
        ":has() as the page changes",
        "the lh unit with a normal line height",
        "a <br> with display: block",
        "aspect-ratio with a height",
        "a column of flex items in a min-height",
        "percentages in a table cell with a height",
        "computed sizes of a border box",
    ] {
        let page = pages.iter().find(|p| p["name"] == name).unwrap();
        let mut host = Host::new(&format!("<!doctype html><meta charset=utf-8><style>*{{margin:0}}body{{font:16px/20px sans-serif}}</style>{}", page["html"].as_str().unwrap()));
        host.open(1, "about:test");
        let answer = host.eval(1, page["script"].as_str().unwrap()).unwrap();
        let actual: Value = serde_json::from_str(&answer).unwrap();
        if actual != page["firefox"] { failures.push((name, actual, page["firefox"].clone())); }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn typing_bubbles_and_script_can_cancel_a_form_submission() {
    let mut host = Host::new(r#"<form action="https://example.org/results"><input name=q></form>
        <script>
        const changes = [];
        document.addEventListener("input", e => changes.push(e.target.value));
        document.querySelector("form").addEventListener("submit", e => {
            e.preventDefault();
            document.title = "Kept on this page";
        });
        </script>"#);
    host.open(1, "about:test");
    for key in ["Tab", "a", "è", "ArrowLeft", "Backspace", "Enter"] {
        host.browser.send(Command::Key {
            tab: 1, key: key.into(), down: true, code: String::new(), modifiers: Default::default(), repeat: false,
        });
    }
    assert_eq!(host.eval(1, "[changes, document.title]").unwrap(), r#"[["a","aè","è"],"Kept on this page"]"#);
}

#[test]
fn existing_embedders_remain_inert_even_when_cargo_unifies_features() {
    let (sender, events) = mpsc::channel();
    let browser = Browser::start(|_| Some("<title>Original</title><script>document.title='Changed'</script>".into()),
        move |e| { let _ = sender.send(e); }).unwrap();
    let mut host = Host { browser, events, picture: Picture::default() };
    assert_eq!(host.open(1, "about:test").as_deref(), Some("Original"));
    assert!(host.eval(1, "document.title").is_err());
}

#[test]
fn only_classic_inline_scripts_run_in_the_trusted_resolver() {
    let mut host = Host::new(r#"<div id=d style="padding:10px;width:40px;height:20px"></div>
        <script type="application/json">document.title="JSON"</script>
        <script src="https://example.org/a.js">document.title="Bad"</script>
        <script>throw new Error('test')</script>
        <script>document.addEventListener("DOMContentLoaded", () => document.title += 'Ready')</script>"#);
    assert_eq!(host.open(1, "about:test").as_deref(), Some("Ready"));
    assert_eq!(host.eval(1, "[getComputedStyle(d).width,d.offsetWidth]").unwrap(), r#"["40px",60]"#);
}

#[test]
fn the_same_document_and_runtime_follow_fragment_visits() {
    let mut host = Host::new(r##"
        <a id=jump href="#t%61rget" style="height:40px">Jump</a>
        <div style="height:700px"></div>
        <section id=target style="height:700px">End</section>
        <script>
            const initial = document.URL;
            let clicks = 0;
            jump.addEventListener('click', () => clicks++);
        </script>"##);
    host.open(1, "about:test#top");
    assert_eq!(host.eval(1, "const saved = document.getElementById('target'); initial").unwrap(), "about:test#top");
    let check = |host: &mut Host, url: &str, clicks: u32| {
        let state = host.eval(1, "[document.URL, initial, clicks, saved === target, target.getBoundingClientRect().top]").unwrap();
        let top = if url == "about:test#top" { 740 } else { 0 };
        assert_eq!(serde_json::from_str::<Value>(&state).unwrap(), serde_json::json!([url, "about:test#top", clicks, true, top]));
    };
    let click = |host: &Host| {
        for action in [MouseAction::Down, MouseAction::Up] {
            host.browser.send(Command::Mouse { tab: 1, action, button: MouseButton::Left, x: 10., y: 10., at: None });
        }
    };
    click(&host);
    check(&mut host, "about:test#t%61rget", 1);
    host.browser.send(Command::Back { tab: 1 });
    check(&mut host, "about:test#top", 1);
    host.browser.send(Command::Forward { tab: 1 });
    check(&mut host, "about:test#t%61rget", 1);
    host.browser.send(Command::Navigate { tab: 1, url: "about:test#top".into() });
    check(&mut host, "about:test#top", 1);
    assert_eq!(host.eval(1, "document.URL = 'other'; document.URL").unwrap(), "about:test#top");
    click(&host);
    check(&mut host, "about:test#t%61rget", 2);
}

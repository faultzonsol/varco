//! The native backend through the same command, event and frame boundary as the view.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use varco_engine::native::{Browser, DEMO_URL, demo};
use varco_engine::{Command, Element, Event, Frame, Incoming, LoadState, MouseAction, MouseButton, Picture, TILE, TabId};

struct Host {
    browser: Browser,
    events: mpsc::Receiver<Incoming>,
}

impl Host {
    fn new(resolve: impl Fn(&str) -> Option<String> + Send + 'static) -> Self {
        let (sender, events) = mpsc::channel();
        let browser = Browser::start(resolve, move |event| { let _ = sender.send(event); }).unwrap();
        let host = Self { browser, events };
        host.expect(Event::Ready);
        host
    }

    fn with_loader(load: impl Fn(&str) -> Result<(String, String), String> + Send + Sync + 'static) -> Self {
        let (sender, events) = mpsc::channel();
        let browser = Browser::start_with_loader(demo, load, move |event| { let _ = sender.send(event); }).unwrap();
        let host = Self { browser, events };
        host.expect(Event::Ready);
        host
    }

    fn next(&self) -> Incoming {
        self.events.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn expect(&self, event: Event) {
        assert_eq!(self.next(), Incoming::Event(event));
    }

    fn frame(&self, tab: TabId, picture: &mut Picture) -> Frame {
        let Incoming::Frame(frame) = self.next() else { panic!("expected a frame") };
        assert_eq!(frame.tab, tab);
        assert!(frame.moving.is_none());
        for tile in &frame.tiles {
            assert_eq!(tile.x % TILE, 0);
            assert_eq!(tile.y % TILE, 0);
            assert_eq!(tile.width, TILE.min(frame.width - tile.x));
            assert_eq!(tile.height, TILE.min(frame.height - tile.y));
            assert_eq!(tile.bgra.len(), (tile.width * tile.height * 4) as usize);
        }
        picture.update(&frame);
        frame
    }

    fn loaded(&self, tab: TabId, title: &str) {
        self.visit(tab, DEMO_URL, title, false, false);
    }

    fn visit(&self, tab: TabId, url: &str, title: &str, back: bool, forward: bool) {
        self.expect(Event::Load { tab, state: LoadState::Started });
        self.arrived(tab, url, title, back, forward);
    }

    fn arrived(&self, tab: TabId, url: &str, title: &str, back: bool, forward: bool) {
        self.expect(Event::Url { tab, url: url.into() });
        self.expect(Event::Title { tab, title: Some(title.into()) });
        self.expect(Event::History { tab, back, forward });
        self.expect(Event::Load { tab, state: LoadState::Complete });
    }

    fn rejected(&self, tab: TabId, url: &str) {
        self.expect(Event::Load { tab, state: LoadState::Started });
        assert!(matches!(self.next(), Incoming::Event(Event::Failed { tab: id, url: failed, .. }) if id == tab && failed == url));
        self.expect(Event::History { tab, back: true, forward: false });
        self.expect(Event::Load { tab, state: LoadState::Complete });
    }

    fn mouse(&self, tab: TabId, action: MouseAction, button: MouseButton, x: f32, y: f32) {
        self.browser.send(Command::Mouse { tab, action, button, x, y, at: None });
    }

    fn click(&self, tab: TabId, x: f32, y: f32) {
        self.mouse(tab, MouseAction::Down, MouseButton::Left, x, y);
        self.mouse(tab, MouseAction::Up, MouseButton::Left, x, y);
    }

    fn show(&self, tab: TabId) -> Picture {
        let mut picture = Picture::default();
        self.frame(tab, &mut picture);
        self.browser.send(Command::FrameShown { tab });
        picture
    }

    fn inspect(&self, tab: TabId, x: f32, y: f32) -> Element {
        self.browser.send(Command::Inspect { tab, x, y, pick: true });
        let Incoming::Event(Event::Inspected { tab: id, pick: true, element: Some(element) }) = self.next()
            else { panic!("expected a box") };
        assert_eq!(id, tab);
        element
    }
}

fn open(tab: TabId, width: u32, height: u32, scale: f32) -> Command {
    Command::Open { tab, width, height, scale, private: false, url: DEMO_URL.into() }
}

fn pixel(picture: &Picture, x: u32, y: u32) -> &[u8] {
    let at = ((y * picture.width + x) * 4) as usize;
    &picture.bgra[at..at + 4]
}

#[test]
fn the_same_css_box_crosses_a_tile_at_both_scales() {
    let host = Host::new(|_| Some(r#"
        <title>Tea &amp; coffee</title>
        <style>
            body { padding: 8px; background: #102030 }
            #panel { background: #ff8000; width: 252px; height: 251px }
            .panel { background: #111111 }
            section { background: #222222 }
        </style>
        <section id=panel class=panel></section>
        <div style="background:#0077ff;height:10px"></div>"#.to_string()));
    for scale in [1, 2] {
        let mut picture = Picture::default();
        let w = 269 * scale;
        host.browser.send(open(scale, w, w, scale as f32));
        host.loaded(scale, "Tea & coffee");
        let frame = host.frame(scale, &mut picture);
        assert_eq!(frame.tiles.len(), (w.div_ceil(TILE).pow(2)) as usize);
        let bounds = host.inspect(scale, 9.0, 9.0);
        assert_eq!(bounds.label, "section#panel");
        assert_eq!((bounds.x, bounds.y, bounds.width, bounds.height), (8.0, 8.0, 252.0, 251.0));
        assert_eq!(pixel(&picture, 8 * scale - 1, 8 * scale), [48, 32, 16, 255]);
        assert_eq!(pixel(&picture, 8 * scale, 8 * scale), [0, 128, 255, 255]);
        assert_eq!(pixel(&picture, 260 * scale - 1, 259 * scale - 1), [0, 128, 255, 255]);
        assert_eq!(pixel(&picture, 260 * scale, 259 * scale - 1), [48, 32, 16, 255]);
        assert_eq!(pixel(&picture, 10 * scale, 259 * scale), [255, 119, 0, 255]);
    }
}

#[test]
fn reloading_a_trusted_document_changes_title_text_and_geometry() {
    let source = Arc::new(Mutex::new("One".to_owned()));
    let edit = source.clone();
    let host = Host::new(move |_| {
        let title = source.lock().unwrap();
        Some(format!("<title>{title}</title><body style='color:#ff0000'><p>{title}</p>"))
    });
    let mut picture = Picture::default();
    host.browser.send(open(1, 160, 300, 1.0));
    host.loaded(1, "One");
    host.frame(1, &mut picture);
    let first = host.inspect(1, 1.0, 1.0);
    assert_eq!(first.tag, "p");
    assert!(picture.bgra.as_chunks::<4>().0.iter().any(|p| p[2] == 255 && p[0] < 128 && p[0] == p[1]));
    let before = picture.bgra.clone();

    let longer = "One two three four five six seven";
    *edit.lock().unwrap() = longer.to_owned();
    host.browser.send(Command::Reload { tab: 1 });
    host.loaded(1, longer);
    host.browser.send(Command::FrameShown { tab: 1 });
    let next = host.frame(1, &mut picture);
    assert_eq!(next.tiles.len(), 1);
    assert_ne!(before, picture.bgra);
    let wrapped = host.inspect(1, 1.0, 1.0);
    assert!(wrapped.height > first.height);
    host.browser.send(Command::FrameShown { tab: 1 });
    host.browser.send(Command::Resize { tab: 1, width: 480, height: 300, scale: 1.0 });
    assert_eq!(host.frame(1, &mut picture).tiles.len(), 4);
    let wider = host.inspect(1, 1.0, 1.0);
    assert_eq!((wider.width, wider.height), (480.0, first.height));
}

#[test]
fn only_visible_tabs_paint_and_each_waits_for_its_own_acknowledgement() {
    let host = Host::new(demo);
    let mut picture = Picture::default();
    host.browser.send(open(1, 300, 200, 1.0));
    host.loaded(1, "Varco Engine");
    host.frame(1, &mut picture);
    host.browser.send(Command::Resize { tab: 1, width: 430, height: 200, scale: 1.0 });
    host.browser.send(open(2, 360, 240, 1.0));
    host.loaded(2, "Varco Engine");
    host.frame(2, &mut Picture::default());
    host.browser.send(Command::Show { tab: 1, shown: false });
    host.browser.send(Command::FrameShown { tab: 1 });
    host.browser.send(Command::Resize { tab: 1, width: 600, height: 250, scale: 1.0 });
    host.browser.send(Command::Show { tab: 1, shown: true });
    host.frame(1, &mut picture);
    assert_eq!((picture.width, picture.height), (600, 250));
    assert_eq!(pixel(&picture, 64, 64), [195, 226, 135, 255]);
    host.browser.send(Command::Wheel { tab: 1, dx: 0.0, dy: -40.0, x: 10.0, y: 10.0 });
    host.browser.send(Command::FrameShown { tab: 1 });
    host.frame(1, &mut picture);
    assert_eq!(pixel(&picture, 64, 24), [195, 226, 135, 255]);
    assert_eq!(host.inspect(1, 64.0, 24.0).label, "div#mark");
    host.browser.send(Command::Close { tab: 1 });
    host.browser.send(Command::FrameShown { tab: 1 });
    host.browser.send(Command::Reload { tab: 1 });
    drop(host.browser);
    assert_eq!(host.events.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
}

#[test]
fn the_demo_rejects_addresses_outside_its_documents() {
    let host = Host::new(demo);
    host.browser.send(open(1, 100, 100, 1.0));
    host.loaded(1, "Varco Engine");
    host.frame(1, &mut Picture::default());
    host.browser.send(Command::FrameShown { tab: 1 });
    for url in ["https://example.org/", "file:///tmp/document.html", "data:text/html,test"] {
        host.browser.send(Command::Navigate { tab: 1, url: url.into() });
        host.rejected(1, url);
    }
}

#[test]
fn visiting_the_same_content_at_a_new_address_replaces_the_old_frame() {
    let host = Host::new(|_| Some("<title>Document</title><div style='height:50px;background:#102030'></div>".into()));
    let mut picture = Picture::default();
    host.browser.send(open(1, 200, 200, 1.0));
    host.loaded(1, "Document");
    host.frame(1, &mut picture);
    host.browser.send(Command::FrameShown { tab: 1 });
    let url = "about:second".to_owned();
    host.browser.send(Command::Navigate { tab: 1, url: url.clone() });
    host.visit(1, &url, "Document", true, false);
    assert_eq!(host.frame(1, &mut picture).tiles.len(), 1);
    host.browser.send(Command::FrameShown { tab: 1 });
    host.browser.send(Command::Zoom { tab: 1, factor: 2.0 });
    host.frame(1, &mut picture);
    assert_eq!(pixel(&picture, 1, 99), [48, 32, 16, 255]);
    assert_eq!(pixel(&picture, 1, 100), [255; 4]);
}

#[test]
fn the_two_preview_pages_link_to_each_other_and_keep_history_per_tab() {
    let host = Host::new(demo);
    for tab in [1, 2] {
        host.browser.send(open(tab, 660, 480, 1.0));
        host.loaded(tab, "Varco Engine");
        assert_eq!(pixel(&host.show(tab), 65, 195), [195, 226, 135, 255]);
    }
    host.mouse(1, MouseAction::Move, MouseButton::Left, 115.0, 215.0);
    host.expect(Event::Cursor { tab: 1, cursor: "pointer".into() });
    host.expect(Event::Hover { tab: 1, url: Some("about:layout".into()) });
    host.click(1, 115.0, 215.0);
    host.expect(Event::Cursor { tab: 1, cursor: "default".into() });
    host.expect(Event::Hover { tab: 1, url: None });
    host.visit(1, "about:layout", "Inside the page", true, false);
    assert_eq!(pixel(&host.show(1), 65, 195), [143, 209, 255, 255]);

    host.browser.send(Command::Back { tab: 2 });
    host.browser.send(Command::Reload { tab: 2 });
    host.loaded(2, "Varco Engine");
    host.browser.send(Command::Back { tab: 1 });
    host.visit(1, DEMO_URL, "Varco Engine", false, true);
    host.show(1);
    host.browser.send(Command::Forward { tab: 1 });
    host.visit(1, "about:layout", "Inside the page", true, false);
    host.show(1);
    host.click(1, 115.0, 215.0);
    host.visit(1, DEMO_URL, "Varco Engine", true, false);
    host.show(1);

    // Skip two steps to the start, then branch to a new address.
    host.browser.send(Command::Go { tab: 1, delta: i32::MIN });
    host.visit(1, DEMO_URL, "Varco Engine", false, true);
    host.show(1);
    host.browser.send(Command::Go { tab: 1, delta: 0 });
    host.visit(1, DEMO_URL, "Varco Engine", false, true);
    host.browser.send(Command::Navigate { tab: 1, url: "about:missing".into() });
    host.rejected(1, "about:missing");
    host.browser.send(Command::Back { tab: 1 });
    host.visit(1, DEMO_URL, "Varco Engine", false, true);
    host.show(1);
    host.click(1, 115.0, 215.0);
    host.visit(1, "about:layout", "Inside the page", true, false);
    host.show(1);
    host.browser.send(Command::Go { tab: 1, delta: i32::MAX });
    assert_eq!(host.inspect(1, 65.0, 195.0).tag, "a");
}

#[test]
fn nested_links_follow_the_scrolled_resized_and_zoomed_boxes() {
    let host = Host::new(|url| match url {
        DEMO_URL => Some("<title>Scrolled</title><body style='padding:10px'><div style='height:120px'></div>
            <a href='about:next' style='padding:4px;background:#336699'><span style='height:32px'>Next</span></a>
            <div style='height:300px'></div>".into()),
        "about:next" => Some("<title>Next</title>".into()),
        _ => None,
    });
    host.browser.send(open(1, 640, 480, 1.0));
    host.visit(1, DEMO_URL, "Scrolled", false, false);
    host.show(1);

    host.browser.send(Command::Resize { tab: 1, width: 300, height: 300, scale: 1.5 });
    host.show(1);
    host.browser.send(Command::Zoom { tab: 1, factor: 2.0 });
    host.show(1);
    host.browser.send(Command::Wheel { tab: 1, dx: 0.0, dy: -300.0, x: 120.0, y: 120.0 });
    let scrolled = host.show(1);
    // The link is 10..90 by 30..70 in CSS pixels. Device coordinates are triple.
    assert_eq!(pixel(&scrolled, 31, 91), [153, 102, 51, 255]);
    assert_eq!(host.inspect(1, 40.0, 50.0).tag, "span");
    for (x, y) in [(29.0, 135.0), (270.0, 135.0), (100.0, 89.0), (100.0, 210.0)] {
        host.click(1, x, y);
    }
    host.click(1, 120.0, 150.0);
    host.visit(1, "about:next", "Next", true, false);
    host.show(1);
    host.browser.send(Command::Back { tab: 1 });
    host.visit(1, DEMO_URL, "Scrolled", false, true);
    assert_eq!(host.show(1).bgra, scrolled.bgra);
}

#[test]
fn only_a_left_click_on_the_same_anchor_can_request_a_document() {
    use MouseAction::{Down, Up};
    use MouseButton::{Left, Right};
    let host = Host::new(|url| (url == DEMO_URL).then(|| "<title>Links</title>
        <style>a{height:30px}</style>
        <a href='file:///missing'>One</a><a href='file:///missing'>Two</a>
        <a href='https://example.org'>Three</a><a>Four</a>".into()));
    host.browser.send(open(1, 200, 200, 1.0));
    host.loaded(1, "Links");
    host.show(1);
    host.mouse(1, Up, Left, 5.0, 5.0);
    host.mouse(1, Down, Right, 5.0, 5.0);
    host.mouse(1, Up, Right, 5.0, 5.0);
    host.mouse(1, Down, Left, 5.0, 5.0);
    host.mouse(1, Up, Left, 5.0, 35.0);
    host.mouse(1, Down, Left, 5.0, 5.0);
    host.browser.send(Command::MouseLeave { tab: 1 });
    host.mouse(1, Up, Left, 5.0, 5.0);
    host.click(1, 5.0, 95.0);
    assert_eq!(host.inspect(1, 5.0, 95.0).tag, "a");
    host.click(1, 5.0, 5.0);
    host.rejected(1, "file:///missing");
    host.browser.send(Command::Back { tab: 1 });
    host.visit(1, DEMO_URL, "Links", false, true);
    host.show(1);
    host.click(1, 5.0, 65.0);
    host.rejected(1, "https://example.org");
}

#[test]
fn the_host_loader_resolves_redirects_and_reports_errors_in_the_same_history() {
    let (asked, requests) = mpsc::channel();
    let host = Host::with_loader(move |url| {
        asked.send(url.to_owned()).unwrap();
        match url {
            "host:start" | "host:final" => Ok(("host:final".into(),
                "<title>Reader</title><a href='host:missing' style='height:50px'>More</a>".into())),
            _ => Err("The host could not open this document.".into()),
        }
    });
    let tab = 1;
    host.browser.send(open(tab, 400, 200, 1.0));
    host.loaded(tab, "Varco Engine");
    host.show(tab);
    host.browser.send(Command::Navigate { tab, url: "host:start".into() });
    host.visit(tab, "host:final", "Reader", true, false);
    host.show(tab);
    host.click(tab, 5.0, 5.0);
    host.expect(Event::Load { tab, state: LoadState::Started });
    host.expect(Event::Failed { tab, url: "host:missing".into(), reason: "The host could not open this document.".into() });
    host.expect(Event::History { tab, back: true, forward: false });
    host.expect(Event::Load { tab, state: LoadState::Complete });
    host.browser.send(Command::Back { tab });
    host.visit(tab, "host:final", "Reader", true, true);
    host.show(tab);
    host.browser.send(Command::Back { tab });
    host.visit(tab, DEMO_URL, "Varco Engine", false, true);
    host.show(tab);
    host.browser.send(Command::Forward { tab });
    host.visit(tab, "host:final", "Reader", true, true);
    host.show(tab);
    host.browser.send(Command::Reload { tab });
    host.visit(tab, "host:final", "Reader", true, true);
    assert_eq!(requests.try_iter().collect::<Vec<_>>(), ["host:start", "host:missing", "host:final", "host:final", "host:final"]);
}

fn open_remote(tab: TabId) -> Command {
    Command::Open { tab, width: 250, height: 150, scale: 1.0, private: false, url: format!("host:{tab}") }
}

#[test]
fn slow_documents_do_not_block_layout_or_replace_newer_pages() {
    let (started, jobs) = mpsc::channel();
    let host = Host::with_loader(move |url| {
        let (release, wait) = mpsc::channel();
        started.send((url.to_owned(), release)).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap()
    });
    let next = |tab| {
        let (url, release) = jobs.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(url, format!("host:{tab}"));
        release
    };
    let loading = |tab| host.expect(Event::Load { tab, state: LoadState::Started });

    // Fill the worker pool. All requests are held by the test until released.
    let mut running = Vec::new();
    for tab in 1..=4 {
        host.browser.send(open_remote(tab));
        loading(tab);
        running.push(next(tab));
    }
    host.browser.send(open_remote(5));
    loading(5);
    host.browser.send(Command::Close { tab: 5 });

    // Even with all workers busy, local navigation, layout and stop must work.
    host.browser.send(Command::Navigate { tab: 1, url: DEMO_URL.into() });
    host.visit(1, DEMO_URL, "Varco Engine", true, false);
    host.show(1);
    host.browser.send(Command::Resize { tab: 1, width: 410, height: 260, scale: 1.0 });
    assert_eq!(host.show(1).width, 410);
    host.browser.send(Command::Close { tab: 2 });
    host.browser.send(open_remote(2));
    loading(2);
    host.browser.send(Command::Stop { tab: 3 });
    host.expect(Event::Failed { tab: 3, url: "host:3".into(), reason: "Loading stopped.".into() });
    host.expect(Event::History { tab: 3, back: false, forward: false });
    host.expect(Event::Load { tab: 3, state: LoadState::Complete });
    host.browser.send(Command::Reload { tab: 4 });
    loading(4);
    host.browser.send(Command::Resize { tab: 4, width: 320, height: 190, scale: 1.0 });

    // Release one worker at a time. Its next job can only start once the old
    // response has gone to the layout thread. The queued closed tab is skipped.
    for tab in [6, 7] {
        host.browser.send(open_remote(tab));
        loading(tab);
    }
    let mut fresh = Vec::new();
    for (release, tab) in running.into_iter().zip([2, 4, 6, 7]) {
        release.send(Err("late error".into())).unwrap();
        fresh.push((tab, next(tab)));
    }
    for (tab, release) in fresh {
        let url = format!("host:{tab}");
        release.send(Ok((url.clone(), "<title>Fresh</title>".into()))).unwrap();
        host.arrived(tab, &url, "Fresh", false, false);
        let picture = host.show(tab);
        if tab == 4 {
            assert_eq!((picture.width, picture.height), (320, 190));
        }
    }
}

#[test]
fn dropping_the_browser_disconnects_the_view_without_waiting_for_a_callback() {
    let (started, jobs) = mpsc::channel();
    let host = Host::with_loader(move |_| {
        let (release, wait) = mpsc::channel();
        started.send(release).unwrap();
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        Err("late".into())
    });
    host.browser.send(open_remote(1));
    host.expect(Event::Load { tab: 1, state: LoadState::Started });
    let release = jobs.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(host.browser);
    assert_eq!(host.events.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
    release.send(()).unwrap();
}

const FORM_URL: &str = "https://example.org/docs/form.html";

impl Host {
    fn form(html: impl Into<String>) -> Self {
        let html = format!("<title>Form</title>{}", html.into());
        let host = Host::new(move |url| Some(if url == FORM_URL {
            html.clone()
        } else {
            "<title>Result</title>".into()
        }));
        host.browser.send(Command::Open {
            tab: 1, width: 460, height: 300, scale: 1.0, private: false, url: FORM_URL.into(),
        });
        host.visit(1, FORM_URL, "Form", false, false);
        host
    }

    fn key(&self, key: &str) {
        self.browser.send(Command::Key {
            tab: 1, key: key.into(), code: String::new(), down: true, repeat: false, modifiers: Default::default(),
        });
    }

    fn field(&self) -> (i32, i32, i32, i32) {
        let Incoming::Event(Event::Editing { tab: 1, field: Some(bounds) }) = self.next()
            else { panic!("expected the device coordinates of the active field") };
        bounds
    }
}

#[test]
fn the_focused_field_renders_unicode_edits_and_enter_submits_escaped_get_pairs() {
    let host = Host::form(r#"<form method="get" action="../search?old=query">
        <input type="search" name="q" placeholder="Search">
        <input type="hidden" name="hidden" value="skip">
        <input disabled name="ignore" value="skip">
        <input style="display:none" name="invisible" value="skip">
        <fieldset disabled><input name="also-ignore" value="skip"></fieldset>
        <input type="text" name="part" value="a">
        <button type="submit" name="go" value="yes">Go</button>
    </form>"#);
    let mut picture = host.show(1);
    host.click(1, 15.0, 15.0);
    let first = host.field();
    assert!(first.2 > 15 && first.3 > 15);
    host.frame(1, &mut picture);
    let focus = picture.bgra.clone();
    host.key("à");
    host.browser.send(Command::FrameShown { tab: 1 });
    host.frame(1, &mut picture);
    assert_ne!(picture.bgra, focus);
    // Keep a frame in flight to exercise key repeat and submit before a repaint.
    for key in [" ", "x", "Backspace", "é", "ArrowLeft", "&", "End", "Tab"] {
        host.key(key);
    }
    assert!(host.field().1 > first.1);
    host.browser.send(Command::Compose { tab: 1, text: "preedit".into(), done: false });
    host.browser.send(Command::Compose { tab: 1, text: "日".into(), done: true });
    host.key("Enter");
    host.expect(Event::Editing { tab: 1, field: None });
    host.visit(1, "https://example.org/search?q=%C3%A0+%26%C3%A9&part=a%E6%97%A5&go=yes", "Result", true, false);
    host.browser.send(Command::FrameShown { tab: 1 });
    host.show(1);
}

#[test]
fn tab_and_explicit_submit_only_send_the_clicked_buttons_value() {
    let host = Host::form(r#"<form action="find">
        <input name="q" value="old">
        <button name="button" value="first">First</button>
        <input type="submit" name="button" value="second">
    </form>"#);
    host.show(1);
    host.key("Tab");
    host.field();
    host.show(1);
    host.browser.send(Command::Edit { tab: 1, action: varco_engine::EditAction::SelectAll });
    host.frame(1, &mut Picture::default());
    host.key("n");
    host.browser.send(Command::FrameShown { tab: 1 });
    host.show(1);
    let y = (0..225).step_by(5).find(|y| {
        let element = host.inspect(1, 12.0, *y as f32);
        element.tag == "input" && element.y > 0.0
    }).expect("second submit control");
    host.click(1, 12.0, y as f32 + 3.0);
    host.expect(Event::Editing { tab: 1, field: None });
    host.visit(1, "https://example.org/docs/find?q=n&button=second", "Result", true, false);
}

#[test]
fn unsafe_actions_are_never_downgraded_to_an_ordinary_search() {
    let long = format!("<form action='/query'><input name=q value='{}'>", "è".repeat(350));
    for form in [
        &long,
        "<form method=post action='/post'><input name=q>",
        "<form action='http://example.org/'><input name=q>",
        "<form action='https://name@example.org/'><input name=q>",
        "<form action='/query'><input name=q><input type=password name=pin value=secret>",
        "<form action='/query'><input name=q><button formmethod=post>Post</button>",
        "<form action='/query'><input name=q required>",
    ] {
        let host = Host::form(form);
        host.show(1);
        host.key("Tab");
        host.field();
        host.show(1);
        host.key("Enter");
        assert_eq!(host.inspect(1, 12.0, 12.0).tag, "input");
    }
}

#[test]
fn a_relative_link_shows_and_follows_the_address_of_its_document() {
    let host = Host::form("<a href='../learn?one=1&amp;two=2' style='height:40px'>Learn</a>");
    host.show(1);
    let url = "https://example.org/learn?one=1&two=2";
    host.mouse(1, MouseAction::Move, MouseButton::Left, 5.0, 5.0);
    host.expect(Event::Cursor { tab: 1, cursor: "pointer".into() });
    host.expect(Event::Hover { tab: 1, url: Some(url.into()) });
    host.click(1, 5.0, 5.0);
    host.expect(Event::Cursor { tab: 1, cursor: "default".into() });
    host.expect(Event::Hover { tab: 1, url: None });
    host.visit(1, url, "Result", true, false);
}

#[test]
fn find_wraps_case_sensitive_matches_and_ignores_field_values() {
    let host = Host::form("<div>Caffè verde</div><input value='caffè verde'>
        <div style='height:400px'></div><div>caffè verde</div>");
    let mut picture = host.show(1);
    let initial = picture.bgra.clone();
    let find = |forward, again, match_case, current, total| {
        host.browser.send(Command::Find { tab: 1, text: "caffè verde".into(), forward, again, match_case });
        host.expect(Event::Found { tab: 1, current, total });
    };
    find(true, false, false, 1, 2);
    host.frame(1, &mut picture);
    assert_ne!(picture.bgra, initial);
    assert!(picture.bgra.as_chunks::<4>().0.contains(&[104, 221, 255, 255]));
    host.browser.send(Command::FrameShown { tab: 1 });
    find(true, true, false, 2, 2);
    host.frame(1, &mut picture);
    assert!(picture.bgra.as_chunks::<{ 460 * 4 }>().0.iter().skip(240).any(|line| line.as_chunks::<4>().0.contains(&[104, 221, 255, 255])));
    find(true, true, false, 1, 2);
    find(false, true, false, 2, 2);
    find(true, false, true, 1, 1);
    host.browser.send(Command::Find { tab: 1, text: String::new(), forward: true, again: false, match_case: false });
    host.expect(Event::Found { tab: 1, current: 0, total: 0 });
}

impl Host {
    fn fragment(&self, url: &str, back: bool, forward: bool) {
        self.expect(Event::Url { tab: 1, url: url.into() });
        self.expect(Event::History { tab: 1, back, forward });
        self.show(1);
    }

    fn address(&self, url: &str, expected: &str) {
        self.browser.send(Command::Navigate { tab: 1, url: url.into() });
        self.expect(Event::Url { tab: 1, url: expected.into() });
        self.expect(Event::History { tab: 1, back: true, forward: false });
        self.expect(Event::Load { tab: 1, state: LoadState::Complete });
        self.show(1);
    }
}

#[test]
fn fragment_click_and_history_keep_independent_scroll_offsets_without_fetching() {
    const BASE: &str = "https://example.org/guide?mode=one";
    const TARGET: &str = "https://example.org/guide?mode=one#caff%C3%A8+latte";
    let (asked, requests) = mpsc::channel();
    let host = Host::with_loader(move |url| {
        asked.send(url.to_owned()).unwrap();
        Ok((url.to_owned(), "<title>Guide</title>
            <a href='#caff%C3%A8+latte' style='height:32px'>Jump</a>
            <div style='height:128px'></div>
            <div id='caffè+latte' style='height:150px'>Coffee</div>
            <div style='height:240px'></div>".into()))
    });
    let tab = 1;
    host.browser.send(Command::Open { tab, url: BASE.into(), private: false, width: 240, height: 140, scale: 2. });
    host.visit(tab, BASE, "Guide", false, false);
    host.show(tab);
    host.browser.send(Command::Wheel { tab, dx: 0., dy: -20., x: 8., y: 8. });
    host.show(tab);
    assert_eq!(host.inspect(tab, 3., 3.).y, -10.);

    host.click(tab, 8., 8.);
    host.fragment(TARGET, true, false);
    let at = host.inspect(tab, 3., 3.);
    assert_eq!((at.element_id.as_str(), at.y), ("caffè+latte", 0.));
    host.browser.send(Command::Wheel { tab, dx: 0., dy: -30., x: 8., y: 8. });
    host.show(tab);

    host.browser.send(Command::Back { tab });
    host.fragment(BASE, false, true);
    assert_eq!(host.inspect(tab, 3., 3.).y, -10.);
    host.browser.send(Command::Forward { tab });
    host.fragment(TARGET, true, false);
    assert_eq!(host.inspect(tab, 3., 3.).y, -15.);

    // Repeating a jump realigns the target without creating a duplicate visit.
    host.address(TARGET, TARGET);
    assert_eq!(host.inspect(tab, 3., 3.).y, 0.);
    host.browser.send(Command::Back { tab });
    host.fragment(BASE, false, true);
    host.address("#top", &format!("{BASE}#top"));
    assert_eq!(host.inspect(tab, 3., 3.).y, 0.);
    assert_eq!(requests.try_iter().collect::<Vec<_>>(), [BASE]);
}

#[test]
fn initial_fragment_waits_for_layout_and_survives_a_redirect_and_a_different_page() {
    let (asked, requests) = mpsc::channel();
    let host = Host::with_loader(move |url| {
        asked.send(url.to_owned()).unwrap();
        let final_url = if url == "host:start" { "host:guide" } else { url };
        Ok((final_url.into(), "<title>Guide</title><div style='height:200px'></div>
            <a id=empty></a><p id=section style='height:100px'>Section</p>
            <div style='height:200px'></div>".into()))
    });
    let tab = 1;
    host.browser.send(Command::Open { tab, url: "host:start#empty".into(), private: false, width: 0, height: 0, scale: 1. });
    host.visit(tab, "host:guide#empty", "Guide", false, false);
    host.browser.send(Command::Resize { tab, width: 240, height: 140, scale: 1. });
    host.show(tab);
    assert_eq!(host.inspect(tab, 1., 1.).element_id, "section");
    host.browser.send(Command::Wheel { tab, dx: 0., dy: -12., x: 1., y: 1. });
    host.show(tab);

    host.browser.send(Command::Navigate { tab, url: "host:guide?version=2#section".into() });
    host.visit(tab, "host:guide?version=2#section", "Guide", true, false);
    host.show(tab);
    assert_eq!(host.inspect(tab, 1., 1.).y, 0.);
    host.browser.send(Command::Back { tab });
    host.visit(tab, "host:guide#empty", "Guide", false, true);
    host.show(tab);
    assert_eq!(host.inspect(tab, 1., 1.).y, -12.);
    assert_eq!(requests.try_iter().collect::<Vec<_>>(), ["host:start", "host:guide?version=2", "host:guide"]);
}

#[test]
fn local_fragment_links_handle_unknown_names_top_and_an_empty_hash() {
    let host = Host::new(|url| (url == DEMO_URL).then(|| "<title>Local</title>
        <a id=first href='#second' style='height:30px'>Second</a>
        <div style='height:200px'></div>
        <a name=second></a><a id=back href='#' style='height:30px'>Up</a>
        <div style='height:200px'></div>".into()));
    host.browser.send(open(1, 200, 80, 1.));
    host.loaded(1, "Local");
    host.show(1);
    host.click(1, 2., 2.);
    host.fragment("about:varco#second", true, false);
    assert_eq!(host.inspect(1, 1., 1.).element_id, "back");
    host.address("#missing", "about:varco#missing");
    assert_eq!(host.inspect(1, 1., 1.).element_id, "back");
    host.click(1, 2., 2.);
    host.fragment("about:varco#", true, false);
    assert_eq!(host.inspect(1, 1., 1.).element_id, "first");
    host.address("#back", "about:varco#back");
    assert_eq!(host.inspect(1, 1., 1.).element_id, "back");
    host.address("#TOP", "about:varco#TOP");
    assert_eq!(host.inspect(1, 1., 1.).element_id, "first");
}

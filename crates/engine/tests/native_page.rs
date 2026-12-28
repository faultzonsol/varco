//! The native backend through the same command, event and frame boundary as the view.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use varco_engine::native::{Browser, DEMO_URL, demo};
use varco_engine::{Command, Element, Event, Frame, Incoming, LoadState, Picture, TILE, TabId};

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
        self.expect(Event::Load { tab, state: LoadState::Started });
        self.expect(Event::Url { tab, url: DEMO_URL.into() });
        self.expect(Event::Title { tab, title: Some(title.into()) });
        self.expect(Event::Load { tab, state: LoadState::Complete });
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
fn the_demo_rejects_addresses_outside_its_document() {
    let host = Host::new(demo);
    host.browser.send(open(1, 100, 100, 1.0));
    host.loaded(1, "Varco Engine");
    host.frame(1, &mut Picture::default());
    host.browser.send(Command::FrameShown { tab: 1 });
    for url in ["https://example.org/", "file:///tmp/document.html", "data:text/html,test"] {
        host.browser.send(Command::Navigate { tab: 1, url: url.into() });
        host.expect(Event::Load { tab: 1, state: LoadState::Started });
        assert!(matches!(host.next(), Incoming::Event(Event::Failed { tab: 1, url: failed, .. }) if failed == url));
        host.expect(Event::Load { tab: 1, state: LoadState::Complete });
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
    host.expect(Event::Load { tab: 1, state: LoadState::Started });
    host.expect(Event::Url { tab: 1, url });
    host.expect(Event::Title { tab: 1, title: Some("Document".into()) });
    host.expect(Event::Load { tab: 1, state: LoadState::Complete });
    assert_eq!(host.frame(1, &mut picture).tiles.len(), 1);
    host.browser.send(Command::FrameShown { tab: 1 });
    host.browser.send(Command::Zoom { tab: 1, factor: 2.0 });
    host.frame(1, &mut picture);
    assert_eq!(pixel(&picture, 1, 99), [48, 32, 16, 255]);
    assert_eq!(pixel(&picture, 1, 100), [255; 4]);
}

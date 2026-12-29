use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use varco_documents::{
    Kind,
    formats::kind_of,
    pdf::{Book, RenderCache},
};
use varco_player::{self as player, Info, Session};
use varco_ui::{
    controls::{button, tool},
    theme::{self, Palette},
    titlebar,
};

const TITLE: &str = "Varco Viewer";
const LOCAL: &[&str] = &["-protocol_whitelist", "file,pipe"];

type Picture = Arc<RenderImage>;

fn picture(width: u32, height: u32, bytes: Vec<u8>) -> Option<Picture> {
    let pixels = image::RgbaImage::from_raw(width, height, bytes)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

struct Viewer {
    file: PathBuf,
    focus: FocusHandle,
    image: Option<Picture>,
    retired: Vec<Picture>,
    page: usize,
    count: usize,
    pdf: Option<mpsc::Sender<usize>>,
    info: Option<Info>,
    session: Option<Session<Picture>>,
    position: f64,
    volume: Arc<AtomicU32>,
    status: Option<String>,
    original: bool,
    _tick: Option<Task<()>>,
}

impl Viewer {
    fn new(file: PathBuf, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut view = Self {
            file: file.clone(),
            focus,
            image: None,
            retired: vec![],
            page: 0,
            count: 0,
            pdf: None,
            info: None,
            session: None,
            position: 0.,
            volume: Arc::new(1f32.to_bits().into()),
            status: None,
            original: false,
            _tick: None,
        };
        if !file.is_file() {
            view.status = Some("Choose an image, PDF or media file in Files.".into());
            return view;
        }
        match kind_of(&file.to_string_lossy()) {
            Some(Kind::Pdf) => {
                let (send, requests) = mpsc::channel();
                let (results, receive) = async_channel::bounded(1);
                view.pdf = Some(send);
                view.status = Some("Opening PDF…".into());
                std::thread::spawn(move || {
                    let book = std::fs::read(file)
                        .map_err(|e| e.to_string())
                        .and_then(Book::open);
                    let book = match book {
                        Ok(b) => b,
                        Err(e) => {
                            let _ = results.send_blocking(Err(e));
                            return;
                        }
                    };
                    let cache = RenderCache::new();
                    for i in std::iter::once(0).chain(requests) {
                        let page = book
                            .page(&cache, i, 1800)
                            .and_then(|r| picture(r.width, r.height, r.bgra));
                        if results
                            .send_blocking(Ok((i, book.sizes.len(), page)))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                cx.spawn(async move |this, cx| {
                    while let Ok(result) = receive.recv().await {
                        if this
                            .update(cx, |this, cx| {
                                match result {
                                    Err(e) => this.status = Some(e),
                                    Ok((i, count, image)) => {
                                        this.count = count;
                                        this.page = i;
                                        this.status =
                                            image.is_none().then(|| "Cannot draw this page".into());
                                        this.replace(image);
                                    }
                                }
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Some(Kind::Audio | Kind::Video) => {
                view.status = Some("Reading media…".into());
                let job = cx.background_executor().spawn(async move {
                    player::probe_with(
                        Path::new("ffmpeg"),
                        LOCAL,
                        file.to_str().ok_or("Unsupported file name")?,
                    )
                });
                cx.spawn(async move |this, cx| {
                    let info = job.await;
                    let _ = this.update(cx, |this, cx| {
                        match info {
                            Ok(info) => {
                                this.info = Some(info);
                                this.play(0., cx);
                            }
                            Err(e) => this.status = Some(e),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Some(Kind::Image) => {}
            _ => view.status = Some("Unsupported file type".into()),
        }
        view
    }

    fn replace(&mut self, new: Option<Picture>) {
        if let Some(old) = std::mem::replace(&mut self.image, new) {
            self.retired.push(old)
        }
    }

    fn play(&mut self, from: f64, cx: &mut Context<Self>) {
        let Some(info) = self.info else { return };
        self.session = None;
        self.status = None;
        self.position = from.max(0.);
        if info.duration > 0. && self.position >= info.duration {
            self.position = 0.
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, frames) = mpsc::sync_channel(5);
        let file = self.file.to_string_lossy();
        let ffmpeg = Path::new("ffmpeg");
        if info.width > 0 {
            let size = info.decoded(1600);
            if size.1 > 4096 {
                self.status = Some("Unsupported frame size".into());
                return;
            }
            if let Err(e) = player::spawn_video_with(
                ffmpeg,
                LOCAL,
                &file,
                self.position,
                size,
                player::Pixels::Bgra,
                stop.clone(),
                tx,
                move |bytes| picture(size.0, size.1, std::mem::take(bytes)),
            ) {
                self.status = Some(e);
                return;
            }
        }
        let mut played = None;
        if info.audio {
            let gain = self.volume.clone();
            match player::spawn_audio_with(
                ffmpeg,
                LOCAL,
                &file,
                self.position,
                stop.clone(),
                move |samples| {
                    let level = f32::from_bits(gain.load(Ordering::Relaxed));
                    samples.iter_mut().for_each(|s| *s *= level);
                },
            ) {
                Ok(sound) => played = Some(sound),
                Err(e) => {
                    self.status = Some(e);
                    if info.width == 0 {
                        return;
                    }
                }
            }
        }
        self.session = Some(Session {
            stop,
            frames,
            next: None,
            from: self.position,
            started: Instant::now(),
            played,
            ended: false,
        });
        self._tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
                if !this
                    .update(cx, |this, cx| this.advance(cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn advance(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        self.position = session.now();
        let mut picture = None;
        loop {
            if session.next.is_none() {
                match session.frames.try_recv() {
                    Ok(f) => session.next = Some(f),
                    Err(mpsc::TryRecvError::Disconnected) => session.ended = true,
                    Err(_) => {}
                }
            }
            if session.next.as_ref().is_none_or(|f| f.at > self.position) {
                break;
            }
            picture = session.next.take().map(|f| f.image);
        }
        let ended = session.ended
            && session
                .played
                .as_ref()
                .is_none_or(|s| s.drained.load(Ordering::Relaxed));
        if picture.is_some() {
            self.replace(picture)
        }
        if ended {
            self.session = None;
            self.position = 0.;
        }
        cx.notify();
        !ended
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(pdf) = &self.pdf {
            let i = if forward {
                self.page + 1
            } else {
                self.page.saturating_sub(1)
            };
            if i < self.count
                && i != self.page
                && self.status.as_deref() != Some("Loading…")
                && pdf.send(i).is_ok()
            {
                self.status = Some("Loading…".into());
            }
        } else if self.info.is_some() {
            self.play(self.position + if forward { 10. } else { -10. }, cx)
        }
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.info.is_none() {
            self.original = !self.original
        } else if self.session.take().is_none() {
            self.play(self.position, cx)
        }
        cx.notify();
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.retired.drain(..) {
            let _ = w.drop_image(old);
        }
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let muted = self.volume.load(Ordering::Relaxed) == 0;
        let (label, info) = if let Some(media) = self.info {
            (
                if self.session.is_some() {
                    "Pause"
                } else {
                    "Play"
                },
                format!("{:.0} / {:.0} s", self.position, media.duration),
            )
        } else {
            (
                if self.original { "Fit" } else { "Actual size" },
                if self.count > 0 {
                    format!("Page {} of {}", self.page + 1, self.count)
                } else {
                    String::new()
                },
            )
        };
        let picture = if let Some(image) = &self.image {
            Some(img(image.clone()))
        } else if kind_of(&self.file.to_string_lossy()) == Some(Kind::Image) {
            Some(img(self.file.clone()))
        } else {
            None
        };
        div()
            .id("viewer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                    "left" => this.step(false, cx),
                    "right" => this.step(true, cx),
                    "space" => this.toggle(cx),
                    "w" if e.keystroke.modifiers.control => w.remove_window(),
                    _ => {}
                },
            ))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .when(titlebar::visible(w), |el| {
                el.child(titlebar::bar(w, cx, &p, "camera", TITLE, None))
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .p(px(12.))
                    .child(
                        div().flex_1().truncate().child(
                            self.file
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        ),
                    )
                    .child(info)
                    .when(self.info.is_some() || self.count > 1, |el| {
                        el.child(
                            tool(
                                "prev",
                                "chevron-left",
                                "Previous page or back 10 seconds",
                                true,
                                &p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
                        )
                        .child(
                            tool(
                                "next",
                                "chevron-right",
                                "Next page or forward 10 seconds",
                                true,
                                &p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
                        )
                    })
                    .when(self.info.is_some(), |el| {
                        el.child(
                            tool(
                                "mute",
                                if muted { "volume-x" } else { "volume-2" },
                                "Mute or unmute",
                                true,
                                &p,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.volume.store(
                                        if muted { 1f32.to_bits() } else { 0 },
                                        Ordering::Relaxed,
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(self.file.as_os_str().is_empty(), |el| {
                        el.child(button("open", "Open Files", true, &p).on_click(cx.listener(
                            |this, _, w, cx| match std::process::Command::new("varco-files").spawn()
                            {
                                Ok(mut child) => {
                                    std::thread::spawn(move || child.wait());
                                    w.remove_window();
                                }
                                Err(e) => {
                                    this.status = Some(format!("Could not launch Files. {e}"));
                                    cx.notify();
                                }
                            },
                        )))
                    })
                    .when(self.info.is_some() || picture.is_some(), |el| {
                        el.child(
                            button("toggle", label, false, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                        )
                    }),
            )
            .child(
                div()
                    .id("canvas")
                    .flex_1()
                    .min_h_0()
                    .bg(p.card)
                    .overflow_scroll()
                    .when_some(picture, |el, image| {
                        el.child(image.when(!self.original, |im| {
                            im.size_full().object_fit(ObjectFit::Contain)
                        }))
                    })
                    .when(self.info.is_some_and(|i| i.width == 0), |el| {
                        el.child(div().p(px(32.)).child("Audio"))
                    }),
            )
            .when_some(self.status.clone(), |el, s| {
                el.child(div().p(px(12.)).child(s))
            })
            .children(titlebar::resize_handles(w))
    }
}

fn main() {
    let file = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_default();
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-viewer".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(880.), px(624.)),
                cx,
            ))),
            window_min_size: Some(size(px(464.), px(270.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |w, cx| {
            w.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                    .detach();
                Viewer::new(file, w, cx)
            })
        })
        .expect("open viewer");
        cx.activate(true);
    });
}

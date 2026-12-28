//! The smallest GPUI app with a web page in it: `cargo run -p varco-example -- https://servo.org`.

use gpui_kit::*;
use varco_view::{Commands, Incomings, PageEvent, PageView};

/// No folder, so nothing is kept between runs; `ffmpeg` plays the videos.
#[cfg(feature = "servo")]
fn engine(out: Incomings) -> std::io::Result<Commands> {
    let browser = varco_engine::Browser::start(None, Some("ffmpeg".into()), out)?;
    Ok(Box::new(move |command| browser.send(command)))
}

struct Example {
    page: Entity<PageView>,
}

impl Example {
    fn new(url: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = cx.new(|cx| PageView::new(url, window, cx));
        cx.subscribe_in(&page, window, |_, page, event, window, cx| {
            if let PageEvent::Changed = event {
                window.set_window_title(page.read(cx).title().unwrap_or("Example"));
            }
        })
        .detach();
        Example { page }
    }
}

impl Render for Example {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.page.clone())
    }
}

#[cfg(not(any(feature = "servo", feature = "native")))]
compile_error!("Enable the default servo backend or build with --no-default-features --features native");

#[cfg(any(feature = "servo", feature = "native"))]
fn main() -> std::io::Result<()> {
    #[cfg(feature = "servo")]
    let url = {
        varco_engine::page_process();
        std::env::args().nth(1).unwrap_or_else(|| "https://servo.org".to_owned())
    };
    #[cfg(all(feature = "reader", target_os = "linux", not(feature = "servo")))]
    let (url, engine) = {
        varco_engine::reader::page_process();
        let url = std::env::args().nth(1).unwrap_or_else(|| varco_engine::native::DEMO_URL.into());
        let engine = |out: Incomings| -> std::io::Result<Commands> {
            let browser = varco_engine::reader::start(out)?;
            Ok(Box::new(move |command| browser.send(command)))
        };
        (url, engine)
    };
    #[cfg(all(feature = "native", not(feature = "servo"), not(all(feature = "reader", target_os = "linux"))))]
    let (url, engine) = {
        use varco_engine::native::{Browser, DEMO_URL, demo};

        // The host chooses one trusted document. Page addresses never become file names.
        let local = std::env::args_os().nth(1).map(std::fs::read_to_string).transpose()?;
        let engine = move |out: Incomings| -> std::io::Result<Commands> {
            let resolve = move |url: &str| match &local {
                Some(html) if url == DEMO_URL => Some(html.clone()),
                Some(_) => None,
                None => demo(url),
            };
            let browser = Browser::start(resolve, out)?;
            Ok(Box::new(move |command| browser.send(command)))
        };
        (DEMO_URL.to_owned(), engine)
    };
    application().run(move |cx| {
        init(cx);
        varco_view::set_engine(cx, engine);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(WindowOptions::default(), cx, move |window, cx| cx.new(|cx| Example::new(url, window, cx)))
            .expect("a window");
        cx.activate(true);
    });
    Ok(())
}

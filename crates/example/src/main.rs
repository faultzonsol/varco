//! The smallest GPUI app with a web page in it: `cargo run -p varco-example -- https://servo.org`.

use gpui_kit::*;
use varco_view::{Commands, Incomings, PageEvent, PageView};

/// No folder, so nothing is kept between runs; `ffmpeg` plays the videos.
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

fn main() {
    // The pages run in processes of their own, and those are this program.
    varco_engine::page_process();
    let url = std::env::args().nth(1).unwrap_or_else(|| "https://servo.org".to_owned());
    application().run(move |cx| {
        init(cx);
        varco_view::set_engine(cx, engine);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(WindowOptions::default(), cx, move |window, cx| cx.new(|cx| Example::new(url, window, cx)))
            .expect("a window");
        cx.activate(true);
    });
}

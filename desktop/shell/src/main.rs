//! Start in a window of its own on any Linux desktop. In a Varco session the panel shows it:
//! `varco-shell --toggle` asks for that.

#[cfg(target_os = "linux")]
fn main() {
    use gpui_kit::*;
    use varco_shell::start::{Ask, HEIGHT, Session, Start, WIDTH};
    use varco_ui::{theme::Palette, titlebar};

    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_ref().is_some_and(|arg| arg == "--launch") {
        let Some(program) = args.next() else {
            eprintln!("Usage: varco-shell --launch PROGRAM [ARG ...]");
            std::process::exit(2);
        };
        if let Err(error) = varco_shell::apps::launch(&program, args) {
            eprintln!("Could not launch {program:?}: {error}");
            std::process::exit(1);
        }
        return;
    }
    let toggle = mode.is_some_and(|arg| arg == "--toggle");
    if toggle && varco_windows::talk::tell("panel", "start").is_ok() { return }
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-shell".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx))),
            window_min_size: Some(size(px(420.), px(320.))),
            ..titlebar::options("Start")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title("Start");
            let ask = |ask, _: &mut Window, cx: &mut App| if ask == Ask::Close { cx.quit() };
            let start = cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Start::new(Vec::new(), Session::default(), |window| Palette::system(window.appearance()), ask, window, cx)
            });
            cx.new(|_| Framed(start))
        }).expect("open Start");
        cx.activate(true);
    });

    struct Framed(Entity<Start>);

    impl Render for Framed {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = Palette::system(window.appearance());
            let bar = titlebar::visible(window).then(|| titlebar::titled(window, cx, &p, "Start", None, |_, window, _| window.remove_window()));
            div().size_full().flex().flex_col().bg(p.page).children(bar).child(div().flex_1().min_h_0().flex().flex_col().child(self.0.clone()))
                .children(titlebar::frame(window, cx, &p))
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Varco Desktop needs Linux.");
}

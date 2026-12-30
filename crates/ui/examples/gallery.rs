//! Every shared control in one window, to look at after a change:
//! `VARCO_APPEARANCE=dark cargo run -p varco-ui --example gallery`

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::*;
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

struct Gallery {
    text: Entity<InputState>,
    page: usize,
    look: usize,
    volume: f32,
    on: bool,
    preview: bool,
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let this = cx.entity();
        let pages = ["house", "palette", "bell"].into_iter().zip(["Home", "Appearance", "Notifications"]).enumerate().map(|(i, (glyph, name))| {
            side_row(("page", i), glyph, name, self.page == i, &p).on_click(cx.listener(move |this, _, _, cx| { this.page = i; cx.notify(); }))
        }).collect::<Vec<_>>();
        let look = segmented("look", &[("sun", "Light"), ("moon", "Dark"), ("contrast", "Automatic")], self.look, &p, {
            let this = this.clone();
            move |i, _, cx| this.update(cx, |this, cx| { this.look = i; cx.notify(); })
        });
        let volume = slider("volume", "Volume", self.volume, &p, move |v, _, cx| this.update(cx, |this, cx| { this.volume = v; cx.notify(); }));
        let on = switch("switch", "Sounds", self.on, &p).on_click(cx.listener(|this, _, _, cx| { this.on = !this.on; cx.notify(); }));
        let body = div().flex_1().min_w_0().flex().flex_col().gap(px(size::PAD)).p(px(22.0))
            .child(div().text_size(px(size::PAGE)).font_weight(FontWeight::SEMIBOLD).child("Appearance"))
            .child(card([
                setting("palette", "Colours", "Of every window and of the panel", look, &p),
                setting("volume-2", "Volume", "", div().flex().w(px(220.0)).child(volume), &p),
                setting("bell", "Sounds", "A short one when a message arrives", on, &p),
            ], &p))
            .child(banner(Tone::Warning, "The battery is at 12%.", &p))
            .child(div().flex().items_center().gap(px(size::GAP))
                .child(div().flex_1().child(field(&self.text, Some("search"), false, &p)))
                .child(button("no", "Cancel", false, &p)).child(button("yes", "Save", true, &p)).child(danger("bin", "Delete", &p)))
            .child(div().flex().items_center().gap(px(size::GAP))
                .child(tool("back", "arrow-left", "Back", true, &p)).child(tool("next", "arrow-right", "Forward", false, &p))
                .child(tool_on("eye", "eye", "Preview", self.preview, &p).on_click(cx.listener(|this, _, _, cx| { this.preview = !this.preview; cx.notify(); })))
                .child(small("x", "x", "Close", &p)).child(count(3, &p)).child(key("Ctrl+K", &p)).child(heading("A section", &p))
                .child(spinner("busy", 16.0, p.muted))
                .children(["varco", "varco-files", "varco-mail", "varco-chat", "varco-notepad", "varco-viewer", "varco-terminal", "varco-monitor", "varco-settings", "other"].map(|app| app_icon(app, 26.0))))
            .child(div().flex().flex_1().min_h_0().gap(px(size::PAD))
                .child(panel(&p).p(px(5.0)).w(px(220.0))
                    .child(menu_row("open", Some("folder-open"), "Open", "Enter", &p)).child(menu_row("copy", Some("copy"), "Copy", "Ctrl+C", &p))
                    .child(rule(&p)).child(menu_row("del", Some("trash"), "Delete", "Del", &p)))
                .child(div().flex_1().child(empty("inbox", "No messages", "What you receive appears here.", &p))));
        div().size_full().flex().flex_col().font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).bg(p.page).text_color(p.text)
            .when(titlebar::visible(window), |el| el.child(titlebar::bar(window, cx, &p, "layout-grid", "Controls", None)))
            .child(div().flex().flex_1().min_h_0().child(side(&p).children(pages)).child(body))
            .children(titlebar::resize_handles(window))
    }
}

fn main() {
    varco_ui::run(|cx| {
        let bounds = Bounds::centered(None, size(px(880.0), px(660.0)), cx);
        let options = WindowOptions { app_id: Some("varco-gallery".into()), window_bounds: Some(WindowBounds::Windowed(bounds)), ..titlebar::options("Controls") };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            let text = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            cx.new(|_| Gallery { text, page: 1, look: 0, volume: 0.6, on: true, preview: true })
        }).expect("open the gallery");
    });
}

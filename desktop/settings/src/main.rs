//! Settings are saved in the guest home and picked up by the running panel.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::{self as config, Preferences};
use varco_ui::{controls::{button, icon}, theme::{self, Palette}, titlebar};

const TITLE: &str = "Varco Settings";

struct Settings {
    prefs: Preferences,
    error: Option<String>,
}

impl Settings {
    fn new() -> Self {
        match config::path().and_then(|path| Preferences::load(&path)) {
            Ok(prefs) => Self { prefs, error: None },
            Err(e) => Self { prefs: Preferences::default(), error: Some(e.to_string()) },
        }
    }

    fn set(&mut self, prefs: Preferences, cx: &mut Context<Self>) {
        match config::path().and_then(|path| prefs.save(&path)) {
            Ok(()) => {
                self.prefs = prefs;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let prefs = self.prefs;
        let rows = [
            ("monitor", "Background", ["Arches", "Solid"], prefs.plain_background, Preferences { plain_background: !prefs.plain_background, ..prefs }),
            ("palette", "Panel style", ["Midnight", "Light"], prefs.light, Preferences { light: !prefs.light, ..prefs }),
            ("panel-top", "Panel position", ["Top", "Bottom"], prefs.bottom, Preferences { bottom: !prefs.bottom, ..prefs }),
            ("history", "Clock", ["24 hours", "12 hours"], prefs.twelve_hour, Preferences { twelve_hour: !prefs.twelve_hour, ..prefs }),
            ("eye-off", "Seconds", ["Hide", "Show"], prefs.seconds, Preferences { seconds: !prefs.seconds, ..prefs }),
            ("bell", "Notifications", ["Show", "Mute"], prefs.quiet, Preferences { quiet: !prefs.quiet, ..prefs }),
        ];
        let card = div().flex_none().flex().flex_col().rounded(px(14.)).bg(p.card).border_1().border_color(p.line)
            .children(rows.into_iter().enumerate().map(|(i, (glyph, name, labels, selected, next))| {
                div().flex().items_center().h(px(56.)).px(px(14.)).gap(px(8.))
                    .child(icon(glyph, 18., p.muted))
                    .child(div().flex_1().child(name))
                    .children(labels.into_iter().enumerate().map(|(j, label)| {
                        let active = j == usize::from(selected);
                        button(("choice", i * 2 + j), label, active, &p).w(px(90.)).px(px(4.))
                            .on_click(cx.listener(move |this, _, _, cx| if !active { this.set(next, cx); }))
                    }))
            }));
        let body = div().flex_1().min_h_0().flex().flex_col().p(px(20.)).gap(px(14.))
            .child(div().id("options").flex_1().min_h_0().overflow_y_scroll().child(card))
            .child(div().flex_none().flex().items_center().gap(px(8.))
                .child(div().flex_1().text_size(px(12.)).text_color(if self.error.is_some() {p.danger} else {p.muted})
                    .child(self.error.clone().unwrap_or_else(|| "Changes apply to Varco Panel automatically.".into())))
                .child(button("reset", "Reset defaults", false, &p)
                    .on_click(cx.listener(|this, _, _, cx| this.set(Preferences::default(), cx)))));
        div().size_full().flex().flex_col().font_family(varco_ui::assets::FONT).text_size(px(14.))
            .bg(p.page).text_color(p.text)
            .when(titlebar::visible(window), |el| el.child(titlebar::bar(window, cx, &p, "settings", TITLE, None)))
            .child(body)
            .children(titlebar::resize_handles(window))
    }
}

fn main() {
    varco_ui::run(|cx| {
        let bounds = Bounds::centered(None, size(px(540.), px(524.)), cx);
        let options = WindowOptions {
            app_id: Some("varco-settings".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(420.), px(280.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Settings::new()
            })
        }).expect("open desktop settings");
        cx.activate(true);
    });
}

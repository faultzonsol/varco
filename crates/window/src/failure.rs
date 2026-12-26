//! What is shown in the place of a page that is not there.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::Failure;

use crate::shell::{Shell, failure_words};
use crate::ui::{button, icon};

impl Shell {
    pub fn render_failure(&mut self, failure: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (name, title, why) = failure_words(failure);
        let certificate = matches!(failure, Failure::Certificate { .. });
        let words = match failure {
            Failure::Load { .. } => "Check the address and the connection, then try again.",
            Failure::Certificate { .. } => {
                "The site could not prove that it is the one you asked for. Someone may be between you and it, to read what you send. It is safer to go back."
            }
            Failure::Crashed(_) => "The other tabs are not touched. Load it again to go on.",
            Failure::Engine(_) => "Your tabs are kept: close the browser and open it again.",
        };
        let color = if certificate { p.danger } else { p.accent };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(60.0))
            .bg(p.page)
            .child(
                div()
                    .w(px(460.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(52.0))
                            .mb(px(6.0))
                            .rounded(px(15.0))
                            .bg(color.opacity(0.13))
                            .child(icon(name, 25.0, color)),
                    )
                    .child(div().text_size(px(21.0)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(14.0)).line_height(px(21.0)).text_color(p.muted).child(words))
                    .when(!why.is_empty(), |el| el.child(div().text_size(px(12.5)).text_color(p.faint).child(why)))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .pt(px(10.0))
                            .when(certificate, |el| {
                                el.child(button("back-safe", "Go back", true, &p).on_click(cx.listener(|this, _, window, cx| {
                                    match this.page().filter(|page| page.read(cx).can_go_back()) {
                                        Some(page) => page.update(cx, |page, cx| page.back(cx)),
                                        None => this.go("", window, cx),
                                    }
                                })))
                                .child(button("go-on", "Go on, it’s not safe", false, &p).on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(page) = this.page() {
                                        page.update(cx, |page, cx| page.trust(cx));
                                    }
                                })))
                            })
                            .when(!certificate && !matches!(failure, Failure::Engine(_)), |el| {
                                el.child(button("again", "Try again", true, &p).on_click(cx.listener(|this, _, _, cx| this.reload(cx))))
                            }),
                    ),
            )
            .into_any_element()
    }
}

//! What is shown in the place of a page that is not there.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::Failure;

use crate::shell::Shell;
use crate::ui::{button, icon};
use crate::{address, brand};

impl Shell {
    pub fn render_failure(&mut self, failure: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (name, title, words, why) = match failure {
            Failure::Load { url, reason } => (
                "wifi-off",
                format!("Can’t reach {}", address::host(url)),
                if reason.is_empty() { "Check the address for typos and make sure you’re connected to the internet.".to_owned() } else { reason.clone() },
                "",
            ),
            Failure::Certificate { host, reason, .. } => (
                "shield-alert",
                "Your connection isn’t private".to_owned(),
                format!("This site couldn’t prove that it is {host}. Someone could be trying to steal your information, such as passwords, messages, or card numbers."),
                reason.as_str(),
            ),
            Failure::Crashed(_) => ("circle-alert", "This page crashed".to_owned(), "Your other tabs aren’t affected.".to_owned(), ""),
            Failure::Engine(reason) => {
                ("circle-alert", "The browser engine stopped".to_owned(), format!("Your tabs are saved. Quit {} and open it again to continue.", brand::NAME), reason.as_str())
            }
        };
        let certificate = matches!(failure, Failure::Certificate { .. });
        let details = certificate.then(|| self.details == Some(self.tab().id));
        let color = if certificate { p.danger } else { p.accent };
        let reason = (!why.is_empty()).then(|| div().text_size(px(12.5)).line_height(px(19.0)).text_color(p.muted).child(why.to_owned()));
        let first = match failure {
            Failure::Certificate { .. } => Some(button("back-safe", "Go back", true, &p).on_click(cx.listener(|this, _, window, cx| {
                match this.page().filter(|page| page.read(cx).can_go_back()) {
                    Some(page) => page.update(cx, |page, cx| page.back(cx)),
                    None => this.go("", window, cx),
                }
            }))),
            Failure::Crashed(_) => Some(button("again", "Reload", true, &p).on_click(cx.listener(|this, _, _, cx| this.reload(cx)))),
            Failure::Load { .. } => Some(button("again", "Try again", true, &p).on_click(cx.listener(|this, _, _, cx| this.reload(cx)))),
            Failure::Engine(_) => None,
        };
        div()
            .id("failure")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(500.0))
                    .px(px(20.0))
                    .my_auto()
                    .pt(px(24.0))
                    .pb(px(84.0))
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
                    .when(!certificate, |el| el.children(reason))
                    .child(div().flex().gap(px(8.0)).pt(px(10.0)).children(first).when_some(details, |el, open| {
                        el.child(button("details", if open { "Hide details" } else { "Details" }, false, &p).on_click(cx.listener(move |this, _, _, cx| {
                            this.details = (!open).then(|| this.tab().id);
                            cx.notify();
                        })))
                    }))
                    .when(details == Some(true), |el| el.children(self.render_certificate_details(failure, cx))),
            )
            .into_any_element()
    }

    /// Why the certificate is not good, and the way on for who knows what they do.
    fn render_certificate_details(&self, failure: &Failure, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let Failure::Certificate { host, reason, fatal, .. } = failure else { return None };
        let line = |text: String| div().text_size(px(13.0)).line_height(px(20.0)).text_color(p.muted).child(text);
        Some(
            div()
                .mt(px(8.0))
                .pt(px(16.0))
                .border_t_1()
                .border_color(p.line)
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.0))
                .when(!reason.is_empty(), |el| el.child(line(reason.clone())))
                .map(|el| {
                    if *fatal {
                        return el.child(line(format!("{host} only allows secure connections, so you can’t continue to it.")));
                    }
                    el.child(line("Continue only if you understand the risk, for example on a device of your own.".into())).child(
                        div()
                            .id("go-on")
                            .text_size(px(13.0))
                            .text_color(p.muted)
                            .underline()
                            .cursor_pointer()
                            .hover(move |s| s.text_color(p.text))
                            .child(format!("Continue to {host} (not secure)"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.details = None;
                                if let Some(page) = this.page() {
                                    page.update(cx, |page, cx| page.trust(cx));
                                }
                            })),
                    )
                }),
        )
    }
}

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::{
    controls::{button, field, icon, spinner, tool},
    theme::{self, Palette},
    titlebar,
};

use super::{Page, Request, TITLE, WindowState};

fn mark(p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(56.))
        .rounded(px(18.))
        .bg(linear_gradient(
            150.,
            linear_color_stop(rgb(0x43b9fc), 0.),
            linear_color_stop(rgb(0x3256de), 1.),
        ))
        .child(icon("chat", 31., if p.dark { p.text } else { white() }))
}

impl WindowState {
    fn login(&self, p: Palette, window: &Window, cx: &Context<Self>) -> Div {
        let (heading, hint, action) = match self.page {
            Page::Setup => (
                "Varco Chat",
                "Client indipendente per Telegram. Inserisci l’API ID della tua applicazione per aprire la sessione o accedere.",
                "Connetti a Telegram",
            ),
            Page::Phone => (
                "Accedi a Telegram",
                "Inserisci il numero del tuo account e l’API hash della stessa applicazione.",
                "Richiedi codice",
            ),
            Page::Code => (
                "Verifica il numero",
                "Inserisci il codice ricevuto da Telegram. Non condividerlo con nessuno.",
                "Verifica codice",
            ),
            Page::Password => (
                "Verifica in due passaggi",
                "Inserisci la password di verifica in due passaggi del tuo account Telegram.",
                "Accedi",
            ),
            Page::Inbox => unreachable!(),
        };
        let setup = self.page == Page::Setup;
        let focus = |input: &Entity<gpui_kit::component::input::InputState>| {
            input.read(cx).focus_handle(cx).is_focused(window)
        };
        let card = div().w(px(404.)).flex_none().flex().flex_col().gap(px(14.)).p(px(26.))
            .bg(p.card).border_1().border_color(p.line).rounded(px(20.))
            .child(mark(p))
            .child(div().text_size(px(25.)).font_weight(FontWeight::SEMIBOLD).child(heading))
            .child(div().text_color(p.muted).line_height(px(20.)).child(hint))
            .child(field(&self.input, Some(if self.page == Page::Phone { "app-window" } else { "key-round" }), focus(&self.input), &p).h(px(42.)))
            .children(self.secondary.as_ref().map(|input| field(input, Some("lock"), focus(input), &p).h(px(42.))))
            .when(setup || self.page == Page::Phone, |el| el.child(
                div().id("help").flex().gap(px(6.)).items_center().text_color(p.accent).text_size(px(13.)).cursor_pointer()
                    .child("Come ottenere API ID e hash").child(icon("external-link", 14., p.accent))
                    .on_click(|_, _, cx| cx.open_url("https://core.telegram.org/api/obtaining_api_id"))))
            .children(self.error.map(|msg| div().text_color(p.danger).child(msg)))
            .child(button("submit", if self.busy { "Attendi…" } else { action }, true, &p)
                .h(px(40.)).justify_center().cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx))))
            .when(!setup, |el| el.child(button("cancel", "Ricomincia", false, &p).justify_center()
                .on_click(cx.listener(|this, _, _, cx| this.request(Request::Reset, cx)))))
            .when(setup, |el| el.child(div().flex().gap(px(8.)).text_size(px(12.)).text_color(p.muted).line_height(px(17.))
                .child(icon("shield-alert", 16., p.muted))
                .child(div().w(px(322.)).child("Sessione salvata senza cifratura in una cartella privata. Usa solo un dispositivo fidato. Per revocarla scegli Esci."))));
        div().flex_1().min_h_0().child(
            div().id("login").size_full().overflow_y_scroll().child(
                div()
                    .min_h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .py(px(20.))
                    .child(card),
            ),
        )
    }

    fn inbox(&self, p: Palette, window: &Window, cx: &Context<Self>) -> Div {
        let search = self.search.as_ref().unwrap();
        let query = search.read(cx).value();
        let rows = self
            .inbox
            .chats
            .iter()
            .enumerate()
            .filter(|(_, chat)| chat.matches(&query))
            .map(|(i, chat)| {
                let peer = chat.peer;
                let active = Some(peer) == self.inbox.current;
                let initial = chat.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                let color = [0x365bd4, 0x087d78, 0x7543c0, 0xb64969, 0xb05d22][i % 5];
                div()
                    .id(("chat", i))
                    .flex()
                    .items_center()
                    .h(px(64.))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(active, |el| el.bg(p.wash))
                    .when(!active, |el| el.hover(move |s| s.bg(p.hover)))
                    .child(
                        div()
                            .size(px(37.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(color))
                            .text_color(white())
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(initial),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(chat.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(p.muted)
                                    .text_size(px(12.))
                                    .child(chat.preview.clone()),
                            ),
                    )
                    .when(chat.unread > 0, |el| {
                        el.child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_full()
                                .bg(p.accent)
                                .text_color(p.on_accent)
                                .text_size(px(11.))
                                .child(chat.unread.to_string()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.request(Request::Open(peer), cx)))
            })
            .collect::<Vec<_>>();
        let side = div()
            .flex_none()
            .w(px(if window.viewport_size().width < px(760.) {
                220.
            } else {
                285.
            }))
            .h_full()
            .flex()
            .flex_col()
            .bg(p.card)
            .border_r_1()
            .border_color(p.line)
            .child(
                div()
                    .h(px(56.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .gap(px(8.))
                    .child(icon("chat", 22., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(17.))
                            .child("Chat"),
                    )
                    .child(
                        tool("refresh", "rotate-cw", "Aggiorna elenco", !self.busy, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.request(Request::Refresh, cx))),
                    ),
            )
            .child(div().px(px(12.)).pb(px(10.)).child(field(
                search,
                Some("search"),
                search.read(cx).focus_handle(cx).is_focused(window),
                &p,
            )))
            .child(
                div()
                    .id("chats")
                    .flex_1()
                    .min_h_0()
                    .px(px(6.))
                    .overflow_y_scroll()
                    .when(rows.is_empty() && !self.busy, |el| {
                        el.child(div().p(px(16.)).text_color(p.muted).child("Nessuna chat trovata"))
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p(px(10.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(div().text_size(px(12.)).text_color(p.muted).child("Telegram"))
                    .child(
                        button("logout", "Esci", false, &p).on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                this.confirm_logout = true;
                                cx.notify();
                            }
                        })),
                    ),
            );
        let body = div().flex_1().min_w_0().h_full().flex().flex_col();
        let body = if let Some(chat) = self.inbox.selected() {
            let peer = chat.peer;
            body.child(
                div()
                    .h(px(56.))
                    .flex_none()
                    .flex()
                    .gap(px(10.))
                    .items_center()
                    .px(px(18.))
                    .bg(p.card)
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(chat.name.clone()),
                    )
                    .child(
                        tool("reload", "rotate-cw", "Aggiorna messaggi", !self.busy, &p)
                            .on_click(cx.listener(move |this, _, _, cx| this.request(Request::Open(peer), cx))),
                    ),
            )
            .child(
                div()
                    .id("history")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.history)
                    .p(px(16.))
                    .when(self.inbox.messages.is_empty(), |el| {
                        el.child(div().text_color(p.muted).child("Ancora nessun messaggio"))
                    })
                    .children(self.inbox.messages.iter().map(|line| {
                        div()
                            .id(("message", line.id as usize))
                            .w_full()
                            .flex()
                            .mb(px(8.))
                            .when(line.mine, |el| el.justify_end())
                            .child(
                                div()
                                    .max_w(relative(0.84))
                                    .bg(if line.mine { p.wash } else { p.card })
                                    .rounded(px(13.))
                                    .px(px(13.))
                                    .py(px(9.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .when(
                                        !line.mine && !line.author.is_empty() && line.author != chat.name,
                                        |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.accent)
                                                    .child(line.author.clone()),
                                            )
                                        },
                                    )
                                    .child(div().line_height(px(20.)).child(line.text.clone()))
                                    .child(
                                        div()
                                            .text_right()
                                            .text_size(px(11.))
                                            .text_color(p.muted)
                                            .child(line.date.clone()),
                                    ),
                            )
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .p(px(12.))
                    .gap(px(10.))
                    .bg(p.card)
                    .when(chat.writable, |el| {
                        el.child(
                            field(
                                &self.input,
                                None,
                                self.input.read(cx).focus_handle(cx).is_focused(window),
                                &p,
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(
                            button("send", "Invia", true, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                        )
                    })
                    .when(!chat.writable, |el| el.child("Canale in sola lettura")),
            )
        } else {
            body.items_center()
                .justify_center()
                .gap(px(14.))
                .child(mark(p))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(18.))
                        .child("Seleziona una chat"),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.muted)
                        .child("Aprire una chat la segna come letta."),
                )
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(self.confirm_logout, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .p(px(12.))
                        .bg(p.card)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("Revocare questa sessione Telegram e rimuoverla dal dispositivo?"),
                        )
                        .child(
                            button("stay", "Annulla", false, &p).on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_logout = false;
                                cx.notify();
                            })),
                        )
                        .child(
                            button("confirm", "Esci", true, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.request(Request::Logout, cx))),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().flex().child(side).child(body))
            .children(
                self.error
                    .map(|msg| div().flex_none().p(px(10.)).text_color(p.danger).child(msg)),
            )
    }
}

impl Render for WindowState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .bg(p.page)
            .text_color(p.text)
            .when(titlebar::visible(window), |el| {
                el.child(titlebar::bar(window, cx, &p, "chat", TITLE, None))
            })
            .child(if self.page == Page::Inbox {
                self.inbox(p, window, cx)
            } else {
                self.login(p, window, cx)
            })
            .when(self.busy, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(16.))
                        .right(px(16.))
                        .child(spinner("waiting", 18., p.accent)),
                )
            })
            .children(titlebar::resize_handles(window))
    }
}

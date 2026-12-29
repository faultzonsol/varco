mod service;
use gpui_kit::{
    component::input::{InputEvent, InputState, Textarea, TextareaState},
    prelude::FluentBuilder as _,
    *,
};
use serde_json::json;
use service::{Action, Data, Page, Subject};
use std::time::Duration;
use varco_hq::{Config, MailDraft};
use varco_ui::{
    controls::{button, field, tool},
    theme::{self, Palette},
    titlebar,
};

const TITLE: &str = "Varco Desk";

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Login,
    Project,
    Task,
    Compose,
}

struct Desk {
    config: Option<Config>,
    page: Page,
    project: Option<String>,
    data: Data,
    search: Entity<InputState>,
    visible: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    form: Option<Form>,
    first: Entity<InputState>,
    second: Entity<InputState>,
    body: Entity<TextareaState>,
    sender: usize,
    busy: bool,
    error: Option<String>,
}

impl Desk {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = match std::env::args().nth(1).as_deref() {
            Some("--mail") => Page::Mail,
            Some("--tasks") => Page::Tasks,
            _ => Page::Projects,
        };
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search this view"));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter(cx)
            }
        })
        .detach();
        // Do not send a saved token to a different server via a partial override.
        let supplied = |key| std::env::var(key).is_ok_and(|s| !s.trim().is_empty());
        let config = if supplied("HQ_URL") == supplied("HQ_TOKEN") {
            Config::load().ok()
        } else {
            None
        };
        let mut desk = Self {
            config,
            page,
            project: None,
            data: Data::default(),
            search,
            visible: vec![],
            selected: None,
            scroll: UniformListScrollHandle::new(),
            form: None,
            first: cx.new(|cx| InputState::new(w, cx)),
            second: cx.new(|cx| InputState::new(w, cx)),
            body: cx.new(|cx| TextareaState::new(w, cx)),
            sender: 0,
            busy: false,
            error: None,
        };
        if desk.config.is_some() {
            desk.run(Action::Load, cx);
        } else {
            desk.show(Form::Login, w, cx);
        }
        desk
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().trim().to_lowercase();
        self.visible = self
            .data
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.matches(&q))
            .map(|(i, _)| i)
            .collect();
        self.selected = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn visit(
        &mut self,
        page: Page,
        project: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.page = page;
        self.project = project;
        self.data.rows.clear();
        self.data.held = None;
        self.data.senders.clear();
        self.search
            .update(cx, |field, cx| field.set_value("", w, cx));
        self.filter(cx);
        self.run(Action::Load, cx);
    }

    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(config) = self.config.clone() else {
            return;
        };
        let (page, project) = (self.page, self.project.clone());
        self.busy = true;
        self.error = None;
        cx.notify();
        let detail = if let Action::Detail(id) = &action {
            Some(*id)
        } else {
            None
        };
        let job = cx.background_executor().spawn(async move {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            rt.block_on(async move {
                let client = service::client(config)?;
                tokio::time::timeout(
                    Duration::from_secs(30),
                    service::fetch(client, page, project, action),
                )
                .await
                .map_err(|_| "Request timed out. Refresh before retrying.".to_owned())?
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(mut data) => {
                        this.form = None;
                        if !data.pages.contains(&page) {
                            this.error = Some("This service is disabled on your hq.".into());
                        } else if let Some(id) = detail {
                            // Search can change selection while hq returns the detail.
                            if let Some(original) = this
                                .data
                                .rows
                                .iter_mut()
                                .find(|r| matches!(r.subject,Subject::Task(key,_) if key==id))
                                && let Some(row) = data.rows.pop()
                            {
                                original.text = row.text;
                            }
                            cx.notify();
                            return;
                        }
                        this.data = data;
                        this.filter(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, form: Form, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (one, two) = match form {
            Form::Login => ("https://hq.example.com", "Token"),
            Form::Task => ("Task title", ""),
            Form::Project => (
                "Project name",
                "Unique slug (lowercase, digits, dot, dash or underscore)",
            ),
            Form::Compose => ("Recipient address", "Subject"),
        };
        self.form = Some(form);
        self.error = None;
        self.first = cx.new(|cx| InputState::new(w, cx).placeholder(one));
        self.second = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(two)
                .masked(form == Form::Login)
        });
        self.body = cx.new(|cx| {
            TextareaState::new(w, cx)
                .placeholder("Write a message…")
                .rows(8)
        });
        self.first.update(cx, |a, cx| a.focus(w, cx));
        self.sender = 0;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let a = self.first.read(cx).value().trim().to_owned();
        let b = self.second.read(cx).value().trim().to_owned();
        if a.is_empty() || (self.form != Some(Form::Task) && b.is_empty()) {
            self.error = Some("Fill in the required fields.".into());
            cx.notify();
            return;
        }
        let action = match self.form {
            Some(Form::Login) => {
                self.config = Some(Config::new(a, b));
                Action::Load
            }
            Some(Form::Project) => {
                if !b.bytes().all(|c|c.is_ascii_lowercase() || c.is_ascii_digit() || b"-._".contains(&c)) || b=="." || b==".." ||
                    self.data.rows.iter().any(|r|matches!(&r.subject,Subject::Project(slug) if slug.eq_ignore_ascii_case(&b))) {
                    self.error=Some("Choose an unused project slug.".into());cx.notify();return
                }
                Action::Project(b, a)
            }
            Some(Form::Task) => {
                let Some(project) = self.project.clone() else {
                    return;
                };
                Action::NewTask(project, a)
            }
            Some(Form::Compose) => {
                let body = self.body.read(cx).value().to_string();
                if !a.contains('@') || body.trim().is_empty() {
                    self.error = Some("Enter an address and message.".into());
                    cx.notify();
                    return;
                }
                let Some((from, _)) = self.data.senders.get(self.sender) else {
                    return;
                };
                Action::Send(MailDraft {
                    mode: "new".into(),
                    from_id: from.clone(),
                    to: vec![a],
                    subject: b,
                    body,
                    ..Default::default()
                })
            }
            None => return,
        };
        self.run(action, cx);
    }

    fn form_view(&self, form: Form, p: Palette, cx: &Context<Self>) -> Div {
        let (header, label) = match form {
            Form::Login => ("Sign in to hq", "Connect"),
            Form::Task => ("New task", "Create task"),
            Form::Project => ("New project", "Save project"),
            Form::Compose => ("New message", "Send"),
        };
        div().flex_1().min_h_0().flex().flex_col().p(px(28.)).gap(px(14.))
            .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(header))
            .when(form==Form::Login,|el|el.child("This sign-in lasts until you close Desk. You can also use your hq CLI configuration."))
            .when(form==Form::Compose,|el|el.child(button("sender",format!("From  {}",self.data.senders[self.sender].1),false,&p)
                .on_click(cx.listener(|this,_,_,cx|{if !this.busy {this.sender=(this.sender+1)%this.data.senders.len();cx.notify()}}))))
            .child(field(&self.first,None,false,&p))
            .when(form!=Form::Task,|el|el.child(field(&self.second,None,false,&p)))
            .when(form==Form::Compose,|el|el.child(div().flex_1().min_h_0().child(Textarea::new(&self.body).h(relative(1.)))))
            .child(div().flex().gap(px(8.)).child(button("submit",label,true,&p).on_click(cx.listener(|this,_,_,cx|this.submit(cx))))
                .when(form!=Form::Login,|el|el.child(button("cancel","Cancel",false,&p).on_click(cx.listener(|this,_,_,cx|{
                    if !this.busy {this.error=None;this.form=None;cx.notify()}
                })))))
    }

    fn detail(&self, i: usize, p: Palette, cx: &Context<Self>) -> Div {
        let row = &self.data.rows[i];
        let mut actions = div().flex().flex_wrap().gap(px(6.));
        match &row.subject {
            Subject::Project(slug) => {
                let slug = slug.clone();
                actions = actions.child(button("tasks", "Open tasks", true, &p).on_click(
                    cx.listener(move |this, _, w, cx| {
                        this.visit(Page::Tasks, Some(slug.clone()), w, cx)
                    }),
                ));
            }
            Subject::Task(id, current) => {
                for (status, label) in [
                    ("todo", "To do"),
                    ("wip", "In progress"),
                    ("review", "Review"),
                    ("done", "Done"),
                ] {
                    if status == current {
                        continue;
                    }
                    let id = *id;
                    actions =
                        actions.child(button(status, label, false, &p).on_click(cx.listener(
                            move |this, _, _, cx| this.run(Action::Status(id, status.into()), cx),
                        )));
                }
            }
            Subject::Thread(id, unread, star, archive) => {
                for (key, label, payload) in [
                    (
                        "read",
                        if *unread { "Mark read" } else { "Mark unread" },
                        json!({"op":"read","ids":[id],"unread":!unread}),
                    ),
                    (
                        "star",
                        if *star { "Unstar" } else { "Star" },
                        json!({"op":"star","ids":[id]}),
                    ),
                    (
                        "archive",
                        if *archive { "Move to inbox" } else { "Archive" },
                        json!({"op":"move","ids":[id],"folder":if *archive{"inbox"}else{"archive"}}),
                    ),
                ] {
                    actions = actions.child(button(key, label, false, &p).on_click(cx.listener(
                        move |this, _, _, cx| this.run(Action::Mail(payload.clone()), cx),
                    )));
                }
            }
            _ => {}
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .bg(p.card)
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.title.clone()),
            )
            .child(div().text_color(p.muted).child(row.subtitle.clone()))
            .child(actions)
            .child(
                div()
                    .id(("detail", i))
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .line_height(px(22.))
                    .child(row.text.clone()),
            )
    }

    fn panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let create = match self.page {
            Page::Projects => Some(("New project", Form::Project)),
            Page::Tasks if self.project.is_some() => Some(("New task", Form::Task)),
            Page::Mail if !self.data.senders.is_empty() => Some(("Compose", Form::Compose)),
            _ => None,
        };
        let list = uniform_list(
            "results",
            self.visible.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let i = this.visible[index];
                        let row = &this.data.rows[i];
                        div()
                            .id(("row", i))
                            .h(px(64.))
                            .px(px(12.))
                            .gap(px(4.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .border_b_1()
                            .border_color(p.line)
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover))
                            .when(this.selected == Some(i), |el| el.bg(p.wash))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(row.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(row.subtitle.clone()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.busy || i >= this.data.rows.len() {
                                    return;
                                }
                                this.selected = Some(i);
                                if let Subject::Task(id, _) = this.data.rows[i].subject {
                                    this.run(Action::Detail(id), cx)
                                }
                                cx.notify();
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let heading = self
            .project
            .as_ref()
            .map(|name| format!("Tasks  ·  {name}"))
            .unwrap_or_else(|| self.page.label().into());
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(14.))
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(heading),
                    )
                    .when_some(self.data.held.clone(), |el, id| {
                        el.child(button("undo", "Undo send", false, &p).on_click(cx.listener(
                            move |this, _, _, cx| this.run(Action::Undo(id.clone()), cx),
                        )))
                    })
                    .when_some(create, |el, (label, form)| {
                        el.child(
                            button("create", label, true, &p).on_click(
                                cx.listener(move |this, _, w, cx| this.show(form, w, cx)),
                            ),
                        )
                    })
                    .child(
                        tool("refresh", "rotate-cw", "Refresh", !self.busy, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.run(Action::Load, cx))),
                    ),
            )
            .child(div().px(px(14.)).pb(px(12.)).child(field(
                &self.search,
                Some("search"),
                false,
                &p,
            )))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .w(px(272.))
                            .border_r_1()
                            .border_color(p.line)
                            .when(self.visible.is_empty() && !self.busy, |el| {
                                el.child(div().p(px(18.)).child("No results"))
                            })
                            .child(list),
                    )
                    .map(|el| {
                        if let Some(i) = self.selected {
                            el.child(self.detail(i, p, cx))
                        } else {
                            el.child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .justify_center()
                                    .items_center()
                                    .text_color(p.muted)
                                    .child("Select an item"),
                            )
                        }
                    }),
            )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let side = div()
            .flex_none()
            .w(px(164.))
            .bg(p.bar)
            .flex()
            .flex_col()
            .p(px(10.))
            .gap(px(5.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .p(px(10.))
                    .truncate()
                    .child(self.data.account.clone()),
            )
            .child(
                div()
                    .id("services")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.data.pages.iter().map(|&page| {
                        button(page.label(), page.label(), page == self.page, &p)
                            .justify_start()
                            .w_full()
                            .mb(px(5.))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.visit(page, None, w, cx)),
                            )
                    })),
            )
            .child(
                button("account", "Switch account", false, &p).on_click(cx.listener(
                    |this, _, w, cx| {
                        if this.busy {
                            return;
                        }
                        this.config = None;
                        this.data = Data::default();
                        this.project = None;
                        this.page = Page::Projects;
                        this.search.update(cx, |q, cx| q.set_value("", w, cx));
                        this.filter(cx);
                        this.show(Form::Login, w, cx);
                    },
                )),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .when(titlebar::visible(w), |el| {
                el.child(titlebar::bar(w, cx, &p, "app-window", TITLE, None))
            })
            .child(div().flex_1().min_h_0().flex().map(|el| {
                if let Some(form) = self.form {
                    el.child(self.form_view(form, p, cx))
                } else {
                    el.child(side).child(self.panel(p, cx))
                }
            }))
            .when(self.busy, |el| {
                el.child(
                    div()
                        .p(px(10.))
                        .text_color(p.muted)
                        .child("Connecting to hq…"),
                )
            })
            .when_some(self.error.clone(), |el, e| {
                el.child(div().p(px(10.)).text_color(p.danger).child(e))
            })
            .children(titlebar::resize_handles(w))
    }
}

fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-desk".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1050.), px(670.)),
                cx,
            ))),
            window_min_size: Some(size(px(740.), px(410.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |w, cx| {
            w.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                    .detach();
                Desk::new(w, cx)
            })
        })
        .expect("open desk");
        cx.activate(true);
    });
}

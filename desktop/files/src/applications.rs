//! Applications is a separate Files window. All disk and picker work stays off the UI thread.
use crate::appimage::{self, AppImage, Store};
use crate::folder::display_size;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::io;
use std::path::PathBuf;
use varco_documents::choose::{Choice, choose};
use varco_ui::controls::{button, danger, icon, plain, spinner};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

enum Page {
    Library(Vec<AppImage>),
    Review(PathBuf, AppImage),
    Ready(AppImage, bool),
    Remove(AppImage),
    Busy(&'static str),
    Error(String),
    Exit,
}

struct Applications {
    page: Page,
    focus: FocusHandle,
    temporary: bool,
}

struct Parcel;
impl Render for Parcel {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tile(&Palette::system(window.appearance()))
    }
}

fn tile(p: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(66.))
        .rounded(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(p.edge)
        .bg(p.side)
        .child(icon("package", 36., p.text))
}

fn review(store: Store, path: PathBuf) -> io::Result<Page> {
    let candidate = appimage::inspect(&path)?;
    Ok(
        match store.list()?.into_iter().find(|app| app.id == candidate.id) {
            Some(found) => Page::Ready(found, false),
            None => Page::Review(path, candidate),
        },
    )
}

impl Applications {
    fn work(
        &mut self,
        label: &'static str,
        action: impl FnOnce(Store) -> io::Result<Page> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.page = Page::Busy(label);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let temporary = std::env::var_os("VARCO_SESSION").is_some()
                && !std::fs::read_to_string("/proc/self/mounts")
                    .unwrap_or_default()
                    .contains(" /home/varco ext4 ");
            (Store::user().and_then(action), temporary)
        });
        cx.spawn(async move |this, cx| {
            let (page, temporary) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.temporary = temporary;
                this.page = page.unwrap_or_else(|e| Page::Error(e.to_string()));
                if matches!(this.page, Page::Exit) {
                    cx.quit();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn library(&mut self, cx: &mut Context<Self>) {
        self.work("Loading applications…", |s| s.list().map(Page::Library), cx)
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        self.work(
            "Choose an AppImage in Files…",
            |s| {
                let downloads = std::env::home_dir()
                    .map(|p| p.join("Downloads"))
                    .filter(|p| p.is_dir());
                match choose(Choice::File, downloads.as_deref())?.pop() {
                    Some(path) => review(s, path),
                    None => s.list().map(Page::Library),
                }
            },
            cx,
        )
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let Page::Review(source, app) = &self.page else {
            return;
        };
        let (source, app) = (source.clone(), app.clone());
        self.work(
            "Installing…",
            move |s| {
                s.install(&source, &app)?;
                Ok(Page::Ready(app, true))
            },
            cx,
        )
    }

    fn open(&mut self, id: String, cx: &mut Context<Self>) {
        self.work(
            "Opening…",
            move |s| {
                s.launch(&id)?;
                Ok(Page::Exit)
            },
            cx,
        )
    }

    fn body(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let base = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .gap(px(12.))
            .p(px(22.));
        let title = |label: String| {
            div()
                .max_w_full()
                .truncate()
                .text_size(px(size::PAGE))
                .line_height(px(26.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        let note = |label: String| {
            div()
                .max_w_full()
                .text_color(p.muted)
                .line_height(px(19.))
                .text_center()
                .child(label)
        };
        let actions = || div().flex().gap(px(10.)).items_center().mt(px(6.));
        let back = |label| {
            button("back", label, false, p).on_click(cx.listener(|this, _, _, cx| this.library(cx)))
        };
        let pick = || {
            button("choose", "Choose AppImage…", true, p)
                .on_click(cx.listener(|this, _, _, cx| this.pick(cx)))
        };
        let launch = |app: &AppImage| {
            let id = app.id.clone();
            button(SharedString::from(format!("open-{id}")), "Open", true, p)
                .on_click(cx.listener(move |this, _, _, cx| this.open(id.clone(), cx)))
        };
        match &self.page {
            Page::Busy(label) => base
                .child(spinner("working", 24., p.muted))
                .child(note(label.to_string())),
            Page::Exit => base,
            Page::Error(message) => base
                .child(icon("circle-x", 40., p.danger))
                .child(title("Couldn’t finish".into()))
                .child(note(message.clone()))
                .child(actions().child(back("My Apps")).child(pick())),
            Page::Library(apps) => {
                let wash = p.selected;
                let drop = div()
                    .id("drop")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .items_center()
                    .p(px(18.))
                    .rounded(px(14.))
                    .bg(p.side)
                    .border_1()
                    .border_color(p.line)
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
                    .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                        cx.stop_propagation();
                        if let [path] = files.paths() {
                            let path = path.clone();
                            this.work("Checking file…", move |s| review(s, path), cx)
                        } else {
                            this.page = Page::Error("Choose one AppImage at a time.".into());
                            cx.notify()
                        }
                    }))
                    .child(icon("folder-input", 36., p.text))
                    .child(title("Drop an AppImage here".into()))
                    .child(note(
                        "Linux x86-64  ·  Type 2  ·  Installed for you only".into(),
                    ))
                    .child(pick());
                base.child(drop)
                    .child(
                        div()
                            .w_full()
                            .mt(px(4.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Installed here  ·  {}", apps.len())),
                    )
                    .when(apps.is_empty(), |el| {
                        el.child(note("Apps you add will appear here and in Start.".into()))
                    })
                    .children(apps.iter().map(|app| {
                        let item = app.clone();
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .border_t_1()
                            .border_color(p.line)
                            .pt(px(12.))
                            .child(icon("package", 26., p.text))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(app.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(size::SMALL))
                                            .text_color(p.muted)
                                            .child(display_size(app.bytes)),
                                    ),
                            )
                            .child(
                                plain(
                                    SharedString::from(format!("remove-{}", app.id)),
                                    "Remove…",
                                    p,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.page = Page::Remove(item.clone());
                                        cx.notify()
                                    },
                                )),
                            )
                            .child(launch(app))
                    }))
            }
            Page::Review(path, app) => {
                let (wash, edge) = (p.selected, p.accent);
                let from = div()
                    .id("package")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .w(px(144.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .on_drag(Parcel, |_, _, _, cx| cx.new(|_| Parcel))
                    .child(tile(p))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(app.name.clone()),
                    );
                let to = div()
                    .id("applications")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .w(px(144.))
                    .gap(px(8.))
                    .py(px(8.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(transparent_black())
                    .drag_over::<Parcel>(move |style, _, _, _| style.bg(wash).border_color(edge))
                    .on_drop(cx.listener(|this, _: &Parcel, _, cx| {
                        cx.stop_propagation();
                        this.install(cx)
                    }))
                    .child(icon("folder-filled", 66., p.folder))
                    .child("Applications");
                base.child(title("Install for this user".into()))
                    .child(div().flex().items_center().justify_center().gap(px(12.)).child(from).child(icon("arrow-right",22.,p.faint)).child(to))
                    .child(note("Drag the app to Applications or choose Install.".into()))
                    .child(div().w_full().bg(p.side).rounded(px(10.)).p(px(12.)).flex().flex_col().gap(px(6.))
                        .child(div().truncate().child(format!("{}  ·  {}",display_size(app.bytes),path.display())))
                        .child(div().flex().items_center().gap(px(8.)).child(icon("shield-alert",18.,p.warning))
                            .child(div().flex_1().min_w_0().text_color(p.muted).line_height(px(18.)).child("Unverified publisher. When opened, this app can access your files and network. Only install apps you trust."))))
                    .child(actions().child(back("Cancel")).child(button("install","Install",true,p).on_click(cx.listener(|this,_,_,cx|this.install(cx)))))
            }
            Page::Ready(app, added) => base
                .child(icon("circle-check", 44., p.success))
                .child(title(app.name.clone()))
                .child(note(
                    if *added {
                        "Installed. You can also open it from Start."
                    } else {
                        "Already installed. Your existing copy is unchanged."
                    }
                    .into(),
                ))
                .child(actions().child(back("My Apps")).child(launch(app))),
            Page::Remove(app) => {
                let app = app.clone();
                base.child(icon("trash",38.,p.danger)).child(title(format!("Remove {}?",app.name)))
                    .child(note(format!("Removes the installed copy ({}) and its Start entry. Your download and personal data stay in place.",display_size(app.bytes))))
                    .child(actions().child(back("Cancel")).child(danger("remove","Remove",p).on_click(cx.listener(move|this,_,_,cx|{
                        let app=app.clone();
                        this.work("Removing…",move |s|{ s.remove(&app)?; s.list().map(Page::Library) },cx)
                    }))))
            }
        }
    }
}

impl Render for Applications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let busy = matches!(self.page, Page::Busy(_));
        let bar = titlebar::visible(window).then(|| {
            titlebar::titled(window, cx, &p, "My Apps", None, move |_, w, _| {
                if !busy {
                    w.remove_window()
                }
            })
        });
        div()
            .id("apps")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(size::TEXT))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(this.page, Page::Busy(_)) {
                    return;
                }
                if event.keystroke.modifiers.control && event.keystroke.key == "w" {
                    cx.quit();
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" {
                    if matches!(this.page, Page::Library(_)) {
                        cx.quit()
                    } else {
                        this.library(cx)
                    }
                    cx.stop_propagation()
                }
            }))
            .children(bar)
            .child(
                div()
                    .id("scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .items_center()
                            .child(self.body(&p, cx).max_w(px(580.))),
                    ),
            )
            .when(self.temporary, |el| {
                el.child(
                    div()
                        .flex_none()
                        .w_full()
                        .py(px(9.))
                        .bg(p.side)
                        .text_color(p.muted)
                        .text_center()
                        .text_size(px(size::SMALL))
                        .child("Temporary session  ·  Installed apps disappear at shutdown."),
                )
            })
            .children(titlebar::frame(window, cx, &p))
    }
}

pub fn show(path: Option<PathBuf>, error: Option<String>) {
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("org.varco.Applications".into()),
            window_bounds: titlebar::sized("applications", size(px(540.), px(474.)), cx),
            window_min_size: Some(size(px(420.), px(330.))),
            ..titlebar::options("My Apps")
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |window, cx| {
            window.set_window_title("My Apps");
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                    .detach();
                let weak: WeakEntity<Applications> = cx.entity().downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.read_with(cx, |this, _| !matches!(this.page, Page::Busy(_)))
                        .unwrap_or(true)
                });
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let mut apps = Applications {
                    page: Page::Exit,
                    focus,
                    temporary: false,
                };
                if let Some(message) = error {
                    apps.page = Page::Error(message)
                } else if let Some(path) = path {
                    apps.work("Checking file…", move |s| review(s, path), cx)
                } else {
                    apps.library(cx)
                }
                apps
            })
        })
        .expect("open My Apps");
        cx.activate(true);
    });
}

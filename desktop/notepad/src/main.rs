//! Quick notes auto-save. Files opened explicitly only change on Save.
use gpui_kit::component::{
    input::{Editor, EditorState, InputEvent, InputState},
    text::TextView,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
};
use varco_documents::{AUTOSAVE, Document, Kind, diff, formats::kind_of, preview};
use varco_ui::{
    controls::{button, danger, field, tool},
    theme::{self, Palette},
    titlebar,
};

const TITLE: &str = "Varco Notepad";

fn quick_note() -> io::Result<Document> {
    let dir = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".local/share")))
        .ok_or_else(|| io::Error::other("No data directory"))?;
    Document::quick_note(&dir.join("varco"))
}

#[derive(Clone, Copy, PartialEq)]
enum Prompt {
    Open,
    SaveAs,
    Close,
}

struct Pad {
    focus: FocusHandle,
    doc: Option<Document>,
    quick: bool,
    dirty: bool,
    wrapped: bool,
    editor: Entity<EditorState>,
    path: Entity<InputState>,
    prompt: Option<Prompt>,
    preview: Option<SharedString>,
    error: Option<String>,
    timer: Option<Task<()>>,
    words: usize,
}

impl Pad {
    fn new(
        open: io::Result<Option<Document>>,
        quick: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (doc, error) = match open {
            Ok(doc) => (doc, None),
            Err(e) => (None, Some(format!("Could not open file. {e}"))),
        };
        let text = doc.as_ref().map(Document::text).unwrap_or_default();
        let words = text.split_whitespace().count();
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .default_value(text.to_owned())
                .placeholder("Start writing…")
                .smart_indent(false)
                .auto_close(false)
                .soft_wrap(true)
                .line_number(!quick)
                .searchable(true)
                .replaceable(true)
        });
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("File path"));
        cx.subscribe_in(&path, window, |this, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(w, cx);
            }
        })
        .detach();
        cx.subscribe(&editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.dirty = true;
                this.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(AUTOSAVE).await;
                    let _ = this.update(cx, |this, cx| {
                        this.words = this.editor.read(cx).value().split_whitespace().count();
                        if this.quick && this.dirty {
                            this.save(cx);
                        }
                        cx.notify();
                    });
                }));
                cx.notify();
            }
        })
        .detach();
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| this.close(cx)).unwrap_or(true)
        });
        editor.update(cx, |input, cx| input.focus(window, cx));
        Self {
            focus: cx.focus_handle(),
            doc,
            quick,
            editor,
            path,
            dirty: false,
            wrapped: true,
            words,
            error,
            timer: None,
            prompt: None,
            preview: None,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.doc else { return };
        let text = self.editor.read(cx).value();
        self.error = if text.as_ref() == doc.text() {
            None
        } else {
            doc.save(&text)
                .err()
                .map(|e| format!("Could not save. {e}"))
        };
        self.dirty = self.error.is_some();
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.quick && self.dirty {
            self.save(cx);
        }
        if self.dirty {
            self.prompt = Some(Prompt::Close);
            cx.notify();
        }
        !self.dirty
    }

    fn ask(&mut self, prompt: Prompt, w: &mut Window, cx: &mut Context<Self>) {
        self.prompt = Some(prompt);
        let folder = self
            .doc
            .as_ref()
            .filter(|_| !self.quick)
            .and_then(|d| d.path().parent().map(Path::to_owned))
            .or_else(env::home_dir)
            .unwrap_or_default();
        self.path.update(cx, |input, cx| {
            input.set_value(format!("{}/", folder.display()), w, cx);
            input.focus(w, cx);
        });
        cx.notify();
    }

    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.editor.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.path.read(cx).value();
        let path = Path::new(value.as_ref());
        let target = match (path.strip_prefix("~"), env::home_dir()) {
            (Ok(rel), Some(home)) => home.join(rel),
            _ => path.to_owned(),
        };
        match self.prompt {
            Some(Prompt::Open) => self.launch(
                env::current_exe().map(|exe| {
                    let mut cmd = Command::new(exe);
                    cmd.arg("--").arg(target);
                    cmd
                }),
                cx,
            ),
            Some(Prompt::SaveAs) => {
                let mut copy = Document::new(target);
                let text = self.editor.read(cx).value();
                if let Err(e) = copy.save(&text) {
                    self.error = Some(format!("Choose a new file name. {e}"));
                    cx.notify();
                    return;
                }
                if self.quick && self.dirty {
                    self.save(cx);
                }
                w.set_window_title("Varco Editor");
                self.doc = Some(copy);
                self.quick = false;
                self.dirty = false;
                self.error = None;
            }
            _ => return,
        }
        self.cancel(w, cx);
    }

    fn launch(&mut self, cmd: io::Result<Command>, cx: &mut Context<Self>) {
        match cmd.and_then(|mut cmd| cmd.spawn()) {
            Ok(mut child) => cx
                .background_executor()
                .spawn(async move {
                    let _ = child.wait();
                })
                .detach(),
            Err(e) => self.error = Some(format!("Could not open application. {e}")),
        }
        cx.notify();
    }

    fn toggle(&mut self, changes: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            self.cancel(w, cx);
            return;
        }
        let text = self.editor.read(cx).value();
        let result = if changes {
            let saved = self.doc.as_ref().map(Document::text).unwrap_or_default();
            let patch = diff(saved, &text);
            Ok(if patch.is_empty() {
                "No changes since the last save.".into()
            } else {
                patch.lines().map(|s| format!("    {s}\n")).collect()
            })
        } else {
            let kind = self
                .doc
                .as_ref()
                .and_then(|d| kind_of(&d.path().to_string_lossy()))
                .unwrap_or(Kind::Markdown);
            preview(kind, &text)
        };
        match result {
            Ok(markdown) => {
                self.preview = Some(markdown.into());
                self.focus.focus(w, cx);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn write(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.doc.is_none() {
            self.ask(Prompt::SaveAs, w, cx);
            return;
        }
        self.save(cx);
        if !self.dirty && self.prompt == Some(Prompt::Close) {
            w.remove_window();
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            "escape" if self.prompt.is_some() || self.preview.is_some() => {
                if self.prompt.is_none() {
                    self.preview = None
                }
                self.cancel(w, cx)
            }
            "w" if m.control => {
                if self.close(cx) {
                    w.remove_window()
                }
            }
            "s" if m.control && m.shift => self.ask(Prompt::SaveAs, w, cx),
            "s" if m.control => self.write(w, cx),
            _ if self.prompt.is_some() => return,
            "o" if m.control => self.ask(Prompt::Open, w, cx),
            "n" if m.control => self.new_window(cx),
            "p" if m.control => self.toggle(false, w, cx),
            "d" if m.control && m.shift => self.toggle(true, w, cx),
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    fn new_window(&mut self, cx: &mut Context<Self>) {
        self.launch(
            env::current_exe().map(|exe| {
                let mut command = Command::new(exe);
                command.arg("--new");
                command
            }),
            cx,
        );
    }

    fn toolbar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(52.))
            .gap(px(5.))
            .px(px(12.))
            .border_b_1()
            .border_color(p.line);
        if let Some(prompt) = self.prompt {
            let cancel = button("cancel", "Cancel", false, &p)
                .on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx)));
            if prompt == Prompt::Close {
                return bar
                    .child(div().flex_1().child("Save changes?"))
                    .child(danger("discard", "Discard", &p).on_click(|_, w, _| w.remove_window()))
                    .child(cancel)
                    .child(
                        button("save", "Save", true, &p)
                            .on_click(cx.listener(|this, _, w, cx| this.write(w, cx))),
                    );
            }
            return bar
                .child(field(&self.path, Some("file"), true, &p).flex_1().min_w_0())
                .child(
                    button(
                        "submit",
                        if prompt == Prompt::Open {
                            "Open"
                        } else {
                            "Save as"
                        },
                        true,
                        &p,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                )
                .child(cancel);
        }
        if self.preview.is_some() {
            return bar.child(
                button("edit", "Back to editor", true, &p)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle(false, w, cx))),
            );
        }
        bar.child(
            tool("new", "square-plus", "New window  Ctrl+N", true, &p)
                .on_click(cx.listener(|this, _, _, cx| this.new_window(cx))),
        )
        .child(
            tool("open", "folder-open", "Open file  Ctrl+O", true, &p)
                .on_click(cx.listener(|this, _, w, cx| this.ask(Prompt::Open, w, cx))),
        )
        .child(
            tool(
                "find",
                "search",
                "Find  Ctrl+F    Replace  Ctrl+H",
                true,
                &p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.editor.update(cx, |ed, cx| ed.open_search(false, cx))
            })),
        )
        .child(
            tool("wrap", "panel-top", "Toggle word wrap", true, &p)
                .when(self.wrapped, |el| el.bg(p.wash))
                .on_click(cx.listener(|this, _, w, cx| {
                    this.wrapped = !this.wrapped;
                    this.editor
                        .update(cx, |ed, cx| ed.set_soft_wrap(this.wrapped, w, cx));
                    cx.notify();
                })),
        )
        .child(
            tool(
                "diff",
                "history",
                "Changes since save  Ctrl+Shift+D",
                true,
                &p,
            )
            .on_click(cx.listener(|this, _, w, cx| this.toggle(true, w, cx))),
        )
        .child(
            tool("web", "globe", "Open Varco Browser", true, &p)
                .on_click(cx.listener(|this, _, _, cx| this.launch(Ok(Command::new("varco")), cx))),
        )
        .child(div().flex_1())
        .child(
            button("preview", "Preview", false, &p)
                .on_click(cx.listener(|this, _, w, cx| this.toggle(false, w, cx))),
        )
        .child(
            tool("copy", "download", "Save as  Ctrl+Shift+S", true, &p)
                .on_click(cx.listener(|this, _, w, cx| this.ask(Prompt::SaveAs, w, cx))),
        )
        .child(
            button("save", "Save", true, &p)
                .on_click(cx.listener(|this, _, w, cx| this.write(w, cx))),
        )
    }
}

impl Render for Pad {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let name = if self.quick {
            "Quick notes".into()
        } else {
            self.doc
                .as_ref()
                .map(|d| d.path().display().to_string())
                .unwrap_or("Untitled".into())
        };
        let state = if self.dirty {
            "Unsaved"
        } else if self.quick {
            "Auto-save on"
        } else {
            "UTF-8"
        };
        let body = div().flex_1().min_h_0().bg(p.card).p(px(14.));
        let body = if let Some(source) = &self.preview {
            body.child(
                div().id("reader").size_full().overflow_y_scroll().child(
                    TextView::markdown("formatted", source.clone())
                        .selectable(true)
                        .on_link_click(|url, _, _, cx| {
                            if url.starts_with("https://") || url.starts_with("http://") {
                                if let Ok(mut child) =
                                    Command::new("varco").arg(url.as_ref()).spawn()
                                {
                                    cx.background_executor()
                                        .spawn(async move {
                                            let _ = child.wait();
                                        })
                                        .detach();
                                }
                            }
                        }),
                ),
            )
        } else {
            body.child(
                Editor::new(&self.editor)
                    .appearance(false)
                    .bordered(false)
                    .h(relative(1.))
                    .text_size(px(15.)),
            )
        };
        let close = cx.listener(|this, _, w, cx| {
            if this.close(cx) {
                w.remove_window()
            }
        });
        div()
            .id("pad")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .when(titlebar::visible(w), |el| {
                el.child(titlebar::bar_with_close(
                    w, cx, &p, "pencil", TITLE, None, close,
                ))
            })
            .child(self.toolbar(p, cx))
            .when_some(self.error.clone(), |el, err| {
                el.child(div().p(px(10.)).text_color(p.danger).child(err))
            })
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(34.))
                    .px(px(14.))
                    .gap(px(12.))
                    .items_center()
                    .text_color(p.muted)
                    .text_size(px(12.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(format!("{} words", self.words))
                    .child(state),
            )
            .children(titlebar::resize_handles(w))
    }
}

fn main() {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let mut quick = false;
    let loaded = match first.as_deref().and_then(|s| s.to_str()) {
        Some("--new") => Ok(None),
        Some("--toggle") | None
            if first.is_none() || first.as_deref() == Some("--toggle".as_ref()) =>
        {
            #[cfg(target_os = "linux")]
            if let Some(session) = varco_windows::Session::current()
                && let Ok((apps, _)) = session.desktop()
                && let Some(task) = apps
                    .iter()
                    .find(|t| t.app == "varco-notepad" && t.title == TITLE)
            {
                if !task.focused || first.is_some() {
                    let _ = session.activate(task.id);
                }
                return;
            }
            quick = true;
            quick_note().map(Some)
        }
        _ => {
            let file = if first.as_deref() == Some("--".as_ref()) {
                args.next()
            } else {
                first
            };
            file.ok_or_else(|| io::Error::other("Missing file"))
                .and_then(|path| Document::open(Path::new(&path)))
                .map(Some)
        }
    };
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-notepad".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(800.), px(600.)),
                cx,
            ))),
            window_min_size: Some(size(px(490.), px(280.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |w, cx| {
            w.set_window_title(if quick { TITLE } else { "Varco Editor" });
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                    .detach();
                Pad::new(loaded, quick, w, cx)
            })
        })
        .expect("open notepad");
        cx.activate(true);
    });
}

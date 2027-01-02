//! Applications is a separate Files window. All disk, network and picker work stays off the UI thread.
use crate::folder::display_size;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicU32, Ordering::Relaxed}};
use std::time::Duration;
use varco_documents::choose::{Choice, choose};
use varco_programs::appimage::{self, AppImage, Store};
use varco_programs::{self as programs, Kind, Program, bring::{self, Old}, flatpak};
use varco_ui::controls::{button, checkbox, danger, field, icon, plain, spinner};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

enum Page {
    /// What is installed, and whether programs of an older system can still be brought.
    Library(Vec<Program>, bool),
    Review(PathBuf, AppImage),
    Ready(AppImage, bool),
    /// A program that is a file of its own: an installer most of the time.
    Start(PathBuf),
    Remove(Program),
    /// The programs of the system that was here before, each with whether it is wanted.
    Bring(Vec<(Old, bool)>),
    /// What came back, with what is left to do, and what did not.
    Brought(Vec<Old>, Vec<(&'static str, String)>),
    /// What is done, and how much of it in thousandths where that is known.
    Busy(SharedString, Arc<AtomicU32>),
    Error(String),
    Exit,
}

struct Applications {
    page: Page,
    focus: FocusHandle,
    temporary: bool,
    search: Entity<InputState>,
    /// What Flathub has for the words of the search, each with its icon when it is here.
    found: Option<Result<Vec<(flatpak::Found, Option<PathBuf>)>, String>>,
    seeking: Task<()>,
    _told: Subscription,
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

fn library() -> io::Result<Page> {
    Ok(Page::Library(programs::list(), bring::any()))
}

fn picture(path: Option<&Path>, size: f32, p: &Palette) -> AnyElement {
    match path {
        Some(path) => img(path.to_path_buf()).flex_none().size(px(size)).object_fit(ObjectFit::Contain).into_any_element(),
        None => icon("package", size, p.text).into_any_element(),
    }
}

/// An app in a list: what it is, and what can be done with it.
fn line(glyph: AnyElement, name: String, note: String, p: &Palette) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .border_t_1()
        .border_color(p.line)
        .pt(px(12.))
        .child(glyph)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                .child(div().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(note)),
        )
}

fn review(store: Store, path: PathBuf) -> io::Result<Page> {
    if !appimage::matches(&path) && programs::executable(&path) { return Ok(Page::Start(path)) }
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
        label: impl Into<SharedString>,
        action: impl FnOnce(Store) -> io::Result<Page> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.long(label, |store, _| action(store), cx)
    }

    /// Work that says how far it is.
    fn long(
        &mut self,
        label: impl Into<SharedString>,
        action: impl FnOnce(Store, &AtomicU32) -> io::Result<Page> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (now, done) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        self.page = Page::Busy(label.into(), now.clone());
        cx.notify();
        let watched = now.clone();
        cx.spawn(async move |this, cx| while Arc::strong_count(&watched) > 1 {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let at = watched.load(Relaxed);
            if done.swap(at, Relaxed) != at && this.update(cx, |_, cx| cx.notify()).is_err() { break }
        }).detach();
        let task = cx.background_executor().spawn(async move {
            let temporary = std::env::var_os("VARCO_SESSION").is_some()
                && !std::fs::read_to_string("/proc/self/mounts")
                    .unwrap_or_default()
                    .contains(" /home/varco ext4 ");
            (Store::user().and_then(|store| action(store, &now)), temporary)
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

    fn older(&mut self, cx: &mut Context<Self>) {
        self.work("Looking for your programs…", |_| {
            let all = bring::found();
            if all.is_empty() { bring::answered()?; return library() }
            Ok(Page::Bring(all.into_iter().map(|old| (old, true)).collect()))
        }, cx)
    }

    fn bring(&mut self, cx: &mut Context<Self>) {
        let Page::Bring(all) = &self.page else { return };
        let wanted: Vec<_> = all.iter().filter(|(_, wanted)| *wanted).map(|(old, _)| old.clone()).collect();
        self.long("Bringing your programs…", move |_, now| {
            let (mut came, mut not) = (Vec::new(), Vec::new());
            let many = wanted.len().max(1) as f32;
            for (i, old) in wanted.into_iter().enumerate() {
                match old.bring(&|part| now.store(((i as f32 + part) / many * 1000.) as u32, Relaxed)) {
                    Ok(()) => came.push(old),
                    Err(error) => not.push((old.name, error.to_string())),
                }
            }
            // When nothing came, without the network for one, the question comes back the next time.
            if !came.is_empty() || not.is_empty() { bring::answered()?; }
            Ok(Page::Brought(came, not))
        }, cx)
    }

    fn library(&mut self, cx: &mut Context<Self>) {
        self.work("Loading applications…", |_| library(), cx)
    }

    /// Asks Flathub for the words in the field, once the typing rests.
    fn seek(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_owned();
        self.found = None;
        cx.notify();
        if words.is_empty() { self.seeking = Task::ready(()); return }
        self.seeking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(350)).await;
            let found = cx.background_executor().spawn(async move { flatpak::search(&words) }).await;
            let apps = found.as_ref().map(Clone::clone).unwrap_or_default();
            let shown = this.update(cx, |this, cx| {
                this.found = Some(found.map(|all| all.into_iter().map(|app| (app, None)).collect()).map_err(|e| e.to_string()));
                cx.notify();
            });
            if shown.is_err() { return }
            let pictures = cx.background_executor().spawn(async move {
                std::thread::scope(|scope| apps.iter().map(|app| scope.spawn(|| app.picture())).collect::<Vec<_>>().into_iter().map(|asked| asked.join().ok().flatten()).collect::<Vec<_>>())
            }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Ok(all)) = &mut this.found { for ((_, place), picture) in all.iter_mut().zip(pictures) { *place = picture; } }
                cx.notify();
            });
        });
    }

    /// What Flathub has, in the place of what is here.
    fn results(&self, apps: &[Program], base: Div, p: &Palette, cx: &Context<Self>) -> Div {
        let note = |text: String| div().max_w_full().text_color(p.muted).line_height(px(19.)).text_center().child(text);
        let all = match &self.found {
            None => return base.child(spinner("seeking", 24., p.muted)),
            Some(Err(error)) => return base.child(icon("wifi-off", 24., p.faint)).child(note(format!("Flathub could not be searched. {error}"))),
            Some(Ok(all)) if all.is_empty() => return base.child(note("Nothing on Flathub has this name.".into())),
            Some(Ok(all)) => all,
        };
        base.justify_start().children(all.iter().map(|(app, glyph)| {
            let here = apps.iter().any(|known| known.id.strip_prefix("flatpak:") == Some(&app.id));
            let (id, name, known) = (app.id.clone(), app.name.clone(), format!("flatpak:{}", app.id));
            let key = SharedString::from(format!("get-{id}"));
            line(picture(glyph.as_deref(), 32., p), app.name.clone(), app.summary.clone(), p)
                // Whether who made the app put it there. The rest is packed by others.
                .when(app.verified, |el| el.child(div().flex_none().flex().items_center().gap(px(4.)).text_size(px(size::SMALL)).text_color(p.muted).child(icon("circle-check", 14., p.success)).child("Verified")))
                .child(if here {
                    button(key, "Open", false, p).on_click(cx.listener(move |this, _, _, cx| this.open(known.clone(), cx)))
                } else {
                    button(key, "Install", true, p).on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.long(format!("Installing {name}…"), move |_, now| {
                            flatpak::install(&id, &|part| now.store((part * 1000.) as u32, Relaxed))?;
                            library()
                        }, cx)
                    }))
                })
        }))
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
                    None => library(),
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
            move |_| {
                programs::open(&id)?;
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
        let launch = |id: String| {
            button(SharedString::from(format!("open-{id}")), "Open", true, p)
                .on_click(cx.listener(move |this, _, _, cx| this.open(id.clone(), cx)))
        };
        match &self.page {
            Page::Busy(label, now) => {
                let now = now.load(Relaxed) as f32 / 1000.;
                base.child(spinner("working", 24., p.muted))
                    .child(note(label.to_string()))
                    .when(now > 0., |el| el.child(
                        div().w(px(260.)).h(px(4.)).rounded_full().bg(p.field).child(div().h_full().w(relative(now)).rounded_full().bg(p.accent)),
                    ))
            }
            Page::Exit => base,
            Page::Error(message) => base
                .child(icon("circle-x", 40., p.danger))
                .child(title("Couldn’t finish".into()))
                .child(note(message.clone()))
                .child(actions().child(back("My Apps")).child(pick())),
            Page::Library(apps, older) => {
                let base = base.child(field(&self.search, Some("search"), false, p).w_full().h(px(34.)));
                if !self.search.read(cx).value().trim().is_empty() {
                    return self.results(apps, base, p, cx);
                }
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
                        let about = [app.version.clone(), if app.bytes > 0 { display_size(app.bytes) } else { String::new() }];
                        let about = about.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("  ·  ");
                        line(picture(app.picture.as_deref(), 32., p), app.name.clone(), about, p)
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
                            .child(launch(app.id.clone()))
                    }))
                    .when(*older, |el| el.child(plain("older", "Bring programs of the system before…", p).on_click(cx.listener(|this, _, _, cx| this.older(cx)))))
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
                .child(actions().child(back("My Apps")).child(launch(format!("appimage:{}", app.id)))),
            Page::Bring(all) => {
                let none = !all.iter().any(|(_, wanted)| *wanted);
                base.justify_start()
                    .child(title("Bring your programs".into()))
                    .child(note("They were on the system before this one. Each is installed from Flathub and finds what it had. Your old folders stay as they are.".into()))
                    .children(all.iter().enumerate().map(|(i, (old, wanted))| {
                        let about = match (old.bytes, old.again) {
                            (0, again) => again.to_owned(),
                            (bytes, "") => format!("{} to copy", display_size(bytes)),
                            (bytes, again) => format!("{} to copy  ·  {again}", display_size(bytes)),
                        };
                        div().w_full().flex().items_center().gap(px(12.)).border_t_1().border_color(p.line).pt(px(10.))
                            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                                .child(div().font_weight(FontWeight::MEDIUM).child(old.name))
                                .child(div().text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted).child(about)))
                            .child(checkbox(("bring", i), "", *wanted, p).aria_label(old.name).on_click(cx.listener(move |this, _, _, cx| {
                                if let Page::Bring(all) = &mut this.page { all[i].1 = !all[i].1; }
                                cx.notify();
                            })))
                    }))
                    .child(actions()
                        .child(button("skip", "Skip", false, p).on_click(cx.listener(|this, _, _, cx| this.work("Loading applications…", |_| { bring::answered()?; library() }, cx))))
                        .child(button("bring", "Bring", true, p).when(none, |el| el.opacity(0.5)).on_click(cx.listener(move |this, _, _, cx| if !none { this.bring(cx) }))))
            }
            Page::Brought(came, not) => base
                .child(icon(if not.is_empty() { "circle-check" } else { "triangle-alert" }, 40., if not.is_empty() { p.success } else { p.warning }))
                .child(title(if not.is_empty() { "Your programs are here".into() } else { "Not everything came".into() }))
                .child(note(if came.is_empty() { "Your old folders are as they were.".into() } else { "Open them from Start.".into() }))
                .children(not.iter().map(|(name, error)| note(format!("{name} did not come. {error}"))))
                .children(came.iter().filter(|old| !old.again.is_empty()).map(|old| note(format!("{}: {}", old.name, old.again))))
                .child(actions().child(back("My Apps"))),
            Page::Start(path) => {
                let (name, file) = (path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path.clone());
                base.child(icon("rocket", 40., p.text))
                    .child(title(format!("Start {name}?")))
                    .child(div().flex().items_center().gap(px(8.)).child(icon("shield-alert", 18., p.warning)).child(
                        note("A program nobody has checked. It can read and change your files and use the network. Start it only if you trust where it comes from.".into()).flex_1().min_w_0().text_left(),
                    ))
                    .child(actions().child(button("cancel", "Cancel", false, p).on_click(cx.listener(|_, _, _, cx| cx.quit())))
                        .child(button("start", "Start", true, p).on_click(cx.listener(move |this, _, _, cx| {
                            let file = file.clone();
                            this.work("Starting…", move |_| { programs::start_file(&file)?; Ok(Page::Exit) }, cx)
                        }))))
            }
            Page::Remove(app) => {
                let app = app.clone();
                base.child(icon("trash",38.,p.danger)).child(title(format!("Remove {}?",app.name)))
                    .child(note(if app.kind == Kind::AppImage { format!("Removes the installed copy ({}) and its Start entry. Your download and personal data stay in place.",display_size(app.bytes)) }
                        else { "Removes the app, and the parts that no other app uses. What you made with it stays in place.".into() }))
                    .child(actions().child(back("Cancel")).child(danger("remove","Remove",p).on_click(cx.listener(move|this,_,_,cx|{
                        let id = app.id.clone();
                        this.work("Removing…", move |_| { programs::remove(&id)?; library() }, cx)
                    }))))
            }
        }
    }
}

impl Render for Applications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let busy = matches!(self.page, Page::Busy(..));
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
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if matches!(this.page, Page::Busy(..)) {
                    return;
                }
                if event.keystroke.modifiers.control && event.keystroke.key == "w" {
                    cx.quit();
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" {
                    if matches!(this.page, Page::Bring(_)) {
                        // Left without an answer, it asks again the next time.
                        cx.quit()
                    } else if matches!(this.page, Page::Library(..)) && !this.search.read(cx).value().is_empty() {
                        this.search.update(cx, |input, cx| input.set_value("", window, cx));
                        this.seek(cx)
                    } else if matches!(this.page, Page::Library(..) | Page::Start(_)) {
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

/// The question after this system took the place of another.
pub fn ask() { open(Applications::older) }

pub fn show(path: Option<PathBuf>, error: Option<String>) {
    open(move |apps, cx| {
        if let Some(message) = error {
            apps.page = Page::Error(message)
        } else if let Some(path) = path {
            apps.work("Checking file…", move |s| review(s, path), cx)
        } else {
            apps.library(cx)
        }
    })
}

fn open(first: impl FnOnce(&mut Applications, &mut Context<Applications>) + 'static) {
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
                    weak.read_with(cx, |this, _| !matches!(this.page, Page::Busy(..)))
                        .unwrap_or(true)
                });
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Flathub for an app"));
                let told = cx.subscribe(&search, |this: &mut Applications, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { this.seek(cx) });
                let mut apps = Applications {
                    page: Page::Exit,
                    focus,
                    temporary: false,
                    search,
                    found: None,
                    seeking: Task::ready(()),
                    _told: told,
                };
                first(&mut apps, cx);
                apps
            })
        })
        .expect("open My Apps");
        cx.activate(true);
    });
}

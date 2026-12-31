//! What opens over the windows from the panel or a key, one at a time. It covers the rest of the
//! display, so that a click beside it closes it, and takes the keyboard until then.

use std::{path::PathBuf, process::Command, sync::{Mutex, PoisonError}};

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::{apps, start::{self, Start}};
use varco_ui::controls::{Pressed, icon, menu_row, panel, reachable, rule};
use varco_ui::theme::{self, Palette, size};
use varco_windows::Session;

use crate::{bar, center::Center, desk::{self, desk}, quick::Quick};

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Start,
    Quick,
    Center,
    Power,
    /// Every window, when the panel has no room for them.
    Windows,
    /// The menu of a window's button at that place of the panel, and of a pinned application's.
    Window(u64, Pixels),
    App(String, Pixels),
    Desktop(Point<Pixels>),
    File(PathBuf, Point<Pixels>),
}

enum Content { Start(Entity<Start>), Quick(Entity<Quick>), Center(Entity<Center>), Menu }

struct Overlay { popup: Popup, content: Content, focus: FocusHandle, started: bool, pressed: Pressed, _follow: Subscription }

static SHOWN: Mutex<&str> = Mutex::new("");

/// The name of what is open, once it is drawn. For the checks of the session.
pub fn shown() -> &'static str { *SHOWN.lock().unwrap_or_else(PoisonError::into_inner) }

fn show(name: &'static str) { *SHOWN.lock().unwrap_or_else(PoisonError::into_inner) = name; }

/// Closes what is open; opens `popup` unless it was that.
pub fn toggle(popup: Popup, display: Option<DisplayId>, cx: &mut App) {
    let open = close(cx);
    if open.as_ref() == Some(&popup) { return }
    let shared = desk(cx);
    // Both open where the notifications float. Quick settings leaves them in the list, still counted.
    if matches!(popup, Popup::Center | Popup::Quick) {
        shared.update(cx, |desk, cx| {
            if popup == Popup::Center { desk.unread = 0; }
            desk.toasts.clear();
            cx.notify();
        });
        crate::float::toasts(cx);
    }
    let options = WindowOptions {
        titlebar: None, display_id: display, app_id: Some("varco-popup".into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::default())),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: format!("varco-{}", popup.name()), layer: Layer::Overlay, anchor: Anchor::all(), exclusive_zone: Some(px(0.)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive, ..Default::default()
        }),
        ..Default::default()
    };
    let kind = popup.clone();
    let opened = cx.open_window(options, move |window, cx| {
        let content = match kind {
            Popup::Start => {
                let desk = shared.read(cx);
                let (apps, session) = (desk.apps.clone(), desk.offer());
                let look = shared.clone();
                Content::Start(cx.new(|cx| {
                    // The view asks for its colours while it draws, when the desk may be read.
                    let colours = std::rc::Rc::new(std::cell::Cell::new(look.read(cx).palette()));
                    let seen = colours.clone();
                    cx.observe(&look, move |_: &mut Start, desk, cx| { seen.set(desk.read(cx).palette()); cx.notify(); }).detach();
                    Start::new(apps, session, move |_| colours.get(), |what, _, cx| match what {
                        start::Ask::Close => { close(cx); }
                        what => desk::ask(what, cx),
                    }, window, cx)
                }))
            }
            Popup::Quick => Content::Quick(cx.new(Quick::new)),
            Popup::Center => Content::Center(cx.new(Center::new)),
            _ => Content::Menu,
        };
        cx.new(|cx| {
            let focus = cx.focus_handle();
            if !matches!(content, Content::Start(_)) { focus.focus(window, cx); }
            Overlay { popup: kind, content, focus, started: false, pressed: Pressed::default(), _follow: cx.observe(&shared, |_, _, cx| cx.notify()) }
        })
    });
    match opened {
        Ok(window) => desk(cx).update(cx, |desk, cx| { desk.popup = Some((popup, window.into())); cx.notify(); }),
        Err(error) => eprintln!("Could not open {popup:?}: {error}"),
    }
}

/// What was open.
pub fn close(cx: &mut App) -> Option<Popup> {
    let shared = desk(cx);
    let (popup, window) = shared.update(cx, |desk, cx| { cx.notify(); desk.popup.take() })?;
    show("");
    if popup == Popup::Start { desk::find_apps(cx); }
    desk::shut(window, cx);
    Some(popup)
}

impl Popup {
    fn name(&self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Quick => "quick",
            Self::Center => "notifications",
            Self::Power => "power",
            _ => "menu",
        }
    }
}

/// A row that closes the menu and then acts.
fn row(id: &'static str, glyph: &'static str, name: &'static str, key: &str, p: &Palette, act: impl Fn(&mut App) + 'static) -> Stateful<Div> {
    menu_row(id, Some(glyph), name, key, p).h(px(34.)).on_click(move |_, _, cx| { close(cx); act(cx); })
}

fn folder(cx: &mut App) {
    let made = desk::desktop_folder().ok_or_else(|| std::io::Error::other("There is no Desktop folder")).and_then(|dir| {
        std::fs::create_dir_all(&dir)?;
        (1..).map(|n| dir.join(if n == 1 { "New folder".to_owned() } else { format!("New folder {n}") })).find(|path| !path.exists())
            .map_or(Ok(()), std::fs::create_dir)
    });
    desk::launch(made, cx);
}

impl Overlay {
    fn menu(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let menu = panel(p).w(px(250.)).p(px(6.)).text_size(px(13.));
        let title = |text: String| div().flex_none().truncate().px(px(10.)).py(px(7.)).text_size(px(size::SMALL)).font_weight(FontWeight::MEDIUM).text_color(p.muted).child(text);
        let pin = |id: String| {
            let kept = desk.prefs.pins.contains(&id);
            row("pin", if kept { "pin-off" } else { "pin" }, if kept { "Remove from the panel" } else { "Keep in the panel" }, "", p,
                move |cx| desk::change(cx, |prefs| { prefs.toggle_pin(&id); }))
        };
        match &self.popup {
            Popup::App(id, _) => {
                let Some(app) = desk.apps.iter().find(|app| app.id == *id).cloned() else { return menu.child(title("No longer installed".into())) };
                menu.child(title(app.name.clone())).child(row("open", "external-link", "Open", "", p, move |cx| desk::launch(app.open(), cx))).child(pin(id.clone()))
            }
            Popup::Window(id, _) => {
                let id = *id;
                let Some(task) = desk.tasks.iter().find(|task| task.id == id) else { return menu.child(title("This window is closed".into())) };
                let hidden = task.minimized;
                let app = desk.app_of(&task.app).cloned();
                let known = app.as_ref().map(|app| app.id.clone());
                menu.child(title(task.title.clone()))
                    .children(app.map(|app| row("new", "square-plus", "Open another", "", p, move |cx| desk::launch(app.open(), cx))))
                    .children(known.map(pin)).child(rule(p))
                    .child(if hidden { row("show", "maximize", "Show", "", p, move |cx| desk::windows(cx, move |session| session.activate(id))) }
                        else { row("hide", "minus", "Minimize", "Super+↓", p, move |cx| desk::windows(cx, move |session| session.hide(id))) })
                    .child(row("close", "x", "Close", "Alt+F4", p, move |cx| desk::windows(cx, move |session| session.close(id))))
            }
            Popup::Windows => {
                let tasks = desk.tasks.clone();
                menu.w(px(330.)).max_h(px(460.)).child(title(format!("{} windows", tasks.len())))
                    .child(div().id("windows").flex_1().min_h_0().overflow_y_scroll().children(tasks.into_iter().map(|task| {
                        let image = desk.app_of(&task.app).map_or_else(|| varco_ui::controls::app_icon(&task.app, 20.).into_any_element(), |app| bar::picture(app, 20.));
                        let hover = p.hover;
                        reachable(div().id(("window", task.id)).role(Role::MenuItem).aria_label(task.title.clone()), p).flex().items_center().gap(px(10.)).h(px(36.)).px(px(10.)).rounded(px(7.))
                            .hover(move |s| s.bg(hover)).child(image)
                            .child(div().flex_1().min_w_0().truncate().when(task.minimized, |el| el.text_color(p.muted)).child(task.title.clone()))
                            .on_click(move |_, _, cx| { close(cx); if !task.focused || task.minimized { let id = task.id; desk::windows(cx, move |session| session.activate(id)) } })
                    })))
            }
            Popup::File(path, _) => {
                let (file, inside) = (path.clone(), path.clone());
                menu.child(title(path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()))
                    .child(row("open", "external-link", "Open", "", p, move |cx| desk::launch(apps::open_path(&file), cx)))
                    .child(row("where", "folder-open", "Show in Files", "", p, move |cx| if let Some(dir) = inside.parent() { desk::launch(apps::open_path(dir), cx) }))
            }
            _ => {
                let shot = matches!(desk.session, Some(Session::Niri));
                menu.child(row("folder", "folder-plus", "New folder", "", p, folder))
                    .child(row("files", "folder", "Open Files", "Super+E", p, |cx| desk::launch(apps::start(Command::new("varco-files")), cx)))
                    .child(row("terminal", "terminal", "Open Terminal", "Super+Enter", p, |cx| desk::launch(apps::start(Command::new("varco-terminal")), cx)))
                    .when(shot, |menu| menu.child(row("shot", "camera", "Take a screenshot", "Print", p, |cx| desk::windows(cx, Session::screenshot))))
                    .child(rule(p))
                    .child(row("wall", "wallpaper", "Change the background", "", p, |cx| desk::launch(start::settings("appearance"), cx)))
                    .child(row("settings", "settings", "Settings", "Super+I", p, |cx| desk::launch(start::settings(""), cx)))
            }
        }
    }

    fn power(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let open = desk.tasks.len();
        let offer = desk.offer();
        let hover = p.hover;
        let choice = |id: &'static str, glyph: &'static str, name: &'static str, what: start::Ask| {
            reachable(div().id(id).role(Role::Button).aria_label(name), p).flex().flex_col().items_center().justify_center().gap(px(10.)).w(px(96.)).h(px(92.)).rounded(px(size::FLOAT))
                .hover(move |s| s.bg(hover)).child(icon(glyph, 26., p.text)).child(name)
                .on_click(move |_, _, cx| desk::ask(what.clone(), cx))
        };
        panel(p).items_center().gap(px(14.)).p(px(24.)).rounded(px(size::FLOAT + 4.))
            .child(div().text_size(px(size::TITLE)).font_weight(FontWeight::SEMIBOLD).child("Leave the desktop"))
            .when(open > 0, |el| el.child(div().text_color(p.muted).child(match open {
                1 => "One window is open. Save your work before ending the session.".to_owned(),
                _ => format!("{open} windows are open. Save your work before ending the session."),
            })))
            .child(div().flex().gap(px(6.))
                .when(offer.lock, |el| el.child(choice("lock", "lock", "Lock", start::Ask::Lock)))
                .when(offer.log_out, |el| el.child(choice("log-out", "log-out", "Log out", start::Ask::LogOut)))
                .children(offer.power.iter().enumerate().map(|(i, (name, glyph))| choice(name, glyph, name, start::Ask::Power(i)))))
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let (p, bottom) = { let desk = shared.read(cx); (desk.palette(), desk.prefs.bottom) };
        theme::apply(&p, cx);
        show(self.popup.name());
        // Tab begins at the first control, also before anything had the focus.
        if !std::mem::replace(&mut self.started, true) && window.focused(cx).is_none() { self.focus.focus(window, cx); }
        let (wide, high) = (window.viewport_size().width, window.viewport_size().height);
        let gap = px(8.);
        let float = |el: Div| el.absolute().occlude().overflow_hidden().rounded(px(size::FLOAT)).border_1().border_color(p.line).bg(p.page).shadow(varco_ui::controls::shadow(&p));
        let edge = |el: Div| if bottom { el.bottom(gap) } else { el.top(gap) };
        let content = match &self.content {
            Content::Start(view) => edge(float(div())).left(gap).w(px(start::WIDTH).min(wide - gap * 2.)).h(px(start::HEIGHT).min(high - gap * 2.)).child(view.clone()),
            Content::Quick(view) => edge(float(div())).right(gap).w(px(360.)).max_h(high - gap * 2.).child(view.clone()),
            Content::Center(view) => edge(float(div())).right(gap).w(px(392.)).h(px(680.).min(high - gap * 2.)).child(view.clone()),
            Content::Menu => match &self.popup {
                Popup::Power => div().absolute().inset_0().flex().items_center().justify_center().bg(black().opacity(0.38)).child(self.power(&p, cx)),
                Popup::Desktop(at) | Popup::File(_, at) => {
                    // The background begins behind the panel, this beside it.
                    let at = if bottom { *at } else { point(at.x, at.y - px(bar::HEIGHT)) };
                    div().child(anchored().position(at).snap_to_window_with_margin(gap).child(self.menu(&p, cx)))
                }
                Popup::Window(_, x) | Popup::App(_, x) => edge(div().absolute()).left((*x - px(125.)).max(gap).min(wide - px(258.))).child(self.menu(&p, cx)),
                _ => edge(div().absolute()).left(gap).child(self.menu(&p, cx)),
            },
        };
        div().id("overlay").child(varco_ui::titlebar::pointer_watch()).track_focus(&self.focus).relative().size_full().text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.pressed.here(event) { return cx.stop_propagation() }
                match event.keystroke.key.as_str() {
                    "escape" => { close(cx); }
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" | "down" | "right" => window.focus_next(cx),
                    "up" | "left" => window.focus_prev(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| { close(cx); })
            .on_mouse_down(MouseButton::Right, |_, _, cx| { close(cx); })
            .child(content)
    }
}

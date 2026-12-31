//! What opens over the windows from the panel or a key, one at a time. It covers the rest of the
//! display, so that a click beside it closes it, and takes the keyboard until then.

use std::{path::PathBuf, process::Command, sync::{Mutex, PoisonError}};

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::{apps::{self, Program}, start::{self, Start}};
use varco_ui::controls::{Pressed, icon, menu_row, panel, row as line, rule, veil};
use varco_ui::{menu, theme::{self, Palette, size}};
use varco_windows::{Session, Task};

use crate::{bar, center::Center, desk::{self, Desk, desk}, quick::Quick};

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Start,
    Quick,
    Center,
    Power,
    /// Every window.
    Windows,
    /// The applications the panel has no room for, over that place of it.
    More(Vec<String>, Pixels),
    /// The windows of an application and what can be done with it.
    App(String, Pixels),
    Desktop(Point<Pixels>),
    File(PathBuf, Point<Pixels>),
}

enum Content { Start(Entity<Start>), Quick(Entity<Quick>), Center(Entity<Center>), Menu }

struct Overlay { popup: Popup, content: Content, focus: FocusHandle, first: FocusHandle, started: bool, pressed: Pressed, _follow: Subscription }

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
            let (focus, first) = (cx.focus_handle(), cx.focus_handle().tab_stop(true));
            // The ways to leave wait for Enter on the first one.
            cx.observe_window_activation(window, |_, window, cx| if window.is_window_active() { desk(cx).update(cx, |desk, _| desk.asked.clear()) }).detach();
            if kind == Popup::Power { first.focus(window, cx) } else if !matches!(content, Content::Start(_)) { focus.focus(window, cx) }
            Overlay { popup: kind, content, focus, first, started: false, pressed: Pressed::default(), _follow: cx.observe(&shared, |_, _, cx| cx.notify()) }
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
    let (popup, window) = shared.update(cx, |desk, cx| { cx.notify(); desk.asked.clear(); desk.popup.take() })?;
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
    menu_row(id, Some(glyph), name, key, p).on_click(move |_, _, cx| { close(cx); act(cx); })
}

/// A window by its title: a click brings it in front, the cross or the middle button closes it.
fn window_row(task: &Task, app: Option<&Program>, image: AnyElement, p: &Palette) -> Stateful<Div> {
    // Its picture already says the application.
    let title = app.and_then(|app| task.title.strip_suffix(&format!(" - {}", app.name))).unwrap_or(&task.title).to_owned();
    let (id, here, hover) = (task.id, task.focused && !task.minimized, p.selected);
    let shut = move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| desk::windows(cx, move |session| session.close(id));
    line(("window", id), false, p).role(Role::MenuItem).aria_label(title.clone()).group("window").h(px(size::CONTROL)).pr(px(4.)).child(image)
        .child(div().flex_1().min_w_0().truncate().when(here, |el| el.font_weight(FontWeight::MEDIUM)).when(task.minimized, |el| el.text_color(p.muted)).child(title))
        .child(div().id(("close", id)).role(Role::Button).aria_label("Close").flex().flex_none().items_center().justify_center().size(px(24.)).rounded(px(size::RADIUS)).opacity(0.)
            .group_hover("window", |s| s.opacity(1.)).hover(move |s| s.bg(hover)).child(icon("x", 14., p.muted))
            .on_click(move |_, _, cx| { cx.stop_propagation(); desk::windows(cx, move |session| session.close(id)); }))
        .on_mouse_down(MouseButton::Middle, shut)
        .on_key_down(move |event, _, cx| if event.keystroke.key == "delete" { cx.stop_propagation(); desk::windows(cx, move |session| session.close(id)); })
        .on_click(move |_, _, cx| { close(cx); if !here { desk::windows(cx, move |session| session.activate(id)) } })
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
        let menu = panel(p).w(px(256.)).p(px(5.));
        let title = |text: String| div().flex_none().truncate().px(px(10.)).py(px(6.)).text_size(px(size::SMALL)).text_color(p.muted).child(text);
        let picture = |app: Option<&Program>, key: &str| app.map_or_else(|| varco_ui::controls::app_icon(key, 16.).into_any_element(), |app| bar::picture(app, 16.));
        let list = |rows: Vec<Stateful<Div>>| div().id("windows").flex().flex_col().flex_shrink_1().min_h_0().overflow_y_scroll().children(rows);
        match &self.popup {
            Popup::App(key, _) => {
                let slots = bar::slots(&desk.apps, &desk.prefs.pins, &desk.tasks);
                let app = desk.apps.iter().find(|app| app.id == *key).cloned();
                let tasks = slots.into_iter().find(|slot| slot.key == *key).map(|slot| slot.tasks).unwrap_or_default();
                let none = tasks.is_empty();
                if none && app.is_none() { return menu.child(title("No longer installed".into())) }
                let id = app.as_ref().map(|app| app.id.clone());
                menu.max_h(px(460.)).when(!none, |menu| menu.child(list(tasks.iter().map(|task| window_row(task, app.as_ref(), picture(app.as_ref(), key), p)).collect())))
                    .when(!none && app.is_some(), |menu| menu.child(rule(p)))
                    .children(app.clone().map(|app| row("open", if none { "external-link" } else { "square-plus" }, if none { "Open" } else { "Open another" }, "", p, move |cx| desk::launch(app.open(), cx))))
                    .children(id.map(|id| {
                        let kept = desk.prefs.pins.contains(&id);
                        row("pin", if kept { "pin-off" } else { "pin" }, if kept { "Remove from the panel" } else { "Keep in the panel" }, "", p,
                            move |cx| desk::change(cx, |prefs| { prefs.toggle_pin(&id); }))
                    }))
            }
            Popup::More(keys, _) => {
                let slots = bar::slots(&desk.apps, &desk.prefs.pins, &desk.tasks);
                let rows = slots.iter().filter(|slot| keys.contains(&slot.key)).flat_map(|slot| {
                    let app = slot.app.map(|at| &desk.apps[at]);
                    if let (true, Some(app)) = (slot.tasks.is_empty(), app) {
                        let opened = app.clone();
                        return vec![line(SharedString::from(format!("open-{}", app.id)), false, p).role(Role::MenuItem).aria_label(app.name.clone()).h(px(size::CONTROL))
                            .child(bar::picture(app, 16.)).child(div().flex_1().min_w_0().truncate().child(app.name.clone()))
                            .on_click(move |_, _, cx| { close(cx); desk::launch(opened.open(), cx) })]
                    }
                    slot.tasks.iter().map(|task| window_row(task, app, picture(app, &slot.key), p)).collect()
                }).collect();
                menu.max_h(px(460.)).child(list(rows))
            }
            Popup::Windows => match desk.tasks.as_slice() {
                [] => menu.child(title("No window is open".into())),
                tasks => menu.max_h(px(460.)).child(list(tasks.iter().map(|task| window_row(task, desk.app_of(&task.app), picture(desk.app_of(&task.app), &task.app), p)).collect())),
            },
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
                    .when(shot, |menu| menu.child(row("shot", "camera", "Take a screenshot", "Print", p, desk::screenshot)))
                    .child(rule(p))
                    .child(row("wall", "wallpaper", "Change the background", "", p, |cx| desk::launch(start::settings("appearance"), cx)))
                    .child(row("settings", "settings", "Settings", "Super+I", p, |cx| desk::launch(start::settings(""), cx)))
            }
        }
    }

    /// The ways to leave: name, icon, key and what it asks.
    fn ways(desk: &Desk) -> Vec<(&'static str, &'static str, &'static str, start::Ask)> {
        let offer = desk.offer();
        let mut ways = Vec::new();
        if offer.lock { ways.push(("Lock", "lock", "L", start::Ask::Lock)); }
        if offer.log_out { ways.push(("Log out", "log-out", "O", start::Ask::LogOut)); }
        ways.extend(offer.power.iter().enumerate().map(|(i, (name, glyph))| (*name, *glyph, match *name { "Suspend" => "S", "Restart" => "R", _ => "D" }, start::Ask::Power(i))));
        ways
    }

    fn power(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let words = |n: usize| ["Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"].get(n - 2).map_or_else(|| n.to_string(), |word| (*word).to_owned());
        panel(p).w(px(340.)).p(px(8.))
            .child(div().px(px(12.)).pt(px(10.)).pb(px(2.)).text_size(px(size::TITLE)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Leave the desktop"))
            .child(div().px(px(12.)).pb(px(10.)).line_height(px(18.)).text_color(p.muted).child(match desk.tasks.len() {
                0 => "No window is open.".to_owned(),
                1 => "One window is open: save your work first.".to_owned(),
                n => format!("{} windows are open: save your work first.", words(n)),
            }))
            .children(Self::ways(desk).into_iter().enumerate().map(|(i, (name, glyph, letter, what))| {
                let here = p.selected;
                line(name, false, p).focus(move |s| s.bg(here)).when(i == 0, |el| el.track_focus(&self.first)).role(Role::Button).aria_label(name).h(px(36.)).px(px(12.)).gap(px(14.)).child(icon(glyph, 16., p.text)).child(div().flex_1().child(name)).child(varco_ui::controls::key(letter, p))
                    .on_click(move |_, _, cx| desk::ask(what.clone(), cx))
            }))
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
        let float = || panel(&p).absolute().overflow_hidden();
        let edge = |el: Div| if bottom { el.bottom(gap) } else { el.top(gap) };
        let (most, room) = (high - gap * 2., wide - gap * 2.);
        // Over its button, inside the display.
        let over = |x: Pixels| edge(div().absolute()).left((x - px(128.)).min(wide - px(256.) - gap).max(gap));
        let content = match &self.content {
            Content::Start(view) => edge(float()).left(gap).w(px(start::WIDTH).min(room)).max_h(px(start::HEIGHT).min(most)).child(view.clone()),
            Content::Quick(view) => edge(float()).right(gap).w(px(328.).min(room)).max_h(most).child(view.clone()),
            Content::Center(view) => edge(float()).right(gap).w(px(340.).min(room)).max_h(most).child(view.clone()),
            Content::Menu => match &self.popup {
                Popup::Power => veil().child(self.power(&p, cx)),
                Popup::Desktop(at) | Popup::File(_, at) => {
                    // The background begins behind the panel, this beside it.
                    let at = if bottom { *at } else { point(at.x, at.y - px(bar::HEIGHT)) };
                    div().child(anchored().position(at).snap_to_window_with_margin(gap).child(self.menu(&p, cx)))
                }
                Popup::App(_, x) | Popup::More(_, x) => over(*x).child(self.menu(&p, cx)),
                _ => edge(div().absolute()).left(gap).child(self.menu(&p, cx)),
            },
        };
        div().id("overlay").child(varco_ui::titlebar::pointer_watch()).track_focus(&self.focus).relative().size_full().text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if menu::is_open(window, cx) { return }
                if !this.pressed.here(event) { return cx.stop_propagation() }
                // The letters beside the ways to leave. Held down, a key asks for nothing.
                if this.popup == Popup::Power && !event.is_held && !event.keystroke.modifiers.modified() {
                    let way = Self::ways(desk(cx).read(cx)).into_iter().find(|(_, _, letter, _)| letter.eq_ignore_ascii_case(&event.keystroke.key));
                    if let Some((.., what)) = way { cx.stop_propagation(); return desk::ask(what, cx) }
                }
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
            .children(menu::layer(window, cx, &p))
    }
}

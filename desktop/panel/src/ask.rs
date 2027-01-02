//! Questions of the system over the windows, one at a time: a password for what needs an administrator,
//! and what of the screen a program may see. A click beside them is no answer.
use std::{collections::VecDeque, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::*;
use varco_ui::controls::{app_icon, button, dialog, field, heading, icon, row};
use varco_ui::theme::{self, Palette, size};

use crate::{bar, desk::{desk, shut}};

#[derive(Clone, Debug, PartialEq)]
pub enum Source { Screen(String), Window(u64) }

pub enum Ask {
    Password { message: String, user: String, wrong: Option<String>, answer: async_channel::Sender<Option<String>> },
    /// Dropped without an answer, it is no.
    Screen { app: String, screens: bool, windows: bool, answer: async_channel::Sender<Source> },
    /// The password is no longer wanted.
    Withdrawn,
    Sharing { path: String, app: String, stop: Box<dyn Fn() + Send + Sync> },
    Over(String),
}

/// A picture of the screen that a program has now.
pub struct Share { path: String, pub app: String, stop: Box<dyn Fn() + Send + Sync> }

#[derive(Default)]
struct Open { waiting: VecDeque<Ask>, window: Option<AnyWindowHandle>, secret: bool, shares: Vec<Share> }

impl Global for Open {}

pub fn shares(cx: &App) -> &[Share] { cx.try_global::<Open>().map_or(&[], |open| &open.shares) }

/// The name of a program from what the portal knows of it, which may be nothing.
fn name(app: &str, cx: &App) -> String {
    desk(cx).read(cx).apps.iter().find(|known| known.id == app).map(|known| known.name.clone()).unwrap_or_else(|| if app.is_empty() { "A program".into() } else { app.into() })
}

/// Hears the questions until the panel ends.
pub fn follow(asked: async_channel::Receiver<Ask>, cx: &mut App) {
    cx.set_global(Open::default());
    cx.spawn(async move |cx| while let Ok(ask) = asked.recv().await { cx.update(|cx| heard(ask, cx)); }).detach();
}

fn heard(ask: Ask, cx: &mut App) {
    match ask {
        Ask::Withdrawn => {
            let open = cx.global_mut::<Open>();
            if open.secret { return next(cx) }
            if let Some(i) = open.waiting.iter().position(|ask| matches!(ask, Ask::Password { .. })) { open.waiting.remove(i); }
            return;
        }
        Ask::Sharing { path, app, stop } => {
            let app = name(&app, cx);
            cx.global_mut::<Open>().shares.push(Share { path, app, stop });
        }
        Ask::Over(path) => {
            let open = cx.global_mut::<Open>();
            // The program ended it: niri hears it too.
            let (over, rest) = std::mem::take(&mut open.shares).into_iter().partition::<Vec<_>, _>(|share| share.path == path);
            open.shares = rest;
            for share in over { cx.background_executor().spawn(async move { (share.stop)() }).detach(); }
            desk(cx).update(cx, |desk, _| desk.over(path));
        }
        ask => {
            cx.global_mut::<Open>().waiting.push_back(ask);
            if cx.global::<Open>().window.is_none() { next(cx); }
        }
    }
    desk(cx).update(cx, |_, cx| cx.notify());
}

/// Stops every program that sees the screen.
pub fn stop(cx: &mut App) {
    let paths: Vec<_> = shares(cx).iter().map(|share| share.path.clone()).collect();
    for path in paths { heard(Ask::Over(path), cx); }
}

fn next(cx: &mut App) {
    let open = cx.global_mut::<Open>();
    if let Some(window) = open.window.take() { shut(window, cx); }
    let open = cx.global_mut::<Open>();
    open.secret = false;
    let Some(ask) = open.waiting.pop_front() else { return };
    open.secret = matches!(ask, Ask::Password { .. });
    crate::popup::close(cx);
    let options = WindowOptions {
        titlebar: None, app_id: Some("varco-popup".into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::default())),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "varco-question".into(), layer: Layer::Overlay, anchor: Anchor::all(), exclusive_zone: Some(px(0.)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive, ..Default::default()
        }),
        ..Default::default()
    };
    match cx.open_window(options, move |window, cx| cx.new(|cx| Question::new(ask, window, cx))) {
        Ok(window) => cx.global_mut::<Open>().window = Some(window.into()),
        Err(error) => eprintln!("Could not ask: {error}"),
    }
}

struct Question { ask: Ask, secret: Entity<InputState>, focus: FocusHandle, chosen: Option<Source>, screens: Vec<(String, String)>, _heard: Subscription }

impl Question {
    fn new(ask: Ask, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let secret = cx.new(|cx| InputState::new(window, cx).placeholder("Password").masked(true));
        let heard = cx.subscribe_in(&secret, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.yes(cx),
            _ => cx.notify(),
        });
        let focus = cx.focus_handle();
        let mut screens = Vec::new();
        if matches!(ask, Ask::Password { .. }) { secret.update(cx, |input, cx| input.focus(window, cx)); } else {
            focus.focus(window, cx);
            let read = desk(cx).read(cx).session.and_then(|session| session.every_display(std::path::Path::new("")).ok()).unwrap_or_default();
            screens = read.into_iter().filter(|display| display.on).map(|display| (display.plug, display.label)).collect();
        }
        let chosen = match (&ask, screens.as_slice()) { (Ask::Screen { screens: true, .. }, [(plug, _)]) => Some(Source::Screen(plug.clone())), _ => None };
        Self { ask, secret, focus, chosen, screens, _heard: heard }
    }

    fn yes(&mut self, cx: &mut Context<Self>) {
        match &self.ask {
            Ask::Password { answer, .. } => { let _ = answer.try_send(Some(self.secret.read(cx).value().to_string())); }
            Ask::Screen { answer, .. } => {
                let Some(source) = self.chosen.clone() else { return };
                let answer = answer.clone();
                // Once this is gone from the picture.
                cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(150)).await; let _ = answer.try_send(source); }).detach();
            }
            _ => {}
        }
        cx.defer(next);
    }

    fn no(&mut self, cx: &mut Context<Self>) {
        if let Ask::Password { answer, .. } = &self.ask { let _ = answer.try_send(None); }
        cx.defer(next);
    }

    fn sources(&self, screens: bool, windows: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let desk = desk(cx).read(cx);
        let line = |id: ElementId, face: AnyElement, name: String, source: Source| {
            row(id, self.chosen.as_ref() == Some(&source), p).child(face).child(div().flex_1().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    this.chosen = Some(source.clone());
                    if event.click_count() > 1 { this.yes(cx) }
                    cx.notify();
                }))
        };
        let displays = self.screens.iter().enumerate().map(|(i, (plug, label))| {
            let name = if self.screens.len() == 1 { "The whole screen".into() } else { label.clone() };
            line(("screen", i).into(), icon("monitor", 16., p.muted).into_any_element(), name, Source::Screen(plug.clone()))
        });
        let tasks = desk.tasks.iter().filter(|task| !task.minimized).map(|task| {
            let app = desk.apps.iter().find(|app| app.owns(&task.app));
            line(("window", task.id).into(), app.map_or_else(|| app_icon(&task.app, 16.).into_any_element(), |app| bar::picture(app, 16.)), task.title.clone(), Source::Window(task.id))
        });
        div().flex().flex_col().gap(px(1.)).max_h(px(320.))
            .children(screens.then(|| div().flex().flex_col().gap(px(1.)).children(displays)))
            .children((windows && !desk.tasks.is_empty()).then(|| div().flex().flex_col().gap(px(1.)).child(heading("Windows", p).pt(px(8.)).pb(px(2.))).children(tasks)))
    }
}

impl Render for Question {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = desk(cx).read(cx).palette();
        theme::apply(&p, cx);
        let cancel = button("no", "Cancel", false, &p).on_click(cx.listener(|this, _, _, cx| this.no(cx)));
        let plate = match &self.ask {
            Ask::Password { message, user, wrong, .. } => {
                let ready = !self.secret.read(cx).value().is_empty();
                let inside = div().flex().flex_col().gap(px(6.))
                    .child(field(&self.secret, Some("key-round"), self.secret.read(cx).focus_handle(cx).is_focused(window), &p))
                    .child(div().min_h(px(16.)).text_size(px(size::SMALL)).text_color(if wrong.is_some() { p.danger } else { p.muted })
                        .child(wrong.clone().unwrap_or_else(|| format!("The password of {user}"))));
                dialog("Your password is needed", message.clone(), Some(inside.into_any_element()), [cancel,
                    button("yes", "Continue", ready, &p).on_click(cx.listener(|this, _, _, cx| this.yes(cx)))], &p)
            }
            Ask::Screen { app, screens, windows, .. } => {
                let title = format!("{} wants to see the screen", name(app, cx));
                dialog(title, "Choose what it may see. An icon in the panel shows while it does, and stops it.", Some(self.sources(*screens, *windows, &p, cx).into_any_element()), [cancel,
                    button("yes", "Share", self.chosen.is_some(), &p).on_click(cx.listener(|this, _, _, cx| this.yes(cx)))], &p)
            }
            _ => div(),
        };
        div().id("question").child(varco_ui::titlebar::pointer_watch()).track_focus(&self.focus).relative().size_full().text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.no(cx),
                    "enter" if matches!(this.ask, Ask::Screen { .. }) => this.yes(cx),
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(plate)
    }
}

/// Serves who asks: the portal and polkit. Without a login session nobody can be asked for a password.
pub fn serve(ask: async_channel::Sender<Ask>, cx: &App) {
    cx.background_executor().spawn(async move {
        match crate::agent::serve(ask) {
            // Its thread answers as long as the panel runs.
            Ok(bus) => std::mem::forget(bus),
            Err(error) => eprintln!("What needs an administrator will be refused: {error}"),
        }
    }).detach();
}

pub fn words(cx: &App) -> Option<String> {
    let mut names: Vec<_> = shares(cx).iter().map(|share| share.app.as_str()).collect();
    names.dedup();
    (!names.is_empty()).then(|| format!("{} sees the screen. Click to stop", names.join(", ")))
}

//! The panel: Start, the applications kept in it, the windows that are open, and the state of the
//! computer.

use std::time::Duration;

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::apps::Program;
use varco_system::network::Link;
use varco_ui::controls::{app_icon, icon};
use varco_ui::theme::{self, Palette, size};
use varco_windows::Task;

use crate::{desk::{self, Desk, desk}, float, popup::{self, Popup}};

pub const HEIGHT: f32 = 44.;
/// The button of an application, and what is between two.
const SLOT: f32 = 40.;
const GAP: f32 = 2.;
/// At the right end: shows the desktop.
const CORNER: f32 = 8.;
/// Under this the clock gives the time alone.
const DATED: f32 = 640.;

pub struct Bar { display: DisplayId, held: Option<gpui_kit::Task<()>>, _follow: Subscription }

/// One application, with its windows. `key` is its identifier, or what its windows say when it is
/// not among the known ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot { pub key: String, pub app: Option<usize>, pub tasks: Vec<Task> }

/// Pinned applications in their order, then the others with a window, the first opened first.
pub fn slots(apps: &[Program], pins: &[String], tasks: &[Task]) -> Vec<Slot> {
    let mut slots: Vec<Slot> = pins.iter().filter_map(|pin| {
        let at = apps.iter().position(|app| app.id == *pin)?;
        Some(Slot { key: pin.clone(), app: Some(at), tasks: Vec::new() })
    }).collect();
    for task in tasks {
        let app = apps.iter().position(|app| app.owns(&task.app));
        let key = app.map_or(&task.app, |at| &apps[at].id);
        match slots.iter_mut().find(|slot| slot.key == *key) {
            Some(slot) => slot.tasks.push(task.clone()),
            None => slots.push(Slot { key: key.clone(), app, tasks: vec![task.clone()] }),
        }
    }
    slots
}

/// Those that have a place, and the others, behind the button that takes the last place. The
/// application in use always has one.
fn fit(mut slots: Vec<Slot>, places: usize) -> (Vec<Slot>, Vec<Slot>) {
    if slots.len() <= places { return (slots, Vec::new()) }
    let shown = places.saturating_sub(1);
    if let Some(at) = slots.iter().position(|slot| slot.tasks.iter().any(|task| task.focused)).filter(|at| shown > 0 && *at >= shown) {
        let used = slots.remove(at);
        slots.insert(shown - 1, used);
    }
    let rest = slots.split_off(shown);
    (slots, rest)
}

impl Bar {
    pub fn open(display: DisplayId, cx: &mut App) -> Result<AnyWindowHandle> {
        let edge = if desk(cx).read(cx).prefs.bottom { Anchor::BOTTOM } else { Anchor::TOP };
        let options = WindowOptions {
            titlebar: None, focus: false, display_id: Some(display),
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), gpui_kit::size(px(0.), px(HEIGHT))))),
            app_id: Some("varco-panel".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "varco-panel".into(), layer: Layer::Top, anchor: Anchor::LEFT | Anchor::RIGHT | edge,
                exclusive_zone: Some(px(HEIGHT)), keyboard_interactivity: KeyboardInteractivity::None, ..Default::default()
            }),
            ..Default::default()
        };
        let window = cx.open_window(options, |_, cx| cx.new(|cx| {
            let desk = desk(cx);
            Self { display, held: None, _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
        }))?;
        Ok(window.into())
    }

    /// The name of what is under the pointer, after a moment, above the panel: inside it there is no room.
    fn named(&self, el: Stateful<Div>, name: impl Into<SharedString>, cx: &Context<Self>) -> Stateful<Div> {
        let name = name.into();
        el.aria_label(name.clone()).on_hover(cx.listener(move |this, over: &bool, window, cx| {
            this.held = None;
            float::hide_tip(cx);
            if !over { return }
            let (name, display) = (name.clone(), this.display);
            let x = window.mouse_position().x;
            this.held = Some(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_millis(450)).await;
                cx.update(|cx| float::tip(name, x, display, cx));
            }));
        }))
    }

    fn press(&mut self, popup: Popup, cx: &mut Context<Self>) {
        self.held = None;
        float::hide_tip(cx);
        popup::toggle(popup, Some(self.display), cx);
    }

    fn part(id: impl Into<ElementId>, open: bool, p: &Palette) -> Stateful<Div> {
        let (hover, pressed) = (p.hover, p.selected);
        div().id(id).role(Role::Button).flex().flex_none().items_center().h(px(32.)).rounded(px(size::RADIUS)).cursor_pointer()
            .map(|el| if open { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)) })
    }

    fn slot(&self, slot: &Slot, desk: &Desk, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let program = slot.app.map(|at| desk.apps[at].clone());
        let used = slot.tasks.iter().any(|task| task.focused && !task.minimized);
        let away = !slot.tasks.is_empty() && slot.tasks.iter().all(|task| task.minimized);
        let open = matches!(&desk.popup, Some((Popup::App(key, _), _)) if *key == slot.key);
        let name = match (&program, slot.tasks.as_slice()) {
            (_, [task]) => task.title.clone(),
            (Some(app), _) => app.name.clone(),
            (None, _) => slot.key.clone(),
        };
        let image = program.as_ref().map_or_else(|| app_icon(&slot.key, 24.).into_any_element(), |app| picture(app, 24.));
        // In front, open, or not running.
        let mark = if used { Some((16., p.text)) } else { (!slot.tasks.is_empty()).then_some((4., p.muted)) };
        let one = match slot.tasks.as_slice() { [task] => Some(task.id), _ => None };
        let (left, right, several) = (slot.key.clone(), slot.key.clone(), slot.tasks.len() > 1);
        self.named(Self::part(SharedString::from(format!("app-{}", slot.key)), open, p), name, cx).relative().justify_center().w(px(SLOT)).h(px(36.))
            .when(used && !open, |el| el.bg(p.hover))
            .child(div().mt(px(-2.)).when(away, |el| el.opacity(0.55)).child(image))
            .children(mark.map(|(wide, ink)| div().absolute().bottom_0().left(px((SLOT - wide) / 2.)).w(px(wide)).h(px(2.)).rounded(px(1.)).bg(ink)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if several { return this.press(Popup::App(left.clone(), event.position().x), cx) }
                this.held = None;
                float::hide_tip(cx);
                match (one, &program) {
                    (Some(id), _) => desk::windows(cx, move |session| session.activate(id)),
                    (None, Some(app)) => desk::launch(app.open(), cx),
                    _ => {}
                }
            }))
            .when_some(one, |el, id| el.on_mouse_down(MouseButton::Middle, cx.listener(move |_, _, _, cx| desk::windows(cx, move |session| session.close(id)))))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.press(Popup::App(right.clone(), event.position.x), cx)))
            .into_any_element()
    }
}

/// An application's own icon, or Varco's for it.
pub fn picture(app: &Program, edge: f32) -> AnyElement {
    match &app.picture {
        Some(path) => img(path.clone()).flex_none().size(px(edge)).object_fit(ObjectFit::Contain).into_any_element(),
        None => app_icon(&app.id, edge).into_any_element(),
    }
}

pub fn network_glyph(link: &Link) -> &'static str {
    match link {
        Link::Offline => "wifi-off",
        Link::Connecting => "wifi-zero",
        Link::Wired => "ethernet-port",
        Link::Wifi(_, 0..=33) => "wifi-low",
        Link::Wifi(_, 34..=66) => "wifi-high",
        Link::Wifi(..) => "wifi",
    }
}

pub fn network_words(link: &Link) -> String {
    match link {
        Link::Offline => "Not connected".into(),
        Link::Connecting => "Connecting…".into(),
        Link::Wired => "Connected by cable".into(),
        Link::Wifi(name, _) => name.clone(),
    }
}

pub fn sound_glyph(level: varco_system::sound::Level) -> &'static str {
    match level.volume {
        _ if level.muted => "volume-x",
        0. => "volume-x",
        ..0.34 => "volume",
        ..0.67 => "volume-1",
        _ => "volume-2",
    }
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let p = desk.palette();
        let width = f32::from(window.viewport_size().width);
        let open = |kind: &Popup| desk.popup.as_ref().is_some_and(|(popup, _)| popup == kind);
        let status = &desk.status;
        let words = [
            Some(network_words(&status.network.link)),
            status.sound.map(|level| if level.muted { "Sound off".into() } else { format!("Volume {:.0}%", level.volume * 100.) }),
            status.battery.map(|battery| format!("Battery {}", battery.words())),
        ].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        let icons = [
            Some((network_glyph(&status.network.link), 16., p.text)),
            status.sound.map(|level| (sound_glyph(level), 16., p.text)),
            status.battery.map(|battery| (battery.glyph(), 18., if battery.percent <= 10 && !battery.charging { p.danger } else { p.text })),
            // Without a sound card or a battery one icon alone would not say what is behind it.
            (status.sound.is_none() && status.battery.is_none()).then_some(("sliders-horizontal", 16., p.text)),
        ].into_iter().flatten().collect::<Vec<_>>();
        let day = (width >= DATED).then(|| desk.now.format("%a %-d %b").to_string());
        let time = desk.clock();
        let unread = desk.unread > 0;
        // What the two buttons at the right take: digits and capitals are the widest.
        let letters = day.as_ref().map_or(0, |day| day.len() + 1) + time.len();
        let state_wide = 20. + icons.iter().map(|(_, wide, _)| wide).sum::<f32>() + 12. * (icons.len() - 1) as f32;
        let clock_wide = 20. + letters as f32 * 8. + if desk.prefs.quiet { 22. } else { 0. } + if unread { 14. } else { 0. };
        let shared_wide = if crate::ask::shares(cx).is_empty() { 0. } else { SLOT + GAP };
        let room = width - 8. - SLOT - shared_wide - state_wide - clock_wide - CORNER - 5. * GAP;
        let (shown, hidden) = fit(slots(&desk.apps, &desk.prefs.pins, &desk.tasks), (room / (SLOT + GAP)).max(1.) as usize);
        let state = self.named(Self::part("state", open(&Popup::Quick), &p), words, cx).gap(px(12.)).px(px(10.))
            .children(icons.into_iter().map(|(name, wide, ink)| icon(name, wide, ink)))
            .on_click(cx.listener(|this, _, _, cx| this.press(Popup::Quick, cx)));
        let news = match desk.unread { 0 => String::new(), 1 => "  ·  1 new".into(), n => format!("  ·  {n} new") };
        let clock = self.named(Self::part("clock", open(&Popup::Center), &p), format!("Notifications and calendar{news}"), cx).gap(px(8.)).px(px(10.))
            .children(day).child(time)
            .when(desk.prefs.quiet, |el| el.child(icon("bell-off", 14., p.muted)))
            .when(unread, |el| el.child(div().flex_none().size(px(6.)).rounded_full().bg(p.accent)))
            .on_click(cx.listener(|this, _, _, cx| this.press(Popup::Center, cx)));
        let more: Vec<_> = hidden.iter().map(|slot| slot.key.clone()).collect();
        let others = matches!(desk.popup, Some((Popup::More(..), _)));
        div().child(varco_ui::titlebar::pointer_watch()).size_full().flex().items_center().gap(px(GAP)).pl(px(8.)).bg(p.side).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .map(|el| if desk.prefs.bottom { el.border_t_1() } else { el.border_b_1() }).border_color(p.line)
            .child(self.named(Self::part("start", open(&Popup::Start), &p), "Apps, files and search", cx).justify_center().w(px(SLOT)).h(px(36.))
                .child(icon("mark", 18., p.text)).on_click(cx.listener(|this, _, _, cx| this.press(Popup::Start, cx))))
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(GAP))
                .children(shown.iter().map(|slot| self.slot(slot, desk, &p, cx)))
                .when(!hidden.is_empty(), |el| el.child(self.named(Self::part("more", others, &p), format!("{} more", hidden.len()), cx).w(px(SLOT)).h(px(36.)).justify_center()
                    .child(icon(if desk.prefs.bottom { "chevron-up" } else { "chevron-down" }, 16., p.muted))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| this.press(Popup::More(more.clone(), event.position().x), cx))))))
            .children(crate::ask::words(cx).map(|words| self.named(Self::part("shared", false, &p), words, cx).justify_center().w(px(SLOT)).h(px(36.))
                .child(icon("monitor", 16., p.accent)).on_click(|_, _, cx| crate::ask::stop(cx))))
            .child(state).child(clock)
            // Up to the corner of the screen, where the pointer lands without aiming.
            .child(self.named(div().id("desktop").role(Role::Button), "Show the desktop", cx).flex_none().w(px(CORNER)).h_full().border_l_1().border_color(transparent_black())
                .hover(move |s| s.bg(p.hover).border_color(p.edge)).on_click(|_, _, cx| desk::windows(cx, |session| session.show_desktop())))
            .map(|el| { theme::apply(&p, cx); el })
    }
}

#[cfg(test)]
mod tests {
    use super::{Program, Task, fit, slots};

    fn task(id: u64, app: &str, focused: bool) -> Task {
        Task { id, app: app.into(), title: format!("{app} {id}"), focused, minimized: false }
    }

    fn app(id: &str) -> Program { Program { id: id.into(), name: id.into(), ..Program::default() } }

    #[test]
    fn an_application_has_one_place_for_all_its_windows() {
        let apps = [app("varco-files"), app("varco"), app("draw")];
        let pins = ["varco", "varco-files", "gone"].map(str::to_owned);
        let tasks = [task(1, "draw", false), task(2, "varco-files", true), task(3, "other", false), task(4, "draw", false), task(5, "varco-files", false)];
        let seen: Vec<_> = slots(&apps, &pins, &tasks).into_iter().map(|slot| (slot.key, slot.app, slot.tasks.iter().map(|task| task.id).collect::<Vec<_>>())).collect();
        let expected = [("varco", Some(1), vec![]), ("varco-files", Some(0), vec![2, 5]), ("draw", Some(2), vec![1, 4]), ("other", None, vec![3])];
        assert_eq!(seen, expected.map(|(key, app, tasks)| (key.to_owned(), app, tasks)));
    }

    #[test]
    fn the_application_in_use_always_has_a_place() {
        let tasks: Vec<_> = (0..6).map(|id| task(id, &format!("app{id}"), id == 5)).collect();
        let keys = |slots: &[super::Slot]| slots.iter().map(|slot| slot.key[3..].to_owned()).collect::<String>();
        let all = slots(&[], &[], &tasks);
        let (shown, hidden) = fit(all.clone(), 4);
        assert_eq!((keys(&shown), keys(&hidden)), ("015".into(), "234".into()));
        let (shown, hidden) = fit(all.clone(), 6);
        assert_eq!((keys(&shown), hidden.len()), ("012345".into(), 0));
        let (shown, hidden) = fit(all, 1);
        assert_eq!((shown.len(), hidden.len()), (0, 6));
    }
}

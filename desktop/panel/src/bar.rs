//! The panel: Start, the applications kept in it, the windows that are open, and the state of the
//! computer.

use std::time::Duration;

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_shell::apps::Program;
use varco_system::network::Link;
use varco_ui::controls::{app_icon, count, icon};
use varco_ui::theme::{self, Palette, size};
use varco_windows::Task;

use crate::{desk::{self, Desk, desk}, float, popup::{self, Popup}};

pub const HEIGHT: f32 = 48.;
/// A button with an icon alone, and the least a window's button shrinks to.
const SLOT: f32 = 44.;
const WINDOW: f32 = 176.;
/// What the right end takes at its widest.
const STATE: f32 = 330.;

pub struct Bar { display: DisplayId, held: Option<gpui_kit::Task<()>>, _follow: Subscription }

#[derive(Clone, Debug, PartialEq)]
enum Slot {
    /// An application with no window, by its place in the list of applications.
    App(usize),
    Window(Task),
}

/// Pinned applications in their order, each in the place of its windows, then the other windows
/// side by side with those of the same program.
fn slots(apps: &[Program], pins: &[String], tasks: &[Task]) -> Vec<Slot> {
    let mut slots = Vec::new();
    let mut left: Vec<_> = tasks.iter().collect();
    for pin in pins {
        let Some(at) = apps.iter().position(|app| app.id == *pin) else { continue };
        let before = slots.len();
        left.retain(|task| {
            let own = apps[at].owns(&task.app);
            if own { slots.push(Slot::Window((*task).clone())); }
            !own
        });
        if slots.len() == before { slots.push(Slot::App(at)); }
    }
    while let Some(first) = left.first().map(|task| task.app.clone()) {
        left.retain(|task| {
            let same = task.app == first;
            if same { slots.push(Slot::Window((*task).clone())); }
            !same
        });
    }
    slots
}

/// How many fit, the last place given to a button for the others. The window in use is never
/// among those left out.
fn fit(slots: Vec<Slot>, places: usize) -> (Vec<Slot>, usize) {
    if slots.len() <= places { return (slots, 0) }
    let shown = places.saturating_sub(1);
    let hidden = slots.len() - shown;
    let mut kept: Vec<_> = slots.iter().take(shown).cloned().collect();
    if let Some(focused) = slots.iter().skip(shown).find(|slot| matches!(slot, Slot::Window(task) if task.focused))
        && let Some(last) = kept.last_mut() { *last = focused.clone(); }
    (kept, hidden)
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
        div().id(id).role(Role::Button).flex().flex_none().items_center().h(px(38.)).rounded(px(size::RADIUS + 1.)).cursor_pointer()
            .map(|el| if open { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)) })
    }

    fn slot(&self, slot: &Slot, wide: bool, desk: &Desk, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let line = |ink: Hsla, wide: f32| div().absolute().bottom(px(1.)).left_0().right_0().flex().justify_center()
            .child(div().h(px(3.)).w(px(wide)).rounded_full().bg(ink));
        match slot {
            Slot::App(at) => {
                let app = &desk.apps[*at];
                let program = app.clone();
                let id = app.id.clone();
                self.named(Self::part(("pin", *at), false, p), app.name.clone(), cx).w(px(SLOT)).justify_center().child(picture(app, 27.))
                    .on_click(cx.listener(move |this, _, _, cx| { this.held = None; float::hide_tip(cx); desk::launch(program.open(), cx) }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.press(Popup::App(id.clone(), event.position.x), cx)))
                    .into_any_element()
            }
            Slot::Window(task) => {
                let id = task.id;
                let active = task.focused && !task.minimized;
                let app = desk.app_of(&task.app);
                let image = app.map_or_else(|| app_icon(&task.app, 24.).into_any_element(), |app| picture(app, 24.));
                let open = matches!(desk.popup, Some((Popup::Window(menu, _), _)) if menu == id);
                // The name again only when it is not all on the button.
                let name = if wide && task.title.chars().count() <= 15 { String::new() } else { task.title.clone() };
                self.named(Self::part(("window", id), open, p), name, cx).relative().min_w(px(SLOT)).gap(px(9.))
                    .when(active, |el| el.bg(p.selected))
                    .map(|el| if wide { el.w(px(WINDOW)).flex_shrink_1().pl(px(9.)).pr(px(10.)) } else { el.w(px(SLOT)).justify_center() })
                    .child(div().flex_none().when(task.minimized, |el| el.opacity(0.55)).child(image))
                    .when(wide, |el| el.child(div().flex_1().min_w_0().truncate().text_size(px(13.))
                        .text_color(if task.minimized { p.muted } else { p.text }).child(task.title.clone())))
                    .child(if active { line(p.text, 16.) } else { line(p.faint, if task.minimized { 5. } else { 10. }) })
                    .on_click(cx.listener(move |this, _, _, cx| { this.held = None; float::hide_tip(cx); desk::windows(cx, move |session| session.activate(id)) }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |_, _, _, cx| desk::windows(cx, move |session| session.close(id))))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.press(Popup::Window(id, event.position.x), cx)))
                    .into_any_element()
            }
        }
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
        let all = slots(&desk.apps, &desk.prefs.pins, &desk.tasks);
        let room = (width - 110. - STATE).max(SLOT);
        let (shown, hidden) = fit(all, (room / (SLOT + 4.)) as usize);
        // Titles stay while each window has space for a word or two.
        let named = shown.iter().filter(|slot| matches!(slot, Slot::Window(_))).count() as f32;
        let wide = named > 0. && (room - (shown.len() as f32 - named) * (SLOT + 4.)) / named >= 96.;
        let open = |kind: &Popup| desk.popup.as_ref().is_some_and(|(popup, _)| popup == kind);
        let status = &desk.status;
        let words = [
            Some(network_words(&status.network.link)),
            status.sound.map(|level| if level.muted { "Sound off".into() } else { format!("Volume {:.0}%", level.volume * 100.) }),
            status.battery.map(|battery| format!("Battery {}", battery.words())),
        ].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        let state = self.named(Self::part("state", open(&Popup::Quick), &p), words, cx).gap(px(10.)).px(px(11.))
            .child(icon(network_glyph(&status.network.link), 17., p.text))
            .when_some(status.sound, |el, level| el.child(icon(sound_glyph(level), 17., p.text)))
            .when_some(status.battery, |el, battery| el.child(icon(battery.glyph(), 19., if battery.percent <= 10 && !battery.charging { p.danger } else { p.text })))
            // Without a sound card or a battery one icon alone would not say what is behind it.
            .when(status.sound.is_none() && status.battery.is_none(), |el| el.child(icon("sliders-horizontal", 16., p.text)))
            .on_click(cx.listener(|this, _, _, cx| this.press(Popup::Quick, cx)));
        let time = div().flex().flex_col().items_end().child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).line_height(px(16.)).child(desk.clock()))
            .child(div().text_size(px(11.)).line_height(px(14.)).text_color(p.muted).child(desk.now.format("%a %-d %b").to_string()));
        let unread = desk.unread;
        let clock = self.named(Self::part("clock", open(&Popup::Center), &p), "Notifications and calendar", cx).gap(px(10.)).px(px(11.)).child(time)
            .child(if unread > 0 && !desk.prefs.quiet { count(unread, &p).into_any_element() }
                else { icon(if desk.prefs.quiet { "bell-off" } else { "bell" }, 17., if unread > 0 { p.accent } else { p.muted }).into_any_element() })
            .on_click(cx.listener(|this, _, _, cx| this.press(Popup::Center, cx)));
        div().child(varco_ui::titlebar::pointer_watch()).size_full().flex().items_center().gap(px(4.)).pl(px(6.)).bg(p.side).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(13.))
            .map(|el| if desk.prefs.bottom { el.border_t_1() } else { el.border_b_1() }).border_color(p.line)
            .child(self.named(Self::part("start", open(&Popup::Start), &p), "Apps, files and search", cx).gap(px(8.)).pl(px(9.)).pr(px(12.))
                .child(icon("mark", 22., p.accent)).child(div().font_weight(FontWeight::MEDIUM).child("Start"))
                .on_click(cx.listener(|this, _, _, cx| this.press(Popup::Start, cx))))
            .child(div().flex_none().w(px(1.)).h(px(20.)).mx(px(3.)).bg(p.line))
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(4.))
                .children(shown.iter().map(|slot| self.slot(slot, wide, desk, &p, cx)))
                .when(hidden > 0, |el| el.child(self.named(Self::part("more", open(&Popup::Windows), &p), "All windows", cx).w(px(SLOT)).justify_center()
                    .child(format!("+{hidden}")).on_click(cx.listener(|this, _, _, cx| this.press(Popup::Windows, cx))))))
            .when(desk.temporary, |el| el.child(self.named(Self::part("temporary", false, &p), "Files here are lost when the session ends", cx).w(px(34.)).justify_center()
                .child(icon("hard-drive", 16., p.warning)).on_click(cx.listener(|this, _, _, cx| { this.held = None; desk::launch(varco_shell::start::settings("about"), cx) }))))
            .child(state).child(clock)
            // Up to the corner of the screen, where the pointer lands without aiming.
            .child(self.named(div().id("desktop").role(Role::Button), "Show the desktop", cx).flex_none().w(px(12.)).h_full().border_l_1().border_color(p.line)
                .hover(move |s| s.bg(p.selected)).on_click(|_, _, cx| desk::windows(cx, |session| session.show_desktop())))
            .map(|el| { theme::apply(&p, cx); el })
    }
}

#[cfg(test)]
mod tests {
    use super::{Program, Slot, Task, fit, slots};

    fn task(id: u64, app: &str, focused: bool) -> Task {
        Task { id, app: app.into(), title: format!("{app} {id}"), focused, minimized: false }
    }

    fn app(id: &str) -> Program { Program { id: id.into(), name: id.into(), window: String::new(), picture: None, words: String::new(), ..Program::default() } }

    #[test]
    fn a_pin_gives_its_place_to_its_windows() {
        let apps = [app("varco-files"), app("varco"), app("draw")];
        let pins = ["varco", "varco-files", "gone"].map(str::to_owned);
        let tasks = [task(1, "draw", false), task(2, "varco-files", true), task(3, "other", false), task(4, "draw", false), task(5, "varco-files", false)];
        let seen = slots(&apps, &pins, &tasks);
        let ids: Vec<_> = seen.iter().map(|slot| match slot { Slot::App(at) => format!("app {at}"), Slot::Window(task) => task.id.to_string() }).collect();
        assert_eq!(ids, ["app 1", "2", "5", "1", "4", "3"]);
    }

    #[test]
    fn the_window_in_use_is_always_in_sight() {
        let slots: Vec<_> = (0..9).map(|id| Slot::Window(task(id, "a", id == 7))).collect();
        assert_eq!(fit(slots.clone(), 9), (slots.clone(), 0));
        let (shown, hidden) = fit(slots, 4);
        assert_eq!((shown.len(), hidden), (3, 6));
        assert!(matches!(&shown[2], Slot::Window(task) if task.focused));
    }
}

//! What is behind the windows: the background, and the files of the Desktop folder.

use std::path::PathBuf;

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::Preferences;
use varco_shell::apps;
use varco_ui::controls::{Pressed, icon};
use varco_ui::theme::size;

use crate::{bar::HEIGHT, desk::{self, desk}, popup::{self, Popup}};

/// The place of a file, what is between two, and around all.
const WIDE: f32 = 100.;
const HIGH: f32 = 96.;
const GAP: f32 = 4.;
const EDGE: f32 = 12.;

/// `rows` is how many files are in a column.
pub struct Wall { display: DisplayId, chosen: Option<PathBuf>, rows: usize, focus: FocusHandle, pressed: Pressed, _follow: Subscription }

impl Wall {
    pub fn open(display: DisplayId, cx: &mut App) -> Result<AnyWindowHandle> {
        let options = WindowOptions {
            titlebar: None, focus: false, display_id: Some(display),
            window_bounds: Some(WindowBounds::Windowed(Bounds::default())),
            app_id: Some("varco-background".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "varco-background".into(), layer: Layer::Background, anchor: Anchor::all(), exclusive_zone: Some(px(-1.)),
                // Behind the windows this takes the keyboard only when there is none, or after a click here.
                keyboard_interactivity: KeyboardInteractivity::Exclusive, ..Default::default()
            }),
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| cx.new(|cx| {
            let desk = desk(cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Self { display, chosen: None, rows: 1, focus, pressed: Pressed::default(), _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
        }))?;
        Ok(window.into())
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let (key, held) = (&event.keystroke, event.keystroke.modifiers);
        if !self.pressed.here(event) || held.control || held.alt || held.platform { return }
        let files = &desk(cx).read(cx).desktop;
        let at = self.chosen.as_ref().and_then(|chosen| files.iter().position(|path| path == chosen));
        let menu = key.key == "menu" || key.key == "f10" && held.shift;
        match (key.key.as_str(), at) {
            ("escape", _) => self.chosen = None,
            ("enter", Some(at)) => if !event.is_held { let path = files[at].clone(); desk::launch(apps::open_path(&path), cx); }
            (_, Some(at)) if menu => {
                let path = files[at].clone();
                popup::toggle(Popup::File(path, self.middle(at, cx)), Some(self.display), cx);
            }
            (_, None) if menu => popup::toggle(Popup::Desktop(self.middle(0, cx)), Some(self.display), cx),
            (name, _) => match reach(name, at, self.rows, files.len()).or_else(|| named(key.key_char.as_deref()?, at, files)) {
                Some(next) => self.chosen = Some(files[next].clone()),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The middle of the picture of a file, where its menu opens.
    fn middle(&self, index: usize, cx: &App) -> Point<Pixels> {
        let top = if desk(cx).read(cx).prefs.bottom { 0. } else { HEIGHT };
        point(px(EDGE + (index / self.rows) as f32 * (WIDE + GAP) + WIDE / 2.), px(top + EDGE + (index % self.rows) as f32 * (HIGH + GAP) + 30.))
    }

    fn file(&self, index: usize, path: &PathBuf, cx: &Context<Self>) -> impl IntoElement {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let chosen = self.chosen.as_ref() == Some(path);
        let ending = path.extension().and_then(|end| end.to_str()).unwrap_or_default().to_lowercase();
        let picture = matches!(ending.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg");
        let (path, folder) = (path.clone(), path.is_dir());
        let (first, second) = (path.clone(), path.clone());
        div().id(("file", index)).role(Role::Button).aria_label(name.clone()).flex().flex_col().items_center().gap(px(6.)).w(px(WIDE)).h(px(HIGH)).p(px(6.)).rounded(px(size::FLOAT))
            .map(|el| if chosen { el.bg(white().opacity(0.24)) } else { el.hover(|s| s.bg(white().opacity(0.12))) })
            .child(if picture && !folder {
                img(path).size(px(48.)).rounded(px(6.)).object_fit(ObjectFit::Cover).into_any_element()
            } else if folder {
                varco_ui::controls::app_icon("varco-files", 48.).into_any_element()
            } else {
                div().size(px(48.)).flex().items_center().justify_center().rounded(px(10.)).bg(white().opacity(0.94))
                    .child(icon("file-text", 24., rgb(0x5b606d).into())).into_any_element()
            })
            .child(div().w_full().text_center().line_height(px(15.)).line_clamp(2).child(name))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.chosen = Some(first.clone());
                if event.click_count() == 2 { desk::launch(apps::open_path(&first), cx); }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.chosen = Some(second.clone());
                popup::toggle(Popup::File(second.clone(), event.position), Some(this.display), cx);
                cx.stop_propagation();
                cx.notify();
            }))
    }
}

/// Where an arrow leads among files in columns. The first one brings to the first file.
fn reach(key: &str, at: Option<usize>, rows: usize, all: usize) -> Option<usize> {
    let last = all.checked_sub(1)?;
    let Some(at) = at else { return matches!(key, "up" | "down" | "left" | "right" | "home" | "end" | "tab").then_some(if key == "end" { last } else { 0 }) };
    Some(match key {
        "up" => at.saturating_sub(1),
        "down" | "tab" => (at + 1).min(last),
        "left" => at.checked_sub(rows).unwrap_or(at),
        // A shorter last column is reached at its end.
        "right" => if at / rows < last / rows { (at + rows).min(last) } else { at },
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

/// The next file whose name begins with the letter.
fn named(letter: &str, at: Option<usize>, files: &[PathBuf]) -> Option<usize> {
    let letter = letter.to_lowercase();
    let first = at.map_or(0, |at| at + 1);
    (0..files.len()).map(|i| (first + i) % files.len())
        .find(|i| files[*i].file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with(&letter)))
}

/// The chosen background, for the whole of what is around it.
pub fn background(prefs: &Preferences) -> AnyElement {
    let (top, bottom) = prefs.colours();
    // The colours are there at once, also under a picture that is still being read.
    div().size_full().bg(linear_gradient(165., linear_color_stop(rgb(top), 0.), linear_color_stop(rgb(bottom), 1.)))
        .children(prefs.picture().map(|path| img(path).size_full().object_fit(ObjectFit::Cover))).into_any_element()
}

impl Render for Wall {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let rows = ((f32::from(window.viewport_size().height) - HEIGHT - 2. * EDGE) / (HIGH + GAP)).max(1.) as usize;
        self.rows = rows;
        let light = desk.prefs.background() == "paper";
        let files = desk.desktop.chunks(rows).enumerate().map(|(column, files)| {
            div().flex().flex_col().gap(px(GAP)).children(files.iter().enumerate().map(|(row, path)| self.file(column * rows + row, path, cx)))
        });
        div().id("background").child(varco_ui::titlebar::pointer_watch()).relative().size_full().font_family(varco_ui::assets::FONT).text_size(px(12.5)).font_weight(FontWeight::MEDIUM)
            .text_color(if light { rgb(0x191b20).into() } else { white() })
            .child(div().absolute().inset_0().child(background(&desk.prefs)))
            .child(div().absolute().inset_0().p(px(EDGE)).flex().gap(px(GAP)).map(|el| if desk.prefs.bottom { el.pb(px(HEIGHT + EDGE)) } else { el.pt(px(HEIGHT + EDGE)) }).children(files))
            .track_focus(&self.focus).on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key(event, cx)))
            .on_click(cx.listener(|this, _, _, cx| { this.chosen = None; popup::close(cx); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.chosen = None;
                popup::toggle(Popup::Desktop(event.position), Some(this.display), cx);
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{named, reach};

    #[test]
    fn arrows_and_letters_choose_among_the_files_of_the_desktop() {
        // Seven files in columns of three.
        let go = |key, at| reach(key, at, 3, 7);
        assert_eq!((go("down", None), go("end", None), go("x", None)), (Some(0), Some(6), None));
        assert_eq!((go("down", Some(2)), go("up", Some(0)), go("down", Some(6))), (Some(3), Some(0), Some(6)));
        assert_eq!((go("right", Some(1)), go("right", Some(5)), go("right", Some(6))), (Some(4), Some(6), Some(6)));
        assert_eq!((go("left", Some(4)), go("left", Some(1))), (Some(1), Some(1)));
        assert_eq!(reach("down", None, 3, 0), None);
        let files = ["/d/Bills", "/d/a.txt", "/d/b.png"].map(Into::into);
        assert_eq!((named("b", None, &files), named("b", Some(0), &files), named("b", Some(2), &files), named("z", None, &files)), (Some(0), Some(2), Some(0), None));
        assert_eq!(named("b", None, &[]), None);
    }
}

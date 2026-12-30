//! What is behind the windows: the background, and the files of the Desktop folder.

use std::path::PathBuf;

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::Preferences;
use varco_shell::apps;
use varco_ui::controls::icon;
use varco_ui::theme::size;

use crate::{bar::HEIGHT, desk::{self, desk}, popup::{self, Popup}};

pub struct Wall { display: DisplayId, chosen: Option<PathBuf>, _follow: Subscription }

impl Wall {
    pub fn open(display: DisplayId, cx: &mut App) -> Result<AnyWindowHandle> {
        let options = WindowOptions {
            titlebar: None, focus: false, display_id: Some(display),
            window_bounds: Some(WindowBounds::Windowed(Bounds::default())),
            app_id: Some("varco-background".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "varco-background".into(), layer: Layer::Background, anchor: Anchor::all(), exclusive_zone: Some(px(-1.)),
                keyboard_interactivity: KeyboardInteractivity::None, ..Default::default()
            }),
            ..Default::default()
        };
        let window = cx.open_window(options, |_, cx| cx.new(|cx| {
            let desk = desk(cx);
            Self { display, chosen: None, _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
        }))?;
        Ok(window.into())
    }

    fn file(&self, index: usize, path: &PathBuf, cx: &Context<Self>) -> impl IntoElement {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let chosen = self.chosen.as_ref() == Some(path);
        let ending = path.extension().and_then(|end| end.to_str()).unwrap_or_default().to_lowercase();
        let picture = matches!(ending.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg");
        let (path, folder) = (path.clone(), path.is_dir());
        let (first, second) = (path.clone(), path.clone());
        div().id(("file", index)).role(Role::Button).aria_label(name.clone()).flex().flex_col().items_center().gap(px(6.)).w(px(100.)).h(px(96.)).p(px(6.)).rounded(px(size::CARD))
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
        let rows = ((f32::from(window.viewport_size().height) - HEIGHT - 24.) / 100.).max(1.) as usize;
        let light = desk.prefs.background() == "paper";
        let files = desk.desktop.chunks(rows).enumerate().map(|(column, files)| {
            div().flex().flex_col().gap(px(4.)).children(files.iter().enumerate().map(|(row, path)| self.file(column * rows + row, path, cx)))
        });
        div().id("background").child(varco_ui::titlebar::pointer_watch()).relative().size_full().font_family(varco_ui::assets::FONT).text_size(px(12.5)).font_weight(FontWeight::MEDIUM)
            .text_color(if light { rgb(0x191b20).into() } else { white() })
            .child(div().absolute().inset_0().child(background(&desk.prefs)))
            .child(div().absolute().inset_0().p(px(12.)).flex().gap(px(4.)).map(|el| if desk.prefs.bottom { el.pb(px(HEIGHT + 12.)) } else { el.pt(px(HEIGHT + 12.)) }).children(files))
            .on_click(cx.listener(|this, _, _, cx| { this.chosen = None; popup::close(cx); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.chosen = None;
                popup::toggle(Popup::Desktop(event.position), Some(this.display), cx);
                cx.notify();
            }))
    }
}

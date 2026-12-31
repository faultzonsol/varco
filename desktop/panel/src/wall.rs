//! What is behind the windows: the background, and the files of the Desktop folder.

use std::{path::{Path, PathBuf}, sync::Arc};

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::Preferences;
use varco_shell::{apps, start::glyph_of};
use varco_ui::controls::{Pressed, icon};
use varco_ui::theme::{Palette, size};

use crate::{bar::HEIGHT, desk::{self, desk}, popup::{self, Popup}};

/// The place of a file, what is between two, and around all.
const WIDE: f32 = 88.;
const HIGH: f32 = 80.;
const GAP: f32 = 2.;
const EDGE: f32 = 16.;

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
        // The menu asked for a moment ago: until it has the keyboard, its keys are not for the files.
        if desk(cx).read(cx).popup.is_some() { return cx.stop_propagation() }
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
        point(px(EDGE + (index / self.rows) as f32 * (WIDE + GAP) + WIDE / 2.), px(top + EDGE + (index % self.rows) as f32 * (HIGH + GAP) + 24.))
    }

    /// `ink` is dark on a light part of the background and white on a dark one.
    /// `under` is how light the background is there.
    fn file(&self, index: usize, path: &Path, under: f32, picture: bool, p: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let chosen = self.chosen.as_deref() == Some(path);
        let glyph = glyph_of(&name);
        let (first, second, folder) = (path.to_owned(), path.to_owned(), path.is_dir());
        let ink = ink(under);
        let light = ink == Hsla::from(white());
        // GPUI has no shadow for text: a soft patch behind the letters does its work.
        let soft = vec![BoxShadow { blur_radius: px(6.), ..BoxShadow::new(px(0.), px(0.), black().opacity(0.28)) }];
        div().id(("file", index)).role(Role::Button).aria_label(name.clone()).flex().flex_col().items_center().w(px(WIDE)).h(px(HIGH)).px(px(2.)).pt(px(4.)).rounded(px(size::RADIUS))
            .map(|el| if chosen { el.bg(ink.opacity(if light { 0.20 } else { 0.12 })) } else { el.hover(move |s| s.bg(ink.opacity(if light { 0.10 } else { 0.06 }))) })
            .child(div().flex().flex_none().items_center().justify_center().h(px(42.)).child(if folder {
                icon("folder-filled", 40., folder_on(under, p.folder)).into_any_element()
            } else if glyph == "image" {
                img(path.to_owned()).size(px(40.)).rounded(px(4.)).object_fit(ObjectFit::Cover).into_any_element()
            } else {
                icon(glyph, 34., ink.opacity(0.75)).into_any_element()
            }))
            .child(div().max_w_full().mt(px(2.)).text_center().line_height(px(16.)).line_clamp(2).text_color(ink).when(light && picture, |el| el.rounded(px(4.)).shadow(soft)).child(name))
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
fn background(prefs: &Preferences, dark: bool) -> AnyElement {
    let (top, bottom) = prefs.colours(dark);
    // The colours are there at once, also under a picture that is still being read.
    div().size_full().bg(linear_gradient(165., linear_color_stop(rgb(top), 0.), linear_color_stop(rgb(bottom), 1.)))
        .children(prefs.picture(dark).map(|path| img(path).size_full().object_fit(ObjectFit::Cover))).into_any_element()
}

/// How light a picture is, part by part: what is written over it goes by that.
#[derive(Debug, PartialEq)]
pub struct Shade { wide: f32, high: f32, parts: Vec<f32> }

const PARTS: (u32, u32) = (48, 30);

fn light(colour: [u8; 3]) -> f32 {
    let part = |c: u8| { let c = c as f32 / 255.; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } };
    0.2126 * part(colour[0]) + 0.7152 * part(colour[1]) + 0.0722 * part(colour[2])
}

impl Shade {
    pub fn read(path: &Path) -> Option<Self> {
        let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
        let small = picture.thumbnail_exact(PARTS.0, PARTS.1).into_rgb8();
        Some(Self { wide: picture.width() as f32, high: picture.height() as f32, parts: small.pixels().map(|px| light(px.0)).collect() })
    }

    /// At a place of a display that the picture covers, cut at the sides or above and below.
    fn at(&self, (x, y): (f32, f32), (w, h): (f32, f32)) -> f32 {
        let scale = (w / self.wide).max(h / self.high);
        let part = |at: f32, all: f32, of: f32, parts: u32| (((at - (all - of * scale) / 2.) / (of * scale) * parts as f32) as u32).min(parts - 1);
        self.parts[(part(y, h, self.high, PARTS.1) * PARTS.0 + part(x, w, self.wide, PARTS.0)) as usize]
    }
}

/// White or ink, whichever stands out more over that much light.
fn ink(light: f32) -> Hsla { if light > 0.18 { rgb(0x1c1b1a).into() } else { white() } }

/// The colour of a folder: the usual one, or a darker or lighter one where that would be lost.
fn folder_on(under: f32, usual: Hsla) -> Hsla {
    // How light the usual one is, with light windows and with dark ones.
    const USUAL: f32 = 0.3;
    if (under.max(USUAL) + 0.05) / (under.min(USUAL) + 0.05) > 1.85 { return usual }
    if ink(under) == white() { rgb(0xc3cdd9).into() } else { rgb(0x45536a).into() }
}

/// How light the background is there.
fn under(prefs: &Preferences, dark: bool, shade: Option<&Arc<Shade>>, at: (f32, f32), size: (f32, f32)) -> f32 {
    if let Some(shade) = shade { return shade.at(at, size) }
    let (top, bottom) = prefs.colours(dark);
    let part = |shift: u32| {
        let (a, b) = ((top >> shift & 255) as f32, (bottom >> shift & 255) as f32);
        (a + (b - a) * at.1 / size.1.max(1.)) as u8
    };
    light([part(16), part(8), part(0)])
}

impl Render for Wall {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let rows = ((f32::from(window.viewport_size().height) - HEIGHT - 2. * EDGE) / (HIGH + GAP)).max(1.) as usize;
        self.rows = rows;
        let (p, dark, display) = (desk.palette(), desk.dark(), (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height)));
        let picture = desk.prefs.picture(dark);
        let shade = desk.shade.as_ref().filter(|(path, _)| Some(path) == picture.as_ref()).and_then(|(_, shade)| shade.as_ref());
        let files = desk.desktop.chunks(rows).enumerate().map(|(column, files)| {
            div().flex().flex_col().gap(px(GAP)).children(files.iter().enumerate().map(|(row, path)| {
                let index = column * rows + row;
                // Under its name, where it is read.
                let at = self.middle(index, cx);
                let top = if desk.prefs.bottom { 0. } else { HEIGHT };
                let light = under(&desk.prefs, dark, shade, (f32::from(at.x), top + EDGE + row as f32 * (HIGH + GAP) + 58.), display);
                self.file(index, path, light, picture.is_some(), &p, cx)
            }))
        });
        div().id("background").child(varco_ui::titlebar::pointer_watch()).relative().size_full().font_family(varco_ui::assets::FONT).text_size(px(size::SMALL))
            .child(div().absolute().inset_0().child(background(&desk.prefs, dark)))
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
    use super::{Shade, folder_on, ink, named, reach, rgb, white};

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

    #[test]
    fn a_folder_changes_colour_only_where_it_would_be_lost() {
        let usual = rgb(0x8a97a8).into();
        // Paper and graphite, then a sky at noon and a hill in the shade.
        assert!([0.74, 0.03].map(|under| folder_on(under, usual)) == [usual; 2]);
        let (sky, hill) = (folder_on(0.35, usual), folder_on(0.17, usual));
        assert!(sky.l < usual.l && hill.l > usual.l);
    }

    #[test]
    fn names_are_white_on_the_dark_part_of_a_picture_and_ink_on_the_light_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("half.png");
        // Twice as wide as high, the left half black. A square display shows the middle of it.
        image::RgbImage::from_fn(200, 100, |x, _| image::Rgb([if x < 100 { 0 } else { 255 }; 3])).save(&file).unwrap();
        let shade = Shade::read(&file).unwrap();
        let at = |x| ink(shade.at((x, 50.), (100., 100.)));
        assert!(at(5.) == white() && at(40.) == white() && at(60.) != white() && at(99.) != white());
        assert_eq!(Shade::read(&dir.path().join("none.png")), None);
    }
}

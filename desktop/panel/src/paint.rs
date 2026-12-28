//! Paint into Wayland's little-endian ARGB8888 buffer. The same layout drives hit testing.
use ab_glyph::{Font, FontRef, ScaleFont, point};
use chrono::{DateTime, Local};
use varco_preferences::Preferences;

pub const HEIGHT: u32 = 42;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action { Apps, Files, Terminal, Settings, Exit, Cancel, Confirm }

#[derive(Clone, Debug)]
pub struct Control {
    pub left: i32,
    pub width: i32,
    pub label: &'static str,
    pub action: Action,
}

pub fn layout(width: i32, confirm: bool) -> Vec<Control> {
    let mut controls = Vec::new();
    let mut add = |left, width, label, action| controls.push(Control { left, width, label, action });
    if confirm {
        add(width - 210, 100, "Log out", Action::Confirm);
        add(width - 104, 96, "Cancel", Action::Cancel);
    } else {
        add(8, 92, "Varco OS", Action::Apps);
        if width >= 536 {
            add(108, 60, "Files", Action::Files);
            add(172, 87, "Terminal", Action::Terminal);
            add(263, 84, "Settings", Action::Settings);
        }
        add(width - 120, 112, "End session", Action::Exit);
    }
    controls
}

pub fn hit(controls: &[Control], (x, y): (f64, f64)) -> Option<Action> {
    if !(6.0..HEIGHT as f64 - 6.0).contains(&y) { return None }
    controls.iter().find(|c| x >= c.left as f64 && x < (c.left + c.width) as f64).map(|c| c.action)
}

pub fn clock(prefs: Preferences, now: DateTime<Local>) -> String {
    let format = match (prefs.twelve_hour, prefs.seconds) {
        (true, true) => "%I:%M:%S %p",
        (true, false) => "%I:%M %p",
        (false, true) => "%H:%M:%S",
        (false, false) => "%H:%M",
    };
    now.format(format).to_string()
}

pub struct Bar {
    pub prefs: Preferences,
    pub saved: bool,
    pub hover: Option<Action>,
    pub controls: Vec<Control>,
    pub clock: String,
    pub notice: String,
}

struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: i32,
    font: FontRef<'static>,
}

fn color(rgb: u32) -> [u8; 4] {
    (rgb | 0xff000000).to_le_bytes()
}

impl Canvas<'_> {
    fn pixel(&mut self, x: i32, y: i32, ink: u32, opacity: f32) {
        if !(0..self.width).contains(&x) || !(0..HEIGHT as i32).contains(&y) { return }
        let offset = 4 * (y * self.width + x) as usize;
        for (c, src) in self.pixels[offset..offset+3].iter_mut().zip(color(ink)) {
            *c = (*c as f32 * (1. - opacity) + src as f32 * opacity).round() as u8;
        }
    }

    fn plate(&mut self, control: &Control, ink: u32) {
        let w = control.width;
        for x in 0..w {
            for y in 0..30 {
                let dx = x - x.clamp(7, w - 8);
                let dy = y - y.clamp(7, 22);
                self.pixel(x + control.left, y + 6, ink, (7.5 - ((dx*dx + dy*dy) as f32).sqrt()).clamp(0., 1.));
            }
        }
    }

    fn label(&mut self, text: &str, center: i32, available: i32, ink: u32) {
        if available < 20 { return }
        let font = self.font.clone();
        let scaled = font.as_scaled(16.);
        let mut glyphs = Vec::new();
        let mut width = 0.;
        for c in text.chars() {
            let id = scaled.glyph_id(c);
            if width + scaled.h_advance(id) > available as f32 { break }
            glyphs.push((id, width));
            width += scaled.h_advance(id);
        }
        let left = center as f32 - width * 0.5;
        let baseline = (HEIGHT as f32 + scaled.ascent() + scaled.descent()) * 0.5;
        for (id, x) in glyphs {
            let glyph = id.with_scale_and_position(16., point(left + x, baseline.round()));
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|x, y, a| self.pixel(bounds.min.x as i32 + x as i32, bounds.min.y as i32 + y as i32, ink, a));
            }
        }
    }
}

impl Bar {
    pub fn draw(&self, pixels: &mut [u8], width: i32) {
        let (bg, text, muted, tile, hover) = if self.prefs.light {
            (0xf9faff, 0x18223d, 0x495574, 0xe9edfa, 0xd8dff7)
        } else {
            (0x131b30, 0xf6f7ff, 0xbec9e4, 0x202c47, 0x394b72)
        };
        for px in pixels.chunks_mut(4) { px.copy_from_slice(&color(bg)); }
        let font = FontRef::try_from_slice(include_bytes!("../../../crates/ui/assets/fonts/Inter-Medium.ttf")).unwrap();
        let mut canvas = Canvas { pixels, width, font };
        for c in &self.controls {
            let hot = self.hover == Some(c.action);
            let (fill, ink) = match c.action {
                Action::Apps => (if hot {0x416aff} else {0x3659c9}, 0xffffff),
                Action::Confirm => (0xad344b, 0xffffff),
                _ => (if hot { hover } else { tile }, text),
            };
            canvas.plate(c, fill);
            canvas.label(c.label, c.left + c.width / 2, c.width - 6, ink);
        }
        if self.controls.iter().any(|c| c.action == Action::Confirm) {
            canvas.label("End the Varco session?", (width - 210) / 2, width - 224, text);
            return;
        }
        let start = if width >= 536 { 360 } else { 110 };
        let end = width - 132;
        if !self.notice.is_empty() {
            canvas.label(&self.notice, (start + end) / 2, end - start, text);
            return;
        }
        if width >= 915 {
            let mode = if self.saved { "Persistent home" } else { "Temporary home" };
            canvas.label(mode, end - 64, 128, muted);
            let when = format!("{}     {}", Local::now().format("%a %d %b"), self.clock);
            canvas.label(&when, width / 2, width - 2 * start, text);
            if self.prefs.quiet && width >= 1080 { canvas.label("Muted", end - 174, 76, muted); }
        } else {
            canvas.label(&self.clock, (start + end) / 2, end - start, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn click_targets_follow_bar_width_and_confirmation_moves_the_destructive_action() {
        for width in [360, 540, 860, 1280] {
            let idle = layout(width, false);
            let confirm = layout(width, true);
            assert_eq!(hit(&idle, (40., 20.)), Some(Action::Apps));
            assert_eq!(hit(&idle, (40., 4.)), None);
            let end = (width as f64 - 55., 20.);
            assert_eq!(hit(&idle, end), Some(Action::Exit));
            assert_eq!(hit(&confirm, end), Some(Action::Cancel));
            assert_eq!(hit(&confirm, (end.0 - 100., 20.)), Some(Action::Confirm));
            for pair in idle.windows(2) { assert!(pair[0].left + pair[0].width < pair[1].left); }
        }
    }
}

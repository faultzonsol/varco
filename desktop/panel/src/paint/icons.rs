//! Original icons drawn in a 32-unit square, shared by desktop, pins and tasks.
use super::{Action, Canvas};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Logo, Browser, Files, Terminal, Settings, Chat, Notes, Monitor, Mail, Viewer, Window, Power(u32), Bell(u32, bool), Home(u32, bool),
}

fn blend(a: u32, b: u32, t: f32) -> u32 {
    let factor = (t.clamp(0., 1.) * 256.) as u32;
    let channel = |mask| (((a & mask) * (256 - factor) + (b & mask) * factor) >> 8) & mask;
    channel(0xff00ff) | channel(0x00ff00)
}

fn rounded(x: f32, y: f32, (left, top, w, h): (f32, f32, f32, f32), r: f32) -> bool {
    let dx = x - x.clamp(left + r, left + w - r);
    let dy = y - y.clamp(top + r, top + h - r);
    dx * dx + dy * dy <= r * r
}

impl Icon {
    pub fn app(action: Action) -> Self {
        match action {
            Action::Browser => Self::Browser,
            Action::Files => Self::Files,
            Action::Terminal => Self::Terminal,
            Action::Settings => Self::Settings,
            _ => Self::Window,
        }
    }

    pub fn window(app: &str) -> (Self, &'static str) {
        match app {
            "varco" | "varco-browser" => (Self::Browser, "Varco Browser"),
            "varco-files" => (Self::Files, "Files"),
            "varco-terminal" => (Self::Terminal, "Terminal"),
            "varco-notepad" => (Self::Notes, "Notepad"),
            "varco-monitor" => (Self::Monitor, "Monitor"),
            "varco-mail" => (Self::Mail, "Mail"),
            "varco-viewer" => (Self::Viewer, "Viewer"),
            "varco-chat" => (Self::Chat, "Varco Chat"),
            "varco-settings" => (Self::Settings, "Settings"),
            _ => (Self::Window, "Varco"),
        }
    }

    fn ink(self, x: f32, y: f32) -> Option<u32> {
        let (u, v) = (x - 16., y - 16.);
        let r = (u * u + v * v).sqrt();
        let tile = |bounds, radius| rounded(x, y, bounds, radius);
        let ring = |mid: f32, weight: f32| (r - mid).abs() <= weight;
        let color = match self {
            Self::Logo | Self::Window => {
                let arch = |radius: f32, top: f32| {
                    let dy = (y - top - radius).min(0.);
                    y <= 28. && u * u + dy * dy <= radius * radius
                };
                if arch(4., 12.) { 0xffffff }
                else if arch(8., 7.) { 0xb7d2ff }
                else if arch(12., 3.) { 0x7c9cff }
                else if matches!(self, Self::Window) && tile((0., 0., 32., 32.), 7.) { 0x334ec4 }
                else { return None }
            }
            Self::Browser => {
                // Compass with a split needle and luminous blue rim.
                let along = (u - v) * 0.707_106_77;
                let across = (u + v) * 0.707_106_77;
                if r > 15. { return None }
                if r < 1.65 { 0x162d6d }
                else if along.abs() + 2.8 * across.abs() < 12.5 {
                    if along > 0. { 0xff644a } else { 0xffffff }
                } else if ring(12., 0.65) || ((9.5..=12.).contains(&r) && u.abs().min(v.abs()) < 0.75) {
                    0xc3f7ff
                } else if r > 13. {
                    blend(0xbaffff, 0x3976ff, y / 30.)
                } else {
                    blend(0x11d8e6, 0x2848df, (0.25 * x + y) / 34.)
                }
            }
            Self::Files => {
                if tile((1., 12., 30., 16.), 3.) {
                    if y < 13.3 { 0xffeba4 } else { blend(0xffdd59, 0xffae22, (y - 13.) / 15.) }
                } else if tile((4., 9., 24., 13.), 1.6) { 0xfff8d9 }
                else if tile((1., 7., 30., 16.), 3.) || tile((1., 4., 13., 11.), 2.5) {
                    blend(0xffbd3d, 0xe8750c, (y - 4.) / 12.)
                } else { return None }
            }
            Self::Notes => {
                if !tile((4., 2., 24., 28.), 4.) { return None }
                if y < 9. { 0xffc130 }
                else if (8.0..24.).contains(&x) && (y-13.).rem_euclid(5.) < 1.4 { 0x8391b0 }
                else { 0xfff9e3 }
            }
            Self::Monitor => {
                if !tile((1., 3., 30., 26.), 5.) { return None }
                let pulse = (x - 15.).abs();
                if (y - (19. - (12. - 2. * pulse).max(0.))).abs() < 1.6 {0x70ffe0}
                else {0x114256}
            }
            Self::Mail => {
                if !tile((1., 5., 30., 22.), 4.) { return None }
                if (y - (17. - u.abs() * 0.65)).abs() < 1.25 {0xffffff}
                else {blend(0x56b5ff, 0x1854d7, y / 30.)}
            }
            Self::Viewer => {
                if !tile((1., 2., 30., 28.), 6.) { return None }
                if (u+6.).hypot(v+6.) < 3. {0xffe399}
                else if y > 13. + (x-20.).abs() && y < 25. && x < 27. {0xffffff}
                else {0x168fbc}
            }
            Self::Chat => {
                if !tile((1., 1., 30., 30.), 8.) { return None }
                if tile((11., 12., 10., 1.6), 0.7) || tile((11., 16., 6., 1.6), 0.7) {
                    0x3256de
                } else if tile((7., 8., 18., 14.), 4.) || (x >= 9. && y > 20. && x + y < 35.) {
                    0xffffff
                } else { blend(0x43b9fc, 0x3256de, y / 32.) }
            }
            Self::Terminal => {
                if !tile((1., 3., 30., 26.), 4.) { return None }
                if !tile((2.3, 4.3, 27.4, 23.4), 3.) { 0x9caecc }
                else if y < 9. {
                    if (y - 6.7).abs() < 1. && ((x - 6.).abs() < 1. || (x - 10.).abs() < 1.) { 0xc1cfec }
                    else { 0x516581 }
                } else if (6.2..=13.8).contains(&x) && ((y - 18.).abs() - (13. - x) * 0.8).abs() < 1.45 {
                    0xffffff
                } else if tile((15., 21., 10., 2.4), 0.7) { 0x56ebc9 }
                else { blend(0x172446, 0x080d21, y / 29.) }
            }
            Self::Settings => {
                let angle = v.atan2(u);
                let tooth = (8. * angle).cos() > 0.02 + (r - 12.) * 0.09;
                if r > 15. || (r > 11.6 && !tooth) { return None }
                if r < 5. { blend(0x335ed6, 0x52d6ff, (v + 5.) / 10.) }
                else if r < 7. { 0x2a4175 }
                else if r < 8.3 { 0xe2edff }
                else { blend(0xe4efff, 0x7197e5, y / 31.) }
            }
            Self::Power(ink) => {
                if tile((14.6, 2., 2.8, 15.), 1.3) || (ring(11.5, 1.35) && (v > 0. || u.abs() > 5.)) {
                    ink
                } else { return None }
            }
            Self::Bell(ink, muted) => {
                let dome = |w: f32| u * u + (y - 13.).min(0.).powi(2) <= w * w && y < 22.;
                if muted && (x - y).abs() < 1.65 { ink }
                else if muted && (x - y).abs() < 4. { return None }
                else if (dome(9.) && !dome(6.6)) || tile((5., 21., 22., 2.5), 1.) ||
                    tile((13., 25., 6., 3.), 1.5) || tile((14., 2., 4., 3.), 1.) { ink }
                else { return None }
            }
            Self::Home(ink, saved) => {
                let roof = (y - 3.5 - u.abs() * 0.83).abs() < 1.8 && u.abs() < 14.;
                let outline = tile((5., 13., 22., 15.), 1.5) && !tile((7.5, 13., 17., 12.5), 0.);
                let mark = if saved {
                    (10.5..=21.5).contains(&x) && (y - 21. + (x - 14.5).abs()).abs() < 1.65
                } else {
                    tile((14.8, 12., 2.4, 8.), 1.) || tile((15., 18., 5., 2.4), 1.)
                };
                if roof || outline || mark { ink } else { return None }
            }
        };
        Some(color)
    }
}

impl Canvas<'_> {
    pub fn icon(&mut self, icon: Icon, x: i32, y: i32, size: i32) {
        let step = 32. / size as f32;
        for row in 0..size {
            for col in 0..size {
                let mut ink = 0;
                let mut samples = 0;
                for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    if let Some(rgb) = icon.ink((col as f32 + dx) * step, (row as f32 + dy) * step) {
                        samples += 1;
                        ink = blend(ink, rgb, 1. / samples as f32);
                    }
                }
                if samples != 0 {
                    self.pixel(x + col - size / 2, y + row - size / 2, ink, samples as f32 / 4.);
                }
            }
        }
    }
}

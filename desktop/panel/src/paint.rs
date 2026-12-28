//! The taskbar and desktop share an icon set and use the same bounds for painting and hit testing.
mod canvas;
mod desktop;
mod icons;
#[cfg(test)]
mod tests;

use std::sync::LazyLock;
use chrono::{DateTime, Local};
use varco_preferences::Preferences;
pub use varco_windows::Task;

use canvas::Canvas;
pub use desktop::{desktop_hit, shortcuts};
use icons::Icon;

pub const HEIGHT: u32 = 52;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action { Apps, Browser, Files, Terminal, Settings, Task(u64), ShowDesktop, Exit, Cancel, Confirm }

static HAS_BROWSER: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("VARCO_SESSION").is_none() || std::path::Path::new("/usr/bin/varco").is_file()
});

fn apps() -> impl Iterator<Item = (Action, &'static str)> {
    [(Action::Browser, "Varco Browser"), (Action::Files, "Files"),
     (Action::Terminal, "Terminal"), (Action::Settings, "Settings")]
        .into_iter().filter(|(action, _)| *action != Action::Browser || *HAS_BROWSER)
}

#[derive(Clone, Debug)]
pub struct Control {
    pub left: i32,
    pub width: i32,
    pub label: &'static str,
    pub action: Action,
}

fn tray_width(width: i32) -> i32 {
    match width {
        1080.. => 332,
        760.. => 216,
        540.. => 162,
        240.. => 138,
        _ => 66,
    }
}

pub fn layout(width: i32, confirm: bool, tasks: &[Task]) -> Vec<Control> {
    let mut controls = Vec::new();
    let mut add = |left, width, label, action| controls.push(Control { left, width, label, action });
    if width < 40 { return controls }
    if confirm {
        let w = 98.min((width - 24) / 2);
        add(width - 2 * w - 16, w, "Log out", Action::Confirm);
        add(width - w - 8, w, "Cancel", Action::Cancel);
        return controls;
    }
    let (start, mut next, pitch) = match width {
        760.. => (94, 110, 48),
        540.. => (78, 92, 38),
        360.. => (42, 56, 32),
        _ => (42, 56, 0),
    };
    add(8, start.min(width - 12), "Start", Action::Apps);
    if width < 120 { return controls }
    if pitch > 0 {
        for (app, label) in apps() {
            add(next, pitch - 4, label, app);
            next += pitch;
        }
        next += if width >= 760 { 16 } else { 6 };
    }
    // Compress titles, then collapse to icons. If even those do not fit,
    // keep the focused window in the visible range.
    let room = (width - tray_width(width) - next - 6).max(0);
    let count = tasks.len().min((room / 26) as usize);
    if count > 0 {
        let first = tasks.iter().position(|t| t.focused).map_or(0, |i| (i + 1).saturating_sub(count));
        let stride = (room / count as i32).min(188);
        for task in &tasks[first..first + count] {
            add(next, stride - 4, "", Action::Task(task.id));
            next += stride;
        }
    }
    add(width - 60, 38, "End session", Action::Exit);
    add(width - 15, 15, "Show desktop", Action::ShowDesktop);
    controls
}

pub fn hit(controls: &[Control], (x, y): (f64, f64)) -> Option<Action> {
    if !(0.0..HEIGHT as f64).contains(&y) { return None }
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
    pub tasks: Vec<Task>,
}

struct Theme {
    background: u32, text: u32, muted: u32, line: u32,
    tile: u32, hover: u32, active: u32, accent: u32,
}

impl Theme {
    fn new(light: bool) -> Self {
        if light {
            Self { background: 0xf0f4fc, text: 0x15213c, muted: 0x455679, line: 0xc3cee2,
                tile: 0xe4eaf6, hover: 0xd4e1f6, active: 0xffffff, accent: 0x395be0 }
        } else {
            Self { background: 0x121a2d, text: 0xf5f8ff, muted: 0xb9c6e2, line: 0x36435f,
                tile: 0x1d2940, hover: 0x304366, active: 0x304672, accent: 0x86b9ff }
        }
    }
}

impl Bar {
    pub fn draw(&self, pixels: &mut [u8], width: i32) {
        let theme = Theme::new(self.prefs.light);
        for px in pixels.as_chunks_mut::<4>().0 { *px = canvas::color(theme.background); }
        let mut canvas = Canvas::new(pixels, width, HEIGHT as i32);
        let edge = if self.prefs.bottom { 0 } else { HEIGHT as i32 - 1 };
        canvas.rect(0, edge, width, 1, 0, theme.line);
        if self.controls.is_empty() { return }
        let mut last = 0;
        for control in &self.controls {
            let Control { left, width: w, action, label } = *control;
            let center = left + w / 2;
            let hot = self.hover == Some(action);
            match action {
                Action::Apps => {
                    canvas.rect(left, 6, w, 40, 9, if hot { 0x476cec } else { 0x3157d7 });
                    let wide = w > 60;
                    canvas.icon(Icon::Logo, if wide { left + 21 } else { center }, 26, 27);
                    if wide { canvas.label(label, center + 12, 26, w - 38, 17., 0xffffff); }
                }
                Action::Exit => {
                    if hot { canvas.rect(left, 6, w, 40, 8, 0xad344b); }
                    canvas.icon(Icon::Power(if hot { 0xffffff } else { theme.text }), center, 26, 23);
                }
                Action::ShowDesktop => {
                    if hot { canvas.rect(left, 1, w, 50, 0, theme.hover); }
                    canvas.rect(left, 9, 1, 34, 0, theme.muted);
                }
                Action::Cancel | Action::Confirm => {
                    let confirm = action == Action::Confirm;
                    let ink = if confirm { 0xffffff } else { theme.text };
                    let fill = match (confirm, hot) {
                        (true, true) => 0xc63851, (true, false) => 0xa6223f,
                        (false, true) => theme.hover, (false, false) => theme.tile,
                    };
                    canvas.rect(left, 7, w, 38, 8, fill);
                    canvas.label(label, center, 26, w - 8, 16., ink);
                    if confirm { canvas.label("End the Varco session?", left / 2, 26, left - 12, 17., theme.text); }
                }
                Action::Task(id) => {
                    if let Some(task) = self.tasks.iter().find(|t| t.id == id) {
                        if last < left - 6 && width >= 760 {
                            canvas.rect(left - 12, 12, 1, 28, 0, theme.line);
                        }
                        self.window(&mut canvas, &theme, control, task);
                    }
                }
                _ => {
                    if hot { canvas.rect(left, 6, w, 40, 8, theme.hover); }
                    canvas.icon(Icon::app(action), center, 26, 29.min(w - 2));
                }
            }
            if !matches!(action, Action::Exit | Action::ShowDesktop) { last = left + w; }
        }
        if width >= 240 && self.controls[0].action != Action::Confirm {
            self.tray(&mut canvas, &theme, width, last);
        }
    }

    fn window(&self, canvas: &mut Canvas, theme: &Theme, control: &Control, task: &Task) {
        let (x, w) = (control.left, control.width);
        let center = x + w / 2;
        let active = task.focused && !task.minimized;
        let fill = if self.hover == Some(control.action) { theme.hover } else if active { theme.active } else { theme.tile };
        canvas.rect(x, 6, w, 40, 8, fill);
        let (icon, fallback) = Icon::window(&task.app);
        let title = if task.title.is_empty() { fallback } else { task.title.as_str() };
        let wide = w >= 74;
        canvas.icon(icon, if wide { x + 20 } else { center }, 25, 23.min(w - 4));
        if wide {
            let ink = if task.minimized { theme.muted } else { theme.text };
            canvas.left_label(title, x + 38, 25, w - 45, 15.5, ink);
        }
        let length = if active { 26.min(w - 6) } else if task.minimized { 6 } else { 12 };
        canvas.rect(center - length / 2, if self.prefs.bottom { 43 } else { 6 }, length, 3, 1,
            if active { theme.accent } else { theme.muted });
    }

    fn tray(&self, canvas: &mut Canvas, theme: &Theme, width: i32, last: i32) {
        let start = width - tray_width(width);
        let end = width - 63;
        let clock = if width >= 540 { 98 } else { 72 };
        let center = end - clock / 2;
        let notice = !self.prefs.quiet && !self.notice.is_empty();
        let notice_end = if width >= 760 { end - clock - 4 } else { end };
        if notice {
            let x = (last + 10).max(notice_end - 350);
            canvas.icon(Icon::Bell(theme.accent, false), x + 10, 26, 22);
            canvas.message(&self.notice, x + 26, notice_end - x - 30, theme.text);
            if width < 760 { return }
        } else if width >= 760 {
            canvas.rect(start, 13, 1, 26, 0, theme.line);
            let ink = if self.saved { if self.prefs.light { 0x007d62 } else { 0x68e4c2 } } else { theme.muted };
            canvas.icon(Icon::Home(ink, self.saved), start + 16, 26, 20);
            if width >= 1080 {
                let mode = if self.saved { "Persistent home" } else { "Temporary home" };
                canvas.left_label(mode, start + 31, 26, 110, 14., theme.muted);
            }
            canvas.icon(Icon::Bell(theme.muted, self.prefs.quiet), end - clock - 12, 26, 21);
        }
        let timestamp = Local::now().format("%d %b %Y").to_string();
        let small = width < 540;
        canvas.label(&self.clock, center, 17, clock, if small { 12.5 } else { 15.5 }, theme.text);
        canvas.label(&timestamp, center, 35, clock, if small { 12.5 } else { 13.5 }, theme.muted);
    }
}

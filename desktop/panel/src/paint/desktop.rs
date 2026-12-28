use super::{Action, Canvas, HEIGHT, Icon, apps};

struct Shortcut {
    action: Action,
    label: &'static str,
    x: i32,
    y: i32,
}

fn places(w: u32, h: u32, bottom: bool) -> impl Iterator<Item = Shortcut> {
    let rows = h.saturating_sub(HEIGHT) / 94;
    let cols = w / 114;
    let top = if bottom { 0 } else { HEIGHT };
    apps().take(rows.saturating_mul(cols) as usize).enumerate().map(move |(i, (action, label))| Shortcut {
        action, label,
        x: (57 + i as u32 / rows * 114) as i32,
        y: (top + 43 + i as u32 % rows * 94) as i32,
    })
}

pub fn desktop_hit(w: u32, h: u32, (px, py): (f64, f64), bottom: bool) -> Option<Action> {
    places(w, h, bottom).find(|s| (px - s.x as f64).abs() < 53. && (-37.0..49.).contains(&(py - s.y as f64)))
        .map(|s| s.action)
}

pub fn shortcuts(pixels: &mut [u8], w: u32, h: u32, hover: Option<Action>, bottom: bool) {
    let mut canvas = Canvas::new(pixels, w as i32, h as i32);
    for Shortcut { action, label, x, y } in places(w, h, bottom) {
        if hover == Some(action) {
            canvas.tint((x - 53, y - 37, 106, 86), 8, 0xe4efff, 0.38);
            canvas.tint((x - 52, y - 36, 104, 84), 7, 0x375692, 0.44);
        }
        canvas.icon(Icon::app(action), x, y, 49);
        // Keep white text readable over both the sky and darker wallpaper.
        for (dx, dy) in [(-1, 1), (1, 1), (0, 2), (0, 0)] {
            canvas.label(label, x + dx, y + 34 + dy, 102, 15.5, 0x112242);
        }
        canvas.label(label, x, y + 34, 102, 15.5, 0xffffff);
    }
}

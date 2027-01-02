use std::{io::Write, time::{Duration, Instant}};

use chrono::{Local, Timelike};
use image::{DynamicImage, imageops::FilterType};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_session_lock, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{calloop::{EventLoop, LoopHandle}, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState}, registry_handlers,
    seat::{Capability, SeatHandler, SeatState, keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer}},
    session_lock::{SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use varco_preferences::{Preferences, password};
use varco_system::power::{self, Battery};
use wayland_client::{Connection, QueueHandle, globals::registry_queue_init,
    protocol::{wl_keyboard::WlKeyboard, wl_output::{Transform, WlOutput}, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm::Format, wl_surface::WlSurface}};

use crate::canvas::{Canvas, Place};

/// After this many wrong passwords each one makes the next wait longer.
const FREE_TRIES: u32 = 3;

/// Between what is written and the edges of the display.
const EDGE: f32 = 72.;
const FIELD: (f32, f32) = (300., 38.);

/// The veil over the picture, by height: colour, and how much of it from the top to the bottom. It
/// goes the way of the windows, so that text can be read on any picture.
struct Look { veil: u32, from: f32, to: f32, until: f32, ink: u32, field: (u32, f32), edge: (u32, f32), caret: u32, danger: u32 }

const LIGHT: Look = Look { veil: 0xf6f5f3, from: 0.30, to: 0.72, until: 0.78, ink: 0x1c1b1a, field: (0xffffff, 0.72), edge: (0x1c1b19, 0.16), caret: 0x2c54c0, danger: 0xb3261e };
const DARK: Look = Look { veil: 0x0f0e0c, from: 0.42, to: 0.60, until: 1., ink: 0xffffff, field: (0x141311, 0.60), edge: (0xffffff, 0.30), caret: 0xffffff, danger: 0xff9a90 };

type Lines = &'static [&'static [(f32, f32)]];

const ARROW: Lines = &[&[(5., 12.), (19., 12.)], &[(12., 5.), (19., 12.), (12., 19.)]];
const ALERT: Lines = &[&[(12., 8.), (12., 12.)], &[(12., 16.), (12., 16.)]];
const CASE: Lines = &[&[(4., 6.), (16., 6.), (17.4, 6.6), (18., 8.), (18., 16.), (17.4, 17.4), (16., 18.), (4., 18.), (2.6, 17.4), (2., 16.), (2., 8.), (2.6, 6.6), (4., 6.)], &[(22., 10.), (22., 14.)]];
const BOLT: Lines = &[&[(11., 7.), (8., 12.), (12., 12.), (9., 17.)]];
const BARS: Lines = &[&[(6., 10.), (6., 14.)], &[(10., 10.), (10., 14.)], &[(14., 10.), (14., 14.)]];

/// Over the session, or before it for an account and the name of its person.
pub fn lock(login: Option<(String, String)>) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&connection)?;
    let handle = queue.handle();
    let mut events: EventLoop<'static, Screen> = EventLoop::try_new()?;
    let shm = Shm::bind(&globals, &handle)?;
    let prefs = varco_preferences::path().and_then(|file| Preferences::load(&file)).unwrap_or_default();
    let dark = prefs.dark(Local::now().hour());
    let (account, person) = login.map_or_else(|| (None, varco_preferences::person()), |(account, name)| (Some(account), name));
    // Nobody has a password on a disk that is not installed, and any key opens.
    let secret = if account.is_some() { !varco_preferences::live() } else { password::is_set() };
    let mut screen = Screen {
        registry: RegistryState::new(&globals), seats: SeatState::new(&globals, &handle), outputs: OutputState::new(&globals, &handle),
        compositor: CompositorState::bind(&globals, &handle)?, pool: SlotPool::new(1024 * 1024, &shm)?, shm,
        events: events.handle(), lock: None, surfaces: Vec::new(), keyboard: None, mouse: None, over: false,
        picture: prefs.picture(dark).and_then(|path| image::open(path).ok()), secret, prefs, dark, person, account, failed: None,
        battery: battery(),
        typed: String::new(), wrong: 0, wait: None, capitals: false, lit: false, shown: String::new(),
    };
    // The displays are known before the lock: the compositor waits a second for what covers them, and
    // without it shows a plain colour.
    queue.roundtrip(&mut screen)?;
    screen.lock = Some(SessionLockState::new(&globals, &handle).lock(&handle)?);
    screen.cover_all(&handle);
    WaylandSource::new(connection.clone(), queue).insert(events.handle())?;
    while !screen.over {
        events.dispatch(Duration::from_millis(500), &mut screen)?;
        if screen.wait.is_some_and(|until| Instant::now() >= until) { screen.wait = None; }
        screen.battery = battery();
        if screen.words() != screen.shown { screen.draw(); }
    }
    // The compositor has the unlocking before this ends.
    connection.roundtrip()?;
    Ok(())
}

/// How full it is. The time left changes with every reading and is not shown.
fn battery() -> Option<Battery> { power::battery().map(|now| Battery { minutes: None, ..now }) }

struct Face { surface: SessionLockSurface, output: WlOutput, size: (u32, u32), scale: u32, behind: Vec<u8> }

struct Screen {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    pool: SlotPool,
    shm: Shm,
    lock: Option<SessionLock>,
    surfaces: Vec<Face>,
    events: LoopHandle<'static, Screen>,
    keyboard: Option<WlKeyboard>,
    mouse: Option<ThemedPointer>,
    over: bool,
    prefs: Preferences,
    dark: bool,
    person: String,
    battery: Option<Battery>,
    picture: Option<DynamicImage>,
    /// The account to open, before there is a session.
    account: Option<String>,
    /// Why the session did not open, when it is not the password.
    failed: Option<String>,
    /// Whether a password was chosen. Without one any key opens: the screen only covers.
    secret: bool,
    typed: String,
    wrong: u32,
    wait: Option<Instant>,
    capitals: bool,
    /// The pointer is on the arrow.
    lit: bool,
    shown: String,
}

impl Screen {
    fn clock(&self) -> String { Local::now().format(if self.prefs.twelve_hour { "%-I:%M" } else { "%H:%M" }).to_string() }

    /// What is under the field, and whether something went wrong.
    fn note(&self) -> (String, bool) {
        if let Some(why) = &self.failed { return (why.clone(), true) }
        if !self.secret { return ("Press any key to open".into(), false) }
        if let Some(until) = self.wait { return (format!("Wait {} seconds", until.saturating_duration_since(Instant::now()).as_secs() + 1), true) }
        if self.wrong > 0 && self.typed.is_empty() { return ("That is not the password. Try again".into(), true) }
        if self.capitals { return ("Caps Lock is on".into(), false) }
        (if self.typed.is_empty() { "Type your password, then Enter".into() } else { String::new() }, false)
    }

    /// All that is on the screen: it is drawn again when this changes.
    fn words(&self) -> String { format!("{}|{:?}|{}|{}|{:?}", self.clock(), self.note(), self.typed.chars().count(), self.lit, self.battery) }

    fn draw(&mut self) {
        self.shown = self.words();
        let day = Local::now().format("%A %-d %B").to_string();
        let (clock, (note, wrong)) = (self.clock(), self.note());
        let said = Said { clock: &clock, day: &day, person: &self.person, note: &note, wrong, typed: self.secret.then(|| self.typed.chars().count()), lit: self.lit, battery: self.battery };
        let look = if self.dark { &DARK } else { &LIGHT };
        for face in &mut self.surfaces {
            let (w, h) = (face.size.0 * face.scale, face.size.1 * face.scale);
            if w == 0 || h == 0 { continue }
            if face.behind.len() != w as usize * h as usize * 4 { face.behind = behind(self.picture.as_ref(), self.prefs.colours(self.dark), look, w, h); }
            let Ok((buffer, pixels)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, Format::Argb8888) else {
                eprintln!("Could not allocate the lock screen");
                continue;
            };
            pixels.copy_from_slice(&face.behind);
            paint(pixels, face.size, face.scale, look, &said);
            let surface = face.surface.wl_surface();
            surface.set_buffer_scale(face.scale as i32);
            surface.damage_buffer(0, 0, w as i32, h as i32);
            if buffer.attach_to(surface).is_ok() { surface.commit(); }
        }
    }

    fn open(&mut self) {
        if let Some(lock) = self.lock.take() { lock.unlock(); }
        self.over = true;
    }

    /// Whether a key or a press means something now. It can be opened only once the compositor has
    /// locked, a moment after it is first seen.
    fn hears(&mut self) -> bool {
        if !self.lock.as_ref().is_some_and(SessionLock::is_locked) { return false }
        if !self.secret && self.right("") { self.open(); }
        self.secret && self.wait.is_none()
    }

    /// Asks whoever knows the password. At the login a right one opens the session too.
    fn right(&mut self, typed: &str) -> bool {
        self.failed = None;
        let Some(account) = &self.account else { return !self.secret || password::check(typed) };
        crate::login::open(account, typed).unwrap_or_else(|error| {
            eprintln!("The session did not open: {error}");
            self.failed = Some("The session did not open. Try again".into());
            false
        })
    }

    fn enter(&mut self) {
        if self.typed.is_empty() { return }
        let typed = std::mem::take(&mut self.typed);
        if self.right(&typed) { return self.open() }
        if self.failed.is_some() { return }
        self.wrong += 1;
        if self.wrong > FREE_TRIES { self.wait = Some(Instant::now() + Duration::from_secs(5 << (self.wrong - FREE_TRIES - 1).min(5))); }
    }

    fn key(&mut self, event: KeyEvent) {
        if !self.hears() { return }
        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => self.enter(),
            Keysym::BackSpace => { self.typed.pop(); }
            Keysym::Escape => self.typed.clear(),
            _ => if let Some(text) = event.utf8 { self.typed.extend(text.chars().filter(|c| !c.is_control()).take(256usize.saturating_sub(self.typed.len()))); },
        }
        self.draw();
    }

    fn cover_all(&mut self, qh: &QueueHandle<Self>) {
        for output in self.outputs.outputs().collect::<Vec<_>>() { self.cover(output, qh); }
    }

    fn cover(&mut self, output: WlOutput, qh: &QueueHandle<Self>) {
        if self.surfaces.iter().any(|face| face.output == output) { return }
        let Some(lock) = &self.lock else { return };
        let surface = lock.create_lock_surface(self.compositor.create_surface(qh), &output, qh);
        let scale = self.outputs.info(&output).map_or(1, |info| info.scale_factor.max(1)) as u32;
        self.surfaces.push(Face { surface, output, size: (0, 0), scale, behind: Vec::new() });
    }
}

/// The background under its veil.
fn behind(picture: Option<&DynamicImage>, (top, bottom): (u32, u32), look: &Look, w: u32, h: u32) -> Vec<u8> {
    let mut pixels = if let Some(picture) = picture {
        picture.resize_to_fill(w, h, FilterType::Triangle).into_rgba8().into_raw()
    } else {
        let part = |y: u32, shift: u32| {
            let (a, b) = ((top >> shift & 255) as f32, (bottom >> shift & 255) as f32);
            (a + (b - a) * y as f32 / h as f32) as u8
        };
        (0..h).flat_map(|y| [part(y, 16), part(y, 8), part(y, 0), 255].repeat(w as usize)).collect()
    };
    for (y, row) in pixels.chunks_exact_mut(w as usize * 4).enumerate() {
        let part = look.from + (look.to - look.from) * (y as f32 / h as f32 / look.until).min(1.);
        for px in row.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            for (c, veil) in px.iter_mut().zip(look.veil.to_le_bytes()) { *c = (*c as f32 * (1. - part) + veil as f32 * part).round() as u8; }
            px[3] = 255;
        }
    }
    pixels
}

/// What is written on the background. `typed` is how many characters, `None` without a password.
struct Said<'a> { clock: &'a str, day: &'a str, person: &'a str, note: &'a str, wrong: bool, typed: Option<usize>, lit: bool, battery: Option<Battery> }

/// The place of the field on a display of this size: less room around it on a small one.
fn field((w, h): (f32, f32)) -> Place {
    let (left, below) = (EDGE.min(w / 12.), EDGE.min(h / 8.));
    (left, h - below - 26. - FIELD.1, FIELD.0.min(w - 2. * left), FIELD.1)
}

/// The arrow at its right end.
fn arrow(size: (f32, f32)) -> Place {
    let (x, y, w, h) = field(size);
    (x + w - h, y, h, h)
}

fn paint(pixels: &mut [u8], size: (u32, u32), scale: u32, look: &Look, said: &Said) {
    let mut canvas = Canvas::new(pixels, ((size.0 * scale) as i32, (size.1 * scale) as i32), scale as f32);
    let size = (size.0 as f32, size.1 as f32);
    let place @ (x, y, w, h) = field(size);
    let room = size.0 - 2. * x;
    canvas.text(said.clock, (x - 5., y - 142.), room, 96., true, look.ink, false);
    canvas.text(said.day, (x, y - 76.), room, 17., false, look.ink, false);
    canvas.text(said.person, (x, y - 19.), room, 13., true, look.ink, false);
    let under = y + h + 18.;
    let mut battery = 0.;
    if let Some(now) = said.battery {
        let right = size.0 - x.min(32.);
        let wide = canvas.text(&format!("{}%", now.percent), (right, under), room, 12., false, look.ink, true);
        let (at, bars) = ((right - wide - 28., under - 9.), usize::from(now.percent > 10) + usize::from(now.percent > 35) + usize::from(now.percent > 75));
        let ink = if now.percent <= 10 && !now.charging { look.danger } else { look.ink };
        canvas.strokes(at, 18., CASE, ink);
        canvas.strokes(at, 18., if now.charging { BOLT } else { &BARS[..bars] }, ink);
        battery = wide + 44.;
    }
    let Some(typed) = said.typed else {
        canvas.text(said.note, (x, y + 10.), room, 13., false, look.ink, false);
        return;
    };
    canvas.plate(place, 6., look.field.0, look.field.1);
    canvas.outline(place, 6., 1., look.edge.0, look.edge.1);
    let (button, middle) = (arrow(size), y + h / 2.);
    // As many as fit: a long password shows no more than that it is long.
    let dots = typed.min(((w - h - 22.) / 8.) as usize) as f32;
    for dot in 0..dots as i32 { canvas.plate((x + 14. + dot as f32 * 8., middle - 2.5, 5., 5.), 2.5, look.ink, 1.); }
    canvas.plate((x + 14. + dots * 8., middle - 8., 1.5, 16.), 0.75, look.caret, 1.);
    if said.lit { canvas.plate((button.0 + 4., button.1 + 4., h - 8., h - 8.), 6., look.ink, 0.09); }
    canvas.strokes((button.0 + 11., middle - 8.), 16., ARROW, look.ink);
    let mut from = x;
    if said.wrong {
        canvas.outline((x, under - 6.5, 13., 13.), 6.5, 1.2, look.danger, 1.);
        canvas.strokes((x - 1.5, under - 8.), 16., ALERT, look.danger);
        from += 21.;
    }
    canvas.text(said.note, (from, under), size.0 - from - x.min(32.) - battery, 12., false, look.ink, false);
}

impl SessionLockHandler for Screen {
    fn locked(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: SessionLock) {
        // Nothing of the session is on a display any more: `--watch` lets the computer sleep now.
        let _ = writeln!(std::io::stdout(), "Locked");
        if self.account.is_some() { eprintln!("Varco OS: login ready"); }
        self.cover_all(qh);
    }

    /// Another lock is there already, or the compositor has none.
    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) { self.over = true; }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: SessionLockSurface, configure: SessionLockSurfaceConfigure, _: u32) {
        if let Some(face) = self.surfaces.iter_mut().find(|face| face.surface.wl_surface() == surface.wl_surface()) { face.size = configure.new_size; }
        self.draw();
    }
}

impl KeyboardHandler for Screen {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, event: KeyEvent) { self.key(event); }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, modifiers: Modifiers, _: u32) {
        if self.capitals != modifiers.caps_lock { self.capitals = modifiers.caps_lock; self.draw(); }
    }
}

impl PointerHandler for Screen {
    fn pointer_frame(&mut self, connection: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for event in events {
            let Some(size) = self.surfaces.iter().find(|face| face.surface.wl_surface() == &event.surface).map(|face| face.size) else { continue };
            let ((x, y), (left, top, w, h)) = ((event.position.0 as f32, event.position.1 as f32), arrow((size.0 as f32, size.1 as f32)));
            let on = self.secret && (left..left + w).contains(&x) && (top..top + h).contains(&y);
            match event.kind {
                PointerEventKind::Enter { .. } => if let Some(mouse) = &self.mouse { let _ = mouse.set_cursor(connection, CursorIcon::Default); },
                // 0x110 is the left button.
                PointerEventKind::Press { button: 0x110, .. } => if self.hears() && on { self.enter(); self.draw(); },
                _ => {}
            }
            let lit = on && !matches!(event.kind, PointerEventKind::Leave { .. });
            if self.lit != lit { self.lit = lit; self.draw(); }
        }
    }
}

impl SeatHandler for Screen {
    fn seat_state(&mut self) -> &mut SeatState { &mut self.seats }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Pointer && self.mouse.is_none() {
            let cursor = self.compositor.create_surface(qh);
            self.mouse = self.seats.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor, ThemeSpec::default()).ok();
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let again = Box::new(|screen: &mut Self, _: &WlKeyboard, event| screen.key(event));
            self.keyboard = self.seats.get_keyboard_with_repeat(qh, &seat, None, self.events.clone(), again).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && let Some(keyboard) = self.keyboard.take() { keyboard.release(); }
        if capability == Capability::Pointer { self.mouse = None; }
    }
}

impl CompositorHandler for Screen {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, scale: i32) {
        if let Some(face) = self.surfaces.iter_mut().find(|face| face.surface.wl_surface() == surface) { face.scale = scale.max(1) as u32; }
        self.draw();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}

impl OutputHandler for Screen {
    fn output_state(&mut self) -> &mut OutputState { &mut self.outputs }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: WlOutput) {
        if self.lock.as_ref().is_some_and(SessionLock::is_locked) { self.cover(output, qh); }
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) { self.surfaces.retain(|face| face.output != output); }
}

impl ShmHandler for Screen {
    fn shm_state(&mut self) -> &mut Shm { &mut self.shm }
}

impl ProvidesRegistryState for Screen {
    fn registry(&mut self) -> &mut RegistryState { &mut self.registry }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Screen);
delegate_output!(Screen);
delegate_shm!(Screen);
delegate_seat!(Screen);
delegate_keyboard!(Screen);
delegate_pointer!(Screen);
delegate_session_lock!(Screen);
delegate_registry!(Screen);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_is_drawn_at_any_size() {
        let battery = Some(Battery { percent: 68, charging: false, minutes: None });
        for (w, h, scale) in [(1280, 800, 1), (1280, 800, 2), (400, 300, 1), (64, 48, 1), (1, 1, 1)] {
            for look in [&LIGHT, &DARK] {
                let clean = behind(None, (0xd6d0c6, 0x242528), look, w * scale, h * scale);
                assert_eq!(clean.len(), (w * h * scale * scale * 4) as usize);
                let mut pixels = clean.clone();
                paint(&mut pixels, (w, h), scale, look, &Said { clock: "23:59", day: "Wednesday 30 December", person: "Robin Vale", note: "Wait 5 seconds", wrong: true, typed: Some(40), lit: true, battery });
                assert!(pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
                if w > 100 { assert!(pixels != clean); }
            }
        }
    }

    #[test]
    fn the_arrow_is_in_the_field() {
        for size in [(1440., 900.), (720., 900.), (400., 300.)] {
            let ((x, y, w, h), (left, top, wide, high)) = (field(size), arrow(size));
            assert!(x > 0. && y > 0. && x + w < size.0 && y + h < size.1, "{size:?}");
            assert_eq!((left + wide, top, high), (x + w, y, h));
        }
    }
}

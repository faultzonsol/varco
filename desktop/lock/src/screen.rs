use std::{io::Write, time::{Duration, Instant}};

use chrono::Local;
use image::{DynamicImage, imageops::FilterType};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_registry, delegate_seat, delegate_session_lock, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{calloop::{EventLoop, LoopHandle}, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState}, registry_handlers,
    seat::{Capability, SeatHandler, SeatState, keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers}},
    session_lock::{SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use varco_preferences::{Preferences, password};
use wayland_client::{Connection, QueueHandle, globals::registry_queue_init,
    protocol::{wl_keyboard::WlKeyboard, wl_output::{Transform, WlOutput}, wl_seat::WlSeat, wl_shm::Format, wl_surface::WlSurface}};

use crate::canvas::Canvas;

/// After this many wrong passwords each one makes the next wait longer.
const FREE_TRIES: u32 = 3;

pub fn lock() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&connection)?;
    let handle = queue.handle();
    let mut events: EventLoop<'static, Screen> = EventLoop::try_new()?;
    let shm = Shm::bind(&globals, &handle)?;
    let prefs = varco_preferences::path().and_then(|file| Preferences::load(&file)).unwrap_or_default();
    let mut screen = Screen {
        registry: RegistryState::new(&globals), seats: SeatState::new(&globals, &handle), outputs: OutputState::new(&globals, &handle),
        compositor: CompositorState::bind(&globals, &handle)?, pool: SlotPool::new(1024 * 1024, &shm)?, shm,
        events: events.handle(), lock: None, surfaces: Vec::new(), keyboard: None, over: false,
        picture: prefs.picture().and_then(|path| image::open(path).ok()), secret: password::is_set(), prefs,
        typed: String::new(), wrong: 0, wait: None, capitals: false, shown: String::new(),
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
        if screen.words() != screen.shown { screen.draw(); }
    }
    // The compositor has the unlocking before this ends.
    connection.roundtrip()?;
    Ok(())
}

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
    over: bool,
    prefs: Preferences,
    picture: Option<DynamicImage>,
    /// Whether a password was chosen. Without one any key opens: the screen only covers.
    secret: bool,
    typed: String,
    wrong: u32,
    wait: Option<Instant>,
    capitals: bool,
    shown: String,
}

impl Screen {
    fn clock(&self) -> String { Local::now().format(if self.prefs.twelve_hour { "%-I:%M" } else { "%H:%M" }).to_string() }

    fn note(&self) -> String {
        if !self.secret { return "Press any key to open".into() }
        if let Some(until) = self.wait { return format!("Wait {} seconds", until.saturating_duration_since(Instant::now()).as_secs() + 1) }
        if self.wrong > 0 && self.typed.is_empty() { return "That is not the password. Try again".into() }
        if self.capitals { return "Caps Lock is on".into() }
        if self.typed.is_empty() { "Type your password, then Enter".into() } else { String::new() }
    }

    /// All that is written on the screen: it is drawn again when this changes.
    fn words(&self) -> String { format!("{}|{}|{}", self.clock(), self.note(), self.typed.chars().count()) }

    fn draw(&mut self) {
        self.shown = self.words();
        let (clock, note, typed) = (self.clock(), self.note(), self.typed.chars().count());
        let day = Local::now().format("%A, %-d %B").to_string();
        for face in &mut self.surfaces {
            let (w, h) = (face.size.0 * face.scale, face.size.1 * face.scale);
            if w == 0 || h == 0 { continue }
            if face.behind.len() != w as usize * h as usize * 4 { face.behind = behind(self.picture.as_ref(), &self.prefs, w, h); }
            let Ok((buffer, pixels)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, Format::Argb8888) else {
                eprintln!("Could not allocate the lock screen");
                continue;
            };
            pixels.copy_from_slice(&face.behind);
            paint(pixels, (w as i32, h as i32), face.scale as i32, [&clock, &day, &note], self.secret.then_some((typed, self.wrong > 0 && typed == 0)));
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

    fn key(&mut self, event: KeyEvent) {
        // It can be opened only once the compositor has locked, a moment after it is first seen.
        if !self.lock.as_ref().is_some_and(SessionLock::is_locked) { return }
        if !self.secret { return self.open() }
        if self.wait.is_some() { return }
        match event.keysym {
            Keysym::Return | Keysym::KP_Enter if !self.typed.is_empty() => {
                if password::check(&std::mem::take(&mut self.typed)) { return self.open() }
                self.wrong += 1;
                if self.wrong > FREE_TRIES { self.wait = Some(Instant::now() + Duration::from_secs(5 << (self.wrong - FREE_TRIES - 1).min(5))); }
            }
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

/// The background, darker, so that white text can be read on any picture.
fn behind(picture: Option<&DynamicImage>, prefs: &Preferences, w: u32, h: u32) -> Vec<u8> {
    let mut pixels = if let Some(picture) = picture {
        picture.resize_to_fill(w, h, FilterType::Triangle).into_rgba8().into_raw()
    } else {
        let (top, bottom) = prefs.colours();
        let part = |y: u32, shift: u32| {
            let (a, b) = ((top >> shift & 255) as f32, (bottom >> shift & 255) as f32);
            (a + (b - a) * y as f32 / h as f32) as u8
        };
        (0..h).flat_map(|y| [part(y, 16), part(y, 8), part(y, 0), 255].repeat(w as usize)).collect()
    };
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        for c in &mut px[..3] { *c = (u16::from(*c) * 11 / 20) as u8; }
        px[3] = 255;
    }
    pixels
}

/// `field` has how many characters are typed, and whether the last password was wrong.
fn paint(pixels: &mut [u8], (w, h): (i32, i32), s: i32, [clock, day, note]: [&str; 3], field: Option<(usize, bool)>) {
    let mut canvas = Canvas::new(pixels, w, h);
    let (middle, top) = (w / 2, h * 3 / 10);
    let size = |n: f32| n * s as f32;
    canvas.label(clock, middle, top, w, size(104.), 0xffffff);
    canvas.label(day, middle, top + 74 * s, w, size(21.), 0xf0f1f4);
    let line = h * 7 / 10;
    if let Some((typed, wrong)) = field {
        let (wide, high) = (280 * s, 44 * s);
        canvas.tint((middle - wide / 2, line - high / 2, wide, high), 12 * s, 0xffffff, if wrong { 0.10 } else { 0.18 });
        if wrong { canvas.rect(middle - wide / 2 + 14 * s, line + high / 2 - 3 * s, wide - 28 * s, 2 * s, s, 0xff7b84); }
        // As many as fit: a long password shows no more than that it is long.
        let dots = typed.min(18) as i32;
        for dot in 0..dots { canvas.rect(middle + (dot * 14 - (dots - 1) * 7 - 4) * s, line - 4 * s, 8 * s, 8 * s, 4 * s, 0xffffff); }
    }
    canvas.label(note, middle, line + if field.is_some() { 44 * s } else { 0 }, w, size(14.5), 0xf0f1f4);
}

impl SessionLockHandler for Screen {
    fn locked(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: SessionLock) {
        // Nothing of the session is on a display any more: `--watch` lets the computer sleep now.
        let _ = writeln!(std::io::stdout(), "Locked");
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

impl SeatHandler for Screen {
    fn seat_state(&mut self) -> &mut SeatState { &mut self.seats }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() { 
            let again = Box::new(|screen: &mut Self, _: &WlKeyboard, event| screen.key(event));
            self.keyboard = self.seats.get_keyboard_with_repeat(qh, &seat, None, self.events.clone(), again).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && let Some(keyboard) = self.keyboard.take() { keyboard.release(); }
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
delegate_session_lock!(Screen);
delegate_registry!(Screen);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_is_drawn_at_any_size() {
        let prefs = Preferences { background: "dawn".into(), ..Default::default() };
        for (w, h, scale) in [(1280, 800, 1), (2560, 1600, 2), (64, 48, 1), (1, 1, 1)] {
            let clean = behind(None, &prefs, w, h);
            assert_eq!(clean.len(), (w * h * 4) as usize);
            let mut pixels = clean.clone();
            paint(&mut pixels, (w as i32, h as i32), scale, ["23:59", "Wednesday, 30 December", "Type your password"], Some((40, true)));
            assert!(pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
            if w > 1000 { assert!(pixels != clean); }
        }
    }
}

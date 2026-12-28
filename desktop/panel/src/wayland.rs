use std::{env, fs, process::{Child, Command}, time::{Duration, Instant}};

use chrono::Local;
use image::{DynamicImage, imageops::FilterType};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState}, registry_handlers,
    seat::{Capability, SeatHandler, SeatState, pointer::{BTN_LEFT, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer}},
    shell::{WaylandSurface, wlr_layer::{Anchor, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use varco_windows::Session;
use varco_preferences::{self as config, Preferences};
use wayland_client::{Connection, QueueHandle, globals::registry_queue_init,
    protocol::{wl_output::WlOutput, wl_output::Transform, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm::Format, wl_surface::WlSurface}};

use crate::{notice::Notices, paint::{self, Action, Bar, HEIGHT}};

fn persistent(mounts: &str) -> bool {
    mounts.lines().any(|line| line.split_ascii_whitespace().nth(4) == Some("/home/varco"))
}

fn position(layer: &LayerSurface, prefs: Preferences) {
    let edge = if prefs.bottom { Anchor::BOTTOM } else { Anchor::TOP };
    layer.set_anchor(Anchor::LEFT | Anchor::RIGHT | edge);
    layer.set_size(0, HEIGHT);
    layer.set_exclusive_zone(HEIGHT as i32);
    layer.commit();
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init(&conn)?;
    let handle = queue.handle();
    let mut events = EventLoop::try_new()?;
    WaylandSource::new(conn, queue).insert(events.handle())?;
    let compositor = CompositorState::bind(&globals, &handle)?;
    let layers = LayerShell::bind(&globals, &handle)?;
    let shm = Shm::bind(&globals, &handle)?;
    let layer = |kind, name| layers.create_layer_surface(&handle, compositor.create_surface(&handle), kind, Some(name), None);
    let background = layer(Layer::Background, "varco-background");
    background.set_anchor(Anchor::all());
    background.set_size(0, 0);
    background.set_exclusive_zone(-1);
    background.commit();

    let file = config::path()?;
    let prefs = Preferences::load(&file).unwrap_or_default();
    let panel = layer(Layer::Top, "varco-panel");
    position(&panel, prefs);
    let notices = Notices::default();
    let _bus = notices.serve().map_err(|e| eprintln!("Panel notifications unavailable: {e}")).ok();
    let mut state = Desktop {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &handle),
        outputs: OutputState::new(&globals, &handle),
        pool: SlotPool::new(1024 * 1024, &shm)?,
        compositor, shm, panel, background, pointer: None, width: 0, screen: (0, 0),
        start_id: None, session: Session::current(), background_pixels: Vec::new(), desktop_hover: None, last_click: None,
        wallpaper: image::open("/usr/share/varco-arches.png").ok(),
        closed: false, children: Vec::new(), confirm: None,
        bar: Bar {
            tasks: Vec::new(), prefs, clock: paint::clock(prefs, Local::now()), hover: None, controls: Vec::new(), notice: String::new(),
            saved: fs::read_to_string("/proc/self/mountinfo").is_ok_and(|text| persistent(&text)),
        },
    };
    let interval = Duration::from_millis(400);
    let mut next = Instant::now();
    while !state.closed {
        events.dispatch(next.saturating_duration_since(Instant::now()), &mut state)?;
        if Instant::now() < next { continue }
        next = Instant::now() + interval;
        state.children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
        let old = state.bar.prefs;
        let prefs = Preferences::load(&file).unwrap_or(old);
        let clock = paint::clock(prefs, Local::now());
        let notice = notices.current(prefs.quiet);
        let expired = state.confirm.is_some_and(|until| Instant::now() >= until);
        if expired { state.confirm = None; }
        let tasks_changed = state.refresh_tasks();
        if tasks_changed || prefs != old || expired || state.bar.clock != clock || state.bar.notice != notice {
            state.bar.prefs = prefs;
            state.bar.clock = clock;
            state.bar.notice = notice;
            if old.bottom != prefs.bottom { position(&state.panel, prefs); }
            if old.plain_background != prefs.plain_background { state.background_pixels.clear(); }
            if old.plain_background != prefs.plain_background || old.bottom != prefs.bottom { state.draw_background(); }
            state.draw();
        }
    }
    Ok(())
}

struct Desktop {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    pool: SlotPool,
    compositor: CompositorState,
    shm: Shm,
    panel: LayerSurface,
    background: LayerSurface,
    pointer: Option<ThemedPointer>,
    width: u32,
    screen: (u32, u32),
    wallpaper: Option<DynamicImage>,
    background_pixels: Vec<u8>,
    desktop_hover: Option<Action>,
    last_click: Option<(Action, Instant)>,
    start_id: Option<u64>,
    session: Option<Session>,
    closed: bool,
    children: Vec<Child>,
    confirm: Option<Instant>,
    bar: Bar,
}

fn present(pool: &mut SlotPool, layer: &LayerSurface, width: u32, height: u32, draw: impl FnOnce(&mut [u8])) {
    if width == 0 || height == 0 { return }
    let Ok((buffer, pixels)) = pool.create_buffer(width as i32, height as i32, width as i32 * 4, Format::Argb8888) else {
        eprintln!("Could not allocate a Wayland buffer");
        return;
    };
    draw(pixels);
    layer.wl_surface().damage_buffer(0, 0, width as i32, height as i32);
    if buffer.attach_to(layer.wl_surface()).is_ok() { layer.commit(); }
}

impl Desktop {
    fn draw(&mut self) {
        let width = self.width as i32;
        self.bar.controls = paint::layout(width, self.confirm.is_some(), &self.bar.tasks);
        present(&mut self.pool, &self.panel, self.width, HEIGHT, |pixels| self.bar.draw(pixels, width));
    }

    fn refresh_tasks(&mut self) -> bool {
        if let Some(session) = self.session && let Ok((tasks, menu)) = session.desktop() {
            if menu != self.start_id && let Some(id) = menu {
                let _ = session.place_start(id, self.bar.prefs.bottom);
            }
            self.start_id = menu;
            if tasks != self.bar.tasks {
                self.bar.tasks = tasks;
                return true;
            }
        }
        false
    }

    fn draw_background(&mut self) {
        let (w, h) = self.screen;
        if w == 0 || h == 0 { return }
        if self.background_pixels.is_empty() {
            self.background_pixels = if let Some(image) = &self.wallpaper && !self.bar.prefs.plain_background {
                let mut rgba = image.resize_to_fill(w, h, FilterType::Triangle).into_rgba8().into_raw();
                for px in rgba.as_chunks_mut::<4>().0 { px.swap(0, 2); }
                rgba
            } else {
                [64, 39, 26, 255].repeat(w as usize * h as usize)
            };
        }
        present(&mut self.pool, &self.background, w, h, |pixels| {
            pixels.copy_from_slice(&self.background_pixels);
            paint::shortcuts(pixels, w, h, self.desktop_hover, self.bar.prefs.bottom);
        });
    }

    fn activate(&mut self, action: Action) {
        let mut command = match action {
            Action::Task(_) | Action::ShowDesktop => {
                if let Some(session) = self.session {
                    let result = if let Action::Task(id) = action { session.activate(id) } else { session.show_desktop() };
                    if let Err(e) = result { eprintln!("Window action failed: {e}"); }
                    self.refresh_tasks();
                }
                return;
            }
            Action::Browser => Command::new("varco"),
            Action::Apps => { let mut cmd = Command::new("varco-shell"); cmd.arg("--toggle"); cmd }
            Action::Files => Command::new("varco-files"),
            Action::Terminal => Command::new("varco-terminal"),
            Action::Settings => Command::new("varco-settings"),
            Action::Exit => {
                self.confirm = Some(Instant::now() + Duration::from_secs(12));
                return;
            }
            Action::Cancel => { self.confirm = None; return }
            Action::Confirm => {
                if self.confirm.take().is_none_or(|until| Instant::now() >= until) { return }
                if env::var_os("NIRI_SOCKET").is_some() {
                    let mut cmd = Command::new("niri");
                    cmd.args(["msg", "action", "quit", "--skip-confirmation"]);
                    cmd
                } else {
                    let mut cmd = Command::new("swaymsg");
                    cmd.arg("exit");
                    cmd
                }
            }
        };
        match command.spawn() {
            Ok(child) => self.children.push(child),
            Err(error) => eprintln!("Could not start {action:?}: {error}"),
        }
    }
}

impl PointerHandler for Desktop {
    fn pointer_frame(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for event in events {
            let desktop = &event.surface == self.background.wl_surface();
            if !desktop && &event.surface != self.panel.wl_surface() { continue }
            let over = if matches!(event.kind, PointerEventKind::Leave { .. }) {
                None
            } else if desktop {
                paint::desktop_hit(self.screen.0, self.screen.1, event.position, self.bar.prefs.bottom)
            } else {
                paint::hit(&self.bar.controls, event.position)
            };
            let clicked = matches!(event.kind, PointerEventKind::Press { button: BTN_LEFT, .. });
            let previous = if desktop { self.desktop_hover } else { self.bar.hover };
            if over != previous || matches!(event.kind, PointerEventKind::Enter { .. }) {
                let icon = if over.is_some() { CursorIcon::Pointer } else { CursorIcon::Default };
                if let Some(pointer) = &self.pointer { let _ = pointer.set_cursor(conn, icon); }
            }
            if desktop {
                if clicked {
                    if let Some(session) = self.session { let _ = session.dismiss_start(); }
                    let last = self.last_click.take();
                    if let Some(action) = over {
                        if last.is_some_and(|(prev, time)| prev == action && time.elapsed() < Duration::from_millis(500)) {
                            self.activate(action);
                        } else {
                            self.last_click = Some((action, Instant::now()));
                        }
                    }
                }
                if previous != over {
                    self.desktop_hover = over;
                    self.draw_background();
                }
            } else if over != previous || clicked {
                self.bar.hover = over;
                if clicked && let Some(action) = over { self.activate(action); }
                self.draw();
            }
        }
    }
}

impl LayerShellHandler for Desktop {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) { self.closed = true; }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, config: LayerSurfaceConfigure, _: u32) {
        if layer == &self.panel {
            self.width = config.new_size.0;
            self.draw();
        } else {
            if self.screen != config.new_size { self.background_pixels.clear(); }
            self.screen = config.new_size;
            self.draw_background();
        }
    }
}

impl SeatHandler for Desktop {
    fn seat_state(&mut self) -> &mut SeatState { &mut self.seats }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            self.pointer = self.seats.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::default()).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, cap: Capability) {
        if cap == Capability::Pointer { self.pointer = None; }
    }
}

impl CompositorHandler for Desktop {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}

impl OutputHandler for Desktop {
    fn output_state(&mut self) -> &mut OutputState { &mut self.outputs }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ShmHandler for Desktop {
    fn shm_state(&mut self) -> &mut Shm { &mut self.shm }
}

impl ProvidesRegistryState for Desktop {
    fn registry(&mut self) -> &mut RegistryState { &mut self.registry }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Desktop);
delegate_output!(Desktop);
delegate_shm!(Desktop);
delegate_seat!(Desktop);
delegate_pointer!(Desktop);
delegate_layer!(Desktop);
delegate_registry!(Desktop);

#[cfg(test)]
mod tests {
    use super::persistent;

    #[test]
    fn only_a_home_mount_changes_the_indicator() {
        assert!(!persistent("1 0 0:1 / / rw - rootfs rootfs rw"));
        assert!(!persistent("2 1 1:0 / /home/varco/tmp rw - tmpfs tmpfs rw"));
        assert!(persistent("2 1 1:0 / /home/varco rw - ext4 /dev/vdb rw"));
    }
}

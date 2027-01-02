//! What the desktop knows, and what happens when something of it changes.

use std::{collections::HashMap, fs, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, RecvTimeoutError}}, time::{Duration, Instant, SystemTime}};

use chrono::{DateTime, Local, Timelike};
use gpui_kit::*;
use uuid::Uuid;
use varco_preferences::{self as config, Preferences};
use varco_shell::{apps::{self, Program}, start};
use varco_system::{bluetooth, network::{self, Network}, power::{self, Battery}, sound::{self, Level}};
use varco_ui::theme::Palette;
use varco_windows::{Session, Task};

use crate::{ask, bar::{Bar, HEIGHT}, bus::{Bus, Event, Note}, float::{self, Osd}, popup::{self, Popup}, portal::Portal, wall::{Shade, Wall}};

/// What a key of the compositor may ask, as `varco-panel --name`.
pub const COMMANDS: &[&str] = &[
    "start", "quick", "notifications", "power", "lock", "not-locked", "windows", "screenshot", "volume-up", "volume-down", "mute", "mute-microphone",
    "light-up", "light-down", "pin-1", "pin-2", "pin-3", "pin-4", "pin-5", "pin-6", "pin-7", "pin-8", "pin-9",
];

/// How many notifications the list keeps.
const KEPT: usize = 60;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub network: Network,
    pub sound: Option<Level>,
    pub battery: Option<Battery>,
    pub light: Option<f32>,
    /// On or off, and the name of what is connected.
    pub bluetooth: Option<(bool, Option<String>)>,
}

pub struct Desk {
    pub prefs: Preferences,
    pub now: DateTime<Local>,
    pub apps: Vec<Program>,
    pub tasks: Vec<Task>,
    pub session: Option<Session>,
    pub status: Status,
    /// The newest first.
    pub notes: Vec<Note>,
    pub unread: usize,
    /// Those on the screen now, and until when. `None` stays.
    pub toasts: Vec<(Note, Option<Instant>)>,
    /// What is in the home folder ends with the session.
    pub temporary: bool,
    pub desktop: Vec<PathBuf>,
    /// How light the picture of the background is, once it is read.
    pub shade: Option<(PathBuf, Option<Arc<Shade>>)>,
    pub power: Vec<power::Action>,
    pub popup: Option<(Popup, AnyWindowHandle)>,
    /// Who asked for it with a key. Dropped, it tells them that it has the keyboard, or is closed.
    pub asked: Vec<mpsc::Sender<()>>,
    pub floats: float::Floats,
    read: Option<SystemTime>,
    /// The background and the panel of each display.
    screens: HashMap<DisplayId, [AnyWindowHandle; 2]>,
    /// The displays by name, with their sizes, as the compositor has them now.
    sizes: Vec<(String, (u32, u32))>,
    bus: Option<Bus>,
    portal: Option<Portal>,
    /// The light or dark setting as the portal says it.
    told: Arc<AtomicBool>,
}

struct Shared(Entity<Desk>);

impl Global for Shared {}

pub fn desk(cx: &App) -> Entity<Desk> { cx.global::<Shared>().0.clone() }

pub fn run() {
    varco_ui::run(|cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        let (events, heard) = async_channel::unbounded();
        let file = config::path().ok();
        let prefs = file.as_deref().and_then(|file| Preferences::load(file).ok()).unwrap_or_default();
        let now = Local::now();
        let bus = Bus::serve(events).map_err(|error| eprintln!("Panel notifications unavailable: {error}")).ok();
        let (asks, asked) = async_channel::unbounded();
        let told = Arc::new(AtomicBool::new(prefs.dark(now.hour())));
        let portal = Portal::serve(told.clone(), asks.clone()).map_err(|error| eprintln!("The desktop portal is unavailable: {error}")).ok();
        let desk = cx.new(|_| Desk {
            prefs, now, apps: apps::own(), tasks: Vec::new(), session: Session::current(), status: Status::default(),
            notes: Vec::new(), unread: 0, toasts: Vec::new(), temporary: temporary(), desktop: Vec::new(), shade: None, power: Vec::new(), popup: None, asked: Vec::new(), floats: Default::default(),
            read: changed(file), screens: HashMap::new(), sizes: Vec::new(), bus, portal, told,
        });
        cx.set_global(Shared(desk.clone()));
        ask::follow(asked, cx);
        ask::serve(asks, cx);

        // Every second: the clock, the settings file, displays that come and go.
        cx.spawn(async move |cx| loop {
            cx.update(|cx| tick(&desk, cx));
            cx.background_executor().timer(Duration::from_secs(1)).await;
        }).detach();
        follow_windows(cx);
        follow_displays(cx);
        follow_system(cx);
        find_apps(cx);
        cx.spawn(async move |cx| while let Ok(event) = heard.recv().await {
            cx.update(|cx| match event {
                Event::Note(note) => receive(note, cx),
                Event::Closed(id) => dismiss(id, 3, cx),
            });
        }).detach();

        let (tell, told) = async_channel::unbounded();
        std::thread::spawn(move || {
            let hear = |command: String| {
                let (asked, done) = mpsc::channel::<()>();
                let answer = if command == "shown" { popup::shown() } else { let _ = tell.try_send((command, asked)); "" };
                move || { let _ = done.recv(); answer.to_owned() }
            };
            if let Err(error) = varco_windows::talk::listen("panel", hear) {
                eprintln!("Keyboard shortcuts for the panel are unavailable: {error}");
            }
        });
        cx.spawn(async move |cx| while let Ok((command, asked)) = told.recv().await {
            cx.update(|cx| {
                obey(&command, cx);
                let popup = self::desk(cx).read(cx).popup.as_ref().map(|(_, window)| *window);
                let waits = popup.is_some_and(|window| window.update(cx, |_, window, _| !window.is_window_active()).unwrap_or(false));
                if waits { self::desk(cx).update(cx, |desk, _| desk.asked.push(asked)); }
            });
        }).detach();
        let (prefs, session) = { let desk = self::desk(cx); let desk = desk.read(cx); (desk.prefs.clone(), desk.session) };
        keyboard(&prefs, session, cx);
        // Locks after the minutes in Settings.
        if apps::executable("varco-lock") {
            let mut command = std::process::Command::new("varco-lock");
            command.arg("--watch");
            let _ = apps::start(command);
        }
    });
}

fn keyboard(prefs: &Preferences, session: Option<Session>, cx: &App) {
    let (Some(session), false, Ok(folder)) = (session, prefs.keyboard.is_empty(), config::folder()) else { return };
    let layout = prefs.keyboard.clone();
    cx.background_executor().spawn(async move {
        if let Err(error) = session.keyboard(&layout, &folder.join("niri.kdl")) { eprintln!("Could not change the keyboard layout: {error}"); }
    }).detach();
}

fn changed(file: Option<PathBuf>) -> Option<SystemTime> { fs::metadata(file?).ok()?.modified().ok() }

/// The home of the live disk without a data disk on it.
fn temporary() -> bool {
    std::env::home_dir().is_some_and(|home| home == PathBuf::from("/home/varco"))
        && fs::read_to_string("/proc/self/mountinfo").is_ok_and(|mounts| !persistent(&mounts))
}

fn persistent(mounts: &str) -> bool {
    mounts.lines().any(|line| line.split_ascii_whitespace().nth(4) == Some("/home/varco"))
}

/// The Desktop folder, under the name the session gives it.
pub fn desktop_folder() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    let named = config::folder().ok().and_then(|dir| fs::read_to_string(dir.parent()?.join("user-dirs.dirs")).ok()).and_then(|text| {
        let line = text.lines().find_map(|line| line.trim().strip_prefix("XDG_DESKTOP_DIR=").map(|path| path.trim_matches('"').to_owned()))?;
        Some(line.strip_prefix("$HOME/").map_or_else(|| PathBuf::from(&line), |rest| home.join(rest)))
    });
    Some(named.filter(|path| path.is_absolute() && *path != home).unwrap_or_else(|| home.join("Desktop")))
}

fn on_desktop() -> Vec<PathBuf> {
    let mut all: Vec<_> = desktop_folder().and_then(|dir| fs::read_dir(dir).ok()).into_iter().flatten().flatten().map(|entry| entry.path())
        .filter(|path| !path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))).take(200).collect();
    all.sort_by_cached_key(|path| (!path.is_dir(), path.file_name().map(|name| name.to_string_lossy().to_lowercase())));
    all
}

fn tick(desk: &Entity<Desk>, cx: &mut App) {
    let file = config::path().ok();
    desk.update(cx, |desk, cx| {
        let before = desk.clock();
        let day = desk.now.date_naive();
        desk.now = Local::now();
        let read = changed(file.clone());
        // An incomplete file cannot be seen: it is replaced whole. One that is not valid is left alone.
        if read != desk.read && let Some(prefs) = file.and_then(|file| Preferences::load(&file).ok()) {
            desk.read = read;
            if prefs.keyboard != desk.prefs.keyboard { keyboard(&prefs, desk.session, cx); }
            if prefs.bottom != desk.prefs.bottom {
                // A layer surface keeps its edge for life.
                for windows in std::mem::take(&mut desk.screens).into_values() { for window in windows { shut(window, cx); } }
            }
            desk.prefs = prefs;
            cx.notify();
        }
        let files = if desk.prefs.desktop_files { on_desktop() } else { Vec::new() };
        if files != desk.desktop { desk.desktop = files; cx.notify(); }
        if desk.clock() != before || desk.now.date_naive() != day { cx.notify(); }
        let dark = desk.dark();
        if desk.told.swap(dark, Ordering::Relaxed) != dark && let Some(portal) = &desk.portal { portal.set_dark(dark); }
        let now = Instant::now();
        let over: Vec<_> = desk.toasts.iter().filter(|(_, until)| until.is_some_and(|until| now >= until)).map(|(note, _)| (note.id, note.passing)).collect();
        for (id, passing) in over {
            desk.toasts.retain(|(note, _)| note.id != id);
            // Those in the list can still be answered from there.
            if passing { desk.tell(move |bus| bus.closed(id, 1), cx); }
            cx.notify();
        }
    });
    shade(desk, cx);
    screens(desk, cx);
    float::toasts(cx);
}

/// Looks at the picture of the background when it is another one, for the names written over it.
fn shade(desk: &Entity<Desk>, cx: &mut App) {
    let picture = { let desk = desk.read(cx); desk.prefs.picture(desk.dark()) };
    let Some(path) = picture.filter(|path| desk.read(cx).shade.as_ref().is_none_or(|(known, _)| known != path)) else { return };
    desk.update(cx, |desk, _| desk.shade = Some((path.clone(), None)));
    let look = cx.background_executor().spawn(async move { Shade::read(&path).map(|shade| (path, Arc::new(shade))) });
    let desk = desk.clone();
    cx.spawn(async move |cx| if let Some((path, seen)) = look.await {
        cx.update(|cx| desk.update(cx, |desk, cx| if desk.shade.as_ref().is_some_and(|(known, _)| *known == path) { desk.shade = Some((path, Some(seen))); cx.notify(); }));
    }).detach();
}

/// A panel and a background on every display.
fn screens(desk: &Entity<Desk>, cx: &mut App) {
    let there: Vec<_> = cx.displays().iter().map(|display| display.id()).collect();
    let gone: Vec<_> = desk.update(cx, |desk, _| {
        let gone: Vec<_> = desk.screens.keys().filter(|id| !there.contains(id)).copied().collect();
        gone.into_iter().filter_map(|id| desk.screens.remove(&id)).flatten().collect()
    });
    for window in gone { shut(window, cx); }
    fit(desk, cx);
    for id in there {
        if desk.read(cx).screens.contains_key(&id) { continue }
        match (Wall::open(id, cx), Bar::open(id, cx)) {
            (Ok(wall), Ok(bar)) => { desk.update(cx, |desk, _| desk.screens.insert(id, [wall, bar])); }
            (wall, bar) => {
                for error in [wall.err(), bar.err()].into_iter().flatten() { eprintln!("Could not open the desktop on a display: {error}"); }
            }
        }
    }
}

/// The size of a display now: what GPUI says of one is from when it was first seen.
pub fn size_of(display: DisplayId, cx: &App) -> Option<Size<Pixels>> {
    let name = cx.displays().into_iter().find(|known| known.id() == display)?.uuid().ok()?;
    // GPUI makes its identifier from the name.
    desk(cx).read(cx).sizes.iter().find(|(known, _)| Uuid::new_v5(&Uuid::NAMESPACE_DNS, known.as_bytes()) == name)
        .map(|(_, (wide, high))| size(px(*wide as f32), px(*high as f32)))
}

/// Gives the background and the panel the size of their display. GPUI holds a surface at the size it
/// had first, so the compositor does not stretch it when the resolution changes.
fn fit(desk: &Entity<Desk>, cx: &mut App) {
    let screens: Vec<_> = desk.read(cx).screens.iter().map(|(id, windows)| (*id, *windows)).collect();
    for (id, [wall, bar]) in screens {
        let Some(now) = size_of(id, cx) else { continue };
        for (window, wanted) in [(wall, now), (bar, size(now.width, px(HEIGHT)))] {
            let _ = window.update(cx, |_, window, _| {
                let has = window.viewport_size();
                // With a fractional scale the compositor rounds, so one more or less is right already.
                if (has.width - wanted.width).abs() > px(1.) || (has.height - wanted.height).abs() > px(1.) { window.resize(wanted); }
            });
        }
    }
}

pub fn shut(window: AnyWindowHandle, cx: &mut App) {
    // After this update: the window may be the one being updated.
    cx.defer(move |cx| { let _ = window.update(cx, |_, window, _| window.remove_window()); });
}

fn follow_windows(cx: &mut App) {
    let Some(session) = Session::current() else { return };
    let (tell, told) = std::sync::mpsc::channel();
    let (send, seen) = async_channel::unbounded();
    std::thread::spawn(move || session.watch(|| tell.send(()).is_ok()));
    std::thread::spawn(move || {
        let _ = send.try_send(session.tasks());
        while told.recv().is_ok() {
            // One reading for a burst of events.
            let until = Instant::now() + Duration::from_millis(30);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                if let Err(RecvTimeoutError::Disconnected) = told.recv_timeout(left) { break }
            }
            if send.try_send(session.tasks()).is_err() { return }
        }
    });
    cx.spawn(async move |cx| while let Ok(tasks) = seen.recv().await {
        let Ok(tasks) = tasks else { continue };
        cx.update(|cx| desk(cx).update(cx, |desk, cx| if desk.tasks != tasks { desk.tasks = tasks; cx.notify(); }));
    }).detach();
}

/// niri has no event for a display that changes, so it is asked.
fn follow_displays(cx: &mut App) {
    let Some(session) = Session::current() else { return };
    let (send, seen) = async_channel::unbounded();
    std::thread::spawn(move || {
        let mut known = Vec::new();
        loop {
            if let Ok(now) = session.displays() && now != known {
                known.clone_from(&now);
                if send.try_send(now).is_err() { return }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    cx.spawn(async move |cx| while let Ok(sizes) = seen.recv().await {
        cx.update(|cx| {
            let desk = desk(cx);
            let before = desk.update(cx, |desk, _| std::mem::replace(&mut desk.sizes, sizes));
            // What is open was placed on the display as it was.
            if !before.is_empty() { popup::close(cx); float::hide_tip(cx); }
            fit(&desk, cx);
        });
    }).detach();
}

pub fn read_status() -> Status {
    Status {
        network: network::read(), sound: sound::output(), battery: power::battery(), light: power::light(),
        bluetooth: bluetooth::read().map(|seen| (seen.on, seen.devices.into_iter().find(|device| device.connected).map(|device| device.name))),
    }
}

fn follow_system(cx: &mut App) {
    cx.spawn(async move |cx| loop {
        let open = cx.update(|cx| matches!(desk(cx).read(cx).popup, Some((Popup::Quick, _))));
        refresh(cx).await;
        cx.background_executor().timer(Duration::from_secs(if open { 2 } else { 5 })).await;
    }).detach();
}

async fn refresh(cx: &mut AsyncApp) {
    let (status, power) = cx.background_executor().spawn(async { (read_status(), power::actions()) }).await;
    cx.update(|cx| desk(cx).update(cx, |desk, cx| {
        if desk.status != status || desk.power != power { (desk.status, desk.power) = (status, power); cx.notify(); }
    }));
}

pub fn find_apps(cx: &mut App) {
    let look = cx.background_executor().spawn(async { apps::all() });
    cx.spawn(async move |cx| {
        let apps = look.await;
        cx.update(|cx| desk(cx).update(cx, |desk, cx| if desk.apps != apps { desk.apps = apps; cx.notify(); }));
    }).detach();
}

/// Work that waits for a service, away from the thread that draws. What fails is said on the screen.
pub fn work(cx: &mut App, work: impl FnOnce() -> varco_system::Result<()> + Send + 'static) {
    let done = cx.background_executor().spawn(async move { work().map_err(|error| error.to_string()) });
    cx.spawn(async move |cx| {
        if let Err(error) = done.await { cx.update(|cx| problem(error, cx)); }
        refresh(cx).await;
    }).detach();
}

pub fn problem(text: String, cx: &mut App) { float::osd(Osd::Text("circle-alert", text), cx); }

pub fn launch(result: std::io::Result<()>, cx: &mut App) { if let Err(error) = result { problem(error.to_string(), cx); } }

pub fn change(cx: &mut App, change: impl FnOnce(&mut Preferences)) {
    match Preferences::change(change) {
        Ok(_) => { let desk = desk(cx); tick(&desk, cx); }
        Err(error) => problem(format!("Could not save the settings: {error}"), cx),
    }
}

pub fn lock(cx: &mut App) {
    let session = desk(cx).read(cx).session;
    // Before what is open closes: the window under it would have the keyboard.
    let held = session.is_some_and(|session| session.hold_for_lock(true).is_ok());
    std::thread::spawn(move || {
        let locked = std::process::Command::new("varco-lock").status().is_ok_and(|status| status.success());
        if !locked && !(held && session.is_some_and(|session| session.hold_for_lock(false).is_ok())) {
            let _ = varco_windows::talk::tell("panel", "not-locked");
        }
    });
}

/// It stays until it is answered: who asked for the lock may have turned away already.
fn not_locked(cx: &mut App) {
    receive(Note {
        id: u32::MAX, app: "Varco".into(), entry: String::new(), title: "The screen is not locked".into(),
        body: "The lock screen did not start.\nPress Super+L to try again.".into(), actions: Vec::new(),
        urgent: true, passing: false, timeout: Some(0), at: Local::now(),
    }, cx);
}

pub fn windows(cx: &mut App, act: impl FnOnce(Session) -> std::io::Result<()> + Send + 'static) {
    if let Some(session) = desk(cx).read(cx).session { work(cx, move || Ok(act(session)?)); }
}

/// Once what is open is gone: it would be in the picture.
pub fn screenshot(cx: &mut App) {
    popup::close(cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(200)).await;
        cx.update(|cx| windows(cx, Session::screenshot));
    }).detach();
}

pub fn volume(value: f32, cx: &mut App) {
    set_level(cx, Level { volume: value, muted: false });
    work(cx, move || sound::set_output(value));
}

pub fn mute(muted: bool, cx: &mut App) {
    if let Some(level) = desk(cx).read(cx).status.sound { set_level(cx, Level { muted, ..level }); }
    work(cx, move || sound::mute_output(muted));
}

pub fn light(value: f32, cx: &mut App) {
    desk(cx).update(cx, |desk, cx| { desk.status.light = Some(value); cx.notify(); });
    work(cx, move || power::set_light(value));
}

/// At once on the screen; the service follows.
fn set_level(cx: &mut App, level: Level) {
    desk(cx).update(cx, |desk, cx| { desk.status.sound = Some(level); cx.notify(); });
}

fn obey(command: &str, cx: &mut App) {
    let status = desk(cx).read(cx).status.clone();
    match command {
        "start" => popup::toggle(Popup::Start, None, cx),
        "quick" => popup::toggle(Popup::Quick, None, cx),
        "notifications" => popup::toggle(Popup::Center, None, cx),
        "power" => popup::toggle(Popup::Power, None, cx),
        "windows" => popup::toggle(Popup::Windows, None, cx),
        "lock" => lock(cx),
        "not-locked" => not_locked(cx),
        "screenshot" => screenshot(cx),
        "volume-up" | "volume-down" => if let Some(level) = status.sound {
            let value = (level.volume + if command == "volume-up" { 0.05 } else { -0.05 }).clamp(0., 1.);
            volume(value, cx);
            float::osd(Osd::Level(if value == 0. { "volume-x" } else { "volume-2" }, value), cx);
        },
        "mute" => if let Some(level) = status.sound {
            mute(!level.muted, cx);
            float::osd(Osd::Level(if level.muted { "volume-2" } else { "volume-x" }, if level.muted { level.volume } else { 0. }), cx);
        },
        "mute-microphone" => work(cx, || match sound::read().input {
            Some(level) => sound::mute_input(!level.muted),
            None => Ok(()),
        }),
        "light-up" | "light-down" => if let Some(now) = status.light {
            let value = (now + if command == "light-up" { 0.05 } else { -0.05 }).clamp(0.02, 1.);
            light(value, cx);
            float::osd(Osd::Level("sun", value), cx);
        },
        _ => if let Some(number) = command.strip_prefix("pin-").and_then(|number| number.parse::<usize>().ok()) { pin(number, cx) },
    }
}

/// The pinned application at that place, from 1: its window, or a new one.
fn pin(number: usize, cx: &mut App) {
    let desk = desk(cx);
    let desk = desk.read(cx);
    let Some(app) = number.checked_sub(1).and_then(|i| desk.pinned().get(i).copied().cloned()) else { return };
    match desk.tasks.iter().rfind(|task| app.owns(&task.app)).map(|task| task.id) {
        Some(id) => windows(cx, move |session| session.activate(id)),
        None => launch(app.open(), cx),
    }
}

fn receive(note: Note, cx: &mut App) {
    let desk = desk(cx);
    desk.update(cx, |desk, cx| {
        desk.toasts.retain(|(old, _)| old.id != note.id);
        if !note.passing {
            let fresh = !desk.notes.iter().any(|old| old.id == note.id);
            desk.notes.retain(|old| old.id != note.id);
            desk.notes.insert(0, note.clone());
            desk.notes.truncate(KEPT);
            if fresh && !matches!(desk.popup, Some((Popup::Center, _))) { desk.unread += 1; }
        }
        if (!desk.prefs.quiet || note.urgent) && !matches!(desk.popup, Some((Popup::Center, _))) {
            let time = match note.timeout {
                Some(0) => None,
                _ if note.urgent => None,
                // Time to read it: a longer text stays longer.
                None => Some(5000 + 40 * note.body.chars().count().min(200) as u64),
                Some(asked) => Some(u64::from(asked).clamp(1500, 30_000)),
            };
            desk.toasts.insert(0, (note, time.map(|time| Instant::now() + Duration::from_millis(time))));
            desk.toasts.truncate(3);
        }
        cx.notify();
    });
    float::toasts(cx);
}

/// Takes a notification away from the screen and from the list.
pub fn dismiss(id: u32, why: u32, cx: &mut App) {
    desk(cx).update(cx, |desk, cx| {
        let before = desk.notes.len() + desk.toasts.len();
        desk.notes.retain(|note| note.id != id);
        desk.toasts.retain(|(note, _)| note.id != id);
        desk.unread = desk.unread.min(desk.notes.len());
        if desk.notes.len() + desk.toasts.len() != before { desk.tell(move |bus| bus.closed(id, why), cx); }
        cx.notify();
    });
    float::toasts(cx);
}

/// A click on the notification or on one of its buttons.
pub fn answer(note: &Note, key: &str, cx: &mut App) {
    let shared = desk(cx);
    let known = note.actions.iter().any(|(action, _)| action == key);
    if known {
        let (id, key) = (note.id, key.to_owned());
        shared.update(cx, |desk, cx| desk.tell(move |bus| bus.action(id, &key), cx));
    } else {
        // Nothing was asked for: bring its application forward.
        let desk = shared.read(cx);
        let app = desk.apps.iter().find(|app| app.id == note.entry || app.name == note.app || app.owns(&note.app)).cloned();
        if let Some(app) = app {
            match desk.tasks.iter().rfind(|task| app.owns(&task.app)).filter(|task| !task.focused).map(|task| task.id) {
                Some(id) => windows(cx, move |session| session.activate(id)),
                None if desk.tasks.iter().any(|task| app.owns(&task.app)) => {}
                None => launch(app.open(), cx),
            }
        }
    }
    dismiss(note.id, 2, cx);
}

pub fn ask(what: start::Ask, cx: &mut App) {
    use start::Ask;
    match what {
        Ask::Close => {}
        Ask::Pin(id) => return change(cx, |prefs| { prefs.toggle_pin(&id); }),
        Ask::Lock => lock(cx),
        Ask::Leave => return popup::toggle(Popup::Power, None, cx),
        Ask::Screenshot => return screenshot(cx),
        Ask::LogOut => windows(cx, |session| { session.quit(); Ok(()) }),
        Ask::Power(i) => if let Some(action) = desk(cx).read(cx).power.get(i).copied() {
            // Before a suspend `varco-lock --watch` locks, as it does for the lid. The keys wait for it from now.
            let session = desk(cx).read(cx).session.filter(|_| action == power::Action::Suspend && config::password::is_set());
            if let Some(session) = session { let _ = session.hold_for_lock(true); }
            work(cx, move || action.run().inspect_err(|_| if let Some(session) = session { let _ = session.hold_for_lock(false); }));
        },
    }
    popup::close(cx);
}

impl Desk {
    /// A program no longer sees the screen.
    pub fn over(&self, path: String) { if let Some(portal) = &self.portal { portal.over(&path); } }

    pub fn dark(&self) -> bool { self.prefs.dark(self.now.hour()) }

    pub fn palette(&self) -> Palette { if self.dark() { Palette::dark() } else { Palette::light() } }

    pub fn clock(&self) -> String {
        let format = match (self.prefs.twelve_hour, self.prefs.seconds) {
            (true, true) => "%-I:%M:%S %p",
            (true, false) => "%-I:%M %p",
            (false, true) => "%H:%M:%S",
            (false, false) => "%H:%M",
        };
        self.now.format(format).to_string()
    }

    pub fn time(&self, at: DateTime<Local>) -> String {
        let minutes = (self.now - at).num_minutes();
        match minutes {
            ..1 => "Now".into(),
            1..60 => format!("{minutes} min ago"),
            _ if at.date_naive() == self.now.date_naive() => at.format(if self.prefs.twelve_hour { "%-I:%M %p" } else { "%H:%M" }).to_string(),
            _ => at.format("%-d %b").to_string(),
        }
    }

    /// The pinned applications that are installed, in their order.
    pub fn pinned(&self) -> Vec<&Program> {
        self.prefs.pins.iter().filter_map(|pin| self.apps.iter().find(|app| app.id == *pin)).collect()
    }

    pub fn app_of(&self, window: &str) -> Option<&Program> { self.apps.iter().find(|app| app.owns(window)) }

    fn tell(&self, tell: impl FnOnce(Bus) + Send + 'static, cx: &App) {
        if let Some(bus) = self.bus.clone() { cx.background_executor().spawn(async move { tell(bus) }).detach(); }
    }

    /// What Start may offer here.
    pub fn offer(&self) -> start::Session {
        start::Session {
            pins: Some(self.prefs.pins.clone()), lock: apps::executable("varco-lock"), log_out: self.session.is_some(), screenshot: self.session.is_some(),
            power: self.power.iter().map(|action| (action.label(), action.glyph())).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::persistent;

    #[test]
    fn only_a_home_mount_keeps_the_files() {
        assert!(!persistent("1 0 0:1 / / rw - rootfs rootfs rw"));
        assert!(!persistent("2 1 1:0 / /home/varco/tmp rw - tmpfs tmpfs rw"));
        assert!(persistent("2 1 1:0 / /home/varco rw - ext4 /dev/vdb rw"));
    }
}

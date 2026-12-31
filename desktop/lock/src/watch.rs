use std::{io::{BufRead, BufReader}, path::Path, process::{Command, Stdio}, thread, time::{Duration, Instant}};

use varco_preferences::{Preferences, password};
use varco_system::power;
use varco_windows::Session;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, globals::{GlobalListContents, registry_queue_init}, protocol::{wl_registry::WlRegistry, wl_seat::WlSeat}};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1::{Event, ExtIdleNotificationV1}, ext_idle_notifier_v1::ExtIdleNotifierV1};

/// The compositor tells of the first minute; the others are counted here, so that a change in
/// Settings holds at once.
const FIRST: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Idle { since: Option<Instant> }

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Asked once: after an update of this program the kernel names the file that was deleted, while
    // the new one is at the same path.
    let program = std::env::current_exe()?;
    let ours = program.clone();
    thread::spawn(move || {
        if let Err(error) = power::before_sleep(|| if password::is_set() { cover(&ours) }) { eprintln!("The screen does not lock before the computer sleeps: {error}"); }
    });
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Idle>(&connection)?;
    let handle = queue.handle();
    let notifier: ExtIdleNotifierV1 = globals.bind(&handle, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let _notification = notifier.get_idle_notification(FIRST.as_millis() as u32, &seat, &handle, ());
    let mut idle = Idle::default();
    loop {
        // Asleep on the socket while the computer is in use, counting while it is not.
        if idle.since.is_none() {
            queue.blocking_dispatch(&mut idle)?;
            continue;
        }
        thread::sleep(Duration::from_secs(2));
        queue.roundtrip(&mut idle)?;
        if idle.since.is_some_and(|since| due(since.elapsed(), &read())) && password::is_set() {
            hold(true);
            // One that could not start or failed is tried again.
            match Command::new(&program).status() {
                Ok(status) if status.success() => idle.since = None,
                Ok(status) => failed(&format!("it ended with {status}")),
                Err(error) => failed(&error.to_string()),
            }
        }
    }
}

/// Starts the lock screen and returns once nothing else can be seen, or when it could not lock.
fn cover(program: &Path) {
    hold(true);
    let mut lock = match Command::new(program).stdout(Stdio::piped()).spawn() {
        Ok(lock) => lock,
        Err(error) => return failed(&error.to_string()),
    };
    if let Some(says) = lock.stdout.take() { let _ = BufReader::new(says).read_line(&mut String::new()); }
    // It stays for as long as nobody types the password.
    thread::spawn(move || match lock.wait() {
        Ok(status) if !status.success() => failed(&format!("it ended with {status}")),
        _ => {}
    });
}

/// Keeps keys and clicks from the windows while the lock screen starts.
fn hold(hold: bool) {
    if let Some(session @ Session::Niri) = Session::current() && let Err(error) = session.hold_for_lock(hold) { eprintln!("Keys and clicks still reach the windows: {error}"); }
}

fn failed(why: &str) {
    eprintln!("The lock screen did not start: {why}");
    hold(false);
}

fn read() -> Preferences {
    varco_preferences::path().and_then(|file| Preferences::load(&file)).unwrap_or_default()
}

fn due(idle: Duration, prefs: &Preferences) -> bool {
    prefs.lock_after > 0 && idle + FIRST >= Duration::from_secs(u64::from(prefs.lock_after) * 60)
}

impl Dispatch<ExtIdleNotificationV1, ()> for Idle {
    fn event(idle: &mut Self, _: &ExtIdleNotificationV1, event: Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            Event::Idled => idle.since = Some(Instant::now()),
            Event::Resumed => idle.since = None,
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Idle {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Idle: ignore WlSeat);
delegate_noop!(Idle: ExtIdleNotifierV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minutes_of_the_settings_count_from_the_last_key() {
        let prefs = |lock_after| Preferences { lock_after, ..Default::default() };
        let minutes = |n: u64| Duration::from_secs(n * 60);
        assert!(!due(minutes(3), &prefs(5)) && due(minutes(4), &prefs(5)));
        assert!(due(Duration::ZERO, &prefs(1)));
        assert!(!due(minutes(600), &prefs(0)));
    }
}

//! The battery and the screen's light from the kernel. Changes go through logind, which knows who
//! is at the computer and needs no administrator for them.
use std::{fs, path::{Path, PathBuf}};

use crate::{Result, proxy, running};

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    /// Minutes until it is empty, or full. `None` while the kernel does not know.
    pub minutes: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Suspend, Restart, ShutDown }

fn text(dir: &Path, name: &str) -> Option<String> {
    fs::read_to_string(dir.join(name)).ok().map(|text| text.trim().to_owned())
}

fn number(dir: &Path, name: &str) -> Option<f64> { text(dir, name)?.parse().ok() }

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    all.sort();
    all
}

fn battery_in(dir: &Path) -> Option<Battery> {
    let supply = entries(dir).into_iter().find(|dir| {
        // Mice and headphones show theirs here too, with their own scope.
        text(dir, "type").as_deref() == Some("Battery") && text(dir, "scope").as_deref() != Some("Device")
    })?;
    let percent = number(&supply, "capacity")?.clamp(0., 100.) as u8;
    let status = text(&supply, "status")?;
    let charging = status == "Charging";
    let of = |energy: &str, charge: &str| number(&supply, energy).or_else(|| number(&supply, charge));
    let rate = of("power_now", "current_now").map(f64::abs).filter(|rate| *rate > 0.);
    let left = of("energy_now", "charge_now").and_then(|now| {
        if charging { Some(of("energy_full", "charge_full")? - now) } else { (status == "Discharging").then_some(now) }
    });
    let minutes = rate.zip(left).map(|(rate, left)| (left / rate * 60.) as u32).filter(|minutes| (1..24 * 60).contains(minutes));
    Some(Battery { percent, charging: status != "Discharging", minutes })
}

/// `None` on a computer without one.
pub fn battery() -> Option<Battery> { battery_in(Path::new("/sys/class/power_supply")) }

impl Battery {
    pub fn glyph(&self) -> &'static str {
        match self.percent {
            _ if self.charging => "battery-charging",
            0..=10 => "battery-warning",
            11..=35 => "battery-low",
            36..=75 => "battery-medium",
            _ => "battery-full",
        }
    }

    /// `68%, 3 h 20 min left`
    pub fn words(&self) -> String {
        let time = |minutes: u32| if minutes < 60 { format!("{minutes} min") } else { format!("{} h {} min", minutes / 60, minutes % 60) };
        match (self.charging, self.minutes) {
            (true, Some(minutes)) => format!("{}%, full in {}", self.percent, time(minutes)),
            (true, None) => format!("{}%, plugged in", self.percent),
            (false, Some(minutes)) => format!("{}%, {} left", self.percent, time(minutes)),
            (false, None) => format!("{}%", self.percent),
        }
    }
}

fn light_in(dir: &Path) -> Option<(PathBuf, f32, f64)> {
    let screen = entries(dir).into_iter().next()?;
    let most = number(&screen, "max_brightness").filter(|most| *most > 0.)?;
    let now = number(&screen, "brightness")?;
    Some((screen, (now / most) as f32, most))
}

/// The light of the built-in screen, from 0 to 1.
pub fn light() -> Option<f32> { light_in(Path::new("/sys/class/backlight")).map(|(_, now, _)| now) }

/// Never quite dark: the slider must stay in sight.
pub fn set_light(value: f32) -> Result<()> {
    let (screen, _, most) = light_in(Path::new("/sys/class/backlight")).ok_or("This screen has no light to change")?;
    let bus = running(LOGIN).ok_or("The login service is not running")?;
    let name = screen.file_name().and_then(|name| name.to_str()).ok_or("Unknown screen")?;
    let value = (f64::from(value.clamp(0.02, 1.)) * most).round() as u32;
    Ok(proxy(&bus, LOGIN, "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session")?
        .call("SetBrightness", &("backlight", name, value))?)
}

impl Action {
    pub const ALL: [Self; 3] = [Self::Suspend, Self::Restart, Self::ShutDown];

    fn method(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Reboot",
            Self::ShutDown => "PowerOff",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Suspend => "moon",
            Self::Restart => "rotate-ccw",
            Self::ShutDown => "power",
        }
    }

    pub fn run(self) -> Result<()> {
        let bus = running(LOGIN).ok_or("The login service is not running")?;
        // False: without asking for a password. What needs one is not offered.
        Ok(proxy(&bus, LOGIN, "/org/freedesktop/login1", MANAGER)?.call(self.method(), &(false,))?)
    }
}

/// What this person may do now without an administrator.
pub fn actions() -> Vec<Action> {
    let Some(bus) = running(LOGIN) else { return Vec::new() };
    let Ok(manager) = proxy(&bus, LOGIN, "/org/freedesktop/login1", MANAGER) else { return Vec::new() };
    Action::ALL.into_iter().filter(|action| {
        manager.call::<_, _, String>(format!("Can{}", action.method()).as_str(), &()).is_ok_and(|answer| answer == "yes")
    }).collect()
}

/// Calls `cover` each time the computer is about to sleep, by the lid, a key or a menu, and has it
/// wait for the end of it: logind gives five seconds. Returns only when the login service is not there.
pub fn before_sleep(mut cover: impl FnMut()) -> Result<()> {
    let Some(bus) = running(LOGIN) else { return Ok(()) };
    let manager = proxy(&bus, LOGIN, "/org/freedesktop/login1", MANAGER)?;
    let signals = manager.receive_signal("PrepareForSleep")?;
    // Sleep waits while this is open. Without it the call still comes, but nothing waits for it.
    let wait = || manager.call::<_, _, zbus::zvariant::OwnedFd>("Inhibit", &("sleep", "Varco", "The screen locks first", "delay"))
        .map_err(|error| eprintln!("The computer may sleep before the screen is locked: {error}")).ok();
    let mut waits = wait();
    for signal in signals {
        if signal.body().deserialize::<bool>()? {
            cover();
            waits = None;
        } else if waits.is_none() {
            waits = wait();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, value) in files {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("{value}\n")).unwrap();
        }
        root
    }

    #[test]
    fn the_computers_battery_and_not_the_mouses() {
        let root = supply(&[
            ("AC/type", "Mains"), ("AC/online", "0"),
            ("BAT0/type", "Battery"), ("BAT0/capacity", "68"), ("BAT0/status", "Discharging"), ("BAT0/energy_now", "34000000"),
            ("BAT0/energy_full", "50000000"), ("BAT0/power_now", "10200000"),
        ]);
        let battery = battery_in(root.path()).unwrap();
        assert_eq!(battery, Battery { percent: 68, charging: false, minutes: Some(200) });
        assert_eq!(battery.words(), "68%, 3 h 20 min left");
        let mouse = supply(&[("hid/type", "Battery"), ("hid/scope", "Device"), ("hid/capacity", "20"), ("hid/status", "Discharging")]);
        assert_eq!(battery_in(mouse.path()), None);
        assert_eq!(battery_in(Path::new("/no/such/place")), None);
    }

    #[test]
    fn a_full_battery_on_the_mains_has_no_time() {
        let root = supply(&[("BAT1/type", "Battery"), ("BAT1/capacity", "100"), ("BAT1/status", "Full"), ("BAT1/charge_now", "4000"), ("BAT1/charge_full", "4000"), ("BAT1/current_now", "0")]);
        let battery = battery_in(root.path()).unwrap();
        assert_eq!((battery.words().as_str(), battery.glyph()), ("100%, plugged in", "battery-charging"));
    }

    #[test]
    fn the_light_is_a_part_of_the_most() {
        let root = supply(&[("intel_backlight/brightness", "300"), ("intel_backlight/max_brightness", "1200")]);
        assert_eq!(light_in(root.path()).unwrap().1, 0.25);
    }
}

//! NetworkManager, or the kernel's routes where another program looks after the network.
use std::{collections::HashMap, fs, path::Path};
use zbus::{blocking::Connection, zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value}};

use crate::{Properties, Result, dict, proxy, running, take};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const WIFI: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Offline,
    Connecting,
    Wired,
    /// Name and strength from 0 to 100.
    Wifi(String, u8),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    pub link: Link,
    /// Whether the Wi-Fi card is on. `None` without one that can be switched from here.
    pub wifi: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub name: String,
    pub strength: u8,
    /// It asks for a password.
    pub locked: bool,
    /// Its password is saved.
    pub known: bool,
    pub connected: bool,
    path: OwnedObjectPath,
}

/// The interface of the first default route.
fn route(table: &str) -> Option<&str> {
    table.lines().skip(1).find_map(|line| {
        let mut words = line.split_ascii_whitespace();
        let (name, target) = (words.next()?, words.next()?);
        (target == "00000000").then_some(name)
    })
}

fn without_manager() -> Network {
    let table = fs::read_to_string("/proc/net/route").unwrap_or_default();
    let link = match route(&table) {
        Some(name) if Path::new("/sys/class/net").join(name).join("wireless").exists() => Link::Wifi("Wi-Fi".into(), 100),
        Some(_) => Link::Wired,
        None => Link::Offline,
    };
    Network { link, wifi: None }
}

fn get<T>(bus: &Connection, path: &str, interface: &str, name: &str) -> Option<T>
where T: TryFrom<OwnedValue>, T::Error: Into<zbus::Error> {
    proxy(bus, NM, path, interface).ok()?.get_property(name).ok()
}

/// The first Wi-Fi card.
fn card(bus: &Connection) -> Option<OwnedObjectPath> {
    let devices: Vec<OwnedObjectPath> = proxy(bus, NM, ROOT, NM).ok()?.call("GetDevices", &()).ok()?;
    devices.into_iter().find(|path| get::<u32>(bus, path, DEVICE, "DeviceType") == Some(WIFI))
}

fn point(bus: &Connection, path: &str) -> Option<(String, u8, bool)> {
    let all = proxy(bus, NM, path, "org.freedesktop.DBus.Properties").ok()?;
    let mut all: Properties = all.call("GetAll", &(POINT,)).ok()?;
    let name = String::from_utf8_lossy(&take::<Vec<u8>>(&mut all, "Ssid")?).into_owned();
    let strength = take::<u8>(&mut all, "Strength").unwrap_or_default();
    let locked = ["Flags", "WpaFlags", "RsnFlags"].map(|name| take::<u32>(&mut all, name).unwrap_or_default());
    (!name.trim().is_empty()).then_some((name, strength, locked[0] & 1 != 0 || locked[1] != 0 || locked[2] != 0))
}

pub fn read() -> Network {
    let Some(bus) = running(NM) else { return without_manager() };
    let state: u32 = get(&bus, ROOT, NM, "State").unwrap_or_default();
    let kind: String = get(&bus, ROOT, NM, "PrimaryConnectionType").unwrap_or_default();
    let card = card(&bus);
    let link = match state {
        40 => Link::Connecting,
        50.. if kind == "802-11-wireless" => card.as_ref()
            .and_then(|card| get::<OwnedObjectPath>(&bus, card, WIRELESS, "ActiveAccessPoint"))
            .and_then(|path| point(&bus, &path))
            .map_or(Link::Wifi("Wi-Fi".into(), 100), |(name, strength, _)| Link::Wifi(name, strength)),
        50.. => Link::Wired,
        // The manager may leave a cable to somebody else.
        _ => without_manager().link,
    };
    let wifi = card.and_then(|_| get(&bus, ROOT, NM, "WirelessEnabled"));
    Network { link, wifi }
}

pub fn set_wifi(on: bool) -> Result<()> {
    let bus = running(NM).ok_or("NetworkManager is not running")?;
    Ok(proxy(&bus, NM, ROOT, NM)?.set_property("WirelessEnabled", on)?)
}

/// Asks the card to look around. The answer comes with a later `spots`.
pub fn scan() {
    if let Some(bus) = running(NM) && let Some(card) = card(&bus)
        && let Ok(card) = proxy(&bus, NM, &card, WIRELESS)
    {
        let _: zbus::Result<()> = card.call("RequestScan", &(HashMap::<&str, Value>::new(),));
    }
}

type Settings = HashMap<String, HashMap<String, OwnedValue>>;

fn known(bus: &Connection) -> HashMap<String, OwnedObjectPath> {
    let list = || -> zbus::Result<Vec<OwnedObjectPath>> {
        proxy(bus, NM, "/org/freedesktop/NetworkManager/Settings", "org.freedesktop.NetworkManager.Settings")?.call("ListConnections", &())
    };
    list().unwrap_or_default().into_iter().filter_map(|path| {
        let mut all: Settings = proxy(bus, NM, &path, "org.freedesktop.NetworkManager.Settings.Connection").ok()?.call("GetSettings", &()).ok()?;
        let name: Vec<u8> = take(all.get_mut("802-11-wireless")?, "ssid")?;
        Some((String::from_utf8_lossy(&name).into_owned(), path))
    }).collect()
}

/// The networks in reach, the one in use first, then the strongest. One for each name.
pub fn spots() -> Vec<Spot> {
    let Some(bus) = running(NM) else { return Vec::new() };
    let Some(card) = card(&bus) else { return Vec::new() };
    let list = || -> zbus::Result<Vec<OwnedObjectPath>> { proxy(&bus, NM, &card, WIRELESS)?.call("GetAllAccessPoints", &()) };
    let active: Option<OwnedObjectPath> = get(&bus, &card, WIRELESS, "ActiveAccessPoint");
    let known = known(&bus);
    let spots = list().unwrap_or_default().into_iter().filter_map(|path| {
        let (name, strength, locked) = point(&bus, &path)?;
        Some(Spot { known: known.contains_key(&name), connected: Some(&path) == active.as_ref(), name, strength, locked, path })
    }).collect();
    in_order(spots)
}

fn in_order(mut spots: Vec<Spot>) -> Vec<Spot> {
    spots.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.strength.cmp(&a.strength)).then_with(|| a.name.cmp(&b.name)));
    let mut names = std::collections::HashSet::new();
    spots.retain(|spot| names.insert(spot.name.clone()));
    spots
}

/// With a password, saves it for the next time. Without, uses the one that was saved.
pub fn connect(spot: &Spot, password: Option<&str>) -> Result<()> {
    let bus = running(NM).ok_or("NetworkManager is not running")?;
    let card = card(&bus).ok_or("There is no Wi-Fi card")?;
    let manager = proxy(&bus, NM, ROOT, NM)?;
    if password.is_none() && let Some(saved) = known(&bus).get(&spot.name) {
        let _: OwnedObjectPath = manager.call("ActivateConnection", &(saved, &card, &spot.path))?;
        return Ok(());
    }
    // The manager fills in what is not here from the access point.
    let mut settings = HashMap::new();
    if let Some(password) = password {
        settings.insert("802-11-wireless-security", dict([("key-mgmt", Value::from("wpa-psk")), ("psk", Value::from(password))]));
    }
    let _: (OwnedObjectPath, OwnedObjectPath) = manager.call("AddAndActivateConnection", &(settings, &card, &spot.path))?;
    Ok(())
}

/// Leaves the Wi-Fi network in use.
pub fn disconnect() -> Result<()> {
    let bus = running(NM).ok_or("NetworkManager is not running")?;
    let card = card(&bus).ok_or("There is no Wi-Fi card")?;
    Ok(proxy(&bus, NM, &card, DEVICE)?.call("Disconnect", &())?)
}

/// Forgets its password.
pub fn forget(spot: &Spot) -> Result<()> {
    let bus = running(NM).ok_or("NetworkManager is not running")?;
    let saved = known(&bus).remove(&spot.name).ok_or("That network was not saved")?;
    let saved: ObjectPath = saved.into();
    Ok(proxy(&bus, NM, &saved, "org.freedesktop.NetworkManager.Settings.Connection")?.call("Delete", &())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_route_says_what_is_connected() {
        let head = "Iface\tDestination\tGateway\tFlags\n";
        assert_eq!(route(&format!("{head}ens3\t0002000A\t00000000\t0001\nens3\t00000000\t0202000A\t0003\n")), Some("ens3"));
        assert_eq!(route(&format!("{head}ens3\t0002000A\t00000000\t0001\n")), None);
        assert_eq!(route(""), None);
    }

    #[test]
    fn one_line_for_each_network_with_the_one_in_use_first() {
        let spot = |name: &str, strength, connected| Spot {
            name: name.into(), strength, connected, locked: true, known: false, path: OwnedObjectPath::try_from("/a").unwrap(),
        };
        let spots = in_order(vec![spot("Home", 40, false), spot("Cafe", 80, false), spot("Home", 30, true), spot("Garden", 80, false)]);
        assert_eq!(spots.iter().map(|spot| spot.name.as_str()).collect::<Vec<_>>(), ["Home", "Cafe", "Garden"]);
        assert!(spots[0].connected);
    }
}

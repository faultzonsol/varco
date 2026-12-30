//! BlueZ. Pairing here is for what asks no code: headphones, speakers, mice.
use std::collections::HashMap;
use zbus::zvariant::OwnedObjectPath;

use crate::{Properties, Result, proxy, running, take};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    /// The icon's name in the freedesktop list, `audio-headset`.
    pub kind: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    path: OwnedObjectPath,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bluetooth {
    pub on: bool,
    pub searching: bool,
    pub devices: Vec<Device>,
    adapter: OwnedObjectPath,
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn from(objects: Objects) -> Option<Bluetooth> {
    let mut adapter = None;
    let mut devices = Vec::new();
    for (path, mut interfaces) in objects {
        if let Some(mut all) = interfaces.remove(ADAPTER) {
            let on = take(&mut all, "Powered").unwrap_or_default();
            adapter = Some((path, on, take(&mut all, "Discovering").unwrap_or_default()));
        } else if let Some(mut all) = interfaces.remove(DEVICE) {
            // Without a name of its own it is one of the many beacons around.
            let Some(name) = take::<String>(&mut all, "Name").and_then(|name| take::<String>(&mut all, "Alias").or(Some(name))) else { continue };
            devices.push(Device {
                name,
                kind: take(&mut all, "Icon").unwrap_or_default(),
                paired: take(&mut all, "Paired").unwrap_or_default(),
                connected: take(&mut all, "Connected").unwrap_or_default(),
                battery: interfaces.remove("org.bluez.Battery1").and_then(|mut all| take(&mut all, "Percentage")),
                path,
            });
        }
    }
    devices.sort_by(|a, b| (b.connected, b.paired).cmp(&(a.connected, a.paired)).then_with(|| a.name.cmp(&b.name)));
    let (adapter, on, searching) = adapter?;
    Some(Bluetooth { on, searching, devices, adapter })
}

/// `None` on a computer without Bluetooth.
pub fn read() -> Option<Bluetooth> {
    let bus = running(BLUEZ)?;
    let objects = proxy(&bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager").ok()?.call("GetManagedObjects", &()).ok()?;
    from(objects)
}

impl Bluetooth {
    pub fn set(&self, on: bool) -> Result<()> {
        let bus = running(BLUEZ).ok_or("Bluetooth is not running")?;
        Ok(proxy(&bus, BLUEZ, &self.adapter, ADAPTER)?.set_property("Powered", on)?)
    }

    pub fn search(&self, on: bool) -> Result<()> {
        let bus = running(BLUEZ).ok_or("Bluetooth is not running")?;
        Ok(proxy(&bus, BLUEZ, &self.adapter, ADAPTER)?.call(if on { "StartDiscovery" } else { "StopDiscovery" }, &())?)
    }

    pub fn forget(&self, device: &Device) -> Result<()> {
        let bus = running(BLUEZ).ok_or("Bluetooth is not running")?;
        Ok(proxy(&bus, BLUEZ, &self.adapter, ADAPTER)?.call("RemoveDevice", &(&device.path,))?)
    }
}

impl Device {
    /// Connects, after pairing the first time.
    pub fn connect(&self) -> Result<()> {
        let bus = running(BLUEZ).ok_or("Bluetooth is not running")?;
        let device = proxy(&bus, BLUEZ, &self.path, DEVICE)?;
        if !self.paired {
            let _: () = device.call("Pair", &())?;
            device.set_property("Trusted", true)?;
        }
        Ok(device.call("Connect", &())?)
    }

    pub fn disconnect(&self) -> Result<()> {
        let bus = running(BLUEZ).ok_or("Bluetooth is not running")?;
        Ok(proxy(&bus, BLUEZ, &self.path, DEVICE)?.call("Disconnect", &())?)
    }

    /// An icon of the shared set.
    pub fn glyph(&self) -> &'static str {
        match self.kind.as_str() {
            "audio-card" => "volume-2",
            kind if kind.starts_with("audio") => "headphones",
            "input-keyboard" => "keyboard",
            "input-mouse" | "input-tablet" => "mouse",
            "phone" => "smartphone",
            "computer" => "laptop",
            "printer" => "printer",
            _ => "bluetooth",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn beacons_without_a_name_are_left_out_and_connected_devices_come_first() {
        let own = |value: Value| value.try_to_owned().unwrap();
        let device = |path: &str, name: Option<&str>, connected: bool| {
            let mut all = Properties::from([("Connected".into(), own(connected.into())), ("Paired".into(), own(connected.into())), ("Alias".into(), own(name.unwrap_or("AA-BB").into()))]);
            if let Some(name) = name { all.insert("Name".into(), own(name.into())); }
            (OwnedObjectPath::try_from(path).unwrap(), HashMap::from([(DEVICE.to_owned(), all)]))
        };
        let mut objects: Objects = HashMap::from([device("/a", Some("Speaker"), false), device("/b", None, false), device("/c", Some("Zebra headphones"), true)]);
        assert!(from(objects.clone()).is_none());
        objects.insert(OwnedObjectPath::try_from("/hci0").unwrap(), HashMap::from([(ADAPTER.to_owned(), Properties::from([("Powered".into(), own(true.into()))]))]));
        let seen = from(objects).unwrap();
        assert!(seen.on && !seen.searching);
        assert_eq!(seen.devices.iter().map(|device| device.name.as_str()).collect::<Vec<_>>(), ["Zebra headphones", "Speaker"]);
    }
}

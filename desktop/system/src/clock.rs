//! The clock of the computer and where it is, through systemd's service for them.
use zbus::blocking::{Connection, Proxy};

use crate::{Result, patient, proxy, system};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// As `Europe/Rome`.
    pub zone: String,
    /// It is set from the network. `None` where the system cannot.
    pub network: Option<bool>,
    /// Whether the network has told the time since the start.
    pub told: bool,
}

fn service(bus: &Connection) -> Result<Proxy<'static>> {
    // It starts when it is asked, and leaves after a while.
    Ok(proxy(bus, "org.freedesktop.timedate1", "/org/freedesktop/timedate1", "org.freedesktop.timedate1")?)
}

pub fn read() -> Option<Clock> {
    let service = service(&system().ok()?).ok()?;
    let can: bool = service.get_property("CanNTP").ok()?;
    Some(Clock {
        zone: service.get_property("Timezone").ok()?,
        network: can.then(|| service.get_property("NTP").unwrap_or_default()),
        told: service.get_property("NTPSynchronized").unwrap_or_default(),
    })
}

/// Every place the system knows, in the order of their names.
pub fn zones() -> Vec<String> {
    system().map_err(Into::into).and_then(|bus| service(&bus)).and_then(|service| Ok(service.call::<_, _, Vec<String>>("ListTimezones", &())?)).unwrap_or_default()
}

pub fn set_zone(zone: &str) -> Result<()> { Ok(service(&patient()?)?.call("SetTimezone", &(zone, true))?) }

pub fn set_network(on: bool) -> Result<()> { Ok(service(&patient()?)?.call("SetNTP", &(on, true))?) }

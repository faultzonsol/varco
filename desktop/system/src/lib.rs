//! What the panel and Settings read from the system and ask of it, through the services that own
//! each device. Every call waits for its answer: make them away from the thread that draws.
//! A service or a device that is not there gives `None` or an empty list, never an error.
#![cfg(target_os = "linux")]

pub mod bluetooth;
pub mod clock;
pub mod disks;
pub mod monitor;
pub mod network;
mod pairing;
pub mod power;
pub mod sound;

use std::{collections::HashMap, sync::{Mutex, PoisonError}, time::Duration};
use zbus::{blocking::{Connection, Proxy, connection::Builder, fdo::DBusProxy}, zvariant::{OwnedValue, Value}};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(crate) type Properties = HashMap<String, OwnedValue>;

/// One connection for the whole program.
fn system() -> zbus::Result<Connection> {
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);
    let mut bus = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(open) = bus.as_ref() { return Ok(open.clone()) }
    let open = Builder::system()?.method_timeout(Duration::from_secs(8)).build()?;
    Ok(bus.insert(open).clone())
}

/// One for what may wait for a password: nobody types it in eight seconds.
fn patient() -> zbus::Result<Connection> {
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);
    let mut bus = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(open) = bus.as_ref() { return Ok(open.clone()) }
    Ok(bus.insert(Connection::system()?).clone())
}

/// The bus when `service` is already running on it. Asking never starts a service.
fn running(service: &str) -> Option<Connection> {
    let bus = system().ok()?;
    let there = DBusProxy::new(&bus).ok()?.name_has_owner(service.try_into().ok()?).ok()?;
    there.then_some(bus)
}

fn proxy<'a>(bus: &Connection, service: &'a str, path: &'a str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(bus).destination(service)?.path(path)?.interface(interface)?
        .cache_properties(zbus::proxy::CacheProperties::No).build()
}

fn take<T: TryFrom<OwnedValue>>(properties: &mut Properties, name: &str) -> Option<T> {
    T::try_from(properties.remove(name)?).ok()
}

fn dict<'a>(pairs: impl IntoIterator<Item = (&'a str, Value<'a>)>) -> HashMap<&'a str, Value<'a>> {
    pairs.into_iter().collect()
}

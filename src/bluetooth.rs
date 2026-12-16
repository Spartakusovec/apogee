//! Bluetooth through BlueZ over D-Bus: devices, connecting, pairing, power. The bar popup and the
//! Settings page use these. One GetManagedObjects call lists every device with its battery
//! (bluetoothctl needed a process per device and its text output had to be parsed).
//! Every function says why it failed, so the UI can show it.

use std::collections::HashMap;
use std::time::Duration;

use gtk::glib::{prelude::*, variant::ObjectPath, Variant};

use crate::dbus::{self, prop, Props};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// D-Bus object, e.g. /org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF
    pub path: String,
    pub mac: String,
    pub name: String,
    /// the device told its name (unnamed ones show only their address)
    pub named: bool,
    pub paired: bool,
    pub connected: bool,
    /// battery in % as text, empty when the device doesn't report it (only while connected)
    pub battery: String,
    /// Font Awesome icon
    pub icon: &'static str,
    /// e.g. “Headphones”, “Mouse”
    pub kind: &'static str,
}

/// BlueZ's icon name → (Font Awesome icon, kind).
pub fn icon_kind(icon: &str) -> (&'static str, &'static str) {
    match icon {
        "audio-headset" | "audio-headphones" => ("\u{f025}", "Headphones"),
        "audio-card" => ("\u{f028}", "Speaker"),
        "input-keyboard" => ("\u{f11c}", "Keyboard"),
        "input-mouse" => ("\u{f8cc}", "Mouse"),
        "input-gaming" => ("\u{f11b}", "Game controller"),
        "phone" => ("\u{f3cd}", "Phone"),
        "computer" => ("\u{f109}", "Computer"),
        _ => ("\u{f293}", "Device"),
    }
}

/// A device from its org.bluez.Device1 properties (and org.bluez.Battery1 Percentage, if it has one).
pub fn device_from(path: &str, d: &Props, battery: Option<u8>) -> Device {
    let mac: String = prop(d, "Address").unwrap_or_default();
    let name: Option<String> = prop(d, "Name");
    let (icon, kind) = icon_kind(&prop::<String>(d, "Icon").unwrap_or_default());
    Device {
        path: path.to_string(),
        named: name.is_some(),
        // Alias = the name the user gave it, or the device's own name, or the address
        name: prop(d, "Alias").or(name).unwrap_or_else(|| mac.clone()),
        mac,
        paired: prop(d, "Paired").unwrap_or(false),
        connected: prop(d, "Connected").unwrap_or(false),
        battery: battery.map(|b| b.to_string()).unwrap_or_default(),
        icon,
        kind,
    }
}

/// interface name → its properties, for one D-Bus object
type Interfaces = HashMap<String, Props>;

/// Every BlueZ object: (path, its interfaces).
fn objects() -> Result<Vec<(String, Interfaces)>, String> {
    let v = dbus::call(true, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, 1000)?;
    let all = v.child_value(0);
    Ok(all
        .iter()
        .filter_map(|entry| Some((entry.child_value(0).str()?.to_string(), entry.child_value(1).get::<Interfaces>()?)))
        .collect())
}

/// The Bluetooth adapter (usually /org/bluez/hci0), None when the computer has none.
fn adapter() -> Result<Option<String>, String> {
    Ok(objects()?.into_iter().find(|(_, i)| i.contains_key(ADAPTER)).map(|(p, _)| p))
}

/// Every device BlueZ knows: paired ones and ones found by a search; the connected first, then by name.
pub fn devices() -> Result<Vec<Device>, String> {
    let mut v: Vec<Device> = objects()?
        .iter()
        .filter_map(|(path, i)| Some(device_from(path, i.get(DEVICE)?, i.get(BATTERY).and_then(|b| prop(b, "Percentage")))))
        .collect();
    v.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    Ok(v)
}

pub fn paired() -> Result<Vec<Device>, String> {
    Ok(devices()?.into_iter().filter(|d| d.paired).collect())
}

/// Is Bluetooth on? Ok(None): the computer has no Bluetooth adapter; Err: BlueZ doesn't answer.
pub fn state() -> Result<Option<bool>, String> {
    match adapter()? {
        None => Ok(None),
        Some(a) => Ok(Some(dbus::get(true, BLUEZ, &a, ADAPTER, "Powered")?.get::<bool>() == Some(true))),
    }
}

/// Is Bluetooth on? (false also without an adapter or BlueZ)
pub fn powered() -> bool {
    state() == Ok(Some(true))
}

fn set(path: &str, iface: &str, name: &str, value: Variant) -> Result<(), String> {
    dbus::call(true, BLUEZ, path, "org.freedesktop.DBus.Properties", "Set", Some(&(iface, name, value).to_variant()), 5000).map(|_| ())
}

pub fn set_powered(on: bool) -> Result<(), String> {
    let a = adapter()?.ok_or("No Bluetooth adapter")?;
    set(&a, ADAPTER, "Powered", on.to_variant())
}

/// Connecting can take a while (the device has to answer): up to 25 s.
pub fn connect(d: &Device) -> Result<(), String> {
    dbus::call(true, BLUEZ, &d.path, DEVICE, "Connect", None, 25_000).map(|_| ())
}

pub fn disconnect(d: &Device) -> Result<(), String> {
    dbus::call(true, BLUEZ, &d.path, DEVICE, "Disconnect", None, 25_000).map(|_| ())
}

/// Forget a paired device.
pub fn remove(d: &Device) -> Result<(), String> {
    let a = adapter()?.ok_or("No Bluetooth adapter")?;
    let path = ObjectPath::try_from(d.path.clone()).map_err(|_| "Bad device path")?;
    dbus::call(true, BLUEZ, &a, ADAPTER, "RemoveDevice", Some(&(path,).to_variant()), 5000).map(|_| ())
}

/// Pair, trust (reconnects by itself later) and connect. Devices that need a PIN or a confirmation
/// need an agent (Blueman); simple ones (headphones, mice, speakers) pair right away.
pub fn pair(d: &Device) -> Result<(), String> {
    dbus::call(true, BLUEZ, &d.path, DEVICE, "Pair", None, 30_000)?;
    set(&d.path, DEVICE, "Trusted", true.to_variant())?;
    connect(d)
}

/// Looks for devices for `seconds`, then lists the new ones (not paired, with a name).
pub fn search(seconds: u64) -> Result<Vec<Device>, String> {
    let a = adapter()?.ok_or("No Bluetooth adapter")?;
    dbus::call(true, BLUEZ, &a, ADAPTER, "StartDiscovery", None, 5000)?;
    std::thread::sleep(Duration::from_secs(seconds));
    let _ = dbus::call(true, BLUEZ, &a, ADAPTER, "StopDiscovery", None, 5000);
    Ok(devices()?.into_iter().filter(|d| !d.paired && d.named).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, Variant)]) -> Props {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn headphones_connected_with_battery() {
        let d = device_from(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_03",
            &props(&[
                ("Address", "AA:BB:CC:DD:EE:03".to_variant()),
                ("Name", "WH-1000XM4".to_variant()),
                ("Alias", "WH-1000XM4".to_variant()),
                ("Icon", "audio-headset".to_variant()),
                ("Paired", true.to_variant()),
                ("Connected", true.to_variant()),
            ]),
            Some(80),
        );
        assert_eq!((d.name.as_str(), d.battery.as_str(), d.kind), ("WH-1000XM4", "80", "Headphones"));
        assert!(d.connected && d.paired && d.named);
    }

    #[test]
    fn unnamed_device_found_by_a_search() {
        // what BlueZ reports for a device that didn't say its name: Alias = the address with dashes
        let d = device_from("/org/bluez/hci0/dev_F6_63_6A_22_12_D5", &props(&[("Address", "F6:63:6A:22:12:D5".to_variant()), ("Alias", "F6-63-6A-22-12-D5".to_variant())]), None);
        assert!(!d.named && !d.paired && !d.connected);
        assert_eq!((d.battery.as_str(), d.kind), ("", "Device"));
    }

    #[test]
    fn renamed_device_shows_the_users_name() {
        let d = device_from("/x", &props(&[("Name", "MX Vertical".to_variant()), ("Alias", "My mouse".to_variant()), ("Icon", "input-mouse".to_variant())]), None);
        assert_eq!((d.name.as_str(), d.kind), ("My mouse", "Mouse"));
    }
}

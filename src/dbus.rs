//! Small synchronous D-Bus helpers that report errors instead of hiding them (the services Apogee
//! reads: NetworkManager, BlueZ, UPower…). Call them outside the GTK thread (in_background):
//! a slow service would freeze the UI.

use std::collections::HashMap;

use gtk::gio;
use gtk::glib::{self, prelude::*, Variant};

/// Properties of one interface: name → value.
pub type Props = HashMap<String, Variant>;

/// Reading properties is instant when the service is alive; some are read on the GTK thread (the bar),
/// so a hung service must not freeze it for long.
const PROPERTY_TIMEOUT_MS: i32 = 500;

fn bus(system: bool) -> Result<gio::DBusConnection, String> {
    let kind = if system { gio::BusType::System } else { gio::BusType::Session };
    gio::bus_get_sync(kind, gio::Cancellable::NONE).map_err(|e| e.message().to_string())
}

/// “GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name … was not provided” → the readable end.
fn readable(e: &glib::Error) -> String {
    let m = e.message();
    match m.strip_prefix("GDBus.Error:").and_then(|r| r.split_once(": ")) {
        Some((_, text)) => text.to_string(),
        None => m.to_string(),
    }
}

/// The service a D-Bus name belongs to, as people know it.
fn service_name(dest: &str) -> &str {
    match dest {
        "org.freedesktop.NetworkManager" => "NetworkManager",
        "org.bluez" => "The Bluetooth service (BlueZ)",
        "org.freedesktop.UPower" => "UPower",
        other => other,
    }
}

/// Calls a method; `timeout_ms` how long to wait for the answer.
pub fn call(system: bool, dest: &str, path: &str, iface: &str, method: &str, args: Option<&Variant>, timeout_ms: i32) -> Result<Variant, String> {
    bus(system)?
        .call_sync(Some(dest), path, iface, method, args, None, gio::DBusCallFlags::NONE, timeout_ms, gio::Cancellable::NONE)
        .map_err(|e| {
            // the service isn't running (not installed, stopped, crashed)
            if e.message().contains("org.freedesktop.DBus.Error.ServiceUnknown") || e.message().contains("org.freedesktop.DBus.Error.NameHasNoOwner") {
                format!("{} isn't running", service_name(dest))
            } else {
                readable(&e)
            }
        })
}

/// All properties of `iface` on the object at `path`.
pub fn get_all(system: bool, dest: &str, path: &str, iface: &str) -> Result<Props, String> {
    let v = call(system, dest, path, "org.freedesktop.DBus.Properties", "GetAll", Some(&(iface,).to_variant()), PROPERTY_TIMEOUT_MS)?;
    v.get::<(Props,)>().map(|(p,)| p).ok_or_else(|| format!("unexpected answer from {dest}"))
}

/// One property.
pub fn get(system: bool, dest: &str, path: &str, iface: &str, name: &str) -> Result<Variant, String> {
    let v = call(system, dest, path, "org.freedesktop.DBus.Properties", "Get", Some(&(iface, name).to_variant()), PROPERTY_TIMEOUT_MS)?;
    v.get::<(Variant,)>().map(|(v,)| v).ok_or_else(|| format!("unexpected answer from {dest}"))
}

/// A typed value from a property map (None when missing or of another type).
pub fn prop<T: FromVariant>(p: &Props, name: &str) -> Option<T> {
    p.get(name)?.get::<T>()
}

/// An object path property as a string ("/" = none).
pub fn path(p: &Props, name: &str) -> String {
    prop::<glib::variant::ObjectPath>(p, name).map(|o| o.as_str().to_string()).unwrap_or_else(|| "/".into())
}

/// A method answer that is a list of object paths (`ao`).
pub fn paths(v: &Variant) -> Vec<String> {
    v.get::<(Vec<glib::variant::ObjectPath>,)>().map(|(p,)| p.into_iter().map(|o| o.as_str().to_string()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text() {
        let e = glib::Error::new(gio::IOErrorEnum::Failed, "GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.bluez was not provided by any .service files");
        assert_eq!(readable(&e), "The name org.bluez was not provided by any .service files");
        assert_eq!(readable(&glib::Error::new(gio::IOErrorEnum::Failed, "Timeout was reached")), "Timeout was reached");
    }

    #[test]
    fn typed_properties() {
        let mut p = Props::new();
        p.insert("Strength".into(), 73u8.to_variant());
        p.insert("Ssid".into(), b"Home".to_vec().to_variant());
        p.insert("ActiveAccessPoint".into(), glib::variant::ObjectPath::try_from("/org/x/AccessPoint/37").unwrap().to_variant());
        assert_eq!(prop::<u8>(&p, "Strength"), Some(73));
        assert_eq!(prop::<u32>(&p, "Strength"), None, "another type is not converted");
        assert_eq!(prop::<Vec<u8>>(&p, "Ssid").as_deref(), Some(&b"Home"[..]));
        assert_eq!(path(&p, "ActiveAccessPoint"), "/org/x/AccessPoint/37");
        assert_eq!(path(&p, "Missing"), "/");
    }
}

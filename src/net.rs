//! NetworkManager: everything Apogee reads from it, in one place, over D-Bus (structured data:
//! no nmcli output to parse). The bar popup and the Settings pages use these; changes (connect,
//! forget…) still go through nmcli, whose error messages are good and whose output isn't read.
//! Every function says why it failed, so the UI can show it instead of an empty list.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtk::glib::{prelude::*, Variant};

use crate::dbus::{self, prop, Props};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";

/// NM80211ApFlags: the network needs a password (WEP or better)
const AP_PRIVACY: u32 = 0x1;
/// NM80211ApSecurityFlags: WPA2/3-Enterprise (802.1X: a username and password)
const KEY_MGMT_802_1X: u32 = 0x200;

/// A Wi-Fi network (one row per name, even when several access points broadcast it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0–100, the strongest access point
    pub signal: i64,
    pub connected: bool,
    /// needs a password
    pub lock: bool,
    /// WPA2/3-Enterprise (eduroam, company networks): a username and password instead of one password
    pub enterprise: bool,
}

/// A network device, e.g. wlp3s0 (wifi, connected, “Home”).
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    /// “wifi”, “ethernet”, “loopback”… (the names nmcli uses)
    pub kind: String,
    /// “connected”, “unavailable” (cable unplugged), “disconnected”, “connecting”…
    pub state: String,
    /// name of the active connection, empty when none
    pub connection: String,
    /// D-Bus path of its IPv4 configuration ("/" = none)
    ip4_config: String,
}

/// One access point → a network; None for a hidden network (no name).
pub fn access_point(ssid: &[u8], strength: u8, flags: u32, wpa: u32, rsn: u32, active: bool) -> Option<Network> {
    if ssid.iter().all(|&b| b == 0) {
        return None;
    }
    Some(Network {
        ssid: String::from_utf8_lossy(ssid).into_owned(),
        signal: strength.into(),
        connected: active,
        lock: flags & AP_PRIVACY != 0 || wpa != 0 || rsn != 0,
        enterprise: (wpa | rsn) & KEY_MGMT_802_1X != 0,
    })
}

/// Access points → one network per name (strongest signal), the connected one first, then by signal.
pub fn merge(access_points: Vec<Network>) -> Vec<Network> {
    let mut networks: Vec<Network> = Vec::new();
    for a in access_points {
        match networks.iter_mut().find(|n| n.ssid == a.ssid) {
            Some(n) => {
                n.signal = n.signal.max(a.signal);
                n.connected |= a.connected;
                n.lock |= a.lock;
                n.enterprise |= a.enterprise;
            }
            None => networks.push(a),
        }
    }
    // stable: equally strong networks keep their order
    networks.sort_by_key(|n| (!n.connected, -n.signal));
    networks
}

/// NMDeviceType → the name nmcli uses.
pub fn kind_name(t: u32) -> &'static str {
    match t {
        1 => "ethernet",
        2 => "wifi",
        5 => "bt",
        8 => "modem",
        13 => "bridge",
        16 => "tun",
        29 => "wireguard",
        30 => "wifi-p2p",
        32 => "loopback",
        _ => "other",
    }
}

/// NMDeviceState → a short name.
pub fn state_name(s: u32) -> &'static str {
    match s {
        10 => "unmanaged",
        20 => "unavailable",
        30 => "disconnected",
        40..=90 => "connecting",
        100 => "connected",
        110 => "deactivating",
        120 => "failed",
        _ => "unknown",
    }
}

fn device_paths() -> Result<Vec<String>, String> {
    Ok(dbus::paths(&dbus::call(true, NM, NM_PATH, NM, "GetDevices", None, 2000)?))
}

/// Name of an active connection ("/" = none → empty).
fn active_name(path: &str) -> String {
    if path == "/" {
        return String::new();
    }
    dbus::get(true, NM, path, ACTIVE, "Id").ok().and_then(|v| v.get::<String>()).unwrap_or_default()
}

pub fn devices() -> Result<Vec<Device>, String> {
    device_paths()?
        .iter()
        .map(|p| {
            let d = dbus::get_all(true, NM, p, DEVICE)?;
            Ok(Device {
                name: prop::<String>(&d, "Interface").unwrap_or_default(),
                kind: kind_name(prop(&d, "DeviceType").unwrap_or(0)).into(),
                state: state_name(prop(&d, "State").unwrap_or(0)).into(),
                connection: active_name(&dbus::path(&d, "ActiveConnection")),
                ip4_config: dbus::path(&d, "Ip4Config"),
            })
        })
        .collect()
}

/// The device's first IPv4 address (without the /prefix), empty when it has none.
pub fn ip_address(device: &Device) -> String {
    if device.ip4_config == "/" {
        return String::new();
    }
    dbus::get(true, NM, &device.ip4_config, "org.freedesktop.NetworkManager.IP4Config", "AddressData")
        .ok()
        .and_then(|v| v.get::<Vec<Props>>())
        .and_then(|a| prop::<String>(a.first()?, "address"))
        .unwrap_or_default()
}

/// Networks in range. `rescan`: ask for a fresh scan and wait for it first.
pub fn networks(rescan: bool) -> Result<Vec<Network>, String> {
    let mut all = Vec::new();
    for device in device_paths()? {
        if dbus::get(true, NM, &device, DEVICE, "DeviceType")?.get::<u32>() != Some(2) {
            continue;
        }
        if rescan {
            scan(&device);
        }
        let w = dbus::get_all(true, NM, &device, WIRELESS)?;
        let active = dbus::path(&w, "ActiveAccessPoint");
        for ap in dbus::paths(&dbus::call(true, NM, &device, WIRELESS, "GetAllAccessPoints", None, 2000)?) {
            // an access point can disappear between the list and the question
            let Ok(a) = dbus::get_all(true, NM, &ap, ACCESS_POINT) else { continue };
            let ssid = prop::<Vec<u8>>(&a, "Ssid").unwrap_or_default();
            let p = |k: &str| prop::<u32>(&a, k).unwrap_or(0);
            if let Some(n) = access_point(&ssid, prop(&a, "Strength").unwrap_or(0), p("Flags"), p("WpaFlags"), p("RsnFlags"), ap == active) {
                all.push(n);
            }
        }
    }
    Ok(merge(all))
}

/// Asks the Wi-Fi device for a new scan and waits until it's done (LastScan changes; at most 10 s).
fn scan(device: &str) {
    let last = || dbus::get(true, NM, device, WIRELESS, "LastScan").ok().and_then(|v| v.get::<i64>());
    let before = last();
    let options: HashMap<String, Variant> = HashMap::new();
    // refused e.g. right after another scan: then the list is fresh anyway
    if dbus::call(true, NM, device, WIRELESS, "RequestScan", Some(&(options,).to_variant()), 2000).is_err() {
        return;
    }
    // without LastScan (older NetworkManager) there is nothing to wait for: a scan takes about 3 s
    if before.is_none() {
        std::thread::sleep(Duration::from_secs(3));
        return;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(250));
        if last() != before {
            break;
        }
    }
}

/// A saved connection: name, type (“802-11-wireless”, “802-3-ethernet”, “vpn”, “wireguard”…), auto-connect.
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub name: String,
    pub kind: String,
    pub autoconnect: bool,
}

/// The `connection` section of a saved connection's settings → Connection.
pub fn connection_from(settings: &HashMap<String, Props>) -> Option<Connection> {
    let c = settings.get("connection")?;
    Some(Connection {
        name: prop(c, "id")?,
        kind: prop(c, "type").unwrap_or_default(),
        // missing = the default, yes
        autoconnect: prop(c, "autoconnect").unwrap_or(true),
    })
}

/// All saved connections.
pub fn connections() -> Result<Vec<Connection>, String> {
    let list = dbus::paths(&dbus::call(true, NM, SETTINGS_PATH, SETTINGS, "ListConnections", None, 2000)?);
    Ok(list
        .iter()
        .filter_map(|p| dbus::call(true, NM, p, "org.freedesktop.NetworkManager.Settings.Connection", "GetSettings", None, 2000).ok())
        .filter_map(|v| v.get::<(HashMap<String, Props>,)>())
        .filter_map(|(s,)| connection_from(&s))
        .collect())
}

/// Saved Wi-Fi networks (their connection names, which are the network names).
pub fn saved_wifi() -> Result<Vec<String>, String> {
    Ok(connections()?.into_iter().filter(|c| c.kind == "802-11-wireless").map(|c| c.name).collect())
}

/// Names of the active connections.
pub fn active_connections() -> Result<Vec<String>, String> {
    let v = dbus::get(true, NM, NM_PATH, NM, "ActiveConnections")?;
    Ok(v.get::<Vec<gtk::glib::variant::ObjectPath>>().unwrap_or_default().iter().map(|p| active_name(p.as_str())).collect())
}

/// Is Wi-Fi switched on? Err when NetworkManager doesn't answer.
pub fn wifi_on() -> Result<bool, String> {
    Ok(dbus::get(true, NM, NM_PATH, NM, "WirelessEnabled")?.get::<bool>() == Some(true))
}

/// Is the Wi-Fi radio switched off (airplane mode)?
pub fn airplane() -> Result<bool, String> {
    Ok(dbus::get(true, NM, NM_PATH, NM, "WirelessEnabled")?.get::<bool>() == Some(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    // flags as NetworkManager reports them (busctl get-property … AccessPoint Flags WpaFlags RsnFlags)
    const WPA2_WPA3_PERSONAL: (u32, u32, u32) = (3, 0, 0x588);
    const WPA2_ENTERPRISE: (u32, u32, u32) = (1, 0, 0x388);
    const OPEN: (u32, u32, u32) = (0, 0, 0);

    fn ap(ssid: &str, strength: u8, (f, w, r): (u32, u32, u32), active: bool) -> Option<Network> {
        access_point(ssid.as_bytes(), strength, f, w, r, active)
    }

    #[test]
    fn access_points() {
        assert_eq!(ap("Home", 73, WPA2_WPA3_PERSONAL, true), Some(Network { ssid: "Home".into(), signal: 73, connected: true, lock: true, enterprise: false }));
        let e = ap("eduroam", 35, WPA2_ENTERPRISE, false).unwrap();
        assert!(e.lock && e.enterprise);
        assert!(!ap("Cafe: free", 39, OPEN, false).unwrap().lock);
        assert_eq!(ap("", 29, WPA2_WPA3_PERSONAL, false), None, "hidden network");
        assert_eq!(access_point(&[0, 0, 0], 29, 1, 0, 0, false), None, "hidden network sent as zero bytes");
        assert_eq!(access_point("Kavárna".as_bytes(), 50, 0, 0, 0, false).unwrap().ssid, "Kavárna");
        assert_eq!(access_point(&[0x4b, 0xe1, 0x76], 50, 0, 0, 0, false).unwrap().ssid, "K\u{fffd}v", "not UTF-8 (Latin-1 router)");
    }

    #[test]
    fn one_row_per_network_sorted() {
        let n = merge(
            [
                ap("Neighbour 5G", 100, WPA2_WPA3_PERSONAL, false),
                ap("Home", 41, WPA2_WPA3_PERSONAL, false),
                ap("Cafe: free", 39, OPEN, false),
                ap("Home", 73, WPA2_WPA3_PERSONAL, true),
                ap("eduroam", 35, WPA2_ENTERPRISE, false),
                ap("Printer", 20, WPA2_WPA3_PERSONAL, false),
            ]
            .into_iter()
            .flatten()
            .collect(),
        );
        let names: Vec<&str> = n.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Neighbour 5G", "Cafe: free", "eduroam", "Printer"]);
        assert_eq!((n[0].signal, n[0].connected), (73, true), "strongest access point, connected through the other one");
    }

    #[test]
    fn device_names() {
        assert_eq!((kind_name(2), kind_name(1), kind_name(32), kind_name(999)), ("wifi", "ethernet", "loopback", "other"));
        assert_eq!((state_name(100), state_name(20), state_name(70), state_name(30)), ("connected", "unavailable", "connecting", "disconnected"));
    }

    #[test]
    fn saved_connection_settings() {
        let section = |pairs: &[(&str, Variant)]| -> Props { pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() };
        let mut s = HashMap::new();
        s.insert("connection".to_string(), section(&[("id", "Home".to_variant()), ("type", "802-11-wireless".to_variant())]));
        assert_eq!(connection_from(&s), Some(Connection { name: "Home".into(), kind: "802-11-wireless".into(), autoconnect: true }), "autoconnect missing = yes");
        s.insert("connection".to_string(), section(&[("id", "Work VPN".to_variant()), ("type", "vpn".to_variant()), ("autoconnect", false.to_variant())]));
        assert!(!connection_from(&s).unwrap().autoconnect);
        assert_eq!(connection_from(&HashMap::new()), None);
    }
}

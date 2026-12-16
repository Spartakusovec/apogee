//! Bluetooth devices through bluetoothctl: the bar popup and the Settings page read them here,
//! tested on real bluetoothctl output (tests/fixtures/bluetoothctl-*). bluetoothctl runs in English
//! (common::cmd).

use crate::common::command;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub mac: String,
    pub name: String,
    pub connected: bool,
    /// battery in % as text, empty when the device doesn't report it (only while connected)
    pub battery: String,
    /// Font Awesome icon
    pub icon: &'static str,
    /// e.g. “Headphones”, “Mouse”
    pub kind: &'static str,
}

/// `bluetoothctl devices [Paired]` → (address, name); lines like “Device AA:BB:CC:DD:EE:FF MX Vertical”.
pub fn parse_list(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|row| {
            let c: Vec<&str> = row.splitn(3, ' ').collect();
            (c.len() == 3 && c[0] == "Device").then(|| (c[1].to_string(), c[2].to_string()))
        })
        .collect()
}

/// `bluetoothctl info <address>` → the device.
pub fn parse_info(mac: &str, name: &str, info: &str) -> Device {
    let value = |key: &str| info.lines().find_map(|r| r.trim().strip_prefix(key).map(|v| v.trim().to_string()));
    // “Battery Percentage: 0x50 (80)” → 80
    let battery = value("Battery Percentage:").and_then(|v| v.split('(').nth(1).map(|x| x.trim_end_matches(')').to_string())).unwrap_or_default();
    let (icon, kind) = match value("Icon:").as_deref() {
        Some("audio-headset") | Some("audio-headphones") => ("\u{f025}", "Headphones"),
        Some("audio-card") => ("\u{f028}", "Speaker"),
        Some("input-keyboard") => ("\u{f11c}", "Keyboard"),
        Some("input-mouse") => ("\u{f8cc}", "Mouse"),
        Some("input-gaming") => ("\u{f11b}", "Game controller"),
        Some("phone") => ("\u{f3cd}", "Phone"),
        Some("computer") => ("\u{f109}", "Computer"),
        _ => ("\u{f293}", "Device"),
    };
    // “Connected: yes”, or “LE.Connected: yes” for Bluetooth Low Energy devices
    let connected = info.lines().any(|r| matches!(r.trim(), "Connected: yes" | "LE.Connected: yes"));
    Device { mac: mac.into(), name: name.into(), connected, battery, icon, kind }
}

/// Devices from `bluetoothctl <args>`, e.g. ["devices"] or ["devices", "Paired"].
pub fn list(args: &[&str]) -> Vec<(String, String)> {
    parse_list(&command("bluetoothctl", args))
}

pub fn info(mac: &str, name: &str) -> Device {
    parse_info(mac, name, &command("bluetoothctl", &["info", mac]))
}

/// Paired devices, the connected ones first, then by name.
pub fn paired() -> Vec<Device> {
    let mut v: Vec<Device> = list(&["devices", "Paired"]).iter().map(|(mac, name)| info(mac, name)).collect();
    v.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_list() {
        let l = parse_list(include_str!("../tests/fixtures/bluetoothctl-devices.txt"));
        assert_eq!(l.len(), 3, "the “[CHG]”/agent noise and an empty line are skipped");
        assert_eq!(l[0], ("AA:BB:CC:DD:EE:01".into(), "MX Vertical".into()));
        assert_eq!(l[2].1, "WH-1000XM4 Sony", "names with spaces stay whole");
    }

    #[test]
    fn info_headphones_connected_with_battery() {
        let d = parse_info("AA:BB:CC:DD:EE:03", "WH-1000XM4 Sony", include_str!("../tests/fixtures/bluetoothctl-info-headphones.txt"));
        assert!(d.connected);
        assert_eq!(d.battery, "80");
        assert_eq!((d.icon, d.kind), ("\u{f025}", "Headphones"));
    }

    #[test]
    fn info_mouse_disconnected() {
        // real output of a Logitech mouse, with bluetoothctl's “DBG:” line in the middle
        let d = parse_info("AA:BB:CC:DD:EE:01", "MX Vertical", include_str!("../tests/fixtures/bluetoothctl-info-mouse.txt"));
        assert!(!d.connected, "“WakeAllowed”, “LE.Connected: no” must not count");
        assert_eq!(d.battery, "");
        assert_eq!(d.kind, "Mouse");
    }

    #[test]
    fn info_low_energy_connected() {
        let d = parse_info("x", "x", "\tName: Pen\n\tConnected: no\n\tLE.Connected: yes\n");
        assert!(d.connected);
        assert_eq!(d.kind, "Device");
    }
}

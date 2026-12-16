//! NetworkManager through nmcli: everything Apogee reads from it, in one place, so the bar popup
//! and the Settings pages agree and the parsing is tested on real nmcli output (tests/fixtures/nmcli-*).
//!
//! nmcli runs in English (common::cmd). `-t -e no` prints fields separated by ':' without escaping,
//! so only the last field may contain ':' (a network or connection name) – the field lists below
//! always end with it.

use std::time::Duration;

use crate::common::command;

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

/// A network device: (name, type, state, connection), e.g. ("wlp3s0", "wifi", "connected", "Home").
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

/// `nmcli -t -e no -f IN-USE,SIGNAL,SECURITY,SSID dev wifi list` → networks, the connected one first,
/// then by signal. Hidden networks (no name) are left out.
pub fn parse_networks(out: &str) -> Vec<Network> {
    let mut networks: Vec<Network> = Vec::new();
    for row in out.lines() {
        let c: Vec<&str> = row.splitn(4, ':').collect();
        if c.len() != 4 || c[3].is_empty() {
            continue;
        }
        let i = match networks.iter().position(|n| n.ssid == c[3]) {
            Some(i) => i,
            None => {
                networks.push(Network { ssid: c[3].to_string(), ..Default::default() });
                networks.len() - 1
            }
        };
        let n = &mut networks[i];
        n.signal = n.signal.max(c[1].trim().parse().unwrap_or(0));
        n.connected |= c[0].trim() == "*";
        n.lock |= !c[2].is_empty() && c[2] != "--";
        n.enterprise |= c[2].contains("802.1X");
    }
    // stable: equally strong networks keep nmcli's order
    networks.sort_by_key(|n| (!n.connected, -n.signal));
    networks
}

/// `nmcli -t -e no -f DEVICE,TYPE,STATE,CONNECTION dev`
pub fn parse_devices(out: &str) -> Vec<Device> {
    out.lines()
        .filter_map(|row| {
            let c: Vec<&str> = row.splitn(4, ':').collect();
            (c.len() == 4).then(|| Device { name: c[0].into(), kind: c[1].into(), state: c[2].into(), connection: c[3].into() })
        })
        .collect()
}

/// `nmcli -t -e no -f TYPE,NAME connection show` → (name, type)
pub fn parse_connections(out: &str) -> Vec<(String, String)> {
    out.lines().filter_map(|row| row.split_once(':')).map(|(kind, name)| (name.to_string(), kind.to_string())).collect()
}

/// `nmcli radio all`: is the Wi-Fi radio switched off (airplane mode)?
///
/// ```text
/// WIFI-HW  WIFI     WWAN-HW  WWAN
/// enabled  enabled  missing  enabled
/// ```
pub fn parse_airplane(out: &str) -> bool {
    let mut rows = out.lines();
    let header: Vec<&str> = rows.next().unwrap_or("").split_whitespace().collect();
    let values: Vec<&str> = rows.next().unwrap_or("").split_whitespace().collect();
    header.iter().position(|h| *h == "WIFI").and_then(|i| values.get(i)) == Some(&"disabled")
}

/// Networks in range. `rescan`: start a scan and wait for it first (during a scan nmcli lists only some networks).
pub fn networks(rescan: bool) -> Vec<Network> {
    if rescan {
        command("nmcli", &["dev", "wifi", "rescan"]);
        std::thread::sleep(Duration::from_secs(3));
    }
    parse_networks(&command("nmcli", &["-t", "-e", "no", "-f", "IN-USE,SIGNAL,SECURITY,SSID", "dev", "wifi", "list", "--rescan", "no"]))
}

pub fn devices() -> Vec<Device> {
    parse_devices(&command("nmcli", &["-t", "-e", "no", "-f", "DEVICE,TYPE,STATE,CONNECTION", "dev"]))
}

/// All saved connections: (name, type), type e.g. "802-11-wireless", "vpn", "wireguard".
pub fn connections() -> Vec<(String, String)> {
    parse_connections(&command("nmcli", &["-t", "-e", "no", "-f", "TYPE,NAME", "connection", "show"]))
}

/// Saved Wi-Fi networks (their connection names, which are the network names).
pub fn saved_wifi() -> Vec<String> {
    connections().into_iter().filter(|(_, kind)| kind == "802-11-wireless").map(|(name, _)| name).collect()
}

/// Names of the active connections.
pub fn active_connections() -> Vec<String> {
    command("nmcli", &["-t", "-e", "no", "-f", "NAME", "connection", "show", "--active"]).lines().map(String::from).collect()
}

pub fn airplane() -> bool {
    parse_airplane(&command("nmcli", &["radio", "all"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_merge_access_points_and_sort() {
        let n = parse_networks(include_str!("../tests/fixtures/nmcli-wifi-list.txt"));
        let names: Vec<&str> = n.iter().map(|n| n.ssid.as_str()).collect();
        // connected first, then by signal; “Home” is broadcast twice (strongest signal wins),
        // the hidden network is left out, a name with ':' stays whole
        assert_eq!(names, ["Home", "Neighbour 5G", "Cafe: free", "eduroam", "Printer"]);
        assert_eq!(n[0], Network { ssid: "Home".into(), signal: 73, connected: true, lock: true, enterprise: false });
        assert_eq!(n[1].signal, 100);
        assert!(!n[2].lock, "“--” means an open network");
        assert!(n[3].enterprise && n[3].lock);
    }

    #[test]
    fn devices_and_connections() {
        let d = parse_devices(include_str!("../tests/fixtures/nmcli-devices.txt"));
        assert_eq!(d[0], Device { name: "wlp3s0".into(), kind: "wifi".into(), state: "connected".into(), connection: "Home".into() });
        assert_eq!(d.iter().filter(|d| d.kind == "ethernet").count(), 1);
        assert_eq!(d[3].connection, "", "a device without a connection");

        let c = parse_connections(include_str!("../tests/fixtures/nmcli-connections.txt"));
        assert!(c.contains(&("Home".into(), "802-11-wireless".into())));
        assert!(c.contains(&("Cafe: free".into(), "802-11-wireless".into())), "':' in a name");
        assert!(c.contains(&("Work VPN".into(), "vpn".into())));
        assert!(c.contains(&("Hotspot".into(), "802-11-wireless".into())));
    }

    #[test]
    fn airplane_mode() {
        assert!(!parse_airplane(include_str!("../tests/fixtures/nmcli-radio.txt")));
        assert!(parse_airplane("WIFI-HW  WIFI      WWAN-HW  WWAN\nenabled  disabled  missing  disabled\n"));
        assert!(!parse_airplane(""));
    }
}

//! Tests against the real D-Bus protocol of NetworkManager, BlueZ and UPower, served by
//! python-dbusmock on a private system bus (never the computer's own services). They are
//! #[ignore]d: tests/services.sh sets up the bus and the mocks, then runs
//!   cargo test -- --ignored services_missing   (no services at all)
//!   cargo test -- --ignored services_mocked    (after tests/mock/populate.py)

use crate::{bluetooth as bt, common, net};

fn on_test_bus() {
    let bus = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or_default();
    assert!(bus.contains("apogee-services"), "run through tests/services.sh, not against the real system bus (got “{bus}”)");
}

#[test]
#[ignore]
fn services_missing() {
    on_test_bus();
    // every reader says why, instead of an empty list
    assert_eq!(net::networks(false).unwrap_err(), "NetworkManager isn't running");
    assert!(net::devices().is_err() && net::connections().is_err() && net::airplane().is_err());
    assert_eq!(bt::devices().unwrap_err(), "The Bluetooth service (BlueZ) isn't running");
    assert!(bt::state().is_err());
    assert!(!bt::powered());
    assert!(bt::set_powered(true).is_err());
    assert_eq!(common::battery_path(), None);
    assert!(common::battery().is_none());
}

#[test]
#[ignore]
fn services_mocked_network() {
    on_test_bus();
    let n = net::networks(false).unwrap();
    let names: Vec<&str> = n.iter().map(|n| n.ssid.as_str()).collect();
    assert_eq!(names, ["Home", "Cafe: free", "eduroam"], "one row per name, hidden left out, connected first");
    assert_eq!((n[0].signal, n[0].connected, n[0].lock), (73, true, true));
    assert!(!n[1].lock, "open network");
    assert!(n[2].enterprise && n[2].lock);

    let wifi = net::devices().unwrap().into_iter().find(|d| d.kind == "wifi").expect("a Wi-Fi device");
    assert_eq!((wifi.name.as_str(), wifi.state.as_str(), wifi.connection.as_str()), ("wlan0", "connected", "Home"));

    let mut saved = net::saved_wifi().unwrap();
    saved.sort();
    assert_eq!(saved, ["Home", "Office"]);
    assert!(net::connections().unwrap().iter().all(|c| c.autoconnect));
    assert_eq!(net::active_connections().unwrap(), ["Home"]);
    assert_eq!(net::airplane(), Ok(false));

    // a rescan doesn't hang when NetworkManager doesn't report when it last scanned
    let start = std::time::Instant::now();
    assert_eq!(net::networks(true).unwrap().len(), 3);
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "rescan took {:?}", start.elapsed());
}

#[test]
#[ignore]
fn services_mocked_bluetooth() {
    on_test_bus();
    assert_eq!(bt::state(), Ok(Some(true)));
    let find = |name: &str| bt::devices().unwrap().into_iter().find(|d| d.name == name);
    let phones = find("WH-1000XM4").expect("paired headphones");
    assert!(phones.paired && !phones.connected);
    assert_eq!(phones.kind, "Headphones");
    assert_eq!(bt::paired().unwrap().len(), 1);

    // the mock keeps the connection state to itself (it doesn't update the Connected property like
    // BlueZ does), so the state is checked through its answers
    bt::connect(&phones).unwrap();
    assert_eq!(bt::connect(&phones), Err("Already Connected".into()), "BlueZ's error comes back readable");
    bt::disconnect(&phones).unwrap();
    assert_eq!(bt::disconnect(&phones), Err("Not Connected".into()));

    let found = bt::search(1).unwrap();
    assert_eq!(found.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Pixel"], "only new devices with a name");
    bt::pair(&found[0]).unwrap();
    let pixel = find("Pixel").unwrap();
    assert!(pixel.paired, "paired");
    assert_eq!(bt::connect(&pixel), Err("Already Connected".into()), "and connected right after");
    assert_eq!(bt::pair(&pixel), Err("Device already paired".into()));
    bt::remove(&pixel).unwrap();
    assert!(find("Pixel").is_none(), "forgotten");

    bt::set_powered(false).unwrap();
    assert_eq!(bt::state(), Ok(Some(false)));
    bt::set_powered(true).unwrap();
    assert!(bt::powered());
}

#[test]
#[ignore]
fn services_mocked_battery() {
    on_test_bus();
    // the laptop battery is BAT1 here, and a mouse battery is listed first
    assert_eq!(common::battery_path().as_deref(), Some("/org/freedesktop/UPower/devices/BAT1"));
    let b = common::battery().unwrap();
    assert_eq!((b.percent, b.state, b.to_empty), (42.0, 2, 3 * 3600));
}

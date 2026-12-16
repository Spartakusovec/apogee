//! Bluetooth: on/off and connecting / disconnecting paired devices (with the battery of headphones).

use std::rc::Rc;

use gtk::prelude::*;

use crate::bluetooth::{self as bt, Device};
use crate::common::*;

struct Bluetooth {
    o: Rc<Popup>,
    list: gtk::Box,
}

pub fn fill(o: &Rc<Popup>) {
    let enabled = bluetooth_enabled();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let b = Rc::new(Bluetooth { o: o.clone(), list: list.clone() });
    let b2 = b.clone();
    o.panel.append(&header_s_switch("Bluetooth", enabled, move |state| {
        background("bluetoothctl", &["power", if state { "on" } else { "off" }]);
        b2.list.set_visible(state);
    }));
    o.panel.append(&list);
    list.set_visible(enabled);
    o.panel.append(&separator());
    o.panel.append(&link_settings(o, "Bluetooth settings…", "bluetooth"));
    b.load();
}

impl Bluetooth {
    fn load(self: &Rc<Self>) {
        let b = self.clone();
        in_background(bt::paired, move |device| b.show(device));
    }

    fn show(self: &Rc<Self>, device: Vec<Device>) {
        // bluetoothctl is slow, the popup may have closed meanwhile
        if self.o.closed() {
            return;
        }
        while let Some(d) = self.list.first_child() {
            self.list.remove(&d);
        }
        if device.is_empty() {
            self.list.append(&label("No paired devices", &["dim"]));
        }
        for z in device {
            let right = format!(
                "{}{}",
                if z.battery.is_empty() { String::new() } else { format!("{} %  ", z.battery) },
                if z.connected { "Connected" } else { "" }
            );
            let b = self.clone();
            let z2 = z.clone();
            self.list.append(&row(z.icon, &z.name, &right, z.connected, move || b.toggle(&z2)));
        }
        self.o.recompute();
    }

    fn toggle(self: &Rc<Self>, z: &Device) {
        self.o.state(&format!("{} {}…", if z.connected { "Disconnecting" } else { "Connecting" }, z.name));
        let (mac, connected, name) = (z.mac.clone(), z.connected, z.name.clone());
        let b = self.clone();
        in_background(
            move || {
                command("timeout", &["25", "bluetoothctl", if connected { "disconnect" } else { "connect" }, &mac])
                    .to_lowercase()
                    .contains("successful")
            },
            move |ok| {
                b.o.state(&if ok { "Done".to_string() } else { format!("Couldn't connect {name} – is it on and nearby?") });
                b.load();
            },
        );
    }
}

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
    // no adapter or no BlueZ: say so instead of a switch that does nothing
    let enabled = match bt::state() {
        Ok(Some(on)) => on,
        problem => {
            let why = match problem {
                Err(e) => format!("Couldn't reach Bluetooth: {e}"),
                _ => "This computer has no Bluetooth adapter".into(),
            };
            o.panel.append(&title("Bluetooth", ""));
            let l = label(&why, &["dim"]);
            l.set_wrap(true);
            l.set_max_width_chars(40);
            o.panel.append(&l);
            return;
        }
    };
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let b = Rc::new(Bluetooth { o: o.clone(), list: list.clone() });
    let b2 = b.clone();
    o.panel.append(&header_s_switch("Bluetooth", enabled, move |state| {
        b2.list.set_visible(state);
        let b3 = b2.clone();
        in_background(move || bt::set_powered(state), move |r| {
            if let Err(e) = r {
                b3.o.state(&format!("Couldn't switch Bluetooth {}: {e}", if state { "on" } else { "off" }));
            } else if state {
                b3.load();
            }
        });
    }));
    o.panel.append(&list);
    list.set_visible(enabled);
    o.panel.append(&separator());
    o.panel.append(&link_settings(o, "Bluetooth settings…", crate::settings::Page::Bluetooth));
    b.load();
}

impl Bluetooth {
    fn load(self: &Rc<Self>) {
        let b = self.clone();
        in_background(bt::paired, move |device| b.show(device));
    }

    fn show(self: &Rc<Self>, device: Result<Vec<Device>, String>) {
        // the popup may have closed meanwhile
        if self.o.closed() {
            return;
        }
        while let Some(d) = self.list.first_child() {
            self.list.remove(&d);
        }
        let device = match device {
            Ok(d) => d,
            Err(e) => {
                self.list.append(&label("Couldn't read Bluetooth devices", &[]));
                let why = label(&e, &["dim"]);
                why.set_wrap(true);
                self.list.append(&why);
                self.o.recompute();
                return;
            }
        };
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
        let (d, name) = (z.clone(), z.name.clone());
        let b = self.clone();
        in_background(
            move || if d.connected { bt::disconnect(&d) } else { bt::connect(&d) },
            move |r| {
                b.o.state(&match r {
                    Ok(()) => "Done".to_string(),
                    Err(e) => format!("Couldn't connect {name} – is it on and nearby? ({e})"),
                });
                b.load();
            },
        );
    }
}

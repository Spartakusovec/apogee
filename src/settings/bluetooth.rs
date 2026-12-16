//! Bluetooth page: on/off, paired devices (connect, disconnect, forget, device
//! battery) and finding and pairing new ones. Everything through BlueZ (crate::bluetooth) in the background.

use std::rc::Rc;

use gtk::prelude::*;

use super::ui::*;
use crate::bluetooth::{self as bt, paired};
use crate::common::in_background;

/// A Bluetooth action in the background; then a toast (`done`, or `error` with BlueZ's reason) and a page rebuild.
fn bt_action(action: impl FnOnce() -> Result<(), String> + Send + 'static, done: String, error: String) {
    in_background(action, move |r| {
        super::notify(&match r {
            Ok(()) => done,
            Err(e) => format!("{error} ({e})"),
        });
        super::refresh(super::Page::Bluetooth);
    });
}

pub fn create() -> gtk::Widget {
    let s = page("Bluetooth");
    let main = group(&s, "", "");
    let enabled = match bt::state() {
        Ok(Some(on)) => on,
        Ok(None) => {
            add_row(&main, "", "No Bluetooth adapter", "This computer has no Bluetooth", None);
            return s.upcast();
        }
        Err(e) => {
            add_row(&main, "\u{f071}", "Couldn't reach Bluetooth", &e, None);
            return s.upcast();
        }
    };
    switch_row(&main, "Bluetooth", "Headphones, speakers, mice and keyboards", enabled, |state| {
        bt_action(
            move || bt::set_powered(state),
            if state { "Bluetooth on" } else { "Bluetooth off" }.into(),
            format!("Couldn't switch Bluetooth {}", if state { "on" } else { "off" }),
        );
    });
    if !enabled {
        return s.upcast();
    }
    let mine = group(&s, "My devices", "");
    loading(&mine, "Loading devices…");
    let new = group(&s, "Add a device", "Put the device into pairing mode (usually by holding its power or Bluetooth button), then look for it.");
    let new2 = new.clone();
    action_row(&new, "\u{f002}", "Look for devices", "Takes about 15 seconds", "", move || search(&new2));
    action_row(&new, "\u{f013}", "More Bluetooth options", "Blueman: sending files, devices that need a PIN", "", || {
        crate::common::background("blueman-manager", &[]);
    });

    let mine = Rc::new(mine);
    in_background(paired, move |device| {
        if mine.root().is_none() {
            return;
        }
        clear(&mine);
        let device = match device {
            Ok(d) => d,
            Err(e) => {
                add_row(&mine, "\u{f071}", "Couldn't read Bluetooth devices", &e, None);
                return;
            }
        };
        if device.is_empty() {
            add_row(&mine, "", "No paired devices yet", "Add one below", None);
        }
        for z in device {
            let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let z2 = z.clone();
            buttons.append(&button(if z.connected { "Disconnect" } else { "Connect" }, !z.connected, move || {
                super::notify(&format!("{} {}…", if z2.connected { "Disconnecting" } else { "Connecting" }, z2.name));
                let d = z2.clone();
                bt_action(
                    move || if d.connected { bt::disconnect(&d) } else { bt::connect(&d) },
                    if z2.connected { format!("{} disconnected", z2.name) } else { format!("{} connected", z2.name) },
                    format!("Couldn't reach {} – is it on and nearby?", z2.name),
                );
            }));
            let z2 = z.clone();
            buttons.append(&button("Forget", false, move || {
                let d = z2.clone();
                bt_action(move || bt::remove(&d), format!("{} forgotten", z2.name), "Couldn't forget the device".into());
            }));
            let mut description = vec![z.kind.to_string(), if z.connected { "Connected".into() } else { "Not connected".into() }];
            if !z.battery.is_empty() {
                description.push(format!("Battery {} %", z.battery));
            }
            add_row(&mine, z.icon, &z.name, &description.join("  ·  "), Some(buttons.upcast_ref()));
        }
    });
    s.upcast()
}

/// Search for new devices (15 s), then the list of found unpaired ones; a click pairs and connects.
fn search(card: &gtk::ListBox) {
    super::notify("Looking for devices…");
    let card = card.clone();
    in_background(
        || bt::search(15),
        move |found| {
            if card.root().is_none() {
                return;
            }
            // remove the old results (the first two rows are buttons)
            while let Some(r) = card.row_at_index(2) {
                card.remove(&r);
            }
            let found = match found {
                Ok(f) => f,
                Err(e) => {
                    add_row(&card, "\u{f071}", "Couldn't look for devices", &e, None);
                    return;
                }
            };
            if found.is_empty() {
                add_row(&card, "", "No new devices found", "Is the device in pairing mode?", None);
                return;
            }
            for z in found {
                let z2 = z.clone();
                action_row(&card, z.icon, &z.name, z.kind, "Pair", move || {
                    super::notify(&format!("Pairing {}…", z2.name));
                    let d = z2.clone();
                    bt_action(move || bt::pair(&d), format!("{} paired", z2.name), format!("Couldn't pair {} – try More Bluetooth options", z2.name));
                });
            }
        },
    );
}

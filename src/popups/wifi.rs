//! Wi-Fi: on/off, list of networks (the 10 strongest), connecting – for a new network with the password right in the popup.

use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use crate::common::*;
use crate::net::{self, Network};

/// networks in range, saved Wi-Fi networks; or why they couldn't be read
type Site = Result<(Vec<Network>, Vec<String>), String>;

fn load(rescan: bool) -> Site {
    Ok((net::networks(rescan)?, net::saved_wifi()?))
}

struct Wifi {
    o: Rc<Popup>,
    list: gtk::Box,
    password_box: gtk::Box,
}

pub fn fill(o: &Rc<Popup>) {
    // NetworkManager not answering: say so instead of a switch that looks off
    let enabled = match net::wifi_on() {
        Ok(on) => on,
        Err(e) => {
            o.panel.append(&title("Wi-Fi", ""));
            let l = label(&format!("Couldn't read Wi-Fi networks: {e}"), &["dim"]);
            l.set_wrap(true);
            l.set_max_width_chars(40);
            o.panel.append(&l);
            o.panel.append(&link_settings(o, "Wi-Fi settings…", crate::settings::Page::Wifi));
            return;
        }
    };
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let password_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let w = Rc::new(Wifi { o: o.clone(), list: list.clone(), password_box: password_box.clone() });

    let w2 = w.clone();
    o.panel.append(&header_s_switch("Wi-Fi", enabled, move |state| {
        background("nmcli", &["radio", "wifi", if state { "on" } else { "off" }]);
        w2.list.set_visible(state);
        if state {
            // after turning on, Wi-Fi takes a moment to find networks
            let w3 = w2.clone();
            glib::timeout_add_local_once(Duration::from_millis(2500), move || w3.load(true));
        }
    }));
    o.panel.append(&list);
    o.panel.append(&password_box);
    o.panel.append(&separator());
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let settings = link_settings(o, "Wi-Fi settings…", crate::settings::Page::Wifi);
    settings.set_hexpand(true);
    bottom.append(&settings);
    let refresh = gtk::Button::with_label("\u{f2f1}  Refresh");
    refresh.add_css_class("link");
    let w2 = w.clone();
    refresh.connect_clicked(move |_| w2.load(true));
    bottom.append(&refresh);
    o.panel.append(&bottom);

    list.set_visible(enabled);
    // networks from the last scan show at once, fresh ones after a new scan
    w.load(false);
    if enabled {
        w.load(true);
    }
}

impl Wifi {
    fn load(self: &Rc<Self>, again: bool) {
        let w = self.clone();
        in_background(move || load(again), move |data| w.show(data));
    }

    fn show(self: &Rc<Self>, site: Site) {
        // the network scan takes a few seconds, the popup may have closed meanwhile
        if self.o.closed() {
            return;
        }
        while let Some(d) = self.list.first_child() {
            self.list.remove(&d);
        }
        let (site, saved) = match site {
            Ok(s) => s,
            Err(e) => {
                self.list.append(&label("Couldn't read Wi-Fi networks", &[]));
                let why = label(&e, &["dim"]);
                why.set_wrap(true);
                self.list.append(&why);
                self.o.recompute();
                return;
            }
        };
        for s in site.into_iter().take(10) {
            let ssid = s.ssid.clone();
            let right = format!(
                "{}{}{} %",
                if s.connected { "\u{f00c}  " } else { "" },
                if s.lock { "\u{f023}  " } else { "" },
                s.signal
            );
            let w = self.clone();
            let saved = saved.contains(&ssid);
            let (ssid2, s2) = (ssid.clone(), s.clone());
            self.list.append(&row("\u{f1eb}", &ssid, &right, s.connected, move || {
                w.connect(&ssid2, &s2, saved, None)
            }));
        }
        self.o.recompute();
    }

    fn connect(self: &Rc<Self>, ssid: &str, s: &Network, saved: bool, password: Option<String>) {
        if s.connected {
            return;
        }
        if s.lock && !saved && password.is_none() {
            return self.ask_on_password(ssid, s);
        }
        self.o.state(&format!("Connecting to {ssid}…"));
        let ssid_thread = ssid.to_string();
        let ssid_done = ssid.to_string();
        let o = self.o.clone();
        in_background(
            move || {
                let mut c = crate::common::cmd("nmcli");
                if saved && password.is_none() {
                    c.args(["connection", "up", "id", &ssid_thread]);
                } else {
                    c.args(["dev", "wifi", "connect", &ssid_thread]);
                    if let Some(h) = &password {
                        c.args(["password", h]);
                    }
                }
                c.output().map(|v| v.status.success()).unwrap_or(false)
            },
            move |ok| {
                if ok {
                    o.state(&format!("Connected to {ssid_done}"));
                    let o2 = o.clone();
                    glib::timeout_add_local_once(Duration::from_millis(900), move || o2.close());
                } else {
                    o.state("Couldn't connect – wrong password or the network is out of range");
                }
            },
        );
    }

    fn ask_on_password(self: &Rc<Self>, ssid: &str, s: &Network) {
        while let Some(d) = self.password_box.first_child() {
            self.password_box.remove(&d);
        }
        self.o.keep_open.set(true);
        self.password_box.append(&label(&format!("Password for {ssid}"), &["dim"]));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let field = gtk::Entry::new();
        field.set_visibility(false);
        field.set_placeholder_text(Some("Password"));
        field.set_hexpand(true);
        let button = gtk::Button::with_label("Connect");
        button.add_css_class("enabled");
        row.append(&field);
        row.append(&button);
        self.password_box.append(&row);
        let send = {
            let (w, ssid, s, field) = (self.clone(), ssid.to_string(), s.clone(), field.clone());
            move || w.connect(&ssid, &s, false, Some(field.text().to_string()))
        };
        let o2 = send.clone();
        field.connect_activate(move |_| o2());
        button.connect_clicked(move |_| send());
        field.grab_focus();
        self.o.recompute();
    }
}

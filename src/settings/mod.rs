//! The Settings app (`apogee settings [page]`): one window for settings that otherwise
//! need a terminal. Design: docs/settings-design.md.
//!
//! A normal window (move, maximize, minimize), search and pages on the left, content on the
//! right. A page is built every time it's switched to (shows the fresh state); data loads
//! in the background. Changes apply at once, a short toast shows at the bottom. The whole window
//! is destroyed on close (the daemon doesn't keep anything extra in the background).

mod updates;
mod apps;
mod bluetooth;
mod time;
mod display;
mod sway_conf;
mod power;
mod network;
mod about;
mod windows;
mod notifications;
mod panel_dock;
mod ui;
mod storage;
mod user;
mod input;
mod appearance;
mod wifi;
mod wifi_details;
mod shortcuts;
mod sound;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

/// The Settings pages. Inside Apogee they are named by this type (a typo doesn't compile);
/// the text ids are only for the command line (`apogee settings wifi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Wifi,
    Network,
    Bluetooth,
    Sound,
    Display,
    Input,
    Power,
    Appearance,
    PanelDock,
    Windows,
    Notifications,
    Shortcuts,
    Apps,
    Time,
    User,
    Storage,
    Updates,
    About,
}

impl Page {
    pub fn id(self) -> &'static str {
        match self {
            Page::Wifi => "wifi",
            Page::Network => "network",
            Page::Bluetooth => "bluetooth",
            Page::Sound => "sound",
            Page::Display => "display",
            Page::Input => "input",
            Page::Power => "power",
            Page::Appearance => "appearance",
            Page::PanelDock => "panel_dock",
            Page::Windows => "windows",
            Page::Notifications => "notifications",
            Page::Shortcuts => "shortcuts",
            Page::Apps => "apps",
            Page::Time => "time",
            Page::User => "user",
            Page::Storage => "storage",
            Page::Updates => "updates",
            Page::About => "about",
        }
    }

    pub fn from_id(id: &str) -> Option<Page> {
        PAGES.iter().map(|p| p.0).find(|p| p.id() == id)
    }
}

/// page, name, icon (Font Awesome), search words
const PAGES: &[(Page, &str, &str, &str)] = &[
    (Page::Wifi, "Wi-Fi", "\u{f1eb}", "wifi wi-fi wireless network internet password hidden airplane sit heslo"),
    (Page::Network, "Network", "\u{f6ff}", "network wired ethernet cable vpn wireguard openvpn hotspot share internet airplane flight sit kabel letadlo"),
    (Page::Bluetooth, "Bluetooth", "\u{f293}", "bluetooth headphones headset speaker mouse keyboard pair devices sluchatka"),
    (Page::Sound, "Sound", "\u{f028}", "sound audio volume speakers headphones microphone output input apps mute zvuk hlasitost mikrofon"),
    (Page::Display, "Display", "\u{f108}", "display screen brightness night light warm scale size resolution jas displej obrazovka nocni"),
    (Page::Input, "Keyboard & Touchpad", "\u{f11c}", "keyboard touchpad mouse layout czech english language typing repeat numlock tap click drag scroll natural speed pointer gestures klavesnice mys"),
    (Page::Power, "Power & Battery", "\u{f240}", "power battery saver balanced performance health conservation charge charging screen lock dim idle sleep blank baterie napajeni zamknout"),
    (Page::Appearance, "Appearance", "\u{f53f}", "appearance wallpaper background colors theme text size font buttons tapeta pozadi barvy vzhled pismo"),
    (Page::PanelDock, "Panel & Dock", "\u{f2d0}", "panel bar top clock date seconds 12-hour modules weather dock pinned apps hide autohide lista hodiny"),
    (Page::Windows, "Windows & Workspaces", "\u{f2d2}", "windows workspaces tiling floating gaps focus snap maximize okna plochy dlazdice"),
    (Page::Notifications, "Notifications", "\u{f0f3}", "notifications do not disturb dnd quiet night mute apps oznameni nerusit"),
    (Page::Shortcuts, "Shortcuts", "\u{f0e7}", "shortcuts keys keyboard hotkeys gestures zkratky klavesy"),
    (Page::Apps, "Apps", "\u{f00a}", "apps default browser video music pictures pdf email startup autostart login aplikace vychozi"),
    (Page::Time, "Date & Time", "\u{f017}", "date time timezone zone clock ntp automatic region formats language datum cas"),
    (Page::User, "Users", "\u{f007}", "users account user name picture photo avatar password login uzivatel heslo ucet"),
    (Page::Storage, "Storage", "\u{f0a0}", "storage disk space free clean trash cache flatpak downloads uloziste misto"),
    (Page::Updates, "Updates", "\u{f019}", "updates upgrade dnf flatpak firmware bios fwupd sway rebuild aktualizace"),
    (Page::About, "About", "\u{f05a}", "about computer system hardware processor memory ram disk storage graphics nvidia version backup restore fedora sway"),
];

/// group headings in the sidebar: (first page of the group, heading)
const GROUPS: &[(Page, &str)] = &[(Page::Wifi, "Connections"), (Page::Sound, "Device"), (Page::Appearance, "Personalization"), (Page::Apps, "System")];

pub struct Settings {
    pub window: gtk::Window,
    content: gtk::ScrolledWindow,
    list: gtk::ListBox,
    search: gtk::SearchEntry,
    toast: gtk::Revealer,
    toast_text: gtk::Label,
    toast_timer: RefCell<Option<glib::SourceId>>,
    active: Cell<Option<Page>>,
}

thread_local! {
    static SETTINGS: RefCell<Option<Rc<Settings>>> = const { RefCell::new(None) };
}

/// Opens the window (or brings it to the front) on the given page (empty = the last one opened).
pub fn open(page: &str) {
    let n = SETTINGS.with(|n| n.borrow().clone()).unwrap_or_else(create);
    if page == "eduroam" {
        n.show(Page::Wifi);
        wifi_details::enterprise("");
        n.window.present();
        return;
    }
    if let Some(network) = page.strip_prefix("wifi:") {
        n.show(Page::Wifi);
        wifi_details::details(network);
        n.window.present();
        return;
    }
    // unknown or empty: the page open last
    let page = Page::from_id(page).or(n.active.get()).unwrap_or(Page::Wifi);
    n.show(page);
    n.window.present();
}

/// Opens the window on a page (from a popup link, the bar…).
pub fn open_page(page: Page) {
    open(page.id());
}

fn create() -> Rc<Settings> {
    crate::style::apply();
    // Sway and the dock recognise the app by this (apogee-settings.desktop: Settings, icon)
    glib::set_prgname(Some("apogee-settings"));
    let window = gtk::Window::new();
    window.set_title(Some("Settings"));
    window.set_default_size(920, 640);
    window.add_css_class("settings");

    // search and pages on the left
    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 10);
    sidebar.add_css_class("sidebar");
    sidebar.set_size_request(230, -1);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search settings"));
    search.set_search_delay(0);
    sidebar.append(&search);
    let list = gtk::ListBox::new();
    list.add_css_class("pages");
    list.set_selection_mode(gtk::SelectionMode::Single);
    for (page, name, icon, _) in PAGES {
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let i = gtk::Label::new(Some(icon));
        i.add_css_class("icon");
        i.set_width_chars(2);
        r.append(&i);
        r.append(&gtk::Label::new(Some(name)));
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&r));
        row.set_widget_name(page.id());
        list.append(&row);
    }
    // group headings (Connections, Device…), hidden while searching
    list.set_header_func(|row, _| {
        let id = row.widget_name();
        let title = GROUPS.iter().find(|s| s.0.id() == id).map(|s| s.1);
        match title {
            Some(n) if SETTINGS.with(|x| x.borrow().as_ref().is_none_or(|x| x.search.text().is_empty())) => {
                let l = gtk::Label::new(Some(n));
                l.add_css_class("group-pages");
                l.set_xalign(0.0);
                row.set_header(Some(&l));
            }
            _ => row.set_header(None::<&gtk::Widget>),
        }
    });
    let sidebar_scroll = gtk::ScrolledWindow::new();
    sidebar_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    sidebar_scroll.set_vexpand(true);
    sidebar_scroll.set_child(Some(&list));
    sidebar.append(&sidebar_scroll);

    // page content on the right
    let content = gtk::ScrolledWindow::new();
    content.set_hexpand(true);
    content.set_vexpand(true);
    content.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    content.add_css_class("content");

    let main = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    main.append(&sidebar);
    main.append(&content);

    // a short toast at the bottom centre (“Connected to …”)
    let toast_text = gtk::Label::new(None);
    toast_text.add_css_class("toast");
    let toast = gtk::Revealer::new();
    toast.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    toast.set_child(Some(&toast_text));
    toast.set_halign(gtk::Align::Center);
    toast.set_valign(gtk::Align::End);
    toast.set_margin_bottom(18);
    toast.set_can_target(false);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&main));
    overlay.add_overlay(&toast);
    window.set_child(Some(&overlay));

    let n = Rc::new(Settings {
        window: window.clone(),
        content,
        list: list.clone(),
        search: search.clone(),
        toast,
        toast_text,
        toast_timer: RefCell::new(None),
        active: Cell::new(None),
    });

    list.connect_row_selected(|_, row| {
        let Some(row) = row else { return };
        let Some(page) = Page::from_id(&row.widget_name()) else { return };
        if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
            if n.active.get() != Some(page) {
                n.show(page);
            }
        }
    });
    search.connect_search_changed(|h| {
        if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
            n.filter(&h.text());
        }
    });
    // Enter: the first page found
    search.connect_activate(|_| {
        if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
            let mut r = n.list.first_child();
            while let Some(w) = r {
                if w.is_visible() {
                    if let Some(row) = w.downcast_ref::<gtk::ListBoxRow>() {
                        n.list.select_row(Some(row));
                    }
                    break;
                }
                r = w.next_sibling();
            }
        }
    });
    // Ctrl+F search, Esc clears the search
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(|_, k, _, state| {
        let Some(n) = SETTINGS.with(|n| n.borrow().clone()) else { return glib::Propagation::Proceed };
        if k == gtk::gdk::Key::f && state.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
            n.search.grab_focus();
            return glib::Propagation::Stop;
        }
        if k == gtk::gdk::Key::Escape && !n.search.text().is_empty() {
            n.search.set_text("");
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.connect_close_request(|_| {
        // destroy the whole window, so the daemon doesn't keep the pages in memory
        if let Some(n) = SETTINGS.with(|n| n.borrow_mut().take()) {
            if let Some(id) = n.toast_timer.take() {
                id.remove();
            }
        }
        glib::idle_add_local_once(crate::common::return_memory);
        glib::Propagation::Proceed
    });

    SETTINGS.with(|x| x.replace(Some(n.clone())));
    n
}

/// The window is open (pages check this before showing data loaded in the background).
pub fn is_open() -> bool {
    SETTINGS.with(|n| n.borrow().is_some())
}

/// A short toast at the bottom of the window.
pub fn notify(text: &str) {
    let Some(n) = SETTINGS.with(|n| n.borrow().clone()) else { return };
    n.toast_text.set_text(text);
    n.toast.set_reveal_child(true);
    if let Some(id) = n.toast_timer.take() {
        id.remove();
    }
    let id = glib::timeout_add_local_once(Duration::from_millis(3200), || {
        if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
            n.toast_timer.replace(None);
            n.toast.set_reveal_child(false);
        }
    });
    n.toast_timer.replace(Some(id));
}

/// Rebuilds the active page (after a change that takes effect a bit later).
/// Runs a command in the background (nmcli, timedatectl, gio…), then a toast and a rebuild of `page`.
/// The toast says `done`, or `failed`; with `with_reason` also the first line of the command's error
/// (nmcli says why, e.g. “Secrets were required, but not provided”).
pub fn run(page: Page, program: &'static str, args: Vec<String>, done: &'static str, failed: &'static str, with_reason: bool) {
    crate::common::in_background(
        move || {
            crate::common::cmd(program)
                .args(&args)
                .output()
                .map(|v| (v.status.success(), String::from_utf8_lossy(&v.stderr).lines().next().unwrap_or("").trim_start_matches("Error: ").to_string()))
                .unwrap_or_else(|e| (false, e.to_string()))
        },
        move |(ok, reason)| {
            notify(&match (ok, with_reason && !reason.is_empty()) {
                (true, _) => done.to_string(),
                (false, true) => format!("{failed}: {reason}"),
                (false, false) => failed.to_string(),
            });
            refresh(page);
        },
    );
}

pub fn refresh(page: Page) {
    if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
        if n.active.get() == Some(page) {
            n.show(page);
        }
    }
}

impl Settings {
    fn show(&self, page: Page) {
        self.active.set(Some(page));
        // select in the list (without rebuilding again through connect_row_selected)
        let mut r = self.list.first_child();
        while let Some(w) = r {
            if w.widget_name() == page.id() {
                if let Some(row) = w.downcast_ref::<gtk::ListBoxRow>() {
                    if self.list.selected_row().as_ref() != Some(row) {
                        self.list.select_row(Some(row));
                    }
                }
            }
            r = w.next_sibling();
        }
        let content = match page {
            Page::Wifi => wifi::create(),
            Page::Network => network::create(),
            Page::Bluetooth => bluetooth::create(),
            Page::Sound => sound::create(),
            Page::Display => display::create(),
            Page::Input => input::create(),
            Page::Power => power::create(),
            Page::Appearance => appearance::create(),
            Page::PanelDock => panel_dock::create(),
            Page::Windows => windows::create(),
            Page::Notifications => notifications::create(),
            Page::Shortcuts => shortcuts::create(),
            Page::Apps => apps::create(),
            Page::Time => time::create(),
            Page::User => user::create(),
            Page::Storage => storage::create(),
            Page::Updates => updates::create(),
            Page::About => about::create(),
        };
        self.content.set_child(Some(&content));
        self.content.vadjustment().set_value(0.0);
    }

    fn filter(&self, text: &str) {
        let words: Vec<String> = text.split_whitespace().map(|s| crate::spotlight::without_diacritics(&s.to_lowercase())).collect();
        let mut r = self.list.first_child();
        while let Some(w) = r {
            let id = w.widget_name();
            let yes = PAGES.iter().find(|s| s.0.id() == id).is_some_and(|(_, name, _, key)| {
                let v = format!("{} {}", name.to_lowercase(), key);
                words.iter().all(|s| v.split_whitespace().any(|x| x.starts_with(s.as_str())))
            });
            w.set_visible(yes);
            r = w.next_sibling();
        }
        self.list.invalidate_headers();
    }
}

/// A subpage (e.g. network details) with a back arrow to the active page.
pub fn subpage(_back: &str, content: gtk::Widget) {
    let Some(n) = SETTINGS.with(|n| n.borrow().clone()) else { return };
    // the back arrow carries the name of the page the subpage came from (Wi-Fi, Network…)
    let back = PAGES.iter().find(|s| Some(s.0) == n.active.get()).map(|s| s.1).unwrap_or("Back");
    let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let b = gtk::Button::with_label(&format!("\u{2039}  {back}"));
    b.add_css_class("back");
    b.set_halign(gtk::Align::Start);
    b.connect_clicked(|_| {
        refresh_active();
    });
    wrapper.append(&b);
    wrapper.append(&content);
    n.content.set_child(Some(&wrapper));
    n.content.vadjustment().set_value(0.0);
}

/// The settings window (parent for dialogs).
pub fn window() -> Option<gtk::Window> {
    SETTINGS.with(|n| n.borrow().as_ref().map(|n| n.window.clone()))
}

/// Apps after login (Settings → Apps), called by the daemon at start.
pub fn start_after_login() {
    apps::start_after_login();
}

/// Rebuilds the page that is open right now (back to it from a subpage).
pub fn refresh_active() {
    if let Some(n) = SETTINGS.with(|n| n.borrow().clone()) {
        if let Some(page) = n.active.get() {
            n.show(page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, PAGES};

    #[test]
    fn every_page_has_an_id() {
        assert_eq!(PAGES.len(), 18);
        for (p, ..) in PAGES {
            assert_eq!(Page::from_id(p.id()), Some(*p));
        }
        assert_eq!(Page::from_id("nastaveni"), None);
    }
}

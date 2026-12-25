//! Popups under the bar. At most one is open: the same command closes it, another replaces it.

mod updates;
pub mod battery;
mod bluetooth;
pub mod brightness;
mod calendar;
mod notifications;
mod window;
pub mod weather;
mod pomodoro;
mod player;
mod clipboard;
mod screenshot;
pub mod wallpapers;
mod power;
mod wifi;
pub mod sound;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::common::{Popup, Placement};

/// The popups under the bar. Inside Apogee they are named by this type (a typo doesn't compile);
/// the text names are only for the command line (`apogee wifi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sound,
    Brightness,
    Wifi,
    Bluetooth,
    Battery,
    Weather,
    Calendar,
    Notifications,
    Player,
    Window,
    Clipboard,
    Power,
    Screenshot,
    Recording,
    Wallpapers,
    Updates,
}

impl Kind {
    pub const ALL: [Kind; 16] = [
        Kind::Sound,
        Kind::Brightness,
        Kind::Wifi,
        Kind::Bluetooth,
        Kind::Battery,
        Kind::Weather,
        Kind::Calendar,
        Kind::Notifications,
        Kind::Player,
        Kind::Window,
        Kind::Clipboard,
        Kind::Power,
        Kind::Screenshot,
        Kind::Recording,
        Kind::Wallpapers,
        Kind::Updates,
    ];

    /// The command-line name (`apogee <name>`).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Sound => "sound",
            Kind::Brightness => "brightness",
            Kind::Wifi => "wifi",
            Kind::Bluetooth => "bluetooth",
            Kind::Battery => "battery",
            Kind::Weather => "weather",
            Kind::Calendar => "calendar",
            Kind::Notifications => "notifications",
            Kind::Player => "player",
            Kind::Window => "window",
            Kind::Clipboard => "clipboard",
            Kind::Power => "power",
            Kind::Screenshot => "screenshot",
            Kind::Recording => "recording",
            Kind::Wallpapers => "wallpapers",
            Kind::Updates => "updates",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// Where it opens and how wide it is.
    fn placement(self) -> (Placement, i32) {
        match self {
            Kind::Window => (Placement::Center, 380),
            Kind::Clipboard => (Placement::Center, 560),
            Kind::Power => (Placement::Center, 260),
            Kind::Calendar | Kind::Player => (Placement::Middle, 360),
            Kind::Weather | Kind::Notifications | Kind::Wallpapers | Kind::Updates => (Placement::Right, 400),
            Kind::Sound | Kind::Brightness | Kind::Wifi | Kind::Bluetooth | Kind::Battery | Kind::Screenshot | Kind::Recording => (Placement::Right, 360),
        }
    }
}

thread_local! {
    static OPEN: RefCell<Option<(Kind, u64, Rc<Popup>)>> = const { RefCell::new(None) };
    static COUNTER: Cell<u64> = const { Cell::new(0) };
}

/// What runs in the background from the daemon start: bar modules (bell, weather, music, microphone,
/// updates, recording, pomodoro) and battery watching.
pub fn start_on_background() {
    crate::music::start();
    crate::microphone::watch();
    crate::updates::watch();
    crate::recording::start_panel();
    crate::pomodoro::start_panel();
    notifications::refresh_bell();
    weather::watch();
    battery::watch();
}

/// A command from the client that isn't the window switcher.
pub fn command(kind: &str, argument: &str) {
    match kind {
        "notifications-changed" => refresh_bell(),
        "dnd" => set_dnd(match argument {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        }),
        "weather-refresh" => weather::refresh(),
        "music" => crate::music::control(argument),
        // Print Screen: screenshot right away, without a popup
        "screenshot-now" => crate::recording::screenshot(argument, 0, false),
        "recording-stop" => crate::recording::stop(),
        // volume and brightness keys
        "osd" if argument.starts_with("vol") => crate::osd::volume(argument),
        "osd" => crate::osd::brightness(argument),
        // maximizing is done by the patched Sway; Super+↑/↓ call its commands directly
        // `apogee maximize restore` un-maximizes (“refresh” is the old, mistranslated name)
        "maximize" => crate::sway::command(if matches!(argument, "restore" | "refresh") { "maximize disable" } else { "maximize enable" }),
        "tiling" => crate::sway::toggle_tiling(),
        "dock" => crate::dock::toggle(),
        // the Settings app: `apogee settings [page]`
        "settings" => crate::settings::open(argument),
        "launcher" => crate::launcher::toggle(),
        "spotlight" => crate::spotlight::toggle(argument),
        // set-wallpaper: new colours right away, for the dock too
        "style" => crate::style::apply(),
        "record" => {
            let (mode, sound) = argument.split_once(' ').unwrap_or((argument, "off"));
            crate::recording::record(mode, sound)
        }
        "check-updates" => crate::updates::check(|_| {}),
        "install-updates" => crate::updates::install(),
        _ => match Kind::from_name(kind) {
            Some(k) => toggle(k),
            None => crate::common::log(&format!("unknown command “{kind}”")),
        },
    }
}

/// Opens the popup, or closes it when it is the one open (another open one is replaced).
pub fn toggle(kind: Kind) {
    if let Some((old, _, popup)) = OPEN.with(|o| o.borrow_mut().take()) {
        popup.close();
        if old == kind {
            return;
        }
    }
    let (placement, width) = kind.placement();
    let id = COUNTER.with(|p| {
        p.set(p.get() + 1);
        p.get()
    });
    // forget it after closing (Esc, mouse leaving…), but only if it is still the same popup
    let o = Popup::new(placement, width, move || {
        OPEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.as_ref().is_some_and(|(_, i, _)| *i == id) {
                *o = None;
            }
        })
    });
    match kind {
        Kind::Sound => sound::fill(&o),
        Kind::Brightness => brightness::fill(&o),
        Kind::Wifi => wifi::fill(&o),
        Kind::Bluetooth => bluetooth::fill(&o),
        Kind::Battery => battery::fill(&o),
        Kind::Weather => weather::fill(&o),
        Kind::Calendar => calendar::fill(&o),
        Kind::Notifications => notifications::fill(&o),
        Kind::Player => player::fill(&o),
        Kind::Window => window::fill(&o),
        Kind::Clipboard => clipboard::fill(&o),
        Kind::Power => power::fill(&o),
        Kind::Screenshot => screenshot::fill(&o, false),
        Kind::Recording => screenshot::fill(&o, true),
        Kind::Wallpapers => wallpapers::fill(&o),
        Kind::Updates => updates::fill(&o),
    }
    o.show();
    OPEN.with(|x| x.replace(Some((kind, id, o))));
}

/// Do Not Disturb: Some(on/off), None = toggle.
pub fn set_dnd(enable: Option<bool>) {
    notifications::set_dnd(enable);
}

/// The bell in the bar after the notifications changed.
pub fn refresh_bell() {
    notifications::refresh_bell();
}

/// Closes the open popup (e.g. before a screenshot).
pub fn close() {
    if let Some((_, _, popup)) = OPEN.with(|o| o.borrow_mut().take()) {
        popup.close();
    }
}

#[cfg(test)]
mod tests {
    use super::Kind;

    #[test]
    fn every_popup_has_a_command_line_name() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_name(k.name()), Some(k));
        }
        assert_eq!(Kind::from_name("zvuk"), None, "the old Czech names are gone");
        // the names `apogee <popup>` documents in client.rs
        for name in ["sound", "brightness", "wifi", "bluetooth", "battery", "weather", "calendar", "notifications", "player", "screenshot", "recording", "wallpapers", "updates", "window", "clipboard", "power"] {
            assert!(Kind::from_name(name).is_some(), "{name}");
        }
    }
}

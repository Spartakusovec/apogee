//! The “System update” window: installs the updates found by updates.rs without a terminal.
//!
//! System packages go through `pkexec dnf upgrade` (lxpolkit asks for the password in its normal
//! dialog), then `flatpak update`. The window shows the current step, a progress bar and the last
//! output line; the whole log is under “Details”. Closing the window while dnf runs only hides it
//! (dnf runs as root and can't be stopped from here); a notification says when it's done.

use std::cell::{Cell, RefCell};
use std::io::Read;
use std::process::{Command, Stdio};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use serde_json::Value;

use crate::common::*;

/// Messages from the worker thread to the window.
enum Msg {
    /// a new step: title, subtitle
    Step(&'static str, String),
    /// an output line (also parsed for “n/m” progress)
    Line(String),
    /// all done: (ok, cancelled, restart recommended)
    Done(bool, bool, bool),
}

struct Updater {
    window: gtk::Window,
    icon: gtk::Label,
    title: gtk::Label,
    subtitle: gtk::Label,
    progress: gtk::ProgressBar,
    last_line: gtk::Label,
    log: gtk::TextBuffer,
    log_view: gtk::TextView,
    close: gtk::Button,
    restart: gtk::Button,
    running: Cell<bool>,
    pulse: RefCell<Option<glib::SourceId>>,
}

thread_local! {
    static UPDATER: RefCell<Option<Rc<Updater>>> = const { RefCell::new(None) };
}

/// Opens the window and starts the update (or just shows the window if one is already running).
pub fn open() {
    if let Some(u) = UPDATER.with(|u| u.borrow().clone()) {
        u.window.present();
        return;
    }
    let v = crate::updates::load();
    let names = |k: &str| -> Vec<String> { v[k].as_array().into_iter().flatten().filter_map(|p| p[0].as_str().map(String::from)).collect() };
    let (dnf, flatpak) = (names("dnf"), names("flatpak"));
    let u = create(&dnf, &flatpak);
    UPDATER.with(|x| x.replace(Some(u.clone())));
    u.window.present();
    start(&u, dnf, flatpak);
}

fn create(dnf: &[String], flatpak: &[String]) -> Rc<Updater> {
    crate::style::apply();
    // Sway floats it by this app_id (sway.rs, ALWAYS_FLOATING)
    glib::set_prgname(Some("apogee-updates"));
    let window = gtk::Window::new();
    window.set_title(Some("System update"));
    window.set_default_size(560, -1);
    window.set_resizable(false);
    window.add_css_class("settings");
    window.add_css_class("updater");

    let main = gtk::Box::new(gtk::Orientation::Vertical, 16);
    main.add_css_class("updater-body");

    // header: round icon, title, what is being updated
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let icon = gtk::Label::new(Some("\u{f019}"));
    icon.add_css_class("updater-icon");
    icon.set_valign(gtk::Align::Center);
    header.append(&icon);
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 4);
    texts.set_valign(gtk::Align::Center);
    let title = label("Getting ready…", &["updater-title"]);
    let subtitle = label(&summary(dnf.len(), flatpak.len()), &["description"]);
    subtitle.set_wrap(true);
    texts.append(&title);
    texts.append(&subtitle);
    header.append(&texts);
    main.append(&header);

    // progress and the last line of output
    let progress = gtk::ProgressBar::new();
    progress.set_pulse_step(0.08);
    main.append(&progress);
    let last_line = label("", &["description", "updater-line"]);
    last_line.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    last_line.set_single_line_mode(true);
    last_line.set_visible(false);
    main.append(&last_line);

    // the whole log, hidden until asked for
    let log = gtk::TextBuffer::new(None);
    let log_view = gtk::TextView::with_buffer(&log);
    log_view.set_editable(false);
    log_view.set_cursor_visible(false);
    log_view.set_monospace(true);
    log_view.set_wrap_mode(gtk::WrapMode::WordChar);
    log_view.add_css_class("updater-log");
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_min_content_height(220);
    scroll.set_child(Some(&log_view));
    let details = gtk::Expander::new(Some("Details"));
    details.add_css_class("updater-details");
    details.set_child(Some(&scroll));
    main.append(&details);

    // buttons
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    buttons.set_halign(gtk::Align::End);
    let restart = gtk::Button::with_label("Restart now");
    restart.add_css_class("secondary");
    restart.set_visible(false);
    restart.connect_clicked(|_| background("systemctl", &["reboot"]));
    let close = gtk::Button::with_label("Hide");
    close.add_css_class("secondary");
    let w = window.clone();
    close.connect_clicked(move |_| w.close());
    buttons.append(&restart);
    buttons.append(&close);
    main.append(&buttons);

    window.set_child(Some(&main));

    let u = Rc::new(Updater {
        window: window.clone(),
        icon,
        title,
        subtitle,
        progress,
        last_line,
        log,
        log_view,
        close,
        restart,
        running: Cell::new(true),
        pulse: RefCell::new(None),
    });

    // Escape closes (hides while running)
    let keys = gtk::EventControllerKey::new();
    let w = window.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            w.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    window.connect_close_request(|w| {
        let running = UPDATER.with(|u| u.borrow().as_ref().is_some_and(|u| u.running.get()));
        if running {
            // keep working in the background, a notification comes at the end
            w.set_visible(false);
            return glib::Propagation::Stop;
        }
        if let Some(u) = UPDATER.with(|u| u.borrow_mut().take()) {
            if let Some(id) = u.pulse.take() {
                id.remove();
            }
        }
        glib::idle_add_local_once(return_memory);
        glib::Propagation::Proceed
    });
    u
}

fn summary(dnf: usize, flatpak: usize) -> String {
    match (dnf, flatpak) {
        (0, 0) => "Looking for anything new in the system and Flatpak".into(),
        (d, 0) => format!("{d} system packages"),
        (0, f) => format!("{f} Flatpak apps and runtimes"),
        (d, f) => format!("{d} system packages and {f} Flatpak apps and runtimes"),
    }
}

/// Starts the worker thread and shows what it reports.
fn start(u: &Rc<Updater>, dnf: Vec<String>, flatpak: Vec<String>) {
    // nothing known (not checked yet / stale) → run both, they finish quickly when there's nothing
    let run_dnf = !dnf.is_empty() || flatpak.is_empty();
    let run_flatpak = !flatpak.is_empty() || dnf.is_empty();
    // packages whose update needs a restart to take effect
    let restart = dnf.iter().any(|n| {
        n.starts_with("kernel") || ["glibc", "systemd", "dbus-broker", "sway", "mesa-dri-drivers", "linux-firmware"].contains(&n.as_str())
    });

    let (tx, rx) = async_channel::unbounded::<Msg>();
    std::thread::spawn(move || {
        let mut ok = true;
        let mut cancelled = false;
        if run_dnf {
            let _ = tx.send_blocking(Msg::Step("Waiting for your password…", "System packages need administrator rights".into()));
            let code = run(&tx, "exec pkexec dnf upgrade -y --refresh 2>&1", true);
            match code {
                0 => {}
                // pkexec: 126 = the password dialog was dismissed, 127 = not authorised
                126 | 127 => {
                    cancelled = true;
                    ok = false;
                }
                _ => ok = false,
            }
        }
        if run_flatpak && !cancelled {
            let _ = tx.send_blocking(Msg::Step("Updating apps…", "Flatpak apps and runtimes".into()));
            if run(&tx, "exec flatpak update -y --noninteractive 2>&1", false) != 0 {
                ok = false;
            }
        }
        let _ = tx.send_blocking(Msg::Done(ok, cancelled, restart && run_dnf && !cancelled));
    });

    // pulse until there's a real n/m progress
    u.set_pulsing(true);

    let weak = Rc::downgrade(u);
    glib::spawn_future_local(async move {
        while let Ok(msg) = rx.recv().await {
            let Some(u) = weak.upgrade() else {
                // window destroyed: keep draining so the worker finishes; report the end
                if let Msg::Done(ok, cancelled, _) = msg {
                    finished_hidden(ok, cancelled);
                }
                continue;
            };
            match msg {
                Msg::Step(title, subtitle) => {
                    u.title.set_text(title);
                    u.subtitle.set_text(&subtitle);
                    u.last_line.set_visible(false);
                    u.set_pulsing(true);
                }
                Msg::Line(line) => u.line(&line),
                Msg::Done(ok, cancelled, restart) => u.finish(ok, cancelled, restart),
            }
        }
    });
}

/// Runs a shell command, sends its output line by line (both \n and \r end a line),
/// returns the exit code. `system`: the first line means the password was accepted.
fn run(tx: &async_channel::Sender<Msg>, script: &str, system: bool) -> i32 {
    let child = Command::new("sh").args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else {
        let _ = tx.send_blocking(Msg::Line(format!("Could not start: {script}")));
        return 1;
    };
    let mut first = system;
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 4096];
        let mut line = Vec::new();
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if b == b'\n' || b == b'\r' {
                    let text = String::from_utf8_lossy(&line).trim_end().to_string();
                    line.clear();
                    if text.trim().is_empty() {
                        continue;
                    }
                    if first {
                        first = false;
                        let _ = tx.send_blocking(Msg::Step("Updating the system…", "Downloading and installing system packages".into()));
                    }
                    let _ = tx.send_blocking(Msg::Line(text));
                } else {
                    line.push(b);
                }
            }
        }
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

/// “[ 12/120]” or “12/120” at the start of a line → (12, 120)
fn fraction(line: &str) -> Option<(u32, u32)> {
    let t = line.trim_start().trim_start_matches('[').trim_start();
    let token = t.split(|c: char| c == ']' || c.is_whitespace()).next()?;
    let (a, b) = token.split_once('/')?;
    let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (b > 0 && a <= b).then_some((a, b))
}

impl Updater {
    fn set_pulsing(&self, on: bool) {
        if on && self.pulse.borrow().is_none() {
            let p = self.progress.clone();
            *self.pulse.borrow_mut() = Some(glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
                p.pulse();
                glib::ControlFlow::Continue
            }));
        } else if !on {
            if let Some(id) = self.pulse.take() {
                id.remove();
            }
        }
    }

    fn line(&self, line: &str) {
        let mut end = self.log.end_iter();
        self.log.insert(&mut end, &format!("{line}\n"));
        let mark = self.log.create_mark(None, &self.log.end_iter(), false);
        self.log_view.scroll_mark_onscreen(&mark);
        self.log.delete_mark(&mark);
        self.last_line.set_text(line.trim());
        self.last_line.set_visible(true);
        if let Some((a, b)) = fraction(line) {
            self.set_pulsing(false);
            self.progress.set_fraction(a as f64 / b as f64);
        }
    }

    fn finish(&self, ok: bool, cancelled: bool, restart: bool) {
        self.running.set(false);
        self.set_pulsing(false);
        self.icon.remove_css_class("updater-icon");
        let (icon, class, title, subtitle) = if cancelled {
            ("\u{f05e}", "updater-icon-warn", "Update cancelled", "Nothing was changed. The password is needed to update the system.")
        } else if !ok {
            ("\u{f071}", "updater-icon-error", "Update didn't finish", "Something went wrong. Open Details to see why.")
        } else if restart {
            ("\u{f00c}", "updater-icon-ok", "Updated", "Restart the computer to start using the new system parts.")
        } else {
            ("\u{f00c}", "updater-icon-ok", "Everything is up to date", "All updates are installed.")
        };
        self.icon.set_text(icon);
        self.icon.add_css_class(class);
        self.title.set_text(title);
        self.subtitle.set_text(subtitle);
        self.progress.set_fraction(if ok { 1.0 } else { 0.0 });
        self.progress.set_visible(ok);
        self.last_line.set_visible(false);
        self.close.set_label("Close");
        self.close.remove_css_class("secondary");
        self.close.add_css_class("main");
        self.restart.set_visible(ok && restart);
        if !self.window.is_visible() {
            // hidden: tell with a notification and drop the window
            notify(ok, cancelled, restart);
            UPDATER.with(|u| u.borrow_mut().take());
            self.window.destroy();
            glib::idle_add_local_once(return_memory);
        }
        // the bar's count
        crate::updates::check(|_: Value| {});
    }
}

fn finished_hidden(ok: bool, cancelled: bool) {
    notify(ok, cancelled, false);
    crate::updates::check(|_: Value| {});
}

fn notify(ok: bool, cancelled: bool, restart: bool) {
    let (title, body) = if cancelled {
        ("Update cancelled", "Nothing was changed.")
    } else if !ok {
        ("Update didn't finish", "Open Updates in the bar to try again.")
    } else if restart {
        ("System updated", "Restart to start using the new system parts.")
    } else {
        ("System updated", "Everything is up to date.")
    };
    background("notify-send", &["-i", "system-software-update", title, body]);
}

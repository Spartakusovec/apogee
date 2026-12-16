//! Updates: every 6 hours, checks what's new in dnf and Flatpak (in the background, at low
//! priority). The bar shows an icon with the count only when there is something; click = popup with the list.
//! The result is remembered in ~/.cache/apogee/updates.json; a daemon restart doesn't check again.

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gtk::glib;
use serde_json::{json, Value};

use crate::panel::publish;
use crate::common::*;

const INTERVAL: u64 = 6 * 3600;

thread_local! {
    static CHECKING: Cell<bool> = const { Cell::new(false) };
}

fn file() -> PathBuf {
    home().join(".cache/apogee/updates.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The last result: {"time": …, "dnf": [[name, version]…], "flatpak": [[name, version]…]}
pub fn load() -> Value {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

pub fn checking() -> bool {
    CHECKING.with(|k| k.get())
}

fn count(v: &Value) -> usize {
    v["dnf"].as_array().map_or(0, |a| a.len()) + v["flatpak"].as_array().map_or(0, |a| a.len())
}

fn to_panel(v: &Value) {
    let n = count(v);
    publish("updates", if n > 0 { json!({"text": format!("\u{f019}  {n}"), "class": "available"}) } else { json!({"text": ""}) });
}

/// `dnf check-update -q` → [name, version]; lines “name.arch  version  repository”.
/// The “Obsoleting packages” section that may follow repeats packages, so reading stops there.
pub fn parse_dnf(out: &str) -> Vec<Value> {
    out.lines()
        .take_while(|r| !r.starts_with("Obsoleting"))
        .filter_map(|r| {
            let parts: Vec<&str> = r.split_whitespace().collect();
            (parts.len() == 3 && parts[0].contains('.')).then(|| json!([parts[0].rsplit_once('.').map_or(parts[0], |(n, _)| n), parts[1]]))
        })
        .collect()
}

/// `flatpak update` answered with “n” → [name, branch]; rows like
/// “ 1.\t   \torg.freedesktop.Platform.GL.default\t25.08\tu\tflathub\t< 147.8 MB”.
/// (`flatpak remote-ls --updates` would also list runtime branches flatpak update doesn't update.)
pub fn parse_flatpak(out: &str) -> Vec<Value> {
    out.lines()
        .filter_map(|r| {
            let parts: Vec<&str> = r.split_whitespace().collect();
            parts.first()?.strip_suffix('.')?.parse::<u32>().ok()?;
            let i = parts.iter().skip(1).position(|c| c.contains('.'))? + 1;
            Some(json!([flatpak_name(parts[i]), parts.get(i + 1).copied().unwrap_or("")]))
        })
        .collect()
}

/// A readable name from a Flatpak id: an app by its last part (org.videolan.VLC → VLC), but runtimes
/// and their extensions whole without “org.” (org.freedesktop.Platform.GL.default →
/// freedesktop.Platform.GL.default: the last part alone would be just “default”), and
/// translations / debug info with their app (org.mozilla.firefox.Locale → firefox (Locale)).
pub fn flatpak_name(id: &str) -> String {
    let parts: Vec<&str> = id.split('.').collect();
    if parts.iter().any(|p| matches!(*p, "Platform" | "Sdk" | "BaseApp")) {
        return parts[1.min(parts.len() - 1)..].join(".");
    }
    match parts.as_slice() {
        [.., app, extra @ ("Locale" | "Debug" | "Sources")] => format!("{app} ({extra})"),
        [.., last] => last.to_string(),
        [] => id.to_string(),
    }
}

/// dnf check-update's result: its exit code says it (0 nothing, 100 updates, anything else an error –
/// e.g. no internet; its output is then empty and would look like “up to date”).
fn dnf_result(code: Option<i32>, stdout: &str, stderr: &str) -> Result<Vec<Value>, String> {
    match code {
        Some(0) | Some(100) => Ok(parse_dnf(stdout)),
        _ => Err(first_error(stderr).unwrap_or_else(|| "dnf couldn't check for updates".into())),
    }
}

/// flatpak update (answered “n”) exits with 1 either way, so its errors are told by stderr.
fn flatpak_result(stdout: &str, stderr: &str) -> Result<Vec<Value>, String> {
    match first_error(stderr) {
        Some(e) => Err(e),
        None => Ok(parse_flatpak(stdout)),
    }
}

/// The first “error:” / “Error:” line, without the prefix.
fn first_error(stderr: &str) -> Option<String> {
    stderr.lines().find_map(|l| l.trim().strip_prefix("error:").or_else(|| l.trim().strip_prefix("Error:")).map(|e| e.trim().to_string()))
}

/// Finds the updates (slow: downloads the package lists, call outside GTK).
fn detect() -> Value {
    use std::io::Write;
    use std::process::Stdio;
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let dnf = crate::common::cmd("nice")
        .args(["-n", "19", "dnf", "check-update", "-q"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())
        .and_then(|o| dnf_result(o.status.code(), &text(&o.stdout), &text(&o.stderr)));
    // flatpak update asks before doing anything: answer “n”, read the list
    let flatpak = crate::common::cmd("nice")
        .args(["-n", "19", "flatpak", "update"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut p| {
            if let Some(mut input) = p.stdin.take() {
                let _ = input.write_all(b"n\n");
            }
            p.wait_with_output()
        })
        .map_err(|e| e.to_string())
        .and_then(|o| flatpak_result(&text(&o.stdout), &text(&o.stderr)));
    let errors: Vec<String> = [("System", &dnf), ("Flatpak", &flatpak)].iter().filter_map(|(what, r)| r.as_ref().err().map(|e| format!("{what}: {e}"))).collect();
    json!({
        "time": now(),
        "dnf": dnf.unwrap_or_default(),
        "flatpak": flatpak.unwrap_or_default(),
        // shown instead of “up to date” when a check failed
        "error": errors.join("\n"),
    })
}

/// Check right now (button in the popup, after installing); `done` gets the new result.
pub fn check(done: impl FnOnce(Value) + 'static) {
    if CHECKING.with(|k| k.replace(true)) {
        return;
    }
    in_background(detect, move |v| {
        CHECKING.with(|k| k.set(false));
        if let Err(e) = crate::common::write_atomic(&file(), &v.to_string()) {
            crate::common::log(&format!("can't save {}: {e}", file().display()));
        }
        to_panel(&v);
        done(v);
    });
}

pub fn watch() {
    to_panel(&load());
    // check by the real time (also after waking from sleep), the first time only after 5 minutes,
    // so the login isn't slowed down
    glib::timeout_add_seconds_local(300, || {
        if now().saturating_sub(load()["time"].as_u64().unwrap_or(0)) >= INTERVAL {
            check(|_| {});
        }
        glib::ControlFlow::Continue
    });
}

/// Opens the “System update” window (updater.rs), which installs everything and checks again at the end.
pub fn install() {
    crate::updater::open();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dnf() {
        let v = parse_dnf(include_str!("../tests/fixtures/dnf-check-update.txt"));
        assert_eq!(v, vec![json!(["firefox", "146.0-1.fc44"]), json!(["kernel-core", "6.18.2-200.fc44"]), json!(["grub2-tools-efi", "1:2.12-30.fc44"])]);
        assert!(parse_dnf("").is_empty(), "nothing to update");
    }

    #[test]
    fn flatpak() {
        let v = parse_flatpak(include_str!("../tests/fixtures/flatpak-update.txt"));
        let names: Vec<&str> = v.iter().filter_map(|x| x[0].as_str()).collect();
        assert_eq!(
            names,
            [
                "freedesktop.Platform.GL.default",
                "freedesktop.Platform.GL.default",
                "freedesktop.Platform.Locale",
                "freedesktop.Platform.VAAPI.Intel",
                "freedesktop.Platform.codecs-extra",
                "freedesktop.Platform",
                "VLC",
                "firefox (Locale)",
            ]
        );
        assert_eq!(v[1][1], "25.08-extra");
        assert!(parse_flatpak("Looking for updates…\nNothing to do.\n").is_empty());
    }

    #[test]
    fn failed_checks_are_not_up_to_date() {
        assert_eq!(dnf_result(Some(100), include_str!("../tests/fixtures/dnf-check-update.txt"), "").unwrap().len(), 3);
        assert_eq!(dnf_result(Some(0), "", "").unwrap().len(), 0, "nothing to update");
        assert_eq!(
            dnf_result(Some(1), "", "Updating and loading repositories:\nError: Failed to download metadata (baseurl: \"https://…\") for repository \"updates\"\n").unwrap_err(),
            "Failed to download metadata (baseurl: \"https://…\") for repository \"updates\""
        );
        assert_eq!(dnf_result(None, "", "").unwrap_err(), "dnf couldn't check for updates", "killed");
        assert_eq!(flatpak_result("", "error: Unable to load summary from remote flathub: Could not resolve hostname\n").unwrap_err(), "Unable to load summary from remote flathub: Could not resolve hostname");
        assert_eq!(flatpak_result(include_str!("../tests/fixtures/flatpak-update.txt"), "").unwrap().len(), 8);
    }

    #[test]
    fn flatpak_names() {
        assert_eq!(flatpak_name("org.gnome.Platform"), "gnome.Platform");
        assert_eq!(flatpak_name("com.github.tchx84.Flatseal"), "Flatseal");
        assert_eq!(flatpak_name("Locale"), "Locale");
    }
}

//! Updates page: apps and system (dnf + Flatpak, the same data as the bar popup),
//! the patched Sway (sway-patch: whether the installed version has the current patch, rebuild)
//! and firmware (fwupd: devices and available updates, installed through polkit).

use gtk::prelude::*;
use serde_json::Value;

use super::ui::*;
use crate::common::{in_background, command};

/// Where the root script (sway-patch/system/) keeps the patch, itself and what it last built.
const PATCH: &str = "/usr/local/share/sway-patch/sway-window-actions.patch";
const PATCH_SCRIPT: &str = "/usr/local/libexec/sway-patch";
const PATCH_STATE: &str = "/var/lib/sway-patch/state";

fn when(time: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    ago(time, now)
}

/// “5 minutes ago”; time 0 = never checked.
fn ago(time: u64, now: u64) -> String {
    if time == 0 {
        return "never".into();
    }
    match now.saturating_sub(time) {
        s if s < 120 => "just now".into(),
        s if s < 7200 => format!("{} minutes ago", s / 60),
        s if s < 172800 => format!("{} hours ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

/// fwupdmgr's JSON answer; Err with its message when it gave none (fwupd not running, no internet…).
fn fwupd_json(args: &[&str]) -> Result<Value, String> {
    let o = crate::common::cmd("fwupdmgr").args(args).output().map_err(|e| format!("fwupdmgr: {e}"))?;
    serde_json::from_slice::<Value>(&o.stdout).map_err(|_| {
        let why = String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        if why.is_empty() { "fwupd didn't answer".into() } else { why }
    })
}

#[derive(Debug, PartialEq)]
enum PatchStatus {
    /// the patch's root script isn't installed (plain Fedora Sway)
    NotInstalled,
    NotBuilt,
    /// Fedora updated Sway or the patch changed since the last build
    Outdated,
    Current,
}

/// `state`: the root script's record of its last build, “<sway version> <patch fingerprint>”;
/// `installed`: the Sway version now (rpm); `fingerprint`: the first 16 hex digits of the patch's sha256.
fn patch_status(script_installed: bool, state: &str, installed: &str, fingerprint: &str) -> PatchStatus {
    if !script_installed {
        return PatchStatus::NotInstalled;
    }
    let mut parts = state.split_whitespace();
    match (parts.next(), parts.next()) {
        (None, _) => PatchStatus::NotBuilt,
        (Some(version), Some(built)) if version == installed && built == fingerprint => PatchStatus::Current,
        _ => PatchStatus::Outdated,
    }
}

pub fn create() -> gtk::Widget {
    let s = page("Updates");

    // apps and system
    let v = crate::updates::load();
    let dnf = v["dnf"].as_array().cloned().unwrap_or_default();
    let flatpak = v["flatpak"].as_array().cloned().unwrap_or_default();
    let card = group(&s, "Apps and system", "Checked every 6 hours by itself.");
    let count = dnf.len() + flatpak.len();
    let check = button("Check now", false, || {
        super::notify("Checking for updates…");
        crate::updates::check(|_| {
            super::notify("Checked");
            super::refresh(super::Page::Updates);
        });
    });
    check.set_sensitive(!crate::updates::checking());
    let error = v["error"].as_str().unwrap_or("");
    let state = match count {
        0 if !error.is_empty() => "The last check failed".to_string(),
        0 => "Everything is up to date".to_string(),
        n => format!("{n} updates ready"),
    };
    add_row(&card, "\u{f019}", &state, &format!("Last checked {}", when(v["time"].as_u64().unwrap_or(0))), Some(check.upcast_ref()));
    if !error.is_empty() {
        add_row(&card, "\u{f071}", "Why", error, None);
    }
    if count > 0 {
        let list: Vec<String> = dnf.iter().chain(flatpak.iter()).filter_map(|x| x[0].as_str().map(String::from)).collect();
        let preview = if list.len() > 12 { format!("{} and {} more", list[..12].join(", "), list.len() - 12) } else { list.join(", ") };
        add_row(&card, "", &format!("{} system, {} Flatpak", dnf.len(), flatpak.len()), &preview, None);
        add_row(&card, "\u{f120}", "Install updates", "Opens a window that shows the progress and asks for your password", Some(button("Install", true, crate::updates::install).upcast_ref()));
    }

    // the patched Sway
    let card = group(&s, "Sway with title bar buttons", "Rebuilt by itself after every Sway update from Fedora.");
    let installed = command("rpm", &["-q", "--qf", "%{VERSION}-%{RELEASE}", "sway"]);
    let fingerprint = if std::path::Path::new(PATCH).exists() { command("sha256sum", &[PATCH]).chars().take(16).collect() } else { String::new() };
    match patch_status(std::path::Path::new(PATCH_SCRIPT).exists(), &std::fs::read_to_string(PATCH_STATE).unwrap_or_default(), &installed, &fingerprint) {
        PatchStatus::NotInstalled => {
            add_row(&card, "", "Not installed", "Optional: the title bar buttons patch, see sway-patch/ in the Apogee repository", None);
        }
        status => {
            let current = status == PatchStatus::Current;
            let description = match status {
                PatchStatus::Current => format!("Sway {installed} has the latest buttons patch"),
                PatchStatus::NotBuilt => "Not built yet".to_string(),
                _ => format!("Sway {installed} needs to be rebuilt with the latest patch"),
            };
            let build = button("Rebuild", !current, || {
                super::notify("Building Sway – takes a few minutes, a notification says when it's done");
                in_background(
                    || std::process::Command::new("pkexec").arg(PATCH_SCRIPT).output().map(|v| v.status.success()).unwrap_or(false),
                    |ok| {
                        super::notify(if ok { "Sway rebuilt – log out and back in to use it" } else { "Rebuild failed or was cancelled" });
                        super::refresh(super::Page::Updates);
                    },
                );
            });
            add_row(&card, if current { "\u{f00c}" } else { "\u{f071}" }, if current { "Up to date" } else { "Rebuild needed" }, &description, Some(build.upcast_ref()));
        }
    }

    // firmware
    let card = group(&s, "Firmware", "Updates for the BIOS, disk and other parts, from the Linux Vendor Firmware Service. Needs the charger plugged in.");
    loading(&card, "Looking for firmware updates…");
    let k2 = card.clone();
    in_background(
        || {
            let device = command("fwupdmgr", &["get-devices", "--json"]);
            (serde_json::from_str::<Value>(&device).unwrap_or_default(), fwupd_json(&["get-updates", "--json"]))
        },
        move |(device, updates)| {
            if k2.root().is_none() {
                return;
            }
            clear(&k2);
            let updates = match updates {
                Ok(u) => u,
                Err(e) => {
                    add_row(&k2, "\u{f071}", "Couldn't look for firmware updates", &e, None);
                    return;
                }
            };
            let updates = updates["Devices"].as_array().cloned().unwrap_or_default();
            for z in updates.iter() {
                let name = z["Name"].as_str().unwrap_or("Device").to_string();
                let new_version = z["Releases"][0]["Version"].as_str().unwrap_or("").to_string();
                let id = z["DeviceId"].as_str().unwrap_or("").to_string();
                let install = button("Update", false, move || {
                    super::notify("Updating firmware – keep the charger plugged in…");
                    let id = id.clone();
                    in_background(
                        move || {
                            let o = crate::common::cmd("fwupdmgr").args(["update", &id, "-y", "--no-reboot-check"]).output().map_err(|e| e.to_string())?;
                            if o.status.success() {
                                Ok(())
                            } else {
                                Err(String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string())
                            }
                        },
                        |r: Result<(), String>| {
                            super::notify(&match r {
                                Ok(()) => "Firmware updated – restart to finish".to_string(),
                                Err(e) if e.is_empty() => "Firmware update failed".to_string(),
                                Err(e) => format!("Firmware update failed: {e}"),
                            })
                        },
                    );
                });
                add_row(&k2, "\u{f2db}", &name, &format!("{} → {new_version}", z["Version"].as_str().unwrap_or("")), Some(install.upcast_ref()));
            }
            if updates.is_empty() {
                add_row(&k2, "\u{f00c}", "No firmware updates", "", None);
            }
            // updatable devices (without duplicates)
            let mut names: Vec<String> = device["Devices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["Flags"].as_array().is_some_and(|f| f.iter().any(|x| x == "updatable")))
                .filter_map(|d| Some(format!("{} {}", d["Name"].as_str()?, d["Version"].as_str().unwrap_or(""))))
                .collect();
            names.dedup();
            if !names.is_empty() {
                add_row(&k2, "", "Devices that can get updates", &names.join("\n"), None);
            }
        },
    );
    s.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patched_sway_status() {
        let state = "1.11-3.7.fc44 99c2c709af091128\n";
        assert_eq!(patch_status(true, state, "1.11-3.7.fc44", "99c2c709af091128"), PatchStatus::Current);
        assert_eq!(patch_status(true, state, "1.11-4.fc44", "99c2c709af091128"), PatchStatus::Outdated, "Fedora updated Sway");
        assert_eq!(patch_status(true, state, "1.11-3.7.fc44", "0123456789abcdef"), PatchStatus::Outdated, "the patch changed");
        assert_eq!(patch_status(true, "", "1.11-3.7.fc44", "99c2c709af091128"), PatchStatus::NotBuilt);
        assert_eq!(patch_status(false, "", "1.11-3.fc44", ""), PatchStatus::NotInstalled);
    }

    #[test]
    fn last_checked() {
        assert_eq!(ago(0, 1_800_000_000), "never");
        assert_eq!(ago(1_800_000_000, 1_800_000_000), "just now");
        assert_eq!(ago(1_800_000_000 - 600, 1_800_000_000), "10 minutes ago");
        assert_eq!(ago(1_800_000_000 - 3 * 86400, 1_800_000_000), "3 days ago");
    }
}

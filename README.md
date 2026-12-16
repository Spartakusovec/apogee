# Apogee

**A desktop shell for Sway**, written in Rust with GTK 4: top bar, dock, app grid, Spotlight-style
search, quick popups, notifications, a full Settings app and Wi-Fi password prompts. All of it
runs as **one program**.

*Apogee* is the highest point of an orbit. The shell sits on top of Sway and turns it into a
desktop that feels like GNOME or macOS, while Sway stays a normal, tiling-capable Sway underneath.

![Apogee on Sway: top bar, Settings, a window with title bar buttons, dock](docs/screenshots/desktop-dark.png)

> **Status:** personal project, built and used daily on one laptop (Lenovo Legion Y520, Fedora 44,
> Sway 1.11). It works well there; elsewhere see [Requirements and limits](#requirements-and-limits).

## What it does

| Part | What it does |
|---|---|
| **Top bar** | app name with a window menu, workspaces with app icons, clock, music, weather, tray, keyboard layout, volume, brightness, Wi-Fi, battery, updates, notifications, power |
| **Dock** | pinned and running apps; hides only when a window is in its way; minimized windows show as hollow dots |
| **App grid** and **Spotlight** (Super+Space) | apps, files (own index of the home folder), calculator, unit and currency conversion, system commands, web search |
| **Popups** under the bar | sound, brightness and night light, Wi-Fi, Bluetooth, battery, weather, calendar, media player, screenshots, screen recording, wallpapers, updates, Pomodoro; they open right under the icon you clicked |
| **Notifications** | popups, history, Do Not Disturb (also on a schedule), muted apps |
| **Settings** | 18 pages: Wi-Fi (incl. eduroam / WPA-Enterprise, not yet tried on a real eduroam network), Network (wired, VPN, hotspot), Bluetooth, Sound, Display, Keyboard & Touchpad, Power & Battery, Appearance, Panel & Dock, Windows & Workspaces, Notifications, Shortcuts, Apps, Date & Time, Users, Storage, Updates (incl. firmware), About |
| **Wi-Fi passwords** | NetworkManager secret agent: asks when a network needs a (new) password, like nm-applet |
| **Small things** | Alt+Tab switcher, volume / brightness OSD, clipboard history, power menu |

| Light style | Settings |
|---|---|
| ![Light style](docs/screenshots/desktop-light.png) | ![Keyboard & Touchpad](docs/screenshots/settings-keyboard.png) |

## How it works

- **One daemon, one small client.** `apogee-daemon` holds every window. `apogee <command>` only
  sends a line over a Unix socket (`$XDG_RUNTIME_DIR/apogee.sock`), so key bindings react
  instantly. If the daemon isn't running, the client starts it.
- **Event-driven, no polling.** Sway IPC events (windows, workspaces, input, ticks), D-Bus
  (NetworkManager, BlueZ, UPower, logind, MPRIS, notifications) and `pactl subscribe`.
- **Layer shell** (gtk4-layer-shell) for the bar, dock and popups; the Settings window is a
  normal window.
- **Colours** are read from `~/.config/theme/palette.json`, written by a wallpaper-based theme
  generator; `apogee style` reloads them live.
- **Sway settings** changed in the Settings app go to `~/.config/sway/settings.conf`, which the
  main Sway config includes last.
- **Things that need root** (battery conservation mode, time zone, password, firmware) go
  through `pkexec` / polkit dialogs, including system updates (a “System update” window shows
  the progress, with the full log under Details).

The numbers on the author's laptop (i5-7300HQ, 8 GB RAM): the whole desktop around Sway uses
57 MB of memory (PSS; it was 100 MB with waybar, mako, nwg-dock and scripts). Popups open in
about 45–50 ms; with the old Python and bash popups it was 180–360 ms. Speed means the time
from the command to the first screenshot that shows the popup, with `grim` in a loop. The
smoke test can repeat it (see [Testing](#testing)).

## Building and running

Needs Rust, GTK 4 (4.20+) and gtk4-layer-shell. On Fedora:

```bash
sudo dnf install rust cargo gtk4-devel gtk4-layer-shell-devel
cargo build --release
install -m755 target/release/apogee target/release/apogee-daemon ~/.local/bin/
bash extras/install.sh        # theme generator, set-wallpaper and the Sway scripts (see below)
sudo bash sway-patch/system/install.sh   # Fedora: Sway with title bar buttons (optional, see sway-patch/)
```

In the Sway config (`extras/install.sh` prints the full list):

```
set $scripts ~/.config/sway/scripts
include ~/.config/sway/colors                 # colours from the wallpaper
exec $scripts/apogee-watch.sh                 # Apogee, restarted if it ever crashes
exec $scripts/night-light.sh
exec $scripts/idle.sh
exec lxpolkit                                 # password dialogs (any polkit agent works)
bindsym $mod+space exec ~/.local/bin/apogee spotlight
bindsym $mod+x     exec ~/.local/bin/apogee dock
bindsym XF86AudioRaiseVolume exec ~/.local/bin/apogee osd vol-up
include ~/.config/sway/settings.conf          # last: what the Settings app changes
```

Then pick a wallpaper with `set-wallpaper <image>` (or in Settings → Appearance).

`apogee-watch.sh` restarts the daemon within a second if it ever crashes. It runs inside the
Sway session on purpose: as a systemd service the daemon would lose its logind session, so
`pkexec` and backlight control would stop working, and a restart would kill the apps started
from the dock.

**Commands** (`apogee <command>`): `settings [page]`, `sound`, `brightness`, `wifi`, `bluetooth`,
`battery`, `weather`, `calendar`, `notifications`, `player`, `screenshot`, `recording`,
`wallpapers`, `updates`, `window`, `clipboard`, `power`, `dock`, `launcher`, `spotlight [text]`,
`alttab`, `alttab-back`, `osd vol-up|vol-down|vol-mute|brightness-up|brightness-down`,
`music previous|next|play-pause`, `screenshot-now area|window|screen`, `dnd [on|off]`, `style`.
The full list is at the top of [`src/client.rs`](src/client.rs).

**Files:** `~/.config/apogee/settings.json` (pinned apps, panel modules, clock, …),
`~/.cache/apogee/` (notification history, file index, update status, error log).

## Testing

```bash
cargo test                        # unit tests (fast, no Sway needed)
bash tests/services.sh            # against mocked NetworkManager, BlueZ, UPower (needs python3-dbusmock)
bash tests/smoke.sh               # build, then test
bash tests/smoke.sh --no-build    # test the existing build
SWAY=/path/to/sway bash tests/smoke.sh   # against another Sway (e.g. one without the patch)
MEASURE_RUNS=20 bash tests/smoke.sh --no-build  # also measure how fast popups open, 20 runs each
```

The smoke test runs everything isolated: a headless Sway, the daemon, a private D-Bus session
bus and a copy of the config, all in a temporary `XDG_RUNTIME_DIR` and `HOME`. Your real session
is never touched. It opens every Settings page and popup and reads what each shows through the
accessibility interface (AT-SPI, like a screen reader): the expected texts must be there and no
error (“Couldn't …”). It clicks the bar with a virtual pointer. It answers a Wi-Fi password request with a virtual keyboard and checks the reply and
the dialog position. At the end it checks for crashes. Screenshots land in `tests/out/`.

`tests/services.sh` runs NetworkManager, BlueZ and UPower as python-dbusmock serves them, on the
test's own system bus: the D-Bus protocol is real, the services and devices are not, so it can
connect, pair and forget devices and switch Bluetooth without touching the computer's own. It
checks every reader with no services at all (they must say why), then reading and every action
on known devices (src/services_tests.rs), then the popups and Settings pages on those services,
and again after NetworkManager and BlueZ stop: they must say so instead of showing empty lists.

The unit tests cover what Apogee reads from other programs (`dnf`, `flatpak`, `wpctl`,
`localectl`, `df`), checked against real output saved in `tests/fixtures/`, how it turns
NetworkManager's and BlueZ's D-Bus data into networks and devices, and the code that rewrites
config files (`settings.json`, the Sway `settings.conf`). When Fedora changes a program's output,
add the new output as a fixture and the test shows what broke.

## Requirements and limits

**Distribution:** Fedora 44 or newer. Apogee needs GTK 4.20, which most other distributions don't
ship yet; installing updates uses `dnf` and Flatpak, and the Sway patch builds RPMs. Other
distributions would need changes there.

**Needed at runtime:** Sway, NetworkManager, PipeWire (with `pactl` / `wpctl`), BlueZ, UPower,
a polkit agent such as `lxpolkit` (password dialogs; Apogee warns once per login when none runs),
the *Font Awesome 6 Free* and *Adwaita Sans* fonts, `brightnessctl`, `grim` + `slurp`
(screenshots), `wf-recorder` (screen recording), `cliphist` (clipboard history), `gtklock`
(lock), `wlsunset` (night light) and `tuned` with its power-profiles interface (power modes).
**Optional:** `fwupd` (firmware updates), GNOME Calendar and Weather (links in the popups),
`blueman` (advanced Bluetooth).

**Set in the Settings app:** location for weather and night light (Date & Time → Location).
The backlight device is detected automatically. Lenovo battery conservation mode only shows up
when the `ideapad_acpi` driver offers it.

**Companion pieces in [`extras/`](extras/)** (installed by `extras/install.sh`):
- `theme/theme.py` + `templates/` and `bin/set-wallpaper`: the wallpaper → colour theme generator.
  It writes `~/.config/theme/palette.json` (Apogee's colours; without it Apogee uses built-in dark
  colours) and colours for Sway, the lock screen, GTK apps, Firefox and Papirus folder icons,
  dark or light. Needs ImageMagick and `jq`.
- `sway-scripts/`: `apogee-watch.sh`, `night-light.sh`, `idle.sh` (with `dim.sh` and
  `unless-playing.sh`), `power-mode.sh` and `icons.sh`.

**Sway patch:** the title bar buttons, maximize, edge snapping and minimize that make floating
windows feel like GNOME or macOS come from a small Sway patch in [`sway-patch/`](sway-patch/)
(for Sway 1.11; on Fedora it rebuilds itself after every Sway update). With plain Sway everything
else works (the smoke test checks this); only those features are missing.

Everything is in English. The only Czech words left are deliberate: search synonyms in Settings
and Spotlight, and Czech unit names in the converter, so Czech queries work too.

## Source map

| Path | Contents |
|---|---|
| `src/main.rs`, `src/client.rs` | daemon and client |
| `src/bar/` | top bar, its data sources and the tray |
| `src/dock.rs`, `src/launcher.rs` | dock and app grid |
| `src/spotlight/` | search, calculator, unit and currency conversion, system commands |
| `src/popups/` | popups under the bar (sound, Wi-Fi, calendar, weather, player, power…) |
| `src/notifier/` | notification server and bubbles |
| `src/settings/` | the Settings app, one file per page |
| `src/network_secrets.rs` | NetworkManager secret agent (Wi-Fi password prompts) |
| `src/switcher.rs`, `src/osd.rs` | Alt+Tab switcher, volume / brightness indicator |
| `src/sway.rs`, `src/style.rs`, `src/common.rs` | Sway IPC, theme CSS, shared helpers |
| `src/net.rs`, `src/bluetooth.rs`, `src/dbus.rs` | NetworkManager and BlueZ over D-Bus, shared by the popups and Settings |
| `src/music.rs`, `src/recording.rs`, `src/updates.rs`, `src/updater.rs`, `src/pomodoro.rs` | MPRIS, screenshots and recording, update checks and the System update window, Pomodoro |
| `extras/` | theme generator, `set-wallpaper` and Sway scripts |
| `sway-patch/` | the Sway patch for title bar buttons, maximize, snapping and minimize, with Fedora automation |
| `tests/` | smoke test, `services.sh` with `mock/` (mocked system services), `lib.sh` (shared by both), virtual input tools, `tools/a11y-text.py` (reads the windows' text) and `fixtures/` (real command output for the unit tests) |
| `docs/settings-design.md` | design notes for the Settings app |

## Licence

[MIT](LICENSE) © 2026 Spartakusovec. Much of the code was written together with Claude (Anthropic).

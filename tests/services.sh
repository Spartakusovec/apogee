#!/bin/bash
# Tests Apogee against NetworkManager, BlueZ and UPower as python-dbusmock serves them on a private
# system bus: the D-Bus protocol is the real one, the services and devices are not, so nothing on
# this computer is touched (no Wi-Fi changes, no Bluetooth connections) and states that are hard
# to get on purpose can be tested: a service that isn't running, a battery called BAT1, pairing.
#
#   bash tests/services.sh             – build (cargo build --release) and test
#   bash tests/services.sh --no-build  – test the existing build
#
# 1. no services at all: every reader must say why (Rust, src/services_tests.rs)
# 2. mocked services filled by tests/mock/populate.py: reading, connecting, pairing, power (Rust)
# 3. the bar popups and Settings pages on those services (headless Sway, read through AT-SPI),
#    then again after NetworkManager and BlueZ stop: they must say so
set -uo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
OUT=$SRC/tests/out/services
DAEMON=$SRC/target/release/apogee-daemon
SWAY=${SWAY:-sway}
python3 -I -c "import dbusmock" 2>/dev/null || { echo "Needs python-dbusmock (sudo dnf install python3-dbusmock)"; exit 1; }
if [ "${1:-}" != "--no-build" ]; then
    echo "== Build"
    (cd "$SRC" && cargo build --release 2>&1 | grep -E "^(warning|error)" -A5) && true
fi
[ -x "$DAEMON" ] || { echo "Missing $DAEMON"; exit 1; }

# the folder name marks the bus as the test's: the Rust tests refuse any other system bus
T=$(mktemp -d /tmp/apogee-services.XXXXXX)
RT=$T/run; H=$T/home
mkdir -p "$RT" "$H/.config" "$H/.cache" "$OUT"; chmod 700 "$RT"
rm -f "$OUT"/*.png
for d in apogee sway theme; do [ -e ~/.config/$d ] && cp -r ~/.config/$d "$H/.config/"; done
ln -s ~/.local "$H/.local"
touch "$RT/apogee-autostart-done"
cat > "$T/sway.conf" <<EOF
include $H/.config/sway/colors
font pango:Adwaita Sans Semi-Bold 10
for_window [app_id=".*"] floating enable
output * mode --custom 1920x1080
EOF

# the test's own system bus (a plain bus daemon; dbusmock's services own their names on it)
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$T/system_bus
dbus-daemon --config-file=/usr/share/dbus-1/session.conf --address="$DBUS_SYSTEM_BUS_ADDRESS" --nofork --nopidfile > "$T/system-bus.log" 2>&1 &
BUSPID=$!
for _ in $(seq 50); do [ -S "$T/system_bus" ] && break; sleep 0.1; done
failures=0
result() { tee -a "$T/result.txt"; }
rust() {
    # one #[ignore]d test group of src/services_tests.rs
    local out; out=$(cd "$SRC" && cargo test --release -- --ignored --test-threads=1 "$1" 2>&1)
    if grep -qE "^test .* ok$" <<<"$out" && ! grep -qE "FAILED|panicked|error(\[|:)" <<<"$out"; then
        grep -E "^test .* ok$" <<<"$out" | sed -E 's/^test services_tests::(.*) \.\.\. ok$/  ok    \1/'
    else
        echo "  FAIL $1"; grep -E "panicked|assert|left|right|^test " <<<"$out" | head -12 | sed 's/^/        /'
    fi
}

echo "== 1. Without the services" | result
rust services_missing | result

echo "== 2. Mocked NetworkManager, BlueZ, UPower" | result
for t in networkmanager bluez5 upower; do
    python3 -I -m dbusmock --system --template "$t" > "$T/mock-$t.log" 2>&1 &
    eval "MOCK_${t}=$!"
done
for name in org.freedesktop.NetworkManager org.bluez org.freedesktop.UPower; do
    timeout 10 gdbus wait --system "$name" || echo "  FAIL $name didn't start" | result
done
python3 -I "$SRC/tests/mock/populate.py" > "$T/populate.log" 2>&1 || { echo "  FAIL populate.py"; tail -5 "$T/populate.log"; } | result
rust services_mocked | result

echo "== 3. Popups and Settings on the mocked services" | result
export T RT H OUT DAEMON SWAY SRC MOCK_networkmanager MOCK_bluez5
cat > "$T/inside.sh" <<'INSIDE'
set -uo pipefail
cd "$T"
source "$SRC/tests/lib.sh"
start_session || exit 1
sleep 3
open_check() { send "$1"; sleep 1.5; check "popup $1" "${@:2}"; shot "popup-$1"; send "$1"; sleep 0.4; }
open_check wifi "Home" "Cafe: free" "eduroam" "73 %"
open_check bluetooth "WH-1000XM4"
open_check battery "42 %"
send settings wifi; sleep 2; check "settings wifi" "Connected network" "Home" "Office"; shot settings-wifi
send settings bluetooth; sleep 2; check "settings bluetooth" "WH-1000XM4" "Headphones"; shot settings-bluetooth
send settings power; sleep 2; check "settings power" "42 %"; shot settings-power

# low battery while a fullscreen window (a video) is open: the warning must be above it
set_battery() {   # <percent> <state: 1 charging, 2 discharging>
    gdbus call --system --dest org.freedesktop.UPower --object-path /org/freedesktop/UPower/devices/BAT1 \
        --method org.freedesktop.DBus.Mock.UpdateProperties org.freedesktop.UPower.Device "{'Percentage': <$1.0>, 'State': <uint32 $2>}" >/dev/null
    sleep 1.5
}
# a piece of the screen inside the bubble: if it differs from the bare window, the bubble is above it
corner() { grim -g "1650,60 200x20" -t ppm - | md5sum; }
expect_bubble() {   # <what> <above|hidden> [text]
    local seen=hidden; [ "$(corner)" != "$BARE" ] && seen=above
    if [ "$seen" != "$2" ]; then echo "  FAIL $1: the bubble is $seen, expected $2"
    elif [ -n "${3:-}" ] && ! texts | grep -qF "$3"; then echo "  FAIL $1: missing \"$3\""
    else echo "  ok    $1"; fi
}
python3 -I "$SRC/tests/tools/window.py" "Video" >/dev/null 2>&1 & VIDEOPID=$!
sleep 1.5; swaymsg '[title="^Video$"] focus, fullscreen enable' >/dev/null; sleep 0.5
grep -q '"fullscreen_mode": 1' <<<"$(swaymsg -t get_tree)" || echo "  FAIL the test window isn't fullscreen"
BARE=$(corner)
notify-send -t 4000 "Ordinary"; sleep 0.5; expect_bubble "ordinary notification stays under fullscreen" hidden "Ordinary"; sleep 4.5
set_battery 14 2; expect_bubble "15 % warning over fullscreen" above "Low battery: 14 %"; shot battery-low-fullscreen
sleep 6; expect_bubble "15 % warning stays" above "Low battery: 14 %"
set_battery 7 2; expect_bubble "8 % warning over fullscreen" above "Battery almost empty: 7 %"; shot battery-empty-fullscreen
set_battery 5 1; expect_bubble "charger closes the warning" hidden
kill "$VIDEOPID"

echo "  …    stopping NetworkManager and BlueZ"
kill "$MOCK_networkmanager" "$MOCK_bluez5"; sleep 1
send settings wifi; sleep 2; expect_error "settings wifi" "Couldn't read Wi-Fi networks"; shot settings-wifi-down
send settings network; sleep 2; expect_error "settings network" "Couldn't read the network settings"
send settings bluetooth; sleep 2; expect_error "settings bluetooth" "Couldn't reach Bluetooth"
swaymsg '[app_id=apogee-settings] kill' >/dev/null; sleep 0.5
send wifi; sleep 1.5; expect_error "popup wifi" "Couldn't read Wi-Fi networks"; shot popup-wifi-down; send wifi; sleep 0.4
send bluetooth; sleep 1.5; expect_error "popup bluetooth" "Couldn't reach Bluetooth"; send bluetooth; sleep 0.4
if kill -0 "$HPID" 2>/dev/null; then echo "  ok    daemon still running"; else echo "  FAIL daemon is gone"; fi
stop_session
INSIDE
env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK -u I3SOCK XDG_RUNTIME_DIR="$RT" HOME="$H" \
    dbus-run-session -- bash "$T/inside.sh" 2>/dev/null | result

failures=$(grep -c "FAIL" "$T/result.txt")
# clean-up: the mocks, the test bus and anything that ran with the test's runtime folder
kill "$MOCK_upower" 2>/dev/null; kill "$MOCK_networkmanager" "$MOCK_bluez5" 2>/dev/null
kill "$BUSPID" 2>/dev/null
for p in $(pgrep -u "$(id -u)" -f "apogee-daemon|sway -c $T|xdg-desktop-portal|gvfsd|dbus-daemon|at-spi"); do
    tr '\0' '\n' < /proc/$p/environ 2>/dev/null | grep -qx "XDG_RUNTIME_DIR=$RT" && kill "$p" 2>/dev/null
done
rm -rf "$T"
echo
[ "$failures" = 0 ] && { echo "All good. Screenshots: $OUT"; exit 0; } || { echo "Failures: $failures (screenshots: $OUT)"; exit 1; }

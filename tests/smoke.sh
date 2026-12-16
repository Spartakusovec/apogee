#!/bin/bash
# Smoke test of Apogee in a fully separate environment: its own headless Sway, its own
# XDG_RUNTIME_DIR (the Sway, Wayland and Apogee sockets live only there), its own session bus
# and a copy of the config in a temporary HOME. The real session is never touched.
#
#   bash tests/smoke.sh            – build (cargo build --release) and test
#   bash tests/smoke.sh --no-build – test the existing build in target/release
#   SWAY=/path/to/sway bash tests/smoke.sh – with another Sway (e.g. plain Fedora Sway, without the patch)
#   MEASURE_RUNS=20 bash tests/smoke.sh --no-build – also measure how fast popups open (20 runs each)
#
# What it checks: the daemon starts and answers; every Settings page opens; the bar popups
# open (also by clicking under a module); the Wi-Fi password dialog returns the password to
# NetworkManager; no crash in the error log. Screenshots go to tests/out/ (not in git).
set -uo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
OUT=$SRC/tests/out
DAEMON=$SRC/target/release/apogee-daemon
SWAY=${SWAY:-sway}
grep -qaF "close button: cairo" "$(command -v "$SWAY")" && PATCHED=1 || PATCHED=0

if [ "${1:-}" != "--no-build" ]; then
    echo "== Build"
    (cd "$SRC" && cargo build --release 2>&1 | grep -E "^(warning|error)" -A5) && true
fi
[ -x "$DAEMON" ] || { echo "Missing $DAEMON"; exit 1; }

# --- separate environment ---
T=$(mktemp -d /tmp/apogee-test.XXXXXX)
RT=$T/run; H=$T/home
mkdir -p "$RT" "$H/.config" "$H/.cache" "$OUT"; chmod 700 "$RT"
rm -f "$OUT"/*.png
for d in apogee sway theme gtklock fuzzel dconf; do
    [ -e ~/.config/$d ] && cp -r ~/.config/$d "$H/.config/"
done
mkdir -p "$H/Pictures"; cp -r ~/Pictures/Wallpapers "$H/Pictures/" 2>/dev/null
ln -s ~/.local "$H/.local"
# no apps at login (the “already done” marker)
touch "$RT/apogee-autostart-done"

cat > "$T/sway.conf" <<EOF
include $H/.config/sway/colors
font pango:Adwaita Sans Semi-Bold 10
default_border normal 2
titlebar_padding 10 8
gaps inner 8
for_window [app_id=".*"] floating enable
output * mode --custom 1920x1080
EOF

# tools: virtual pointer and keyboard (wlroots protocols)
for n in pointer keyboard; do
    wayland-scanner client-header "$SRC/tests/tools/virtual-$n.xml" "$T/virtual-$n.h"
    wayland-scanner private-code "$SRC/tests/tools/virtual-$n.xml" "$T/virtual-$n.c"
done
gcc -I"$T" -o "$T/vpointer" "$SRC/tests/tools/vpointer.c" "$T/virtual-pointer.c" -lwayland-client || exit 1
gcc -I"$T" -o "$T/vkeyboard" "$SRC/tests/tools/vkeyboard.c" "$T/virtual-keyboard.c" -lwayland-client -lxkbcommon || exit 1

# everything else runs inside its own session bus (dbus-run-session) with its own XDG_RUNTIME_DIR
cat > "$T/inside.sh" <<'INSIDE'
set -uo pipefail
cd "$T"
env -u SWAYSOCK -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$RT" HOME="$H" \
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 \
    "$SWAY" -c "$T/sway.conf" > "$T/sway.log" 2>&1 &
SWAYPID=$!
for _ in $(seq 50); do ls "$RT"/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.1; done
export XDG_RUNTIME_DIR=$RT HOME=$H
export SWAYSOCK=$(ls "$RT"/sway-ipc.*.sock 2>/dev/null | head -1)
export WAYLAND_DISPLAY=$(ls "$RT" | grep -E '^wayland-[0-9]+$' | head -1)
[ -n "$SWAYSOCK" ] && [ -n "$WAYLAND_DISPLAY" ] || { echo "  FAIL test Sway did not start"; tail -5 "$T/sway.log"; exit 1; }
unset DISPLAY

# accessibility bus: the test reads what the windows show through it (tools/a11y-text.py); its
# registry is normally started by systemd, which this isolated session doesn't have
/usr/libexec/at-spi-bus-launcher --launch-immediately > "$T/atspi.log" 2>&1 &
ATSPIPID=$!
for _ in $(seq 50); do
    A11Y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress 2>/dev/null | sed -E "s/^\('(.*)',\)$/\1/")
    [ -n "$A11Y" ] && break; sleep 0.1
done
AT_SPI_BUS_ADDRESS=$A11Y /usr/libexec/at-spi2-registryd > "$T/registryd.log" 2>&1 &
REGISTRYPID=$!

APOGEE_AGENT_TEST=1 "$DAEMON" > "$T/apogee.log" 2>&1 &
HPID=$!
for _ in $(seq 100); do [ -S "$RT/apogee.sock" ] && break; sleep 0.1; done
send() { python3 -I -c "import socket,sys; s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.send((' '.join(sys.argv[2:])+'\n').encode())" "$RT/apogee.sock" "$@"; }
shot() { timeout 10 grim ${2:+-g "$2"} "$OUT/$1.png" 2>/dev/null; }
has_window() { swaymsg -t get_tree | grep -q "\"app_id\": \"$1\""; }
# What Apogee's windows show (labels, buttons), read like a screen reader would.
texts() { timeout 15 python3 -I "$SRC/tests/tools/a11y-text.py" 2>/dev/null; }
# check <what> [text…]: the open window shows each text and no error (“Couldn't …”); waits up to
# 6 s while it still says it's loading
ERRORS="Couldn't|didn't answer|The last check failed|No polkit"
check() {
    local what=$1 t i; shift
    for i in 1 2 3 4 5 6; do
        t=$(texts)
        grep -qE "Loading|Looking for" <<<"$t" || break
        sleep 1
    done
    if [ -z "$t" ]; then echo "  FAIL $what: no text could be read"; return; fi
    if grep -qE "$ERRORS" <<<"$t"; then echo "  FAIL $what shows an error: $(grep -m1 -E "$ERRORS" <<<"$t")"; return; fi
    for w in "$@"; do
        grep -qF -- "$w" <<<"$t" || { echo "  FAIL $what: “$w” missing"; return; }
    done
    echo "  ok    $what${*:+ (}$(printf '%s, ' "$@" | sed 's/, $//')${*:+)}"
}
# expect_error <what> <text>: the window says what is wrong (here: no PipeWire in the isolated session,
# so sound must show “didn't answer” instead of empty sliders)
expect_error() {
    local t; t=$(texts)
    if grep -qF -- "$2" <<<"$t"; then echo "  ok    $1 says “$2”"; else echo "  FAIL $1 doesn't say “$2”"; fi
}
# this computer has…
has_battery() { grep -qs Battery /sys/class/power_supply/*/type; }
wifi_connected() { [ "$(gdbus call --system --dest org.freedesktop.NetworkManager --object-path /org/freedesktop/NetworkManager --method org.freedesktop.DBus.Properties.Get org.freedesktop.NetworkManager PrimaryConnectionType 2>/dev/null)" = "(<'802-11-wireless'>,)" ]; }
if [ -S "$RT/apogee.sock" ]; then echo "  ok    daemon started"; else echo "  FAIL daemon did not start"; exit 1; fi
sleep 4
shot panel "0,0 1920x50"

echo "== Settings pages (what each shows)"
# page and the texts it must show (besides no error)
pages=(
    "wifi|Connected network|Saved networks"
    "network|Airplane mode|Wired"
    "bluetooth|Headphones, speakers, mice and keyboards"
    "display|Night light"
    "keyboard|Keyboard layouts|Typing"
    "power|Power mode"
    "appearance|Look|Pointer"
    "panel|Pinned apps"
    "windows|Moving and snapping"
    "notifications"
    "shortcuts|Super"
    "apps|Default apps|Start after login"
    "time|Formats"
    "users|Your account"
    "storage|What uses the space|Free up space"
    "updates|Apps and system|Last checked"
    "about|Processor|Memory|Linux kernel"
)
for p in "${pages[@]}"; do
    IFS='|' read -r s expected <<<"$p"
    IFS='|' read -r -a expected <<<"$expected"
    case $s in
        wifi) wifi_connected && expected+=("Signal") ;;
        power) has_battery && expected+=("Battery health") ;;
    esac
    send settings "$s"; sleep 1.5
    if has_window apogee-settings; then check "settings $s" "${expected[@]}"; else echo "  FAIL settings $s: no window"; fi
    shot "settings-$s"
done
# the isolated session has no sound server (PipeWire runs in the real session only)
send settings sound; sleep 2; expect_error "settings sound" "Couldn't read the sound settings"; shot settings-sound
swaymsg '[app_id=apogee-settings] kill' >/dev/null; sleep 1

echo "== Popups (what each shows)"
popups=(
    "calendar|Open the Calendar app"
    "weather"
    "brightness|Night light"
    "wifi|Wi-Fi settings…"
    "bluetooth|Bluetooth settings…"
    "battery|Power settings…"
    "notifications|Do Not Disturb"
    "updates|Check now"
    "power"
    "wallpapers"
)
for p in "${popups[@]}"; do
    IFS='|' read -r name expected <<<"$p"
    IFS='|' read -r -a expected <<<"$expected"
    [ "$name" = wifi ] && wifi_connected && expected+=("%")
    send "$name"; sleep 1.2
    check "popup $name" "${expected[@]}"
    shot "popup-$name"; send "$name"; sleep 0.4
done
send sound; sleep 1.2; expect_error "popup sound" "The sound server (PipeWire) didn't answer"; shot popup-sound; send sound; sleep 0.4
# click on the clock: the calendar under it
"$T/vpointer" 960 24 click; sleep 1.5; shot popup-click-clock "460,0 1000x600"; "$T/vpointer" 960 24 click; sleep 0.5
echo "  ok    click on the clock (tests/out/popup-click-clock.png)"

echo "== Wi-Fi password dialog"
AGENT=$(gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.ListNames \
    | grep -o "':1\.[0-9]*'" | tr -d "'" | while read -r n; do
        gdbus introspect --session --dest "$n" --object-path /org/freedesktop/NetworkManager/SecretAgent 2>/dev/null | grep -q GetSecrets && echo "$n"
    done | head -1)
shot no-dialog
gdbus call --session --dest "$AGENT" --object-path /org/freedesktop/NetworkManager/SecretAgent \
    --method org.freedesktop.NetworkManager.SecretAgent.GetSecrets \
    "{'connection': {'id': <'Test network'>, 'type': <'802-11-wireless'>}}" /org/freedesktop/NetworkManager/Settings/1 \
    802-11-wireless-security "[]" 1 --timeout 20 > "$T/reply.txt" 2>&1 &
sleep 2; shot wifi-password
"$T/vkeyboard" testpassword enter; sleep 1.5
if grep -q "'psk': <'testpassword'>" "$T/reply.txt"; then echo "  ok    password returned to NetworkManager"; else echo "  FAIL password dialog: $(cat "$T/reply.txt")"; fi
# the dialog must be in the middle of the screen (not under the last clicked bar module)
python3 -I - "$OUT/no-dialog.png" "$OUT/wifi-password.png" <<'PY' && echo "  ok    dialog in the middle of the screen" || echo "  FAIL dialog is not in the middle (tests/out/wifi-password.png)"
import sys
from PIL import Image, ImageChops
a, b = (Image.open(f).convert("L") for f in sys.argv[1:3])
# where the picture changed (without the top bar and its clock)
box = ImageChops.difference(a, b).point(lambda v: 255 if v > 40 else 0).crop((0, 60, 1920, 1080)).getbbox()
if not box:
    sys.exit(1)
x, y = (box[0] + box[2]) / 2, (box[1] + box[3]) / 2 + 60
sys.exit(0 if abs(x - 960) < 120 and 380 < y < 700 else 1)
PY

if [ -n "${MEASURE_RUNS:-}" ]; then
    echo "== Speed: command → first screenshot with the popup (median of $MEASURE_RUNS runs)"
    # grim captures only the strip under the bar in a loop; time = from sending the command to the
    # first capture that differs from the starting one (the popup is visible). Then close and wait.
    for p in calendar sound wifi battery notifications; do
        python3 -I - "$RT/apogee.sock" "$p" "$MEASURE_RUNS" <<'PY'
import os, socket, statistics, subprocess, sys, time
sock, cmd, n = sys.argv[1], sys.argv[2], int(sys.argv[3])
def send(t):
    s = socket.socket(socket.AF_UNIX); s.connect(sock); s.send((t + "\n").encode()); s.close()
def shot():
    return subprocess.run(["grim", "-g", "0,46 1920x60", "-t", "ppm", "-"], capture_output=True).stdout
times = []
for _ in range(n):
    before = shot()
    t0 = time.perf_counter(); send(cmd)
    while time.perf_counter() - t0 < 3:
        if shot() != before:
            times.append((time.perf_counter() - t0) * 1000); break
    send(cmd); time.sleep(0.6)
print(f"  info  {cmd:<9} median {statistics.median(times):5.0f} ms  (min {min(times):.0f}, max {max(times):.0f}, {len(times)} runs)" if times else f"  FAIL {cmd}: popup never appeared")
PY
    done
    t0=$(date +%s%N); timeout 5 grim -g "0,46 1920x60" -t ppm - >/dev/null; t1=$(date +%s%N)
    echo "  info  one screenshot takes $(( (t1 - t0) / 1000000 )) ms (the resolution of these numbers)"
fi

if [ "$PATCHED" = 1 ]; then
    echo "== Title bar buttons (patched Sway)"
    GTK_THEME=Adwaita python3 "$SRC/tests/tools/window.py" "Test window" >/dev/null 2>&1 &
    WPID=$!
    for _ in $(seq 30); do swaymsg -t get_tree | grep -q '"name": "Test window"' && break; sleep 0.2; done
    sleep 1
    swaymsg '[title="^Test window$"] floating enable, resize set 600 400, move position 300 200' >/dev/null; sleep 0.5
    # window geometry and title bar height from the tree; buttons from the right: close, maximize, minimize
    geo() { swaymsg -t get_tree | python3 -I -c '
import json,sys
def walk(n):
    if n.get("name")=="Test window": r,d=n["rect"],n["deco_rect"]; print(r["x"],r["y"],r["width"],r["height"],d["height"]); sys.exit()
    for c in n.get("nodes",[])+n.get("floating_nodes",[]): walk(c)
walk(json.load(sys.stdin)); print("none")'; }
    button() { # n-th button from the right (1 = close): click its centre
        local bx by bw bh bd; read -r bx by bw bh bd <<< "$(geo)"
        "$T/vpointer" $(( bx + bw - bd * $1 + bd / 2 )) $(( by - bd / 2 )) click; sleep 0.8; }
    shot titlebar "$(geo | awk '{print $1","$2-$5" "$3"x"$5}')"
    read -r x y w h d <<< "$(geo)"
    button 2; read -r mx my mw mh md <<< "$(geo)"
    [ "$mw" -gt "$w" ] && echo "  ok    maximize button (width $w → $mw)" || echo "  FAIL maximize button did nothing"
    button 2; read -r rx ry rw rh rd <<< "$(geo)"
    [ "$rw" = "$w" ] && echo "  ok    restore button (back to $rw)" || echo "  FAIL restore button (width $rw, expected $w)"
    button 3; sleep 0.5
    swaymsg -t get_tree | python3 -I -c '
import json,sys
def walk(n, scratch=False):
    scratch = scratch or n.get("name")=="__i3_scratch"
    if n.get("name")=="Test window": sys.exit(0 if scratch else 1)
    for c in n.get("nodes",[])+n.get("floating_nodes",[]): walk(c, scratch)
walk(json.load(sys.stdin)); sys.exit(1)' && echo "  ok    minimize button (window in the scratchpad)" || echo "  FAIL minimize button"
    swaymsg '[title="^Test window$"] scratchpad show' >/dev/null; sleep 0.5
    button 1; sleep 0.5
    kill -0 $WPID 2>/dev/null && { echo "  FAIL close button"; kill $WPID; } || echo "  ok    close button"
fi

echo "== Health"
if kill -0 "$HPID" 2>/dev/null; then echo "  ok    daemon still running"; else echo "  FAIL daemon is gone"; fi
if grep -q panicked "$H/.cache/apogee/errors.log" 2>/dev/null; then echo "  FAIL panic in errors.log:"; tail -4 "$H/.cache/apogee/errors.log"; else echo "  ok    no panic"; fi
pss=$(awk '/^Pss:/{print int($2/1024)}' /proc/$HPID/smaps_rollup 2>/dev/null)
echo "  info  daemon memory ${pss:-?} MB (PSS, software rendering)"
echo "== Sway without the patch? (commands only the patched Sway knows)"
if [ "$PATCHED" = 1 ]; then echo "  info  patched Sway"; else echo "  info  plain Sway"; fi
for c in "maximize toggle" "snap left" "minimize"; do
    out=$(swaymsg "$c" 2>&1)
    if [[ "$out" == *nknown* ]]; then echo "  info  '$c' is unknown to this Sway"; else echo "  info  '$c' is known"; fi
done
kill "$HPID" 2>/dev/null; kill "$REGISTRYPID" "$ATSPIPID" 2>/dev/null; kill "$SWAYPID" 2>/dev/null; wait 2>/dev/null
INSIDE
export T RT H OUT DAEMON SWAY PATCHED SRC MEASURE_RUNS=${MEASURE_RUNS:-}
# services the bus starts by itself (portals, gvfs, dconf) also get only the test folders
env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK -u I3SOCK XDG_RUNTIME_DIR="$RT" HOME="$H" \
    dbus-run-session -- bash "$T/inside.sh" 2>/dev/null | tee "$T/result.txt"
failures=$(grep -c "FAIL" "$T/result.txt")

# clean-up: only processes of this test (by their XDG_RUNTIME_DIR)
for p in $(pgrep -u "$(id -u)" -f "apogee-daemon|sway -c $T|xdg-desktop-portal|gvfsd|dbus-daemon"); do
    tr '\0' '\n' < /proc/$p/environ 2>/dev/null | grep -qx "XDG_RUNTIME_DIR=$RT" && kill "$p" 2>/dev/null
done
rm -rf "$T"
echo
[ "$failures" = 0 ] && { echo "All good. Screenshots: $OUT"; exit 0; } || { echo "Failures: $failures (screenshots: $OUT)"; exit 1; }

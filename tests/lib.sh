# Shared by tests/smoke.sh and tests/services.sh (sourced inside their isolated session bus):
# a headless Sway, the accessibility bus, the Apogee daemon, and helpers to drive it and read
# what its windows show. Needs T (temporary folder), RT (XDG_RUNTIME_DIR), H (HOME), SWAY,
# DAEMON, SRC and OUT (screenshots).

# Starts Sway, AT-SPI and the daemon; returns 1 when something didn't start.
start_session() {
    env -u SWAYSOCK -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$RT" HOME="$H" \
        WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 \
        "$SWAY" -c "$T/sway.conf" > "$T/sway.log" 2>&1 &
    SWAYPID=$!
    for _ in $(seq 50); do ls "$RT"/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.1; done
    export XDG_RUNTIME_DIR=$RT HOME=$H
    export SWAYSOCK=$(ls "$RT"/sway-ipc.*.sock 2>/dev/null | head -1)
    export WAYLAND_DISPLAY=$(ls "$RT" | grep -E '^wayland-[0-9]+$' | head -1)
    [ -n "$SWAYSOCK" ] && [ -n "$WAYLAND_DISPLAY" ] || { echo "  FAIL test Sway did not start"; tail -5 "$T/sway.log"; return 1; }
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
    [ -S "$RT/apogee.sock" ] || { echo "  FAIL daemon did not start"; tail -5 "$T/apogee.log"; return 1; }
    # the bar appears in the accessibility tree a moment after the start: wait for it, so the
    # first popup checked isn't read too early
    for _ in $(seq 20); do [ -n "$(texts)" ] && break; sleep 0.5; done
    echo "  ok    daemon started"
}

stop_session() {
    kill "$HPID" 2>/dev/null; kill "$REGISTRYPID" "$ATSPIPID" 2>/dev/null; kill "$SWAYPID" 2>/dev/null; wait 2>/dev/null
}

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
# expect_error <what> <text>: the window says what is wrong (e.g. a service that isn't running)
expect_error() {
    local t; t=$(texts)
    if grep -qF -- "$2" <<<"$t"; then echo "  ok    $1 says “$2”"; else echo "  FAIL $1 doesn't say “$2”"; fi
}

#!/usr/bin/env bash
# Run as the logged-in user on an isolated active Linux text console.
set -eu
cd "$(dirname "$0")/.."
console=$(tty) || { echo "Use a local text VT" >&2; exit 1; }
[[ $console =~ ^/dev/tty([0-9]+)$ ]] || { echo "Use a local text VT" >&2; exit 1; }
vt=${BASH_REMATCH[1]}
[[ $(cat /sys/class/tty/tty0/active) == tty"$vt" ]] || exit 1
# An inactive X server can remain alive after yielding the seat. Check
# the foreground console and DRM ownership without requesting a takeover.
python3 - "$console" <<'PYTHON'
import ctypes
import fcntl
import os
import struct
import sys

with open(sys.argv[1], "rb", buffering=0) as tty:
    mode = fcntl.ioctl(tty, 0x4B3B, bytes(4))  # KDGETMODE
    if struct.unpack("i", mode)[0] != 0:
        sys.exit("Use an active text console (Ctrl+Alt+F3).")
drm = ctypes.CDLL("libdrm.so.2")
try:
    fd = os.open("/dev/dri/card0", os.O_RDWR)
except PermissionError:
    sys.exit("No access to card0 on this console. Test skipped.")
try:
    if drm.drmIsMaster(fd) != 1:
        sys.exit("Display still in use. Test skipped.")
finally:
    os.close(fd)
PYTHON
[[ -x target/hello && -x target/release/x12-server ]] || { echo "Build hello and the EGL/KMS server first" >&2; exit 1; }
mode=$(head -n1 /sys/class/drm/card0-eDP-1/modes)
[[ $mode =~ ^[0-9]+x[0-9]+$ ]] || exit 1
dir=$(mktemp -d target/kms-test.XXXXXXXX)
test_mode=${1:-fences}
server=(target/release/x12-server)
input_args=()
unset X12_KMS_CURSOR LIBGL_ALWAYS_SOFTWARE X12_PRIME
case "$test_mode" in
    direct)
        export X12_PRIME=i915
        cc -Wall -Wextra -Werror -Iinclude tests/kms-direct.c target/release/libx12.a \
            $(pkg-config --cflags --libs libdrm) -ldl -lpthread -lm -o "$dir/direct"
        cc -Wall -Wextra -Werror -DOBSERVE -fPIC -shared tests/kms-direct.c \
            $(pkg-config --cflags --libs libdrm) -ldl -o "$dir/observe.so"
        server=(env "LD_PRELOAD=$dir/observe.so" "${server[@]}")
        ;;
    touchpad)
        pads=()
        for path in /dev/input/by-path/*-event-mouse; do
            [[ -r $path ]] || continue
            node=$(basename "$(readlink -f "$path")")
            if grep -qi touchpad "/sys/class/input/$node/device/name"; then
                pads+=("$path")
            fi
        done
        [[ ${#pads[@]} == 1 ]] || { echo "Expected one accessible touchpad" >&2; exit 1; }
        input_args=(--mouse "${pads[0]}")
        export X12_KMS_CURSOR=1
        echo "Move one finger on the touchpad without clicking for 15 seconds."
        ;;
    cursor) export X12_KMS_CURSOR=check ;;
    fallback)
        cc -Wall -Wextra -Werror -fPIC -shared tests/kms-fallback.c \
            $(pkg-config --cflags --libs libdrm) -ldl -o "$dir/fallback.so"
        server=(env "LD_PRELOAD=$dir/fallback.so" "${server[@]}")
        ;;
    fences) ;;
    *) echo "Expected direct, fences, cursor, touchpad or fallback" >&2; exit 1 ;;
esac
echo "Testing $test_mode $mode on tty$vt for 15 seconds. Logs in $dir"
export X12_EGL_COMPOSE=/dev/dri/renderD128 X12_EGL_SCANOUT=1 X12_KMS_VERIFY_FLIPS=1 X12_EGL_RELEASE_WAIT=1
(
    for i in {1..50}; do
        [[ -S $dir/session/display.sock ]] && break
        sleep 0.1
    done
    if [[ $test_mode == direct ]]; then
        exec "$dir/direct" "$dir/session/display.sock" "$mode"
    fi
    for i in 1 2 3; do
        sleep 2 | target/hello "$dir/session/display.sock"
        sleep 1
    done
) >"$dir/client.log" 2>&1 &
client=$!
rc=0
timeout --foreground -s TERM 15s "${server[@]}" --kms "$dir/session" /dev/dri/card0 "$mode" --vt "$vt" "${input_args[@]}" >"$dir/server.log" 2>&1 || rc=$?
client_rc=0
wait "$client" || client_rc=$?
cat "$dir/server.log" "$dir/client.log"
[[ $rc == 124 && $client_rc == 0 ]] || exit 1
grep -q 'EGL scanout enabled=true' "$dir/server.log"
python3 - "$dir/server.log" "$dir/client.log" "$test_mode" <<'PYTHON'
from pathlib import Path
import re
import sys

server, client = (Path(name).read_text() for name in sys.argv[1:3])
if sys.argv[3] == "direct":
    ids = dict(re.findall(r"client phase=(\d+) inode=(\d+)", client))
    if (len(set(ids.values())) != 2 or "PASS direct overlap and resubmission" not in client
            or "TEST sync failed" in server or "scanout disabled" in server):
        sys.exit("Incomplete direct client or output fallback")
    page = None
    history = []
    for line in server.splitlines():
        if line.startswith("TEST page="):
            page = re.fullmatch(r"TEST page=(\d+) inode=(\d+) scene=(\w+)", line)
        elif line.startswith("KMS flip "):
            flip = re.search(r"path=prime expected=(\d+) active=(\d+) verified=1$", line)
            if not page or not flip or page[1] != flip[1] or flip[1] != flip[2]:
                sys.exit("Missing or mismatched direct frame verification")
            scene = (page[3], page[2] if page[2] in ids.values() else "composed")
            if not history or scene != history[-1]:
                history.append(scene)
            page = None
    while history and history[0] == ("other","composed"):
        history.pop(0)
    if history and history[-1] == ("other","composed"):
        history.pop()
    if history != [("first",ids["0"]), ("covered","composed"), ("first","composed"),
                   ("second",ids["1"]), ("second","composed")]:
        sys.exit(f"Unexpected direct transition sequence {history}")
    print("Verified direct client pages, overlay, exposure, resubmission and end")
    sys.exit(0)
if sys.argv[3] == "fallback":
    if client.count("Center pixel #42d6ac") != 3:
        sys.exit("Missing client pixel checks")
    mode = re.search(r"mode=(\d+)x(\d+)", server)
    pixels = int(mode[1]) * int(mode[2])
    events = []
    for line in server.splitlines():
        if line.startswith("KMS flip "):
            flip = re.search(r"path=(prime|dumb) expected=(\d+) active=(\d+) verified=1$", line)
            if not flip or flip[2] != flip[3]:
                sys.exit("Unverified physical flip")
            if flip[1] == "dumb" and (not events or events[-1] != "pixels " + flip[2]):
                sys.exit("Missing matching CPU page")
            events.append(flip[1])
        elif line.startswith("TEST CPU"):
            page = re.fullmatch(r"TEST CPU fb=(\d+) pixels=(\d+) mismatches=0", line)
            if not page or int(page[2]) != pixels:
                sys.exit("CPU pixel verification failed")
            events.append("pixels " + page[1])
        elif line == "TEST invalid pitch import=4 errno=22":
            events.append("rejected")
        elif line == "X12 EGL scanout disabled: using full CPU output":
            events.append("recovered")
    if [item.split()[0] for item in events] != (
        ["prime"] * 3 + ["rejected", "recovered"] + ["pixels", "dumb"] * 4
    ):
        sys.exit("Unexpected fallback sequence")
    print(f"Verified 3 PRIME flips, driver rejection and 4 CPU flips of {pixels} pixels")
    sys.exit(0)

if client.count("Center pixel #42d6ac") != 3 or "scanout disabled" in server:
    sys.exit("Missing client checks or GPU fallback")
cursor_test = sys.argv[3] in ("cursor", "touchpad")
if sys.argv[3] == "touchpad" and ("X12 touchpad enabled" not in server or "Disconnected mouse" in server):
    sys.exit("Touchpad missing or disconnected")
positions = set()
plane = None
hidden = False
current = expected = None
flips = pending = 0
for line in server.splitlines():
    if line.startswith("KMS connector="):
        current = re.search(r"buffers=(\d+),", line)[1]
    elif cursor_test and line == "KMS cursor hidden":
        hidden = True
    elif cursor_test and line.startswith("KMS cursor "):
        move = re.fullmatch(r"KMS cursor plane=(\d+) x=(\d+) y=(\d+) primary=(\d+) verified=1", line)
        if not move or move[4] != current or hidden or (plane and plane != move[1]):
            sys.exit("Unverified cursor position or primary framebuffer")
        plane = move[1]
        if flips:
            positions.add((move[2], move[3]))
    elif line.startswith("KMS release "):
        release = re.fullmatch(r"KMS release retired=(\d+) next=(\d+) EGL_wait=(pending|signaled)", line)
        if not release or expected or release[1] != current:
            sys.exit("Missing or mismatched release fence")
        expected = release[2]
        if flips and release[3] == "pending":
            pending += 1
    elif line.startswith("KMS flip "):
        flip = re.search(r"path=prime expected=(\d+) active=(\d+) verified=1$", line)
        if not flip or not expected or flip[1] != expected or flip[2] != expected:
            sys.exit("Unverified flip or missing EGL wait")
        current, expected = expected, None
        flips += 1
if expected or flips < 7:
    sys.exit("Incomplete KMS sequence")
if cursor_test:
    if len(positions) < 10 or flips != 7 or not hidden:
        sys.exit("Insufficient cursor movement, unexpected flips or missing cleanup")
    print(f"Verified {len(positions)} positions on cursor plane {plane} and cleanup")
print(f"Verified {flips} flips with EGL waits. Pending before wait on GPU pages: {pending}")
PYTHON

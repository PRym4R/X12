"""Run the offscreen Intel regression from a foreground text VT."""
import argparse
import fcntl
import os
from pathlib import Path
import re
import shlex
import socket
import struct
import subprocess
import sys
import time

CARD = Path("/sys/class/drm/card0")
NODE = "/dev/dri/renderD128"
PRIMARY = "/dev/dri/card0"


def check_console():
    terminal = os.ttyname(0) if os.isatty(0) else ""
    active = Path("/sys/class/tty/tty0/active").read_text().strip()
    if (not re.fullmatch(r"/dev/tty[0-9]+", terminal)
            or terminal != "/dev/" + active
            or struct.unpack("i", fcntl.ioctl(0, 0x4B3B, bytes(4)))[0] != 0):
        sys.exit("Use Ctrl+Alt+F3 and log in on the text console. GPU test skipped.")


def event(data):
    fields = data.split(b"\0")
    path = os.fsencode(str(CARD.resolve()).removeprefix("/sys"))
    if b"DEVPATH=" + path not in fields:
        return []
    return [item.decode() for item in fields if re.fullmatch(rb"(ERROR|RESET|I915_ERROR|I915_RESET)=[01]", item)]


def passed(output, card):
    sizes = ["640x400", "1366x768", "641x401"]
    pages = re.findall(r"KMS registered and removed page (\d+) pitch=", output)
    resized = re.findall(r"KMS registered and removed resized (\d+x\d+) pitch=", output)
    return (bool(re.search(r"EGL compositor: .*Intel", output))
            and re.findall(r"PASS: resized GPU output (\d+x\d+)", output) == sizes
            and pages == (list("0123456") if card else [])
            and resized == (sizes if card else [])
            and "PASS: retained direct XRGB" in output
            and "PASS: two GBM pages" in output
            and not re.search(r"GPU completion failed|GPU reset status=|llvmpipe|softpipe|swrast"
                              r"|switching to CPU|independent GPU snapshot", output))


def pair_passed(output):
    return (len(re.findall(r"EGL compositor: .*Intel", output)) == 3
            and all(output.count(f"PASS: GPU pair, 3 x {width}x600 verified") == 1
                    for width in (800, 1600, 1333))
            and not re.search(r"GPU completion failed|GPU reset status=|llvmpipe|softpipe|swrast", output))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--card", action="store_true", help="register and remove framebuffers on card0")
    modes.add_argument("--pair", action="store_true", help="test mirror and extended output with simulated flips")
    args = parser.parse_args()
    card = args.card or args.pair
    log_path = Path("target/gpu-card.log" if card else "target/gpu.log")
    if args.pair:
        log_path = Path("target/gpu-pair.log")
    os.chdir(Path(__file__).resolve().parents[1])
    check_console()
    if ((CARD / "device/driver").resolve().name != "i915"
            or (CARD / "device").resolve() != Path("/sys/class/drm/renderD128/device").resolve()
            or not os.access(NODE, os.R_OK | os.W_OK)):
        sys.exit("Expected accessible i915 renderD128 on card0. GPU test skipped.")
    env = os.environ.copy()
    for key in list(env):
        if key.startswith("X12_") or key == "LIBGL_ALWAYS_SOFTWARE":
            del env[key]
    env["X12_EGL_TEST_SCANOUT"] = NODE
    if card:
        if not os.access(PRIMARY, os.R_OK | os.W_OK):
            sys.exit("No access to card0. Registration test skipped.")
        env["X12_EGL_TEST_CARD"] = PRIMARY
    cmd = ["cargo", "test", "--locked", "--offline", "-p", "x12-server",
           "--features", "egl,kms", "egl_socket_output", "--", "--nocapture"]
    log_path.parent.mkdir(exist_ok=True)
    with log_path.open("w") as log:
        def report(message):
            print(message, flush=True)
            print(message, file=log, flush=True)

        report(f"kernel={os.uname().release} driver=i915 node={NODE} offscreen debug")
        report(f"registration={PRIMARY if card else 'disabled'}")
        if args.pair:
            flags = subprocess.check_output(["pkg-config", "--cflags", "--libs", "libdrm",
                                             "egl", "glesv2", "gbm"], text=True)
            build = ["cc", "-Wall", "-Wextra", "-Werror", "-DTEST_GPU_MIRROR",
                     "tests/kms-mode.c", "crates/server/src/egl.c",
                     *shlex.split(flags), "-o", "target/kms-gpu-mirror"]
            report(shlex.join(build))
            subprocess.run(build, check=True)
            cmd = ["target/kms-gpu-mirror", PRIMARY, NODE]
        report(" ".join(cmd))
        monitor = None
        try:
            monitor = socket.socket(socket.AF_NETLINK, socket.SOCK_DGRAM, 15)
            monitor.bind((0, 1))  # NETLINK_KOBJECT_UEVENT, kernel multicast
            monitor.setblocking(False)
        except OSError as exc:
            report(f"Kernel event monitor unavailable: {exc}")
            monitor = None

        def drain():
            if monitor is None:
                return False
            found = False
            while True:
                try:
                    data, sender = monitor.recvfrom(65536)
                except BlockingIOError:
                    return found
                except OSError as exc:
                    report(f"Event stream incomplete: {exc}")
                    return True
                if sender[0] == 0:
                    for item in event(data):
                        report(f"card0 kernel event {item}")
                        found = True

        count = 1 if args.pair else 6
        for trial in range(1, count + 1):
            check_console()
            report(f"Run {trial}/{count}")
            result = subprocess.run(["timeout", "-k", "5s", "120s", *cmd], env=env,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    text=True, errors="replace")
            output = result.stdout
            print(output, file=log, flush=True)
            valid = pair_passed(output) if args.pair else passed(output, card)
            failed = result.returncode != 0 or not valid
            if drain() or failed:
                if monitor is not None:
                    report("FAIL. Collecting possible delayed driver events for 20 seconds.")
                    for _ in range(20):
                        time.sleep(1)
                        drain()
                report(f"FAIL. Stopped at run {trial}. See {log_path}")
                return 1
        report(f"PASS: {count}/{count} offscreen runs. See {log_path}")
        return 0


if __name__ == "__main__":
    sys.exit(main())

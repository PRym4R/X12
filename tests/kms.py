"""Opt-in bochs-drm test. Requires root, debugfs and two idle VTs in a VM."""
from contextlib import ExitStack
import fcntl
import mmap
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import time

from socket_client import Client, SERVER
from virtual_input import create_device


def scanout():
    state = Path("/sys/kernel/debug/dri/0/state").read_text()
    fb = re.search(r"\bfb=(\d+)", state)
    mode = re.search(r'mode: "([^"]+)"', state)
    return (int(fb[1]), mode[1]) if fb and mode else (0, "")


def pixel(fb, x=380, y=280):
    # Query the active framebuffer independently using the Linux x86-64 ABI.
    with open("/dev/dri/card0", "r+b", buffering=0) as card:
        data = fcntl.ioctl(card, 0xC01C64AD, struct.pack("7I", fb, 0, 0, 0, 0, 0, 0))
        _, w, h, pitch, bits, _, handle = struct.unpack("7I", data)
        assert (w, h, bits) == (800, 600, 32) and handle
        info = fcntl.ioctl(card, 0xC01064B3, struct.pack("IIQ", handle, 0, 0))
        offset = struct.unpack("IIQ", info)[2]
        with mmap.mmap(card.fileno(), pitch*h, prot=mmap.PROT_READ, offset=offset) as view:
            # Stay inside the rectangle but clear of the initial pointer.
            return struct.unpack_from("I", view, y*pitch + x*4)[0] & 0xffffff


def wait(check):
    deadline = time.monotonic() + 10
    while not check():
        if time.monotonic() > deadline:
            raise RuntimeError(f"Scanout timeout: {scanout()}")
        time.sleep(0.05)


def visible(color):
    fb, mode = scanout()
    return mode == "800x600" and pixel(fb) == color


def check_patches(client, path):
    # Two adjacent one-pixel Presents must survive reuse of either page.
    for x, color in [(12, 0xFFB332), (13, 0x713388)]:
        client.call(3, 1, x, 12, 1, 1, color)
        client.call(8, 1, 1)
        wait(lambda: pixel(scanout()[0], 368+x, 280) == color)
    assert visible(0xFFB332)
    with ExitStack() as stack:
        upper = Client(stack, path)
        upper.call(2, 1, 4, 4)
        upper.call(7, 1, 380, 280, 4, 4)
        upper.call(3, 1, 0, 0, 4, 4, 0x55CA77)
        upper.call(8, 1, 1)
        wait(lambda: visible(0x55CA77))
        client.call(3, 1, 12, 12, 5, 1, 0xC74E57)
        client.call(8, 1, 1)
        wait(lambda: pixel(scanout()[0], 384, 280) == 0xC74E57)
        assert visible(0x55CA77)
    wait(lambda: visible(0xC74E57))
    assert pixel(scanout()[0], 379, 280) == 0x137BA5
    print("PASS: single-pixel updates, partial overlap and exposure after disconnect")


def check_flips(client, mouse):
    ids = [scanout()[0]]
    for color in (0x982313, 0x301845, 0xDA1197, 0x137BA5):
        client.call(3, 1, 0, 0, 64, 64, color)
        client.call(8, 1, 1)
        wait(lambda: visible(color))
        ids.append(scanout()[0])
    assert ids[0] != ids[1] and ids[2:] == ids[:-2], ids
    print("PASS: alternating DRM framebuffer IDs", ids)
    if mouse is None:
        return
    old = 300
    for new in (100, 480, 305, 310, 300):
        mouse.write(struct.pack("llHHi", 0, 0, 2, 1, new-old))
        mouse.write(bytes(24))
        # The old cursor may already cover the new tip on short movements.
        wait(lambda: scanout()[0] != ids[-1])
        current = scanout()[0]
        assert current == ids[-2]
        ids.append(current)
        for y in (100, 300, 305, 310, 480):
            expected = 0x137BA5 if 268 <= y < 332 else 0
            if new <= y < new + 16:
                expected = 0x101828
            assert pixel(current, 400, y) == expected, (new, y)
        old = new
    print("PASS: cursor-only flips restore both pages after jumps and overlapping moves")


with_input = sys.argv[1:] == ["--disposable-vm", "--ps2"]
with_mouse = sys.argv[1:] == ["--disposable-vm", "--cursor"]
if not __debug__ or (not with_input and not with_mouse and sys.argv[1:] != ["--disposable-vm"]):
    sys.exit("Run only with --disposable-vm and assertions enabled")
assert Path("/sys/class/tty/tty0/active").read_text().strip() == "tty1"
original = scanout()
assert original[1] == "1280x800" and original[0]
binary = os.environ.get("X12_KMS_SERVER", SERVER)
with tempfile.TemporaryDirectory() as tmp, open("/dev/tty1", "rb") as tty, ExitStack() as devices:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    args = [binary, "--kms", directory, "/dev/dri/card0", "800x600", "--vt", "1"]
    mouse = None
    if with_mouse:
        mouse, node = create_device()
        devices.callback(mouse.close)
        args += ["--mouse", node]
    if with_input:
        args += ["--mouse", "/dev/input/by-path/platform-i8042-serio-1-event-mouse",
                 "--keyboard", "/dev/input/by-path/platform-i8042-serio-0-event-kbd"]
    bad = args.copy()
    bad[4] = "801x601"
    assert subprocess.run(bad, timeout=8).returncode != 0
    assert scanout() == original and not path.exists()
    server = subprocess.Popen(args, stdin=subprocess.DEVNULL)
    try:
        wait(path.is_socket)
        # A second process cannot replace the active VT owner.
        rival = args.copy()
        rival[2] = Path(tmp) / "other"
        assert subprocess.run(rival, timeout=8).returncode != 0
        assert not rival[2].exists()
        with ExitStack() as stack:
            c = Client(stack, path)
            assert c.call(6) == (800, 600, 16, 16377)
            c.call(2, 1, 64, 64)
            c.call(7, 1, 368, 268, 64, 64)
            c.call(3, 1, 0, 0, 64, 64, 0x137BA5)
            c.call(8, 1, 1)
            wait(lambda: visible(0x137BA5))
            check_flips(c, mouse)
            check_patches(c, path)
            fcntl.ioctl(tty, 0x5606, 2)
            wait(lambda: Path("/sys/class/tty/tty0/active").read_text().strip() == "tty2")
            assert scanout() == original
            c.call(3, 1, 0, 0, 64, 64, 0xAC4219)
            c.call(8, 1, 1)
            fcntl.ioctl(tty, 0x5606, 1)
            wait(lambda: visible(0xAC4219))
    finally:
        server.terminate()
        server.wait(timeout=8)
        fcntl.ioctl(tty, 0x5606, 1)
    assert server.returncode == 0
    wait(lambda: scanout() == original)
    assert fcntl.ioctl(tty, 0x4B3B, bytes(4)) == bytes(4)
    print("PASS: invalid mode, KMS scanout pixels, VT release, repaint and restoration")

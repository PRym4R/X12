"""Opt-in scanout test for a disposable 1280x800 BGRX32 Linux VM."""
from contextlib import ExitStack
import os
import fcntl
import struct
import select
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from socket_client import Client, SERVER
from virtual_input import create_device


def paint(client, rgb):
    client.call(2, 1, 64, 64)
    client.call(3, 1, 0, 0, 64, 64, rgb)
    client.call(7, 1, 608, 368, 64, 64)
    client.call(8, 1, 1)
    client.call(1)


def expect(fb, rgb):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        pixel = os.pread(fb.fileno(), 3, 380 * 5120 + 620 * 4)
        if pixel == rgb.to_bytes(3, "little"):
            return
        time.sleep(0.05)
    raise AssertionError((pixel.hex(), hex(rgb)))


def switch(tty, number):
    fcntl.ioctl(tty, 0x5606, number)  # VT_ACTIVATE
    wait_active(number)


def wait_active(number):
    deadline = time.monotonic() + 5
    while Path("/sys/class/tty/tty0/active").read_text().strip() != f"tty{number}":
        if time.monotonic() >= deadline:
            raise RuntimeError("VT switch timed out")
        time.sleep(0.05)


def click(device, dx):
    for kind, code, value in [(2, 0, dx), (1, 272, 1), (0, 0, 0),
                              (1, 272, 0), (0, 0, 0)]:
        device.write(struct.pack("llHHi", 0, 0, kind, code, value))


def chord(*codes):
    for value, sequence in [(1, codes), (0, reversed(codes))]:
        for code in sequence:
            keys.write(struct.pack("llHHi", 0, 0, 1, code, value))
        keys.write(bytes(24))


def check_access():
    """Use an unused VT and synthetic devices in a disposable VM only."""
    import grp
    uid = 61012
    video = grp.getgrnam("video").gr_gid
    assert os.getuid() == 0
    assert Path("/sys/class/tty/tty0/active").read_text().strip() == "tty1"
    assert not any(p.stat().st_uid == uid for p in Path("/proc").glob("[0-9]*"))

    def child():
        os.setsid()
        fcntl.ioctl(0, 0x540E, 0)  # TIOCSCTTY, never steal a controlling tty
        os.setgroups([video])
        os.setgid(uid)
        os.setuid(uid)

    with ExitStack() as stack:
        tty = os.open("/dev/tty1", os.O_RDWR | os.O_NOCTTY)
        stack.callback(os.close, tty)
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        os.chown(directory, uid, uid)
        pointer, mouse_node = create_device()
        stack.callback(pointer.close)
        keys, key_node = create_device(True)
        stack.callback(keys.close)
        replacement, other_node = create_device(True, "-other")
        stack.callback(replacement.close)
        # Change only the disposable uinput nodes, never a real keyboard.
        for node in (mouse_node, key_node, other_node):
            assert (Path("/sys/class/input") / node.name / "device/name").read_text().startswith(
                f"x12-test-{os.getpid()}-")
            os.chown(node, uid, uid)
        alias = directory / "selected"
        alias.symlink_to(key_node)
        stack.callback(switch, tty, 1)
        switch(tty, 8)
        for scenario in ("unchanged", "replace", "revoke"):
            session = directory / scenario
            args = [SERVER, "--fbdev", session, "--vt", "8", "--mouse", mouse_node,
                    "--keyboard", alias]
            with os.fdopen(os.open("/dev/tty8", os.O_RDWR | os.O_NOCTTY), "r+b", buffering=0) as terminal:
                server = subprocess.Popen(args, stdin=terminal, stderr=subprocess.PIPE,
                                          preexec_fn=child, text=True)
            try:
                deadline = time.monotonic() + 8
                while not (session / "display.sock").is_socket():
                    if server.poll() is not None:
                        raise RuntimeError(server.stderr.read())
                    assert time.monotonic() < deadline
                    time.sleep(0.05)
                assert session.stat().st_uid == uid
                assert session.stat().st_mode & 0o777 == 0o700
                switch(tty, 1)
                if scenario == "replace":
                    alias.unlink()
                    alias.symlink_to(other_node)
                if scenario == "revoke":
                    os.chmod(key_node, 0)
                switch(tty, 8)
                if scenario == "unchanged":
                    time.sleep(1)
                    with key_node.open("rb") as witness:
                        try:
                            fcntl.ioctl(witness, 0x40044590, 1)
                        except OSError as err:
                            assert err.errno == 16
                        else:
                            raise AssertionError("Keyboard not reacquired")
                    server.terminate()
                    assert server.wait(timeout=5) == 0
                else:
                    assert server.wait(timeout=5) != 0
                    error = server.stderr.read()
                    assert ("Input device changed" if scenario == "replace" else "Permission denied") in error, error
                    alias.unlink()
                    alias.symlink_to(key_node)
                with os.fdopen(os.open("/dev/tty8", os.O_RDONLY | os.O_NOCTTY), "rb") as restored:
                    assert fcntl.ioctl(restored, 0x4B3B, bytes(4)) == bytes(4)
                print("PASS: unprivileged VT input", scenario)
            finally:
                server.terminate()
                server.wait(timeout=5)


if sys.argv[1:] == ["--disposable-vm", "--access"]:
    check_access()
    sys.exit(0)

def wait_log(message):
    deadline = time.monotonic() + 8
    while message not in log.read_text():
        if server.poll() is not None or time.monotonic() > deadline:
            raise AssertionError((message, log.read_text()))
        time.sleep(0.05)


hotplug = sys.argv[1:] == ["--disposable-vm", "--hotplug"]
keyboard = hotplug or sys.argv[1:] == ["--disposable-vm", "--vt", "--mouse", "--keyboard"]
mouse = keyboard or sys.argv[1:] == ["--disposable-vm", "--vt", "--mouse"]
vt = mouse or sys.argv[1:] == ["--disposable-vm", "--vt"]
if not vt and sys.argv[1:] != ["--disposable-vm"]:
    sys.exit("This test overwrites /dev/fb0. Use --disposable-vm in an idle test VM.")
for field, value in [("virtual_size", "1280,800"), ("bits_per_pixel", "32"), ("stride", "5120")]:
    if (Path("/sys/class/graphics/fb0") / field).read_text().strip() != value:
        sys.exit(f"Unexpected framebuffer {field}")

with tempfile.TemporaryDirectory() as tmp, open("/dev/fb0", "rb") as fb:
    directory = Path(tmp) / "display"
    path = directory / "display.sock"
    args = [SERVER, "--fbdev", directory]
    if vt:
        assert Path("/sys/class/tty/tty0/active").read_text().strip() == "tty1"
        tty = os.open("/dev/tty1", os.O_RDWR | os.O_NOCTTY)
        before = fcntl.ioctl(tty, 0x5601, bytes(8))
        assert subprocess.run(args + ["--vt", "2"], timeout=5).returncode != 0
        args += ["--vt", "1"]
        if mouse:
            device, node = create_device()
            args += ["--mouse", node]
        if keyboard:
            keys, key_node = create_device(True)
            args += ["--keyboard", key_node]
    if hotplug:
        pointer_link = Path(tmp) / "pointer"
        key_link = Path(tmp) / "keyboard"
        pointer_link.symlink_to(node)
        key_link.symlink_to(key_node)
        args[-3], args[-1] = pointer_link, key_link
    log = Path(tmp) / "server.log"
    with log.open("w") as output:
        server = subprocess.Popen(args, stdin=subprocess.DEVNULL,
                                  stderr=output if hotplug else None)
    try:
        deadline = time.monotonic() + 8
        while not path.is_socket():
            if server.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError("No display socket")
            time.sleep(0.05)
        with ExitStack() as first:
            client = Client(first, path, max_side=1280)
            assert client.call(6) == (1280, 800, 16, 16377)
            client.call(2, 2, 1280, 1280, error=3)
            client.call(2, 2, 1280, 800)
            client.call(3, 2, 1279, 799, 1, 1, 0xCD9132)
            client.call(7, 2, 0, 0, 1280, 800)
            client.call(8, 2, 2)
            assert client.call(10, 1279, 799, 1, 1) == (0xCD9132,)
            deadline = time.monotonic() + 8
            while os.pread(fb.fileno(), 3, 799 * 5120 + 1279 * 4) != bytes.fromhex("3291cd"):
                assert time.monotonic() < deadline, "Missing native bottom-right pixel"
                time.sleep(0.05)
            client.call(10, 1280, 799, 1, 1, error=2)
            client.call(5, 2)
            paint(client, 0x137BA5)
            expect(fb, 0x137BA5)
            if mouse:
                client.call(11, 1, 9 if keyboard else 1, 0)
                if keyboard:
                    chord(30)
                    assert not select.select([client.sock], [], [], 0.3)[0]
                click(device, 5)
                client.event(1, (1, 37, 32))
                if keyboard:
                    with key_node.open("rb") as observer:
                        chord(42, 30)
                        client.event(2, (1, 30, 3))
                        assert not select.select([observer], [], [], 0.1)[0]
            if vt:
                assert int.from_bytes(fcntl.ioctl(tty, 0x4B3B, bytes(4)), "little") == 1
                if keyboard:
                    chord(29, 56, 60)
                    wait_active(2)
                    with key_node.open("rb") as observer:
                        chord(42)
                        assert select.select([observer], [], [], 2)[0]
                else:
                    switch(tty, 2)
                if mouse:
                    with node.open("rb") as witness:
                        click(device, 9)
                        assert select.select([witness], [], [], 2)[0]
                        assert not select.select([client.sock], [], [], 0.3)[0]
            with ExitStack() as second:
                paint(Client(second, path, v02=True, max_side=1280), 0xAC4219)
                if vt:
                    time.sleep(1)
                    assert os.pread(fb.fileno(), 3, 400 * 5120 + 640 * 4) != bytes.fromhex("1942ac")
                    switch(tty, 1)
                expect(fb, 0xAC4219)
            expect(fb, 0x137BA5)
            if mouse:
                click(device, -3)
                client.event(1, (1, 34, 32))
                print("PASS: evdev motion, click, VT release and no background replay")
                if hotplug:
                    device.close()
                    wait_log("Disconnected mouse")
                    chord(30)
                    client.event(2, (1, 30, 1))
                    pointer_link.unlink()
                    server.send_signal(35)
                    wait_log("Cannot reconnect mouse")
                    device, node = create_device(False, "-next")
                    pointer_link.symlink_to(node)
                    click(device, 4)
                    assert not select.select([client.sock], [], [], 0.3)[0]
                    server.send_signal(35)
                    wait_log("Reconnected mouse")
                    click(device, 1)
                    client.event(1, (1, 35, 32))
                    keys.close()
                    wait_log("Disconnected keyboard")
                    click(device, 1)
                    client.event(1, (1, 36, 32))
                    keys, key_node = create_device(True, "-next")
                    key_link.unlink()
                    key_link.symlink_to(key_node)
                    server.send_signal(35)
                    wait_log("Reconnected keyboard")
                    print("PASS: independent loss, failed retry, explicit device replacement")
                if keyboard:
                    chord(30)
                    client.event(2, (1, 30, 1))
                    with ExitStack() as text_stack:
                        editor = Client(text_stack, path, features=8192 | 2)
                        paint(editor, 0x985432)
                        editor.call(11, 1, 64 | 1)
                        click(device, 1)
                        editor.event(1, (1, 37 if hotplug else 35, 32))
                        chord(56, 40)
                        editor.text(1, 1, "´", 2, 2)
                        chord(18)
                        editor.text(2, 1, "é")
                        chord(56, 57)
                        chord(42, 30)
                        editor.text(2, 1, "Ф")
                        print("PASS: evdev acute composition and Russian layout")
                    with ExitStack() as state_stack:
                        state = Client(state_stack, path, features=16384 | 2)
                        paint(state, 0x452387)
                        state.call(11, 1, 128 | 8 | 1)
                        click(device, 1)
                        pos = (1, 38 if hotplug else 36, 32)
                        state.event(8, pos)
                        state.event(1, pos)
                        state.event(7, pos)
                        chord(42, 30)
                        state.event(2, (1, 42, 3))
                        state.event(2, (1, 30, 3))
                        state.event(6, (1, 30, 2))
                        state.event(6, (1, 42, 0))
                        device.write(struct.pack("llHHi", 0, 0, 2, 8, -1))
                        device.write(bytes(24))
                        state.event(9, (1, 0, 0xffffffff))
                        print("PASS: evdev hover, button up, modifier ordering and wheel")
                        # Switch consoles while both devices are held. The old
                        # client must get exactly one terminal event per press.
                        device.write(struct.pack("llHHi", 0, 0, 1, 272, 1))
                        device.write(bytes(24))
                        state.event(1, pos)
                        keys.write(struct.pack("llHHi", 0, 0, 1, 30, 1))
                        keys.write(bytes(24))
                        state.event(2, (1, 30, 1))
                        switch(tty, 2)
                        state.event(6, (1, 30, 0))
                        state.event(7, pos)
                        switch(tty, 1)
                        expect(fb, 0x452387)
                        for dev, code in [(device, 272), (keys, 30)]:
                            dev.write(struct.pack("llHHi", 0, 0, 1, code, 0))
                            dev.write(bytes(24))
                        chord(30)
                        state.event(2, (1, 30, 1))
                        state.event(6, (1, 30, 0))
                        print("PASS: held controls released across VT switch without duplicate ups")
                    chord(29, 56, 1)
                    assert server.wait(timeout=5) == 0
                    print("PASS: keyboard focus, exclusive grab, Shift, VT switch and exit")
        print("PASS: standalone fbdev, mixed clients, visible stacking and disconnect")
    finally:
        server.terminate()
        server.wait(timeout=5)
        if mouse:
            device.close()
        if keyboard:
            keys.close()
        if vt:
            switch(tty, 1)
            assert server.returncode == 0
            assert fcntl.ioctl(tty, 0x5601, bytes(8)) == before
            assert fcntl.ioctl(tty, 0x4B3B, bytes(4)) == bytes(4)
            os.close(tty)
            print("PASS: VT release, background suppression, repaint and text restoration")

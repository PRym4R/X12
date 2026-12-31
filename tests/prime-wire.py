"""Opt-in VirtIO KMS wire test. Run over SSH in a disposable guest only."""
from pathlib import Path
import fcntl
import os
import re
import select
import struct
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from socket_client import Client

if not __debug__ or sys.argv[1:] not in (["--disposable-vm"], ["--disposable-vm", "--capture"],
                                         ["--disposable-vm", "--acquire"], ["--disposable-vm", "--release"],
                                         ["--disposable-vm", "--combined"], ["--disposable-vm", "--async"],
                                         ["--disposable-vm", "--retained"]):
    sys.exit("Run with assertions enabled and --disposable-vm [--capture | --acquire | --release | --combined | --async | --retained]")

def vgem_fence(stack):
    # Linux x86-64 DRM dumb buffer, PRIME export, VGEM_FENCE_ATTACH,
    # DMA_BUF_IOCTL_EXPORT_SYNC_FILE. This is a controllable producer fence.
    assert Path("/sys/kernel/debug/dri/1/name").read_text().startswith("vgem ")
    vg = os.open("/dev/dri/card1", os.O_RDWR)
    stack.callback(os.close, vg)

    def ioctl(fd, op, fmt, *args):
        return struct.unpack(fmt, fcntl.ioctl(fd, op, struct.pack(fmt, *args)))

    handle = ioctl(vg, 0xc02064b2, "6IQ", 32, 32, 32, 0, 0, 0, 0)[4]
    dma = ioctl(vg, 0xc00c642d, "IIi", handle, os.O_CLOEXEC | os.O_RDWR, -1)[2]
    stack.callback(os.close, dma)
    key = ioctl(vg, 0xc0106441, "4I", handle, 1, 0, 0)[2]
    fence = ioctl(dma, 0xc0086202, "Ii", 1, -1)[1]
    stack.callback(os.close, fence)
    return fence, lambda: ioctl(vg, 0x40086442, "II", key, 0)

def waiting(pid):
    for entry in Path(f"/proc/{pid}/fd").iterdir():
        try:
            if os.readlink(entry) == "anon_inode:sync_file":
                return True
        except FileNotFoundError:
            pass
    return False

def current():
    state = Path("/sys/kernel/debug/dri/0/state").read_text()
    match = re.search(r"\bfb=(\d+)", state)
    return int(match[1]) if match else 0

def wait(check):
    deadline = time.monotonic() + 12
    while not check():
        assert time.monotonic() < deadline, "KMS state timeout"
        time.sleep(0.05)

assert Path("/sys/class/tty/tty0/active").read_text().strip() == "tty1"
original = current()
assert original
with tempfile.TemporaryDirectory() as tmp, open("/dev/tty1", "rb") as tty, ExitStack() as resources:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = subprocess.Popen(["target/debug/x12-server", "--kms", directory,
                               "/dev/dri/card0", "800x600", "--vt", "1"],
                              env=dict(os.environ, X12_PRIME="virtio", X12_OUTPUT_SCALE="1/1"))
    try:
        wait(path.is_socket)
        with ExitStack() as stack:
            plain = Client(stack, path, v02=True)
            plain.call(31, 1, error=1)
            plain.call(32, 1, error=1)
            probe = Client(stack, path, features=131072)
            probe.call(33, 1, error=1)
            probe.call(34, 1, error=1)
            probe.call(35, 1, error=1)
            probe.call(36, 1, error=1)
            probe.call(37, 1, error=1)
            for op in (38, 39, 40):
                probe.call(op, 1, error=1)
            if "--retained" in sys.argv:
                names = Client(stack, path, features=131072 | 262144 | 8388608)
                names.call(38, 1, 800, 600, 1, 3200, 0, 0, error=2)
                names.call(39, 1, 1, 1, error=4)
                names.call(40, 0, error=2)
                names.call(40, 1, error=4)
            probe.call(31, 1, 800, 600, 1, 3200, 0, 0, error=2)
            probe.call(32, 1, 0, error=2)
            probe.call(32, 1, error=4)
        args = ["target/prime-client", path]
        passed = ()
        if "--retained" in sys.argv:
            args.append("retained")
        if "--async" in sys.argv:
            args.append("async")
        if "--release" in sys.argv or "--combined" in sys.argv:
            args.append("release")
        if "--acquire" in sys.argv or "--combined" in sys.argv:
            fence, signal = vgem_fence(resources)
            passed = (fence,)
            args.append(str(fence))
        client = subprocess.Popen(args, pass_fds=passed, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, bufsize=0)
        try:
            previous = 0
            with ExitStack() as stack:
                other = Client(stack, path, v02=True)
                for index, line in enumerate(("PRIME 0", "PRIME 1", "SOFTWARE", "PRIME 0",
                                              "OVERLAP", "COMPOSED", "PRIME 1", "PAUSED", "PRIME 0")):
                    if index == 1 and passed:
                        assert select.select([client.stdout], [], [], 10)[0]
                        assert client.stdout.readline() == b"TIMEOUT\n"
                        assert current() == previous and not waiting(server.pid)
                        client.stdin.write(b"\n")
                        wait(lambda: waiting(server.pid))
                        other.call(1)
                        assert current() == previous
                        assert not select.select([client.stdout], [], [], 0.1)[0]
                        signal()
                        print("PASS: acquire timeout, unchanged scanout and independent Sync")
                    assert select.select([client.stdout], [], [], 15)[0], line
                    assert client.stdout.readline().decode().strip() == line
                    if line == "COMPOSED":
                        # Ordinary Present confirms submission before the flip.
                        wait(lambda: current() not in (0, previous))
                    fb = current()
                    assert fb and fb != previous
                    previous = fb
                    print(line, flush=True)
                    if "--capture" in sys.argv:
                        time.sleep(3)
                    if index == 3:
                        other.call(2, 1, 160, 120)
                        other.call(3, 1, 0, 0, 160, 120, 0xff8833)
                        other.call(7, 1, 40, 40, 160, 120)
                        other.call(8, 1, 1)
                    if line == "COMPOSED":
                        other.call(9, 1)
                    if index == 6:
                        fcntl.ioctl(tty, 0x5606, 2)
                        wait(lambda: Path("/sys/class/tty/tty0/active").read_text().strip() == "tty2")
                    if line == "PAUSED":
                        assert current() == original
                        fcntl.ioctl(tty, 0x5606, 1)
                        wait(lambda: current() not in (0, original))
                    client.stdin.write(b"\n")
                assert client.wait(timeout=10) == 0
                wait(lambda: current() not in (0, previous))
        finally:
            if client.poll() is None:
                client.kill()
                client.wait()
    finally:
        server.terminate()
        server.wait(timeout=10)
        fcntl.ioctl(tty, 0x5606, 1)
    wait(lambda: current() == original)
    print("PASS: PRIME release on replacement, end, overlap, VT pause and disconnect")

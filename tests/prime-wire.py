"""Opt-in VirtIO KMS wire test. Run over SSH in a disposable guest only."""
from pathlib import Path
import os
import re
import select
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from socket_client import Client

if not __debug__ or sys.argv[1:] not in (["--disposable-vm"], ["--disposable-vm", "--capture"]):
    sys.exit("Run with assertions enabled and --disposable-vm [--capture]")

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
with tempfile.TemporaryDirectory() as tmp:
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
            probe.call(31, 1, 800, 600, 1, 3200, 0, 0, error=2)
            probe.call(32, 1, 0, error=2)
            probe.call(32, 1, error=4)
        client = subprocess.Popen(["target/prime-client", path], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, bufsize=0)
        try:
            previous = 0
            for line in ("PRIME 0", "PRIME 1", "SOFTWARE", "PRIME 0"):
                assert select.select([client.stdout], [], [], 15)[0], line
                assert client.stdout.readline().decode().strip() == line
                fb = current()
                assert fb and fb != previous
                previous = fb
                print(line, flush=True)
                if "--capture" in sys.argv:
                    time.sleep(3)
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
    wait(lambda: current() == original)
    print("PASS: independent client, PRIME replacement, end, disconnect and CRTC restore")

"""Linux Unix-socket isolation, resource ceilings and operator disconnect."""
from contextlib import ExitStack
from pathlib import Path
import select
import socket
import struct
import subprocess
import tempfile
import time

from socket_client import Client, HEADER, SERVER


def after_disconnect(stack, path, timeout):
    # The session can disappear before its writer drops the admission token.
    deadline = time.monotonic() + timeout
    while True:
        with ExitStack() as attempt:
            try:
                client = Client(attempt, path)
            except (EOFError, ConnectionResetError, BrokenPipeError):
                if time.monotonic() >= deadline:
                    raise
            else:
                stack.enter_context(attempt.pop_all())
                return client
        time.sleep(0.05)


def command(text, expected="Input processed"):
    print(text, file=server.stdin, flush=True)
    while True:
        line = server.stderr.readline().strip()
        if not line.startswith("Session "):
            assert line == expected, (line, expected)
            return


def rss_kib():
    for line in Path(f"/proc/{server.pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    raise AssertionError("missing Linux RSS")


def closed(sock):
    sock.settimeout(3)
    try:
        assert sock.recv(1) == b""
    except ConnectionResetError:
        pass


def still_live(color):
    active.call(3, 1, 0, 0, 1, 1, color)
    active.call(8, 1, 1)
    active.call(1)
    assert active.pixel() == color
    command("press 0 0")
    active.event(1, (1, 0, 0))
    command("space")
    active.event(2, (1, 57, 1))


with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    directory = Path(tmp) / "display"
    path = directory / "display.sock"
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin"],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        active = Client(stack, path)
        active.paint(1)
        active.call(11, 1, 3, 0)
        victim = Client(stack, path)
        victim.paint(2)
        victim.call(11, 1, 3, 0)
        command("press 0 0")
        victim.event(1, (1, 0, 0))
        others = [Client(stack, path) for _ in range(6)]
        with socket.socket(socket.AF_UNIX) as ninth:
            ninth.connect(str(path))
            closed(ninth)
        command("kick 0", "Unknown session")
        command(f"kick {victim.namespace}", "Disconnect requested")
        closed(victim.sock)
        deadline = time.monotonic() + 3
        while True:
            command("press 0 0")
            if select.select([active.sock], [], [], 0.1)[0]:
                break
            assert time.monotonic() < deadline
        active.event(1, (1, 0, 0))
        command(f"kick {victim.namespace}", "Unknown session")
        still_live(2)
        slow = after_disconnect(stack, path, 3)
        assert slow.namespace != victim.namespace
        slow.call(4, 1, 0, 0, error=4)
        slow.call(2, 1, 1024, 1024)
        slow.call(2, 2, 1, 1, error=3)
        slow.call(5, 1)
        for i in range(16):
            slow.call(7, i + 1, 100, 100, 128, 120)
        slow.call(7, 17, 100, 100, 1, 1, error=3)
        slow.call(2, 1, 128, 120)
        slow.call(8, 1, 1)
        slow.call(11, 1, 3, 0)
        before = rss_kib()
        # 512 requests would generate 30 MiB of replies if queued without bounds.
        body = struct.pack(">4I", 100, 100, 128, 120)
        slow.sock.sendall(b"".join(
            HEADER.pack(b"X12\x01", 44, 0, 0, 10, slow.seq+i, 0) + body
            for i in range(1, 513)))
        time.sleep(0.4)
        still_live(3)
        growth = rss_kib() - before
        assert growth < 16 * 1024, growth
        # Pressure the shared reply/event queue without consuming any replies.
        command("press 101 101")
        for _ in range(100):
            command("space")
        still_live(4)
        # No reads from slow until the server has dropped its namespace.
        replacement = after_disconnect(stack, path, 9)
        assert replacement.namespace != slow.namespace
        replacement.call(4, 1, 0, 0, error=4)
        still_live(5)
        print(f"PASS: eight sessions, kick, cleanup, stalled reader, live peer, RSS delta {growth} KiB")
    finally:
        server.terminate()
        server.wait(timeout=5)

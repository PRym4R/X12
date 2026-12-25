"""Exercise real sockets with an independent, trusted input source."""
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path
from socket_client import Client, SERVER


def send(command):
    server.stdin.write(command + "\n")
    server.stdin.flush()
    assert server.stderr.readline().strip() == "Input processed"


with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin"],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        with ExitStack() as stack:
            modern = Client(stack, path, v02=True)
            modern.paint(1)
            modern.call(11, 1, 1, 0, error=2)
            modern.call(11, 1, 32, error=2)
            modern.call(11, 1, 1)
            send("press 0 0")
            modern.event(1, (1, 0, 0))
            modern.call(9, 1)
            modern.call(5, 1)
            modern.call(2, 1, 8, 8)
            modern.call(7, 1, 0xfffffffd, 0xfffffffe, 8, 8)
            modern.call(8, 1, 1)
            modern.call(11, 1, 1)
            send("press 0 0")
            modern.event(1, (1, 3, 2))
            send("press 4 5")
            modern.event(1, (1, 7, 7))
            send("press 5 6")
            modern.call(1)
            modern.call(9, 1)
            a = Client(stack, path)
            b = Client(stack, path)
            for c in (a, b):
                c.call(2, 1, 40, 40)
            a.call(7, 99, 0, 0, 40, 40)
            a.call(8, 99, 1)
            b.call(11, 99, 3, 0, error=4)
            a.call(11, 99, 3, 4)
            a.call(11, 99, 64, 0, error=2)
            a.call(11, 99, 3, 41, error=2)
            b.call(7, 99, 20, 10, 40, 40)
            b.call(8, 99, 1)
            send("press 24 16")
            send("space")
            a.call(1)
            b.call(1)
            b.call(11, 99, 1, 0)
            send("press 24 16")
            b.event(1, (99, 4, 6))
            send("space")
            b.call(1)
            send("press 1 1")
            send("release")
            send("space")
            a.event(2, (99, 57, 1))
            send("press 24 16")
            a.event(1, (99, 24, 16))
            a.call(11, 99, 0, 0)
            send("space")
            a.call(1)
            a.call(11, 99, 2, 0)
            send("press 8 8")
            send("space")
            a.event(2, (99, 57, 1))
            a.call(9, 99)
            a.call(7, 99, 0, 0, 40, 40)
            a.call(8, 99, 1)
            a.call(11, 99, 2, 0)
            send("space")
            a.call(1)
            b.call(1)
            a.call(11, 99, 6, 0)
            send("press 8 8")
            send("grow")
            a.event(3, (99, 72, 60))
            send("grow")
            a.call(5, 1)
            a.call(2, 1, 72, 60)
            a.call(3, 1, 0, 0, 72, 60, 0x123456)
            assert a.call(10, 71, 59, 1, 1) == (0,)
            a.call(8, 99, 1)
            assert a.call(10, 71, 59, 1, 1) == (0x123456,)
            send("grow")
            a.event(3, (99, 104, 80))
            a.call(11, 99, 2, 0)
            a.call(5, 1)
            a.call(2, 1, 104, 80)
            a.call(8, 99, 1, error=2)
            assert a.call(10, 71, 59, 1, 1) == (0x123456,)
    finally:
        server.terminate()
        server.wait(timeout=5)
print("PASS: input masks, owner checks, occlusion, focus, unsubscribe and ID reuse")

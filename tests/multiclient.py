import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path
import socket
from socket_client import Client, SERVER

with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = subprocess.Popen([SERVER, "--listen", directory], stderr=subprocess.PIPE)
    try:
        deadline = time.monotonic() + 5
        while not path.exists():
            assert server.poll() is None and time.monotonic() < deadline
            time.sleep(0.01)
        assert directory.stat().st_mode & 0o777 == 0o700
        with ExitStack() as stack:
            a = Client(stack, path)
            b = Client(stack, path)
            assert a.namespace != b.namespace
            a.paint(0xFE7711)
            assert b.pixel() == 0
            b.call(9, 1, error=4)
            b.call(4, 1, 0, 0, error=4)
            b.paint(0xAACCFF)
            assert a.pixel() == 0xFE7711 and b.pixel() == 0xAACCFF
            b.sock.sendall(b"X12")
            assert a.pixel() == 0xFE7711
            b.sock.shutdown(socket.SHUT_WR)
            assert b.sock.recv(1) == b""
            c = Client(stack, path)
            assert c.namespace not in (a.namespace, b.namespace)
            assert c.pixel() == 0
            c.paint(0x123456)
            a.sock.close()
            assert c.pixel() == 0x123456
    finally:
        server.terminate()
        server.wait(timeout=5)
        server.stderr.close()
print("PASS: concurrent namespaces, private readback, interrupted request, reconnect")


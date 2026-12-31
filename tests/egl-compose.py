"""Drive the display loop in the Rust test binary with a file-backed output."""
from contextlib import ExitStack
import fcntl
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from socket_client import Client


def wait_for(check):
    deadline = time.monotonic() + 15
    while not check():
        assert server.poll() is None and time.monotonic() < deadline, log.read_text()
        time.sleep(0.02)


assert __debug__
with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    root = Path(tmp)
    log = root / "server.log"
    env = dict(os.environ, X12_TEST_EGL_DIRECTORY=tmp, X12_EGL_COMPOSE="surfaceless",
               LIBGL_ALWAYS_SOFTWARE="1", X12_OUTPUT_SCALE="1/1")
    node = os.environ.get("X12_EGL_TEST_NODE")
    if node:
        env.pop("LIBGL_ALWAYS_SOFTWARE")
        env.pop("X12_PRIME", None)
        env.update(X12_EGL_COMPOSE=node, X12_EGL_IMPORT="linear")
    server = stack.enter_context(subprocess.Popen(
        [sys.argv[1], "--exact", "display::compositor::egl_socket_output", "--nocapture"],
        env=env, stderr=stack.enter_context(log.open("w"))))
    stack.callback(server.terminate)
    path = root / "session/display.sock"
    wait_for(path.is_socket)
    output = stack.enter_context((root / "pixels").open("rb", buffering=0))

    if node:
        lower = Client(stack, path)
        lower.call(2, 1, 63, 17)
        lower.call(3, 1, 0, 0, 63, 17, 0x123456)
        lower.call(7, 1, 0, 0, 63, 17)
        lower.call(8, 1, 1)
        background = bytes((0x56, 0x34, 0x12, 0)) * 63
        def restored():
            return all(os.pread(output.fileno(), 252, y * 2560) == background for y in range(17))

        wait_for(restored)
        try:
            subprocess.run([os.environ["X12_EGL_TEST_CLIENT"], path, node, root / "pixels"],
                           check=True, timeout=30)
            wait_for(restored)
        finally:
            messages = log.read_text()
            print(messages, file=sys.stderr)
        assert "X12 EGL compositor:" in messages and "EGL draw failed" not in messages
        assert "EGL layers=2" in messages
        assert not any(name in messages.lower() for name in ("llvmpipe", "softpipe", "swrast"))
        print("PASS: GBM import, buffer reuse, two-window composition and disconnect")
        sys.exit(0)

    def row():
        return os.pread(output.fileno(), 1024, 2560 * 20 + 4 * 10)

    lower = Client(stack, path)
    lower.call(2, 1, 256, 1)
    lower.call(3, 1, 0, 0, 256, 1, 0xff)
    lower.call(7, 1, 10, 20, 256, 1)
    lower.call(8, 1, 1)
    blue = bytes((255, 0, 0, 0)) * 256
    wait_for(lambda: row() == blue)
    with ExitStack() as peer:
        upper = Client(peer, path, features=256 | 512 | 1024 | 16777216)
        upper.call(2, 1, 256, 1)
        upper.call(7, 1, 10, 20, 256, 1)
        upper.call(18, 1, 0, 0, 256, 1, 2,
                   pixels=b"".join(bytes((0, 0, 255, a)) for a in range(256)))
        upper.call(8, 1, 1)
        expected = b"".join(bytes((255 - a, 0, a, 0)) for a in range(256))
        wait_for(lambda: row() == expected)
        assert lower.call(10, 10, 20, 256, 1) == (0xff,) * 256
        lower.call(41, 1, 256, 1, 1024, error=1)
        upper.call(41, 1, 256, 1, 1024, error=2)
        with os.fdopen(os.memfd_create("egl", os.MFD_ALLOW_SEALING), "w+b", buffering=0) as buf:
            buf.write(b"".join(bytes((0, 255, 0, a)) for a in range(256)))
            fd = buf.fileno()
            upper.call(41, 1, 256, 1, 1024, fds=(fd,), error=2)
            fcntl.fcntl(fd, fcntl.F_ADD_SEALS, 0x0f)
            upper.call(41, 1, 256, 1, 1020, fds=(fd,), error=2)
            upper.call(41, 2, 256, 1, 1024, fds=(fd,), error=4)
            upper.call(41, 1, 256, 1, 1024, fds=(fd,))
        expected = b"".join(bytes((255 - a, a, 0, 0)) for a in range(256))
        wait_for(lambda: row() == expected)
        assert upper.call(10, 10, 20, 256, 1) == tuple(a << 8 for a in range(256))
        assert lower.call(10, 10, 20, 256, 1) == (0xff,) * 256
        lower.call(3, 1, 0, 0, 256, 1, 0xff0000)
        lower.call(8, 1, 1)
        expected = b"".join(bytes((0, a, 255 - a, 0)) for a in range(256))
        wait_for(lambda: row() == expected)
        # Update just one pixel of the imported window, preserving the rest.
        upper.call(3, 1, 17, 0, 1, 1, 0x123456)
        upper.call(25, 1, 1, 256, 1, 1, 1, 17, 0, 1, 1)
        expected = expected[:68] + bytes((0x56, 0x34, 0x12, 0)) + expected[72:]
        wait_for(lambda: row() == expected)
    wait_for(lambda: row() == bytes((0, 0, 255, 0)) * 256)
    messages = log.read_text()
    assert "X12 EGL compositor:" in messages and "EGL draw failed" not in messages, messages
    # Two initial CPU uploads. Core 41 writes its own packed GPU copy.
    # One full background replacement and a four-byte foreground edit.
    assert "EGL layers=2 uploads=2" in messages, messages
    assert "EGL layers=2 uploads=3" in messages, messages
    assert "EGL layers=2 uploads=4 bytes=3076 output_pixels=1" in messages.splitlines(), messages
    assert "EGL layers=1 uploads=4 bytes=3076 output_pixels=256" in messages.splitlines(), messages
    assert "uploads=5" not in messages, messages
    if client := os.environ.get("X12_EGL_TEST_CLIENT"):
        subprocess.run([client, path, "--fixture"], check=True, timeout=15)

"""Compare every pixel of a multi-frame upload with a sealed local transfer."""
import fcntl
import mmap
import os
import platform
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path
from socket_client import Client, SERVER

if platform.system() != "Linux" or platform.machine() != "x86_64":
    raise SystemExit(0)

with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = stack.enter_context(subprocess.Popen(
        [SERVER, "--listen", directory], stderr=subprocess.PIPE))
    stack.callback(server.terminate)
    assert server.stderr.readline().strip() == b"Ready"
    a = Client(stack, path, features=8)
    b = Client(stack, path, features=24)
    w, h = 257, 120
    for c in (a, b):
        c.call(2, 1, w, h)
        c.call(7, 1, 0, 0, w, h)
        c.call(3, 1, 0, 0, w, h, 0x112233)
    rgb = bytes((i * 17 + i // 53) % 256 for i in range(255 * 118 * 3))
    rect = (1, 1, 1, 255, 118)
    for i in range(2):
        n = len(rgb) // 2
        a.call(13, 1, 1, 1 + i * 59, 255, 59, pixels=rgb[i*n:(i+1)*n])
    fd = os.memfd_create("pixels", os.MFD_ALLOW_SEALING)
    stack.callback(os.close, fd)
    assert os.write(fd, rgb) == len(rgb)
    for count in (2, 3):
        bad = Client(stack, path, features=24)
        try:
            bad.call(14, *rect, fds=[fd] * count)
        except (EOFError, ConnectionResetError, BrokenPipeError):
            pass
        else:
            raise AssertionError("extra descriptors accepted")
        bad.sock.close()
    b.call(14, *rect, error=1)
    b.call(14, *rect, fds=[fd], error=2)
    assert b.call(4, 1, 1, 1) == (0x112233,)
    fcntl.fcntl(fd, fcntl.F_ADD_SEALS, fcntl.F_SEAL_WRITE | fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_GROW)
    a.call(14, *rect, error=1, fds=[fd])
    b.call(14, 1, 0, 0, 1, 1, error=2, fds=[fd])
    b.call(14, 1, 3, 1, 255, 118, error=2, fds=[fd])
    b.call(14, 2, *rect[1:], error=4, fds=[fd])
    assert b.call(4, 1, 1, 1) == (0x112233,)
    b.call(14, *rect, fds=[fd])
    for c in (a, b):
        c.call(8, 1, 1)
    for y in (0, 60):
        args = (10, 0, y, w, 60)
        pixels = a.call(*args)
        assert pixels == b.call(*args) and len(pixels) == w * 60
        for i, color in enumerate(pixels):
            row, x = divmod(i, w)
            j = ((row + y - 1) * 255 + x - 1) * 3
            expected = int.from_bytes(rgb[j:j+3], "big") if 0 < x < 256 and 0 < row+y < 119 else 0x112233
            assert color == expected
    for entry in Path(f"/proc/{server.pid}/fd").iterdir():
        assert "memfd:pixels" not in str(entry.resolve())
    assert "memfd:pixels" not in Path(f"/proc/{server.pid}/maps").read_text()
    c = Client(stack, path, features=40)
    c.call(2, 1, w, h)
    c.call(16, *rect, error=4)
    c.call(15, *rect, error=1)
    c.call(15, *rect, fds=[fd], error=2)
    for n in (3, 12):
        with os.fdopen(os.memfd_create("slot", os.MFD_ALLOW_SEALING), "w+b") as buf:
            buf.truncate(n)
            with mmap.mmap(buf.fileno(), n) as data:
                data[:] = bytes(range(n))
                fcntl.fcntl(buf, fcntl.F_ADD_SEALS, 0x17)
                region = (1, 0, 0, n//3, 1)
                c.call(15, *region, fds=[buf.fileno()])
                data[:3] = b"abc"
                assert c.call(4, 1, 0, 0) == (0x000102,)
                c.call(16, 1, 0, 0, 2, 1, error=2)
                c.call(16, *region)
                assert c.call(4, 1, 0, 0) == (0x616263,)
                assert Path(f"/proc/{server.pid}/maps").read_text().count("memfd:slot") == 1
    d = Client(stack, path, features=288)
    d.call(2, 1, 256, 1)
    d.call(7, 1, 0, 0, 256, 1)
    d.call(3, 1, 0, 0, 256, 1, 0xff)
    d.call(8, 1, 1)
    d.call(7, 2, 0, 0, 256, 1)
    with os.fdopen(os.memfd_create("colors", os.MFD_ALLOW_SEALING), "w+b") as buf:
        buf.truncate(1024)
        with mmap.mmap(buf.fileno(), 1024) as data:
            data[:] = b"".join(bytes((0, 0, 255, alpha)) for alpha in range(256))
            fcntl.fcntl(buf, fcntl.F_ADD_SEALS, 0x17)
            for fmt in (1, 2):
                region = (1, 0, 0, 256, 1, fmt)
                d.call(18, *region, pixels=data[:])
                d.call(8, 2, 1)
                expected = tuple(0xff0000 if fmt == 1 else (a << 16) | (255-a) for a in range(256))
                assert d.call(10, 0, 0, 256, 1) == expected
                d.call(3, 1, 0, 0, 256, 1, 0)
                if fmt == 1:
                    d.call(19, *region, fds=[buf.fileno()])
                else:
                    d.call(20, *region)
                d.call(8, 2, 1)
                assert d.call(10, 0, 0, 256, 1) == expected
print("PASS: sealed and streamed RGB match all 30840 pixels, including borders")
print("PASS: streamed and reusable XRGB/ARGB match at all 256 alpha values")

"""Linux x86-64. Pass --system-heap to require real system DMA-BUFs."""
from contextlib import ExitStack
import fcntl
import mmap
import os
from pathlib import Path
import platform
import struct
import subprocess
import sys
import tempfile

from socket_client import Client, SERVER

if not __debug__ or sys.argv[1:] not in ([], ["--system-heap"]):
    sys.exit("Run with assertions enabled, optionally --system-heap")
if platform.system() != "Linux" or platform.machine() != "x86_64":
    sys.exit(1 if sys.argv[1:] else 0)

DMA, PIXELS = 65536, 256
subprocess.run(["cc", "-Wall", "-Wextra", "-Werror", "-Iinclude", "tests/dma.c",
                "target/debug/libx12.a", "-lpthread", "-ldl", "-lm", "-o", "target/dma-test"],
               check=True)

with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    fake = os.memfd_create("not-a-dma-buf")
    stack.callback(os.close, fake)
    os.ftruncate(fake, 4096)
    for enable in (False, True):
        directory = Path(tmp) / str(enable)
        path = directory / "display.sock"
        server = stack.enter_context(subprocess.Popen(
            [SERVER, "--listen", directory], stderr=subprocess.PIPE,
            env=dict(os.environ, X12_DMABUF="system" if enable else "")))
        stack.callback(server.terminate)
        assert server.stderr.readline().strip() == b"Ready"

        def probe(fd):
            subprocess.run(["target/dma-test", path, str(fd), str(int(enable))],
                           pass_fds=(fd,), timeout=15, check=True)

        if not enable:
            probe(fake)
            continue
        c = Client(stack, path, features=DMA | PIXELS)
        c.call(2, 1, 3, 2)
        c.call(3, 1, 0, 0, 3, 2, 0xabcdef)
        desc = (1, 3, 2, 1, 1, 0, 4, 0, 16, 0, 0)
        c.call(30, *desc, error=2)
        c.call(30, *desc, fds=[fake], error=2)
        c.call(30, *desc[:-1], fds=[fake], error=2)
        for index, value, error in [(0, 9, 4), (1, 4, 2), (3, 99, 1), (4, 2, 1),
                                    (6, 1, 2), (8, 13, 2), (9, 1, 1), (10, 1, 1)]:
            fields = list(desc)
            fields[index] = value
            c.call(30, *fields, error=error, fds=[fake])
        assert c.call(4, 1, 0, 0) == (0xabcdef,)
        print("PASS: DMA negotiation, fallback, malformed layouts and ordinary fd rejection")
        if not sys.argv[1:]:
            continue
        heap = os.open("/dev/dma_heap/system", os.O_RDWR)
        stack.callback(os.close, heap)
        request = struct.pack("QIIQ", 4096, 0, os.O_RDWR | os.O_CLOEXEC, 0)
        _, fd, _, _ = struct.unpack("QIIQ", fcntl.ioctl(heap, 0xc0184800, request))
        stack.callback(os.close, fd)
        view = stack.enter_context(mmap.mmap(fd, 4096))
        colors = [0x112233, 0x223344, 0x334455, 0x445566, 0x556677, 0x667788]
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 2))
        for i, color in enumerate(colors):
            struct.pack_into("<I", view, 4 + (i//3)*16 + (i%3)*4, color | 0xaa000000)
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 6))
        probe(fd)
        for offset, stride in [(4, 8), (4072, 16), (2**64-4, 16), (4, 2**64-4)]:
            c.call(30, *desc[:5], pixels=struct.pack(">QQQ", offset, stride, 0),
                   error=2, fds=[fd])
        assert c.call(4, 1, 0, 0) == (0xabcdef,)
        c.call(30, *desc, fds=[fd])
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 2))
        view[:] = bytes(4096)
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 6))
        assert [c.call(4, 1, i%3, i//3)[0] for i in range(6)] == colors
        c.call(5, 1)
        c.call(2, 1, 256, 1)
        c.call(7, 1, 0, 0, 256, 1)
        c.call(3, 1, 0, 0, 256, 1, 0xff)
        c.call(8, 1, 1)
        c.call(7, 2, 0, 0, 256, 1)
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 2))
        view[3072:] = b"".join(bytes((0, 0, 255, a)) for a in range(256))
        fcntl.ioctl(fd, 0x40086200, struct.pack("Q", 6))
        for fmt in (1, 2):
            c.call(30, 1, 256, 1, fmt, 1, 0, 3072, 0, 1024, 0, 0, fds=[fd])
            c.call(8, 2, 1)
            expected = tuple(0xff0000 if fmt == 1 else (a << 16) | (255-a) for a in range(256))
            assert c.call(10, 0, 0, 256, 1) == expected
        assert "/dmabuf:" not in Path(f"/proc/{server.pid}/maps").read_text()
        print("PASS: DMA-BUF last byte, XRGB and all 256 straight alpha values")
        print("PASS: system DMA-BUF, padded rows, C import, bounds and snapshot lifetime")

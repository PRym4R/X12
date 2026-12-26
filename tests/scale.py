"""Compare output samples and trusted physical input with independent vectors."""
from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import tempfile
from socket_client import Client, SERVER


def exercise(n, d, edges):
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        directory = Path(tmp) / "session"
        path = directory / "display.sock"
        env = dict(os.environ, X12_OUTPUT_SCALE=f"{n}/{d}")
        server = stack.enter_context(subprocess.Popen(
            [SERVER, "--listen", directory, "--input-stdin"], env=env,
            stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True))
        stack.callback(server.terminate)
        assert server.stderr.readline().strip() == "Ready"
        c = Client(stack, path, features=514)
        peer = Client(stack, path, features=512)
        legacy = Client(stack, path)
        legacy.call(21, error=1)
        legacy.call(22, 1, 1, 4, 4, 2, 1, error=1)
        assert c.call(21) == (640, 400, n, d)
        assert legacy.call(6) == c.call(6)
        c.call(2, 1, 2, 2)
        colors = [0x442211, 0x337711, 0x224488, 0x1188cc]
        for x, color in enumerate(colors):
            c.call(7, x+1, x, 0, 1, 1)
            c.call(3, 1, 0, 0, 2, 2, color)
            c.call(22, x+1, 1, 1, 1, 2, 1)
            c.call(11, x+1, 1)
        expected = tuple(color for i, color in enumerate(colors)
                         for _ in range(edges[i+1]-edges[i]))
        assert c.call(23, 0, 0, len(expected), 1) == expected
        assert c.call(10, 0, 0, 4, 1) == tuple(colors)
        assert peer.call(23, 0, 0, len(expected), 1) == (0,)*len(expected)
        for i in range(4):
            for p in range(edges[i], edges[i+1]):
                server.stdin.write(f"press {p} 0\n")
                server.stdin.flush()
                assert server.stderr.readline().strip() == "Input processed"
                c.event(1, (i+1, 0, 0))
        for ratio in [(0, 1), (1, 0), (1, 1), (0xffffffff, 1)]:
            c.call(22, 1, 1, 1, 1, *ratio, error=2)
        assert c.call(23, 0, 0, 1, 1) == (colors[0],)
        c.call(23, 640, 0, 1, 1, error=2)
        c.call(5, 1)
        c.call(2, 1, 640, 400)
        c.call(7, 8, 0, 0, 320, 200)
        c.call(3, 1, 0, 0, 640, 400, 0xabcdef)
        c.call(22, 8, 1, 320, 200, 2, 1)
        c.call(11, 8, 1)
        x, y = 320*n//d-1, 200*n//d-1
        assert c.call(23, x, y, 2, 1) == (0xabcdef, 0)
        server.stdin.write(f"press {x} {y}\n")
        server.stdin.flush()
        assert server.stderr.readline().strip() == "Input processed"
        c.event(1, (8, 319, 199))
        # Right and bottom are excluded. Put a subscriber behind each edge
        # and check that the last interior click did not leak across.
        c.call(5, 1)
        c.call(2, 1, 1, 1)
        for win, lx, ly, px, py in [(10,320,199,x+1,y),(11,319,200,x,y+1)]:
            c.call(7,win,lx,ly,1,1)
            c.call(8,win,1)
            c.call(11,win,1)
            server.stdin.write(f"press {px} {py}\n")
            server.stdin.flush()
            assert server.stderr.readline().strip() == "Input processed"
            c.event(1,(win,0,0))
        # A clipped edge keeps its original sampling phase. A 3x1
        # logical surface at 5/4 needs a 4x2 buffer, including the last row.
        c.call(5, 1)
        c.call(2, 1, 4, 2)
        c.call(7, 9, 0xffffffff, 0, 3, 1)
        for i, color in enumerate(colors):
            c.call(3, 1, i, 0, 1, 2, color)
        c.call(22, 9, 1, 3, 1, 5, 4)
        assert c.call(23, 0, 0, 3, 1) == tuple(colors[1:])
        c.call(11, 9, 1)
        server.stdin.write("press 0 0\n")
        server.stdin.flush()
        assert server.stderr.readline().strip() == "Input processed"
        c.event(1, (9, 1, 0))


def live():
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        directory = Path(tmp) / "session"
        server = stack.enter_context(subprocess.Popen(
            [SERVER, "--listen", directory, "--input-stdin"],
            env=dict(os.environ, X12_OUTPUT_SCALE="1/1"),
            stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True))
        stack.callback(server.terminate)
        assert server.stderr.readline().strip() == "Ready"
        path = directory / "display.sock"
        c = Client(stack, path, features=4096 | 512 | 2)
        peer = Client(stack, path, features=512)
        peer.call(7, 1, 0, 0, 640, 400)
        c.call(2, 1, 8, 8)
        c.call(7, 1, 4, 4, 8, 8)
        c.call(8, 1, 1)
        c.call(11, 1, 1)
        c.call(7, 2, 12, 4, 8, 8)
        c.call(8, 2, 1)
        c.call(11, 2, 1)

        def command(line, result="Input processed"):
            server.stdin.write(line + "\n")
            server.stdin.flush()
            assert server.stderr.readline().strip() == result

        for bad in ["0/1", "1/0", "5/1", "1/2", "bad"]:
            command("scale " + bad, "Invalid scale")
        command("scale 2/2")
        assert c.call(21) == (640, 400, 1, 1)
        for n, d in [(5,4), (3,2), (2,1), (1,1)]:
            command(f"scale {n}/{d}")
            c.event(1, (0, n, d), 3)
            assert peer.call(21) == (640, 400, n, d)
            for x, window, offset in [(12*n//d-1, 1, 7), (12*n//d, 2, 0)]:
                command(f"press {x} {4*n//d}")
                c.event(1, (window, offset, 0))
                command("release")
        print("PASS: live scale events, invalid ratios, legacy client and pointer boundaries")


live()
exercise(5, 4, [0, 1, 3, 4, 5])
exercise(3, 2, [0, 2, 3, 5, 6])
print("PASS: independent buffer/output scales, tile seams, hit tests and private readback")

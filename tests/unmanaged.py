"""Verify raw input and client survival across live WM changes."""
from contextlib import ExitStack
from pathlib import Path
import subprocess
import tempfile
from socket_client import Client, SERVER


def command(line, expected="Input processed"):
    server.stdin.write(line + "\n")
    server.stdin.flush()
    result = server.stderr.readline().strip()
    assert result == expected, (line, result)


with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "display"
    dock = Path(tmp) / "dockwm"
    subprocess.run(["gcc", "-Wall", "-Werror", "examples/dockwm.c", "-o", dock], check=True)
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin", dock],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        command("wm none")
        command("status", "WM none")
        with ExitStack() as stack:
            a, b = [Client(stack, directory / "display.sock") for _ in range(2)]
            for app, x in [(a, 100), (b, 300)]:
                app.call(2, 1, 100, 80)
                app.call(3, 1, 0, 0, 100, 80, x)
                app.call(7, 1, x, 10, 100, 80)
                app.call(8, 1, 1)
                app.call(11, 1, 7, 0)
                command(f"press {x+99} 89")
                app.event(1, (1, 99, 79))
                command("release")
                command("grow")
                app.call(1)
            assert a.call(10, 300, 10, 1, 1) == (0,)
            # Even an opted-in title must deliver raw clicks without a WM.
            a.call(11, 1, 39, 20)
            command("press 112 20")
            a.event(1, (1, 12, 10))
            command("wm 1")
            command("press 170 20")
            assert a.call(10, 0, 10, 1, 1) == (100,)
            command("wm 0")
            command("press 28 20")
            assert a.call(10, 0, 10, 1, 1) == (0,)
            command("wm none")
            assert a.call(10, 0, 10, 1, 1) == (100,)
            assert b.call(10, 300, 10, 1, 1) == (300,)
            command("press 301 11")
            b.event(1, (1, 1, 1))
            command("space")
            b.event(2, (1, 57, 1))
            a.call(9, 1)
            b.call(9, 1)
    finally:
        server.terminate()
        server.wait(timeout=5)
print("PASS: two unmanaged clients, raw input, isolation, attach, replace and detach")

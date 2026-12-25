"""Run upstream dwm tiling through the XWM5 adapter on a live display."""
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


def present(app, color, x, y, width, height):
    app.event(3, (1, width, height))
    app.call(5, 1)
    app.call(2, 1, width, height)
    app.call(3, 1, 0, 0, width, height, color)
    app.call(8, 1, 1)
    for dx, dy in [(0, 0), (width-1, height-1)]:
        assert app.call(10, x+dx, y+dy, 1, 1) == (color,)


with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "display"
    wm = Path(tmp) / "dwm-x12"
    subprocess.run(["gcc", "-Wall", "-Wextra", "-Werror", "examples/dwm-x12/main.c",
                    "-o", wm], check=True)
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin", wm],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        with ExitStack() as stack:
            command("arrange", "Layout unavailable")

            apps = []
            for color in (1, 2, 3):
                app = Client(stack, directory / "display.sock")
                app.paint(color)
                app.call(11, 1, 4, 0)
                apps.append(app)
            a, b, c = apps
            command("wm 1")
            present(a, 1, 0, 0, 352, 400)
            present(b, 2, 352, 0, 288, 200)
            present(c, 3, 352, 200, 288, 200)
            c.call(9, 1)
            present(b, 2, 352, 0, 288, 400)
            b.sock.close()
            present(a, 1, 0, 0, 640, 400)
            b = Client(stack, directory / "display.sock")
            b.paint(2)
            b.call(11, 1, 4, 0)
            present(a, 1, 0, 0, 352, 400)
            present(b, 2, 352, 0, 288, 400)
            command("status", "WM external")
            # A third client reads the proposal but never commits it.
            c = Client(stack, directory / "display.sock")
            c.paint(3)
            c.call(11, 1, 4, 0)
            c.event(3, (1, 288, 200))
            present(b, 2, 352, 0, 288, 200)
            a.call(8, 1, 1)
            a.call(1)
            b.sock.settimeout(6)
            present(b, 2, 352, 0, 288, 400)
            assert c.pixel() == 3
            c.call(11, 1, 0, 0)
            command("status", "WM external")
    finally:
        server.terminate()
        server.wait(timeout=5)
print("PASS: dwm tile, three clients, automatic attach, destroy, disconnect and new client")

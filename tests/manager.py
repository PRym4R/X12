"""Exercise XWM1 replacement and failure with a live application."""
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path
from socket_client import Client, SERVER


def command(line, expected="Input processed"):
    server.stdin.write(line + "\n")
    server.stdin.flush()
    got = server.stderr.readline().strip()
    assert got == expected, (line, got)


with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "display"
    dock = Path(tmp) / "dockwm"
    subprocess.run(["gcc", "-Wall", "-Werror", "examples/dockwm.c", "-o", dock], check=True)
    helpers = []
    for name, action in [
        ("exit", "os._exit(1)"),
        ("stall", "time.sleep(10)"),
        ("invalid", "os.write(1, b'Z' * 16)"),
    ]:
        path = Path(tmp) / name
        path.write_text("#!/usr/bin/python3\nimport os, time\nos.write(1,b'XWM1')\n"
                        "os.read(0,48)\n" + action + "\n")
        path.chmod(0o700)
        helpers.append(path)
    for name, action in [
        ("create-exit", "os._exit(1)"),
        ("create-stall", "time.sleep(10)"),
        ("outside", "os.write(1, msg[4:8] + struct.pack('!III', 0, 639, 10))"),
    ]:
        path = Path(tmp) / name
        path.write_text("#!/usr/bin/python3\nimport os, time, struct\nos.write(1,b'XWM2')\n"
                        "msg=os.read(0,52)\n" + action + "\n")
        path.chmod(0o700)
        helpers.append(path)
    for name, decision in [("ignore", "0"), ("forbidden", "10"), ("fail", "None")]:
        path = Path(tmp) / name
        path.write_text("""#!/usr/bin/python3
import struct, sys
out = sys.stdout.buffer
out.write(b'XWM3')
out.flush()
msg = sys.stdin.buffer.read(52)
op, seq, owner, wid, x, y, *rest = struct.unpack('!13I', msg)
assert op == 3 and wid == 46
choice = """ + decision + """
if choice is not None:
    out.write(struct.pack('!4I', seq, choice, 0 if choice else x, 0 if choice else y))
    out.flush()
""")
        path.chmod(0o700)
        helpers.append(path)
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin",
                               dock, *helpers[:3], "/nonexistent-x12-manager", *helpers[3:]],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        with ExitStack() as stack:
            app = Client(stack, directory / "display.sock")
            app.call(2, 1, 40, 30)
            app.call(3, 1, 0, 0, 40, 30, 0x123456)
            app.call(7, 44, 120, 50, 40, 30)
            app.call(8, 44, 1)
            app.call(11, 44, 3, 8)
            command("wm 1")
            command("wm 5", "WM unavailable")
            command("status", "WM external")
            command("press 125 52")
            assert app.call(10, 0, 50, 1, 1) == (0x123456,)
            assert app.call(10, 120, 50, 1, 1) == (0,)
            command("wm 0")
            command("space")
            app.event(2, (44, 57, 1))
            command("wm 1")
            command("press 2 52")
            assert app.call(10, 600, 50, 1, 1) == (0x123456,)
            for i in (2, 3, 4):
                command(f"wm {i}")
                command("press 610 65")
                command("status", "WM builtin")
                app.event(1, (44, 10, 15))
                assert app.call(10, 600, 50, 1, 1) == (0x123456,)
                app.call(1)
            for i in (1, 2, 6, 7, 8):
                command(f"wm {i}")
                app.call(7, 45, 639, 120, 40, 30, error=2)
                command("status", "WM external")
                app.call(7, 45, 80, 120, 40, 30)
                app.call(8, 45, 1)
                command("status", "WM external" if i <= 2 else "WM builtin")
                expected = 600 if i == 1 else 80
                assert app.call(10, expected, 120, 1, 1) == (0x123456,)
                app.call(9, 45)
            command("wm 0")
            app.call(9, 44)
            app.call(5, 1)
            app.call(2, 1, 80, 40)
            app.call(3, 1, 0, 0, 80, 40, 0x123456)
            app.call(7, 46, 100, 50, 80, 40)
            app.call(8, 46, 1)
            app.call(11, 46, 35, 20)
            command("wm 9")
            command("press 112 60")
            command("status", "WM external")
            # A suppressed close must leave no event before the read reply.
            assert app.call(10, 100, 50, 1, 1) == (0x123456,)
            for i in (10, 11, 1):
                command(f"wm {i}")
                command("press 112 60")
                app.event(5, (46, 0, 0))
                command("status", "WM external" if i == 1 else "WM builtin")
            command("press 128 60")
            assert app.call(10, 100, 50, 1, 1) == (0,)
            command("press 10 390")
            assert app.call(10, 100, 50, 1, 1) == (0x123456,)
            app.call(11, 46, 39, 20)
            command("press 144 60")
            app.event(3, (46, 640, 400))
            command("status", "WM external")
    finally:
        server.stdin.close()
        server.terminate()
        server.wait(timeout=5)
print("PASS: WM switch, failed startup, exit, timeout, invalid reply, window survival")

"""Run the SDL event probe and optionally the upstream chessboard on fbdev."""
from contextlib import ExitStack
from pathlib import Path
import os
import select
import struct
import subprocess
import sys
import tempfile
import time
import zlib

from virtual_input import create_device

if not __debug__ or sys.argv[1:] not in ([], ["--disposable-vm"]):
    sys.exit("Run with Python assertions enabled, optionally --disposable-vm in an idle VM")

SERVER = "target/release/x12-server"
BIN = Path("target/sdl2")


def wait_for(check, proc):
    end = time.monotonic() + 15
    while not check():
        assert proc.poll() is None and time.monotonic() < end, proc.args
        time.sleep(0.04)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise


def capture(fb):
    """Save the disposable guest's active BGRX scanout as RGB PNG."""
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    raw = os.pread(fb.fileno(), 5120 * 800, 0)
    assert len(raw) == 5120 * 800
    rows = bytearray()
    for offset in range(0, len(raw), 5120):
        row = raw[offset:offset+5120]
        rgb = bytearray(3840)
        rgb[0::3], rgb[1::3], rgb[2::3] = row[2::4], row[1::4], row[0::4]
        rows.append(0)
        rows.extend(rgb)
    header = struct.pack(">IIBBBBB", 1280, 800, 8, 2, 0, 0, 0)
    (BIN / "scanout.png").write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                                        + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def launch(stack, directory, args, program, *options):
    path = directory / "display.sock"
    env = dict(os.environ, SDL_VIDEODRIVER="x12", X12_DISPLAY=str(path),
               X12_OUTPUT_SCALE="1/1", X12_SCALE_STDIN="0")
    server = subprocess.Popen([SERVER, args[0], directory, *args[1:]],
                              stdin=subprocess.PIPE, env=env)
    stack.callback(stop, server)
    wait_for(path.is_socket, server)
    client = subprocess.Popen([BIN / program, *options], stdout=subprocess.PIPE, bufsize=0, env=env)
    stack.callback(stop, client)
    return server, client


with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    server, app = launch(stack, Path(tmp) / "session", ["--listen", "--input-stdin"], "events")

    def expect(line):
        assert select.select([app.stdout], [], [], 12)[0], line
        actual = app.stdout.readline().decode().rstrip()
        assert actual == line, (actual, line)

    def send(command):
        server.stdin.write((command + "\n").encode())
        server.stdin.flush()

    expect("frame 160 100 160 100")
    send("move 10 22")
    expect("motion 10 22 0")
    send("press 12 8")
    expect("click 12 8")
    send("move 45 22")
    expect("motion 45 22 1")
    send("release\nwheel 45 22 -1 2")
    expect("up 45 22")
    expect("wheel -1 2")
    send("key 40 17\nkey 40 0\nkey 18 1")
    expect("key 52")
    expect("edit \u00b4 1 0")
    expect("released 52")
    expect("key 8")
    expect("commit \u00e9")
    send("key 18 9\nkey 18 0")
    expect("repeat 8")
    expect("commit e")
    expect("released 8")
    send("key 57 17\nkey 57 0\nkey 30 3")
    expect("key 44")
    expect("released 44")
    expect("key 4")
    expect("commit \u0424")
    send("key 30 0\ngrow")
    expect("released 4")
    expect("frame 192 120 192 120")
    send("scale 5/4")
    expect("frame 192 120 384 240")
    send("press 125 50\nrelease")
    expect("click 100 40")
    expect("up 100 40")
    send("scale 1/1")
    expect("frame 192 120 192 120")
    send("key 1 1")
    expect("exit")
    assert app.wait(timeout=5) == 0
    print("PASS: SDL2 x12 driver, key, pointer, text, resize, HiDPI and exit")

with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    server, app = launch(stack, Path(tmp) / "multi", ["--listen", "--input-stdin"], "events", "multi")
    expect("frame 160 100 160 100")
    expect("both")
    send("press 12 8\nrelease\nkey 30 1\nkey 30 0")
    expect("click 1 12 8")
    expect("text 1 a")
    send("grow")
    expect("frame 192 120 192 120")
    send("scale 5/4")
    expect("frame 192 120 384 240")
    send("press 315 10\nrelease\nkey 30 1\nkey 30 0")
    expect("click 2 12 8")
    expect("text 2 a")
    send("key 1 1\nkey 1 0")
    expect("frame 192 120 384 240")
    send("press 125 50\nrelease\nkey 1 1")
    expect("click 1 100 40")
    expect("exit")
    assert app.wait(timeout=5) == 0
    print("PASS: two SDL windows, mixed density, focus, text and independent destruction")

with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    directory = Path(tmp) / "clipboard"
    server, app = launch(stack, directory, ["--listen", "--input-stdin"], "events", "copy")
    expect("frame 160 100 160 100")
    send("press 10 10\nrelease")
    expect("copied")
    app = subprocess.Popen([BIN / "events", "paste"], stdout=subprocess.PIPE, bufsize=0,
                           env=dict(os.environ, SDL_VIDEODRIVER="x12",
                                    X12_DISPLAY=str(directory / "display.sock")))
    stack.callback(stop, app)
    expect("frame 160 100 160 100")
    send("press 210 10\nrelease")
    expect("pasted")
    assert app.wait(timeout=5) == 0
    print("PASS: UTF-8 clipboard between two SDL processes and explicit clear")

if sys.argv[1:]:
    assert Path("/sys/class/tty/tty0/active").read_text().strip() == "tty1"
    for name, value in [("virtual_size", "1280,800"), ("bits_per_pixel", "32"), ("stride", "5120")]:
        assert (Path("/sys/class/graphics/fb0") / name).read_text().strip() == value
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        mouse, mpath = create_device()
        keys, kpath = create_device(True)
        stack.callback(mouse.close)
        stack.callback(keys.close)
        fb = stack.enter_context(open("/dev/fb0", "rb"))
        server, app = launch(stack, Path(tmp) / "board",
                             ["--fbdev", "--vt", "1", "--mouse", mpath, "--keyboard", kpath],
                             "testdrawchessboard")

        def board():
            for row in range(8):
                for col in range(8):
                    off = (160 + 60*row + 30)*5120 + (320 + 80*col + 40)*4
                    if os.pread(fb.fileno(), 3, off) != bytes([255*((row+col)%2)])*3:
                        return False
            return True

        def tap(device, code):
            for value in [1, 0]:
                device.write(struct.pack("llHHi", 0, 0, 1, code, value))
                device.write(bytes(24))

        wait_for(board, app)
        capture(fb)
        tap(mouse, 272)
        time.sleep(0.5)
        tap(keys, 1)
        assert app.wait(timeout=15) == 0
        wait_for(lambda: not board(), server)
        print("PASS: unchanged SDL testdrawchessboard, 64 fbdev squares, focus, Escape and cleanup")

        # Reuse the same display after the board disconnects. Check that the
        # final upload to the first window did not replace the second snapshot.
        app = subprocess.Popen([BIN / "events", "multi"], stdout=subprocess.PIPE, bufsize=0,
                               env=dict(os.environ, SDL_VIDEODRIVER="x12",
                                        X12_DISPLAY=str(Path(tmp) / "board/display.sock")))
        stack.callback(stop, app)
        expect("frame 160 100 160 100")
        expect("both")

        def both_visible():
            return (os.pread(fb.fileno(), 3, 50*5120 + 80*4) == bytes([220, 100, 30])
                    and os.pread(fb.fileno(), 3, 32*5120 + 288*4) == bytes([30, 100, 220]))

        wait_for(both_visible, app)
        print("PASS: both SDL window colors visible simultaneously on fbdev")

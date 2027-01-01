"""Verify SDL GLES or Vulkan DMA-BUF submissions against file-backed output."""
from contextlib import ExitStack
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import time

if not __debug__:
    sys.exit("Enable Python assertions")
os.chdir(Path(__file__).resolve().parents[1])
node = "/dev/dri/renderD128"
if sys.argv[1:] not in ([], ["--vulkan"]):
    sys.exit("Usage: python3 tests/sdl2-gles.py [--vulkan]")
vulkan = bool(sys.argv[1:])
api = "Vulkan" if vulkan else "GLES"
app = Path("target/sdl2") / ("testvulkan" if vulkan else "testgles2")
if not app.is_file():
    sys.exit("Build SDL2 first with make sdl2 SDL2_ARCHIVE=target/sdl2.tar.gz")
build = subprocess.check_output(["cargo", "test", "--locked", "--offline", "-p", "x12-server",
                                 "--features", "egl,kms", "--no-run", "--message-format=json"])
server, = [item["executable"] for item in map(json.loads, build.splitlines())
           if item.get("executable") and item["target"]["name"] == "x12-server"]
log = app.parent / (api.lower() + ".log")


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(3)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def check_colors(report, frames):
    # Allow one UNORM rounding step. Match in order, skipping unsampled frames.
    colors = iter(tuple(map(int, rgb)) for rgb in re.findall(
        r"X12 Vulkan presented RGB (\d+) (\d+) (\d+)", report))
    for actual in frames:
        assert any(all(abs(a - b) <= 1 for a, b in zip(actual, color))
                   for color in colors), (actual, log)


with tempfile.TemporaryDirectory() as temp, ExitStack() as stack:
    root = Path(temp)
    socket = root / "session/display.sock"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("X12_", "SDL_"))
           and k not in ("LIBGL_ALWAYS_SOFTWARE", "DISPLAY", "WAYLAND_DISPLAY")}
    env.update(X12_TEST_EGL_DIRECTORY=temp, X12_TEST_EGL_INPUT="1", X12_EGL_TEST_NODE=node,
               X12_EGL_COMPOSE=node, X12_EGL_IMPORT="linear")
    output = stack.enter_context(log.open("wb"))
    driver = Path("/sys/class/drm/renderD128/device/driver").resolve().name
    output.write(f"kernel={os.uname().release} node={node} driver={driver} debug server, file output\n".encode())
    output.flush()
    host = subprocess.Popen([server, "--exact", "display::compositor::egl_socket_output",
                             "--nocapture"], stdin=subprocess.PIPE, stdout=output,
                            stderr=output, env=env)
    stack.callback(stop, host)
    deadline = time.monotonic() + 12
    while not socket.is_socket():
        assert host.poll() is None and time.monotonic() < deadline, log
        time.sleep(.02)
    env.update(X12_DISPLAY=str(socket), SDL_VIDEODRIVER="x12", X12_SDL_RENDER_NODE=node)
    args = [app, "--geometry", "160x120", "--position", "8,8"]
    bad = subprocess.run(args, env=dict(env, X12_SDL_RENDER_NODE=str(root / "missing")),
                         capture_output=True, timeout=5)
    expected = b"Vulkan render node mismatch" if vulkan else b"cannot open GBM device"
    if bad.returncode <= 0 or expected not in bad.stderr:
        output.write(bad.stderr)
        raise AssertionError(("missing device check", bad, log))
    output.write(b"PASS: missing render device rejected\n")
    output.flush()
    deadline = time.monotonic() + 12
    client = subprocess.Popen(args, env=env, stdout=output, stderr=output)
    stack.callback(stop, client)
    frames = []
    while len(frames) < 3:
        assert host.poll() is None and client.poll() is None and time.monotonic() < deadline, log
        time.sleep(.02)
        raw = (root / "pixels").read_bytes()
        if len(raw) != 640 * 400 * 4:
            continue
        # Reject mixed reads from a changing file. Confirm nontrivial content
        # inside the window and an untouched black border outside it.
        frame = b"".join(raw[y*2560+32:y*2560+672] for y in range(8, 128))
        if any(raw[:2560]) or raw != (root / "pixels").read_bytes():
            continue
        if vulkan:
            rgb = tuple(frame[2::-1])
            if not any(rgb) or frame != frame[:4] * (160 * 120):
                continue
            if all(max(abs(a - b) for a, b in zip(rgb, old)) >= 4 for old in frames):
                frames.append(rgb)
        elif len(set(frame)) > 16 and frame not in frames:
            frames.append(frame)
    host.stdin.write(b"press 80 60\nrelease\nkey 1 1\nkey 1 0\n")
    host.stdin.flush()
    assert client.wait(timeout=5) == 0, log
    report = log.read_text()
    if vulkan:
        check_colors(report, frames)
        output.write(f"Verified RGB samples {frames}\n".encode())
    for marker in (f"X12 {api} renderer=", f"X12 {api} presented linear DMA-BUF",
                   "X12 EGL compositor:", "Input processed"):
        assert marker in report, (marker, log)
    assert report.count("EGL retained import pixels=19200") >= 3, log
    for bad in ("llvmpipe", "softpipe", "swrast", "lavapipe", "presentation failed",
                "GPU completion failed", "switching to CPU"):
        assert bad not in report, (bad, log)
    message = f"PASS: SDL {app.name}, 3 distinct 160x120 frames, DMA-BUF imports, Escape and clean exit"
    output.write((message + "\n").encode())
    output.flush()
    print(message)

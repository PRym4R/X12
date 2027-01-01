"""Single-output, one-request-at-a-time physical KMS measurement."""
import argparse
import ctypes
import hashlib
import fcntl
import json
import math
import os
from pathlib import Path
import re
import signal
import statistics
import subprocess
import sys
import tempfile
import time
import traceback

WARM, COUNT = 10, 60
CARD = "/dev/dri/card0"
NODE = "/dev/dri/renderD128"
PANEL = Path("/sys/class/drm/card0-eDP-1")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def summarize(values):
    ordered = sorted(values)
    return {"min": min(values), "median": statistics.median(values),
            "p95": ordered[math.ceil(.95 * len(values))-1],
            "max": max(values), "sd": statistics.pstdev(values)}


def analyze(path, server, client, profile=False):
    if path == "gpu-overlay":
        require("verified overlay 35768a" in client, "missing foreground pixel check")
    stages = {}
    before_kms = []
    if profile:
        marks = [tuple(map(int, row)) for row in re.findall(
            r"^EGL profile layers=(\d+) prepare_ns=(\d+) draw_ns=(\d+) "
            r"export_ns=(\d+) ready_ns=(\d+)$", server, re.M)]
        stages = {key: [] for key in ("request_and_scene", "prepare", "draw",
                                       "export_and_completion", "kms_to_callback", "feedback")}
    require("verified final snapshot 293b4d" in client, "missing final pixel check")
    require(not re.search(r"failed|disabled|switching to CPU|llvmpipe|swrast|softpipe|"
                          r"disconnected|verified=0", server, re.I), "failure or fallback in log")
    require(re.search(r"^KMS crtc=.* verified=1$", server, re.M), "no verified restoration")
    timing = re.findall(r"KMS timing monotonic=1 clock_khz=(\d+) htotal=(\d+) "
                        r"vtotal=(\d+) flags=(\d+) vscan=(\d+)", server)
    require(len(timing) == 1, "need one mode with monotonic DRM timestamps")
    clock, h, v, flags, scan = map(int, timing[0])
    require(clock and h and v and not flags & 0x30 and scan <= 1, "unsupported mode")
    gpu = path != "cpu"
    require(("X12 EGL scanout enabled=true" in server) == gpu and
            ("X12 EGL compositor: Mesa Intel" in server) == gpu, "wrong compositor")
    require(server.count("KMS client direct i915 snapshot retained") ==
            (COUNT + WARM if path == "direct" else 0), "wrong direct submission count")
    flips = re.findall(r"^KMS flip seq=(\d+) crtc=(\d+) flip_us=(\d+) callback_ns=(\d+) path=(\w+) "
                       r"expected=(\d+) active=(\d+) verified=1$", server, re.M)
    require(len(flips) == server.count("KMS flip ") and len({f[1] for f in flips}) == 1,
            "incomplete or mixed CRTC records")
    require(all(f[5] == f[6] and f[4] == ("prime" if gpu else "dumb") for f in flips),
            "unexpected framebuffer or path")
    calls = re.findall(r"^frame (\d+) (\d+) (\d+)$", client, re.M)
    require(len(calls) == WARM + COUNT, "incomplete client trace")
    latency, reply, gaps, leads = [], [], [], []
    previous = None
    for i, row in enumerate(calls):
        index, begin, end = map(int, row)
        require(index == i and begin < end, "invalid call interval")
        # The callback occurs before the client is notified. The driver's
        # vblank timestamp can be slightly later, so never use it as an ID.
        matches = [j for j, f in enumerate(flips) if begin <= int(f[3]) <= end]
        require(len(matches) == 1, f"frame {i}: missing or ambiguous flip")
        j = matches[0]
        require(previous is None or j == previous + 1, "unexpected intermediate flip")
        stamp = int(flips[j][2])
        require(stamp >= begin // 1000 and (previous is None or stamp > int(flips[previous][2])),
                f"frame {i}: invalid DRM timestamp")
        if profile:
            callback = int(flips[j][3])
            rows = [row for row in marks if begin <= row[1] <= callback]
            require(len(rows) == 1, f"frame {i}: missing or ambiguous stage trace")
            layers, *times = rows[0]
            require(layers == (2 if path == "gpu-overlay" else 1), f"frame {i}: wrong layers")
            points = [begin, *times, callback, end]
            require(points == sorted(points), f"frame {i}: out-of-order stages")
            if i >= WARM:
                before_kms.append((times[-1] - begin) / 1e6)
                for samples, a, b in zip(stages.values(), points, points[1:]):
                    samples.append((b - a) / 1e6)
        if i >= WARM:
            if stamp > end // 1000:
                leads.append(stamp - end // 1000)
            delta = (int(flips[j][0]) - int(flips[previous][0])) % (1 << 32)
            require(0 < delta < 1000, "discontinuous DRM sequence")
            gaps.append(delta - 1)
            latency.append((stamp * 1000 - begin) / 1e6)
            reply.append((end - begin) / 1e6)
        previous = j
    duration_us = int(flips[previous][2]) - int(flips[previous - COUNT][2])
    return {"path": path, "nominal_hz": clock * 1000 / (h * v),
            "flips_per_second": COUNT * 1e6 / duration_us,
            "submit_to_ready_ms": summarize(before_kms) if profile else None,
            "wall_stages_ms": {k: summarize(v) for k, v in stages.items()},
            "warmup": WARM, "samples": COUNT, "submit_to_flip_ms": summarize(latency),
            "submit_to_feedback_ms": summarize(reply),
            "drm_after_feedback_count": len(leads), "max_drm_lead_us": max(leads, default=0),
            "refreshes_without_flip": sum(gaps), "intervals_with_gap": sum(g > 0 for g in gaps)}


def active_console():
    tty = os.ttyname(0) if os.isatty(0) else ""
    match = re.fullmatch(r"/dev/tty([1-9][0-9]?)", tty)
    require(match, f"Use Ctrl+Alt+F3 and log in first (stdin={tty or 'not a tty'})")
    active = Path("/sys/class/tty/tty0/active").read_text().strip()
    require(active == Path(tty).name, f"Inactive console: stdin={tty}, active={active}")
    mode = int.from_bytes(fcntl.ioctl(0, 0x4B3B, bytes(4)), sys.byteorder)
    require(mode == 0, f"Need text mode on {tty} (KDGETMODE={mode})")
    connected = [p.parent for p in PANEL.parent.glob("card0-*/status")
                 if p.read_text().strip() == "connected"]
    require(connected == [PANEL], f"Need the built-in panel alone (found {connected})")
    return match[1]


def check_console():
    vt = active_console()
    drm = ctypes.CDLL("libdrm.so.2")
    # Allow a short delay for the seat to grant access after a VT switch.
    # Never request a takeover or continue if another client owns the card.
    deadline = time.monotonic() + 3
    while True:
        try:
            fd = os.open(CARD, os.O_RDWR)
        except PermissionError:
            if time.monotonic() >= deadline:
                raise
        else:
            try:
                if drm.drmIsMaster(fd) == 1:
                    return vt
            finally:
                os.close(fd)
            require(time.monotonic() < deadline, f"Display in use on tty{vt} ({CARD})")
        time.sleep(.1)
        require(active_console() == vt,
                "Console changed while waiting for display access")


def measure(folder, path, mode, binary, profile):
    env = {k: v for k, v in os.environ.items() if not k.startswith("X12_")}
    env["X12_KMS_VERIFY_FLIPS"] = "1"
    if profile:
        env["X12_EGL_PROFILE"] = "1"
    if path != "cpu":
        env.update(X12_EGL_COMPOSE=NODE, X12_EGL_SCANOUT="1", X12_EGL_RELEASE_WAIT="1")
    if path == "direct":
        env["X12_PRIME"] = "i915"
    session = folder / path
    sock = session / "display.sock"
    server = folder / (path + ".server")
    client = folder / (path + ".client")
    vt = check_console()
    with server.open("wb") as log, client.open("wb") as output:
        proc = subprocess.Popen([binary, "--kms", session, CARD,
                                 mode, "--vt", vt], env=env, stdout=log, stderr=log)
        try:
            limit = time.monotonic() + 10
            while not sock.is_socket():
                require(proc.poll() is None and time.monotonic() < limit, str(server))
                time.sleep(.05)
            subprocess.run(["target/kms-bench", sock, mode, path], check=True,
                           timeout=35, stdout=output, stderr=output, env=env)
        finally:
            proc.terminate()  # The VT handler restores the CRTC and console before exiting.
            proc.wait()
    require(proc.returncode == 0 and check_console() == vt, "server or VT restoration failed")
    return analyze(path, server.read_text(), client.read_text(), profile)


def run(folder, compare):
    check_console()
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, signal.default_int_handler)
    modes = (PANEL / "modes").read_text().splitlines()
    require(modes and modes[0] == "1366x768", f"Unexpected panel modes: {modes}")
    mode = modes[0]
    versions = subprocess.check_output(["pkg-config", "--modversion", "gbm", "libdrm"],
                                       text=True).splitlines()
    report = {"gbm": versions[0], "libdrm": versions[1], "mode": mode, "kernel": os.uname().release, "card": CARD, "node": NODE,
              "driver": Path("/sys/class/drm/card0/device/driver").resolve().name,
              "build": "release egl,kms", "results": []}
    require(report["driver"] == "i915", "Expected Intel i915")
    (folder / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    current = Path("target/release/x12-server")
    if compare:
        baseline = Path("target/kms-profile-before")
        require(baseline.is_file(), f"Missing profiled baseline: {baseline}")
        require(baseline.read_bytes() != current.read_bytes(), "Identical server builds")
        # Reverse build order for the second scene.
        runs = [("before", baseline, "gpu"), ("after", current, "gpu"),
                ("after", current, "gpu-overlay"), ("before", baseline, "gpu-overlay")]
    else:
        runs = [("current", current, path) for path in ("cpu", "gpu", "direct")]
    for label, binary, path in runs:
        print("Testing", label, path, flush=True)
        logs = folder / label if compare else folder
        logs.mkdir(exist_ok=True)
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        result = measure(logs, path, mode, binary, compare)
        result.update(version=label, server_sha256=digest)
        report["results"].append(result)
        (folder / "results.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"{result['flips_per_second']:.2f} flips/s", flush=True)
    print("PASS: verified GPU comparison" if compare else "PASS: verified three KMS paths")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compare", action="store_true", help="compare two profiled GPU builds")
    args = parser.parse_args()
    os.chdir(Path(__file__).resolve().parents[1])
    Path("target").mkdir(exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="kms-bench.", dir="target"))
    print("Logs:", folder, flush=True)
    try:
        run(folder, args.compare)
    except (Exception, KeyboardInterrupt):
        (folder / "error.log").write_text(traceback.format_exc())
        raise


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit("Stopped")
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(str(error))

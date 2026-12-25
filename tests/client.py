import pathlib
import subprocess
import tempfile
import time
import argparse

parser = argparse.ArgumentParser()
parser.add_argument("--legacy-server", help="Path to a Draft 0.1-only server binary")
legacy = parser.parse_args().legacy_server

with tempfile.TemporaryDirectory() as tmp:
    directory = pathlib.Path(tmp) / "session"
    path = directory / "display.sock"
    server = subprocess.Popen([legacy or "target/debug/x12-server", "--listen", directory])
    try:
        deadline = time.monotonic() + 5
        while not path.exists():
            assert server.poll() is None and time.monotonic() < deadline
            time.sleep(0.01)
        subprocess.run(["target/client-test", path] + (["legacy"] if legacy else []), check=True, timeout=10)
    finally:
        server.terminate()
        server.wait(timeout=5)

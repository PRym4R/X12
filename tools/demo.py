"""Run the C example on a private, temporary headless server."""
from pathlib import Path
import subprocess
import tempfile
import time

with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "session"
    display = directory / "display.sock"
    server = subprocess.Popen(["target/release/x12-server", "--listen", directory])
    try:
        deadline = time.monotonic() + 10
        while not display.is_socket():
            if server.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("Display did not start")
            time.sleep(0.02)
        subprocess.run(["target/release/x12-info", display], check=True, timeout=15)
        subprocess.run(["target/hello", display], input=b"\n", check=True, timeout=15)
    finally:
        server.terminate()
        server.wait(timeout=5)

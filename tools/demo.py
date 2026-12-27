"""Run the C example on a private, temporary headless server."""
from pathlib import Path
import subprocess
import sys
import tempfile
import time

if len(sys.argv) not in (1, 3):
    sys.exit("Usage: demo.py [BIN_DIRECTORY HELLO_PATH]")
bin_dir, hello = (map(Path, sys.argv[1:]) if len(sys.argv) == 3
                  else (Path("target/release"), Path("target/hello")))

with tempfile.TemporaryDirectory() as tmp:
    directory = Path(tmp) / "session"
    display = directory / "display.sock"
    server = subprocess.Popen([bin_dir / "x12-server", "--listen", directory])
    try:
        deadline = time.monotonic() + 10
        while not display.is_socket():
            if server.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("Display did not start")
            time.sleep(0.02)
        subprocess.run([bin_dir / "x12-info", display], check=True, timeout=15)
        subprocess.run([hello, display], input=b"\n", check=True, timeout=15)
    finally:
        server.terminate()
        server.wait(timeout=5)

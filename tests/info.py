"""Check the installed-style diagnostic against both listener profiles."""
from pathlib import Path
import subprocess
import tempfile

from socket_client import SERVER

INFO = "target/debug/x12-info"


def probe(path):
    return subprocess.run([INFO, path], capture_output=True, text=True, timeout=15)


with tempfile.TemporaryDirectory() as tmp:
    for enabled in (False, True):
        directory = Path(tmp) / str(enabled)
        path = directory / "display.sock"
        assert probe(path).returncode != 0
        args = [SERVER, "--listen", directory]
        if enabled:
            args.append("--input-stdin")
        server = subprocess.Popen(args, stdin=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            assert server.stderr.readline().strip() == b"Ready"
            result = probe(path)
            assert result.returncode == 0, result.stderr
            fields = dict(line.split(": ", 1) for line in result.stdout.splitlines())
            assert fields["Protocol"] == "0.2" and fields["Sync"] == "OK"
            assert fields["EGL linear ARGB8888 composition"] == "no"
            assert fields["VirtIO retained scanout buffers"] == "no"
            assert fields["Display"] == "640x400"
            assert int(fields["Session"]) > 0
            assert fields["Maximum frame"] == "65536 bytes"
            assert fields["Maximum image side"] == "1024 pixels"
            assert fields["Images per session"] == "1"
            assert fields["Bitmap"] == fields["RGB rectangles"] == "yes"
            assert fields["Input subscriptions"] == ("yes" if enabled else "no")
            assert fields["Headless PresentAsync"] == ("no" if enabled else "yes")
            assert fields["Event extensions"] == fields["Input subscriptions"]
            assert fields["UTF-8 clipboard"] == fields["Input subscriptions"]
            assert fields["Maximum event payload"] == ("256 bytes" if enabled else "12 bytes")
        finally:
            server.terminate()
            server.wait(timeout=5)
print("PASS: x12-info, missing socket, headless and input-enabled profiles")

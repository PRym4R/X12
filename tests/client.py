import pathlib
import subprocess
import tempfile
import time
import argparse
import select
import os
import socket
import struct
from socket_client import HEADER, receive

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

if not legacy:
    with tempfile.TemporaryDirectory() as tmp:
        directory = pathlib.Path(tmp) / "live"
        server = subprocess.Popen(["target/debug/x12-server", "--listen", directory, "--input-stdin"],
                                  env=dict(os.environ, X12_OUTPUT_SCALE="1/1"),
                                  stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            assert server.stderr.readline().strip() == "Ready"
            with subprocess.Popen(["target/client-test", directory / "display.sock", "surface"],
                                  stdout=subprocess.PIPE, text=True) as client:
                try:
                    for label, commands in [("ready", "scale 5/4"), ("scaled", "press 49 0\nrelease\ngrow"),
                                            ("resized", "scale 1/1")]:
                        assert select.select([client.stdout], [], [], 10)[0], label
                        assert client.stdout.readline().strip() == label, label
                        server.stdin.write(commands + "\n")
                        server.stdin.flush()
                    assert client.wait(timeout=10) == 0
                finally:
                    if client.poll() is None:
                        client.kill()
            with subprocess.Popen(["target/client-test", directory / "display.sock", "text"],
                                  stdout=subprocess.PIPE, text=True) as client:
                try:
                    assert select.select([client.stdout], [], [], 10)[0]
                    assert client.stdout.readline().strip() == "text-ready"
                    server.stdin.write("press 8 8\nkey 40 17\nkey 18 1\nkey 40 17\n")
                    server.stdin.flush()
                    assert client.wait(timeout=10) == 0
                finally:
                    if client.poll() is None:
                        client.kill()
            print("PASS: C UTF-8 text, borrowed bytes and queued cancellation")
        finally:
            server.terminate()
            server.wait(timeout=5)
    print("PASS: C surfaces, 1x/2x, resize, logical click and image limit fallback")

    # Inspect C encoder bytes directly without running the X12 decoder.
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as listener:
        path = tmp + "/capture"
        listener.bind(path)
        listener.listen(1)
        listener.settimeout(5)
        with subprocess.Popen(["target/client-test", path, "capture"]) as proc:
            try:
                conn, _ = listener.accept()
                with conn:
                    conn.settimeout(5)
                    prefix = bytes.fromhex("00000007 00000000 00000000 00000003 00000002")
                    requests = [
                        (0, bytes.fromhex("00000000 00000002 00000100 00000000")),
                        (2, bytes.fromhex("00000007 00000003 00000002")),
                        (18, prefix + bytes.fromhex("00000002 563412ff 01020304 05060708 090a0b0c 0d0e0f10 11121314")),
                        (18, prefix + bytes.fromhex("00000001 56341200 01020300 05060700 090a0b00 0d0e0f00 11121300")),
                    ]
                    for seq, (op, expected) in enumerate(requests, 1):
                        fields = HEADER.unpack(receive(conn, 28))
                        assert fields == (b"X12\x01", 28+len(expected), 0, 0, op, seq, 0)
                        assert receive(conn, len(expected)) == expected
                        body = struct.pack(">8I", 1, 0, 2, 65536, 1024, 1, 12, 256) if op == 0 else b""
                        conn.sendall(HEADER.pack(b"X12\x01", 28+len(body), 1, 0, op, seq, 0)+body)
                assert proc.wait(timeout=5) == 0
            finally:
                if proc.poll() is None:
                    proc.kill()
    print("PASS: captured C wire bytes, odd stride, no padding and canonical X")

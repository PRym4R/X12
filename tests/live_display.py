"""Guest side of live_display.mjs. Run only in a private test directory."""
from contextlib import ExitStack
from pathlib import Path
import os
import select
import socket
import subprocess
import sys
import tempfile
import time

from socket_client import Client, SERVER


def relay(path):
    # Opaque byte forwarding. SSH EOF must close the display socket even
    # when no further display events are expected.
    with socket.socket(socket.AF_UNIX) as peer:
        peer.connect(path)
        while True:
            for source in select.select([0, peer], [], [])[0]:
                data = os.read(0, 65536) if source == 0 else peer.recv(65536)
                if not data:
                    return
                if source == 0:
                    peer.sendall(data)
                else:
                    sys.stdout.buffer.write(data)
                    sys.stdout.buffer.flush()


def run(tmp):
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = subprocess.Popen([SERVER, "--listen", directory, "--input-stdin"],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def send(cmd, disconnected=None):
        print(cmd, file=server.stdin, flush=True)
        reply = server.stderr.readline().strip()
        if disconnected is not None and reply.startswith(f"Session {disconnected}: "):
            print(reply, file=sys.stderr)
            reply = server.stderr.readline().strip()
        assert reply == "Input processed", (cmd, reply)

    def stage(message):
        print(message, flush=True)
        if input() != "next":
            raise RuntimeError("unexpected controller response")

    try:
        assert server.stderr.readline().strip() == "Ready"
        with ExitStack() as stack:
            local = Client(stack, path, v02=True)
            local.call(2, 1, 64, 48)
            local.call(3, 1, 0, 0, 64, 48, 0x123456)
            local.call(3, 1, 63, 47, 2, 1, 0, error=2)
            local.call(7, 1, 10, 10, 64, 48)
            local.call(8, 1, 1)
            local.call(11, 1, 7)
            assert local.call(10, 10, 10, 1, 1) == (0x123456,)
            stage(f"{path} {local.namespace}")
            # L covers [10,74), R covers [40,104). Readback is private.
            assert local.call(10, 45, 17, 1, 1) == (0x123456,)
            assert local.call(10, 90, 17, 1, 1) == (0,)
            # Focus the lower client without raising it above the remote one.
            send('wm none')
            send('press 15 17')
            local.event(1, (1, 5, 7))
            send("space")
            local.event(2, (1, 57, 1))
            send('wm 0')
            send('press 45 17')
            send("space")
            send("grow")
            print("resize", flush=True)
            disconnected = int(input())
            assert disconnected != local.namespace
            # The next command arrives after the host kills the SSH process.
            # Retry only while the remote window still covers this pixel.
            deadline = time.monotonic() + 8
            while True:
                send("press 45 17", disconnected)
                if select.select([local.sock], [], [], 0.1)[0]:
                    break
                assert time.monotonic() < deadline, "remote window survived disconnect"
            local.event(1, (1, 35, 7))
            send("space", disconnected)
            local.event(2, (1, 57, 1))
            local.call(3, 1, 0, 0, 64, 48, 0x456789)
            local.call(8, 1, 1)
            local.call(1)
            assert local.call(10, 45, 17, 1, 1) == (0x456789,)
            stage("local-ok")
            local.call(1)
            print("done", flush=True)
    finally:
        server.terminate()
        server.wait(timeout=5)


if __name__ == "__main__":
    if len(sys.argv) == 2:
        relay(sys.argv[1])
    else:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            run(tmp)

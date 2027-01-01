"""Guest benchmark controller. See bench.mjs for the SSH driver."""
import base64
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time
from socket_client import HEADER, receive

N = 100
WARM = 8


def packet(seq, op, *args, tail=b""):
    body = struct.pack(f">{len(args)}I", *args) + tail
    return HEADER.pack(b"X12\x01", 28 + len(body), 0, 0, op, seq, 0) + body


def check(data, seq, ops):
    for i, op in enumerate(ops):
        fields = HEADER.unpack_from(data, i * 28)
        assert fields[:6] == (b"X12\x01", 28, 1, 0, op, seq+i), fields


def cpu():
    fields = Path(f"/proc/{server.pid}/stat").read_text().split()
    return int(fields[13]) + int(fields[14])


def emit(**kwargs):
    print(json.dumps(kwargs), flush=True)


def ready():
    assert input() == 'ready'


def run(path):
    emit(path=str(path), n=N, warm=WARM, hz=os.sysconf('SC_CLK_TCK'))
    ready()
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(10)
        s.connect(str(path))
        s.sendall(packet(1, 0, 0, 2, 8, 0))
        setup = receive(s, 60)
        assert HEADER.unpack_from(setup)[:6] == (b'X12\x01', 60, 1, 0, 0, 1)
        assert struct.unpack_from('>7I', setup, 32) == (0, 2, 65536, 1024, 1, 12, 8)
        s.sendall(packet(2, 2, 1, 128, 64) + packet(3, 7, 1, 0, 0, 128, 64))
        check(receive(s, 56), 2, [2, 7])
        seq = 4
        fills = [(3, (1, i*16, 0, 16, 64, 0x112200+i), b"") for i in range(8)]
        end = [(8, (1, 1), b""), (1, (), b"")]
        rgb = [(13, (1, 0, 0, 128, 64), bytes.fromhex('114477') * 8192)]
        for name, actions in [('sync', end[-1:]), ('draw', fills+end), ('rgb', rgb+end)]:
            for batch in ([False] if name == 'sync' else [False, True]):
                ops = [op for op, _, _ in actions]
                templates = [packet(0, op, *args, tail=tail) for op, args, tail in actions]
                emit(name=name, batch=batch, seq=seq, ops=ops,
                     templates=[base64.b64encode(b).decode() for b in templates])
                samples = []
                for i in range(WARM+N):
                    packets = [packet(seq+j, op, *args, tail=tail)
                               for j, (op, args, tail) in enumerate(actions)]
                    groups = [b''.join(packets)] if batch else packets
                    size = 28 * (len(ops) if batch else 1)
                    if i == WARM:
                        start_cpu = cpu()
                    t = time.perf_counter_ns()
                    replies = []
                    for group in groups:
                        s.sendall(group)
                        replies.append(receive(s, size))
                    elapsed = time.perf_counter_ns()-t
                    check(b''.join(replies), seq, ops)
                    if i >= WARM:
                        samples.append(elapsed)
                    seq += len(ops)
                emit(local=samples, ticks=cpu()-start_cpu)
                ready()
                start_cpu = cpu()
                emit(go=True)
                ready()
                emit(ticks=cpu()-start_cpu)
        # Check the last RGB upload on both sessions.
        s.sendall(packet(seq, 4, 1, 127, 63))
        assert receive(s, 32)[28:] == bytes.fromhex('00114477')
        emit(done=seq)
        ready()


# The SSH controller uses a pipe for its ready/response protocol.
root = Path(__file__).resolve().parents[1]
if sys.stdin.isatty():
    sys.exit(f"This is the SSH benchmark. For the display test run: python3 {root}/tools/bench.py")
binary = root / "target/release/x12-server"
if not binary.is_file() or not os.access(binary, os.X_OK):
    sys.exit(f"Missing executable {binary}. Build the release server first.")

with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    directory = Path(tmp) / "bench"
    server = subprocess.Popen([binary, "--listen", directory],
                              stderr=subprocess.PIPE, text=True)
    try:
        assert server.stderr.readline().strip() == "Ready"
        run(directory / "display.sock")
    finally:
        server.terminate()
        server.wait(timeout=5)

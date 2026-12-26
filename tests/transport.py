"""Replay headless presentation over SCM_RIGHTS and a controlled TCP relay."""
from contextlib import ExitStack
import fcntl
import mmap
import os
from pathlib import Path
import platform
import select
import socket
import struct
import subprocess
import tempfile
import time

from socket_client import Client, HEADER, SERVER, receive


def packet(seq, op, *words, data=b""):
    body = struct.pack(f">{len(words)}I", *words) + data
    return HEADER.pack(b"X12\x01", 28 + len(body), 0, 0, op, seq, 0) + body


def fragments(sock, data):
    # Cut inside the magic, length, sequence and payload fields.
    start = 0
    for end in (1, 6, 13, 27, 31, len(data)-1, len(data)):
        if start < end <= len(data):
            sock.sendall(data[start:end])
            start = end
            time.sleep(0.001)


def reply(sock):
    magic, n, kind, major, op, seq, _ = HEADER.unpack(receive(sock, 28))
    assert magic == b"X12\x01" and 28 <= n <= 65536 and n % 4 == 0
    return seq, kind, major, op, struct.unpack(f">{(n-28)//4}I", receive(sock, n-28))


class Link:
    """Pump bytes explicitly so tests can pause or lose either direction."""
    def __init__(self, stack, path, remote):
        self.remote = remote
        self.server = stack.enter_context(socket.socket(socket.AF_UNIX))
        self.server.settimeout(6)
        self.server.connect(str(path))
        self.client = self.server
        if remote:
            with socket.socket() as listener:
                listener.bind(("127.0.0.1", 0))
                listener.listen(1)
                listener.settimeout(6)
                self.client = stack.enter_context(socket.create_connection(listener.getsockname(), 6))
                self.bridge = stack.enter_context(listener.accept()[0])
            for sock in (self.client, self.bridge):
                sock.settimeout(6)
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        flags = 64 | 256 | 512 | 1024
        if not remote:
            flags |= 32
        self.send(packet(1, 0, 0, 2, flags, 0))
        seq, kind, major, op, setup = self.read()
        assert (seq, kind, major, op) == (1, 1, 0, 0)
        self.namespace = setup[0]
        assert setup[1:] == (0, 2, 65536, 1024, 1, 12, flags)
        self.send(packet(2, 2, 1, 8, 8) + packet(3, 7, 2, 0, 0, 4, 4))
        assert self.read() == (2, 1, 0, 2, ())
        assert self.read() == (3, 1, 0, 7, ())

    def send(self, data, fd=None):
        if self.remote:
            assert fd is None
            self.client.sendall(data)
            fragments(self.server, receive(self.bridge, len(data)))
        else:
            if fd is not None:
                rights = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack("i", fd))]
                assert self.client.sendmsg([data[:1]], rights) == 1
                data = data[1:]
            self.client.sendall(data)

    def read(self):
        if self.remote:
            header = receive(self.server, 28)
            size = HEADER.unpack(header)[1]
            assert 28 <= size <= 65536
            fragments(self.bridge, header + receive(self.server, size-28))
        return reply(self.client)


def damage(seq, count, cookie):
    return packet(seq, 26, 2, 1, cookie, 4, 4, 2, 1,
                  *((0xffffffff, 0, 3, 2) * count))


def replay(stack, path, remote, peer):
    link = Link(stack, path, remote)
    region = (1, 0, 0, 8, 8, 1)
    initial = bytes.fromhex("335577ff") * 64
    updated = bytes.fromhex("12345600") * 64
    if remote:
        link.send(packet(4, 18, *region, data=initial))
    else:
        buf = stack.enter_context(os.fdopen(os.memfd_create("trace", os.MFD_ALLOW_SEALING), "w+b"))
        buf.truncate(len(initial))
        view = stack.enter_context(mmap.mmap(buf.fileno(), len(initial)))
        view[:] = initial
        fcntl.fcntl(buf, fcntl.F_ADD_SEALS, 0x17)
        link.send(packet(4, 19, *region), buf.fileno())
    assert link.read() == (4, 1, 0, 18 if remote else 19, ())
    link.send(damage(5, 1, 41))
    events = [link.read() for _ in range(3)]
    assert events == [(5, 1, 0, 26, ()), (5, 3, 2, 1, (2, 1, 41)), (5, 3, 2, 2, (2, 1, 41))]
    tail = damage(7, 65, 42) + packet(8, 1)
    if remote:
        upload = packet(6, 18, *region, data=updated)
        link.send(upload[:-1])
        assert not select.select([link.server], [], [], 0.03)[0]
        assert peer.call(1) == ()
        link.send(upload[-1:] + tail)
    else:
        view[:] = updated
        link.send(packet(6, 20, *region) + tail)
    # Hold replies while a different connection continues to draw.
    assert select.select([link.server], [], [], 5)[0]
    peer.call(3, 1, 0, 0, 1, 1, 0x778899)
    peer.call(8, 1, 1)
    assert peer.pixel() == 0x778899
    assert link.read() == (6, 1, 0, 18 if remote else 20, ())
    events.extend([link.read(), link.read()])
    assert events[-2:] == [(7, 2, 0, 26, (2,)), (8, 1, 0, 1, ())]
    link.send(packet(9, 10, 0, 0, 4, 4) + damage(10, 64, 43) + packet(11, 10, 0, 0, 4, 4))
    events.extend(link.read() for _ in range(5))
    assert events[-5:] == [
        (9, 1, 0, 10, (0x775533,)*16),
        (10, 1, 0, 26, ()), (10, 3, 2, 1, (2, 1, 43)), (10, 3, 2, 2, (2, 1, 43)),
        (11, 1, 0, 10, (0x563412,) + (0x775533,)*15),
    ]
    link.send(damage(10, 1, 43))  # Old sequence is fatal, never replayed.
    assert link.server.recv(1) == b""
    return events


def interrupted(path, peer):
    namespaces = set()
    for failure in ("upload", "damage", "lost-ack", "fresh"):
        with ExitStack() as stack:
            link = Link(stack, path, True)
            assert link.namespace not in namespaces
            namespaces.add(link.namespace)
            link.send(packet(4, 10, 0, 0, 4, 4))
            assert link.read() == (4, 1, 0, 10, (0,)*16)
            upload = packet(5, 18, 1, 0, 0, 8, 8, 1, data=b"\xff"*256)
            if failure == "upload":
                link.send(upload[:-1])
            else:
                link.send(upload)
                assert link.read() == (5, 1, 0, 18, ())
                request = damage(6, 1, 50)
                link.send(request[:-1] if failure == "damage" else request)
                if failure == "lost-ack":
                    assert reply(link.server) == (6, 1, 0, 26, ())
                    # Deliberately discard the reply before forwarding any bytes.
                if failure == "fresh":
                    assert link.read() == (6, 1, 0, 26, ())
                    assert link.read()[1:] == (3, 2, 1, (2, 1, 50))
                    assert link.read()[1:] == (3, 2, 2, (2, 1, 50))
                    link.send(packet(7, 10, 0, 0, 4, 4))
                    assert link.read() == (7, 1, 0, 10, (0xffffff,)*16)
            link.client.shutdown(socket.SHUT_WR)
            assert link.bridge.recv(1) == b""
            link.server.shutdown(socket.SHUT_WR)
            if failure in ("upload", "damage"):
                assert link.server.recv(1) == b""
            assert peer.pixel() == 0x778899


if platform.system() != "Linux" or platform.machine() != "x86_64":
    raise SystemExit(0)

with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    directory = Path(tmp) / "session"
    path = directory / "display.sock"
    server = stack.enter_context(subprocess.Popen([SERVER, "--listen", directory], stderr=subprocess.PIPE))
    stack.callback(server.terminate)
    assert server.stderr.readline().strip() == b"Ready"
    peer = Client(stack, path)
    peer.paint(1)
    with ExitStack() as local:
        expected = replay(local, path, False, peer)
    with ExitStack() as remote:
        assert replay(remote, path, True, peer) == expected
    interrupted(path, peer)
print("PASS: SHM vs fragmented loopback TCP, 64/65 rectangles, stale sequence, disconnect and lost ACK")

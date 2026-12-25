"""Linux x86-64. Exercise the operator approval gate on real Unix sockets."""
from contextlib import ExitStack
import os
from pathlib import Path
import select
import socket
import subprocess
import tempfile
from socket_client import Client, HEADER, SERVER


def line():
    assert select.select([server.stderr], [], [], 4)[0], "operator response timeout"
    return server.stderr.readline().strip()


def command(cmd, expected):
    print(cmd, file=server.stdin, flush=True)
    reply = line()
    assert reply == expected, (cmd, reply)


def pending():
    stream = stack.enter_context(socket.socket(socket.AF_UNIX))
    stream.settimeout(4)
    stream.connect(str(path))
    msg = line().split()
    assert msg[0] == "Pending" and msg[2:] == [
        f"pid={os.getpid()}", f"uid={os.getuid()}", f"gid={os.getgid()}"]
    return stream, int(msg[1])


def approve():
    sock, request = pending()
    command(f"allow {request}", "Approved")
    c = Client.__new__(Client)
    c.sock, c.seq = sock, 0
    c.namespace, *limits = c.call(0, 0, 2, 2, 0)
    assert c.namespace == request
    return c


def closed(sock):
    try:
        assert sock.recv(1) == b""
    except ConnectionResetError:
        pass


with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
    directory = Path(tmp) / "display"
    path = directory / "display.sock"
    server = subprocess.Popen([SERVER, "--listen", directory, "--approve-stdin"],
                              stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert line() == "Ready"
        denied, request = pending()
        denied.sendall(HEADER.pack(b"X12\x01", 28, 0, 0, 0, 1, 0))
        assert not select.select([denied], [], [], 0.15)[0]
        command(f"deny {request}", "Denied")
        closed(denied)
        command(f"allow {request}", "Unknown request")
        early, request = pending()
        command(f"allow {request}", "Approved")
        command(f"kick {request}", "Disconnect requested")
        closed(early)
        a, b = approve(), approve()
        a.paint(11)
        b.paint(22)
        a.call(11, 1, 1)
        b.call(11, 1, 1)
        assert a.pixel() == 11 and b.pixel() == 22
        command("press 0 0", "Input processed")
        b.event(1, (1, 0, 0))
        command(f"kick {b.namespace}", "Disconnect requested")
        closed(b.sock)
        untrusted, new_id = pending()
        assert new_id != b.namespace
        command(f"allow {b.namespace}", "Unknown request")
        command(f"deny {new_id}", "Denied")
        closed(untrusted)
        command("press 0 0", "Input processed")
        a.event(1, (1, 0, 0))
        a.call(1)
        assert a.pixel() == 11
        waiting = [pending() for _ in range(8)]
        extra = stack.enter_context(socket.socket(socket.AF_UNIX))
        extra.settimeout(4)
        extra.connect(str(path))
        closed(extra)
        a.call(1)
        for sock, _ in waiting:
            sock.settimeout(20)
            closed(sock)
        command(f"allow {waiting[0][1]}", "Unknown request")
        a.call(1)
        last, _ = pending()
        server.stdin.close()
        closed(last)
        a.call(1)
        print("PASS: pre-Setup denial, peer credentials, one-shot approval, revocation, queue bound and EOF")
    finally:
        server.terminate()
        server.wait(timeout=5)

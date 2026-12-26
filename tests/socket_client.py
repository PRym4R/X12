"""Exercise concurrent Draft 0.1 sessions through an actual Unix socket."""
import socket
import struct

HEADER = struct.Struct(">4sIBBHQQ")
SERVER = "target/debug/x12-server"


def receive(sock, count):
    data = bytearray()
    while len(data) < count:
        part = sock.recv(count - len(data))
        if not part:
            raise EOFError("connection closed")
        data.extend(part)
    return data


class Client:
    def __init__(self, stack, path, *, v02=False, max_side=1024, features=None):
        self.sock = stack.enter_context(socket.socket(socket.AF_UNIX))
        self.sock.settimeout(4)
        self.sock.connect(str(path))
        self.seq = 0
        if features is not None:
            self.namespace, *limits = self.call(0, 0, 2, features, 0)
            assert limits[-1] == features
            return
        if v02:
            self.namespace, *limits = self.call(0, 0, 2, 2, 5)
            assert limits == [0, 2, 65536, max_side, 1, 256, 7]
            return
        self.namespace, *limits = self.call(0)
        assert limits == [65536, max_side, 1]

    def call(self, op, *args, error=None, pixels=b"", fds=()):
        self.seq += 1
        body = struct.pack(f">{len(args)}I", *args)
        body += pixels
        frame = HEADER.pack(b"X12\x01", 28 + len(body), 0, 0, op, self.seq, 0) + body
        if fds:
            rights = struct.pack(f"={len(fds)}i", *fds)
            assert self.sock.sendmsg([frame[:1]], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]) == 1
            frame = frame[1:]
        self.sock.sendall(frame)
        magic, n, kind, major, minor, seq, _ = HEADER.unpack(receive(self.sock, 28))
        assert (magic, major, minor, seq) == (b"X12\x01", 0, op, self.seq)
        assert 28 <= n <= 65536 and n % 4 == 0
        reply = struct.unpack(f">{(n-28)//4}I", receive(self.sock, n-28))
        if error is not None:
            assert kind == 2 and reply == (error,)
        else:
            assert kind == 1, (op, reply)
        return reply

    def event(self, minor, args, expected_major=1):
        magic, n, kind, major, op, seq, _ = HEADER.unpack(receive(self.sock, 28))
        assert (magic, n, kind, major, op, seq) == (b"X12\x01", 40, 3, expected_major, minor, self.seq)
        assert struct.unpack(">III", receive(self.sock, 12)) == args

    def text(self, minor, window, text="", anchor=0, cursor=0):
        body = struct.pack(">III", window, anchor, cursor) + text.encode("utf-8")
        fields = HEADER.unpack(receive(self.sock, 28))
        assert fields[:6] == (b"X12\x01", 28+len(body), 3, 4, minor, self.seq), fields
        assert receive(self.sock, len(body)) == body

    def paint(self, color):
        self.call(2, 1, 1, 1)
        self.call(3, 1, 0, 0, 1, 1, color)
        self.call(7, 1, 0, 0, 1, 1)
        self.call(8, 1, 1)

    def pixel(self):
        return self.call(10, 0, 0, 1, 1)[0]

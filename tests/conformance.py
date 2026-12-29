"""Independent Draft 0.1 client. Uses only the Python standard library."""
import struct
import subprocess
import sys

HEADER = struct.Struct(">4sIBBHQQ")
EXE = sys.argv[1] if len(sys.argv) > 1 else "target/debug/x12-server"


def packet(seq, opcode, *words):
    tail = words[-1] if words and isinstance(words[-1], bytes) else None
    if tail is not None:
        words = words[:-1]
    body = struct.pack(f">{len(words)}I", *words) + (tail or b"")
    return HEADER.pack(b"X12\x01", 28 + len(body), 0, 0, opcode, seq, 0) + body


def run(data):
    return subprocess.run([EXE], input=data, capture_output=True, timeout=5)


def exchange(cases, feedback=False):
    data = b"".join(packet(i, *req) for i, (req, _, _) in enumerate(cases, 1))
    result = run(data)
    assert result.returncode == 0, result.stderr
    offset = previous = 0
    for i, (req, kind, expected) in enumerate(cases, 1):
        magic, size, k, major, op, seq, stamp = HEADER.unpack_from(result.stdout, offset)
        assert (magic, size, k, major, op, seq) == (
            b"X12\x01", 28 + 4 * len(expected), kind, 0, req[0], i
        ), (i, req)
        assert stamp >= previous
        previous = stamp
        assert struct.unpack_from(f">{len(expected)}I", result.stdout, offset + 28) == expected
        offset += size
        if feedback and req[0] == 17 and kind == 1:
            for event in (1, 2):
                fields = HEADER.unpack_from(result.stdout, offset)
                assert fields[:6] == (b"X12\x01", 40, 3, 2, event, i)
                assert fields[6] >= previous
                previous = fields[6]
                assert struct.unpack_from(">III", result.stdout, offset+28) == req[1:]
                offset += 40
    assert offset == len(result.stdout)


setup = ((0,), 1, (1, 65536, 1024, 1))
red = 0xFF0044
cases = [
    setup,
    ((2, 7, 4, 3), 1, ()),
    ((3, 7, 1, 1, 3, 2, red), 1, ()),
    ((1,), 1, ()),
    ((3, 7, 1, 1, 0xFFFFFFFF, 1, 0), 2, (2,)),
    ((2, 8, 1, 1), 2, (3,)),
]
for y in range(3):
    for x in range(4):
        cases.append(((4, 7, x, y), 1, (red if x and y else 0,)))
exchange(cases + [
    ((5, 7), 1, ()),
    ((4, 7, 0, 0), 2, (4,)),
    ((2, 8, 1025, 1), 2, (3,)),
    ((99,), 2, (1,)),
    ((1,), 1, ()),
])
exchange([setup, ((4, 7, 0, 0), 2, (4,))])
for bad in [packet(1, 1), packet(1, 0) * 2, packet(1, 0)[:-1], bytes(28)]:
    assert run(bad).returncode != 0
print("PASS: setup, pipeline, sync, all 12 pixels, limits, errors and session cleanup")

blue = 0x3366FF
exchange([
    setup,
    ((6,), 1, (640, 400, 16, 16377)),
    ((7, 7, 1, 1, 2, 2), 1, ()),
    ((7, 7, 0, 0, 2, 2), 2, (2,)),
    ((2, 7, 2, 2), 1, ()),
    ((3, 7, 0, 0, 2, 2, red), 1, ()),
    ((8, 7, 7), 1, ()),
    ((7, 8, 2, 2, 2, 2), 1, ()),
    ((3, 7, 0, 0, 2, 2, blue), 1, ()),
    ((10, 1, 1, 2, 2), 1, (red,) * 4),
    ((8, 8, 7), 1, ()),
    ((5, 7), 1, ()),
    ((8, 8, 7), 2, (4,)),
    ((2, 7, 1, 1), 1, ()),
    ((8, 8, 7), 2, (2,)),
    ((10, 1, 1, 3, 3), 1, (red, red, 0, red, blue, blue, 0, blue, blue)),
    ((10, 2, 2, 1, 2), 1, (blue, blue)),
    ((9, 8), 1, ()),
    ((10, 2, 2, 2, 2), 1, (red, 0, 0, 0)),
    ((3, 7, 0, 0, 1, 1, blue), 1, ()),
    ((9, 7), 1, ()),
    ((7, 7, 639, 399, 1, 1), 1, ()),
    ((8, 7, 7), 1, ()),
    ((10, 639, 399, 1, 1), 1, (blue,)),
    ((10, 0, 0, 640, 400), 2, (3,)),
    ((10, 0, 0, 0xFFFFFFFF, 1), 2, (2,)),
    ((10, 0, 0, 640, 25), 1, (0,) * 16000),
])
exchange([setup] + [((7, i, 0, 0, 1, 1), 1, ()) for i in range(1, 17)]
         + [((7, 17, 0, 0, 1, 1), 2, (3,))])
print("PASS: stacking, Present lifetime, clipping, ID reuse, display limits")

# Extended Setup failure terminates the stream before pipelined Sync.
for offer, error in [((0,), 2), ((0, 3, 0, 0), 5), ((1, 2, 0, 0), 5),
                     ((0, 2, 2, 0), 6), ((0, 2, 0x80000000, 0), 6)]:
    result = run(packet(1, 0, *offer) + packet(2, 1))
    assert result.returncode == 0 and len(result.stdout) == 32
    assert HEADER.unpack_from(result.stdout)[:6] == (b"X12\x01", 32, 2, 0, 0, 1)
    assert struct.unpack_from(">I", result.stdout, 28) == (error,)
exchange([((0, 0, 2, 1, 0x80000002), 1, (1, 0, 2, 65536, 1024, 1, 12, 1)),
          ((2, 1, 1, 1), 1, ()), ((12, 1, 0, 17, 0x80000000), 1, ()),
          ((4, 1, 0, 0), 1, (17,)), ((11, 1, 1), 2, (1,)), ((1,), 1, ())])
exchange([((0, 0, 2, 0, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 0)),
          ((12,), 2, (1,)), ((36,), 2, (1,)), ((37,), 2, (1,)), ((1,), 1, ())])
print("PASS: Draft 0.2 negotiation, terminal rejection and feature gating")

# Distinct pixels expose incorrect source offsets after clipping.
v02 = ((0, 0, 2, 0, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 0))
cases = [v02, ((2, 1, 3, 3), 1, ())]
for i in range(9):
    cases.append(((3, 1, i % 3, i // 3, 1, 1, i + 1), 1, ()))
for x in (-2, -1, 0, 637, 638, 639):
    for y in (-2, -1, 0, 397, 398, 399):
        left, top = max(0, min(x, 636)), max(0, min(y, 396))
        pixels = tuple(1 + (j-y)*3 + i-x if x <= i < x+3 and y <= j < y+3 else 0
                       for j in range(top, top+4) for i in range(left, left+4))
        cases.extend([((7, 1, x & 0xffffffff, y & 0xffffffff, 3, 3), 1, ()),
                      ((8, 1, 1), 1, ()), ((10, left, top, 4, 4), 1, pixels),
                      ((9, 1), 1, ())])
for x, y in [(-3, 0), (640, 0), (0, -3), (0, 400), (-2**31, 0),
             (2**31-1, 0), (0, -2**31), (0, 2**31-1)]:
    cases.append(((7, 1, x & 0xffffffff, y & 0xffffffff, 3, 3), 2, (2,)))
for w, h in [(0, 1), (1, 0), (641, 1), (1, 401), (0xffffffff, 1), (1, 0xffffffff)]:
    cases.append(((7, 1, 0, 0, w, h), 2, (2,)))
exchange(cases + [((1,), 1, ())])
exchange([setup, ((7, 1, 0xffffffff, 0, 3, 3), 2, (2,)),
          ((7, 1, 639, 399, 3, 3), 2, (2,))])
print("PASS: 36 clipped positions, signed extremes, dimensions and legacy bounds")

rgb = ((0, 0, 2, 8, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 8))
block = bytes.fromhex("010203 112233 aabbcc 00ff00")
cases = [rgb, ((2, 1, 4, 3), 1, ()), ((7, 2, 0, 0, 4, 3), 1, ()),
         ((13, 1, 1, 1, 2, 2, block), 1, ()), ((8, 2, 1), 1, ())]
for args in [(1,), (1, 1, 1, 2, 2, bytes(11)), (1, 1, 1, 2, 2, bytes(13)),
             (1, 3, 1, 2, 2, block), (1, 1, 1, 0, 1), (1, 0, 0, 0xffffffff, 2),
             (1, 0xffffffff, 1, 2, 2, block)]:
    cases.append(((13, *args), 2, (2,)))
expected = (0, 0, 0, 0, 0, 0x010203, 0x112233, 0, 0, 0xaabbcc, 0x00ff00, 0)
cases.extend([((13, 2, 1, 1, 2, 2, block), 2, (4,)), ((8, 2, 1), 1, ()),
              ((13, 1, 1, 1, 1, 1, b"RGB"), 1, ()),
              ((4, 1, 1, 1), 1, (0x524742,)), ((10, 0, 0, 4, 3), 1, expected)])
exchange(cases)
for profile in (setup, v02):
    exchange([profile, ((13, 1, 1, 1, 2, 2, block), 2, (1,)), ((1,), 1, ())])
print("PASS: RGB24 feature gating, subrectangles, malformed requests and Present snapshot")

for profile in (setup, v02):
    exchange([profile, ((17, 1, 2, 3), 2, (1,))])
exchange([
    ((0, 0, 2, 64, 8), 1, (1, 0, 2, 65536, 1024, 1, 12, 72)),
    ((2, 1, 2, 2), 1, ()), ((7, 2, 0, 0, 2, 2), 1, ()),
    ((13, 1, 0, 0, 2, 2, block), 1, ()),
    ((17, 2, 1), 2, (2,)), ((17, 2, 9, 1), 2, (4,)),
    ((17, 2, 1, 0xffffffff), 1, ()),
    ((3, 1, 0, 0, 2, 2, red), 1, ()),
    ((10, 0, 0, 2, 2), 1, (0x010203, 0x112233, 0xaabbcc, 0x00ff00)),
    ((17, 2, 1, 0), 1, ()), ((5, 1), 1, ()),
    ((10, 0, 0, 2, 2), 1, (red,)*4), ((1,), 1, ()),
], feedback=True)
print("PASS: pipelined headless feedback, rejected frames and snapshot lifetime")

damage = (25, 2, 1, 3, 2, 1, 1)
for profile in (setup, v02):
    exchange([profile, ((*damage, 0, 0, 1, 1), 2, (1,))])
exchange([
    ((0, 0, 2, 1536, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 1536)),
    ((2, 1, 3, 2), 1, ()), ((7, 2, 0, 0, 3, 2), 1, ()),
    ((3, 1, 0, 0, 3, 2, 1), 1, ()),
    ((*damage, 0, 0, 1, 1), 1, ()),
    ((10, 0, 0, 3, 2), 1, (1,)*6),
    ((3, 1, 0, 0, 3, 2, 2), 1, ()),
    (damage, 2, (2,)),
    ((*damage, 0, 0, 1, 1, 1, 1, 0, 1), 2, (2,)),
    (damage + (0, 0, 1, 1)*65, 2, (2,)),
    ((10, 0, 0, 3, 2), 1, (1,)*6),
    ((*damage, 0xffffffff, 0, 2, 1, 2, 1, 0xffffffff, 1), 1, ()),
    ((10, 0, 0, 3, 2), 1, (2, 1, 1, 1, 1, 2)),
    ((25, 2, 1, 3, 2, 1, 1, 0x7fffffff, 0, 0xffffffff, 1), 1, ()),
    ((10, 0, 0, 3, 2), 1, (2, 1, 1, 1, 1, 2)),
])
print("PASS: damage baseline, clipping, bounds and atomic rejection")

for profile in (setup, v02):
    exchange([profile, ((18, 1, 0, 0, 1, 1, 1, b"abcd"), 2, (1,))])
exchange([
    ((0, 0, 2, 256, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 256)),
    ((2, 1, 3, 1), 1, ()), ((7, 2, 0, 0, 3, 1), 1, ()),
    ((18, 1, 0, 0, 3, 1, 1, bytes.fromhex("ff000000 ff000080 ff0000ff")), 1, ()),
    ((8, 2, 1), 1, ()), ((7, 3, 0, 0, 3, 1), 1, ()),
    ((18, 1, 0, 0, 3, 1, 2, bytes.fromhex("0000ff00 0000ff80 0000ffff")), 1, ()),
    ((18, 1, 0, 0, 3, 1, 2, bytes(11)), 2, (2,)),
    ((18, 1, 0, 0, 1, 1, 3, bytes(4)), 2, (2,)),
    ((18, 1, 1, 0, 0xffffffff, 1, 2, bytes(4)), 2, (2,)),
    ((4, 1, 0, 0), 1, (0xff0000,)), ((8, 3, 1), 1, ()),
    ((10, 0, 0, 3, 1), 1, (0xff, 0x80007f, 0xff0000)),
    ((3, 1, 0, 0, 1, 1, 0x123456), 1, ()), ((8, 3, 1), 1, ()),
    ((10, 0, 0, 1, 1), 1, (0x123456,)),
])
print("PASS: BGRX byte order, straight alpha over blue, bounds and opaque Fill")

# Golden decoder vectors independent of the C and Rust encoders.
exchange([
    ((0, 0, 2, 256, 0), 1, (1, 0, 2, 65536, 1024, 1, 12, 256)),
    ((2, 7, 3, 1), 1, ()), ((7, 8, 0, 0, 3, 1), 1, ()),
    ((18, bytes.fromhex("00000007 00000000 00000000 00000003 00000001 00000001 "
                        "56341200 563412ab 563412ff")), 1, ()),
    ((8, 8, 7), 1, ()), ((10, 0, 0, 3, 1), 1, (0x123456,)*3),
    ((18, 7, 0, 0, 1, 1, 2, bytes.fromhex("563412ff")), 1, ()),
    ((8, 8, 7), 1, ()), ((10, 0, 0, 1, 1), 1, (0x123456,)),
])

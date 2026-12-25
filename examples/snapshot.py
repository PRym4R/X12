"""Render a pixel landscape through Draft 0.1 and save the virtual display."""
import math
import os
import sys
import struct
import subprocess
import zlib
from pathlib import Path

header = struct.Struct(">4sIBBHQQ")
requests = []
art = {}


def send(op, *args):
    body = struct.pack(f">{len(args)}I", *args)
    requests.append(header.pack(b"X12\x01", 28 + len(body), 0, 0, op,
                                len(requests) + 1, 0) + body)


def rect(x, y, w, h, color):
    art[active].append((x, y, w, h, color))
    send(3, 1, x, y, w, h, color)


def window(number, x, y, w, h, color):
    global active
    active = number
    art[number] = []
    send(7, number, x, y, w, h)
    send(2, 1, w, h)
    rect(0, 0, w, h, color)
    if number > 1:
        rect(0, 0, w, 24, 0xFBEDD1)
        for i, c in enumerate([0xE55D48, 0xF9AA47, 0x26766C]):
            # The live demo uses server controls. Only the static snapshot needs dots.
            send(3, 1, 10 + i * 12, 9, 6, 6, c)


def present(number):
    send(8, number, 1)
    send(5, 1)


send(0)
window(1, 0, 0, 640, 400, 0x132238)
for y in range(8, 400, 16):
    for x in range(8, 640, 16):
        rect(x, y, 2, 2, 0x2D4056)
present(1)

window(2, 48, 36, 432, 288, 0x564478)
for i, c in enumerate([0x82517C, 0xC66274, 0xED8067, 0xFFA963]):
    rect(0, 64 + i * 32, 432, 32, c)
for dy in range(-56, 56, 4):
    radius = round(math.sqrt(56**2 - (dy+2)**2))
    rect(164-radius, 130+dy, radius*2, 4, 0xFFE39A)
for x in range(0, 432, 4):
    for offset, peak, color in [(118, 332, 0x674575), (138, 52, 0x352F58)]:
        y = min(216, offset + abs(x-peak)//8*4)
        rect(x, y, 4, 288-y, color)
rect(0, 216, 432, 72, 0x205463)
for i in range(8):
    rect(108+i*5, 216+i*9, 108-i*10, 3, 0xF8B565)
present(2)

window(3, 348, 196, 244, 164, 0x14786E)
for n, glyph in enumerate([[17, 10, 4, 10, 17], [4, 12, 4, 4, 14], [31, 1, 31, 16, 31]]):
    for y, row in enumerate(glyph):
        for x in range(5):
            if row & (16 >> x):
                rect(28+n*66+x*11, 56+y*11, 11, 11, 0xFFF0CC)
rect(28, 128, 187, 4, 0x83DAC2)
present(3)
if len(sys.argv) == 3 and sys.argv[1] == "--art":
    with Path(sys.argv[2]).open("w") as out:
        for number, rectangles in art.items():
            print(f"static const Rect art{number}[] = {{", file=out)
            for rect_data in rectangles:
                print("    {" + ", ".join(map(str, rect_data)) + "},", file=out)
            print("};", file=out)
    sys.exit(0)
if len(sys.argv) == 3 and sys.argv[1] == "--scene":
    Path(sys.argv[2]).write_bytes(b"".join(requests))
    sys.exit(0)

for y in range(0, 400, 25):
    send(10, 0, y, 640, 25)

server = os.environ.get("X12_SERVER", "target/debug/x12-server")
data = subprocess.check_output([server], input=b"".join(requests))
rows = bytearray()
offset = 0
for seq in range(1, len(requests)+1):
    _, size, kind, _, op, reply, _ = header.unpack_from(data, offset)
    if kind != 1 or seq != reply:
        raise RuntimeError(f"Request {seq} failed")
    if op == 10:
        for start in range(offset+28, offset+size, 640*4):
            rows.append(0)
            row = bytearray(data[start:start+640*4])
            del row[::4]
            rows.extend(row)
    offset += size
assert len(rows) == 400 * 1921


def chunk(tag, payload):
    return (struct.pack(">I", len(payload)) + tag + payload
            + struct.pack(">I", zlib.crc32(tag + payload)))


info = struct.pack(">IIBBBBB", 640, 400, 8, 2, 0, 0, 0)
Path("target/display.png").write_bytes(
    b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", info)
    + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))




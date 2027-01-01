"""Test-only CPU verification of an exported linear scanout page on stdin."""
import fcntl
import mmap
import struct
import sys

width, height, pitch = map(int, sys.argv[1:])
assert pitch >= width * 4
with mmap.mmap(0, pitch * height, access=mmap.ACCESS_READ) as pixels:
    # DMA_BUF_IOCTL_SYNC, START|READ and END|READ on Linux x86-64.
    fcntl.ioctl(0, 0x40086200, struct.pack("Q", 1))
    try:
        for row in range(height):
            start = row * pitch
            sys.stdout.buffer.write(pixels[start:start + width * 4])
    finally:
        fcntl.ioctl(0, 0x40086200, struct.pack("Q", 5))

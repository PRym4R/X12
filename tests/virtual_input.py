"""Synthetic evdev nodes for the opt-in disposable guest tests."""
import fcntl
import os
from pathlib import Path
import struct
import time


def create_device(keys=False, suffix=""):
    device = open("/dev/uinput", "wb", buffering=0)
    fcntl.ioctl(device, 0x40045564, 1)
    if keys:
        for code in (1, 18, 28, 29, 30, 40, 42, 56, 57, 60):
            fcntl.ioctl(device, 0x40045565, code)
    else:
        fcntl.ioctl(device, 0x40045564, 2)
        fcntl.ioctl(device, 0x40045565, 272)
        for axis in (0, 1, 6, 8):
            fcntl.ioctl(device, 0x40045566, axis)
    name = f"x12-test-{os.getpid()}-{keys}{suffix}"
    device.write(struct.pack("80sHHHHI256i", name.encode(), 3, 1, 1, 1, 0, *([0] * 256)))
    fcntl.ioctl(device, 0x5501)
    for _ in range(100):
        for node in Path("/sys/class/input").glob("event*"):
            if (node / "device/name").read_text().strip() == name:
                return device, Path("/dev/input") / node.name
        time.sleep(0.05)
    raise RuntimeError("No test input device")

# Contributing to X12

Start with the [quick start](docs/QUICKSTART.md). Run `make demo` on Linux
x86-64 to exercise a real connection without touching a physical display.
Check the [roadmap](docs/ROADMAP.md) for current priorities.

## Trace a request

Follow [hello.c](examples/hello.c) from [the public header](include/x12.h)
through [the C bridge](crates/client/src/ffi.rs) to the
[Rust client](crates/client/src/lib.rs). Both endpoints use the
[frame codec](crates/wire/src/lib.rs). The [server](crates/server/src/main.rs)
dispatches requests. [Socket admission](crates/server/src/local.rs) and
[display state](crates/server/src/display.rs) have separate responsibilities.

## Verify a change

1. Add a regression test. For protocol changes, describe the wire fields,
   limits and errors in the [draft](protocol/draft-0.2.md) and test with
   independent packets as in [conformance.py](tests/conformance.py).
   Exercise legacy connections when changing setup or event handling.
2. Run `make test`. For C API changes, update header comments and run
   `make docs`, `make demo` and `sh tests/install.sh`.
3. Add new distributable files to [the allowlist](tools/release-files.txt).
   Run `python3 tools/package.py` to check links and create a local ZIP.
   Keep binaries, guest disks and credentials out of the source tree.
4. Describe the observable change, tests run and any untested platforms
   in the pull request. Identify third-party code and retain its notices.

## Report a problem

Include the revision, OS, architecture, `rustc -V`, server flags, minimal
commands, expected result and actual output. For a running Unix listener,
include `target/release/x12-info PATH_TO_DISPLAY_SOCKET` output if possible.
Redact personal paths and private data. Report whether the failure occurs
in headless mode, the QEMU demo or standalone framebuffer mode.

## Source layout

| Path | Contents |
| --- | --- |
| crates/client/ | Rust client and C ABI |
| include/ | Public C header |
| crates/wire/ | Binary frame codec |
| crates/server/ | Software compositor, input, headless, fbdev and DRM/KMS backends |
| backends/sdl2/ | Experimental SDL2 video driver and build script |
| tests/ | Protocol, client, display, transport and installation checks |
| protocol/ | Wire drafts, buffer layout and presentation lifecycle |
| docs/ | Architecture draft and project roadmap |
| crates/editor/ | Experimental text editor for the QEMU guest |
| examples/ | Clients, decorator and window manager experiments |
| scripts/ | Windows PowerShell launcher, note storage and export |
| tools/ | Offline checks, source packaging and guest build |

See [Interactive QEMU demo](tools/qemu/README.md) for the diskless Linux build and mouse controls.
See [XWM](protocol/wm.md) for experimental external window policy,
the docking manager and its failure tests.

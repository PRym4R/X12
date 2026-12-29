# X12

X12 is an experimental window system for **Linux x86-64**. It draws windows
in software, handles input and lets local and remote applications share one
display. It runs without X11 or Wayland.

![X12 rendering a sunset over water with a second window in front](docs/display.png)

[Quick start](docs/QUICKSTART.md) · [Interactive demo](tools/qemu/README.md) · [Roadmap](docs/ROADMAP.md) · [Contributing](CONTRIBUTING.md)

## Try X12

You can reproduce the image above without changing your desktop settings.
Install the build tools for your distribution, then run the demo from the
project directory.

**Void Linux**

```sh
sudo xbps-install -S base-devel rust cargo python3 procps-ng coreutils
```

**Debian 13**

```sh
sudo apt install build-essential cargo rustc python3 procps coreutils
```

**Run the demo**

```sh
make demo
```

The demo starts a temporary server, checks that a C application can draw
a window and saves the landscape to **`target/display.png`**. Open that
file in an image viewer. No window will pop up on your desktop.

To move windows and type in the editor, follow the [interactive QEMU guide](tools/qemu/README.md).
It explains how to build a Linux guest and launch it from Windows.

## What you can do today

- **Share a display.** Run a local application alongside one connected
  [over SSH](docs/SESSIONS.md#shared-display-over-ssh).
- **Change how windows behave.** A separate [window manager](protocol/wm.md)
  can arrange windows, handle focus and switch between layouts.
- **Write applications.** Start with [a small C example](examples/hello.c),
  use the [Rust client](crates/client/src/lib.rs) or try the experimental
  [SDL2 driver](docs/SDL2.md). SDL2 applications need to be relinked.
- **Adjust the display.** Change [scaling](docs/DISPLAY.md#single-output-scaling)
  while applications are running on a single output.
- **Work with text.** Type in English or Russian and share up to 16 KiB
  of [clipboard text](protocol/draft-0.2.md#text-clipboard) between focused applications.

### X12 Edit

The [demo editor](tools/qemu/README.md#x12-edit) supports mouse selection,
copy and paste, undo and redo. You can save a note in the virtual machine
and export it to the host.

![X12 Edit with English and Russian text](docs/editor.png)

## Development status

X12 is a development snapshot. The Rust and C interfaces and the two
experimental protocol drafts can still change. The default renderer uses
the CPU. The [optional display backends](docs/DISPLAY.md) take control of
the screen, so test them in a disposable virtual machine.

The current work focuses on passing frames directly to a virtual display
and telling applications when they can safely reuse each frame. The latest
[asynchronous display path](protocol/draft-0.2.md#asynchronous-direct-scanout-core-37)
and [combined synchronization](protocol/draft-0.2.md#combined-fences-core-36)
still need testing in a VirtIO guest. Physical GPU validation and
multi-monitor support are on the [roadmap](docs/ROADMAP.md).

## Explore the project

| Goal | Start here |
| --- | --- |
| Build a client or run the test suite | [First window](docs/QUICKSTART.md) · [C example](examples/hello.c) · [C API](include/x12.h) |
| Connect applications locally or remotely | [Clients and sessions](docs/SESSIONS.md) |
| Set up a display, mouse or keyboard | [Linux display and input](docs/DISPLAY.md) |
| Launch the guest or export a note | [QEMU guide](tools/qemu/README.md) · [PowerShell launcher](scripts/demo.ps1) |
| Understand how X12 works | [Design](docs/DESIGN.md) · [Protocol](protocol/draft-0.2.md) · [Performance](docs/PERFORMANCE.md) |
| Find the code or contribute | [Source map](CONTRIBUTING.md#source-layout) · [0.1.0 release notes](RELEASE.md) |

## Origins and license

X12 is an independent project inspired by [X.Org’s X12 design notes](https://www.x.org/Development/X12/).
It has no official affiliation with X.Org.

Original code and documentation are available under [MIT](LICENSE-MIT)
or [Apache-2.0](LICENSE-APACHE). The dwm example retains its
[upstream notice](examples/dwm-x12/LICENSE).

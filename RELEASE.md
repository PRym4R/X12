# X12 development snapshot (package version 0.1.0)

This independent experimental project targets Linux x86-64. It has no
official X.org status. Package version 0.1.0 includes two experimental
application protocol profiles, [0.1](protocol/draft-0.1.md) and
[0.2](protocol/draft-0.2.md). The wire layout, C ABI, Rust API and private
manager interfaces may change. Historical design and audit notes record
earlier decisions. Use the protocol drafts and tests for current behavior.

## Verify and build

On Debian 13 x86-64 install rustc, cargo, gcc, libc6-dev, python3, procps
and coreutils. The verification environment used Debian 13.8, rustc and
Cargo 1.85.1, GCC 14.2.0 and Python 3.13.5. All four Cargo packages are
local. Extract the ZIP to a writable directory on a filesystem allowing
execution. In the extracted x12-0.1.0 directory run

```sh
sha256sum -c SHA256SUMS
sh tools/check.sh
```

The check runs Rust tests and fourteen integration suites, renders a PNG and
builds release artifacts. The approval expiry test waits 15 seconds.
Find the server at `target/release/x12-server`, the client library at
`target/release/libx12.a` and the snapshot at `target/display.png`.
Use the [README](README.md) for the separate SSH, benchmark and QEMU
procedures. None of those are needed for the offline checks.

The SHA-256 of the ZIP identifies the exact distribution. The internal
manifest covers all files except itself. To regenerate the source package
run `python3 tools/package.py` from the project root. This regenerates
the archive and checksum in target. Reproducibility applies to the source
archive with the tested Python and zlib, not to compiled binaries.

## Scope and limitations

- The headless server uses one 640 × 400 output at 1x by default. Eight simultaneous
  Unix sessions, one mutable image and 16 windows per session are supported.
- SSH tests use a trusted relay and synthetic input. No native TCP listener,
  encrypted X12 transport or session resumption is included. The optional
  approval mode identifies the local socket peer only. Use a trusted host.
- Standalone fbdev and DRM/KMS support one output with live scaling.
  The QEMU panel demo accepts Unix socket clients. The decorator can
  read minimized content. Manager processes run with the server account.
  Avoid running untrusted helpers. No production desktop security claim.
- Connection setup remains synchronous. See [batching limits](docs/PERFORMANCE.md).
  The editor and manager examples are test fixtures. The optional
  [SDL2 driver](docs/SDL2.md) requires relinking and supports multiple
  software windows per process and the focused UTF-8 clipboard.
- [VirtIO direct scanout](protocol/draft-0.2.md#virtio-direct-scanout) is an
  opt-in KMS experiment for trusted local clients. It supports a Linux
  sync_file acquire fence or a DRM syncobj release fence in separate submission
  modes. GPU rendering, combined fences and X11 compatibility remain open.

## Maintainer handoff

Start with the offline checks. Next, run them on a second Linux installation
and record the OS, architecture, package versions and archive hash. For a
failure, report the failing command, expected and observed output, protocol
profile and smallest reproducer in the [issue tracker](https://github.com/PRym4R/X12/issues).
Omit credentials and private application data.

## Licensing

Original X12 code and documentation are offered under either the
[MIT license](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE) at
your choice. SPDX expression `MIT OR Apache-2.0`.

The tile and nexttiled functions in [the dwm adapter](examples/dwm-x12/main.c)
come from dwm 6.5 and retain the [upstream MIT/X Consortium notice](examples/dwm-x12/LICENSE).
Preserve that notice when redistributing the adapter. The optional guest
build uses the host kernel, modules, FreeType, system libraries and DejaVu
fonts. Those binaries and font files are excluded from this source ZIP.
Review their redistribution terms before distributing any guest image.

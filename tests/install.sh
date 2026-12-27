#!/bin/sh
set -eu
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
make install PREFIX=/opt/x12 DESTDIR="$stage"
export PKG_CONFIG_LIBDIR="$stage/opt/x12/lib/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR="$stage"
unset PKG_CONFIG_PATH
test -x "$stage/opt/x12/bin/x12-server"
test -x "$stage/opt/x12/bin/x12-info"
cc examples/hello.c $(pkg-config --cflags --libs x12) -o "$stage/hello"
python3 tools/demo.py "$stage/opt/x12/bin" "$stage/hello"
make uninstall PREFIX=/opt/x12 DESTDIR="$stage"
test -z "$(find "$stage/opt" -type f -print)"

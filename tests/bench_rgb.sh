#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
make build
cc -O2 -Wall -Wextra -Werror -Iinclude tests/bench_rgb.c target/release/libx12.a -lpthread -ldl -lm -o target/bench-rgb
tmp=$(mktemp -d)
target/release/x12-server --listen "$tmp/session" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true; rm -rf "$tmp"' EXIT
while [ ! -S "$tmp/session/display.sock" ]; do
    kill -0 "$pid"
    sleep 0.05
done
target/bench-rgb "$tmp/session/display.sock" "$pid"

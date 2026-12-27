#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
unset CARGO_TARGET_DIR PYTHONOPTIMIZE
export CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
if test -f SHA256SUMS; then sha256sum --quiet -c SHA256SUMS; fi
cargo test --workspace --locked --offline
cargo build --workspace --locked --offline
gcc -Wall -Wextra -Werror -Iinclude tests/client.c target/debug/libx12.a -lpthread -ldl -lm -o target/client-test
for suite in conformance multiclient input isolation approval manager dwm unmanaged client info shm dma scale transport; do
    timeout 90 python3 "tests/$suite.py"
done
python3 examples/snapshot.py
test -s target/display.png
cargo build --workspace --release --offline --locked
echo "PASS: offline workspace, fourteen integration suites, snapshot and release build"

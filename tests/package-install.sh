#!/bin/sh
set -eu
python3 tools/package.py
archive=target/x12-0.1.0.zip
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
python3 -m zipfile -e "$archive" "$scratch"
(
    cd "$scratch/x12-0.1.0"
    sha256sum --quiet -c SHA256SUMS
    sh tests/install.sh
)
echo "PASS: source ZIP, checksums, staged install, installed demo and uninstall"

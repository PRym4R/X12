#!/usr/bin/env bash
# Run the Intel fullscreen/overlay transition test from an isolated VT.
exec bash "$(dirname "$0")/test-kms-tty.sh" direct

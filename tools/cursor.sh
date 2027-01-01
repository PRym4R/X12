#!/usr/bin/env bash
# Run the physical cursor sweep on an isolated text VT.
exec bash "$(dirname "$0")/test-kms-tty.sh" cursor

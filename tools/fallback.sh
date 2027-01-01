#!/usr/bin/env bash
# Run the controlled KMS fallback test from an active text console.
exec bash "$(dirname "$0")/test-kms-tty.sh" fallback

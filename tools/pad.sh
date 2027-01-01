#!/usr/bin/env bash
# Physical pointer check. No synthetic motion or keyboard grab.
exec bash "$(dirname "$0")/test-kms-tty.sh" touchpad

#!/bin/sh
# Usage: scripts/heavy.sh command [args...]. See docs/rust-build-output.md.
# Keep stdin and the wrapper PID for interactive commands and signal delivery.
set -eu
here=$(CDPATH='' cd -P "$(dirname "$0")" && pwd)
exec python3 -I "$here/heavy.py" "$@"

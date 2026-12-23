#!/bin/sh
# Usage: scripts/heavy.sh command [args...]. See docs/rust-build-output.md.
# Keep stdin and the wrapper PID for interactive commands and signal delivery.
set -eu
here=$(CDPATH='' cd -P "$(dirname "$0")" && pwd)
# cargo test runs one test per core, and these tests fan out into many processes.
if [ -z "${RUST_TEST_THREADS:-}" ]; then
    cores=$(getconf _NPROCESSORS_ONLN)
    RUST_TEST_THREADS=$((cores > 1 ? cores / 2 : 1))
    export RUST_TEST_THREADS
fi
exec python3 -I "$here/heavy.py" "$@"

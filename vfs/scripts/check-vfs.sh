#!/bin/bash
# check-vfs.sh: every check for vfs/ in one command. NOT part of scripts/check.sh or CI: a cold
# run took about 30 s locally (25 s cargo test, 5 s nfsserve) before any Python tests, which is
# too much for the lean CI job. Run it before pushing changes under vfs/.
# Never mounts anything.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
cd "$here/.."
step() { echo "==> $*"; }
step "cargo fmt --check"; cargo fmt --check
step "cargo clippy (vfs)"; cargo clippy --release --all-targets --offline -- -D warnings
step "cargo test (vfs)"; cargo test --release --offline
step "cargo test -p nfsserve (vendored fork)"; cargo test --offline -p nfsserve --lib
step "python harness tests"; python3 -B -m unittest discover -s harness -p "test_*.py"
step "shellcheck"; shellcheck -x -P SCRIPTDIR scripts/*.sh
step "cleanup script tests"; scripts/test-cleanup-v1.sh
step "run script guard tests"; scripts/test-run-v1-guards.sh
echo "vfs checks OK"

#!/usr/bin/env bash
# The one local check command. Runs every gate in order; stops at the first failure.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CURRENT="(setup)"

on_exit() {
    local status=$?
    if [ "$status" -ne 0 ]; then
        echo "" >&2
        echo "check.sh FAILED at step: ${CURRENT}" >&2
    fi
}
trap on_exit EXIT

run_step() {
    CURRENT="$1"
    shift
    echo "==> ${CURRENT}"
    "$@"
}

cd "$ROOT"
run_step "cargo fmt --check" cargo fmt --check
run_step "cargo clippy --workspace --all-targets -- -D warnings" \
    cargo clippy --workspace --all-targets -- -D warnings
run_step "cargo test --workspace" cargo test --workspace
run_step "swift build (app/)" bash -c 'cd "$1/app" && swift build' _ "$ROOT"
run_step "swift test (app/)" bash -c 'cd "$1/app" && swift test' _ "$ROOT"

CURRENT="(done)"
echo "check.sh OK"

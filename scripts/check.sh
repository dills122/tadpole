#!/usr/bin/env bash
# The one local check command. Runs every gate in order; stops at the first failure.
#
#   scripts/check.sh [all]   every gate: fmt, rust, swift (the default)
#   scripts/check.sh fmt     cargo fmt --check
#   scripts/check.sh rust    cargo clippy, then cargo test (whole workspace)
#   scripts/check.sh swift   swift build, then swift test (app/)
#
# CI runs the same subcommands as separate jobs; `all` runs them in the same
# order as before, so developers see no change.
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

step_fmt() {
    run_step "cargo fmt --check" cargo fmt --check
}

step_rust() {
    run_step "cargo clippy --workspace --all-targets -- -D warnings" \
        cargo clippy --workspace --all-targets -- -D warnings
    run_step "cargo test --workspace" cargo test --workspace
}

step_swift() {
    run_step "swift build (app/)" bash -c 'cd "$1/app" && swift build' _ "$ROOT"
    run_step "swift test (app/)" bash -c 'cd "$1/app" && swift test' _ "$ROOT"
}

case "${1:-all}" in
all)
    step_fmt
    step_rust
    step_swift
    ;;
fmt) step_fmt ;;
rust) step_rust ;;
swift) step_swift ;;
*)
    echo "usage: scripts/check.sh [all|fmt|rust|swift]" >&2
    exit 2
    ;;
esac

CURRENT="(done)"
echo "check.sh OK"

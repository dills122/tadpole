#!/usr/bin/env bash
# The one local check command. Runs every gate in order; stops at the first failure.
#
#   scripts/check.sh [all]   every gate: fmt, rust, swift (the default)
#   scripts/check.sh fmt     cargo fmt --check
#   scripts/check.sh rust    clippy, then test (whole workspace)
#   scripts/check.sh clippy  cargo clippy --workspace --all-targets -D warnings
#   scripts/check.sh test [group]
#                            cargo test --workspace; or one CI shard: core,
#                            conformance-1, conformance-2, rest (see below)
#   scripts/check.sh swift   swift build, then swift test (app/)
#
# CI runs the same subcommands as separate jobs; `all` runs them in the same
# order as before, so developers see no change.
#
# Test shards (CI runs them in parallel; together they cover `cargo test
# --workspace`):
#   core           treepool-core
#   conformance-1  treepool-conformance: lib + doc tests + CONF1_TESTS
#   conformance-2  treepool-conformance: CONF2_TESTS
#   rest           every other crate (workspace minus core and conformance)
# Every file in crates/conformance/tests/ must be listed in exactly one of
# CONF1_TESTS or CONF2_TESTS; check_conformance_shards fails otherwise, so a
# new test file cannot be silently skipped by CI.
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

# Balanced by measured time (about 3.5 min each on a CI macOS runner).
CONF1_TESTS=(s2_idle_disk hooks_path latency_cold alpha_e2e)
CONF2_TESTS=(parity build metadata_scale swarm prune latency)

check_conformance_shards() {
    local dir="$ROOT/crates/conformance" f name t found ok=0
    for f in "$dir"/tests/*.rs; do
        name="$(basename "$f" .rs)"
        found=0
        for t in "${CONF1_TESTS[@]}" "${CONF2_TESTS[@]}"; do
            if [ "$t" = "$name" ]; then found=$((found + 1)); fi
        done
        if [ "$found" -ne 1 ]; then
            echo "conformance test '$name' is in $found shards; list it in exactly one of CONF1_TESTS or CONF2_TESTS in scripts/check.sh" >&2
            ok=1
        fi
    done
    for t in "${CONF1_TESTS[@]}" "${CONF2_TESTS[@]}"; do
        if [ ! -f "$dir/tests/$t.rs" ]; then
            echo "shard lists '$t' but crates/conformance/tests/$t.rs does not exist" >&2
            ok=1
        fi
    done
    # Binary unit tests would not run in a shard that names targets explicitly.
    if [ -e "$dir/src/main.rs" ] || [ -d "$dir/src/bin" ]; then
        echo "crates/conformance has a binary target; add it to the conformance shards" >&2
        ok=1
    fi
    return "$ok"
}

conformance_args() {
    local t
    for t in "$@"; do printf '%s\n' --test "$t"; done
}

step_clippy() {
    run_step "cargo clippy --workspace --all-targets -- -D warnings" \
        cargo clippy --workspace --all-targets -- -D warnings
}

step_test() {
    local args
    case "${1:-}" in
    "")
        run_step "cargo test --workspace" cargo test --workspace
        ;;
    core)
        run_step "cargo test -p treepool-core" cargo test -p treepool-core
        ;;
    conformance-1)
        check_conformance_shards
        # shellcheck disable=SC2207
        args=($(conformance_args "${CONF1_TESTS[@]}"))
        run_step "cargo test -p treepool-conformance (shard 1)" \
            cargo test -p treepool-conformance --lib "${args[@]}"
        # cargo refuses --doc together with other target selectors.
        run_step "cargo test -p treepool-conformance --doc (shard 1)" \
            cargo test -p treepool-conformance --doc
        ;;
    conformance-2)
        check_conformance_shards
        # shellcheck disable=SC2207
        args=($(conformance_args "${CONF2_TESTS[@]}"))
        run_step "cargo test -p treepool-conformance (shard 2)" \
            cargo test -p treepool-conformance "${args[@]}"
        ;;
    rest)
        run_step "cargo test --workspace --exclude treepool-core --exclude treepool-conformance" \
            cargo test --workspace --exclude treepool-core --exclude treepool-conformance
        ;;
    *)
        echo "unknown test group: $1 (core | conformance-1 | conformance-2 | rest)" >&2
        exit 2
        ;;
    esac
}

step_rust() {
    step_clippy
    step_test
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
clippy) step_clippy ;;
test) step_test "${2:-}" ;;
swift) step_swift ;;
*)
    echo "usage: scripts/check.sh [all|fmt|rust|clippy|test [group]|swift]" >&2
    exit 2
    ;;
esac

CURRENT="(done)"
echo "check.sh OK"

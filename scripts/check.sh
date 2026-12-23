#!/usr/bin/env bash
# The one local check command. Runs every gate in order; stops at the first failure.
#
#   scripts/check.sh [all]        every gate and every test tier: fmt, rust, swift (the default)
#   scripts/check.sh fast         the gate a pull request gets: fmt, clippy, build of every
#                                 target, the fast test tier, swift
#   scripts/check.sh slow         only the slow test tiers (clone and extended); no fmt,
#                                 clippy or swift
#   scripts/check.sh fmt          cargo fmt --check
#   scripts/check.sh rust [tier...]
#                                 the Rust gate for the named test tiers (default: all).
#                                 Tiers: fast, clone, extended, measure; `slow` is clone + extended,
#                                 `all` is every tier (measure included). Clippy runs when `fast`
#                                 is among them.
#   scripts/check.sh swift        swift build (with the warnings ratchet), then swift test (app/)
#   scripts/check.sh scroll       manual pre-release scroll budgets on macOS (outside all and fast)
#   scripts/check.sh tiers        check that every test runs in exactly one tier, and that every
#                                 library and binary is in the table (a missing one fails)
#   scripts/check.sh pick-tiers <base> <head>
#                                 print the tiers a pull request needs (CI uses this)
#
# Test tiers (docs/ci.md, "Test tiers"; the table is scripts/ci-tiers.txt):
#   fast      no evidence harness, no slow test; runs on every pull request
#   clone     clone-path correctness suites; runs on a pull request that touches the clone
#             path, and on every push to main and nightly
#   extended  measurement harnesses and evidence-only suites; main and nightly only
#   measure   tests that need a real mounted volume or another host disk service (hdiutil, diskutil,
#             mount, launchctl), and tests whose result depends on what the runner's disk does
#             (free-space deltas of a real image); nightly and manual runs only, never a push to
#             main or a pull request, so a runner's refusal or noise cannot turn `check` on main
#             red (#459; widened 2026-12-09, docs/ci.md "The real-volume rule")
#
# Plain `cargo test --workspace` still runs every test (nothing is ignored), so a developer
# who never uses this script loses nothing. CI chooses the tiers per event.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# CHECK_TIERS_FILE and CHECK_TIERS_ARTIFACTS exist for scripts/test-ci-tiers.sh: a made-up table
# and a made-up target list (the lines artifact_map prints), so `tiers` runs without cargo.
TIERS_FILE="${CHECK_TIERS_FILE:-$ROOT/scripts/ci-tiers.txt}"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-swift-warnings.sh
. "$ROOT/scripts/lib-swift-warnings.sh"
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

run_test() {
    local label="$1"
    shift
    run_step "$label" python3 -I "$ROOT/scripts/check-children.py" "$@"
}

cd "$ROOT"

# ---------------------------------------------------------------------------
# Tier table (scripts/ci-tiers.txt)
# ---------------------------------------------------------------------------

# Prints "<package> <selector> <default-tier>" for every target, in file order.
table_targets() {
    awk '$1 == "target" { print $2, $3, $4 }' "$TIERS_FILE"
}

# Prints "<package> <selector>" for each tests/*.rs target (and tests/*/main.rs)
# that has no entry in the table.
unlisted_targets() {
    local f dir pkg n listed
    # Read the table once and match the string. Piping table_targets into `grep -q` failed for a
    # listed target under pipefail: grep exits at the first match and SIGPIPE kills awk while it
    # is still writing (#950). If the table cannot be read, every file counts as unlisted and
    # runs in the fast tier (the safe direction).
    listed="$(table_targets)" || listed=""
    for f in crates/*/tests/*.rs crates/*/tests/*/main.rs; do
        [ -e "$f" ] || continue
        dir="${f#crates/}"
        dir="crates/${dir%%/*}"
        pkg="$(awk -F'"' '/^name *=/ { print $2; exit }' "$dir/Cargo.toml")"
        case "$f" in
        */tests/*/main.rs) n="$(basename "$(dirname "$f")")" ;;
        *) n="$(basename "$f" .rs)" ;;
        esac
        if ! grep -qx "$pkg test:$n [a-z]*" <<<"$listed"; then
            echo "$pkg test:$n"
        fi
    done
}

# Prints "<tier> <test name>" for the overrides of one target.
table_overrides() {
    awk -v pkg="$1" -v sel="$2" '
        $1 == "target" { cur = ($2 == pkg && $3 == sel) }
        $1 == "override" && cur { print $2, $3 }
    ' "$TIERS_FILE"
}

# cargo test target flags for a selector: lib | bin:<name> | test:<name>.
target_flags() {
    case "$1" in
    lib) echo "--lib" ;;
    bin:*) echo "--bin ${1#bin:}" ;;
    test:*) echo "--test ${1#test:}" ;;
    *)
        echo "bad selector in $TIERS_FILE: $1" >&2
        return 1
        ;;
    esac
}

# Runs the tests of one target that belong to one tier.
#   run_target <tier> <package> <selector> <default-tier>
run_target() {
    local tier="$1" pkg="$2" sel="$3" def="$4" flags ovr names skips n
    flags="$(target_flags "$sel")"
    ovr="$(table_overrides "$pkg" "$sel")"
    if [ "$def" = "$tier" ]; then
        # Everything in the target except what an override moved to another tier.
        skips=()
        while read -r t n; do
            [ -n "${n:-}" ] || continue
            if [ "$t" != "$tier" ]; then skips+=(--skip "$n"); fi
        done <<<"$ovr"
        if [ "${#skips[@]}" -eq 0 ]; then
            # shellcheck disable=SC2086
            run_test "cargo test -p $pkg $flags   [$tier]" cargo test -p "$pkg" $flags
        else
            # shellcheck disable=SC2086
            run_test "cargo test -p $pkg $flags   [$tier, $((${#skips[@]} / 2)) moved out]" \
                cargo test -p "$pkg" $flags -- --exact "${skips[@]}"
        fi
    else
        # Only the tests an override moved into this tier.
        names=()
        while read -r t n; do
            [ -n "${n:-}" ] || continue
            if [ "$t" = "$tier" ]; then names+=("$n"); fi
        done <<<"$ovr"
        if [ "${#names[@]}" -eq 0 ]; then
            return 0
        fi
        # shellcheck disable=SC2086
        run_test "cargo test -p $pkg $flags   [$tier, ${#names[@]} moved in]" \
            cargo test -p "$pkg" $flags -- --exact "${names[@]}"
    fi
}

run_tier() {
    local tier="$1" pkg sel def
    echo "==> test tier: $tier"
    while read -r pkg sel def; do
        run_target "$tier" "$pkg" "$sel" "$def"
    done < <(table_targets)
    # A test file nobody has placed yet runs in the fast tier (the safe direction).
    if [ "$tier" = fast ]; then
        while read -r pkg sel; do
            [ -n "${sel:-}" ] || continue
            run_target fast "$pkg" "$sel" fast
        done < <(unlisted_targets)
    fi
}

# Prints "<package> <selector> <cwd> <executable>" for every test binary cargo
# builds. One cargo call, so listing tests later needs no further cargo calls.
artifact_map() {
    local kind name dir exe pkg
    if [ -n "${CHECK_TIERS_ARTIFACTS:-}" ]; then
        cat "$CHECK_TIERS_ARTIFACTS"
        return 0
    fi
    cargo test --workspace --no-run --message-format=json 2>/dev/null |
        grep '"reason":"compiler-artifact"' | grep '"test":true' | grep '"executable":"/' |
        sed -E 's/.*"manifest_path":"([^"]*)\/Cargo\.toml".*"target":\{"kind":\["([a-z-]*)".*"name":"([^"]*)","src_path".*"executable":"([^"]*)".*/\1 \2 \3 \4/' |
        while read -r dir kind name exe; do
            pkg="$(awk -F'"' '/^name *=/ { print $2; exit }' "$dir/Cargo.toml")"
            case "$kind" in
            lib) echo "$pkg lib $dir $exe" ;;
            bin) echo "$pkg bin:$name $dir $exe" ;;
            test) echo "$pkg test:$name $dir $exe" ;;
            esac
        done
}

# Proves the table is complete and consistent, so no test can silently drop out
# of every tier:
#   - the table is well formed (a tests/*.rs target missing from it only warns);
#   - every override names a test that exists in its target;
#   - therefore every test of every target is in exactly one tier (a target runs
#     its default tier minus its overrides, and each override runs in one tier).
# Needs the test binaries built (`cargo test --workspace --no-run`).
check_tiers() {
    local tmp bad=0 pkg sel def n t dir exe listed
    tmp="$(safe_tmp_dir check-tiers)" || return 1
    # cargo lists some binaries twice; one line per target is enough.
    artifact_map | awk 'NF >= 2' | sort -u >"$tmp/artifacts"
    if [ ! -s "$tmp/artifacts" ]; then
        echo "could not read the test binaries from cargo" >&2
        safe_rm_rf "$tmp"
        return 1
    fi
    # The listed targets, read once (#950, see unlisted_targets). A failed read fails the gate.
    if ! listed="$(table_targets)"; then
        echo "could not read the targets from $TIERS_FILE" >&2
        safe_rm_rf "$tmp"
        return 1
    fi

    # Well-formed lines.
    if ! awk '
        /^[[:space:]]*$/ || /^#/ { next }
        $1 == "target"   { if (NF != 4 || $4 !~ /^(fast|clone|extended|measure)$/) { print "bad target line: " $0; bad = 1 } next }
        $1 == "override" { if (NF != 3 || $2 !~ /^(fast|clone|extended|measure)$/) { print "bad override line: " $0; bad = 1 } next }
        { print "unrecognised line: " $0; bad = 1 }
        END { exit bad }
    ' "$TIERS_FILE" >&2; then
        bad=1
    fi

    # Duplicate targets, duplicate overrides.
    if [ -n "$(table_targets | awk '{ print $1, $2 }' | sort | uniq -d)" ]; then
        echo "a target is listed twice in $TIERS_FILE" >&2
        bad=1
    fi
    if [ -n "$(awk '$1 == "target" { cur = $2 " " $3 } $1 == "override" { print cur, $3 }' "$TIERS_FILE" | sort | uniq -d)" ]; then
        echo "a test is overridden twice in $TIERS_FILE" >&2
        bad=1
    fi

    # Every target cargo built must be in the table (#206). A library or a binary has no
    # fallback: run_tier only visits the table (and unlisted tests/*.rs files), so the first
    # test added to an unlisted one would run in no tier at all. That fails the gate.
    # A new tests/*.rs file that is not in the table is not an error: it runs in the fast
    # tier until someone places it. Say so, so it gets placed.
    while read -r pkg sel dir exe; do
        [ -n "${sel:-}" ] || continue
        if grep -qx "$pkg $sel [a-z]*" <<<"$listed"; then continue; fi
        case "$sel" in
        test:*)
            echo "::warning::$pkg $sel is not in scripts/ci-tiers.txt; it runs in the fast tier until it is placed"
            ;;
        *)
            echo "$pkg $sel is built by cargo but is not in scripts/ci-tiers.txt; add a 'target $pkg $sel <tier>' line (a library or binary runs in no tier until it is listed)" >&2
            bad=1
            ;;
        esac
    done <"$tmp/artifacts"

    # Every override names a test that the target really has.
    while read -r pkg sel def; do
        [ -n "$(table_overrides "$pkg" "$sel")" ] || continue
        read -r dir exe < <(awk -v p="$pkg" -v s="$sel" '$1 == p && $2 == s { print $3, $4 }' "$tmp/artifacts")
        if [ -z "${exe:-}" ]; then
            echo "no test binary built for $pkg $sel" >&2
            bad=1
            continue
        fi
        (cd "$dir" && "$exe" --list --format terse 2>/dev/null) |
            sed -n 's/: test$//p' | sort >"$tmp/list"
        if [ ! -s "$tmp/list" ]; then
            echo "no tests listed for $pkg $sel" >&2
            bad=1
            continue
        fi
        while read -r t n; do
            [ -n "${n:-}" ] || continue
            if ! grep -qxF -- "$n" "$tmp/list"; then
                echo "override names a test that does not exist: $pkg $sel $n" >&2
                bad=1
            elif [ "$t" = "$def" ]; then
                echo "override moves a test into its own default tier: $pkg $sel $n" >&2
                bad=1
            fi
        done < <(table_overrides "$pkg" "$sel")
    done < <(table_targets)

    safe_rm_rf "$tmp"
    if [ "$bad" -ne 0 ]; then
        return 1
    fi
    echo "tiers OK: every test is in exactly one tier"
}

# Which test tiers a pull request needs, from the paths it changes. Prints
# "fast" or "fast clone". The clone tier runs when the change touches the clone
# path (crates/core/src/clone/, crates/core/src/deps/, crates/core/src/git/, crates/git-shim/,
# crates/conformance/), the frozen contract those suites exercise
# (crates/core/src/backend.rs, types.rs), the parity cases they compile in
# (docs/spikes/parity.py), or the tiering itself (this script, its table, the
# workflow, the toolchain and the workspace manifests). Fails closed: no base,
# no diff, a failed git command all mean "fast clone". Never prints the extended
# tier: measurement harnesses run on main and nightly only.
pick_tiers() {
    local base="${1:-}" head="${2:-}" files path
    if [ -z "$base" ] || [ -z "$head" ]; then
        echo "fast clone"
        return 0
    fi
    if ! files="$(git diff --name-only --no-renames "$base" "$head" 2>/dev/null)"; then
        echo "fast clone"
        return 0
    fi
    if [ -z "$files" ]; then
        echo "fast clone"
        return 0
    fi
    while IFS= read -r path; do
        case "$path" in
        crates/core/src/clone/* | crates/core/src/deps/* | crates/core/src/git/* | crates/git-shim/* | crates/conformance/*)
            echo "fast clone"
            return 0
            ;;
        crates/core/src/backend.rs | crates/core/src/types.rs | docs/spikes/parity.py)
            echo "fast clone"
            return 0
            ;;
        scripts/check.sh | scripts/ci-tiers.txt | scripts/test-ci-tiers.sh | .github/* | rust-toolchain.toml | Cargo.toml | Cargo.lock)
            echo "fast clone"
            return 0
            ;;
        esac
    done <<<"$files"
    echo "fast"
}

# ---------------------------------------------------------------------------
# Gates
# ---------------------------------------------------------------------------

step_fmt() {
    run_step "cargo fmt --check" cargo fmt --check
}

# step_rust [tier...]: fast, clone, extended, measure, slow (clone + extended), all.
step_rust() {
    local want_fast=0 want_clone=0 want_extended=0 want_measure=0 t
    if [ "$#" -eq 0 ]; then set -- all; fi
    for t in "$@"; do
        case "$t" in
        fast) want_fast=1 ;;
        clone) want_clone=1 ;;
        extended) want_extended=1 ;;
        measure) want_measure=1 ;;
        slow) want_clone=1 want_extended=1 ;;
        all) want_fast=1 want_clone=1 want_extended=1 want_measure=1 ;;
        *)
            echo "unknown test tier: $t (fast, clone, extended, measure, slow, all)" >&2
            exit 2
            ;;
        esac
    done

    if [ "$want_fast" = 1 ]; then
        run_step "cargo clippy --workspace --all-targets -- -D warnings" \
            cargo clippy --workspace --all-targets -- -D warnings
    fi
    # Builds every test target, including those of tiers that are not run here.
    run_step "cargo test --workspace --no-run" cargo test --workspace --no-run
    run_step "tier table (scripts/ci-tiers.txt)" check_tiers

    if [ "$want_fast" = 1 ]; then
        run_tier fast
        # Doc tests: none today; this keeps a future one from being skipped.
        run_test "cargo test --workspace --doc" cargo test --workspace --doc
    fi
    if [ "$want_clone" = 1 ]; then run_tier clone; fi
    if [ "$want_extended" = 1 ]; then run_tier extended; fi
    if [ "$want_measure" = 1 ]; then run_tier measure; fi
}

# A warning ratchet rides on the build (swift-arch WP6): the app's own sources are touched first
# so the compiler prints every warning again (an up-to-date build prints none), and the number of
# warning sites in app/Sources may not go above SWIFT_WARNING_BASELINE (scripts/lib-swift-warnings.sh).
swift_build_with_ratchet() {
    local log status=0
    log="$(safe_tmp_dir swift-build-log)" || return 1
    find "$ROOT/app/Sources" -name '*.swift' -exec touch {} +
    (cd "$ROOT/app" && swift build 2>&1 | tee "$log/build.log"; exit "${PIPESTATUS[0]}") || status=$?
    if [ "$status" -eq 0 ]; then
        swift_warning_ratchet "$log/build.log" || status=$?
    fi
    safe_rm_rf "$log"
    return "$status"
}

step_swift() {
    run_step "swift build (app/) and the warnings ratchet" swift_build_with_ratchet
    run_test "swift test (app/)" bash -c 'cd "$1/app" && swift test' _ "$ROOT"
}

mode="${1:-all}"
if [ "$#" -gt 0 ]; then shift; fi
case "$mode" in
all)
    step_fmt
    step_rust all
    step_swift
    ;;
fast)
    step_fmt
    step_rust fast
    step_swift
    ;;
slow) step_rust slow ;;
fmt) step_fmt ;;
rust) step_rust "$@" ;;
swift) step_swift ;;
scroll)
    # Q8: manual only. A local probe's row override can silently leave the budget loops empty.
    run_step "release scroll budgets (app/)" env -u TADPOLE_SCROLL_ROWS TADPOLE_SCROLL_BUDGETS=1 \
        swift test --package-path "$ROOT/app" -c release -Xswiftc -enable-testing --filter ScrollCost
    ;;
tiers)
    if [ -z "${CHECK_TIERS_ARTIFACTS:-}" ]; then
        run_step "cargo test --workspace --no-run" cargo test --workspace --no-run
    fi
    run_step "tier table (scripts/ci-tiers.txt)" check_tiers
    ;;
pick-tiers)
    # Prints the answer and nothing else, for the workflow to capture.
    pick_tiers "$@"
    CURRENT="(done)"
    exit 0
    ;;
*)
    echo "usage: scripts/check.sh [all|fast|slow|fmt|rust [tier...]|swift|scroll|tiers|pick-tiers <base> <head>]" >&2
    exit 2
    ;;
esac

CURRENT="(done)"
echo "check.sh OK"

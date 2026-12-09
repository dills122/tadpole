#!/usr/bin/env bash
# Checks for scripts/check-old-name.sh on throwaway repositories and on the real tree. Needs git
# and awk. The `changes` CI job runs it. Exits 1 on any mismatch.
#
#   scripts/test-check-old-name.sh
# The old name is written in pieces so this file does not carry it (it is not allow-listed).
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECK="$ROOT/scripts/check-old-name.sh"
OLD="tree""pool"
UP="TREE""POOL"
CAP="Tree""pool"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
S="$(safe_tmp_dir old-name-test)" || exit 2
trap 'safe_rm_rf "$S"' EXIT

report() { # report <name> <got> <want>
    if [ "$2" = "$3" ]; then
        echo "ok   old-name: $1"
    else
        echo "FAIL old-name: $1 => $2 (want $3)"
        FAILS=$((FAILS + 1))
    fi
}

# fixture <path> <line>: a repository with one tracked file; prints the verdict of the check.
fixture() {
    local d="$S/repo"
    rm -rf "$d" && mkdir -p "$d" || exit 2
    git -C "$d" init -q
    mkdir -p "$d/$(dirname "$1")"
    printf '%s\n' "$2" >"$d/$1"
    git -C "$d" add -A
    if "$CHECK" "$d" >/dev/null 2>&1; then echo clean; else echo flagged; fi
}

report "a plain mention in docs is flagged" "$(fixture docs/a.md "the $OLD daemon")" flagged
report "any case is flagged" "$(fixture docs/a.md "The $CAP daemon")" flagged
report "a path with the old name in a source file is flagged" "$(fixture crates/core/src/a.rs "use ${OLD}_core::x;")" flagged
report "no old name is clean" "$(fixture docs/a.md "the tadpole daemon")" clean
report "a tagged line is clean" "$(fixture crates/core/src/a.rs "let n = \"$OLD\"; // legacy-name: state dir")" clean
report "a harness-only variable is clean" "$(fixture crates/core/src/a.rs "std::env::var(\"${UP}_REQUIRE_ISOLATED_VOLUME\")")" clean
report "a renamed runtime variable is flagged" "$(fixture crates/core/src/a.rs "std::env::var(\"${UP}_SOCKET\")")" flagged
report "a runtime variable plus a harness one on a line is flagged" "$(fixture crates/core/src/a.rs "${UP}_FOO ${UP}_LAUNCHER")" flagged
report "a runtime variable name that only starts like one is clean" "$(fixture crates/core/src/a.rs "${UP}_SOCKET_DIR")" clean
report "a lower-case variable-looking name is flagged" "$(fixture crates/core/src/a.rs "${OLD}_socket")" flagged
report "the decision log is allow-listed" "$(fixture docs/brief.md "the $OLD name")" clean
report "a gate report is allow-listed" "$(fixture docs/gates/g1.md "the $OLD name")" clean
report "a spike is allow-listed" "$(fixture docs/spikes/a.py "$OLD")" clean
report "AGENTS.md is allow-listed" "$(fixture AGENTS.md "# $CAP project")" clean
report "a legacy fixture file is allow-listed" "$(fixture crates/core/tests/legacy_names.rs "$OLD")" clean
report "a file named only .rs is not a legacy fixture" "$(fixture crates/core/tests/.rs "$OLD")" flagged
report "a Swift legacy test is allow-listed" "$(fixture app/Tests/LegacyStateTests.swift "$OLD")" clean
report "a directory with the name is not allow-listed" "$(fixture docs/designs/a.md "$OLD")" flagged
report "a binary file is skipped" "$(d="$S/repo"; rm -rf "$d"; mkdir -p "$d"; git -C "$d" init -q; printf '\0\0%s\0\0' "$OLD" >"$d/a.bin"; git -C "$d" add -A; "$CHECK" "$d" >/dev/null 2>&1 && echo clean || echo flagged)" clean

# The hit line names the file and line.
d="$S/repo"
rm -rf "$d" && mkdir -p "$d/docs" && git -C "$d" init -q
printf 'a\nb %s\n' "$OLD" >"$d/docs/x.md"
git -C "$d" add -A
report "the hit says path:line" "$("$CHECK" "$d" 2>/dev/null)" "docs/x.md:2: b $OLD"

# The real tree is clean (the same answer the Rust guard gives on a runner).
report "the real tree is clean" "$("$CHECK" "$ROOT" >/dev/null 2>&1 && echo clean || echo flagged)" clean

# Drift guard: the allow-list here has as many entries as the pinned size in naming.rs.
PINNED="$(sed -n 's/^const ALLOW_LEN: usize = \([0-9]*\);.*/\1/p' "$ROOT/crates/conformance/tests/naming.rs")"
report "allow-list size matches naming.rs (ALLOW_LEN)" "$("$CHECK" --allow-count)" "$PINNED"

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS old-name check(s) failed" >&2
    exit 1
fi
echo "old-name checks OK"

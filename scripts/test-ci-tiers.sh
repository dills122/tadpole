#!/usr/bin/env bash
# Checks for `scripts/check.sh pick-tiers`, the path rule that decides whether a
# pull request also runs the clone-path correctness tier (docs/ci.md, "Test
# tiers"). Builds a throwaway git repository under the system temp directory and
# classifies synthetic commits; needs git only. The `changes` CI job runs it
# next to scripts/test-ci-changes.sh. Exits 1 on any mismatch.
#
#   scripts/test-ci-tiers.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECK="$ROOT/scripts/check.sh"
FAILS=0
# The scratch repository is reset with `git reset --hard` below: it must be a directory this
# script made, outside any Git work tree (#207). Exit 2, before any Git call, otherwise.
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SCRATCH="$(safe_tmp_dir ci-tiers-test)" || exit 2
trap 'safe_rm_rf "$SCRATCH"' EXIT
D="$SCRATCH/repo"
mkdir "$D" || exit 2

git -C "$D" init -q
git -C "$D" config user.email test@example.invalid
git -C "$D" config user.name test
mkdir -p "$D/crates/core/src/clone" "$D/crates/core/src/git" "$D/crates/core/src/space" \
    "$D/crates/core/src/classify" "$D/crates/git-shim/src" "$D/crates/conformance/tests" \
    "$D/crates/daemon/src" "$D/crates/cli/src" "$D/crates/demo/src" "$D/app" "$D/api" \
    "$D/scripts" "$D/.github/workflows" "$D/docs/spikes"
for f in crates/core/src/clone/a.rs crates/core/src/git/a.rs crates/core/src/space/a.rs \
    crates/core/src/classify/a.rs crates/core/src/backend.rs crates/core/src/types.rs \
    crates/core/src/lib.rs crates/git-shim/src/a.rs crates/conformance/tests/a.rs \
    crates/daemon/src/a.rs crates/cli/src/a.rs crates/demo/src/a.rs app/a.swift api/schema.json \
    scripts/check.sh scripts/ci-tiers.txt scripts/other.sh scripts/ci-changes.sh \
    .github/workflows/ci.yml rust-toolchain.toml Cargo.toml Cargo.lock \
    docs/spikes/parity.py docs/a.md README.md; do
    echo p >"$D/$f"
done
git -C "$D" add -A
git -C "$D" commit -qm base

# check <name> <want> <shell commands run in the repo>: commit the change and ask
# pick-tiers about HEAD~1..HEAD, then undo the commit.
check() {
    local name="$1" want="$2" cmds="$3" got
    (cd "$D" && eval "$cmds") >/dev/null 2>&1
    git -C "$D" add -A
    git -C "$D" commit -q --allow-empty -m case
    got="$(GIT_DIR="$D/.git" "$CHECK" pick-tiers HEAD~1 HEAD 2>&1)"
    git -C "$D" reset -q --hard HEAD~1
    if [ "$got" = "$want" ]; then
        echo "ok   $name => $got"
    else
        echo "FAIL $name => $got (want $want)"
        FAILS=$((FAILS + 1))
    fi
}

echo "-- the clone path runs the clone tier"
check "crates/core/src/clone/" "fast clone" 'echo x >>crates/core/src/clone/a.rs'
check "crates/core/src/deps/ only" "fast clone" 'mkdir -p crates/core/src/deps/pm && echo x >crates/core/src/deps/pm/a.rs'
check "crates/core/src/git/" "fast clone" 'echo x >>crates/core/src/git/a.rs'
check "crates/git-shim/" "fast clone" 'echo x >>crates/git-shim/src/a.rs'
check "crates/conformance/" "fast clone" 'echo x >>crates/conformance/tests/a.rs'
check "a new file in the clone path" "fast clone" 'echo x >crates/core/src/clone/new.rs'
check "a deleted file in the clone path" "fast clone" 'git rm -q crates/core/src/clone/a.rs'

echo "-- the contract and the cases those suites read"
check "crates/core/src/backend.rs (frozen contract)" "fast clone" 'echo x >>crates/core/src/backend.rs'
check "crates/core/src/types.rs (frozen contract)" "fast clone" 'echo x >>crates/core/src/types.rs'
check "docs/spikes/parity.py (compiled into parity.rs)" "fast clone" 'echo x >>docs/spikes/parity.py'

echo "-- the tiering itself"
check "scripts/check.sh" "fast clone" 'echo x >>scripts/check.sh'
check "scripts/ci-tiers.txt" "fast clone" 'echo x >>scripts/ci-tiers.txt'
check "the workflow" "fast clone" 'echo x >>.github/workflows/ci.yml'
check "rust-toolchain.toml" "fast clone" 'echo x >>rust-toolchain.toml'
check "Cargo.lock" "fast clone" 'echo x >>Cargo.lock'
check "workspace Cargo.toml" "fast clone" 'echo x >>Cargo.toml'

echo "-- everything else gets the fast tier only"
check "the rest of core (space)" "fast" 'echo x >>crates/core/src/space/a.rs'
check "the rest of core (classify)" "fast" 'echo x >>crates/core/src/classify/a.rs'
check "crates/core/src/lib.rs" "fast" 'echo x >>crates/core/src/lib.rs'
check "the daemon" "fast" 'echo x >>crates/daemon/src/a.rs'
check "the CLI" "fast" 'echo x >>crates/cli/src/a.rs'
check "the demo" "fast" 'echo x >>crates/demo/src/a.rs'
check "the app" "fast" 'echo x >>app/a.swift'
check "api/" "fast" 'echo x >>api/schema.json'
check "another script" "fast" 'echo x >>scripts/other.sh'
check "the classifier" "fast" 'echo x >>scripts/ci-changes.sh'
check "Markdown only" "fast" 'echo x >>docs/a.md; echo x >>README.md'

echo "-- mixed, and fail closed"
check "daemon plus the clone path" "fast clone" 'echo x >>crates/daemon/src/a.rs; echo x >>crates/git-shim/src/a.rs'
check "app plus Markdown" "fast" 'echo x >>app/a.swift; echo x >>docs/a.md'
check "an empty commit (no diff)" "fast clone" 'true'

echo "-- missing or bad revisions fail closed"
for args in "" "HEAD" "nosuchrev HEAD" "HEAD nosuchrev"; do
    # shellcheck disable=SC2086
    got="$(GIT_DIR="$D/.git" "$CHECK" pick-tiers $args 2>&1)"
    if [ "$got" = "fast clone" ]; then
        echo "ok   args '$args' => $got"
    else
        echo "FAIL args '$args' => $got (want fast clone)"
        FAILS=$((FAILS + 1))
    fi
done

echo "-- the tier table fails closed for every library and binary (#206)"
# check_tiers compares the table with the targets cargo built. The fixture is a made-up table and
# a made-up target list (the same "<package> <selector> <dir> <exe>" lines artifact_map prints);
# no cargo is run. No override is in the table, so no test binary is needed.
TIERS_FIXTURE="$SCRATCH/tiers.txt"
ARTIFACTS_FIXTURE="$SCRATCH/artifacts.txt"
cat >"$TIERS_FIXTURE" <<'T'
target pkg-a lib fast
target pkg-a bin:tool fast
target pkg-a test:suite clone
T
tiers_gate() { # tiers_gate <name> <want: pass|fail> <must-mention> <target lines...>
    local name="$1" want="$2" mention="$3" out status
    shift 3
    printf '%s\n' "$@" >"$ARTIFACTS_FIXTURE"
    out="$(cd "$ROOT" && CHECK_TIERS_FILE="$TIERS_FIXTURE" CHECK_TIERS_ARTIFACTS="$ARTIFACTS_FIXTURE" "$CHECK" tiers 2>&1)"
    status=$?
    if [ "$want" = pass ] && [ "$status" -eq 0 ]; then
        echo "ok   $name => passes"
    elif [ "$want" = fail ] && [ "$status" -ne 0 ] && printf '%s' "$out" | grep -qF -- "$mention"; then
        echo "ok   $name => fails and names $mention"
    else
        echo "FAIL $name => exit $status, want $want mentioning '$mention': $(printf '%s' "$out" | tail -n 3 | tr '\n' ' ')"
        FAILS=$((FAILS + 1))
    fi
}
tiers_gate "every target is in the table" pass "" \
    "pkg-a lib /x /x/lib" "pkg-a bin:tool /x /x/tool" "pkg-a test:suite /x /x/suite"
tiers_gate "a duplicate artifact line (cargo lists some bins twice)" pass "" \
    "pkg-a lib /x /x/lib" "pkg-a bin:tool /x /x/tool" "pkg-a bin:tool /x /x/tool" "pkg-a test:suite /x /x/suite"
tiers_gate "an unlisted binary" fail "bin:extra" \
    "pkg-a lib /x /x/lib" "pkg-a bin:tool /x /x/tool" "pkg-a bin:extra /x /x/extra" "pkg-a test:suite /x /x/suite"
tiers_gate "an unlisted binary of an unlisted package" fail "pkg-b bin:other" \
    "pkg-a lib /x /x/lib" "pkg-a bin:tool /x /x/tool" "pkg-b bin:other /y /y/other"
tiers_gate "an unlisted library" fail "pkg-b lib" \
    "pkg-a lib /x /x/lib" "pkg-a bin:tool /x /x/tool" "pkg-b lib /y /y/lib"
tiers_gate "no targets at all (cargo gave nothing)" fail "" ""

echo "-- a listed target is found wherever it is in the table (#950)"
# check.sh matched with `table_targets | grep -qx` under pipefail: grep exits at the first match,
# awk dies of SIGPIPE while still writing, and a listed target read as unlisted. It showed only
# when the pipe was smaller than the table (512 bytes on a busy Mac). The padding here is larger
# than any pipe, so a producer piped into an early-exit reader is always still writing: no timing.
PAD="$(printf '%060000d' 0)"
PADDING="$SCRATCH/padding.txt"
i=0
while [ "$i" -lt 20 ]; do
    echo "target pad-$i-$PAD lib clone"
    i=$((i + 1))
done >"$PADDING"
# listed_gate <name> <want: pass|fail> <must-mention> <must-not-mention> <target lines...>:
# runs `tiers` with $TIERS_FIXTURE; an empty mention is not checked.
listed_gate() {
    local name="$1" want="$2" mention="$3" absent="$4" out status got=pass
    shift 4
    printf '%s\n' "$@" >"$ARTIFACTS_FIXTURE"
    out="$(cd "$ROOT" && CHECK_TIERS_FILE="$TIERS_FIXTURE" CHECK_TIERS_ARTIFACTS="$ARTIFACTS_FIXTURE" "$CHECK" tiers 2>&1)"
    status=$?
    [ "$status" -eq 0 ] || got=fail
    if [ "$got" = "$want" ] &&
        { [ -z "$mention" ] || printf '%s' "$out" | grep -F -- "$mention" >/dev/null; } &&
        { [ -z "$absent" ] || ! printf '%s' "$out" | grep -F -- "$absent" >/dev/null; }; then
        echo "ok   $name => $got"
    else
        echo "FAIL $name => exit $status, want $want, mention '$mention', not '$absent': $(printf '%s' "$out" | tail -n 3 | cut -c 1-200 | tr '\n' ' ')"
        FAILS=$((FAILS + 1))
    fi
}
EARLY=("target pkg-a lib fast" "target pkg-a test:suite clone")
{ printf '%s\n' "${EARLY[@]}"; cat "$PADDING"; } >"$TIERS_FIXTURE"
listed_gate "an early match: a library" pass "tiers OK" "is built by cargo but is not" "pkg-a lib /x /x/lib"
listed_gate "an early match: a test target" pass "tiers OK" "::warning::" "pkg-a test:suite /x /x/suite"
listed_gate "a binary that is really missing" fail "pkg-a bin:extra is built by cargo" "" "pkg-a bin:extra /x /x/extra"
listed_gate "a test target that is really missing only warns" pass "::warning::pkg-a test:new " "" "pkg-a test:new /x /x/new"
{ cat "$PADDING"; printf '%s\n' "${EARLY[@]}"; } >"$TIERS_FIXTURE"
listed_gate "a late match" pass "tiers OK" "::warning::" "pkg-a lib /x /x/lib" "pkg-a test:suite /x /x/suite"

# A producer error. This awk is the real one, but the table-listing program fails after it has
# printed every line, when $TABLE_FAIL_FLAG exists.
mkdir "$SCRATCH/awk-stub" || exit 2
cat >"$SCRATCH/awk-stub/awk" <<'STUB'
#!/usr/bin/env bash
"$REAL_AWK" "$@" || exit
case "$1" in
*'print $2, $3, $4'*) [ ! -e "$TABLE_FAIL_FLAG" ] || exit 3 ;;
esac
STUB
chmod +x "$SCRATCH/awk-stub/awk" || exit 2
REAL_AWK="$(command -v awk)"
export REAL_AWK
: >"$SCRATCH/table-fails"
# Only test targets built: before #950 an unreadable table gave warnings and "tiers OK".
PATH="$SCRATCH/awk-stub:$PATH" TABLE_FAIL_FLAG="$SCRATCH/table-fails" \
    listed_gate "the table listing fails" fail "could not read the targets" "tiers OK" "pkg-a test:suite /x /x/suite"

# The other place that looks a target up: the fast tier also runs every tests/*.rs file that is
# not in the table. A made-up repository root and a cargo stub, so nothing is built.
R="$SCRATCH/root"
mkdir -p "$R/scripts" "$R/crates/pkg-a/tests" "$SCRATCH/cargo-stub" || exit 2
cp "$CHECK" "$ROOT/scripts/lib-safe-tmp.sh" "$ROOT/scripts/lib-swift-warnings.sh" \
    "$ROOT/scripts/check-children.py" "$R/scripts/" || exit 2
echo 'name = "pkg-a"' >"$R/crates/pkg-a/Cargo.toml"
: >"$R/crates/pkg-a/tests/early.rs"
: >"$R/crates/pkg-a/tests/late.rs"
: >"$R/crates/pkg-a/tests/unplaced.rs"
{
    echo "target pkg-a test:early fast"
    cat "$PADDING"
    echo "target pkg-a test:late fast"
} >"$R/scripts/ci-tiers.txt"
echo "pkg-a test:early /x /x/early" >"$ARTIFACTS_FIXTURE"
cat >"$SCRATCH/cargo-stub/cargo" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$CARGO_LOG"
# From the first test run on, the table listing fails (the fallback case below).
[ -z "${FAIL_FROM_FIRST_TEST:-}" ] || [[ "$*" != "test -p "* ]] || : >"$TABLE_FAIL_FLAG"
STUB
chmod +x "$SCRATCH/cargo-stub/cargo" || exit 2
# fast_runs <name> <want runs of early late unplaced> [env...]
fast_runs() {
    local name="$1" want="$2" got="" t out status
    shift 2
    : >"$SCRATCH/cargo.log"
    rm -f "$SCRATCH/flag"
    out="$(env "$@" PATH="$SCRATCH/cargo-stub:$SCRATCH/awk-stub:$PATH" CARGO_LOG="$SCRATCH/cargo.log" \
        TABLE_FAIL_FLAG="$SCRATCH/flag" CHECK_TIERS_ARTIFACTS="$ARTIFACTS_FIXTURE" "$R/scripts/check.sh" rust fast 2>&1)"
    status=$?
    for t in early late unplaced; do
        got="$got$(grep -c -- "^test -p pkg-a --test $t\$" "$SCRATCH/cargo.log") "
    done
    if [ "$status" -eq 0 ] && [ "$got" = "$want " ]; then
        echo "ok   $name => runs $want"
    else
        echo "FAIL $name => exit $status, runs $got(want $want): $(printf '%s' "$out" | tail -n 3 | cut -c 1-200 | tr '\n' ' ')"
        FAILS=$((FAILS + 1))
    fi
}
fast_runs "rust fast runs each listed target once, and the unlisted one" "1 1 1"
fast_runs "an unreadable table in the fallback still runs every test file" "2 2 1" FAIL_FROM_FIRST_TEST=1

# Check the manual scroll command without running Swift or measuring performance in CI (#711).
# A distinct exit code proves the command both enabled the budgets and surfaced a failing test.
cat >"$SCRATCH/swift" <<'STUB'
#!/usr/bin/env bash
set -eu
[[ "$1" == test && "$*" == *" -c release "* && "$*" == *" -Xswiftc -enable-testing "* ]]
[[ "$*" == *" --filter ScrollCost" && "${TADPOLE_SCROLL_BUDGETS:-}" == 1 && -z "${TADPOLE_SCROLL_ROWS+x}" ]]
exit 42
STUB
chmod +x "$SCRATCH/swift" || exit 2
scroll_status=0
PATH="$SCRATCH:$PATH" TADPOLE_SCROLL_BUDGETS=0 TADPOLE_SCROLL_ROWS=bogus \
    "$CHECK" scroll >"$SCRATCH/scroll.log" 2>&1 || scroll_status=$?
if [ "$scroll_status" -eq 42 ]; then
    echo "ok   scroll enables the release budgets with standard rows and propagates failure"
else
    echo "FAIL scroll command returned $scroll_status, expected the test double's exit 42"
    FAILS=$((FAILS + 1))
fi

# The Swift warnings ratchet (scripts/lib-swift-warnings.sh, swift-arch WP6). It lives in this script because
# this one already runs in the `changes` CI job; a separate script would run nowhere.
# shellcheck source=lib-swift-warnings.sh
. "$ROOT/scripts/lib-swift-warnings.sh"
ratchet_case() { # ratchet_case <name> <pass|fail> <baseline> <log lines...>
    local name="$1" want="$2" baseline="$3" log out got=pass
    shift 3
    log="$SCRATCH/build-$FAILS-$RANDOM.log"
    printf '%s\n' "$@" >"$log"
    out="$(swift_warning_ratchet "$log" "$baseline" 2>&1)" || got=fail
    if [ "$got" = "$want" ]; then
        echo "ok   ratchet: $name => $got"
    else
        echo "FAIL ratchet: $name => $got (want $want): $out"
        FAILS=$((FAILS + 1))
    fi
}
W="/w/app/Sources"
echo "-- the Swift warnings ratchet"
ratchet_case "no warnings" pass 2 "Build complete!"
ratchet_case "at the baseline" pass 2 "$W/A.swift:1:2: warning: x" "$W/B.swift:3:4: warning: y"
ratchet_case "the compiler repeats one site (counted once)" pass 1 "$W/A.swift:1:2: warning: x" "$W/A.swift:1:2: warning: x" "    |  \`- warning: x"
ratchet_case "one more site than the baseline" fail 1 "$W/A.swift:1:2: warning: x" "$W/B.swift:3:4: warning: y"
ratchet_case "a second warning on the same line, other column" fail 1 "$W/A.swift:1:2: warning: x" "$W/A.swift:1:9: warning: y"
ratchet_case "a warning in a dependency does not count" pass 0 "/w/app/.build/checkouts/Sparkle/Sources/S.swift:1:2: warning: x"
ratchet_case "a warning in a test target does not count" pass 0 "/w/app/Tests/TadpoleUITests/T.swift:1:2: warning: x"
ratchet_case "an error line is not a warning" pass 0 "$W/A.swift:1:2: error: x"
ratchet_case "below the baseline passes (and says to lower it)" pass 3 "$W/A.swift:1:2: warning: x"
ratchet_case "the committed baseline fails on one more site than it" fail "$SWIFT_WARNING_BASELINE" \
    "$(i=0; while [ "$i" -le "$SWIFT_WARNING_BASELINE" ]; do echo "$W/A.swift:$i:1: warning: x"; i=$((i + 1)); done)"

# The worker wrapper around check.sh has its own isolated slot and signal tests.
"$ROOT/scripts/test-heavy.sh" || exit 1

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS case(s) failed" >&2
    exit 1
fi
echo "all cases passed"

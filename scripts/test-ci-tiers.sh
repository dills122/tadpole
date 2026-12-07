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
D="$(mktemp -d "${TMPDIR:-/tmp}/ci-tiers-test.XXXXXX")"
trap 'rm -rf "$D"' EXIT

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

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS case(s) failed" >&2
    exit 1
fi
echo "all cases passed"

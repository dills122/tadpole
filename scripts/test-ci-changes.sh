#!/usr/bin/env bash
# Checks for scripts/ci-changes.sh. Builds throwaway git repositories under the
# system temp directory and classifies synthetic commits. Needs git only; the
# `changes` CI job runs it before trusting the classifier. Exits 1 on any
# mismatch.
#
#   scripts/test-ci-changes.sh
#
# The first fixture reuses the repository's real crates/conformance/tests/parity.rs,
# so the check fails if that file stops being recognised as reading
# docs/spikes/parity.py. The last fixture is a copy of the real working tree:
# a docs-only change there must classify as docs-only, so the classifier cannot
# match its own files or any other file in the repository by accident.
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CLASSIFY="${CLASSIFY:-$ROOT/scripts/ci-changes.sh}"
FAILS=0
TMPS=()

cleanup() {
    local d
    for d in "${TMPS[@]:-}"; do
        [ -n "$d" ] && [ -d "$d" ] && rm -rf "$d"
    done
}
trap cleanup EXIT

new_repo() {
    local d
    d="$(mktemp -d "${TMPDIR:-/tmp}/ci-changes-test.XXXXXX")"
    TMPS+=("$d")
    git -C "$d" init -q
    git -C "$d" config user.email test@example.invalid
    git -C "$d" config user.name test
    echo "$d"
}

# Fixture 1: code reads docs/spikes/parity.py (real parity.rs), a docs file
# through a multi-line include, and README.md through a relative include.
build_main_fixture() {
    local d="$1"
    mkdir -p "$d/crates/conformance/tests" "$d/crates/core/src" "$d/docs/spikes" \
        "$d/docs/brand" "$d/docs/images" "$d/docs/gates/data" "$d/src"
    if [ -f "$ROOT/crates/conformance/tests/parity.rs" ]; then
        cp "$ROOT/crates/conformance/tests/parity.rs" "$d/crates/conformance/tests/parity.rs"
    else
        echo 'const P: &str = include_str!("../../../docs/spikes/parity.py");' \
            >"$d/crates/conformance/tests/parity.rs"
    fi
    cat >"$d/crates/core/src/lib.rs" <<'RS'
const A: &str = include_str!("../../../README.md");
const B: &str = include_str!(
    "../../../docs/spikes/readby.txt"
);
RS
    echo p >"$d/docs/spikes/parity.py"
    echo p >"$d/docs/spikes/other.py"
    echo p >"$d/docs/spikes/readby.txt"
    echo p >"$d/docs/gates/data/x.csv"
    echo p >"$d/docs/a.md"
    echo p >"$d/docs/brand/logo.png"
    echo p >"$d/docs/images/shot.png"
    echo p >"$d/README.md"
    echo p >"$d/NOTES.md"
    echo p >"$d/src/a.rs"
    git -C "$d" add -A
    git -C "$d" commit -qm base
}

# Fixture 2: code names the docs/ directory itself.
build_dir_fixture() {
    local d="$1"
    mkdir -p "$d/src" "$d/docs"
    echo 'fn f() -> std::path::PathBuf { root().join("docs").join("x") }' >"$d/src/a.rs"
    echo p >"$d/docs/a.md"
    git -C "$d" add -A
    git -C "$d" commit -qm base
}

# check <repo> <name> <expected> <commands...>: run the commands in the repo,
# commit, classify HEAD~1..HEAD, then undo the commit.
check() {
    local repo="$1" name="$2" want="$3" cmds="$4" got
    (cd "$repo" && eval "$cmds") >/dev/null 2>&1
    git -C "$repo" add -A
    git -C "$repo" commit -q --allow-empty -m case
    got="$(cd "$repo" && "$CLASSIFY" HEAD~1 HEAD)"
    git -C "$repo" reset -q --hard HEAD~1
    if [ "$got" = "$want" ]; then
        echo "ok   $name => $got"
    else
        echo "FAIL $name => $got (want $want)"
        FAILS=$((FAILS + 1))
    fi
}

M="$(new_repo)"
build_main_fixture "$M"

check "$M" "Markdown only (docs and root)" docs-only 'echo x >>docs/a.md; echo x >>NOTES.md'
check "$M" "brand png only" docs-only 'echo x >>docs/brand/logo.png'
check "$M" "docs/images png only" docs-only 'echo x >>docs/images/shot.png'
check "$M" "rename of a Markdown file inside docs" docs-only 'git mv docs/a.md docs/b.md'
check "$M" "parity.py edit (include_str! in parity.rs)" code 'echo x >>docs/spikes/parity.py'
check "$M" "parity.py deleted" code 'git rm -q docs/spikes/parity.py'
check "$M" "parity.py renamed inside docs" code 'git mv docs/spikes/parity.py docs/spikes/parity2.py'
check "$M" "docs file read through a multi-line include" code 'echo x >>docs/spikes/readby.txt'
check "$M" "README.md (read through a relative include)" code 'echo x >>README.md'
check "$M" "docs data file (strict: not Markdown or an asset)" code 'echo x >>docs/gates/data/x.csv'
check "$M" "docs spike script nobody reads (strict)" code 'echo x >>docs/spikes/other.py'
check "$M" "Markdown plus a source file" code 'echo x >>docs/a.md; echo x >>src/a.rs'
check "$M" "Markdown plus parity.py" code 'echo x >>docs/a.md; echo x >>docs/spikes/parity.py'
check "$M" "file moved out of docs" code 'git mv docs/a.md src/a.md; echo x >>src/a.rs'
check "$M" "source file deleted" code 'git rm -q src/a.rs'
check "$M" "no changed paths" code ':'

D="$(new_repo)"
build_dir_fixture "$D"
check "$D" "docs Markdown when code names the docs directory" code 'echo x >>docs/a.md'

# Fixture 3: the real working tree (tracked and new files). Docs-only changes
# here must be docs-only; a change to the file parity.rs reads must be code.
R="$(new_repo)"
git -C "$ROOT" ls-files -z --cached --others --exclude-standard 2>/dev/null |
    tar --null -T - -cf - -C "$ROOT" 2>/dev/null | tar -xf - -C "$R" 2>/dev/null
git -C "$R" add -A
git -C "$R" commit -qm "real tree" --allow-empty
check "$R" "real tree: docs/ci.md only" docs-only 'echo x >>docs/ci.md'
check "$R" "real tree: README.md only" docs-only 'echo x >>README.md'
check "$R" "real tree: several Markdown files" docs-only 'echo x >>docs/ci.md; echo x >>docs/brief.md; echo x >>AGENTS.md'
check "$R" "real tree: parity.py (read by parity.rs)" code 'echo x >>docs/spikes/parity.py'
check "$R" "real tree: a docs data file" code 'echo x >>docs/gates/data/e0/dup.jsonl'
check "$R" "real tree: workflow file" code 'echo x >>.github/workflows/ci.yml'
check "$R" "real tree: scripts/check.sh" code 'echo x >>scripts/check.sh'

# Arguments and failures default to code.
expect_code() {
    local name="$1" got="$2"
    if [ "$got" = code ]; then
        echo "ok   $name => code"
    else
        echo "FAIL $name => $got (want code)"
        FAILS=$((FAILS + 1))
    fi
}
expect_code "no arguments" "$("$CLASSIFY" 2>/dev/null)"
expect_code "bad revision" "$(cd "$M" && "$CLASSIFY" no-such-rev HEAD 2>/dev/null)"

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS classifier check(s) failed" >&2
    exit 1
fi
echo "ci-changes checks OK"

#!/usr/bin/env bash
# Checks for scripts/ci-changes.sh and for the `check` aggregate step of
# .github/workflows/ci.yml. Builds throwaway git repositories under the system
# temp directory and classifies synthetic commits. Needs git only; the `changes`
# CI job runs it before trusting the classifier. Exits 1 on any mismatch.
#
#   scripts/test-ci-changes.sh
#
# The classifier answers none | rust | swift | both (code=, rust=, swift=). The
# first fixture reuses the repository's real crates/conformance/tests/parity.rs,
# so the check fails if that file stops being recognised as reading
# docs/spikes/parity.py. The last fixture is a copy of the real working tree:
# a docs-only change there must classify as none, so the classifier cannot match
# its own files or any other file in the repository by accident, and the Swift
# gate must cover every crate the daemon depends on.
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

# Fixture 1: a small tree shaped like the real one, with code that reads docs.
build_main_fixture() {
    local d="$1" c
    mkdir -p "$d/crates/conformance/tests" "$d/crates/core/src" "$d/crates/daemon/src" \
        "$d/crates/cli/src" "$d/crates/git-shim/src" "$d/crates/demo/src" "$d/app/Sources" \
        "$d/api/golden" "$d/scripts" "$d/.github/workflows" "$d/vfs" "$d/docs/spikes" \
        "$d/docs/brand" "$d/docs/images" "$d/docs/gates/data" "$d/src"
    if [ -f "$ROOT/crates/conformance/tests/parity.rs" ]; then
        cp "$ROOT/crates/conformance/tests/parity.rs" "$d/crates/conformance/tests/parity.rs"
    else
        echo 'const P: &str = include_str!("../../../docs/spikes/parity.py");' \
            >"$d/crates/conformance/tests/parity.rs"
    fi
    # core reads README.md and a docs file through includes (one multi-line).
    cat >"$d/crates/core/src/lib.rs" <<'RS'
const A: &str = include_str!("../../../README.md");
const B: &str = include_str!(
    "../../../docs/spikes/readby.txt"
);
RS
    # Other readers: a rust-only crate, the app, and a script.
    echo 'const C: &str = include_str!("../../../docs/clireads.txt");' >"$d/crates/cli/src/lib.rs"
    echo 'let p = "../../docs/swiftreads.txt"' >"$d/app/Sources/a.swift"
    echo 'cat "docs/scriptreads.txt"' >"$d/scripts/read.sh"
    echo 'x = "docs/scriptreads2.txt"' >"$d/scripts/read2.py"
    for c in core daemon cli git-shim demo; do echo p >"$d/crates/$c/Cargo.toml"; done
    echo p >"$d/crates/daemon/src/main.rs"
    echo p >"$d/crates/git-shim/src/main.rs"
    echo p >"$d/crates/demo/src/main.rs"
    echo p >"$d/crates/conformance/Cargo.toml"
    echo p >"$d/crates/conformance/tests/other.rs"
    echo p >"$d/api/golden/a.json"
    echo p >"$d/api/schema.json"
    echo p >"$d/app/Package.swift"
    echo p >"$d/scripts/check.sh"
    echo p >"$d/scripts/other.sh"
    echo p >"$d/.github/workflows/ci.yml"
    echo p >"$d/vfs/a.rs"
    echo p >"$d/Cargo.toml"
    echo p >"$d/Cargo.lock"
    echo p >"$d/rust-toolchain.toml"
    echo p >"$d/.gitignore"
    echo p >"$d/docs/spikes/parity.py"
    echo p >"$d/docs/spikes/other.py"
    echo p >"$d/docs/spikes/readby.txt"
    echo p >"$d/docs/clireads.txt"
    echo p >"$d/docs/swiftreads.txt"
    echo p >"$d/docs/scriptreads.txt"
    echo p >"$d/docs/scriptreads2.txt"
    echo p >"$d/docs/gates/data/x.csv"
    echo p >"$d/docs/a.md"
    echo p >"$d/docs/brand/logo.png"
    echo p >"$d/docs/images/shot.png"
    echo p >"$d/README.md"
    echo p >"$d/NOTES.md"
    echo p >"$d/crates/git-shim/GUIDE.md"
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

# Turns classifier output into one word: none | rust | swift | both | BAD.
word() {
    case "$1" in
    $'code=false\nrust=false\nswift=false') echo none ;;
    $'code=true\nrust=true\nswift=false') echo rust ;;
    $'code=true\nrust=false\nswift=true') echo swift ;;
    $'code=true\nrust=true\nswift=true') echo both ;;
    *) echo "BAD[$1]" ;;
    esac
}

report() { # report <name> <got> <want>
    if [ "$2" = "$3" ]; then
        echo "ok   $1 => $2"
    else
        echo "FAIL $1 => $2 (want $3)"
        FAILS=$((FAILS + 1))
    fi
}

# check <repo> <name> <want> <commands...>: run the commands in the repo, commit,
# classify HEAD~1..HEAD as a pull request, then undo the commit.
check() {
    local repo="$1" name="$2" want="$3" cmds="$4" got
    (cd "$repo" && eval "$cmds") >/dev/null 2>&1
    git -C "$repo" add -A
    git -C "$repo" commit -q --allow-empty -m case
    got="$(word "$(cd "$repo" && "$CLASSIFY" HEAD~1 HEAD pull_request)")"
    git -C "$repo" reset -q --hard HEAD~1
    report "$name" "$got" "$want"
}

M="$(new_repo)"
build_main_fixture "$M"

echo "-- docs-only stays all false"
check "$M" "Markdown only (docs and root)" none 'echo x >>docs/a.md; echo x >>NOTES.md'
check "$M" "Markdown in a crate directory" none 'echo x >>crates/git-shim/GUIDE.md'
check "$M" "brand png only" none 'echo x >>docs/brand/logo.png'
check "$M" "docs/images png only" none 'echo x >>docs/images/shot.png'
check "$M" "rename of a Markdown file inside docs" none 'git mv docs/a.md docs/b.md'

echo "-- one area at a time"
check "$M" "app-only change (swift only)" swift 'echo x >>app/Sources/b.swift'
check "$M" "app/Package.swift (swift only)" swift 'echo x >>app/Package.swift'
check "$M" "crates/daemon only (rust, and swift: the Swift tests build the daemon)" both 'echo x >>crates/daemon/src/main.rs'
check "$M" "crates/core only (rust, and swift: the daemon depends on core)" both 'echo x >>crates/core/src/new.rs'
check "$M" "crates/cli only (rust only)" rust 'echo x >>crates/cli/src/new.rs'
check "$M" "crates/git-shim only (rust only)" rust 'echo x >>crates/git-shim/src/main.rs'
check "$M" "crates/demo only (rust only)" rust 'echo x >>crates/demo/src/main.rs'
check "$M" "crates/conformance only (rust only)" rust 'echo x >>crates/conformance/tests/other.rs'
check "$M" "api golden only (both)" both 'echo x >>api/golden/a.json'
check "$M" "api schema only (both)" both 'echo x >>api/schema.json'
check "$M" "scripts/check.sh (both)" both 'echo x >>scripts/check.sh'
check "$M" "another script (rust, per the owner)" rust 'echo x >>scripts/other.sh'
check "$M" "workflow edit (both)" both 'echo x >>.github/workflows/ci.yml'
check "$M" "Cargo.lock (both: the Swift tests build the daemon from it)" both 'echo x >>Cargo.lock'
check "$M" "Cargo.toml (both)" both 'echo x >>Cargo.toml'
check "$M" "rust-toolchain.toml (both)" both 'echo x >>rust-toolchain.toml'
check "$M" "unknown new top-level directory (both)" both 'mkdir newdir; echo x >newdir/f'
check "$M" "unknown new top-level file (both)" both 'echo x >Makefile'
check "$M" ".gitignore (unrecognised: both)" both 'echo x >>.gitignore'
check "$M" "unknown new crate (both)" both 'mkdir crates/newcrate; echo x >crates/newcrate/f.rs'
check "$M" "vfs/ (unrecognised: both)" both 'echo x >>vfs/a.rs'
check "$M" "source file outside the known areas deleted" both 'git rm -q src/a.rs'

echo "-- docs read by code: the reader decides"
check "$M" "docs file read by a conformance test (parity.py)" rust 'echo x >>docs/spikes/parity.py'
check "$M" "parity.py deleted" rust 'git rm -q docs/spikes/parity.py'
check "$M" "parity.py renamed inside docs (old path read; the new one is an unread docs file)" both 'git mv docs/spikes/parity.py docs/spikes/parity2.py'
check "$M" "docs file read by a rust-only crate" rust 'echo x >>docs/clireads.txt'
check "$M" "docs file read through a multi-line include in core" both 'echo x >>docs/spikes/readby.txt'
check "$M" "README.md read through a relative include in core" both 'echo x >>README.md'
check "$M" "docs file read by the app" swift 'echo x >>docs/swiftreads.txt'
check "$M" "docs file read by a script (reader in scripts/: both)" both 'echo x >>docs/scriptreads.txt'
check "$M" "docs file read by a script, quoted in a .py (both)" both 'echo x >>docs/scriptreads2.txt'
check "$M" "docs data file (strict: not Markdown or an asset)" both 'echo x >>docs/gates/data/x.csv'
check "$M" "docs spike script nobody reads (strict)" both 'echo x >>docs/spikes/other.py'

echo "-- mixed changes"
check "$M" "app plus a rust-only crate" both 'echo x >>app/Package.swift; echo x >>crates/cli/src/new.rs'
check "$M" "rust-only crate plus Markdown" rust 'echo x >>crates/cli/src/new.rs; echo x >>docs/a.md'
check "$M" "app plus Markdown" swift 'echo x >>app/Package.swift; echo x >>docs/a.md'
check "$M" "app plus a read docs file for rust" both 'echo x >>app/Package.swift; echo x >>docs/clireads.txt'
check "$M" "Markdown plus a source file outside the areas" both 'echo x >>docs/a.md; echo x >>src/a.rs'
check "$M" "Markdown plus parity.py" rust 'echo x >>docs/a.md; echo x >>docs/spikes/parity.py'
check "$M" "file moved out of docs" both 'git mv docs/a.md src/a.md; echo x >>src/a.rs'
check "$M" "rust-only change plus an unknown path" both 'echo x >>crates/cli/src/new.rs; echo x >>Makefile'

D="$(new_repo)"
build_dir_fixture "$D"
check "$D" "docs Markdown when code names the docs directory" both 'echo x >>docs/a.md'

# Fixture 3: the real working tree (tracked and new files). Docs-only changes
# here must be none; a change to the file parity.rs reads must be rust.
R="$(new_repo)"
git -C "$ROOT" ls-files -z --cached --others --exclude-standard 2>/dev/null |
    tar --null -T - -cf - -C "$ROOT" 2>/dev/null | tar -xf - -C "$R" 2>/dev/null
git -C "$R" add -A
git -C "$R" commit -qm "real tree" --allow-empty
echo "-- the real tree"
check "$R" "real tree: docs/ci.md only" none 'echo x >>docs/ci.md'
check "$R" "real tree: README.md only" none 'echo x >>README.md'
check "$R" "real tree: several Markdown files" none 'echo x >>docs/ci.md; echo x >>docs/brief.md; echo x >>AGENTS.md'
check "$R" "real tree: parity.py (read by parity.rs)" rust 'echo x >>docs/spikes/parity.py'
check "$R" "real tree: a docs data file" both 'echo x >>docs/gates/data/e0/dup.jsonl'
check "$R" "real tree: workflow file" both 'echo x >>.github/workflows/ci.yml'
check "$R" "real tree: scripts/check.sh" both 'echo x >>scripts/check.sh'
check "$R" "real tree: Cargo.lock" both 'echo x >>Cargo.lock'
check "$R" "real tree: app/Package.swift" swift 'echo x >>app/Package.swift'
check "$R" "real tree: api/schema.json" both 'echo x >>api/schema.json'
check "$R" "real tree: crates/cli/Cargo.toml" rust 'echo x >>crates/cli/Cargo.toml'

# The Swift gate must cover every crate `cargo build -p treepool-daemon` compiles:
# the daemon's [dependencies] and [build-dependencies] path crates, transitively
# (dev-dependencies are not built). If the daemon gains a dependency on another
# crate, this fails until ci-changes.sh puts that crate in the Swift rule.
path_deps() { # path_deps <crate dir name>: path dependencies, one crate name per line
    awk '/^\[/ { sec = $0 }
         sec == "[dependencies]" || sec == "[build-dependencies]" {
             if (match($0, /path *= *"\.\.\/[^"]+"/)) {
                 s = substr($0, RSTART, RLENGTH); sub(/.*"\.\.\//, "", s); sub(/"/, "", s); print s
             }
         }' "$R/crates/$1/Cargo.toml" 2>/dev/null
}
seen=" daemon "
queue="daemon"
while [ -n "$queue" ]; do
    cur="${queue%% *}"
    if [ "$queue" = "$cur" ]; then queue=""; else queue="${queue#* }"; fi
    for dep in $(path_deps "$cur"); do
        case "$seen" in
        *" $dep "*) ;;
        *)
            seen="$seen$dep "
            queue="$queue $dep"
            queue="${queue# }"
            ;;
        esac
    done
done
for c in $seen; do
    check "$R" "real tree: daemon build closure crate '$c' needs swift" both "echo x >>crates/$c/src/driftcheck.rs"
done

# Arguments, events and failures default to everything.
expect_all() {
    report "$1" "$(word "$2")" both
}
expect_all "no arguments" "$("$CLASSIFY" 2>/dev/null)"
expect_all "bad revision" "$(cd "$M" && "$CLASSIFY" no-such-rev HEAD pull_request 2>/dev/null)"
expect_all "no changed paths" "$(cd "$M" && "$CLASSIFY" HEAD HEAD pull_request 2>/dev/null)"
expect_all "classifier error (git unavailable)" \
    "$(cd "$M" && PATH=/nonexistent "$BASH" "$CLASSIFY" HEAD~1 HEAD pull_request 2>/dev/null)"
expect_all "classifier error (not a repository)" \
    "$(cd / && GIT_DIR=/nonexistent "$CLASSIFY" HEAD~1 HEAD pull_request 2>/dev/null)"

# Push to main: the docs-only classification is kept, any code change runs both
# macOS jobs (no per-job gating on main). Unknown events are a doubt.
push_check() { # push_check <name> <want> <commands...>
    local name="$1" want="$2" cmds="$3" got
    (cd "$M" && eval "$cmds") >/dev/null 2>&1
    git -C "$M" add -A
    git -C "$M" commit -q --allow-empty -m case
    got="$(word "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD push 2>/dev/null)")"
    report "push to main: $name" "$got" "$want"
    got="$(word "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD pull_request 2>/dev/null)")"
    PR_WORD="$got"
    git -C "$M" reset -q --hard HEAD~1
}
echo "-- push to main"
push_check "docs-only change skips every gate" none 'echo x >>docs/a.md'
report "  same docs-only change as a pull request" "$PR_WORD" none
push_check "Markdown plus a brand asset skips every gate" none 'echo x >>NOTES.md; echo x >>docs/brand/logo.png'
push_check "app-only change runs both (no per-job gating)" both 'echo x >>app/Package.swift'
report "  same app-only change as a pull request" "$PR_WORD" swift
push_check "rust-only crate runs both" both 'echo x >>crates/cli/src/new.rs'
report "  same rust-only change as a pull request" "$PR_WORD" rust
push_check "docs file read by a conformance test runs both" both 'echo x >>docs/spikes/parity.py'
push_check "unrecognised path runs both" both 'echo x >Makefile'
push_check "workflow edit runs both" both 'echo x >>.github/workflows/ci.yml'
push_check "Markdown plus code runs both" both 'echo x >>docs/a.md; echo x >>crates/cli/src/new.rs'
expect_all "push with no usable base (empty)" "$(cd "$M" && "$CLASSIFY" "" HEAD push 2>/dev/null)"
expect_all "push with an unknown base (new branch, force push)" "$(cd "$M" && "$CLASSIFY" 0000000000000000000000000000000000000000 HEAD push 2>/dev/null)"
expect_all "push with no changed paths" "$(cd "$M" && "$CLASSIFY" HEAD HEAD push 2>/dev/null)"
expect_all "missing event" "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD 2>/dev/null)"
expect_all "unknown event" "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD workflow_dispatch 2>/dev/null)"

# The `check` aggregate: run the real step from ci.yml against a matrix of results.
AGG="$(awk '
    /- name: Aggregate results/ { in_step = 1; next }
    in_step && !grab && /^ +run: \|/ { grab = 1; next }
    grab { if ($0 ~ /^          / || $0 == "") { sub(/^          /, ""); print } else exit }
' "$ROOT/.github/workflows/ci.yml")"
if [ -z "$AGG" ]; then
    echo "FAIL could not extract the 'Aggregate results' step from .github/workflows/ci.yml"
    FAILS=$((FAILS + 1))
fi

# agg <name> <pass|fail> <changes> <code> <rust flag> <swift flag> <fmt> <rust> <swift>
agg() {
    local name="$1" want="$2" got=pass
    CHANGES="$3" CODE="$4" RUST_FLAG="$5" SWIFT_FLAG="$6" FMT="$7" RUST="$8" SWIFT="$9" \
        bash -c "$AGG" >/dev/null 2>&1 || got=fail
    [ -n "$AGG" ] || got=fail-no-script
    report "check: $name" "$got" "$want"
}
echo "-- the check aggregate"
agg "docs-only, all skipped" pass success false false false skipped skipped skipped
agg "everything, all succeeded" pass success true true true success success success
agg "rust only, swift skipped" pass success true true false success success skipped
agg "swift only, rust skipped" pass success true false true success skipped success
agg "swift ran though its flag is false" fail success true true false success success success
agg "rust ran though its flag is false" fail success true false true success success success
agg "fmt ran on a docs-only change" fail success false false false success skipped skipped
agg "rust skipped though its flag is true" fail success true true true success skipped success
agg "swift skipped though its flag is true" fail success true true true success success skipped
agg "fmt skipped though code is true" fail success true true true skipped success success
agg "rust failed" fail success true true false success failure skipped
agg "swift failed" fail success true false true success skipped failure
agg "fmt failed" fail success true true false failure success skipped
agg "rust cancelled" fail success true true true success cancelled success
agg "swift cancelled" fail success true true true success success cancelled
agg "changes failed" fail failure true true true success success success
agg "changes cancelled" fail cancelled false false false skipped skipped skipped
agg "changes skipped" fail skipped false false false skipped skipped skipped
agg "empty flags (classifier output missing)" fail success "" "" "" skipped skipped skipped
agg "rust flag empty" fail success true "" true success skipped success
agg "swift flag garbage" fail success true true maybe success success success
agg "missing job result" fail success true true true success "" success

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS classifier check(s) failed" >&2
    exit 1
fi
echo "ci-changes checks OK"

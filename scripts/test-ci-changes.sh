#!/usr/bin/env bash
# Checks for scripts/ci-changes.sh and for the `check` aggregate step of
# .github/workflows/ci.yml. Builds throwaway git repositories under the system
# temp directory and classifies synthetic commits. Needs git only; the `changes`
# CI job runs it before trusting the classifier. Exits 1 on any mismatch.
#
#   scripts/test-ci-changes.sh
#
# The classifier answers none | rust | swift | both (code=, rust=, swift=). The
# first fixture is a small tree with stand-in readers of docs files (a conformance
# test reading docs/spikes/parity.py among them). The last fixture is a copy of the real working tree:
# a docs-only change there must classify as none, so the classifier cannot match
# its own files or any other file in the repository by accident, and the Swift
# gate must cover every crate the daemon depends on.
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CLASSIFY="${CLASSIFY:-$ROOT/scripts/ci-changes.sh}"
FAILS=0
TMPS=()

# Every scratch repository is reset with `git reset --hard` below: it must be a directory this
# script made, outside any Git work tree (#207). Exit 2, before any Git call, otherwise.
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"

cleanup() {
    local d
    for d in "${TMPS[@]:-}"; do
        [ -n "$d" ] && safe_rm_rf "$d"
    done
}
trap cleanup EXIT

# new_repo <variable>: sets the variable to the path of a new repository, a "repo" directory
# inside a marked scratch directory. Not run in a subshell, so a refusal exits the script and the
# scratch directory is on the cleanup list.
new_repo() {
    local s d
    s="$(safe_tmp_dir ci-changes-test)" || exit 2
    TMPS+=("$s")
    d="$s/repo"
    mkdir "$d" || exit 2
    git -C "$d" init -q
    git -C "$d" config user.email test@example.invalid
    git -C "$d" config user.name test
    printf -v "$1" '%s' "$d"
}

# Fixture 1: a small tree shaped like the real one, with code that reads docs.
build_main_fixture() {
    local d="$1" c
    mkdir -p "$d/crates/conformance/tests" "$d/crates/core/src" "$d/crates/daemon/src" \
        "$d/crates/cli/src" "$d/crates/git-shim/src" "$d/crates/demo/src" "$d/app/Sources" \
        "$d/api/golden" "$d/scripts" "$d/.github/workflows" "$d/vfs" "$d/docs/spikes" \
        "$d/docs/brand" "$d/docs/images" "$d/docs/gates/data" "$d/src"
    # A stand-in for a test that compiles a docs file in. The real parity.rs stopped reading
    # docs/spikes/parity.py on 2026-12-09 (docs/test-prune.md), so the fixture no longer copies it.
    echo 'const P: &str = include_str!("../../../docs/spikes/parity.py");' \
        >"$d/crates/conformance/tests/parity.rs"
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
    echo p >"$d/LICENSE"
    echo p >"$d/NOTICE"
    echo p >"$d/CONTRIBUTING.md"
    echo p >"$d/SECURITY.md"
    echo p >"$d/CODE_OF_CONDUCT.md"
    echo p >"$d/docs/diagram.svg"
    echo p >"$d/docs/gates/data/chart.png"
    echo p >"$d/docs/gates/data/shot.PNG"
    echo p >"$d/docs/brand/mark.svg"
    echo p >"$d/docs/brand/kit.ai"
    echo p >"$d/LICENSES.txt"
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

new_repo M
build_main_fixture "$M"

echo "-- docs-only stays all false"
check "$M" "Markdown only (docs and root)" none 'echo x >>docs/a.md; echo x >>NOTES.md'
check "$M" "Markdown in a crate directory" none 'echo x >>crates/git-shim/GUIDE.md'
check "$M" "brand png only" none 'echo x >>docs/brand/logo.png'
check "$M" "docs/images png only" none 'echo x >>docs/images/shot.png'
check "$M" "LICENSE only" none 'echo x >>LICENSE'
check "$M" "NOTICE only" none 'echo x >>NOTICE'
check "$M" "CONTRIBUTING.md, SECURITY.md, CODE_OF_CONDUCT.md" none 'echo x >>CONTRIBUTING.md; echo x >>SECURITY.md; echo x >>CODE_OF_CONDUCT.md'
check "$M" "new .github/SECURITY.md" none 'echo x >.github/SECURITY.md'
check "$M" "svg directly under docs" none 'echo x >>docs/diagram.svg'
check "$M" "png and svg deep under docs (data dir, not read by code)" none 'echo x >>docs/gates/data/chart.png; echo x >>docs/new.svg'
check "$M" "docs/brand svg" none 'echo x >>docs/brand/mark.svg'
check "$M" "docs/brand any file (existing rule)" none 'echo x >>docs/brand/kit.ai'
check "$M" "LICENSE plus Markdown plus images" none 'echo x >>LICENSE; echo x >>docs/a.md; echo x >>docs/diagram.svg'
check "$M" "rename of a Markdown file inside docs" none 'git mv docs/a.md docs/b.md'

echo "-- licence and image lookalikes stay code (fail closed)"
check "$M" "LICENSES.txt is not LICENSE (both)" both 'echo x >>LICENSES.txt'
check "$M" "LICENSE-MIT is not LICENSE (both)" both 'echo x >LICENSE-MIT'
check "$M" "NOTICE in a crate directory is code (rust, by the crate rule)" rust 'echo x >crates/cli/NOTICE'
check "$M" "LICENSE in a subdirectory is unknown (both)" both 'echo x >src/LICENSE'
check "$M" "upper-case PNG outside brand (both)" both 'echo x >>docs/gates/data/shot.PNG'
check "$M" "svgz under docs (both)" both 'echo x >docs/x.svgz'
check "$M" "png outside docs (both)" both 'echo x >src/a.png'
check "$M" "svg under a crate is code (rust, by the crate rule)" rust 'echo x >crates/cli/a.svg'
check "$M" "LICENSE plus a rust-only change (rust)" rust 'echo x >>LICENSE; echo x >>crates/cli/src/new.rs'
check "$M" "LICENSE plus an unknown path (both)" both 'echo x >>LICENSE; echo x >>Makefile'
check "$M" "png under docs plus an app change (swift)" swift 'echo x >>docs/gates/data/chart.png; echo x >>app/Package.swift'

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

new_repo D
build_dir_fixture "$D"
check "$D" "docs Markdown when code names the docs directory" both 'echo x >>docs/a.md'

# Fixture 3: the real working tree (tracked and new files). Docs-only changes
# here must be none; a change to the file parity.rs reads must be rust.
new_repo R
git -C "$ROOT" ls-files -z --cached --others --exclude-standard 2>/dev/null |
    tar --null -T - -cf - -C "$ROOT" 2>/dev/null | tar -xf - -C "$R" 2>/dev/null
git -C "$R" add -A
git -C "$R" commit -qm "real tree" --allow-empty
echo "-- the real tree"
check "$R" "real tree: docs/ci.md only" none 'echo x >>docs/ci.md'
check "$R" "real tree: README.md only" none 'echo x >>README.md'
check "$R" "real tree: LICENSE and NOTICE" none 'echo x >>LICENSE; echo x >>NOTICE'
check "$R" "real tree: CONTRIBUTING.md and SECURITY.md" none 'echo x >>CONTRIBUTING.md; echo x >>SECURITY.md'
check "$R" "real tree: docs/brand png" none 'echo x >docs/brand/new-card.png'
check "$R" "real tree: several Markdown files" none 'echo x >>docs/ci.md; echo x >>docs/brief.md; echo x >>AGENTS.md'
check "$R" "real tree: parity.py (no test reads it any more; an unread docs file fails closed)" both 'echo x >>docs/spikes/parity.py'
check "$R" "real tree: a docs data file" both 'echo x >>docs/gates/data/g1e/summarize_g1e.py'
check "$R" "real tree: workflow file" both 'echo x >>.github/workflows/ci.yml'
check "$R" "real tree: scripts/check.sh" both 'echo x >>scripts/check.sh'
check "$R" "real tree: Cargo.lock" both 'echo x >>Cargo.lock'
check "$R" "real tree: app/Package.swift" swift 'echo x >>app/Package.swift'
check "$R" "real tree: api/schema.json" both 'echo x >>api/schema.json'
check "$R" "real tree: crates/cli/Cargo.toml" rust 'echo x >>crates/cli/Cargo.toml'

# The Swift gate must cover every crate `cargo build -p tadpole-daemon` compiles:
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

# Push to main: everything runs, even for a docs-only change.
(cd "$M" && echo x >>docs/a.md && git add -A && git commit -q -m docs)
expect_all "push to main with a docs-only change" "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD push 2>/dev/null)"
report "same docs-only change as a pull request" "$(word "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD pull_request 2>/dev/null)")" none
expect_all "missing event" "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD 2>/dev/null)"
expect_all "unknown event" "$(cd "$M" && "$CLASSIFY" HEAD~1 HEAD workflow_dispatch 2>/dev/null)"
git -C "$M" reset -q --hard HEAD~1

# The `mac` aggregate (the macOS verdict): run the real step from ci.yml against a matrix of
# results. fmt is not part of it any more: it is the ubuntu verdict, `check`, tested further down.
AGG="$(awk '
    /- name: Aggregate results/ { in_step = 1; next }
    in_step && !grab && /^ +run: \|/ { grab = 1; next }
    grab { if ($0 ~ /^          / || $0 == "") { sub(/^          /, ""); print } else exit }
' "$ROOT/.github/workflows/ci.yml")"
if [ -z "$AGG" ]; then
    echo "FAIL could not extract the 'Aggregate results' step from .github/workflows/ci.yml"
    FAILS=$((FAILS + 1))
fi

# aggm <name> <pass|fail> <mac> <changes> <code> <rust flag> <swift flag> <fmt> <rust> <swift>
aggm() {
    local name="$1" want="$2" got=pass
    MAC="$3" CHANGES="$4" CODE="$5" RUST_FLAG="$6" SWIFT_FLAG="$7" FMT="$8" RUST="$9" SWIFT="${10}" \
        bash -c "$AGG" >/dev/null 2>&1 || got=fail
    [ -n "$AGG" ] || got=fail-no-script
    report "mac: $name" "$got" "$want"
}
# agg <name> <pass|fail> <changes> <code> <rust flag> <swift flag> <fmt> <rust> <swift>
# The macOS jobs are on (mac=true): a push to main, the nightly, a manual run or
# a pull request with the run-mac label.
agg() {
    local name="$1" want="$2"
    shift 2
    aggm "$name" "$want" true "$@"
}
echo "-- the mac aggregate"
agg "docs-only, all skipped" pass success false false false skipped skipped skipped
agg "everything, all succeeded" pass success true true true success success success
agg "rust only, swift skipped" pass success true true false success success skipped
agg "swift only, rust skipped" pass success true false true success skipped success
agg "swift ran though its flag is false" fail success true true false success success success
agg "rust ran though its flag is false" fail success true false true success success success
agg "rust skipped though its flag is true" fail success true true true success skipped success
agg "swift skipped though its flag is true" fail success true true true success success skipped
agg "rust failed" fail success true true false success failure skipped
agg "swift failed" fail success true false true success skipped failure
agg "rust cancelled" fail success true true true success cancelled success
agg "swift cancelled" fail success true true true success success cancelled
agg "changes failed" fail failure true true true success success success
agg "changes cancelled" fail cancelled false false false skipped skipped skipped
agg "changes skipped" fail skipped false false false skipped skipped skipped
agg "empty flags (classifier output missing)" fail success "" "" "" skipped skipped skipped
agg "rust flag empty" fail success true "" true success skipped success
agg "swift flag garbage" fail success true true maybe success success success
agg "missing job result" fail success true true true success "" success


echo "-- the mac aggregate on a plain pull request (mac=false: macOS jobs skipped)"
aggm "plain PR, docs-only" pass false success false false false skipped skipped skipped
aggm "plain PR, code needing both: only fmt ran, macOS skipped" pass false success true true true success skipped skipped
aggm "plain PR, rust-only code: macOS skipped" pass false success true true false success skipped skipped
aggm "plain PR, swift-only code: macOS skipped" pass false success true false true success skipped skipped
aggm "plain PR, changes failed" fail false failure true true true success skipped skipped
aggm "plain PR, rust ran though mac is false" fail false success true true true success success skipped
aggm "plain PR, swift ran though mac is false" fail false success true true true success skipped success
aggm "plain PR, rust cancelled" fail false success true true true success cancelled skipped
aggm "plain PR, garbage flag still fails" fail false success true maybe true success skipped skipped
aggm "mac output empty" fail "" success true true true success success success
aggm "mac output garbage" fail maybe success false false false skipped skipped skipped
echo "-- the mac aggregate with the macOS jobs on (main, nightly, manual, run-mac)"
aggm "mac on, code: rust skipped though required" fail true success true true true success skipped success
aggm "mac on, code: swift skipped though required" fail true success true true true success success skipped
aggm "mac on, code: all green" pass true success true true true success success success
aggm "mac on, docs-only push: all skipped" pass true success false false false skipped skipped skipped
aggm "mac on, started and failed rust" fail true success true true true success failure success
aggm "mac on, starved (cancelled) rust" fail true success true true true success cancelled success
aggm "mac on, starved (cancelled) swift" fail true success true true true success success cancelled
aggm "mac on, rust-only code, swift skipped" pass true success true true false success success skipped

# The `mac` aggregate on a push to main whose macOS jobs were cancelled by the job-level
# concurrency group (docs/ci.md, "Coalescing the macOS jobs on a push to main"). A cancelled macOS
# job is "superseded" only on positive evidence: a newer CI push run on main whose same-named job
# was not skipped. Then the step asks GitHub to cancel its own run (so the commit shows cancelled,
# not failed) and still never exits 0: a superseded commit must not get a successful `mac`
# (release.yml refuses a commit whose rust/swift check runs are cancelled). GitHub is replaced by a stub `gh` on PATH that
# serves canned JSON and logs every call.
echo "-- the mac aggregate on superseded pushes (stub gh)"
STUB_DIR="$(safe_tmp_dir ci-check-stub)" || exit 2
TMPS+=("$STUB_DIR")
mkdir -p "$STUB_DIR/bin"
cat >"$STUB_DIR/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$FAKE_DIR/gh.log"
[ "${FAKE_API_FAIL:-}" = 1 ] && exit 1
if [ "$1" = run ] && [ "$2" = cancel ]; then exit 0; fi
if [ "$1" = api ]; then
    case "$2" in
    */actions/runs\?*) cat "$FAKE_DIR/runs.json" ;;
    */actions/runs/*/jobs*)
        id="${2#*/actions/runs/}"
        id="${id%%/*}"
        cat "$FAKE_DIR/jobs-$id.json" || exit 1
        ;;
    *) exit 1 ;;
    esac
    exit 0
fi
exit 1
STUB
chmod +x "$STUB_DIR/bin/gh"

# jobs_json <name:conclusion>...: a jobs-API page ("null" is a job not finished yet)
jobs_json() {
    local out="" j n c
    for j in "$@"; do
        n="${j%%:*}"
        c="${j#*:}"
        [ "$c" = null ] || c="\"$c\""
        out="${out:+$out,}{\"name\":\"$n\",\"conclusion\":$c}"
    done
    printf '{"jobs":[%s]}' "$out"
}
# runs_json <id:run_number:sha>...: the runs list of the push events on main
runs_json() {
    local out="" r id num sha
    for r in "$@"; do
        id="${r%%:*}"
        num="${r#*:}"
        sha="${num#*:}"
        num="${num%%:*}"
        out="${out:+$out,}{\"id\":$id,\"name\":\"CI\",\"run_number\":$num,\"head_sha\":\"$sha\",\"event\":\"push\"}"
    done
    printf '{"workflow_runs":[%s]}' "$out"
}
# sup <name> <superseded|plain|pass> <rust> <swift> [fmt]: a push to main, run number 100, a code
# change needing both macOS gates. "superseded": the step must fail, request a cancel of its own
# run and cite the newer sha. "plain": it must fail and leave the run alone. "pass": all green.
# The superseded path never exits 0. Fixtures: $FAKE_DIR/runs.json and jobs-<id>.json.
sup() {
    local name="$1" want="$2" rust="$3" swift="$4" fmt="${5:-success}" out got=pass cancelled=nocancel
    rm -f "$FAKE_DIR/gh.log"
    out="$(PATH="$STUB_DIR/bin:$PATH" FAKE_DIR="$FAKE_DIR" EVENT_NAME="${SUP_EVENT:-push}" REF="${SUP_REF:-refs/heads/main}" \
        REPO=o/r RUN_ID=1001 RUN_NUMBER=100 SUPERSEDE_WAIT=0 GH_TOKEN=x \
        MAC=true CHANGES=success CODE=true RUST_FLAG=true SWIFT_FLAG=true FMT="$fmt" RUST="$rust" SWIFT="$swift" \
        bash -c "$AGG" 2>&1)" || got=fail
    if [ -f "$FAKE_DIR/gh.log" ] && grep -q '^run cancel 1001 ' "$FAKE_DIR/gh.log"; then cancelled=cancel; fi
    if [ "$want" = superseded ]; then
        report "superseded: $name (never exits 0)" "$got" fail
        report "superseded: $name (cancels its own run)" "$cancelled" cancel
        case "$out" in
        *"superseded by newsha"*) report "superseded: $name (names the newer sha)" ok ok ;;
        *) report "superseded: $name (names the newer sha)" "no" ok ;;
        esac
    elif [ "$want" = pass ]; then
        report "superseded: $name" "$got/$cancelled" pass/nocancel
    else
        report "superseded: $name (fails, run left alone)" "$got/$cancelled" fail/nocancel
    fi
}
FAKE_DIR="$(safe_tmp_dir ci-check-fake)" || exit 2
TMPS+=("$FAKE_DIR")
NEWER="$(runs_json 1002:101:newsha 1001:100:oldsha 999:99:older)"
printf '%s' "$NEWER" >"$FAKE_DIR/runs.json"
printf '%s' '{"jobs":[{"name":"rust","conclusion":"cancelled","runner_name":"","runner_id":0,"steps":[]},{"name":"swift","conclusion":"cancelled","runner_name":"","runner_id":0,"steps":[]}]}' >"$FAKE_DIR/jobs-1001.json"
jobs_json changes:success fmt:success rust:null swift:null check:null >"$FAKE_DIR/jobs-1002.json"
sup "rust replaced while pending, newer run took the slot" superseded cancelled success
sup "swift replaced while pending, newer run took the slot" superseded success cancelled
sup "both replaced, newer run holds both" superseded cancelled cancelled
sup "abandoned Swift, API cancelled, newer run holds slot" superseded success abandoned
jobs_json changes:success fmt:success rust:success swift:skipped check:null >"$FAKE_DIR/jobs-1002.json"
sup "rust replaced, newer run ran rust (swift skipped there)" superseded cancelled success
sup "both replaced but the newer run skipped swift" plain cancelled cancelled
jobs_json changes:success fmt:skipped rust:skipped swift:skipped check:success >"$FAKE_DIR/jobs-1002.json"
sup "rust cancelled, newer run was docs-only (macOS skipped): a real starvation" plain cancelled success
jobs_json changes:success fmt:success rust:null swift:null >"$FAKE_DIR/jobs-1002.json"
sup "rust started and failed (not a cancel)" plain failure success
sup "all green: plain pass" pass success success
printf '%s' "$(runs_json 1001:100:oldsha 999:99:older)" >"$FAKE_DIR/runs.json"
sup "rust cancelled, no newer run (starved, not superseded)" plain cancelled success
printf '%s' "$NEWER" >"$FAKE_DIR/runs.json"
rm -f "$FAKE_DIR/jobs-1002.json"
sup "rust cancelled, newer run's jobs unreadable: fail closed" plain cancelled success
jobs_json changes:success rust:null swift:null >"$FAKE_DIR/jobs-1002.json"
FAKE_API_FAIL=1 sup "rust cancelled, GitHub API down: fail closed" plain cancelled success
SUP_EVENT=schedule sup "nightly, rust cancelled: never superseded" plain cancelled success
SUP_EVENT=workflow_dispatch sup "manual, rust cancelled: never superseded" plain cancelled success
SUP_EVENT=pull_request sup "run-mac PR, rust cancelled: never superseded" plain cancelled success
SUP_REF=refs/heads/other sup "push to another ref, rust cancelled" plain cancelled success

# The tip of main whose slot request lost to an OLDER run (run 885, 2026-12-09), and the guard that
# stops it: `changes` asks scripts/ci-newer-slot.sh whether a newer push already holds the slot; an
# older run that finds one does not ask, and `mac` reports it as superseded.
echo "-- scripts/ci-newer-slot.sh and the stale slot (stub gh)"
SLOT="$ROOT/scripts/ci-newer-slot.sh"
slot() { # slot <name> <sha|none> <job>
    local got
    got="$(PATH="$STUB_DIR/bin:$PATH" FAKE_DIR="$FAKE_DIR" REPO=o/r RUN_NUMBER=100 "$SLOT" "$3" 2>/dev/null)"
    [ -n "$got" ] || got=none
    report "newer slot: $1" "$got" "$2"
}
printf '%s' "$(runs_json 1003:102:newersha 1002:101:newsha 1001:100:oldsha)" >"$FAKE_DIR/runs.json"
jobs_json changes:success rust:null swift:null >"$FAKE_DIR/jobs-1003.json"
jobs_json changes:success rust:skipped swift:skipped >"$FAKE_DIR/jobs-1002.json"
slot "a newer run has a pending rust job" newersha rust
jobs_json changes:success rust:skipped swift:success >"$FAKE_DIR/jobs-1003.json"
slot "newer runs skipped rust (docs-only): no evidence" none rust
slot "a newer run ran swift" newersha swift
jobs_json changes:success rust:cancelled swift:cancelled >"$FAKE_DIR/jobs-1003.json"
slot "a newer run's job was itself cancelled: it still took the slot" newersha rust
printf '%s' "$(runs_json 1001:100:oldsha 999:99:older)" >"$FAKE_DIR/runs.json"
slot "no newer run: this run is the tip" none rust
printf '%s' "$(runs_json 1003:102:newersha 1001:100:oldsha)" >"$FAKE_DIR/runs.json"
rm -f "$FAKE_DIR/jobs-1003.json"
slot "newer run's jobs unreadable: no evidence" none rust
FAKE_API_FAIL=1 slot "API down: no evidence" none rust
# mac: a rust job skipped because `changes` saw a newer push is "superseded", never green
printf '%s' "$(runs_json 1002:101:newsha 1001:100:oldsha)" >"$FAKE_DIR/runs.json"
jobs_json changes:success rust:null swift:null >"$FAKE_DIR/jobs-1002.json"
stale_mac() { # stale_mac <name> <superseded|plain> <stale_rust> <rust result>
    local out got=pass cancelled=nocancel
    rm -f "$FAKE_DIR/gh.log"
    out="$(PATH="$STUB_DIR/bin:$PATH" FAKE_DIR="$FAKE_DIR" EVENT_NAME=push REF=refs/heads/main REPO=o/r RUN_ID=1001 RUN_NUMBER=100 \
        RUN_ATTEMPT=1 SUPERSEDE_WAIT=0 GH_TOKEN=x MAC=true CHANGES=success RUST_FLAG=true SWIFT_FLAG=false \
        STALE_RUST="$3" STALE_SWIFT=false RUST="$4" SWIFT=skipped bash -c "$AGG" 2>&1)" || got=fail
    if [ -f "$FAKE_DIR/gh.log" ] && grep -q '^run cancel 1001 ' "$FAKE_DIR/gh.log"; then cancelled=cancel; fi
    if [ "$2" = superseded ]; then
        report "stale slot: $1 (never green, cancels its own run)" "$got/$cancelled" fail/cancel
    elif [ "$2" = pass ]; then
        report "stale slot: $1 (green, run left alone)" "$got/$cancelled" pass/nocancel
    else
        report "stale slot: $1 (red, run left alone)" "$got/$cancelled" fail/nocancel
    fi
}
stale_mac "rust skipped because a newer push holds the slot" superseded true skipped
stale_mac "rust skipped but changes did not flag it stale" plain false skipped
stale_mac "stale flag set but rust ran and succeeded anyway" pass true success
printf '%s' "$(runs_json 1001:100:oldsha)" >"$FAKE_DIR/runs.json"
stale_mac "stale flag set but the evidence is gone: red, not silently green" plain true skipped

# First starvation is red. Repeat starvation warns and exits 0 only with
# proof of cancellation without a runner or started steps on THIS attempt.
# infra <name> <pass|fail> <attempt> <jobs fixture> [rust result] [swift result]
echo "-- the mac aggregate on starved jobs: retry, then INFRA (stub gh)"
printf '%s' "$(runs_json 1001:100:oldsha 999:99:older)" >"$FAKE_DIR/runs.json"
infra() {
    local name="$1" want="$2" attempt="$3" steps="$4" rust="${5:-cancelled}" swift="${6:-success}" got=pass out=""
    local row='{"conclusion":"cancelled","runner_name":"","runner_id":0,"steps":[]}'
    case "$steps" in
    none) row="$(jq '.steps=[{"status":"queued","started_at":null}]' <<<"$row")" ;;
    empty) ;;
    started) row="$(jq '.steps=[{"status":"completed","started_at":"2026-12-09T10:00:00Z"}]' <<<"$row")" ;;
    assigned) row="$(jq '.runner_name="runner"' <<<"$row")" ;;
    missing) row="$(jq 'del(.steps)' <<<"$row")" ;;
    failure) row="$(jq '.conclusion="failure"' <<<"$row")" ;;
    unreadable) row="" ;;
    esac
    if [ -n "$row" ]; then
        jq '{jobs:[(. + {name:"rust"}),(. + {name:"swift"})]}' <<<"$row" >"$FAKE_DIR/jobs-1001.json"
    else
        rm -f "$FAKE_DIR/jobs-1001.json"
    fi
    out="$(PATH="$STUB_DIR/bin:$PATH" FAKE_DIR="$FAKE_DIR" EVENT_NAME="${INFRA_EVENT:-push}" REF=refs/heads/main \
        REPO=o/r RUN_ID=1001 RUN_NUMBER=100 RUN_ATTEMPT="$attempt" SUPERSEDE_WAIT=0 GH_TOKEN=x \
        MAC=true CHANGES=success RUST_FLAG=true SWIFT_FLAG=true RUST="$rust" SWIFT="$swift" \
        bash -c "$AGG" 2>&1)" || got=fail
    report "INFRA: $name" "$got" "$want"
    case "$attempt:$out" in
    1:*"INFRA:"*"did NOT run"*) report "INFRA: $name (first attempt diagnosis)" ok ok ;;
    1:*) report "INFRA: $name (first attempt diagnosis)" "no diagnosis" ok ;;
    esac
    case "$want:$out" in
    pass:*"INFRA:"*"did NOT run"*) report "INFRA: $name (says the tests did not run)" ok ok ;;
    pass:*) report "INFRA: $name (says the tests did not run)" "no warning" ok ;;
    esac
}
infra "attempt 1, never started: red so it is retried" fail 1 none
infra "attempt 2, never started: INFRA, not red" pass 2 none
infra "attempt 3, never started: INFRA, not red" pass 3 none
infra "attempt 2, rust started then was cancelled (timeout): a real result" fail 2 started
infra "attempt 2, jobs API unreadable: fail closed" fail 2 unreadable
infra "attempt 2, rust FAILED (not cancelled): never INFRA" fail 2 none failure
infra "attempt 2, rust starved and swift failed: never INFRA" fail 2 none cancelled failure
infra "attempt 2, both starved" pass 2 none cancelled cancelled
INFRA_EVENT=schedule infra "nightly, attempt 2, starved: INFRA" pass 2 none

INFRA_EVENT=pull_request infra "PR Swift abandoned, API cancelled" pass 2 empty success abandoned
INFRA_EVENT=schedule infra "nightly Swift abandoned, API cancelled" pass 2 empty success abandoned
infra "abandoned on first attempt" fail 1 empty success abandoned
infra "abandoned after start" fail 2 started success abandoned
infra "abandoned with runner" fail 2 assigned success abandoned
infra "abandoned without steps field" fail 2 missing success abandoned
infra "abandoned but API says failure" fail 2 failure success abandoned
infra "abandoned with failed sibling" fail 2 empty failure abandoned
infra "cancelled with runner" fail 2 assigned
infra "fourth attempt starved" pass 4 empty success abandoned

# Structure of ci.yml: the job list (a PR run starts only changes, fmt and check; rust and swift
# are skipped by their `if` unless the run-mac label is on), and the macOS coalescing groups.
echo "-- ci.yml structure (jobs, coalescing groups)"
CI_YML="$ROOT/.github/workflows/ci.yml"
JOBS="$(awk '/^jobs:/ { in_jobs = 1; next } in_jobs && /^  [a-z][a-z-]*:[[:space:]]*$/ { sub(/:.*/, ""); gsub(/ /, ""); printf "%s ", $0 }' "$CI_YML")"
report "jobs in ci.yml (mac-report is the only job added for the macOS report)" "$JOBS" "changes fmt rust swift check mac mac-report "
# job_field <job> <regex>: the first line of that job's block matching the regex
job_field() {
    awk -v job="$1" -v re="$2" '
        $0 ~ "^  " job ":[[:space:]]*$" { in_job = 1; next }
        in_job && /^  [a-z][a-z-]*:[[:space:]]*$/ { exit }
        in_job && $0 ~ re { print; exit }' "$CI_YML"
}
RG="$(job_field rust '^      group:')"
SG="$(job_field swift '^      group:')"
case "$RG" in *"ci-mac-rust-"*"github.event_name == 'push'"*"'main'"*"github.run_id"*) report "rust has its own coalescing group, push only" ok ok ;; *) report "rust has its own coalescing group, push only" "$RG" ok ;; esac
case "$SG" in *"ci-mac-swift-"*"github.event_name == 'push'"*"'main'"*"github.run_id"*) report "swift has its own coalescing group, push only" ok ok ;; *) report "swift has its own coalescing group, push only" "$SG" ok ;; esac
report "rust and swift groups differ (else they would replace each other)" "$([ "$RG" != "$SG" ] && echo differ)" differ
report "rust never cancels a running job" "$(job_field rust '^      cancel-in-progress:' | tr -d ' ')" "cancel-in-progress:false"
report "swift never cancels a running job" "$(job_field swift '^      cancel-in-progress:' | tr -d ' ')" "cancel-in-progress:false"
report "fmt is not coalesced (every commit gets it)" "$(job_field fmt '^    concurrency:')" ""
report "changes is not coalesced" "$(job_field changes '^    concurrency:')" ""
report "check is not coalesced" "$(job_field check '^    concurrency:')" ""
report "rust still needs mac=true (a plain PR skips it)" "$(job_field rust '^    if:' | grep -c "outputs.mac == 'true'")" 1
report "swift still needs mac=true (a plain PR skips it)" "$(job_field swift '^    if:' | grep -c "outputs.mac == 'true'")" 1

# The `check` job is the ubuntu verdict: only changes and fmt, never a macOS job.
UB="$(awk '
    /- name: Ubuntu verdict/ { in_step = 1; next }
    in_step && !grab && /^ +run: \|/ { grab = 1; next }
    grab { if ($0 ~ /^          / || $0 == "") { sub(/^          /, ""); print } else exit }
' "$ROOT/.github/workflows/ci.yml")"
[ -n "$UB" ] || { echo "FAIL could not extract the 'Ubuntu verdict' step from .github/workflows/ci.yml"; FAILS=$((FAILS + 1)); }
ub() { # ub <name> <pass|fail> <changes> <code> <fmt>
    local got=pass
    CHANGES="$3" CODE="$4" FMT="$5" bash -c "$UB" >/dev/null 2>&1 || got=fail
    [ -n "$UB" ] || got=fail-no-script
    report "check (ubuntu): $1" "$got" "$2"
}
echo "-- the check job (ubuntu verdict)"
ub "docs-only, fmt skipped" pass success false skipped
ub "code, fmt succeeded" pass success true success
ub "code, fmt failed" fail success true failure
ub "code, fmt cancelled" fail success true cancelled
ub "code, fmt skipped" fail success true skipped
ub "docs-only, fmt ran anyway" fail success false success
ub "changes failed" fail failure true success
ub "changes cancelled" fail cancelled false skipped
ub "empty code flag" fail success "" skipped
ub "garbage code flag" fail success maybe success
CHECK_NEEDS="$(job_field check '^    needs:')"
report "check needs only the ubuntu jobs (no macOS wait)" "$(echo "$CHECK_NEEDS" | tr -d ' ')" "needs:[changes,fmt]"
MAC_NEEDS="$(job_field mac '^    needs:')"
report "mac needs the macOS jobs" "$(echo "$MAC_NEEDS" | tr -d ' ')" "needs:[changes,rust,swift]"
# The macOS report (docs/ci.md, "The macOS report"): never on a pull request, only on main, and it
# does not mask any macOS check run (the release gate reads the real rust, swift and mac results).
REPORT_IF="$(job_field mac-report '^    if:')"
case "$REPORT_IF" in *"github.event_name != 'pull_request'"*"github.ref == 'refs/heads/main'"*"needs.rust.result == 'failure'"*) report "mac-report never runs on a pull request, only on main, only on a real failure" ok ok ;; *) report "mac-report never runs on a pull request, only on main, only on a real failure" "$REPORT_IF" ok ;; esac
REPORT_NEEDS="$(job_field mac-report '^    needs:')"
report "mac-report reads the macOS results" "$(echo "$REPORT_NEEDS" | tr -d ' ')" "needs:[changes,rust,swift,mac]"
report "no job masks its failure (continue-on-error would hide a real macOS failure from the release gate)" "$(grep -c 'continue-on-error' "$CI_YML")" 0


if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS classifier check(s) failed" >&2
    exit 1
fi
echo "ci-changes checks OK"

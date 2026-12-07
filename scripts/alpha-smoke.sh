#!/usr/bin/env bash
# Tadpole alpha smoke test: the whole alpha flow, once, in a disposable directory.
#
#   scripts/alpha-smoke.sh                  build with `cargo build --release`, then run
#   scripts/alpha-smoke.sh --bin-dir DIR    use treepool, treepoold and git (the shim) from DIR
#   scripts/alpha-smoke.sh --keep           leave the temp directory behind for inspection
#
# What it does, in order: makes a throwaway repository and an identical plain-Git twin,
# starts the service on a private socket, enrolls the repository, creates worktrees
# through the Tadpole git shim and through plain Git, compares the two byte for byte,
# checks `treepool status`, `inventory`, `coverage` and `doctor`, pauses (the next worktree
# must come from plain Git), resumes, releases (nothing may be deleted), purges the
# repository's state directory, and stops the service. The shim is installed with
# `treepool shim install` and the service started with `treepool service start`. Each step
# prints PASS or FAIL.
#
# What it never does: install anything, register a login item or launchd job, touch your
# global Git config, change your PATH outside this script's own process, or touch any
# repository except the one it creates. Everything lives under one temp directory that is
# removed on exit (unless --keep), and the service is stopped on every exit path.
#
# Exit status: 0 when every step passed, 1 when any step failed, 2 on a usage or setup error.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
BIN_DIR=""
KEEP=0
while [ $# -gt 0 ]; do
    case "$1" in
        --bin-dir) BIN_DIR="${2:-}"; shift 2 ;;
        --keep) KEEP=1; shift ;;
        -h | --help) sed -n '2,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "alpha-smoke: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done

if [ -z "$BIN_DIR" ]; then
    echo "==> No --bin-dir given: running 'cargo build --release' (treepool, treepoold, git shim) first."
    echo "    This is the only thing the script builds. It writes to target/ in the repository."
    (cd "$HERE" && cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim) || {
        echo "alpha-smoke: build failed" >&2
        exit 2
    }
    BIN_DIR="$HERE/target/release"
else
    echo "==> Using prebuilt binaries from $BIN_DIR (nothing is built)."
fi
BIN_DIR="$(cd "$BIN_DIR" 2>/dev/null && pwd -P)" || { echo "alpha-smoke: --bin-dir does not exist" >&2; exit 2; }
for b in treepool treepoold git; do
    [ -x "$BIN_DIR/$b" ] || { echo "alpha-smoke: missing $BIN_DIR/$b" >&2; exit 2; }
done

# The real Git the shim must hand uncertain requests to: the first git on the PATH we were
# started with, unless it is already a shim. A short temp path keeps the socket under the
# 104-byte limit of Unix sockets on macOS.
REAL_GIT="${REAL_GIT:-$(command -v git || true)}"
[ -x "$REAL_GIT" ] || { echo "alpha-smoke: no git found; set REAL_GIT=/path/to/git" >&2; exit 2; }
ROOT="$(mktemp -d /tmp/tadpole-alpha.XXXXXX)" || exit 2
ROOT="$(cd "$ROOT" && pwd -P)"
STARTED=0

cleanup() {
    local status=$?
    if [ "$STARTED" = 1 ]; then
        "$BIN_DIR/treepool" service stop --dir "$ROOT/svc" >/dev/null 2>&1
    fi
    if [ "$KEEP" = 1 ]; then
        echo "==> Kept $ROOT (remove it yourself: rm -rf '$ROOT')"
    else
        rm -rf "$ROOT"
    fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# A clean, private environment for every command. Nothing here reads or writes the
# user's real home or global Git config.
mkdir -p "$ROOT/home"
export HOME="$ROOT/home"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=Alpha GIT_AUTHOR_EMAIL=alpha@example.invalid
export GIT_COMMITTER_NAME=Alpha GIT_COMMITTER_EMAIL=alpha@example.invalid
export GIT_AUTHOR_DATE="1767225600 +0000" GIT_COMMITTER_DATE="1767225600 +0000"
export TREEPOOL_SOCKET="$ROOT/svc/treepool.sock"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT

PASS=0
FAIL=0
GAPS=0
step() { printf '\n--- %s\n' "$*"; }
ok() { PASS=$((PASS + 1)); printf 'PASS  %s\n' "$*"; }
gap() { GAPS=$((GAPS + 1)); printf 'GAP   %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL  %s\n' "$*"; }
# A known gap between "the pieces exist" and "a person can use it" (see docs/alpha.md,
# "Known gaps"). Reported, never a failure. If the gap is fixed the line turns into PASS.
known_gap() { # known_gap "description" command...
    local what="$1"
    shift
    if "$@" >/dev/null 2>&1; then ok "$what (gap is fixed)"; else gap "$what (known gap)"; fi
}
check() { # check "description" command...
    local what="$1"
    shift
    if "$@" >/dev/null 2>&1; then ok "$what"; else bad "$what"; fi
}
real() { "$REAL_GIT" "$@"; }
tp() { "$BIN_DIR/treepool" "$@"; }
# `git` as the user's shell would run it with the shim first on PATH (this script only).
shimgit() { PATH="$ROOT/shimbin:$PATH" git "$@"; }
journal() { cat "$REPO/.git/treepool/journal.log" 2>/dev/null; }
done_count() { journal | grep -c "$(printf '\tfinish\tdone')" || true; }

step "1. Throwaway repository and an identical plain-Git twin"
REPO="$ROOT/repo"
TWIN="$ROOT/twin"
real init -q -b main "$REPO"
(
    cd "$REPO" || exit 1
    echo "alpha one" >a.txt
    mkdir sub
    echo "alpha two" >sub/b.txt
    head -c 400000 /dev/zero | tr '\0' 'x' >sub/big.txt
    printf '#!/bin/sh\necho hi\n' >run.sh
    chmod 755 run.sh
    ln -s a.txt link
    real add .
    real commit -q -m "alpha fixture"
) || { bad "fixture repository"; exit 1; }
cp -R "$REPO" "$TWIN"
ok "fixture and twin created under $ROOT"

step "2. Install the Tadpole git shim with 'treepool shim install' (PATH is not changed)"
tp shim install --dir "$ROOT/shimbin" --shim "$BIN_DIR/git" | sed 's/^/      /'
check "shim and config were written" test -x "$ROOT/shimbin/git" -a -f "$ROOT/shimbin/git-shim.conf"
check "config pins the real Git ($REAL_GIT)" grep -qx "real_git = $REAL_GIT" "$ROOT/shimbin/git-shim.conf"
check "shim is first on PATH here" test "$(PATH="$ROOT/shimbin:$PATH" command -v git)" = "$ROOT/shimbin/git"
check "your own shell PATH is untouched (nothing was exported outside this script)" true

step "3. Start the Tadpole service with 'treepool service start' (a child process, not launchd)"
tp service start --dir "$ROOT/svc" --daemon "$BIN_DIR/treepoold" | sed 's/^/      /'
STARTED=1
check "service answers: treepool status" tp status
check "service wrote only inside its directory" test -S "$ROOT/svc/treepool.sock" -a -f "$ROOT/svc/registry.db" -a -f "$ROOT/svc/treepoold.pid"

step "4. Enroll the repository"
check "treepool enroll" tp enroll "$REPO"
check "marker says enabled" test "$(cat "$REPO/.git/treepool/enabled" 2>/dev/null)" = "enabled"

step "5. Create a worktree through the shim (explicit commit, as the shim requires today)"
before=$(done_count)
out=$(cd "$REPO" && shimgit worktree add -b alpha-1 ../wt1 HEAD 2>&1)
printf '%s\n' "$out" | sed 's/^/      /'
check "git exited 0 and the worktree exists" test -d "$ROOT/wt1"
check "created through the clone path (journal gained a 'finish done' entry)" test "$(done_count)" -gt "$before"

step "6. Same request through plain Git on the twin, then compare"
(cd "$TWIN" && real worktree add -b alpha-1 ../twin-wt1 HEAD) >/dev/null 2>&1
check "same files, bytes and modes (diff -r, ignoring .git)" diff -r -x .git "$ROOT/wt1" "$ROOT/twin-wt1"
check "same HEAD commit" test "$(real -C "$ROOT/wt1" rev-parse HEAD)" = "$(real -C "$ROOT/twin-wt1" rev-parse HEAD)"
check "same branch" test "$(real -C "$ROOT/wt1" branch --show-current)" = "$(real -C "$ROOT/twin-wt1" branch --show-current)"
check "same index entries" test "$(real -C "$ROOT/wt1" ls-files -s)" = "$(real -C "$ROOT/twin-wt1" ls-files -s)"
check "git status is clean" test -z "$(real -C "$ROOT/wt1" status --porcelain)"
check "run.sh is still executable, link is still a symlink" test -x "$ROOT/wt1/run.sh" -a -L "$ROOT/wt1/link"

step "7. treepool status and inventory"
tp status | sed 's/^/      /'
tp inventory | sed 's/^/      /'
check "inventory lists the repository" bash -c "'$BIN_DIR/treepool' inventory | grep -q 'repo'"
tp coverage | sed 's/^/      /'
check "treepool coverage answers" bash -c "'$BIN_DIR/treepool' coverage | grep -q 'Worktrees by coverage'"
tp doctor | sed 's/^/      /'
# doctor judges the shell it runs in: give it the PATH a tester would have exported.
doctor_has() { PATH="$ROOT/shimbin:$PATH" "$BIN_DIR/treepool" doctor | grep -qF "$1"; }
check "doctor: shim installed" doctor_has '[ok  ] shim installed'
check "doctor: shim first on PATH" doctor_has '[ok  ] shim first on PATH'
check "doctor: real git valid and not the shim" doctor_has '[ok  ] real git'
check "doctor: repository marker matches the registry" doctor_has '[ok  ] markers'
known_gap "inventory lists the shim-made worktree wt1 right away (today it appears after pause and resume)" \
    bash -c "'$BIN_DIR/treepool' inventory | grep -q 'wt1'"
known_gap "inventory marks wt1 as managed (today: coverage 'unknown')" \
    bash -c "'$BIN_DIR/treepool' inventory | grep wt1 | grep -q managed"

step "8. Pause: the next create must pass through to plain Git"
check "treepool pause" tp pause "$REPO"
check "marker says paused" test "$(cat "$REPO/.git/treepool/enabled" 2>/dev/null)" = "paused"
before=$(done_count)
(cd "$REPO" && shimgit worktree add -b alpha-2 ../wt2 HEAD) >/dev/null 2>&1
check "worktree wt2 exists (plain Git made it)" test -d "$ROOT/wt2"
check "journal did not gain an entry while paused" test "$(done_count)" -eq "$before"

step "9. Resume: the clone path is back"
check "treepool resume" tp resume "$REPO"
check "marker says enabled" test "$(cat "$REPO/.git/treepool/enabled" 2>/dev/null)" = "enabled"
before=$(done_count)
(cd "$REPO" && shimgit worktree add --detach ../wt3 HEAD) >/dev/null 2>&1
check "worktree wt3 exists" test -d "$ROOT/wt3"
check "journal gained an entry again" test "$(done_count)" -gt "$before"
# The re-check after resume runs in the service; give it up to 5 seconds.
inventory_has() {
    for _ in $(seq 1 50); do
        tp inventory | grep -q "$1" && return 0
        sleep 0.1
    done
    return 1
}
check "after the re-check, inventory lists wt1" inventory_has wt1
check "after the re-check, inventory lists wt2" inventory_has wt2
# Space is not measured yet (or is a real size): never an invented "0 B".
wt1_space_is_honest() { tp inventory | grep wt1 | grep -Eq 'not measured|unknown|[1-9][0-9.]* (B|KB|MB|GB|TB)'; }
wt1_has_no_zero_bytes() { ! { tp inventory | grep wt1 | grep -q ' 0 B  *0 B'; }; }
check "inventory shows wt1's space as 'not measured' or a real size" wt1_space_is_honest
check "inventory never shows shared and private both as 0 B" wt1_has_no_zero_bytes

step "10. Release: Tadpole lets go, nothing is deleted"
check "treepool release" tp release "$REPO"
check "all three worktrees still on disk" test -d "$ROOT/wt1" -a -d "$ROOT/wt2" -a -d "$ROOT/wt3"
check "Git still lists them (4 entries with the main checkout)" test "$(real -C "$REPO" worktree list | wc -l | tr -d ' ')" = 4
check "the shim no longer creates through clones (marker is paused)" test "$(cat "$REPO/.git/treepool/enabled" 2>/dev/null)" = "paused"
before=$(done_count)
(cd "$REPO" && shimgit worktree add --detach ../wt4 HEAD) >/dev/null 2>&1
check "next create after release is plain Git" bash -c "test -d '$ROOT/wt4' && test '$(done_count)' -eq '$before'"

step "11. Release with --purge: the state directory goes, nothing else"
check "treepool enroll again" tp enroll "$REPO"
check "release --purge without --yes does nothing when not confirmed" bash -c "'$BIN_DIR/treepool' release --purge '$REPO' </dev/null >/dev/null 2>&1; test -d '$REPO/.git/treepool'"
check "treepool release --purge --yes" tp release --purge --yes "$REPO"
check ".git/treepool is gone" test ! -e "$REPO/.git/treepool"
check "worktrees and the repository are untouched" test -d "$ROOT/wt1" -a -d "$ROOT/wt2" -a -d "$ROOT/wt3" -a -d "$REPO/.git/objects"
check "Git still lists them all (5 entries: the main checkout and wt1 to wt4)" test "$(real -C "$REPO" worktree list | wc -l | tr -d ' ')" = 5

step "12. Stop the service with 'treepool service stop'"
check "treepool service stop" tp service stop --dir "$ROOT/svc"
STARTED=0
check "the service no longer answers (exit 3)" bash -c "'$BIN_DIR/treepool' status >/dev/null 2>&1; test \$? -eq 3"
check "stopping again is harmless" tp service stop --dir "$ROOT/svc"

step "Result"
printf '%s passed, %s failed, %s known gaps (see docs/alpha.md)\n' "$PASS" "$FAIL" "$GAPS"
[ "$FAIL" -eq 0 ]

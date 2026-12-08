#!/usr/bin/env bash
# Tadpole alpha, one command: build, install the shim in a throwaway directory, start the
# service on a temp socket, and print exactly what to export and what to try.
#
#   scripts/alpha-up.sh                 build release binaries, then set everything up
#   scripts/alpha-up.sh --bin-dir DIR   use treepool, treepoold and git (the shim) from DIR
#   scripts/alpha-up.sh --down DIR      stop the service started with that directory and
#                                       delete the directory (the same line the script prints)
#
# What it does: builds (unless --bin-dir), makes one short temp directory (/tmp/tadpole-up.XXXXXX),
# runs `treepool shim install --dir <tmp>/shimbin`, runs `treepool service start --dir <tmp>/svc`
# (treepoold as a plain child process of the service command, never launchd, never at login),
# and prints the lines to run in YOUR terminal.
#
# What it never does: install anything, touch your PATH, shell profile, home directory or Git
# config, register a launchd job or login item, enroll any repository, or create worktrees. The
# service keeps running after the script ends (that is the point); `--down` ends it.
#
# Exit status: 0 set up, 2 usage or setup error.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
BIN_DIR=""
DOWN=""
while [ $# -gt 0 ]; do
    case "$1" in
        --bin-dir) BIN_DIR="${2:-}"; shift 2 ;;
        --down) DOWN="${2:-}"; shift 2 ;;
        -h | --help) sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "alpha-up: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done

if [ -n "$DOWN" ]; then
    # Only ever remove a directory this script made: its name and its files say so.
    case "$DOWN" in
        /tmp/tadpole-up.* | /private/tmp/tadpole-up.*) ;;
        *) echo "alpha-up: --down only takes a /tmp/tadpole-up.* directory made by this script" >&2; exit 2 ;;
    esac
    [ -f "$DOWN/$SAFE_TMP_MARKER" ] || { echo "alpha-up: $DOWN was not made by this script (no $SAFE_TMP_MARKER); remove it yourself if you are sure" >&2; exit 2; }
    [ -d "$DOWN/svc" ] || { echo "alpha-up: $DOWN is not an alpha-up directory (no svc/)" >&2; exit 2; }
    TP="$(cat "$DOWN/bindir" 2>/dev/null)/treepool"
    [ -x "$TP" ] || { echo "alpha-up: cannot find the treepool this directory was set up with" >&2; exit 2; }
    "$TP" service stop --dir "$DOWN/svc" || { echo "alpha-up: could not stop the service; not deleting $DOWN" >&2; exit 2; }
    safe_rm_rf "$DOWN" || exit 2
    echo "Removed $DOWN. Close the terminal you exported PATH in (or start a new one)."
    exit 0
fi

if [ -z "$BIN_DIR" ]; then
    echo "==> No --bin-dir given: running 'cargo build --release' (treepool, treepoold, git shim)."
    echo "    It writes only to target/ in the repository."
    (cd "$HERE" && cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim) || {
        echo "alpha-up: build failed" >&2
        exit 2
    }
    BIN_DIR="$HERE/target/release"
fi
BIN_DIR="$(cd "$BIN_DIR" 2>/dev/null && pwd -P)" || { echo "alpha-up: --bin-dir does not exist" >&2; exit 2; }
for b in treepool treepoold git; do
    [ -x "$BIN_DIR/$b" ] || { echo "alpha-up: missing $BIN_DIR/$b" >&2; exit 2; }
done

# A short directory name: Unix sockets cannot have paths much over 100 bytes.
ROOT="$(safe_tmp_dir tadpole-up /tmp)" || exit 2
echo "$BIN_DIR" >"$ROOT/bindir"
fail() {
    echo "alpha-up: $1" >&2
    "$BIN_DIR/treepool" service stop --dir "$ROOT/svc" >/dev/null 2>&1
    safe_rm_rf "$ROOT"
    exit 2
}

echo "==> Installing the shim into $ROOT/shimbin (a throwaway directory; PATH is not changed)"
"$BIN_DIR/treepool" shim install --dir "$ROOT/shimbin" --shim "$BIN_DIR/git" || fail "shim install failed"
echo
echo "==> Starting the service (a child process, not launchd) in $ROOT/svc"
"$BIN_DIR/treepool" service start --dir "$ROOT/svc" --daemon "$BIN_DIR/treepoold" || fail "service start failed"

cat <<EOF

================================================================================
Tadpole is set up. Nothing is enrolled yet and nothing outside $ROOT was touched.

In the terminal you want to try it in (this terminal only; never put these in a profile):

  export TREEPOOL_SOCKET='$ROOT/svc/treepool.sock'
  export PATH='$ROOT/shimbin':"\$PATH"
  alias treepool='$BIN_DIR/treepool'

Then, on a COPY of a repository (never start on one you care about):

  cp -R /path/to/some/repo '$ROOT/repo'
  treepool enroll '$ROOT/repo'
  cd '$ROOT/repo'
  git worktree add -b try-1 ../try-1 HEAD   # type HEAD: the form without it is not taken over yet
  treepool inventory
  treepool coverage
  treepool doctor                           # checks the shim, PATH, markers and the service
  '$BIN_DIR/treepool-demo' '$ROOT/repo' --worktrees 5   # measured savings (if built)

What works and what does not yet: docs/alpha.md ("Known gaps").

When you are done (stops the service and deletes $ROOT; your repositories are untouched):

  '$HERE/scripts/alpha-up.sh' --down '$ROOT'
================================================================================
EOF

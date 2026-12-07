#!/bin/bash
# One W-wide bare `git worktree add --no-checkout -b` burst on a fresh tiny repo, in a
# disposable directory under the system temp dir. Prints the stderr of any failing add;
# exits 1 if any add failed. Usage: burst-w.sh <width>
# Every write happens inside the directory this script creates: any failed allocation,
# init or cd stops the script before Git touches anything.
set -euo pipefail
W=${1:?usage: burst-w.sh <width>}
case "$W" in ''|*[!0-9]*|0) echo "width must be a positive integer" >&2; exit 2;; esac

PARENT=${TMPDIR:-/tmp}
case "$PARENT" in /*) ;; *) echo "TMPDIR must be an absolute path: '$PARENT'" >&2; exit 2;; esac
T=$(mktemp -d "$PARENT/burst-w.XXXXXX")
case "$T" in /?*) ;; *) echo "scratch directory is not an absolute path: '$T'" >&2; exit 2;; esac
[ -d "$T" ] || { echo "cannot create a scratch directory" >&2; exit 2; }
trap 'rm -rf "$T"' EXIT
# The scratch directory must be outside every git work tree: a TMPDIR that points
# into a checkout would make `git add .` below act on that checkout's parent repo.
if git -C "$T" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "refusing to run: $T is inside a git work tree this script did not create" >&2
  exit 2
fi

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
git init -q "$T/r"
cd "$T/r" || exit 2
[ "$(pwd -P)" = "$(cd "$T/r" && pwd -P)" ] || exit 2
git -c user.name=a -c user.email=a@a commit -q --allow-empty -m x
for i in 1 2 3; do echo "$i" > "f$i"; done
git add .
git -c user.name=a -c user.email=a@a commit -q -m y

for i in $(seq 0 $((W-1))); do
  ( set +e; git worktree add -q --no-checkout -b "b$i" "$T/w$i" HEAD 2>"$T/err$i"; echo $? > "$T/rc$i" ) &
done
wait
f=0
for i in $(seq 0 $((W-1))); do
  rc=$(cat "$T/rc$i")
  if [ "$rc" != 0 ]; then echo "b$i rc=$rc: $(cat "$T/err$i")"; f=1; fi
done
exit $f

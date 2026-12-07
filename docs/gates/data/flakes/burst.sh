#!/usr/bin/env bash
# One 10-wide plain `git worktree add -b` burst on a fresh tiny repo, in a disposable
# directory under the system temp dir; prints stderr of any failure, exits 1 if any add
# failed. (The original measurements of flakes.md section 1 used this command.)
# Every write happens inside the directory this script creates: a failed allocation,
# init or cd stops it before Git touches anything, and it refuses a scratch directory
# that is inside a git work tree. See burst-w.sh for the width-parameterized form.
set -euo pipefail
PARENT=${TMPDIR:-/tmp}
case "$PARENT" in /*) ;; *) echo "TMPDIR must be an absolute path: '$PARENT'" >&2; exit 2;; esac
T=$(mktemp -d "$PARENT/burst.XXXXXX")
case "$T" in /?*) ;; *) echo "scratch directory is not an absolute path: '$T'" >&2; exit 2;; esac
[ -d "$T" ] || { echo "cannot create a scratch directory" >&2; exit 2; }
trap 'rm -rf "$T"' EXIT
if git -C "$T" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "refusing to run: $T is inside a git work tree this script did not create" >&2
  exit 2
fi
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
git init -q "$T/r"
cd "$T/r" || exit 2
git -c user.name=a -c user.email=a@a commit -q --allow-empty -m x
for i in 1 2 3; do echo "$i" > "f$i"; done
git add .
git -c user.name=a -c user.email=a@a commit -q -m y
for i in $(seq 0 9); do ( set +e; git worktree add -q -b "b$i" "$T/w$i" HEAD 2>"$T/err$i"; echo $? > "$T/rc$i" ) & done
wait
fails=0
for i in $(seq 0 9); do rc=$(cat "$T/rc$i"); if [ "$rc" != 0 ]; then echo "b$i rc=$rc: $(cat "$T/err$i")"; fails=1; fi; done
exit $fails

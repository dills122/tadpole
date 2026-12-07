#!/bin/bash
# E26 probe: where does Git resolve a relative core.hooksPath for `git worktree add`?
# Run with the scratch dir as $1 (must be an empty, fresh directory).
set -eu
# Scratch-directory guard: nothing is written until it passes (must be an empty directory
# outside every git work tree).
[ "$#" -ge 1 ] && [ -n "$1" ] || { echo "usage: $0 <empty-scratch-dir>" >&2; exit 2; }
[ -d "$1" ] || { echo "not a directory: '$1'" >&2; exit 2; }
T=$(cd "$1" && pwd -P)
case "$T" in /?*) ;; *) echo "unusable scratch dir: '$T'" >&2; exit 2;; esac
[ -z "$(ls -A "$T")" ] || { echo "scratch dir must be empty: $T" >&2; exit 2; }
if git -C "$T" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "refusing: $T is inside a git work tree" >&2; exit 2
fi
export HOME=$T/home GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=T GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=T GIT_COMMITTER_EMAIL=t@example.invalid
G=/usr/bin/git
mkdir -p "$HOME" "$T/marks"
R=$T/repo
mkdir "$R"; cd "$R"
$G init -q -b main; echo a > README; mkdir -p sub/deep; echo b > sub/deep/f; $G add -A; $G commit -qm base
set +e  # strict only while setting up: the probes below record exit codes of commands that may fail
HOOK='#!/bin/sh
echo "cwd=$PWD" >> "'$T'/marks/$MARK"
'
# generated, ignored hooks dir (husky v9 style) in the main worktree only
mkdir -p .husky/_; printf '%s' "$HOOK" > .husky/_/post-checkout; chmod +x .husky/_/post-checkout
echo '*' > .husky/_/.gitignore
$G config core.hooksPath .husky/_
run(){ # label cwd args...
  local label=$1 cwd=$2; shift 2
  ( cd "$cwd" && MARK=$label $G worktree add -q --detach "$@" >/dev/null 2>"$T/err-$label"; echo "$label exit=$?" )
  if [ -f "$T/marks/$label" ]; then echo "  RAN: $(cat "$T/marks/$label")"; else echo "  not run"; fi
}
run main-top      "$R" "$T/w-main-top"
run main-subdir   "$R/sub/deep" "$T/w-main-subdir"
run no-checkout   "$R" "$T/w-nc" --no-checkout
run from-linked   "$T/w-main-top" "$T/w-from-linked"
# -C from an unrelated cwd
( cd "$T" && MARK=dashC $G -C "$R" worktree add -q --detach "$T/w-dashC" >/dev/null 2>&1; echo "dashC exit=$?" )
if [ -f "$T/marks/dashC" ]; then echo "  RAN: $(cat "$T/marks/dashC")"; else echo "  not run"; fi
# linked worktree that has its own generated dir
mkdir -p "$T/w-from-linked/.husky/_"; cp "$R/.husky/_/post-checkout" "$T/w-from-linked/.husky/_/"
run linked-with-own "$T/w-from-linked" "$T/w-own"
# bare-ish: GIT_DIR from inside the main .git (no worktree top)
( cd "$R/.git" && MARK=ingitdir $G worktree add -q --detach "$T/w-ingitdir" >/dev/null 2>"$T/err-ingitdir"; echo "ingitdir exit=$?" );
if [ -f "$T/marks/ingitdir" ]; then echo "  RAN: $(cat "$T/marks/ingitdir")"; else echo "  not run: $(head -c 200 "$T/err-ingitdir")"; fi
# invoker lacks the hook dir, target commit tracks the hook
mv "$R/.husky" "$T/husky-saved"
$G config core.hooksPath tracked-hooks
mkdir -p tracked-hooks; printf '%s' "$HOOK" > tracked-hooks/post-checkout; chmod +x tracked-hooks/post-checkout
$G add tracked-hooks; $G commit -qm hooks
rm tracked-hooks/post-checkout
run tracked-deleted-in-invoker "$R" "$T/w-tracked-del"
# hook present but not executable in the invoker
printf '%s' "$HOOK" > tracked-hooks/post-checkout; chmod 644 tracked-hooks/post-checkout
run noexec "$R" "$T/w-noexec"
chmod 755 tracked-hooks/post-checkout
run exec-in-invoker "$R" "$T/w-exec"
# dir does not exist at all
$G config core.hooksPath no-such-dir
run missing-dir "$R" "$T/w-missing"
# dotdot path
mkdir -p "$T/outside"; printf '%s' "$HOOK" > "$T/outside/post-checkout"; chmod 755 "$T/outside/post-checkout"
$G config core.hooksPath ../outside
run dotdot "$R" "$T/w-dotdot"
run dotdot-subdir "$R/sub" "$T/w-dotdot-sub"

#!/bin/bash
# E20: does plain Git's `git worktree add` overwrite a file an early writer
# saved, or reset an index an early client staged, between registration and
# fill? Synthetic repo in a disposable directory. Usage: script <scratch-dir>
set -eu
# Scratch-directory guard: nothing is deleted or written until it passes. The old `rm -rf "$1"`
# deleted whatever the caller named; now only a directory that is absent, empty, or marked as
# made by this script is replaced, and never one inside a git work tree.
[ "$#" -ge 1 ] && [ -n "$1" ] || { echo "usage: $0 <scratch-dir>" >&2; exit 2; }
case "$(basename -- "$1")" in .|..|/) echo "unusable scratch dir: '$1'" >&2; exit 2;; esac
PARENT=$(cd "$(dirname -- "$1")" 2>/dev/null && pwd -P) || { echo "parent of '$1' does not exist" >&2; exit 2; }
case "$PARENT" in /?*) ;; *) echo "unusable parent: '$PARENT'" >&2; exit 2;; esac
SCRATCH="$PARENT/$(basename -- "$1")"
if git -C "$PARENT" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "refusing: $PARENT is inside a git work tree" >&2; exit 2
fi
[ ! -L "$SCRATCH" ] || { echo "refusing: $SCRATCH is a symlink" >&2; exit 2; }
if [ -e "$SCRATCH" ]; then
  [ -f "$SCRATCH/.e20-scratch" ] || [ -z "$(ls -A "$SCRATCH" 2>/dev/null)" ] \
    || { echo "refusing: $SCRATCH exists, is not empty and was not made by this script" >&2; exit 2; }
  rm -rf "$SCRATCH"
fi
mkdir -p "$SCRATCH/home" "$SCRATCH/hooks"; : > "$SCRATCH/.e20-scratch"
export HOME="$SCRATCH/home" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_NOSYSTEM=1 LC_ALL=C
export GIT_AUTHOR_NAME=T GIT_AUTHOR_EMAIL=t@e.invalid GIT_COMMITTER_NAME=T GIT_COMMITTER_EMAIL=t@e.invalid
GIT=/usr/bin/git
$GIT --version
$GIT init -q -b main "$SCRATCH/main"; cd "$SCRATCH/main"
mkdir -p src; echo committed-a > src/a.txt; echo committed-b > src/b.txt; echo committed-readme > README
echo "src/a.txt filter=e20" > .gitattributes
$GIT add -A; $GIT commit -q -m first
set +e  # strict only while setting up: the runs below record the exit codes of commands that may fail
# The hook fires inside `git worktree add` after the worktree is registered
# and before its files are written. It acts once, the first time HEAD of the
# new worktree is written, and records what it did.
cat > "$SCRATCH/hooks/reference-transaction" <<'HOOK'
#!/bin/bash
[ "$1" = "committed" ] || exit 0
[ -n "${E20_WT:-}" ] || exit 0
[ -e "$E20_WT/.git" ] || exit 0
[ "$E20_MODE" = midfill ] && exit 0
[ -e "$E20_FLAG" ] && exit 0
touch "$E20_FLAG"
echo "hook fired: worktree dir exists, .git present" >> "$E20_LOG"
case "$E20_MODE" in
  editor)  mkdir -p "$E20_WT/src"; echo EARLY-EDITOR-SAVE > "$E20_WT/src/a.txt" ;;
  staged)  mkdir -p "$E20_WT/src"; echo EARLY-STAGED > "$E20_WT/src/a.txt"
           $GIT_BIN --git-dir="$E20_GITDIR" --work-tree="$E20_WT" add src/a.txt >>"$E20_LOG" 2>&1; echo "stage exit $?" >> "$E20_LOG" ;;
esac
HOOK
chmod +x "$SCRATCH/hooks/reference-transaction"
$GIT config core.hooksPath "$SCRATCH/hooks"
# Mid-fill injection: a smudge filter on src/a.txt runs while Git is writing
# the tree; in mode midfill it saves src/b.txt (not yet written) as an editor would.
cat > "$SCRATCH/hooks/smudge.sh" <<'SM'
#!/bin/bash
cat
if [ "${E20_MODE:-}" = midfill ] && [ ! -e "$E20_FLAG" ]; then
  touch "$E20_FLAG"; echo "smudge fired mid-fill" >> "$E20_LOG"
  if [ -f "$E20_WT/src/b.txt" ]; then echo EARLY-EDITOR-SAVE > "$E20_WT/src/b.txt"; echo "b.txt existed (written by Git) and was replaced by the writer" >> "$E20_LOG"
  else echo EARLY-EDITOR-SAVE > "$E20_WT/src/b.txt"; echo "b.txt did not exist yet; writer created it" >> "$E20_LOG"; fi
fi
SM
chmod +x "$SCRATCH/hooks/smudge.sh"
$GIT config filter.e20.smudge "$SCRATCH/hooks/smudge.sh"
$GIT config filter.e20.required false
run() {  # mode, extra args
  local mode="$1"; shift
  local wt="$SCRATCH/wt-$mode"
  export E20_WT="$wt" E20_MODE="$mode" E20_FLAG="$SCRATCH/flag-$mode" E20_LOG="$SCRATCH/log-$mode" GIT_BIN=$GIT
  rm -f "$E20_FLAG" "$E20_LOG"; : > "$E20_LOG"
  echo "== mode=$mode: git worktree add $* "
  $GIT worktree add -q --detach "$@" "$wt" HEAD 2>&1 | sed 's/^/   add: /'
  echo "   add exit: ${PIPESTATUS[0]}"
  sed 's/^/   /' "$E20_LOG"
  if [ -e "$wt/.git" ]; then
    export E20_GITDIR="$($GIT -C "$wt" rev-parse --git-dir)"
    echo "   src/a.txt: $(cat "$wt/src/a.txt" 2>&1)"; echo "   src/b.txt: $(cat "$wt/src/b.txt" 2>&1)"
    echo "   ls-files -s:"; $GIT -C "$wt" ls-files -s | sed 's/^/     /'
    echo "   status --porcelain:"; $GIT -C "$wt" status --porcelain | sed 's/^/     /'
  else echo "   worktree not created"; fi
}
# E20_GITDIR must be known before the hook runs: the admin dir of a new
# worktree is $common/worktrees/<basename>.
for m in editor staged midfill; do
  export E20_GITDIR="$SCRATCH/main/.git/worktrees/wt-$m"
  run "$m"
done

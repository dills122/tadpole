#!/bin/bash
# dogfood-prep-1 step 3: shim vs plain-Git twin on a DISPOSABLE copy of the live repository.
# Everything lives under $R. The live repo is only read (clone --local hard-links objects, never writes the source).
set -u
SRC=/Users/dsteele/repos/treepool
TB=/Users/dsteele/.tadpole
R=${R:-/tmp/dfp/w}
OUT=${OUT:-/tmp/dfp/out}
rm -rf "$R" "$OUT"; mkdir -p "$R/home" "$OUT"
cp /Users/dsteele/.gitconfig "$R/home/.gitconfig"          # read-only copy: autocrlf etc. as in real life
export HOME="$R/home" GIT_TERMINAL_PROMPT=0 GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
BASEPATH="$PATH"                                           # no shim dir in it
PATH_A="$BASEPATH"
PATH_B="$TB/shimbin:$BASEPATH"
export TREEPOOL_SOCKET="$R/svc/treepool.sock"
TP="$TB/bin/treepool"
mkdir -p "$R/svc"

echo "== service (isolated dir)"; "$TP" service start --dir "$R/svc" 2>&1 | tee "$OUT/svc-start.txt"

# bare "origin" so a remote-tracking ref exists and nothing can reach GitHub or the live repo
/usr/bin/git clone --bare --local "$SRC" "$R/origin.git" >/dev/null 2>&1

mk() { # $1 = name: copy of the live repo, extensions.worktreeConfig, origin remote + tracking refs, 8 linked worktrees (plain Git)
  local d="$R/$1"; mkdir -p "$d"
  PATH="$PATH_A" git clone --local "$SRC" "$d/repo" >/dev/null 2>&1 || { echo "clone failed"; exit 9; }
  cd "$d/repo" || exit 9
  PATH="$PATH_A" git remote remove origin
  PATH="$PATH_A" git remote add origin "$R/origin.git"
  PATH="$PATH_A" git fetch -q origin
  PATH="$PATH_A" git config extensions.worktreeConfig true
  mkdir -p "$d/old"
  local i=0
  for b in $(PATH="$PATH_A" git for-each-ref --format='%(refname:short)' 'refs/remotes/origin/ao/*' | head -6); do
    i=$((i+1)); PATH="$PATH_A" git worktree add -q -b "old$i" "$d/old/w$i" "$b" >/dev/null 2>&1
  done
  PATH="$PATH_A" git worktree add -q --detach "$d/old/det1" origin/main >/dev/null 2>&1
  PATH="$PATH_A" git worktree add -q --detach "$d/old/det2" HEAD >/dev/null 2>&1
}
mk A; mk B

echo "== enroll B only"
( cd "$R/B/repo" && PATH="$PATH_B" "$TP" enroll "$R/B/repo" 2>&1 ) | tee "$OUT/enroll.txt"
sleep 2

norm() { sed -e "s#$R/A#<R>#g" -e "s#$R/B#<R>#g" -e "s#$R#<ROOT>#g"; }

# run a step in one arm, store stdout/stderr/rc
run() { # arm label args...
  local arm="$1" label="$2"; shift 2
  local P="$PATH_A" X=""
  [ "$arm" = B ] && { P="$PATH_B"; X=1; }
  ( cd "$R/$arm/repo" && PATH="$P" TREEPOOL_GIT_SHIM_EXPLAIN="$X" git "$@" >"$OUT/$label.$arm.out" 2>"$OUT/$label.$arm.err"; echo $? >"$OUT/$label.$arm.rc" )
}
# state of arm after a step, for one new worktree path (relative to $R/$arm) + branch
snap() { # arm label relpath branch
  local arm="$1" label="$2" rel="$3" br="$4" w="$R/$1/$3" f="$OUT/$2.$1.state"
  {
    echo "--- status";        git -C "$w" status --porcelain=v2 -b
    echo "--- HEAD";          git -C "$w" rev-parse HEAD; git -C "$w" symbolic-ref -q HEAD || echo detached
    echo "--- branch config"; git -C "$R/$arm/repo" config --get-regexp '^branch\.' | sort
    echo "--- wt config";     git -C "$w" config --worktree --list 2>&1 | sort
    echo "--- index (ls-files -s sha)"; git -C "$w" ls-files -s | shasum -a 256
    echo "--- diff-index/status clean?"; git -C "$w" diff-index --quiet HEAD -- && echo clean || echo dirty
    echo "--- worktree list"; git -C "$R/$arm/repo" worktree list --porcelain
    echo "--- HEAD reflog";   git -C "$w" reflog show HEAD --format='%gs'
    [ "$br" != - ] && { echo "--- branch reflog"; git -C "$w" reflog show "refs/heads/$br" --format='%gs'; }
    echo "--- admin dir files"; ls "$(git -C "$w" rev-parse --git-dir)" | sort
    echo "--- tree files sha"; (cd "$w" && git ls-files -z | xargs -0 shasum -a 256 2>/dev/null | shasum -a 256)
    echo "--- file modes"; (cd "$w" && git ls-files --stage | awk '{print $1}' | sort | uniq -c)
  } 2>&1 | norm >"$f"
}

PASS=0; DIFF=0
cmp_step() { # label
  local l="$1" d=0
  for k in out rc; do
    diff -q "$OUT/$l.A.$k" "$OUT/$l.B.$k" >/dev/null || { d=1; echo "DIFF $l $k"; }
  done
  # stderr: B has the explain line (kept apart); everything else must be equal
  norm <"$OUT/$l.A.err" >"$OUT/$l.A.err.n"; norm <"$OUT/$l.B.err" | grep -v '^treepool-shim:' >"$OUT/$l.B.err.n"
  norm <"$OUT/$l.B.err" | grep '^treepool-shim:' >"$OUT/$l.B.explain" || true
  diff -q "$OUT/$l.A.err.n" "$OUT/$l.B.err.n" >/dev/null || { d=1; echo "DIFF $l stderr"; }
  # also stdout compare after path normalisation
  norm <"$OUT/$l.A.out" >"$OUT/$l.A.out.n"; norm <"$OUT/$l.B.out" >"$OUT/$l.B.out.n"
  diff -q "$OUT/$l.A.out.n" "$OUT/$l.B.out.n" >/dev/null || { d=1; echo "DIFF $l stdout(norm)"; }
  [ -f "$OUT/$l.A.state" ] && { diff "$OUT/$l.A.state" "$OUT/$l.B.state" >"$OUT/$l.state.diff" || { d=1; echo "DIFF $l state"; }; }
  [ $d = 0 ] && PASS=$((PASS+1)) || DIFF=$((DIFF+1))
  echo "step $l: $([ $d = 0 ] && echo IDENTICAL || echo DIFFERENT)  explain: $(cat "$OUT/$l.B.explain" 2>/dev/null | head -1)"
}
form() { # label relpath branch args...  (args contain the token @W@ for the absolute worktree path)
  local l="$1" rel="$2" br="$3"; shift 3
  for arm in A B; do
    local args=(); for a in "$@"; do args+=("${a//@W@/$R/$arm/$rel}"); done
    run $arm "$l" "${args[@]}"
    [ -d "$R/$arm/$rel" ] && snap $arm "$l" "$rel" "$br"
  done
  cmp_step "$l"
}

echo "== forms"
form f1-orch-remote-ref   wt/ao-s1-root   ao/s1/root  worktree add -b ao/s1/root @W@ refs/remotes/origin/main
form f2-orch-short-remote wt/ao-s2-root   ao/s2/root  worktree add -b ao/s2/root @W@ origin/main
form f3-implicit-head-b   wt/f3           f3          worktree add -b f3 @W@
form f4-path-only         wt/f4           f4          worktree add @W@
form f5-detach            wt/f5           -           worktree add --detach @W@
form f6-detach-commit     wt/f6           -           worktree add --detach @W@ origin/main
form f7-b-commit-sha      wt/f7           f7          worktree add -b f7 @W@ HEAD
for arm in A B; do git -C "$R/$arm/repo" branch exist1 origin/main; done
form f9-existing-branch   wt/f9           exist1      worktree add @W@ exist1
# main repo state after all
for arm in A B; do
  { echo "--- main status"; git -C "$R/$arm/repo" status --porcelain=v2 -b
    echo "--- main worktree list"; git -C "$R/$arm/repo" worktree list --porcelain
    echo "--- main branch config"; git -C "$R/$arm/repo" config --get-regexp '^(branch|extensions|core\.repositoryformatversion|worktree)' | sort
    echo "--- refs"; git -C "$R/$arm/repo" for-each-ref | sed 's/^[0-9a-f]* //' | sort | shasum -a 256
    echo "--- fsck"; git -C "$R/$arm/repo" fsck --full 2>&1 | tail -3
    echo "--- stash/ORIG"; ls "$R/$arm/repo/.git" | sort | grep -v '^treepool$'
  } 2>&1 | norm > "$OUT/final.$arm.state"
done
diff "$OUT/final.A.state" "$OUT/final.B.state" > "$OUT/final.state.diff" && echo "final main state: IDENTICAL" || { echo "final main state: DIFFERENT"; DIFF=$((DIFF+1)); }

# unexplained (no EXPLAIN env) byte comparison of stderr, one more create each
for arm in A B; do P="$PATH_A"; [ $arm = B ] && P="$PATH_B"
  ( cd "$R/$arm/repo" && PATH="$P" git worktree add -b noexp "$R/$arm/wt/noexp" refs/remotes/origin/main >"$OUT/noexp.$arm.out" 2>"$OUT/noexp.$arm.err"; echo $? >"$OUT/noexp.$arm.rc" ); done
for k in out err rc; do norm <"$OUT/noexp.A.$k" >"$OUT/noexp.A.$k.n"; norm <"$OUT/noexp.B.$k" >"$OUT/noexp.B.$k.n"
  diff -q "$OUT/noexp.A.$k.n" "$OUT/noexp.B.$k.n" >/dev/null && echo "no-explain $k: IDENTICAL (byte)" || { echo "no-explain $k: DIFFERENT"; DIFF=$((DIFF+1)); }; done

echo "== spool (B)"; cat "$R/B/repo/.git/treepool/spool/events.jsonl" 2>&1 | sed "s#$R#<ROOT>#g" | tee "$OUT/spool.B.jsonl" | head -30
echo "== marker"; ls -la "$R/B/repo/.git/treepool/"; cat "$R/B/repo/.git/treepool/"*marker* 2>/dev/null | head
sleep 2
echo "== inventory (B)"; ( cd "$R/B/repo" && "$TP" inventory 2>&1 | sed "s#$R#<ROOT>#g" | tee "$OUT/inventory.B.txt" )
echo "== summary: identical steps=$PASS different=$DIFF"

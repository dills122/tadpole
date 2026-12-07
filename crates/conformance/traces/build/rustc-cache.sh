#!/bin/sh
# S6 shared compiler cache (backlog v2 item 1.12): a content-keyed RUSTC_WRAPPER
# written for the harness, because no installed compiler cache is available and
# nothing may be installed. It is shaped like sccache but is much smaller and is
# NOT a claim about sccache's behaviour.
#
# Cargo still drives every build in every worktree. This wrapper only decides,
# for one compiler invocation, whether to run rustc or to restore what an earlier
# identical invocation produced.
#
# Key (sha-256): `rustc -vV`, every argument with the output directory and the
# package root replaced by placeholders, Cargo.toml, Cargo.lock, and the path and
# contents of every .rs file under the package (outside ./target). A build that
# reads anything else (include_str! of a non-.rs file, an env var, a build
# script) is outside what this key covers; the S6 fixture has none of those.
#
# Entry: files/ (the compiler's new output files), stderr (cargo's JSON
# messages), SUMS (sha-256 of every file). An entry whose SUMS do not verify is
# deleted and the compiler runs again ("reject").
#
# Environment: TREEPOOL_S6_CACHE (directory, required), TREEPOOL_S6_RESTORE
# (`copy`, default, or `clone` for cp -c). Log: $TREEPOOL_S6_CACHE/stats.log, one
# line per compile: `hit|miss|reject|skip <key>`.
set -u
rustc="$1"
shift
case "$*" in *--print*) exec "$rustc" "$@" ;; esac
case "$*" in *--crate-name*) ;; *) exec "$rustc" "$@" ;; esac
case "$*" in *--emit*) ;; *) exec "$rustc" "$@" ;; esac

out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--out-dir" ]; then out="$a"; fi
  prev="$a"
done
[ -n "$out" ] || exec "$rustc" "$@"

cache="${TREEPOOL_S6_CACHE:?TREEPOOL_S6_CACHE is required}"
mode="${TREEPOOL_S6_RESTORE:-copy}"
root=$(pwd -P)
log="$cache/stats.log"
mkdir -p "$cache"

S6_O="$out"
S6_R="$root"
export S6_O S6_R
norm() { perl -pe 'BEGIN { $o = $ENV{S6_O}; $r = $ENV{S6_R} } s/\Q$o\E/\@OUT\@/g; s/\Q$r\E/\@ROOT\@/g'; }
denorm() { perl -pe 'BEGIN { $o = $ENV{S6_O}; $r = $ENV{S6_R} } s/\@OUT\@/$o/g; s/\@ROOT\@/$r/g'; }

key=$(
  {
    "$rustc" -vV
    printf '%s\n' "$@" | norm
    cat Cargo.toml Cargo.lock
    find . -path ./target -prune -o -type f -name '*.rs' -print | LC_ALL=C sort |
      while IFS= read -r f; do
        printf '%s\n' "$f"
        cat "$f"
      done
  } | shasum -a 256 | cut -d' ' -f1
)
dir="$cache/$key"

if [ -f "$dir/SUMS" ]; then
  if (cd "$dir/files" && shasum -a 256 -c ../SUMS >/dev/null 2>&1); then
    mkdir -p "$out"
    ok=1
    for f in "$dir"/files/*; do
      b=$(basename "$f")
      case "$b" in
        *.d) denorm <"$f" >"$out/$b" || ok=0 ;;
        *)
          if [ "$mode" = clone ]; then cp -c "$f" "$out/$b" || ok=0; else cp "$f" "$out/$b" || ok=0; fi
          ;;
      esac
    done
    if [ "$ok" = 1 ]; then
      denorm <"$dir/stderr" >&2
      echo "hit $key" >>"$log"
      exit 0
    fi
  fi
  echo "reject $key" >>"$log"
  rm -rf "$dir"
fi

tmpd="$cache/.tmp.$$"
rm -rf "$tmpd"
mkdir -p "$tmpd/files"
: >"$tmpd/stamp"
"$rustc" "$@" 2>"$tmpd/stderr.raw"
rc=$?
cat "$tmpd/stderr.raw" >&2
if [ "$rc" -ne 0 ]; then
  rm -rf "$tmpd"
  exit "$rc"
fi
flat=1
find "$out" -type f -newer "$tmpd/stamp" >"$tmpd/new.list"
while IFS= read -r f; do
  case "$f" in "$out"/*/*) flat=0 ;; esac
done <"$tmpd/new.list"
if [ "$flat" = 0 ] || [ ! -s "$tmpd/new.list" ]; then
  rm -rf "$tmpd"
  echo "skip $key" >>"$log"
  exit 0
fi
while IFS= read -r f; do
  b=$(basename "$f")
  case "$b" in
    *.d) norm <"$f" >"$tmpd/files/$b" ;;
    *) cp "$f" "$tmpd/files/$b" ;;
  esac
done <"$tmpd/new.list"
norm <"$tmpd/stderr.raw" >"$tmpd/stderr"
(cd "$tmpd/files" && shasum -a 256 -- *) >"$tmpd/SUMS"
rm -f "$tmpd/stamp" "$tmpd/stderr.raw" "$tmpd/new.list"
if ! mv "$tmpd" "$dir" 2>/dev/null; then rm -rf "$tmpd"; fi
echo "miss $key" >>"$log"
exit 0

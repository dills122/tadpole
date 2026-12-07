#!/bin/bash
# Privacy: the tool's and git's stderr are discarded (a failing git clone prints the private path it was
# given). Only the R-label and the exit status of each step are recorded in census-status.txt.
# This text was changed after review of PR #95; the run itself had no failing step (all exits 0, and the
# old census.err was empty and never committed).
# G1 line 5: eligibility coverage by the real engine, as-is on each original (read-only) and on a fresh
# disposable clone in an isolated image. Output: aggregates only, repo numbers and class labels.
set -u
ROOT=/Users/dsteele/.ao/data/worktrees/treepool/treepool-75
OUT=$ROOT/docs/gates/data/g1/coverage-extra
CENSUS=/tmp/g1-census-target/release/census
MAP=/tmp/g1work/repos-r10.tsv
mkdir -p "$OUT"
: > "$OUT/census-asis.jsonl"; : > "$OUT/census-clone.jsonl"; : > "$OUT/census-status.txt"
WORK=$(mktemp -d /tmp/g1-census-XXXXXX)
IMG=$WORK/census.sparseimage; MNT=$WORK/mnt; mkdir -p "$MNT"
ATTACHED=0
cleanup() { if [ "$ATTACHED" = 1 ]; then hdiutil detach "$MNT" >/dev/null 2>&1 || echo "detach refused: $MNT" >&2; fi; rm -rf "$WORK"; }
trap cleanup EXIT
hdiutil create -size 12g -type SPARSE -fs APFS -volname g1census "$IMG" >/dev/null && hdiutil attach "$IMG" -mountpoint "$MNT" -nobrowse -noverify >/dev/null && ATTACHED=1 || { echo "no isolated image" >&2; exit 1; }
touch "$MNT/.metadata_never_index"
while IFS=$'\t' read -r lab cls p; do
  [ -z "$lab" ] && continue
  echo "== $lab as-is" >&2
  "$CENSUS" repo --id "$lab" --class "$cls" --samples 10 "$p" >> "$OUT/census-asis.jsonl" 2>/dev/null; rc=$?
  echo "$lab as-is exit=$rc" >> "$OUT/census-status.txt"
  echo "== $lab clone" >&2
  C="$MNT/$lab"
  git clone --no-checkout --no-hardlinks --quiet "$p" "$C" >/dev/null 2>&1; rc=$?
  echo "$lab git-clone exit=$rc" >> "$OUT/census-status.txt"
  if [ "$rc" = 0 ]; then
    "$CENSUS" repo --id "$lab" --class "$cls" --samples 10 "$C" >> "$OUT/census-clone.jsonl" 2>/dev/null; rc=$?
    echo "$lab clone-census exit=$rc" >> "$OUT/census-status.txt"
  fi
  rm -rf "$C"
done < "$MAP"
echo "census done"

#!/usr/bin/env bash
# CORPUS-1: run the census over the manifest, one repository at a time.
#
#   scripts/corpus-run.sh [--only ID] [--set A|B] [--partial-rows] [--out DIR]
#
# For each selected manifest repository: scripts/corpus-fetch.sh makes a fresh
# isolated image with the pinned full clone, the engine census test runs inside
# it (eligibility, parity, tracked-file space), the read-only lockfile facts are
# taken, and the image is deleted. Everything runs under `nice -n 10`, one
# repository at a time. No timing is recorded or claimed. No install, no build.
#
# Stops at once, keeping the evidence, when the census exits 3 (a parity
# mismatch against plain Git).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT" || exit 1

if [ "${1:-}" = "--step" ]; then
  # Inside the image: lockfile facts, then the engine census.
  shift
  BIN=$1
  # A blobless row has no checkout, so there are no lockfiles to read.
  if [ "${TREEPOOL_CORPUS_ROW:-full}" = full ]; then
    python3 -I "$ROOT/docs/spikes/corpus/lockfacts.py" "$CORPUS_SRC" "$CORPUS_ID" >>"$CORPUS_OUT/lockfacts.jsonl" 2>/dev/null \
      || echo "lockfacts failed for $CORPUS_ID" >&2
  fi
  exec nice -n 10 "$BIN" --ignored --exact census_one --nocapture --test-threads=1
fi

ONLY=""; SET=""; PARTIAL_ROWS=0; OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY=$2; shift 2 ;;
    --set) SET=$2; shift 2 ;;
    --partial-rows) PARTIAL_ROWS=1; shift ;;
    --out) OUT=$2; shift 2 ;;
    *) echo "unknown option $1" >&2; exit 64 ;;
  esac
done
OUT_ARGS=(); [ -n "$OUT" ] && OUT_ARGS=(--out "$OUT")

BIN=$(CARGO_BUILD_JOBS=2 nice -n 15 cargo test -p treepool-conformance --test corpus_census --no-run --message-format=json 2>/dev/null \
  | python3 -I -c "
import json, sys
for l in sys.stdin:
    try: d = json.loads(l)
    except Exception: continue
    if d.get('reason') == 'compiler-artifact' and d.get('executable') and d['target']['name'] == 'corpus_census':
        print(d['executable'])")
[ -x "$BIN" ] || { echo "corpus-run: cannot build the census test" >&2; exit 1; }

if [ "$PARTIAL_ROWS" = 1 ]; then
  LIST=$(python3 -I -c "import json; print(*json.load(open('docs/spikes/corpus/manifest.json'))['partial_rows'], sep='\n')")
  PARTIAL_FLAG=(--partial)
else
  LIST=$(python3 -I -c "
import json
for r in json.load(open('docs/spikes/corpus/manifest.json'))['repos']:
    if r['status'] == 'selected': print(r['set'], r['id'])" | awk -v s="$SET" 's == "" || $1 == s {print $2}')
  PARTIAL_FLAG=()
fi

FAILED=0
for ID in $LIST; do
  [ -n "$ONLY" ] && [ "$ID" != "$ONLY" ] && continue
  echo "=== $ID"
  # ${arr[@]+...}: an empty array is an unbound variable under `set -u` in bash 3.2.
  "$ROOT/scripts/corpus-fetch.sh" ${PARTIAL_FLAG[@]+"${PARTIAL_FLAG[@]}"} ${OUT_ARGS[@]+"${OUT_ARGS[@]}"} "$ID" -- "$ROOT/scripts/corpus-run.sh" --step "$BIN"
  rc=$?
  if [ $rc -eq 3 ]; then
    echo "*** PARITY MISMATCH on $ID: stopped, evidence kept in the output directory ***" >&2
    exit 3
  elif [ $rc -ne 0 ]; then
    echo "--- $ID exited $rc (recorded, continuing)" >&2
    FAILED=$((FAILED + 1))
  fi
done
echo "done: $FAILED repositories did not finish"

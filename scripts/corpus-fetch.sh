#!/usr/bin/env bash
# CORPUS-1: fetch ONE manifest repository into a fresh isolated APFS image, run a
# command against it, then detach and delete the image.
#
#   scripts/corpus-fetch.sh [--partial] [--manifest FILE] [--out DIR] <id> [-- command ...]
#
# * Read-only `git clone` over HTTPS of a public repository. Nothing is pushed.
#   No token, credential helper, global or system Git config is used.
# * Full history by default (real worktree tests need it). `--partial` makes a
#   blobless clone (--filter=blob:none, no checkout) for the partial-clone row.
# * One image per repository, created with hdiutil without privileges, deleted
#   afterwards even on failure. No install or build is ever run.
# * Guards: skips and records a repository over the manifest's size limit
#   (500 MiB) and when the host volume has less than 3x the repository's size
#   free. Skips are written to <out>/fetch.jsonl.
# * The command runs with CORPUS_SRC (the pinned clone inside the image),
#   CORPUS_ID, CORPUS_SET, CORPUS_SHA, CORPUS_OUT and the TREEPOOL_CORPUS_*
#   variables of crates/conformance/tests/corpus_census.rs set. Without a
#   command the script only fetches and verifies the pin.
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
MANIFEST="$ROOT/docs/spikes/corpus/manifest.json"
OUT="$ROOT/docs/spikes/corpus/data"
PARTIAL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --partial) PARTIAL=1; shift ;;
    --manifest) MANIFEST=$2; shift 2 ;;
    --out) OUT=$2; shift 2 ;;
    --) break ;;
    -*) echo "corpus-fetch: unknown option $1" >&2; exit 64 ;;
    *) break ;;
  esac
done
[ $# -ge 1 ] || { echo "usage: corpus-fetch.sh [--partial] <id> [-- command ...]" >&2; exit 64; }
ID=$1; shift
[ "${1:-}" = "--" ] && shift
mkdir -p "$OUT"

# One manifest entry: url, sha, set, size_kib, status, limit_kib. Only a plain
# identifier is accepted, so nothing from the manifest reaches a shell as code.
FIELDS=$(python3 -I - "$MANIFEST" "$ID" <<'P'
import json, re, sys
m = json.load(open(sys.argv[1]))
r = next((r for r in m["repos"] if r["id"] == sys.argv[2]), None)
if r is None:
    sys.exit(2)
for k in ("url", "sha", "set", "api_size_kib", "status"):
    v = str(r.get(k) or "-")
    if not re.fullmatch(r"[A-Za-z0-9_./:@%+=,-]+", v):
        sys.exit(3)
    print(v)
print(m["max_clone_kib"])
P
) || { echo "corpus-fetch: '$ID' is not in the manifest or has an unsafe field" >&2; exit 2; }
{ read -r URL; read -r SHA; read -r SET; read -r SIZE_KIB; read -r STATUS; read -r LIMIT_KIB; } <<<"$FIELDS"
case "$URL" in https://github.com/*) ;; *) echo "corpus-fetch: refusing non-GitHub-HTTPS url" >&2; exit 2 ;; esac

record() {  # record <outcome> [detail]
  python3 -I - "$OUT/fetch.jsonl" "$ID" "$PARTIAL" "$1" "${2:-}" "$SHA" <<'P'
import json, sys
path, i, partial, outcome, detail, sha = sys.argv[1:7]
with open(path, "a") as f:
    f.write(json.dumps({"record": "fetch", "id": i, "row": "partial" if partial == "1" else "full",
                        "outcome": outcome, "detail": detail, "sha": sha}, sort_keys=True) + "\n")
P
}

if [ "$STATUS" != "selected" ] || [ "$SHA" = "-" ]; then record skipped "not selected in the manifest"; echo "skip $ID: not selected"; exit 0; fi
if [ "$SIZE_KIB" -gt "$LIMIT_KIB" ]; then record skipped "over the size limit"; echo "skip $ID: over the size limit"; exit 0; fi

TMPBASE=${TMPDIR:-/tmp}
HOST_FREE_KIB=$(df -k "$TMPBASE" | awk 'NR==2 {print $4}')
if [ "$HOST_FREE_KIB" -lt $((SIZE_KIB * 3)) ]; then record skipped "host free space below 3x the repository size"; echo "skip $ID: host space"; exit 0; fi

# Image capacity (sparse: the backing file only grows with what is written).
SIZE_MIB=$(( (SIZE_KIB + 1023) / 1024 ))
CAP_MIB=$(( SIZE_MIB * 40 )); [ $CAP_MIB -lt 2048 ] && CAP_MIB=2048; [ $CAP_MIB -gt 32768 ] && CAP_MIB=32768

# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
WORK=$(safe_tmp_dir corpus-img "$TMPBASE") || exit 1
MNT="$WORK/mnt"
ATTACHED=0
cleanup() {
  cd / || true
  if [ "$ATTACHED" = 1 ]; then
    hdiutil detach "$MNT" -quiet >/dev/null 2>&1 \
      || { sleep 2; hdiutil detach "$MNT" -quiet >/dev/null 2>&1; } \
      || { sleep 3; hdiutil detach "$MNT" -force -quiet >/dev/null 2>&1; }
  fi
  if mount | grep -q " on $MNT "; then
    echo "corpus-fetch: WARNING image for $ID is still mounted: leaving $WORK in place" >&2
    return
  fi
  safe_rm_rf "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

mkdir -p "$MNT"
hdiutil create -size "${CAP_MIB}m" -fs APFS -volname corpus -type SPARSE "$WORK/vol.sparseimage" >/dev/null 2>"$WORK/hdiutil.err" \
  || { record failed "hdiutil create: $(tr '\n' ' ' <"$WORK/hdiutil.err" | cut -c1-200)"; echo "fail $ID: image" >&2; exit 1; }
hdiutil attach -nobrowse -noverify -noautoopen -mountpoint "$MNT" "$WORK/vol.sparseimage" >/dev/null 2>"$WORK/hdiutil.err" \
  || { record failed "hdiutil attach: $(tr '\n' ' ' <"$WORK/hdiutil.err" | cut -c1-200)"; echo "fail $ID: attach" >&2; exit 1; }
ATTACHED=1
: >"$MNT/.metadata_never_index"
mkdir -p "$MNT/home"

# A scrubbed Git: no user or system config, no credential helper, no prompts.
g() {
  env -i PATH="$PATH" HOME="$MNT/home" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
      GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 GIT_LFS_SKIP_SMUDGE=1 LC_ALL=C \
      nice -n 10 git -c credential.helper= "$@"
}

SRC="$MNT/src"
if [ "$PARTIAL" = 1 ]; then
  g clone --quiet --no-checkout --filter=blob:none "$URL" "$SRC" 2>"$WORK/git.err"
else
  g clone --quiet --no-checkout "$URL" "$SRC" 2>"$WORK/git.err"
fi || { record failed "clone: $(tr '\n' ' ' <"$WORK/git.err" | cut -c1-200)"; echo "fail $ID: clone" >&2; exit 1; }

if [ "$PARTIAL" = 1 ]; then
  # Point a branch at the pin without a checkout, so no blob is fetched.
  g -C "$SRC" cat-file -e "$SHA^{commit}" 2>/dev/null \
    && g -C "$SRC" update-ref refs/heads/corpus-pin "$SHA" \
    && g -C "$SRC" symbolic-ref HEAD refs/heads/corpus-pin
else
  g -C "$SRC" checkout -q -B corpus-pin "$SHA" 2>"$WORK/git.err"
fi || { record failed "pin: $(tr '\n' ' ' <"$WORK/git.err" | cut -c1-200)"; echo "fail $ID: pin $SHA not reachable" >&2; exit 1; }
HEAD_NOW=$(g -C "$SRC" rev-parse HEAD)
if [ "$HEAD_NOW" != "$SHA" ]; then record failed "HEAD $HEAD_NOW is not the pin"; echo "fail $ID: pin mismatch" >&2; exit 1; fi
record fetched ""
echo "fetched $ID at ${SHA:0:10} ($([ "$PARTIAL" = 1 ] && echo partial || echo full))"

STATUS_CODE=0
if [ $# -gt 0 ]; then
  CORPUS_SRC="$SRC" CORPUS_ID="$ID" CORPUS_SET="$SET" CORPUS_SHA="$SHA" CORPUS_OUT="$OUT" \
  TREEPOOL_CORPUS_SRC="$SRC" TREEPOOL_CORPUS_NAME="$ID" TREEPOOL_CORPUS_SET="$SET" \
  TREEPOOL_CORPUS_SHA="$SHA" TREEPOOL_CORPUS_OUT="$OUT" \
  TREEPOOL_CORPUS_ROW="$([ "$PARTIAL" = 1 ] && echo partial || echo full)" \
  "$@"
  STATUS_CODE=$?
fi
exit $STATUS_CODE

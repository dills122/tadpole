#!/usr/bin/env bash
# usage: load.sh <cpu_burners> <disk_burners> <runs> <label> <cmd...>
# Runs <cmd> <runs> times under artificial load; prints one line per run: idx rc load1 secs
# The disk burners write only inside a scratch directory this script creates under
# ${TMPDIR:-/tmp}; a failed allocation stops it before any burner starts.
set -euo pipefail
[ "$#" -ge 5 ] || { echo "usage: load.sh <cpu_burners> <disk_burners> <runs> <label> <cmd...>" >&2; exit 2; }
CPU=$1; DISK=$2; RUNS=$3; LABEL=$4; shift 4
PARENT=${TMPDIR:-/tmp}
case "$PARENT" in /*) ;; *) echo "TMPDIR must be an absolute path: '$PARENT'" >&2; exit 2;; esac
PIDS=()
BD=$(mktemp -d "$PARENT/burn.XXXXXX")
case "$BD" in /?*) ;; *) echo "scratch directory is not an absolute path: '$BD'" >&2; exit 2;; esac
[ -d "$BD" ] || { echo "cannot create a scratch directory" >&2; exit 2; }
cleanup(){ for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done; wait 2>/dev/null; rm -rf "$BD"; }
trap cleanup EXIT INT TERM
for i in $(seq 1 "$CPU"); do ( while :; do :; done ) & PIDS+=($!); done
for i in $(seq 1 "$DISK"); do
  ( while :; do dd if=/dev/zero of="$BD/b$i" bs=1m count=256 2>/dev/null; rm -f "$BD/b$i"; done ) & PIDS+=($!)
done
sleep 20
set +e
fail=0
for n in $(seq 1 "$RUNS"); do
  load=$(uptime | sed 's/.*load averages*: //' | awk '{print $1}')
  s=$(date +%s)
  out=$("$@" 2>&1); rc=$?
  e=$(date +%s)
  echo "$LABEL run=$n rc=$rc load1=$load secs=$((e-s))"
  if [ $rc -ne 0 ]; then fail=$((fail+1)); echo "--- failure output run $n ---"; echo "$out" | grep -v '^$' | tail -40; echo "--- end ---"; fi
done
echo "$LABEL SUMMARY runs=$RUNS failures=$fail cpu=$CPU disk=$DISK"

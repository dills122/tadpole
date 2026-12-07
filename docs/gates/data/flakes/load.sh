#!/usr/bin/env bash
# usage: load.sh <cpu_burners> <disk_burners> <runs> <label> <cmd...>
# Runs <cmd> <runs> times under artificial load; prints one line per run: idx rc load1 secs
set -u
CPU=$1; DISK=$2; RUNS=$3; LABEL=$4; shift 4
PIDS=()
BD=$(mktemp -d /tmp/flakes/burn.XXXXXX)
cleanup(){ for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done; wait 2>/dev/null; rm -rf "$BD"; }
trap cleanup EXIT INT TERM
for i in $(seq 1 "$CPU"); do ( while :; do :; done ) & PIDS+=($!); done
for i in $(seq 1 "$DISK"); do
  ( while :; do dd if=/dev/zero of="$BD/b$i" bs=1m count=256 2>/dev/null; rm -f "$BD/b$i"; done ) & PIDS+=($!)
done
sleep 20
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

#!/bin/bash
# cleanup-v1.sh: recovery and cleanup for the Treepool V.1 run.
#
# What it does, in plain words:
#   1. Finds EVERY mount (any type) whose mount point is inside a folder named tpv1-run.*
#      under your temp directory, and unmounts it. For each mount it tries "umount", then
#      "umount -f", then "diskutil unmount force", each with a time limit.
#   2. Stops any leftover V.1 server process (tpvfs).
#   3. Deletes the temp folders (tpv1-run.*), but only when no mount of ours is left, and only
#      folders that carry the V.1 marker file.
#   4. Prints "mounts left: N" and exits 0 only when N is 0.
#
# The whole script is bounded: it gives up after 90 seconds and reports what is left, keeping the
# folders so evidence is not deleted. It never uses sudo, never touches any mount outside those
# folders, and is safe to run twice.
#
# usage: cleanup-v1.sh                 clean every tpv1-run.* under $TMPDIR
#        cleanup-v1.sh --root DIR      clean one run folder
#        cleanup-v1.sh --keep-root     unmount and stop servers, keep folders
# exit:  0 no mounts left, 1 mounts remain, 2 refused
set -u

BUDGET="${TPV1_CLEANUP_BUDGET:-90}"
START=$SECONDS

# run_bounded SECONDS CMD...: runs CMD with a time limit. Returns CMD's status, or 124 if it was
# still running at the limit (it is then killed; a process stuck in the kernel may linger).
run_bounded() {
  local limit=$1; shift
  "$@" >/dev/null 2>&1 &
  local pid=$! ticks=0
  while kill -0 "$pid" 2>/dev/null; do
    sleep 0.2
    ticks=$((ticks + 1))
    if [ "$ticks" -ge $((limit * 5)) ]; then
      kill -9 "$pid" 2>/dev/null
      return 124
    fi
  done
  wait "$pid"
}

time_left() { echo $((BUDGET - (SECONDS - START))); }

# Tests source this file for run_bounded only.
# shellcheck disable=SC2317
if [ "${TPV1_CLEANUP_LIB:-0}" = 1 ]; then return 0 2>/dev/null || exit 0; fi

root=""
keep=0
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root="${2:?--root needs a directory}"; shift 2 ;;
    --keep-root) keep=1; shift ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "cleanup-v1: unknown option $1" >&2; exit 2 ;;
  esac
done

tmp="$(cd "${TMPDIR:-/tmp}" 2>/dev/null && pwd -P)" || tmp=/tmp
if [ -n "$root" ]; then
  root="$(cd "$root" 2>/dev/null && pwd -P)" || root=""
  if [ -z "$root" ]; then echo "mounts left: 0"; exit 0; fi
  case "$root" in "$tmp"/tpv1-run.*) ;; *) echo "cleanup-v1: refusing $root (not a tpv1-run folder under $tmp)" >&2; exit 2 ;; esac
  prefix="$root"
else
  prefix="$tmp/tpv1-run."
fi

list_mounts() {
  # mount points of ANY type inside the run folder(s)
  /sbin/mount | while IFS= read -r line; do
    case "$line" in *" on "*) ;; *) continue ;; esac
    mp="${line#* on }"; mp="${mp% (*}"
    case "$mp" in "$prefix"|"$prefix"/*|"$prefix"[A-Za-z0-9.]*) printf '%s\n' "$mp" ;; esac
  done
}

# a few rounds, each bounded, all inside the overall budget
for _ in 1 2 3 4; do
  mps="$(list_mounts)"
  [ -z "$mps" ] && break
  while IFS= read -r mp; do
    [ "$(time_left)" -le 0 ] && break
    run_bounded 10 /sbin/umount "$mp" && continue
    run_bounded 10 /sbin/umount -f "$mp" && continue
    run_bounded 15 /usr/sbin/diskutil unmount force "$mp" || true
  done <<< "$mps"
  [ "$(time_left)" -le 0 ] && break
  sleep 1
done

# stop our servers: tpvfs started with a ready file inside a tpv1-run folder
pids="$(/usr/bin/pgrep -f "tpvfs .*${prefix}" 2>/dev/null || true)"
if [ -n "$pids" ]; then
  for p in $pids; do kill "$p" 2>/dev/null || true; done
  sleep 1
  for p in $pids; do kill -9 "$p" 2>/dev/null || true; done
fi

left="$(list_mounts | wc -l | tr -d ' ')"
if [ "$left" = 0 ] && [ "$keep" = 0 ]; then
  for d in "$tmp"/tpv1-run.*; do
    [ -d "$d" ] || continue
    [ -n "$root" ] && [ "$d" != "$root" ] && continue
    [ -f "$d/.tpv1-root" ] || continue
    rm -rf "$d"
  done
fi
if [ "$left" != 0 ]; then
  echo "cleanup-v1: these mounts could not be removed (folders kept):" >&2
  list_mounts >&2
fi
if [ "$(time_left)" -le 0 ]; then echo "cleanup-v1: the ${BUDGET}s budget ran out" >&2; fi
echo "mounts left: $left"
[ "$left" = 0 ]

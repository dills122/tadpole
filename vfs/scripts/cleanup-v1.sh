#!/bin/bash
# cleanup-v1.sh: recovery and cleanup for the Treepool V.1 run.
#
# What it does, in plain words:
#   1. Finds NFS mounts of the V.1 run (mount points inside a folder named
#      tpv1-run.* under your temp directory) and unmounts them. It tries
#      "umount", then "umount -f", then "diskutil unmount force".
#   2. Stops any leftover V.1 server process (tpvfs).
#   3. Deletes the temp folders (tpv1-run.*), but only when no mount of ours is
#      left, and only folders that carry the V.1 marker file.
#   4. Prints "mounts left: N".
#
# It never uses sudo, never touches any other mount, and is safe to run twice.
#
# usage: cleanup-v1.sh                 clean every tpv1-run.* under $TMPDIR
#        cleanup-v1.sh --root DIR      clean one run folder
#        cleanup-v1.sh --keep-root     unmount and stop servers, keep folders
# exit:  0 no mounts left, 1 mounts remain
set -u

root=""
keep=0
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root="${2:?--root needs a directory}"; shift 2 ;;
    --keep-root) keep=1; shift ;;
    -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
    *) echo "cleanup-v1: unknown option $1" >&2; exit 2 ;;
  esac
done

tmp="$(cd "${TMPDIR:-/tmp}" 2>/dev/null && pwd -P)" || tmp=/tmp
if [ -n "$root" ]; then
  root="$(cd "$root" 2>/dev/null && pwd -P)" || root=""
  if [ -z "$root" ]; then echo "mounts left: 0"; exit 0; fi
  case "$root" in "$tmp"/tpv1-run.*) ;; *) echo "cleanup-v1: refusing $root (not a tpv1-run folder under $tmp)" >&2; exit 2 ;; esac
  prefix="$root/"
else
  prefix="$tmp/tpv1-run."
fi

list_mounts() {
  # prints mount points of NFS mounts under $prefix
  /sbin/mount | while IFS= read -r line; do
    case "$line" in *" (nfs,"*|*" (nfs)"*) ;; *) continue ;; esac
    mp="${line#* on }"; mp="${mp% (*}"
    case "$mp" in "$prefix"*) printf '%s\n' "$mp" ;; esac
  done
}

for _ in 1 2 3 4; do
  mps="$(list_mounts)"
  [ -z "$mps" ] && break
  while IFS= read -r mp; do
    /sbin/umount "$mp" 2>/dev/null && continue
    /sbin/umount -f "$mp" 2>/dev/null && continue
    /usr/sbin/diskutil unmount force "$mp" >/dev/null 2>&1 || true
  done <<< "$mps"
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
  echo "cleanup-v1: these mounts could not be removed:" >&2
  list_mounts >&2
fi
echo "mounts left: $left"
[ "$left" = 0 ]

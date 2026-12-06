#!/bin/bash
# Unmounts every NFS mount under a V.1 run root and stops its server.
# usage: cleanup.sh RUN_ROOT
# Refuses to touch anything unless RUN_ROOT contains the .tpv1-root marker, and
# only unmounts NFS mounts whose mount point is inside RUN_ROOT. Safe to repeat.
set -u
root="${1:?usage: cleanup.sh RUN_ROOT}"
root="$(cd "$root" 2>/dev/null && pwd -P)" || { echo "cleanup: no such dir"; exit 0; }
[ -f "$root/.tpv1-root" ] || { echo "cleanup: $root has no .tpv1-root marker; refusing" >&2; exit 2; }

for attempt in 1 2 3; do
  left=0
  while IFS= read -r line; do
    # "src on /mount/point (nfs, ...)"
    case "$line" in *" (nfs,"*|*" (nfs)"*) ;; *) continue ;; esac
    mp="${line#* on }"; mp="${mp% (*}"
    case "$mp" in "$root"/*) ;; *) continue ;; esac
    left=1
    /sbin/umount "$mp" 2>/dev/null || /sbin/umount -f "$mp" 2>/dev/null || true
  done < <(/sbin/mount)
  [ "$left" = 0 ] && break
  sleep 0.3
done

if [ -f "$root/server.ready" ]; then
  pid="$(sed -n 's/^pid=//p' "$root/server.ready")"
  if [ -n "$pid" ] && ps -p "$pid" -o command= 2>/dev/null | grep -q tpvfs; then
    kill "$pid" 2>/dev/null || true
    sleep 0.3
    kill -9 "$pid" 2>/dev/null || true
  fi
fi

/sbin/mount | grep -F " on $root/" && { echo "cleanup: mounts remain under $root" >&2; exit 1; }
echo "cleanup: no mounts remain under $root"

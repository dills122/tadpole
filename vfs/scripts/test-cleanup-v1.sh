#!/bin/bash
# Tests for cleanup-v1.sh that need no mount: the bounded runner, the refusals, the empty case.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
fails=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected '$3', got '$2'"; fails=$((fails + 1)); fi; }

# shellcheck source=cleanup-v1.sh
TPV1_CLEANUP_LIB=1 source "$here/cleanup-v1.sh"

run_bounded 5 true;               check "fast command returns 0" "$?" 0
run_bounded 5 false;              check "failing command returns its status" "$?" 1
s=$SECONDS; run_bounded 1 sleep 31.7; rc=$?
check "a hung command is given up on (124)" "$rc" 124
check "and within about the limit" "$([ $((SECONDS - s)) -le 3 ] && echo yes || echo no)" yes
sleep 0.5
check "and killed" "$(pgrep -f 'sleep 31.7$' | wc -l | tr -d ' ')" 0

tmpd="$(mktemp -d "${TMPDIR:-/tmp}/tpv1-cleantest.XXXXXX")"
out="$("$here/cleanup-v1.sh" --root "$tmpd" 2>&1)"; rc=$?
check "refuses a folder that is not a tpv1-run folder (rc 2)" "$rc" 2
check "says so" "$(echo "$out" | grep -c refusing)" 1
rmdir "$tmpd"

root="$(mktemp -d "${TMPDIR:-/tmp}/tpv1-run.XXXXXX")"; touch "$root/.tpv1-root"
out="$("$here/cleanup-v1.sh" --root "$root" 2>&1)"; rc=$?
check "an empty run folder is cleaned (rc 0)" "$rc" 0
check "prints mounts left: 0" "$(echo "$out" | tail -1)" "mounts left: 0"
check "and deletes the folder" "$([ -d "$root" ] && echo kept || echo gone)" gone

root="$(mktemp -d "${TMPDIR:-/tmp}/tpv1-run.XXXXXX")"; touch "$root/.tpv1-root"
"$here/cleanup-v1.sh" --root "$root" --keep-root >/dev/null 2>&1
check "--keep-root keeps the folder" "$([ -d "$root" ] && echo kept || echo gone)" kept
"$here/cleanup-v1.sh" --root "$root" >/dev/null 2>&1

root="$(mktemp -d "${TMPDIR:-/tmp}/tpv1-run.XXXXXX")"   # no marker file
"$here/cleanup-v1.sh" --root "$root" >/dev/null 2>&1
check "a folder without the marker is never deleted" "$([ -d "$root" ] && echo kept || echo gone)" kept
rmdir "$root"

if [ "$fails" = 0 ]; then echo "all cleanup tests passed"; else echo "$fails cleanup test(s) failed"; exit 1; fi

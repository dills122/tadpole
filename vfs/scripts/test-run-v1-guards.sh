#!/bin/bash
# Guards of run-v1.sh that need no mount and no setup: they must trigger before anything starts.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
fails=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected '$3', got '$2'"; fails=$((fails + 1)); fi; }

out="$(TPV1_REHEARSAL=1 "$here/run-v1.sh" --yes 2>&1 </dev/null)"; rc=$?
check "a TPV1_REHEARSAL variable without --rehearse is refused (rc 2)" "$rc" 2
check "and says why" "$(echo "$out" | grep -c 'Refusing')" 1
out="$(TPV1_REHEARSAL=0 "$here/run-v1.sh" --yes 2>&1 </dev/null)"; rc=$?
check "any value is refused, not only 1" "$rc" 2
out="$("$here/run-v1.sh" --bogus 2>&1 </dev/null)"; rc=$?
check "an unknown option is refused (rc 2)" "$rc" 2
out="$("$here/run-v1.sh" --help 2>&1 </dev/null)"; rc=$?
check "--help works" "$rc" 0
check "--help documents --rehearse" "$(echo "$out" | grep -c -- '--rehearse')" 1
if [ "$fails" = 0 ]; then echo "all run-v1 guard tests passed"; else echo "$fails guard test(s) failed"; exit 1; fi

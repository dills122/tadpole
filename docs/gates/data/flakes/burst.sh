#!/usr/bin/env bash
# one 10-wide plain git worktree add burst on a fresh tiny repo; prints stderr of any failure
set -u
T=$(mktemp -d /tmp/flakes/b.XXXXXX); trap 'rm -rf "$T"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
git init -q "$T/r" && cd "$T/r" && git -c user.name=a -c user.email=a@a commit -q --allow-empty -m x
for i in $(seq 1 3); do echo $i > f$i; done; git add .; git -c user.name=a -c user.email=a@a commit -q -m y
fails=0
for i in $(seq 0 9); do ( git worktree add -q -b "b$i" "$T/w$i" HEAD 2>"$T/err$i"; echo $? > "$T/rc$i" ) & done
wait
for i in $(seq 0 9); do rc=$(cat "$T/rc$i"); if [ "$rc" != 0 ]; then echo "b$i rc=$rc: $(cat "$T/err$i")"; fails=1; fi; done
exit $fails

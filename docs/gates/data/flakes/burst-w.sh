#!/bin/bash
# one W-wide bare git worktree add burst on a fresh tiny repo; GATE=1 serializes the adds. exit 1 on any failure
W=$1
T=$(mktemp -d /tmp/tp89-burst/b.XXXXXX); trap 'rm -rf "$T"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
git init -q "$T/r" && cd "$T/r" && git -c user.name=a -c user.email=a@a commit -q --allow-empty -m x
for i in 1 2 3; do echo $i > f$i; done; git add .; git -c user.name=a -c user.email=a@a commit -q -m y
for i in $(seq 0 $((W-1))); do ( git worktree add -q --no-checkout -b "b$i" "$T/w$i" HEAD 2>"$T/err$i"; echo $? > "$T/rc$i" ) & done
wait
f=0; for i in $(seq 0 $((W-1))); do rc=$(cat "$T/rc$i"); [ "$rc" != 0 ] && { echo "b$i rc=$rc: $(cat $T/err$i)"; f=1; }; done
exit $f

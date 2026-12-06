#!/bin/bash
set -u
T=$(cd "$1" && pwd -P)
export HOME=$T/home GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=T GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=T GIT_COMMITTER_EMAIL=t@example.invalid
G=/usr/bin/git; mkdir -p "$HOME" "$T/marks"; R=$T/repo; mkdir "$R"; cd "$R"
$G init -q -b main; echo a > README; $G add -A; $G commit -qm base
printf '#!/bin/sh\necho ran >> "'$T'/marks/$MARK"\n' > real-hook; chmod 755 real-hook
mkdir hk; ln -s ../real-hook hk/post-checkout; $G config core.hooksPath hk
run(){ local l=$1; ( MARK=$l $G worktree add -q --detach "$T/w-$l" >/dev/null 2>&1; echo "$l exit=$?" ); [ -f "$T/marks/$l" ] && echo "  RAN" || echo "  not run"; }
run symlink-to-executable
rm hk/post-checkout; ln -s nowhere hk/post-checkout
run dangling-symlink
rm hk/post-checkout; ln -s ../real-hook hk/post-checkout.sample
run sample-only
rm hk/post-checkout.sample; chmod 644 real-hook; ln -s ../real-hook hk/post-checkout
run symlink-to-noexec

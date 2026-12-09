#!/usr/bin/env bash
# Checks for scripts/rehearse-install.sh.
#   1. Its refusals (always run, need nothing built): a scratch root inside a Git work tree, a
#      scratch root that does not exist, running as another user's HOME is impossible by design.
#   2. The source never passes a login flag to setup and never calls launchctl itself: the
#      programs call /bin/launchctl by absolute path, so a rehearsal that started a login agent
#      would touch the real account. This is a text check over the script.
#   3. A full rehearsal with real programs, when they are built (target/release or $TADPOLE_BIN_DIR);
#      otherwise SKIP with the reason. It must exit 0, print a table with no FAIL, leave nothing
#      behind in the scratch root, and leave no daemon running.
# Never touches the real HOME: the script under test builds its own. Needs macOS.
#
#   scripts/test-rehearse-install.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
REHEARSE="$ROOT/scripts/rehearse-install.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir rehearse-test /tmp)" || exit 2
trap 'safe_rm_rf "$D"' EXIT
ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS"; exit 0; fi

[ -x "$REHEARSE" ] && ok "the script exists and is executable" || bad "the script exists and is executable"

# 1. Refusals.
if "$REHEARSE" --scratch-root "$ROOT" --bin-dir "$D" >"$D/o1" 2>&1; then bad "a scratch root inside a Git work tree is refused"; else ok "a scratch root inside a Git work tree is refused"; fi
if "$REHEARSE" --scratch-root "$D/none" --bin-dir "$D" >"$D/o2" 2>&1; then bad "a scratch root that does not exist is refused"; else ok "a scratch root that does not exist is refused"; fi
if "$REHEARSE" --bin-dir "$D/none" >"$D/o3" 2>&1; then bad "a missing --bin-dir is refused"; else ok "a missing --bin-dir is refused"; fi
mkdir -p "$D/empty"
if "$REHEARSE" --bin-dir "$D/empty" >"$D/o4" 2>&1; then bad "a --bin-dir without the programs is refused"; else ok "a --bin-dir without the programs is refused"; fi
if "$REHEARSE" --app "$D/nope.app" --bin-dir "$D/empty" >"$D/o5" 2>&1; then bad "a missing --app is refused"; else ok "a missing --app is refused"; fi

# 1b. Programs that do nothing must make the rehearsal FAIL (exit 1, FAIL in the table), and it
# must still clean up after itself.
mkdir -p "$D/stubs"
for f in tadpole tadpoled git; do printf '#!/bin/sh\nexit 0\n' > "$D/stubs/$f"; chmod 755 "$D/stubs/$f"; done
"$REHEARSE" --bin-dir "$D/stubs" >"$D/stub.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && grep -q '^  FAIL ' "$D/stub.log"; then ok "programs that do nothing fail the rehearsal (exit 1, FAIL in the table)"; else bad "programs that do nothing fail the rehearsal (exit $rc)"; tail -15 "$D/stub.log" >&2; fi
if [ "$(find /tmp -maxdepth 1 -name 'tadpole-rehearse.*' 2>/dev/null | wc -l | tr -d ' ')" = 0 ]; then ok "and the scratch folder is removed after a failure"; else bad "and the scratch folder is removed after a failure"; fi

# 2. The text of the script never reaches launchd.
if grep -nE -- '--login-service|--login-app|install-login|service install' "$REHEARSE" | grep -v '^[0-9]*:#' | grep -q .; then bad "the script never starts a login agent"; else ok "the script never starts a login agent"; fi
if grep -nE '(^|[;&|(]|\$\()[[:space:]]*(/bin/)?launchctl([[:space:]]|$)' "$REHEARSE" | grep -v '^[0-9]*:[[:space:]]*#' | grep -q .; then bad "the script never calls launchctl"; else ok "the script never calls launchctl"; fi

# 3. A full rehearsal, when programs are built.
BIN="${TADPOLE_BIN_DIR:-$ROOT/target/release}"
if [ -x "$BIN/tadpole" ] && [ -x "$BIN/tadpoled" ] && [ -x "$BIN/git" ]; then
    if "$REHEARSE" --bin-dir "$BIN" >"$D/full.log" 2>&1; then ok "a full rehearsal exits 0"; else bad "a full rehearsal exits 0"; tail -40 "$D/full.log" >&2; fi
    if grep -q '^  *FAIL ' "$D/full.log"; then bad "the table has no FAIL"; grep '^  *FAIL ' "$D/full.log" >&2; else ok "the table has no FAIL"; fi
    if grep -q '^  *PASS ' "$D/full.log"; then ok "the table lists PASS steps"; else bad "the table lists PASS steps"; fi
    left="$(find /tmp -maxdepth 1 -name 'tadpole-rehearse.*' 2>/dev/null | wc -l | tr -d ' ')"
    if [ "$left" = 0 ]; then ok "the scratch folder is removed"; else bad "the scratch folder is removed ($left left in /tmp)"; fi
    if pgrep -f 'tadpole-rehearse\.' >/dev/null 2>&1; then bad "no program from the rehearsal is left running"; else ok "no program from the rehearsal is left running"; fi
else
    echo "SKIP: full rehearsal: no built programs in $BIN (cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim, or set TADPOLE_BIN_DIR)"
fi

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

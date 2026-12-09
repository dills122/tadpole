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

# The scratch folder a run used, read from its own output ("Rehearsing on <folder>/home ...").
# Checked with `[ -e path ]` on that exact path, not with a search of /tmp: /tmp is a symlink to
# /private/tmp, and a BSD `find /tmp` does not follow it, so such a search would always find nothing.
scratch_of() { sed -n 's|^==> Rehearsing on \(.*\)/home .*|\1|p' "$1" | head -1; }

# Programs that do nothing, so the "programs are there" check passes and a refusal under test is
# the only thing that can stop the script (otherwise "missing tadpole" would stop it first and the
# refusal would never be reached).
mkdir -p "$D/stubs"
for f in tadpole tadpoled git; do printf '#!/bin/sh\nexit 0\n' > "$D/stubs/$f"; chmod 755 "$D/stubs/$f"; done

# 1. Refusals: exit 2 and the reason is the right one.
refused() { # refused <description> <expected text> <args...>
    local d="$1" want="$2"; shift 2
    "$REHEARSE" "$@" >"$D/refuse.log" 2>&1; local rc=$?
    if [ "$rc" = 2 ] && grep -q -- "$want" "$D/refuse.log"; then ok "$d"; else bad "$d (exit $rc, wanted 2 and '$want')"; sed 's/^/  | /' "$D/refuse.log" >&2; fi
}
refused "a scratch root inside a Git work tree is refused" "inside a Git work tree" --scratch-root "$ROOT" --bin-dir "$D/stubs"
refused "a scratch root that does not exist is refused" "not a directory" --scratch-root "$D/none" --bin-dir "$D/stubs"
refused "a missing --bin-dir is refused" "--bin-dir does not exist" --bin-dir "$D/none"
mkdir -p "$D/empty"
refused "a --bin-dir without the programs is refused" "missing .*/tadpole" --bin-dir "$D/empty"
refused "a missing --app is refused" "no Contents/Helpers" --app "$D/nope.app" --bin-dir "$D/stubs"

# 1b. Programs that do nothing must make the rehearsal FAIL (exit 1, FAIL in the table), and it
# must still clean up after itself.
"$REHEARSE" --bin-dir "$D/stubs" >"$D/stub.log" 2>&1; rc=$?
if [ "$rc" = 1 ] && grep -q '^  FAIL ' "$D/stub.log"; then ok "programs that do nothing fail the rehearsal (exit 1, FAIL in the table)"; else bad "programs that do nothing fail the rehearsal (exit $rc)"; tail -15 "$D/stub.log" >&2; fi
S="$(scratch_of "$D/stub.log")"
if [ -n "$S" ] && [ ! -e "$S" ]; then ok "and the scratch folder is removed after a failure"; else bad "and the scratch folder is removed after a failure (${S:-no scratch folder named in the output})"; fi
# The check above must be able to fail: with --keep the folder stays, and the same test sees it.
"$REHEARSE" --bin-dir "$D/stubs" --keep >"$D/keep.log" 2>&1
K="$(scratch_of "$D/keep.log")"
if [ -n "$K" ] && [ -d "$K" ]; then ok "with --keep the folder stays, so the removal check can see a leftover"; else bad "with --keep the folder stays, so the removal check can see a leftover"; fi
[ -n "$K" ] && safe_rm_rf "$K"

# 2. The text of the script never reaches launchd.
if grep -nE -- '--login-service|--login-app|install-login|service install' "$REHEARSE" | grep -v '^[0-9]*:#' | grep -q .; then bad "the script never starts a login agent"; else ok "the script never starts a login agent"; fi
if grep -nE '(^|[;&|(]|\$\()[[:space:]]*(/bin/)?launchctl([[:space:]]|$)' "$REHEARSE" | grep -v '^[0-9]*:[[:space:]]*#' | grep -q .; then bad "the script never calls launchctl"; else ok "the script never calls launchctl"; fi

# 3. A full rehearsal, when programs are built.
BIN="${TADPOLE_BIN_DIR:-$ROOT/target/release}"
if [ -x "$BIN/tadpole" ] && [ -x "$BIN/tadpoled" ] && [ -x "$BIN/git" ]; then
    if "$REHEARSE" --bin-dir "$BIN" >"$D/full.log" 2>&1; then ok "a full rehearsal exits 0"; else bad "a full rehearsal exits 0"; tail -40 "$D/full.log" >&2; fi
    if grep -q '^  *FAIL ' "$D/full.log"; then bad "the table has no FAIL"; grep '^  *FAIL ' "$D/full.log" >&2; else ok "the table has no FAIL"; fi
    if grep -q '^  *PASS ' "$D/full.log"; then ok "the table lists PASS steps"; else bad "the table lists PASS steps"; fi
    S="$(scratch_of "$D/full.log")"
    if [ -n "$S" ] && [ ! -e "$S" ]; then ok "the scratch folder is removed"; else bad "the scratch folder is removed (${S:-no scratch folder named in the output})"; fi
    if pgrep -f 'tadpole-rehearse\.' >/dev/null 2>&1; then bad "no program from the rehearsal is left running"; else ok "no program from the rehearsal is left running"; fi
    # --app: the bundle is copied into the scratch folder first, so setup records, and uninstall
    # may quit, only that copy and never a real app of the same path that is running.
    mkdir -p "$D/Fake.app/Contents/Helpers"
    cp "$BIN/tadpole" "$BIN/tadpoled" "$D/Fake.app/Contents/Helpers/"; cp "$BIN/git" "$D/Fake.app/Contents/Helpers/tadpole-git-shim"
    "$REHEARSE" --bin-dir "$BIN" --app "$D/Fake.app" >"$D/app.log" 2>&1; rc=$?
    if [ "$rc" = 0 ] && grep -q '^  *PASS  the app was copied into the scratch folder' "$D/app.log"; then ok "--app works from a copy inside the scratch folder"; else bad "--app works from a copy inside the scratch folder (exit $rc)"; tail -12 "$D/app.log" >&2; fi
    if grep -q '^  *PASS  setup from the app' "$D/app.log"; then ok "the table shows the app steps passing"; else bad "the table shows the app steps passing"; fi
else
    echo "SKIP: full rehearsal: no built programs in $BIN (cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim, or set TADPOLE_BIN_DIR)"
fi

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

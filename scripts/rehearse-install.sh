#!/usr/bin/env bash
# Rehearse the whole install story on a throwaway home folder: setup (dry run, real, again),
# the PATH line, enrolling a repository, upgrade, rollback and uninstall, with the programs you
# give it. Ends with a table of steps, PASS, FAIL or SKIP each, and exits 1 if any FAILed.
#
#   scripts/rehearse-install.sh [--bin-dir DIR] [--app PATH/Tadpole.app] [--dmg FILE] [--keep]
#
#   --bin-dir DIR   the folder holding tadpole, tadpoled and git (the shim), as cargo builds them
#                   (default: build with `cargo build --release`, then target/release)
#   --app PATH      also rehearse the programs inside this Tadpole.app (Contents/Helpers) on a
#                   second throwaway home: setup, service, uninstall. The bundle is COPIED into the
#                   scratch folder first, so a real, running Tadpole app is never asked to quit.
#   --dmg FILE      also run scripts/verify-release.sh on this image (without its smoke test)
#   --keep          leave the scratch folder for inspection (and say where it is)
#
# Safety, by construction (docs/design/install-and-setup.md section 9; tenet 15):
# - Every command runs with a home folder this script made under /tmp (`env -i HOME=...`), and a
#   PATH of the system folders only, so the real ~/.tadpole, ~/Library, shell files, Git config
#   and launch agents are never read or written. It refuses to run when that home is not inside
#   its own scratch folder, as root, off macOS, or when the folder is inside a Git work tree.
# - launchd is NOT rehearsed. The programs call /bin/launchctl by absolute path, so a fake
#   `launchctl` cannot stand in, and a scratch HOME does not give launchd another user: a login
#   agent started here would replace the owner's real one. So this script never passes
#   --login-service or --login-app, and the service runs as a plain background process of the
#   scratch home. Login agents are covered by the unit tests with a fake host. The table says so.
# - The service of the scratch home is stopped, stray processes of the scratch folder are killed
#   and the folder is removed on every exit path.
#
# Exit status: 0 no step failed, 1 a step failed, 2 usage or refusal. Needs macOS.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
BIN_DIR=""
APP=""
DMG=""
KEEP=0
SCRATCH_ROOT=/tmp
while [ $# -gt 0 ]; do
    case "$1" in
        --bin-dir | --app | --dmg | --scratch-root)
            [ $# -ge 2 ] || { echo "rehearse-install: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in
                --bin-dir) BIN_DIR="$2" ;;
                --app) APP="$2" ;;
                --dmg) DMG="$2" ;;
                --scratch-root) SCRATCH_ROOT="$2" ;;
            esac
            shift 2
            ;;
        --keep) KEEP=1; shift ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "rehearse-install: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done
die() { echo "rehearse-install: $*" >&2; exit 2; }

[ "$(uname -s)" = "Darwin" ] || die "needs macOS"
[ "$(id -u)" != 0 ] || die "refusing to run as root"
[ -z "$APP" ] || [ -d "$APP/Contents/Helpers" ] || die "no Contents/Helpers in --app $APP"
[ -z "$DMG" ] || [ -f "$DMG" ] || die "no such image: $DMG"

if [ -z "$BIN_DIR" ]; then
    echo "==> No --bin-dir given: running 'cargo build --release' (tadpole, tadpoled, git shim) first."
    (cd "$HERE" && cargo build --release --locked -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim) || die "build failed"
    BIN_DIR="$HERE/target/release"
fi
[ -d "$BIN_DIR" ] || die "--bin-dir does not exist: $BIN_DIR"
BIN_DIR="$(cd "$BIN_DIR" && pwd -P)"
for b in tadpole tadpoled git; do [ -x "$BIN_DIR/$b" ] || die "missing $BIN_DIR/$b"; done
REAL_GIT=/usr/bin/git
[ -x "$REAL_GIT" ] || die "no $REAL_GIT"

ROOT="$(safe_tmp_dir tadpole-rehearse "$SCRATCH_ROOT")" || exit 2
HOME_A="$ROOT/home"
HOME_B="$ROOT/home-app"
mkdir -p "$HOME_A" "$HOME_B" "$ROOT/log"

# The guard every command goes through: the home it is given must be inside our own scratch
# folder, and short enough for the service's socket path (a Unix socket allows about 100 bytes).
guard() {
    case "$1" in "$ROOT"/home*) ;; *) echo "rehearse-install: REFUSING: home '$1' is not inside the scratch folder" >&2; exit 2 ;; esac
    [ "$1" != "${REAL_HOME:-}" ] || { echo "rehearse-install: REFUSING: that is the real home" >&2; exit 2; }
    [ "$(printf '%s' "$1/Library/Application Support/Tadpole/tadpole.sock" | wc -c)" -lt 100 ] || { echo "rehearse-install: REFUSING: scratch path too long for the service socket" >&2; exit 2; }
}
REAL_HOME="$HOME"
guard "$HOME_A"; guard "$HOME_B"

# run <home> <command...>: a clean environment, the scratch home, system folders on PATH only.
run() {
    local h="$1"; shift
    guard "$h"
    env -i HOME="$h" PATH="/usr/bin:/bin:/usr/sbin:/sbin" SHELL=/bin/zsh \
        GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 \
        GIT_AUTHOR_NAME=Rehearse GIT_AUTHOR_EMAIL=rehearse@example.invalid \
        GIT_COMMITTER_NAME=Rehearse GIT_COMMITTER_EMAIL=rehearse@example.invalid "$@"
}

cleanup() {
    local status=$?
    for h in "$HOME_A" "$HOME_B"; do
        for t in "$h/.tadpole/bin/tadpole" "$BIN_DIR/tadpole"; do
            if [ -x "$t" ]; then run "$h" "$t" service stop >/dev/null 2>&1 && break; fi
        done
    done
    # Anything still running from the scratch folder (the path is unique to this run).
    pkill -f -- "$(printf '%s/' "$ROOT" | sed 's/[][\.*^$]/\\&/g')" >/dev/null 2>&1 || true
    if [ "$KEEP" = 1 ]; then echo "==> Kept $ROOT (remove it yourself: rm -rf '$ROOT')"; else safe_rm_rf "$ROOT"; fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# ---- the table --------------------------------------------------------------------------------
NAMES=(); RESULTS=(); DETAILS=(); NFAIL=0
record() { NAMES+=("$1"); RESULTS+=("$2"); DETAILS+=("$3"); [ "$2" = FAIL ] && NFAIL=$((NFAIL + 1)); printf '%-5s %s%s\n' "$2" "$1" "${3:+  ($3)}"; }
pass() { record "$1" PASS "${2:-}"; }
fail() { record "$1" FAIL "${2:-}"; }
skip() { record "$1" SKIP "${2:-}"; }
check() { # check <name> <command...>: PASS if it succeeds
    local n="$1"; shift
    if "$@" >/dev/null 2>&1; then pass "$n"; else fail "$n"; fi
}
sha() { shasum -a 256 "$1" 2>/dev/null | cut -d' ' -f1; }
running() { run "$1" "$2" service status 2>&1 | grep -q "is running"; }
step_line() { # step_line <log> <step id> <word>: the step's line starts with that word
    grep -Eq "^ +[0-9]+ +$2 +$3( |$)" "$1"
}

# ---- the fixture: one made-up repository ------------------------------------------------------
REPO="$ROOT/repo"
mkdir -p "$REPO"
run "$HOME_A" "$REAL_GIT" -C "$REPO" init -q -b main . >/dev/null 2>&1
echo hello > "$REPO/file.txt"
run "$HOME_A" "$REAL_GIT" -C "$REPO" add file.txt >/dev/null 2>&1
run "$HOME_A" "$REAL_GIT" -C "$REPO" commit -q -m one >/dev/null 2>&1

# A second set of programs that differ (one byte added, signed ad hoc again) for the upgrade.
V2="$ROOT/v2"
mkdir -p "$V2"
for f in tadpole tadpoled git; do
    cp "$BIN_DIR/$f" "$V2/$f" && printf 'x' >> "$V2/$f" && codesign --force --sign - "$V2/$f" >/dev/null 2>&1
done
T1="$BIN_DIR/tadpole"
INST="$HOME_A/.tadpole"
L="$ROOT/log"

echo "==> Rehearsing on $HOME_A (a throwaway home; your own home is not read or written)"

# 1. setup --dry-run changes nothing
run "$HOME_A" "$T1" setup --dry-run --from "$BIN_DIR" >"$L/dry.log" 2>&1; rc=$?
if [ "$rc" = 0 ] && [ "$(find "$HOME_A" -mindepth 1 | wc -l | tr -d ' ')" = 0 ] && grep -q "Nothing was changed" "$L/dry.log"; then pass "setup --dry-run prints the plan and changes nothing"; else fail "setup --dry-run prints the plan and changes nothing" "exit $rc"; fi

# 2. setup --yes
run "$HOME_A" "$T1" setup --yes --from "$BIN_DIR" >"$L/setup1.log" 2>&1; rc=$?
[ "$rc" = 0 ] && pass "setup --yes finishes" || fail "setup --yes finishes" "exit $rc; see below"
[ -f "$INST/install.json" ] && pass "install.json is written" || fail "install.json is written"
if [ -f "$INST/bin/tadpole" ] && [ -f "$INST/bin/tadpoled" ] && [ "$(sha "$INST/bin/tadpole")" = "$(sha "$BIN_DIR/tadpole")" ] && [ "$(sha "$INST/bin/tadpoled")" = "$(sha "$BIN_DIR/tadpoled")" ]; then pass "tadpole and tadpoled are copied, same checksums"; else fail "tadpole and tadpoled are copied, same checksums"; fi
if [ -x "$INST/shimbin/git" ] && [ "$(sha "$INST/shimbin/git")" = "$(sha "$BIN_DIR/git")" ] && grep -q "$REAL_GIT" "$INST/shimbin/git-shim.conf" 2>/dev/null; then pass "the shim is in shimbin and pins the real Git"; else fail "the shim is in shimbin and pins the real Git"; fi
T="$INST/bin/tadpole"
running "$HOME_A" "$T" && pass "the service is running (plain background process)" || fail "the service is running (plain background process)"
[ ! -e "$HOME_A/Library/LaunchAgents" ] && pass "no launch agent was written" || fail "no launch agent was written"
step_line "$L/setup1.log" path-line skipped && pass "the PATH line was not added without its flag" || fail "the PATH line was not added without its flag"
[ ! -e "$HOME_A/.zprofile" ] && pass "no shell file was touched" || fail "no shell file was touched"

# 3. run again: nothing to do
before="$(sha "$INST/bin/tadpole")$(sha "$INST/bin/tadpoled")$(sha "$INST/shimbin/git")"
run "$HOME_A" "$T" setup --yes --from "$BIN_DIR" >"$L/setup2.log" 2>&1; rc=$?
after="$(sha "$INST/bin/tadpole")$(sha "$INST/bin/tadpoled")$(sha "$INST/shimbin/git")"
if [ "$rc" = 0 ] && [ "$before" = "$after" ] && step_line "$L/setup2.log" binaries "already" && step_line "$L/setup2.log" shim "already"; then pass "running setup again says already done and changes nothing"; else fail "running setup again says already done and changes nothing" "exit $rc"; fi

# 4. the PATH line, only with its flag, once, and only in the scratch home
run "$HOME_A" "$T" setup --yes --from "$BIN_DIR" --add-path-line --shell zsh >"$L/path1.log" 2>&1
run "$HOME_A" "$T" setup --yes --from "$BIN_DIR" --add-path-line --shell zsh >"$L/path2.log" 2>&1
if [ "$(grep -c '# added by Tadpole' "$HOME_A/.zprofile" 2>/dev/null)" = 1 ]; then pass "--add-path-line writes one line, and not twice"; else fail "--add-path-line writes one line, and not twice"; fi

# 5. enrol a repository (named by --repo; setup never searches)
run "$HOME_A" "$T" setup --yes --from "$BIN_DIR" --repo "$REPO" >"$L/enrol.log" 2>&1; rc=$?
if [ "$rc" = 0 ] && [ -e "$REPO/.git/tadpole" ] && run "$HOME_A" "$T" inventory 2>&1 | grep -qF "$REPO"; then pass "--repo enrols the repository (marker in .git/tadpole, listed by inventory)"; else fail "--repo enrols the repository" "exit $rc"; fi

# 6. upgrade to different programs
run "$HOME_A" "$T" setup --yes --from "$V2" >"$L/upgrade.log" 2>&1; rc=$?
if [ "$rc" = 0 ] && [ "$(sha "$INST/bin/tadpole")" = "$(sha "$V2/tadpole")" ] && [ -d "$INST/previous" ]; then pass "upgrade replaces the programs and keeps one previous version"; else fail "upgrade replaces the programs and keeps one previous version" "exit $rc"; fi
step_line "$L/upgrade.log" upgrade-verify "done" && pass "upgrade verifies that what was there before is still there" || fail "upgrade verifies that what was there before is still there"
running "$HOME_A" "$T" && pass "the service runs again after the upgrade" || fail "the service runs again after the upgrade"
[ -e "$REPO/.git/tadpole" ] && pass "the repository stays enrolled across the upgrade" || fail "the repository stays enrolled across the upgrade"

# 7. rollback
run "$HOME_A" "$T" setup --rollback --yes >"$L/rollback.log" 2>&1; rc=$?
if [ "$rc" = 0 ] && [ "$(sha "$INST/bin/tadpole")" = "$(sha "$BIN_DIR/tadpole")" ] && [ "$(sha "$INST/bin/tadpoled")" = "$(sha "$BIN_DIR/tadpoled")" ]; then pass "rollback puts the earlier programs back"; else fail "rollback puts the earlier programs back" "exit $rc"; fi
running "$HOME_A" "$T" && pass "the service runs again after the rollback" || fail "the service runs again after the rollback"

# 8. uninstall
if run "$HOME_A" "$T" uninstall --help 2>&1 | grep -q '^tadpole uninstall'; then
    run "$HOME_A" "$T" uninstall --dry-run >"$L/un-dry.log" 2>&1; rc=$?
    { [ "$rc" = 0 ] && [ -f "$INST/bin/tadpole" ] && [ -f "$HOME_A/.zprofile" ]; } && pass "uninstall --dry-run changes nothing" || fail "uninstall --dry-run changes nothing" "exit $rc"
    cp "$T" "$ROOT/tadpole-for-uninstall"
    run "$HOME_A" "$ROOT/tadpole-for-uninstall" uninstall --yes >"$L/un.log" 2>&1; rc=$?
    [ "$rc" = 0 ] && pass "uninstall --yes finishes" || fail "uninstall --yes finishes" "exit $rc"
    { [ ! -e "$INST/bin/tadpole" ] && [ ! -e "$INST/bin/tadpoled" ] && [ ! -e "$INST/shimbin/git" ] && [ ! -e "$INST/install.json" ]; } && pass "the programs, the shim and install.json are gone" || fail "the programs, the shim and install.json are gone"
    { [ ! -f "$HOME_A/.zprofile" ] || ! grep -q '# added by Tadpole' "$HOME_A/.zprofile"; } && pass "the PATH line is gone" || fail "the PATH line is gone"
    run "$HOME_A" "$BIN_DIR/tadpole" service status >"$L/un-status.log" 2>&1
    if grep -q "is running" "$L/un-status.log"; then fail "the service is stopped"; else pass "the service is stopped"; fi
    { [ -f "$REPO/file.txt" ] && run "$HOME_A" "$REAL_GIT" -C "$REPO" status --porcelain >/dev/null 2>&1; } && pass "the repository and its files are untouched" || fail "the repository and its files are untouched"
    [ -d "$HOME_A/Library/Application Support/Tadpole" ] && pass "the registry stays (only --purge removes it)" || fail "the registry stays (only --purge removes it)"
    run "$HOME_A" "$ROOT/tadpole-for-uninstall" uninstall --yes >"$L/un2.log" 2>&1; rc=$?
    [ "$rc" = 0 ] && pass "uninstall again is safe" || fail "uninstall again is safe" "exit $rc"
else
    skip "uninstall" "this build has no tadpole uninstall"
fi

# 9. the programs inside Tadpole.app, on a second throwaway home
if [ -n "$APP" ]; then
    # Work on a COPY inside the scratch folder. Setup records the bundle it finds, and uninstall
    # then asks that bundle to quit (pgrep and osascript, which do not depend on HOME); with the
    # owner's real app that would quit a running app of the real account.
    APP_COPY="$ROOT/Tadpole.app"
    ditto "$APP" "$APP_COPY" || die "cannot copy $APP"
    APP="$APP_COPY"
    H="$APP/Contents/Helpers"
    run "$HOME_B" "$H/tadpole" setup --yes --from "$H" >"$L/app-setup.log" 2>&1; rc=$?
    IB="$HOME_B/.tadpole"
    if [ "$rc" = 0 ] && [ "$(sha "$IB/bin/tadpole")" = "$(sha "$H/tadpole")" ] && [ "$(sha "$IB/bin/tadpoled")" = "$(sha "$H/tadpoled")" ]; then pass "setup from the app's Contents/Helpers copies the programs"; else fail "setup from the app's Contents/Helpers copies the programs" "exit $rc"; fi
    [ -x "$IB/shimbin/git" ] && [ "$(sha "$IB/shimbin/git")" = "$(sha "$H/tadpole-git-shim")" ] && pass "the shim in the app (tadpole-git-shim) is installed as git in shimbin" || fail "the shim in the app (tadpole-git-shim) is installed as git in shimbin"
    recorded="$(sed -n 's/.*"app_path": *"\([^"]*\)".*/\1/p' "$IB/install.json" 2>/dev/null | head -1)"
    case "$recorded" in "$ROOT"/*) pass "the app was copied into the scratch folder first, and setup recorded only that copy" ;; *) fail "the app was copied into the scratch folder first, and setup recorded only that copy" "recorded: ${recorded:-nothing}" ;; esac
    running "$HOME_B" "$IB/bin/tadpole" && pass "the service started from the app's programs is running" || fail "the service started from the app's programs is running"
    if run "$HOME_B" "$IB/bin/tadpole" uninstall --help 2>&1 | grep -q '^tadpole uninstall'; then
        cp "$IB/bin/tadpole" "$ROOT/tadpole-app-uninstall"
        run "$HOME_B" "$ROOT/tadpole-app-uninstall" uninstall --yes >"$L/app-un.log" 2>&1 && [ ! -e "$IB/bin/tadpole" ] && pass "uninstall removes what the app's setup placed" || fail "uninstall removes what the app's setup placed"
    fi
else
    skip "the app's Contents/Helpers" "no --app given"
fi

# 10. the finished image
if [ -n "$DMG" ]; then
    "$HERE/scripts/verify-release.sh" "$DMG" --no-smoke >"$L/verify.log" 2>&1 && pass "verify-release.sh passes on the image" || { fail "verify-release.sh passes on the image"; tail -8 "$L/verify.log"; }
else
    skip "verify-release.sh" "no --dmg given"
fi

# 11. what is deliberately not rehearsed
skip "login agents (launchd)" "not rehearsed here: the programs call /bin/launchctl by absolute path, so a fake cannot stand in, and a scratch home does not give launchd another user; covered by the unit tests with a fake host, and by hand on a fresh account"

echo
echo "==> Table"
for i in "${!NAMES[@]}"; do printf '  %-5s %s%s\n' "${RESULTS[$i]}" "${NAMES[$i]}" "${DETAILS[$i]:+  ($(printf '%s' "${DETAILS[$i]}" | cut -c1-70))}"; done
echo
if [ "$NFAIL" -gt 0 ]; then
    echo "==> $NFAIL step(s) FAILED. Last lines of each setup log:"
    for f in "$L"/*.log; do echo "--- ${f##*/}"; tail -4 "$f"; done
    exit 1
fi
echo "==> No step failed."

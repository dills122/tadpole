#!/usr/bin/env bash
# macOS Bash 3.2+. Self-tests for scripts/gui-update-run.sh: the headless parts only, with fakes.
# Nothing here opens an app, a window or a server, builds anything, or touches the account's Library,
# launchd, LaunchServices or preferences: every system command is a fake that records its arguments.
#   bash scripts/test-gui-update-run.sh       exit 0 all pass, 1 a test failed, 2 setup error
set -u
export LC_ALL=C
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
T="$(safe_tmp_dir guirun-test /tmp)" || exit 2
held=""
cleanup() {
    if [ -n "$held" ]; then
        rm -f "$R/state/hold"
        wait "$held" 2>/dev/null
    fi
    safe_rm_rf "$T" >/dev/null 2>&1
}
trap cleanup EXIT
PY="$(command -v python3)" || { echo "python3 required" >&2; exit 2; }
LIB="$HERE/scripts/lib-gui-update-run.py"
PASS=0; FAIL=0
ok() { PASS=$((PASS + 1)); printf 'ok   %s\n' "$1"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL %s\n' "$1"; }
check() { # check <name> <command...>
    local name="$1"; shift
    if "$@" >"$T/last.out" 2>&1; then ok "$name"; else bad "$name"; sed 's/^/     /' "$T/last.out"; fi
}
refuses() { # refuses <name> <command...>: must exit nonzero
    local name="$1"; shift
    if "$@" >"$T/last.out" 2>&1; then bad "$name (expected a refusal)"; sed 's/^/     /' "$T/last.out"; else ok "$name"; fi
}

# ---------- fakes ----------
FAKES="$T/fakes"; mkdir -p "$FAKES"
CALLS="$T/calls.log"; : >"$CALLS"
for tool in open lsregister launchctl defaults lsof log; do
    cat >"$FAKES/$tool" <<EOF
#!/bin/bash
printf '%s %s\n' "$tool" "\$*" >>"$CALLS"
case "$tool \$1" in
"launchctl list") cat "$T/launchctl-list" 2>/dev/null ;;
"lsof -p") cat "$T/lsof-out" 2>/dev/null ;;
"open "*) case "\$*" in *Probe.app*) [ -f "$T/probe-content" ] && cp "$T/probe-content" "\$GUIRUN_TEST_PROBE_OUT" ;; esac ;;
esac
exit 0
EOF
    chmod 755 "$FAKES/$tool"
done
cat >"$FAKES/ps" <<EOF
#!/bin/bash
# Fake ps: "-axo pid=,command=" prints the table; "-o command= -p PID" prints that row's command.
table="$T/ps-table"
pid=""
while [ \$# -gt 0 ]; do case "\$1" in -p) pid="\$2"; shift 2 ;; *) shift ;; esac; done
if [ -n "\$pid" ]; then awk -v p="\$pid" '\$1 == p { sub(/^[ ]*[0-9]+[ ]+/, ""); print; f=1 } END { exit f ? 0 : 1 }' "\$table"; else cat "\$table" 2>/dev/null; fi
EOF
chmod 755 "$FAKES/ps"
export GUIRUN_TEST_FAKES=1 GUIRUN_PS="$FAKES/ps" GUIRUN_OPEN="$FAKES/open" GUIRUN_LSREGISTER="$FAKES/lsregister" \
    GUIRUN_LAUNCHCTL="$FAKES/launchctl" GUIRUN_DEFAULTS="$FAKES/defaults" GUIRUN_LSOF="$FAKES/lsof" GUIRUN_LOG="$FAKES/log"
ACCOUNT="$T/account"; mkdir -p "$ACCOUNT/Library/Preferences" "$ACCOUNT/Library/Caches"
export GUIRUN_ACCOUNT_HOME="$ACCOUNT"
# shellcheck source=gui-update-run.sh
. "$HERE/scripts/gui-update-run.sh"

# A marked scratch root shaped like `prepare` leaves it.
make_root() {
    local r
    r="$(safe_tmp_dir tp-gui "$T")" || return 1
    : >"$r/.guirun-root"
    mkdir -p "$r/home/.tadpole" "$r/state" "$r/Applications/Tadpole.app/Contents/MacOS" "$r/Applications/Tadpole.app/Contents/Resources" "$r/probe"
    printf '%s\n' "$r"
}

# ---------- usage ----------
refuses "unknown command is refused" bash "$HERE/scripts/gui-update-run.sh" frobnicate
refuses "start without --go is refused" bash "$HERE/scripts/gui-update-run.sh" start
check "start without --go opened nothing" bash -c '! grep -q "^open " "$1"' _ "$CALLS"

# ---------- stub helper ----------
R="$(make_root)" || exit 2
APP="$R/Applications/Tadpole.app"
cp "$HERE/scripts/lib-gui-stub-tadpole.sh" "$APP/Contents/Resources/guirun-tadpole-stub.sh"
plutil -create xml1 "$APP/Contents/Info.plist"
plutil -insert CFBundleShortVersionString -string 9.0.0-guirun.1 "$APP/Contents/Info.plist"
STUB="$APP/Contents/Resources/guirun-tadpole-stub.sh"
printf '{"version":"9.0.0-guirun.1"}\n' >"$R/home/.tadpole/install.json"
json_get() { "$PY" -I -c 'import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1], {"d": d}))' "$1"; }
check "stub dry run is a would_change report" bash -c 'HOME="$1/home" bash "$2" --json setup --dry-run --app /x | "$3" -I -c "import json,sys; d=json.load(sys.stdin); assert d[\"dry_run\"] and d[\"outcome\"]==\"would_change\""' _ "$R" "$STUB" "$PY"
up="$(HOME="$R/home" bash "$STUB" --json setup --dry-run --app /x | json_get '[s["status"] for s in d["steps"] if s["id"]=="upgrade-prep"][0]')"
[ "$up" = already_done ] && ok "stub: same version -> no upgrade pending" || bad "stub: same version gave $up"
printf '{"version":"9.0.0-guirun.0"}\n' >"$R/home/.tadpole/install.json"
up="$(HOME="$R/home" bash "$STUB" --json setup --dry-run --app /x | json_get '[s["status"] for s in d["steps"] if s["id"]=="upgrade-prep"][0]')"
[ "$up" = would_do ] && ok "stub: older record -> upgrade pending" || bad "stub: older record gave $up"
refuses "stub refuses launchers" env HOME="$R/home" bash "$STUB" launchers list --all --json
refuses "stub refuses a real run without --yes" env HOME="$R/home" bash "$STUB" --json setup
refuses "stub refuses a home outside a marked scratch root" env HOME="$T/account" bash "$STUB" --json setup --dry-run
out="$(HOME="$R/home" bash "$STUB" --json setup --app /x --yes)"
[ "$(printf '%s' "$out" | json_get 'd["outcome"]')" = "done" ] && ok "stub: real run without hold is done" || bad "stub: real run output $out"
[ "$(plutil -extract version raw -o - "$R/home/.tadpole/install.json")" = 9.0.0-guirun.1 ] && ok "stub: real run writes this bundle's version" || bad "stub: install.json not updated"
: >"$R/state/hold"
HOME="$R/home" "$PY" -I "$HERE/scripts/check-children.py" --timeout 15 bash "$STUB" --json setup --yes >"$T/held.out" 2>&1 &
held=$!
n=0; while [ ! -f "$R/state/setup-running" ] && [ "$n" -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
if [ -f "$R/state/setup-running" ] && kill -0 "$held" 2>/dev/null; then ok "stub: held run keeps running while the hold file exists"; else bad "stub: held run did not hold"; fi
rm -f "$R/state/hold"
n=0; while kill -0 "$held" 2>/dev/null && [ "$n" -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
if ! kill -0 "$held" 2>/dev/null && [ ! -f "$R/state/setup-running" ] && grep -q '"outcome":"done"' "$T/held.out"; then ok "stub: held run finishes after busy off"; else bad "stub: held run did not finish"; kill "$held" 2>/dev/null; fi
wait "$held" 2>/dev/null || bad "held setup failed or left children"
held=""
check "stub log records hold start and end" grep -q "hold-end" "$R/state/stub.log"

# ---------- Info.plist rewrite ----------
KEY="$("$PY" -I -c 'import base64,os; print(base64.b64encode(os.urandom(32)).decode())')"
mk_plist() {
    plutil -create xml1 "$1"
    plutil -insert CFBundleIdentifier -string "${2:-io.github.dills122.tadpole}" "$1"
    plutil -insert SUFeedURL -string https://tadpole.shrimpworks.dev/appcast.xml "$1"
}
mk_plist "$T/Info.plist"
check "plist rewrite succeeds" "$PY" -I -B "$LIB" plist --info "$T/Info.plist" --bundle-id io.github.dills122.tadpole.guirun \
    --version 9.0.0-guirun.2 --build 900002 --public-key "$KEY" --env CFFIXED_USER_HOME=/s/home --env TADPOLE_SOCKET=/s/sock
v() { plutil -extract "$1" raw -o - "$T/Info.plist" 2>/dev/null; }
[ "$(v CFBundleIdentifier)" = io.github.dills122.tadpole.guirun ] && ok "plist: scratch identifier" || bad "plist: identifier $(v CFBundleIdentifier)"
[ "$(v CFBundleShortVersionString)/$(v CFBundleVersion)" = 9.0.0-guirun.2/900002 ] && ok "plist: version and build" || bad "plist: version"
[ "$(v SUFeedURL)" = https://127.0.0.1:9/appcast.xml ] && ok "plist: Info.plist feed is https (isUsable) and unreachable" || bad "plist: feed $(v SUFeedURL)"
[ "$(v SUPublicEDKey)" = "$KEY" ] && ok "plist: throwaway public key" || bad "plist: key"
[ "$(v LSEnvironment.CFFIXED_USER_HOME)" = /s/home ] && ok "plist: LSEnvironment carries the scratch home" || bad "plist: LSEnvironment"
[ "$(v NSAppTransportSecurity.NSAllowsLocalNetworking)" = true ] && ok "plist: local-network ATS exception" || bad "plist: ATS"
mk_plist "$T/Info2.plist"
refuses "plist refuses the real bundle identifier" "$PY" -I -B "$LIB" plist --info "$T/Info2.plist" --bundle-id io.github.dills122.tadpole --version 1 --build 1 --public-key "$KEY"
refuses "plist refuses a key that is not 32 bytes" "$PY" -I -B "$LIB" plist --info "$T/Info2.plist" --bundle-id io.github.dills122.tadpole.guirun --version 1 --build 1 --public-key abc=
mk_plist "$T/Info3.plist" com.example.other
refuses "plist refuses a bundle that is not Tadpole" "$PY" -I -B "$LIB" plist --info "$T/Info3.plist" --bundle-id io.github.dills122.tadpole.guirun --version 1 --build 1 --public-key "$KEY"

# ---------- owner canary ----------
FH="$T/fakehome"; mkdir -p "$FH/.tadpole/bin" "$FH/Library/Application Support/Tadpole" "$T/FakeApp.app/Contents"
printf 'cli' >"$FH/.tadpole/bin/tadpole"; printf '{"version":"x"}' >"$FH/.tadpole/install.json"; printf 'p' >"$T/FakeApp.app/Contents/Info.plist"
printf '["running", 4242]' >"$T/service.json"
CAN=(--home "$FH" --service-file "$T/service.json" --app-path "$T/FakeApp.app")
check "canary snapshot" "$PY" -I -B "$LIB" canary-snapshot "${CAN[@]}" --out "$T/canary.raw" --public "$T/canary-before.json"
check "canary unchanged compares clean" "$PY" -I -B "$LIB" canary-compare "${CAN[@]}" --before "$T/canary.raw" --public "$T/canary-after.json"
printf '{"version":"y"}' >"$FH/.tadpole/install.json"
refuses "canary detects a changed install.json" "$PY" -I -B "$LIB" canary-compare "${CAN[@]}" --before "$T/canary.raw" --public "$T/canary-after.json"
cp "$T/last.out" "$T/canary.out"
check "canary names the changed surface" grep -q install_record "$T/canary.out"
printf '{"version":"x"}' >"$FH/.tadpole/install.json"
printf '["running", 4343]' >"$T/service.json"
refuses "canary detects a new service pid" "$PY" -I -B "$LIB" canary-compare "${CAN[@]}" --before "$T/canary.raw" --public "$T/canary-after.json"
printf '["running", 4242]' >"$T/service.json"
printf 'cli2' >"$FH/.tadpole/bin/tadpole"
refuses "canary detects a changed program checksum" "$PY" -I -B "$LIB" canary-compare "${CAN[@]}" --before "$T/canary.raw" --public "$T/canary-after.json"

# ---------- process discovery and kill safety ----------
R2="$(make_root)" || exit 2
EXE="$R2/Applications/Tadpole.app/Contents/MacOS/TadpoleMenuBar"
# 505 is a scenario watcher: its arguments name the scratch executable, but it is not an app.
printf '  101 /Applications/Tadpole.app/Contents/MacOS/TadpoleMenuBar\n  202 %s\n  303 /usr/bin/python3 -I -B serve %s/feed\n  404 /bin/zsh\n  505 /opt/homebrew/bin/python3 -I -B /x/lib-gui-update-run.py watch --exe %s --info %s/Applications/Tadpole.app/Contents/Info.plist\n' "$EXE" "$R2" "$EXE" "$R2" >"$T/ps-table"
[ "$(real_app_pids "$R2")" = 101 ] && ok "real Tadpole app is found outside the scratch root" || bad "real_app_pids: $(real_app_pids "$R2")"
[ "$(scratch_app_pids "$R2")" = 202 ] && ok "scratch app is found by its exact executable" || bad "scratch_app_pids: $(scratch_app_pids "$R2")"
refuses "kill_verified refuses a pid outside the scratch root" kill_verified 404 "$R2"
refuses "kill_verified refuses the real app" kill_verified 101 "$R2"

# ---------- start refusals ----------
: >"$CALLS"
refuses "start refuses while the real Tadpole app runs" bash -c '. "$1"; cmd_start --go --root "$2"' _ "$HERE/scripts/gui-update-run.sh" "$R2"
check "start opened nothing while the real app ran" bash -c '! grep -q "^open " "$1"' _ "$CALLS"
printf '  303 /usr/bin/python3 -I -B serve %s/feed\n  304 /usr/bin/sandbox-exec -f %s/state/daemon.sb %s/bin/tadpoled\n  505 /opt/homebrew/bin/python3 -I -B /x/lib-gui-update-run.py watch --exe %s --info x\n' "$R2" "$R2" "$R2" "$EXE" >"$T/ps-table"
[ -z "$(real_app_pids "$R2")" ] && ok "a scenario watcher is not taken for the real app" || bad "real_app_pids counted the watcher: $(real_app_pids "$R2")"
printf '  202 %s\n' "$EXE" >"$T/ps-table"
refuses "start refuses while a scratch app already runs" bash -c '. "$1"; cmd_start --go --root "$2"' _ "$HERE/scripts/gui-update-run.sh" "$R2"
printf '  303 /usr/bin/python3 -I -B serve %s/feed\n  304 /usr/bin/sandbox-exec -f %s/state/daemon.sb %s/bin/tadpoled\n' "$R2" "$R2" "$R2" >"$T/ps-table"
printf '303\n' >"$R2/state/server.pid"; printf '304\n' >"$R2/state/daemon.pid"
mkdir -p "$R2/probe/GuirunProbe.app"
printf 'CFFIXED_USER_HOME=/Users/someone\nHOME=/Users/someone\nTADPOLE_SOCKET=\nTMPDIR=\nNSHomeDirectory=/Users/someone\n' >"$T/probe-content"
export GUIRUN_TEST_PROBE_OUT="$R2/state/probe.out"
: >"$CALLS"
refuses "start refuses when LaunchServices did not pass the scratch home" bash -c '. "$1"; GUIRUN_PROBE_WAIT=1 cmd_start --go --root "$2"' _ "$HERE/scripts/gui-update-run.sh" "$R2"
check "probe was opened, the app was not" bash -c 'grep -q "^open .*Probe.app" "$1" && ! grep -q "^open .*Tadpole.app" "$1"' _ "$CALLS"
SOCK="$R2/home/Library/Application Support/Tadpole/tadpole.sock"
printf 'CFFIXED_USER_HOME=%s/home\nHOME=%s/home\nTADPOLE_SOCKET=%s\nTMPDIR=%s/tmp/\nNSHomeDirectory=%s/home\n' "$R2" "$R2" "$SOCK" "$R2" "$R2" >"$T/probe-ok"
check "probe_ok accepts the scratch home" probe_ok "$T/probe-ok" "$R2"
# Measured on the owner's Mac (2026-12-11): Foundation reports the home through the /tmp alias of /private/tmp,
# and LaunchServices keeps its own HOME and TMPDIR.
R2ALIAS="/tmp${R2#/private/tmp}"
printf 'CFFIXED_USER_HOME=%s/home\nHOME=/Users/someone\nTADPOLE_SOCKET=%s\nTMPDIR=/var/folders/x/T/\nNSHomeDirectory=%s/home\n' "$R2" "$SOCK" "$R2ALIAS" >"$T/probe-alias"
check "probe_ok accepts the same home through the /tmp alias" probe_ok "$T/probe-alias" "$R2"
printf 'CFFIXED_USER_HOME=%s/home\nTADPOLE_SOCKET=%s\nNSHomeDirectory=/Users/someone\n' "$R2" "$SOCK" >"$T/probe-wrong"
refuses "probe_ok rejects a Foundation home outside the scratch" probe_ok "$T/probe-wrong" "$R2"
printf 'CFFIXED_USER_HOME=%s/home\nTADPOLE_SOCKET=%s\nNSHomeDirectory=\n' "$R2" "$SOCK" >"$T/probe-empty"
refuses "probe_ok rejects an empty Foundation home" probe_ok "$T/probe-empty" "$R2"
check "same_dir resolves the /tmp alias" same_dir "$R2ALIAS/home" "$R2/home"
refuses "same_dir rejects two missing folders" same_dir /nonexistent/a /nonexistent/a
refuses "probe_ok rejects the real home" probe_ok "$T/probe-content" "$R2"

# ---------- account leftovers: only scratch identifiers ----------
mkdir -p "$ACCOUNT/Library/Caches/io.github.dills122.tadpole.guirun/org.sparkle-project.Sparkle" "$ACCOUNT/Library/Caches/io.github.dills122.tadpole" \
    "$ACCOUNT/Library/HTTPStorages/io.github.dills122.tadpole.guirun" "$ACCOUNT/Library/Saved Application State/io.github.dills122.tadpole.guirun.savedState"
: >"$ACCOUNT/Library/Preferences/io.github.dills122.tadpole.guirun.plist"
: >"$ACCOUNT/Library/Preferences/io.github.dills122.tadpole.plist"
: >"$ACCOUNT/Library/Preferences/io.github.dills122.tadpole.guirun.probe.plist"
printf 'PID\tStatus\tLabel\n-\t0\tio.github.dills122.tadpole.guirun-sparkle-updater\n123\t0\tio.github.dills122.tadpole.service\n-\t0\tio.github.dills122.tadpole-sparkle-updater\n-\t0\tio.github.dills122.tadpole.guirun-sparkle-progress-extra\n' >"$T/launchctl-list"
n_left="$(account_leftovers | wc -l | tr -d ' ')"
[ "$n_left" = 5 ] && ok "leftover listing finds the five scratch items" || { bad "leftover listing found $n_left"; account_leftovers; }
: >"$CALLS"
check "leftover cleanup runs" clean_account_leftovers
[ -z "$(account_leftovers)" ] && ok "leftover cleanup removed every scratch item" || bad "leftovers remain: $(account_leftovers)"
if [ -d "$ACCOUNT/Library/Caches/io.github.dills122.tadpole" ] && [ -f "$ACCOUNT/Library/Preferences/io.github.dills122.tadpole.plist" ]; then ok "leftover cleanup kept the real app's cache and preferences"; else bad "leftover cleanup touched the real app's files"; fi
check "launchctl remove only for the exact scratch installer label" bash -c 'grep "^launchctl remove" "$1" | grep -qx "launchctl remove io.github.dills122.tadpole.guirun-sparkle-updater" && [ "$(grep -c "^launchctl remove" "$1")" = 1 ]' _ "$CALLS"
check "defaults delete only for scratch domains" bash -c '[ "$(grep "^defaults delete" "$1" | grep -vc "guirun")" = 0 ] && grep -q "^defaults delete io.github.dills122.tadpole.guirun$" "$1"' _ "$CALLS"

# ---------- scenarios: verdict and observed state ----------
[ "$(verdict 1 y,y)" = PASS ] && ok "verdict: observed ok and all yes is PASS" || bad "verdict y,y"
[ "$(verdict 1 y,n)" = FAIL ] && ok "verdict: one no is FAIL" || bad "verdict y,n"
[ "$(verdict 0 y,y)" = FAIL ] && ok "verdict: observed failure is FAIL" || bad "verdict observed"
[ "$(verdict 1 '')" = FAIL ] && ok "verdict: missing answers are FAIL" || bad "verdict empty"
[ "$(verdict 1 y,maybe)" = FAIL ] && ok "verdict: an answer that is not y/n is FAIL" || bad "verdict maybe"
observed S1 200 300 9.0.0-guirun.2 0 0 >/dev/null && ok "S1 observed: new pid on the new version" || bad "S1 observed new pid"
observed S1 200 200 9.0.0-guirun.1 0 0 >/dev/null && bad "S1 observed: same pid must fail" || ok "S1 observed: same pid on the old version fails"
observed S2 200 "" 9.0.0-guirun.1 0 0 >/dev/null && ok "S2 observed: app gone" || bad "S2 observed"
observed S2 200 200 9.0.0-guirun.1 0 0 >/dev/null && bad "S2 observed: still running must fail" || ok "S2 observed: still running fails"
observed S3 200 200 9.0.0-guirun.1 1 0 >/dev/null && ok "S3 observed: same pid while setup is held" || bad "S3 observed"
observed S3 200 200 9.0.0-guirun.1 0 0 >/dev/null && bad "S3 observed: not busy must fail" || ok "S3 observed: without a held setup fails"
observed S4 200 300 9.0.0-guirun.2 0 1 >/dev/null && ok "S4 observed: relaunched after a held setup ended" || bad "S4 observed"
observed S4 200 300 9.0.0-guirun.2 0 0 >/dev/null && bad "S4 observed: no hold must fail" || ok "S4 observed: relaunch without a held setup fails"
observed S5 200 "" 9.0.0-guirun.2 0 0 >/dev/null && ok "S5 observed: app gone" || bad "S5 observed"
EV="$T/evidence"; mkdir -p "$EV"
record_result "$EV" S1 PASS "observed text" "y,y"
check "results file gets one tab-separated line" bash -c '[ "$(grep -c "^S1	PASS	" "$1/results.tsv")" = 1 ]' _ "$EV"

# S3 end: recorded while held, then the held setup is released for S4.
R3="$(make_root)" || exit 2
EV3="$T/evidence3"; mkdir -p "$EV3"; printf '%s\n' "$EV3" >"$R3/state/evidence"
plutil -create xml1 "$R3/Applications/Tadpole.app/Contents/Info.plist"
plutil -insert CFBundleShortVersionString -string 9.0.0-guirun.1 "$R3/Applications/Tadpole.app/Contents/Info.plist"
printf '  505 %s\n' "$(app_exe "$R3")" >"$T/ps-table"
printf '505\t2026-12-11 08:00:00\t0\n' >"$R3/state/S3.before"
printf 'x hold-start\n' >"$R3/state/stub.log"
: >"$R3/state/hold"; printf '1\n' >"$R3/state/setup-running"
check "S3 end records PASS for a held setup and yes answers" scenario_end "$R3" S3 y,y,y
check "S3 end wrote the result" grep -q "^S3	PASS	" "$EV3/results.tsv"
[ ! -e "$R3/state/hold" ] && ok "S3 end releases the held setup for S4" || bad "S3 end left the hold in place"
refuses "S3 end with a no answer is a FAIL" scenario_end "$R3" S3 y,n,y
check "the FAIL is recorded" grep -q "^S3	FAIL	" "$EV3/results.tsv"

lines_before="$(wc -l <"$EV3/results.tsv" | tr -d ' ')"
: >"$R3/state/hold"; printf '1\n' >"$R3/state/setup-running"
cp "$R3/state/S3.before" "$R3/state/S1.before"
refuses "S3 end refuses fewer answers than questions" bash -c '. "$1"; scenario_end "$2" S3 y' _ "$HERE/scripts/gui-update-run.sh" "$R3"
refuses "S1 end refuses more answers than questions" bash -c '. "$1"; scenario_end "$2" S1 y,y,y' _ "$HERE/scripts/gui-update-run.sh" "$R3"
[ "$(wc -l <"$EV3/results.tsv" | tr -d ' ')" = "$lines_before" ] && ok "a wrong answer count records nothing" || bad "a wrong answer count was recorded"
refuses "S4 begin refuses while an earlier setup is still held" bash -c '. "$1"; scenario_begin "$2" S4' _ "$HERE/scripts/gui-update-run.sh" "$R3"

# Measured at the GUI run: with a downloaded update waiting, Sparkle's installer jobs are alive; quitting the app
# first lets Sparkle install (and maybe relaunch) on exit. teardown and reset must drop those jobs first.
R4="$(make_root)" || exit 2
mkdir -p "$T/ev4"; printf '%s\n' "$T/ev4" >"$R4/state/evidence"
printf 'PID\tStatus\tLabel\n75968\t0\tio.github.dills122.tadpole.guirun-sparkle-updater\n' >"$T/launchctl-list"
: >"$CALLS"; : >"$T/ps-table"
order_check() { # order_check <command>: quit_scratch_apps must run after the installer job was removed
    bash -c '. "$1"; calls="$2"; out="$3"; quit_scratch_apps() { grep -q "^launchctl remove io.github.dills122.tadpole.guirun-sparkle-updater$" "$calls" && echo ordered >>"$out"; }; wait_installer_gone() { :; }; '"$1" \
        _ "$HERE/scripts/gui-update-run.sh" "$CALLS" "$T/order.out"
}
: >"$T/order.out"
order_check 'teardown_root "'"$R4"'" >/dev/null 2>&1'
check "teardown drops Sparkle's scratch installer jobs before quitting the app" grep -q ordered "$T/order.out"
: >"$CALLS"; : >"$T/order.out"
R5="$(make_root)" || exit 2
mkdir -p "$R5/pristine/old/Tadpole.app/Contents"; : >"$R5/pristine/old/Tadpole.app/Contents/Info.plist"
order_check 'cmd_reset "'"$R5"'" >/dev/null 2>&1'
check "reset drops Sparkle's scratch installer jobs before quitting the app" grep -q ordered "$T/order.out"
: >"$T/launchctl-list"

printf '\n%s passed, %s failed\n' "$PASS" "$FAIL"
[ "$FAIL" = 0 ]

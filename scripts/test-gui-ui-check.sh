#!/usr/bin/env bash
# macOS Bash 3.2+. Self-tests for scripts/gui-ui-check.sh: the headless parts only, with fakes.
# Nothing here opens an app, a window or a server, builds the app, or touches the account's Library, launchd,
# LaunchServices or preferences: every system command is a fake that records its arguments. The fixture test
# runs the real fixture builder (about 200 `git worktree add` in a temp folder, /usr/bin/git, no global config).
#   bash scripts/test-gui-ui-check.sh       exit 0 all pass, 1 a test failed, 2 setup error
set -u
export LC_ALL=C
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
T="$(safe_tmp_dir uicheck-test /tmp)" || exit 2
T="$(cd "$T" && pwd -P)"
SLEEPER=""
stop_sleeper() {
    if [ -n "$SLEEPER" ]; then
        kill "$SLEEPER" 2>/dev/null
        wait "$SLEEPER" 2>/dev/null
        SLEEPER=""
    fi
}
trap 'stop_sleeper; safe_rm_rf "$T" >/dev/null 2>&1' EXIT
PY="$(command -v python3)" || { echo "python3 required" >&2; exit 2; }
UILIB="$HERE/scripts/lib-gui-ui-check.py"
GLIB="$HERE/scripts/lib-gui-update-run.py"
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
    printf '#!/bin/bash\nprintf "%%s %%s\\n" "%s" "$*" >>"%s"\nexit 0\n' "$tool" "$CALLS" >"$FAKES/$tool"
    chmod 755 "$FAKES/$tool"
done
cat >"$FAKES/ps" <<EOF
#!/bin/bash
table="$T/ps-table"
pid=""
while [ \$# -gt 0 ]; do case "\$1" in -p) pid="\$2"; shift 2 ;; *) shift ;; esac; done
if [ -n "\$pid" ]; then awk -v p="\$pid" '\$1 == p { sub(/^[ ]*[0-9]+[ ]+/, ""); print; f=1 } END { exit f ? 0 : 1 }' "\$table"; else cat "\$table" 2>/dev/null; fi
EOF
chmod 755 "$FAKES/ps"
: >"$T/ps-table"
export GUIRUN_TEST_FAKES=1 GUIRUN_PS="$FAKES/ps" GUIRUN_OPEN="$FAKES/open" GUIRUN_LSREGISTER="$FAKES/lsregister" \
    GUIRUN_LAUNCHCTL="$FAKES/launchctl" GUIRUN_DEFAULTS="$FAKES/defaults" GUIRUN_LSOF="$FAKES/lsof" GUIRUN_LOG="$FAKES/log"
ACCOUNT="$T/account"; mkdir -p "$ACCOUNT/Library/Preferences"
export GUIRUN_ACCOUNT_HOME="$ACCOUNT"
SCRIPT="$HERE/scripts/gui-ui-check.sh"
# shellcheck source=gui-ui-check.sh
. "$SCRIPT"
# shellcheck disable=SC2034 # read by the sourced resolve_root and prepare
TMP_PARENT="$T"

make_root() { # a marked UI-check root shaped like `prepare` leaves it
    local r
    r="$(safe_tmp_dir tp-ui "$T")" || return 1
    : >"$r/.uicheck-root"; : >"$r/.guirun-root"
    mkdir -p "$r/home/.tadpole" "$r/state" "$r/tmp" "$r/Applications/Tadpole.app/Contents/Resources"
    evid="$(safe_tmp_dir tp-ui-evidence "$T")" || return 1
    printf '%s\n' "$evid" >"$r/state/evidence"
    printf '%s\n' "$r"
}

# ---------- usage ----------
refuses "unknown command is refused" bash "$SCRIPT" frobnicate
refuses "start without --go is refused" bash "$SCRIPT" start
check "start without --go opened nothing" bash -c '! grep -q "^open " "$1"' _ "$CALLS"
refuses "unknown scenario is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario frob' _ "$SCRIPT" "$T"

# ---------- roots: only UI-check roots, never a GUI-run root ----------
G="$(safe_tmp_dir tp-gui "$T")"; : >"$G/.guirun-root"
check "a GUI-run root is not a UI-check root" bash -c '. "$1"; ! is_root "$2"' _ "$SCRIPT" "$G"
refuses "no UI-check root: resolve_root refuses" resolve_root
R="$(make_root)" || exit 2
[ "$(resolve_root)" = "$R" ] && ok "resolve_root finds the one UI-check root, not the GUI-run one" || bad "resolve_root: $(resolve_root 2>&1)"
R2="$(make_root)" || exit 2
refuses "two UI-check roots: resolve_root asks for --root" resolve_root
[ "$(resolve_root "$R2")" = "$R2" ] && ok "resolve_root --root picks the given root" || bad "resolve_root --root"
safe_rm_rf "$R2"
[ "$SCRATCH_ID" = io.github.dills122.tadpole.uicheck ] && ok "own scratch identifier, not the GUI-run one" || bad "identifier $SCRATCH_ID"

# ---------- stub helper (sealed as guirun-tadpole-stub.sh; setup goes to the GUI-run stub) ----------
RES="$R/Applications/Tadpole.app/Contents/Resources"
cp "$HERE/scripts/lib-gui-ui-check-stub.sh" "$RES/guirun-tadpole-stub.sh"
cp "$HERE/scripts/lib-gui-stub-tadpole.sh" "$RES/guirun-setup-stub.sh"
plutil -create xml1 "$R/Applications/Tadpole.app/Contents/Info.plist"
plutil -insert CFBundleShortVersionString -string 9.0.0-guirun.1 "$R/Applications/Tadpole.app/Contents/Info.plist"
STUB="$RES/guirun-tadpole-stub.sh"
stub() { HOME="$R/home" /bin/bash "$STUB" "$@"; }
json_ok() { "$PY" -I -c 'import json, sys; d = json.load(sys.stdin); sys.exit(0 if eval(sys.argv[1]) else 1)' "$1"; }
check "launchers list: two scratch launchers, service running" bash -c 'HOME="$1/home" /bin/bash "$2" launchers list --all --json | "$3" -I -c "import json,sys; d=json.load(sys.stdin); assert d[\"service_running\"] and [l[\"state\"] for l in d[\"launchers\"]] == [\"not_set_up\", \"working\"]"' _ "$R" "$STUB" "$PY"
check "dry run answers Preview 1" bash -c 'HOME="$1/home" /bin/bash "$2" launchers setup claude_cli --dry-run --json | grep -q "\"tail\":\"Preview 1. Nothing was changed.\""' _ "$R" "$STUB"
check "the next dry run is Preview 2 (undo)" bash -c 'HOME="$1/home" /bin/bash "$2" launchers undo codex_cli --dry-run --json | grep -q "Preview 2"' _ "$R" "$STUB"
out="$(stub launchers setup claude_cli --dry-run --json)"
printf '%s' "$out" | json_ok 'd["dry_run"] and d["outcome"] == "would_change" and d["names"] == ["Claude Code"] and d["steps"][0]["status"] == "would_do"' &&
    ok "dry-run JSON has the fields the app decodes" || bad "dry-run JSON: $out"
printf '8\n' >"$R/state/launchers-delay"; : >"$R/state/launcher-previews"
out="$(stub launchers setup claude_cli --dry-run --json)"
if tail -n 2 "$R/state/stub.log" | grep -q 'preview 1 waits 8 s' && printf '%s' "$out" | grep -q 'Preview 1'; then
    ok "launchers-delay: the preview waits 8 s (logged; not waited in tests) and renumbers from 1"
else bad "delay: $(tail -n 2 "$R/state/stub.log") $out"; fi
printf '999\n' >"$R/state/launchers-delay"
out="$(stub launchers setup claude_cli --dry-run --json)"
tail -n 2 "$R/state/stub.log" | grep -q 'preview 2 waits 60 s' && ok "a delay above 60 s is capped at 60" || bad "cap: $(tail -n 2 "$R/state/stub.log")"
rm -f "$R/state/launchers-delay"
refuses "a real launcher setup is refused" stub launchers setup claude_cli --yes --json
refuses "a real launcher undo is refused" stub launchers undo codex_cli --yes --expect-line keep --json
refuses "an unknown launcher id is refused" stub launchers setup cursor --dry-run --json
check "setup goes to the GUI-run stub (dry run)" bash -c 'HOME="$1/home" /bin/bash "$2" --json setup --dry-run | grep -q "\"dry_run\":true"' _ "$R" "$STUB"
refuses "anything else is refused by the setup stub" stub --json uninstall
refuses "refuses a HOME that is not a scratch home" env HOME="$T/account" /bin/bash "$STUB" launchers list --all --json
rm -f "$R/.uicheck-root"
refuses "refuses a root without the UI-check marker" stub launchers list --all --json
: >"$R/.uicheck-root"

# ---------- scenarios that need no daemon ----------
check "launchers-slow writes the default delay" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario launchers-slow >/dev/null && [ "$(cat "$3/state/launchers-delay")" = 8 ]' _ "$SCRIPT" "$T" "$R"
check "launchers-slow 3 writes 3 and resets the numbering" bash -c '. "$1"; TMP_PARENT="$2"; echo 5 >"$3/state/launcher-previews"; cmd_scenario launchers-slow 3 >/dev/null && [ "$(cat "$3/state/launchers-delay")" = 3 ] && [ ! -f "$3/state/launcher-previews" ]' _ "$SCRIPT" "$T" "$R"
refuses "launchers-slow 0 is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario launchers-slow 0' _ "$SCRIPT" "$T"
refuses "launchers-slow 61 is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario launchers-slow 61' _ "$SCRIPT" "$T"
check "launchers-fast removes the delay" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario launchers-fast >/dev/null && [ ! -f "$3/state/launchers-delay" ]' _ "$SCRIPT" "$T" "$R"
check "busy-setup holds the setup" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario busy-setup >/dev/null && [ -f "$3/state/hold" ]' _ "$SCRIPT" "$T" "$R"
check "busy-off releases it" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario busy-off >/dev/null && [ ! -f "$3/state/hold" ]' _ "$SCRIPT" "$T" "$R"
check "held-update holds the setup on the OLD app" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario held-update >/dev/null && [ -f "$3/state/hold" ]' _ "$SCRIPT" "$T" "$R"
rm -f "$R/state/hold"
plutil -replace CFBundleShortVersionString -string 9.0.0-guirun.2 "$R/Applications/Tadpole.app/Contents/Info.plist"
refuses "held-update refuses when the update was already used (NEW installed)" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario held-update' _ "$SCRIPT" "$T"
[ ! -f "$R/state/hold" ] && ok "a refused held-update holds nothing" || bad "hold left after refusal"
plutil -replace CFBundleShortVersionString -string 9.0.0-guirun.1 "$R/Applications/Tadpole.app/Contents/Info.plist"
EVID="$(cat "$R/state/evidence")"
check "scenarios are logged in the evidence" grep -q 'launchers-slow 3' "$EVID/scenarios.tsv"

# ---------- service down / up: only the root's own daemon is stopped ----------
mkdir -p "$R/bin"; printf '#!/bin/bash\nexec sleep 300\n' >"$R/bin/tadpoled"; chmod 755 "$R/bin/tadpoled"
"$R/bin/tadpoled" & SLEEPER=$!
printf '%s\n' "$SLEEPER" >"$R/state/daemon.pid"
printf '%6d /bin/bash %s/bin/tadpoled\n' "$SLEEPER" "$R" >"$T/ps-table"
check "service-down stops the root's daemon" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario service-down >/dev/null' _ "$SCRIPT" "$T"
wait "$SLEEPER" 2>/dev/null
if kill -0 "$SLEEPER" 2>/dev/null; then bad "the scratch daemon still runs"; else ok "the scratch daemon is gone"; fi
SLEEPER=""
"$R/bin/tadpoled" & SLEEPER=$!
printf '%s\n' "$SLEEPER" >"$R/state/daemon.pid"
printf '%6d /bin/bash /somewhere/else/tadpoled\n' "$SLEEPER" >"$T/ps-table"
check "service-down leaves a pid that is not a process of the root" bash -c '. "$1"; TMP_PARENT="$2"; cmd_scenario service-down >/dev/null 2>&1; kill -0 "$3"' _ "$SCRIPT" "$T" "$SLEEPER"
stop_sleeper

# ---------- record ----------
printf 'item\tanswer\tnote\ttime\n' >"$EVID/results.tsv"
check "record U1 pass" bash -c '. "$1"; TMP_PARENT="$2"; cmd_record U1 pass >/dev/null' _ "$SCRIPT" "$T"
check "record U2 fail with a note" bash -c '. "$1"; TMP_PARENT="$2"; cmd_record U2 fail jumped to the top >/dev/null' _ "$SCRIPT" "$T"
refuses "record fail without a note is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_record U3 fail' _ "$SCRIPT" "$T"
refuses "record with a bad item is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_record X1 pass' _ "$SCRIPT" "$T"
refuses "record with a bad answer is refused" bash -c '. "$1"; TMP_PARENT="$2"; cmd_record U1 maybe' _ "$SCRIPT" "$T"
[ "$(cut -f1,2,3 "$EVID/results.tsv" | sed -n '2,$p' | tr '\t\n' '|;')" = "U1|pass|;U2|fail|jumped to the top;" ] && ok "results.tsv rows" || bad "results: $(cat "$EVID/results.tsv")"

# ---------- prepare: one root at a time; --replace tears the old one down first ----------
refuses "prepare refuses while a UI-check root exists" bash -c '. "$1"; TMP_PARENT="$2"; cmd_prepare --ref no-such-ref-uicheck' _ "$SCRIPT" "$T"
grep -q 'already exists' "$T/last.out" && [ -d "$R" ] && ok "the refusal names the existing root and keeps it" || bad "refusal: $(cat "$T/last.out")"
refuses "prepare --replace with an unknown ref still stops" bash -c '. "$1"; TMP_PARENT="$2"; cmd_prepare --replace --ref no-such-ref-uicheck' _ "$SCRIPT" "$T"
grep -q 'unknown ref' "$T/last.out" && [ ! -d "$R" ] && ok "--replace tore the old root down before stopping" || bad "replace: $(cat "$T/last.out")"
R="$(make_root)" || exit 2

# ---------- leftovers: this script's own command line is not a leftover ----------
printf '  11 /bin/bash %s/gui-ui-check.sh teardown --root %s\n  12 %s/bin/tadpoled --socket x\n  13 /bin/bash /x/gui-update-run.sh status --root %s\n' "$HERE/scripts" "$R" "$R" "$R" >"$T/ps-table"
[ "$(scratch_processes "$R" | tr -s ' ')" = " 12 $R/bin/tadpoled --socket x" ] && ok "scratch_processes skips the harness scripts only" || bad "scratch_processes: $(scratch_processes "$R")"
: >"$T/ps-table"

# ---------- shared lib: bundle identifiers ----------
mkplist() { plutil -create xml1 "$1"; plutil -insert CFBundleIdentifier -string io.github.dills122.tadpole "$1"; }
KEY="$("$PY" -I -c 'import base64; print(base64.b64encode(bytes(32)).decode())')"
mkplist "$T/I1.plist"
check "plist accepts the UI-check identifier" "$PY" -I -B "$GLIB" plist --info "$T/I1.plist" --bundle-id io.github.dills122.tadpole.uicheck --version 1 --build 1 --public-key "$KEY"
mkplist "$T/I2.plist"
refuses "plist refuses an identifier outside the scratch list" "$PY" -I -B "$GLIB" plist --info "$T/I2.plist" --bundle-id io.github.dills122.tadpole.guirunx --version 1 --build 1 --public-key "$KEY"
refuses "bundles refuses an identifier outside the scratch list" "$PY" -I -B "$GLIB" bundles --root /x --home /x --raw /x --socket /x --sparkle-bin /x \
    --old-version 1 --new-version 2 --public-out /x --old-build 1 --new-build 2 --port 1 --bundle-id io.github.dills122.tadpole

# ---------- fixture world (real git, temp folder) ----------
F="$(safe_tmp_dir tp-ui "$T")"; F="$(cd "$F" && pwd -P)"
mkdir -p "$F/home" "$F/tmp"
refuses "fixture refuses an unmarked root" "$PY" -I -B "$UILIB" fixture --root "$F" --plan "$T/plan.json"
: >"$F/.uicheck-root"
gitconfig_before="$(stat -f '%m %z' "$HOME/.gitconfig" 2>/dev/null || echo none)"
if "$PY" -I -B "$UILIB" fixture --root "$F" --plan "$T/plan.json" >"$T/fixture.out" 2>&1; then ok "fixture builds"; else bad "fixture builds"; sed 's/^/     /' "$T/fixture.out"; fi
fx() { "$PY" -I -c 'import json, sys; p = json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$T/plan.json" "$1"; }
[ "$(fx 'len(p["large"]["rows"])')/$(fx 'len(p["small"]["rows"])')" = 200/13 ] && ok "200 and 13 rows" || bad "rows $(fx 'len(p["large"]["rows"])')/$(fx 'len(p["small"]["rows"])')"
[ "$(/usr/bin/git -C "$(fx 'p["large"]["main"]')" worktree list | wc -l | tr -d ' ')" = 200 ] && ok "git lists 200 worktrees" || bad "git worktree list count"
IDLE="$(fx '[r["path"] for r in p["large"]["rows"] if r["kind"] == "idle"][0]')"
ACTIVE="$(fx '[r["path"] for r in p["large"]["rows"] if r["kind"] == "active"][0]')"
now=$(date +%s)
reflog="$(/usr/bin/git -C "$IDLE" reflog --date=unix -1 --format=%gd HEAD | sed 's/.*@{\(.*\)}/\1/')"
[ $(( (now - reflog) / 86400 )) -ge 59 ] && ok "idle worktree: HEAD reflog 60 days old" || bad "idle reflog $reflog"
[ $(( (now - $(stat -f %m "$IDLE/file-1.txt")) / 86400 )) -ge 59 ] && ok "idle worktree: tracked files 60 days old" || bad "idle mtime"
[ $(( now - $(/usr/bin/git -C "$ACTIVE" log -1 --format=%ct) )) -lt 86400 ] && ok "active worktree: a commit today" || bad "active commit"
[ -n "$(/usr/bin/git -C "$(fx '[r["path"] for r in p["large"]["rows"] if r["kind"] == "idle-dirty"][0]')" status --porcelain)" ] && ok "idle-dirty worktree has local changes" || bad "idle-dirty is clean"
DEEP="$(fx '[r["path"] for r in p["large"]["rows"] if r["kind"] == "deep"][0]')"
deep_n="$(printf '%s' "${DEEP#"$F"/fixtures/large-project/}" | tr '/' '\n' | grep -c .)"
[ "$deep_n" -ge 22 ] && ok "deep worktree: $deep_n nested components" || bad "deep components $deep_n"
[ "$(/usr/bin/git -C "$DEEP" branch --show-current | wc -c | tr -d ' ')" -gt 80 ] && ok "deep worktree: long branch name" || bad "branch length"
[ "$(fx 'sum(r["kind"] == "locked" for r in p["large"]["rows"])')" = 2 ] && /usr/bin/git -C "$(fx 'p["large"]["main"]')" worktree list --porcelain | grep -q '^locked UI check' && ok "two locked worktrees" || bad "locked"
check "no Git config was written in the scratch home" test ! -e "$F/home/.gitconfig"
[ "$(stat -f '%m %z' "$HOME/.gitconfig" 2>/dev/null || echo none)" = "$gitconfig_before" ] && ok "the account's ~/.gitconfig is unchanged (read-only stat)" || bad "the account gitconfig changed"
check "after-enroll removes the missing folders and moves moved-project" "$PY" -I -B "$UILIB" after-enroll --root "$F" --plan "$T/plan.json"
gone=0; for p in $(fx '" ".join(r["path"] for k in ("large", "small") for r in p[k]["rows"] if r["kind"] == "missing")'); do [ -e "$p" ] || gone=$((gone + 1)); done
[ "$gone" = 6 ] && ok "six missing folders are gone" || bad "missing gone: $gone"
[ -d "$(fx 'p["moved_to"]')" ] && [ ! -e "$(fx 'p["moved"]["main"]')" ] && ok "moved-project moved away" || bad "moved"
refuses "fixture refuses a second build in the same root" "$PY" -I -B "$UILIB" fixture --root "$F" --plan "$T/plan2.json"

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" = 0 ]

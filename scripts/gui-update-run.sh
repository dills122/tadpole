#!/usr/bin/env bash
# macOS Bash 3.2+. Controlled GUI test of the quit/relaunch fix (#647, PR #650) on a real Mac, ALL IN SCRATCH.
# Runbook: docs/testing/gui-update-run.md. Only `start` opens anything on the display; run it only after GO.
#
#   scripts/gui-update-run.sh prepare [--ref REF] [--app-bin PATH] [--daemon-bin PATH] [--sparkle-bin DIR]
#       Headless. Builds a scratch OLD (9.0.0-guirun.1) and NEW (9.0.0-guirun.2) Tadpole.app from REF
#       (default origin/main) with the scratch identifier io.github.dills122.tadpole.guirun, a throwaway
#       EdDSA key, a signed feed for NEW on a 127.0.0.1 server, and a scratch daemon on a scratch socket.
#       Records the owner canary, prints the owner steps. Opens no window and launches no app.
#   scripts/gui-update-run.sh start --go          ONLY after GO: launches the scratch OLD app (window may open).
#   scripts/gui-update-run.sh status              Processes, versions, confinement, busy state, canary.
#   scripts/gui-update-run.sh busy on|off         Hold (or release) the scratch setup run: WorkGuard busy.
#   scripts/gui-update-run.sh scenario S1..S5 [begin|end] [--answers y,n,...]
#       Prints the steps, records process state, asks the y/n questions (or takes --answers), writes
#       PASS/FAIL to the results file. Without begin/end it runs both, interactively (needs a terminal).
#   scripts/gui-update-run.sh reset               Quits the scratch app, puts OLD back (to update again).
#   scripts/gui-update-run.sh teardown            Stops everything, removes the scratch, lists leftovers.
# Every command but prepare takes [--root DIR]; without it the one prepared root in /private/tmp is used.
#
# Touches outside the scratch root, by design and only for the scratch identifiers: the preferences domain
# io.github.dills122.tadpole.guirun (Sparkle's feed-URL override; Sparkle's own keys), ~/Library/Caches and
# LaunchServices entries Sparkle and the launches create for that identifier, Sparkle's transient installer jobs
# <id>-sparkle-updater/-progress, and `log show` (read-only). teardown removes them and lists anything left.
# Never: the real app, ~/.tadpole, the real service/socket, the keychain, the release key, generate_keys.
# Needs: macOS, Bash 3.2+, python3, clang, codesign, plutil, ditto, lsof, swift and cargo unless --app-bin
# and --daemon-bin are given, Sparkle's tools (SwiftPM artifact). Tests: scripts/test-gui-update-run.sh.
# Exit: 0 ok, 1 a check failed (scenario FAIL, canary changed, leftovers), 2 usage, refusal or prerequisite.
set -u
umask 077
export LC_ALL=C
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$REPO/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-sparkle.sh
. "$REPO/scripts/lib-sparkle.sh"

REAL_ID="io.github.dills122.tadpole"
SCRATCH_ID="$REAL_ID.guirun"
PROBE_ID="$SCRATCH_ID.probe"
OLD_VERSION="9.0.0-guirun.1"
NEW_VERSION="9.0.0-guirun.2"
OLD_BUILD=900001
NEW_BUILD=900002
TMP_PARENT=/private/tmp
LIB="$REPO/scripts/lib-gui-update-run.py"
PY="$(command -v python3 || true)"

PS_BIN=/bin/ps
OPEN_BIN=/usr/bin/open
LSREGISTER_BIN=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
LAUNCHCTL_BIN=/bin/launchctl
DEFAULTS_BIN=/usr/bin/defaults
LSOF_BIN=/usr/sbin/lsof
LOG_BIN=/usr/bin/log
ACCOUNT_HOME="$(/usr/bin/dscl . -read "/Users/$(/usr/bin/id -un)" NFSHomeDirectory 2>/dev/null | sed -n 's/^NFSHomeDirectory: //p')"
# Test seams, honoured only by the self-tests (GUIRUN_TEST_FAKES=1): fakes that record their arguments.
if [ "${GUIRUN_TEST_FAKES:-0}" = 1 ]; then
    PS_BIN="${GUIRUN_PS:-$PS_BIN}"; OPEN_BIN="${GUIRUN_OPEN:-$OPEN_BIN}"; LSREGISTER_BIN="${GUIRUN_LSREGISTER:-$LSREGISTER_BIN}"
    LAUNCHCTL_BIN="${GUIRUN_LAUNCHCTL:-$LAUNCHCTL_BIN}"; DEFAULTS_BIN="${GUIRUN_DEFAULTS:-$DEFAULTS_BIN}"; LSOF_BIN="${GUIRUN_LSOF:-$LSOF_BIN}"; LOG_BIN="${GUIRUN_LOG:-$LOG_BIN}"
    ACCOUNT_HOME="${GUIRUN_ACCOUNT_HOME:-$ACCOUNT_HOME}"
fi

say() { printf '%s\n' "$*"; }
warn() { printf 'gui-update-run: %s\n' "$*" >&2; }
die() { warn "$*"; exit 2; }
py() { "$PY" -I -B "$LIB" "$@"; }

# ---------- the scratch root ----------

sock_path() { printf '%s/home/Library/Application Support/Tadpole/tadpole.sock' "$1"; }
app_exe() { printf '%s/Applications/Tadpole.app/Contents/MacOS/TadpoleMenuBar' "$1"; }
installed_version() { plutil -extract CFBundleShortVersionString raw -o - "$1/Applications/Tadpole.app/Contents/Info.plist" 2>/dev/null || printf 'missing'; }
evidence_dir() { cat "$1/state/evidence" 2>/dev/null; }

is_root() { # is_root <dir>: a root this script prepared
    [ -d "$1" ] && [ -f "$1/.guirun-root" ] && [ -f "$1/$SAFE_TMP_MARKER" ] && [ -O "$1" ]
}

resolve_root() { # resolve_root [<dir>]: prints the real path of the one prepared root
    local given="${1:-}" d found="" n=0
    if [ -n "$given" ]; then
        d="$(cd "$given" 2>/dev/null && pwd -P)" || { warn "no such root: $given"; return 1; }
        is_root "$d" || { warn "not a prepared scratch root: $d"; return 1; }
        printf '%s\n' "$d"; return 0
    fi
    for d in "$TMP_PARENT"/tp-gui.*; do
        [ -d "$d" ] || continue
        if is_root "$d"; then found="$d"; n=$((n + 1)); fi
    done
    [ "$n" = 1 ] || { warn "found $n prepared roots in $TMP_PARENT; pass --root DIR"; return 1; }
    printf '%s\n' "$found"
}

# ---------- processes ----------

ps_table() { "$PS_BIN" -axo pid=,command=; }

real_app_pids() { # real_app_pids <root>: Tadpole menu bar apps that are NOT the scratch one
    # The program itself must be the app executable; a process that only names it in its arguments (the scenario
    # watcher's --exe) is not an app.
    ps_table | awk -v root="$1/" '{ pid = $1; sub(/^[ ]*[0-9]+[ ]+/, ""); if ($0 ~ /^[^ ]*\/Contents\/MacOS\/TadpoleMenuBar( |$)/ && index($0, root) != 1) print pid }'
}

scratch_app_pids() { # scratch_app_pids <root>: the scratch app, by its exact executable
    ps_table | awk -v exe="$(app_exe "$1")" '{ pid = $1; sub(/^[ ]*[0-9]+[ ]+/, ""); if ($0 == exe || index($0, exe " ") == 1) print pid }'
}

scratch_processes() { # scratch_processes <root>: anything still running from the root or for the scratch id
    ps_table | awk -v root="$1" -v id="$SCRATCH_ID" -v me="$$" '{ pid = $1; line = $0; sub(/^[ ]*[0-9]+[ ]+/, "");
        if (pid != me && (index($0, root) || index($0, id)) && $0 !~ /gui-update-run\.sh/ && $0 !~ /(^| )(awk|ps) /) print line }'
}

pid_in_root() { # pid_in_root <pid> <root>: the pid runs something from this root
    local cmd
    case "$1" in ""|*[!0-9]*) return 1 ;; esac
    cmd="$("$PS_BIN" -o command= -p "$1" 2>/dev/null)" || return 1
    case "$cmd" in *"$2"*) return 0 ;; esac
    return 1
}

kill_verified() { # kill_verified <pid> <root>: TERM, then KILL after 10 s; only a process of this root
    local pid="$1" n=0
    pid_in_root "$pid" "$2" || { warn "not stopping pid $pid: it is not a process of $2"; return 1; }
    kill -TERM "$pid" 2>/dev/null || return 0
    while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 20 ]; do sleep 0.5; n=$((n + 1)); done
    if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid" 2>/dev/null; fi
    return 0
}

stop_pidfile() { # stop_pidfile <file> <root>
    local pid
    [ -f "$1" ] || return 0
    pid="$(cat "$1")"
    if pid_in_root "$pid" "$2"; then kill_verified "$pid" "$2"; fi
    rm -f "$1"
}

alive() { # alive <pidfile> <root>
    [ -f "$1" ] && pid_in_root "$(cat "$1")" "$2"
}

# ---------- LaunchServices probe ----------

same_dir() { # same_dir <a> <b>: both exist and resolve to one folder (/tmp is an alias of /private/tmp)
    local a b
    a="$(cd "$1" 2>/dev/null && pwd -P)" || return 1
    b="$(cd "$2" 2>/dev/null && pwd -P)" || return 1
    [ -n "$a" ] && [ "$a" = "$b" ]
}

probe_ok() { # probe_ok <probe-output> <root>: LaunchServices passed the scratch home and Foundation used it
    # LaunchServices keeps its own HOME and TMPDIR [measured on the owner's Mac]; what matters is Foundation's home,
    # which it may report through the /tmp alias.
    local f="$1" home="$2/home" ns
    [ -f "$f" ] || return 1
    ns="$(sed -n 's/^NSHomeDirectory=//p' "$f")"
    grep -qx "CFFIXED_USER_HOME=$home" "$f" && grep -qx "TADPOLE_SOCKET=$(sock_path "$2")" "$f" && same_dir "$ns" "$home"
}

# ---------- leftovers outside the root (scratch identifiers only) ----------

account_leftovers() {
    local id p
    for id in "$SCRATCH_ID" "$PROBE_ID"; do
        for p in "Library/Preferences/$id.plist" "Library/Caches/$id" "Library/HTTPStorages/$id" "Library/HTTPStorages/$id.binarycookies" \
            "Library/Saved Application State/$id.savedState" "Library/WebKit/$id" "Library/Application Support/$id"; do
            if [ -e "$ACCOUNT_HOME/$p" ] || [ -L "$ACCOUNT_HOME/$p" ]; then printf '%s\n' "$ACCOUNT_HOME/$p"; fi
        done
    done
}

scratch_labels() { # stdin: `launchctl list`; prints Sparkle's installer labels for the scratch id only
    awk -v a="$SCRATCH_ID-sparkle-updater" -v b="$SCRATCH_ID-sparkle-progress" '$3 == a || $3 == b { print $3 }'
}

drop_installer_jobs() {
    # Sparkle's installer for the scratch id. Measured at the GUI run: with a downloaded update waiting, these jobs
    # are alive, and quitting the app first lets Sparkle install, and maybe relaunch, on its exit. Drop them first.
    local label
    for label in $("$LAUNCHCTL_BIN" list 2>/dev/null | scratch_labels); do
        "$LAUNCHCTL_BIN" remove "$label" || warn "could not remove launchd job $label"
    done
}

clean_account_leftovers() {
    local id p
    drop_installer_jobs
    for id in "$SCRATCH_ID" "$PROBE_ID"; do
        # A domain that does not exist is the normal case; anything left is listed again below.
        if ! "$DEFAULTS_BIN" delete "$id" >/dev/null 2>&1; then :; fi
    done
    account_leftovers | while IFS= read -r p; do
        case "$p" in
        "$ACCOUNT_HOME/Library/"*/"$SCRATCH_ID"*) rm -rf -- "$p" ;;
        *) warn "not removing unexpected path $p" ;;
        esac
    done
}

ls_scratch_paths() { # ls_scratch_paths <root>: LaunchServices registrations of the scratch bundles
    "$LSREGISTER_BIN" -dump 2>/dev/null | sed -n 's/^path: *\(.*\) (0x[0-9a-f]*)$/\1/p' |
        awk -v root="$1/" -v cache="/Library/Caches/$SCRATCH_ID/" 'index($0, root) == 1 || index($0, cache) { print }' | sort -u
}

unregister_scratch() { # unregister_scratch <root>
    local p
    ls_scratch_paths "$1" | while IFS= read -r p; do
        "$LSREGISTER_BIN" -u "$p" >/dev/null 2>&1 || warn "could not unregister $p"
    done
}

# ---------- scenarios ----------

verdict() { # verdict <observed 1|0> <answers a,b,...>: PASS only if observed and every answer is y
    local a
    [ "$1" = 1 ] && [ -n "$2" ] || { echo FAIL; return; }
    for a in $(printf '%s' "$2" | tr ',' ' '); do
        [ "$a" = y ] || { echo FAIL; return; }
    done
    echo PASS
}

observed() { # observed <S1..S5> <pid before> <pid after> <installed version> <setup held now 1|0> <hold seen 1|0>
    local s="$1" before="$2" after="$3" version="$4" running="$5" held="$6"
    case "$s" in
    S1) echo "pid $before -> ${after:-none}, installed $version"; [ -n "$after" ] && [ "$after" != "$before" ] && [ "$version" = "$NEW_VERSION" ] ;;
    S2|S5) echo "pid $before -> ${after:-none}"; [ -z "$after" ] ;;
    S3) echo "pid $before -> ${after:-none}, setup held now: $running"; [ -n "$after" ] && [ "$after" = "$before" ] && [ "$running" = 1 ] ;;
    S4) echo "pid $before -> ${after:-none}, installed $version, setup was held: $held"; [ -n "$after" ] && [ "$after" != "$before" ] && [ "$version" = "$NEW_VERSION" ] && [ "$held" = 1 ] ;;
    *) echo "unknown scenario"; return 1 ;;
    esac
}

record_result() { # record_result <evidence> <scenario> <PASS|FAIL> <observed> <answers>
    printf '%s\t%s\tanswers=%s\t%s\t%s\n' "$2" "$3" "$5" "$4" "$(date '+%Y-%m-%d %H:%M:%S %Z')" >>"$1/results.tsv"
}

STILL_WORKING="Tadpole is still setting up or removing something. Quitting now would leave it unfinished and you would not see how it ended. Wait for it to finish, then quit."
HELD_LINE="An update is waiting. It installs when Tadpole has finished and you have closed this result."

scenario_steps() {
    case "$1" in
    S1) cat <<EOF
S1  Install and Relaunch with the About sheet OPEN (the #647 bug)
  1. Click the Tadpole menu bar icon, then "Open Tadpole".
  2. In the window's sidebar click "Settings". Under "Updates" click "Check now". Sparkle's window offers
     version $NEW_VERSION. Click "Install Update".
  3. When Sparkle shows "Install and Relaunch", open Menu bar: Tadpole > "About Tadpole". Leave it OPEN.
  4. Click "Install and Relaunch". Do NOT close the About sheet first.
  Expected: within about 10 seconds Tadpole quits and comes back by itself (the menu bar icon returns).
            About Tadpole now shows $NEW_VERSION. A "Finish updating" offer may appear: that is expected here.
  FAIL: only a beep and nothing else; Tadpole stays up; Force Quit needed; not back after 30 seconds.
EOF
    ;;
    S2) cat <<EOF
S2  Quit from the menu bar popover while the About sheet is open
  1. Click the Tadpole menu bar icon, then "Open Tadpole".
  2. Menu bar: Tadpole > "About Tadpole". Leave the About sheet OPEN.
  3. Click the Tadpole menu bar icon, then "Quit Tadpole".
  Expected: the About sheet closes and Tadpole quits within about 2 seconds (menu bar icon gone).
  FAIL: only a beep; nothing happens; Force Quit needed.
EOF
    ;;
    S3) cat <<EOF
S3  Quit while a setup is running (WorkGuard busy). The operator has run 'busy on'.
  1. Click the Tadpole menu bar icon, then "Open Tadpole".
  2. Menu bar: File > "Set Up Tadpole…". Click "Continue" on each screen (scratch answers: nothing on this
     Mac changes), then "Set Up" on the last one. The setup screen stays on "working": held on purpose.
  3. With the Tadpole window in front, press Command-Q.
  Expected: an alert IN FRONT of every other window, with one plain message:
     "$STILL_WORKING"
     Click OK. Tadpole is still running (icon still in the menu bar).
  4. Click the desktop so Finder is in front. Click the Tadpole menu bar icon, then "Quit Tadpole".
  Expected: the same alert comes to the FRONT, over Finder. Click OK. Tadpole still runs.
  FAIL: no alert; an alert hidden behind a window; different words; Tadpole quits.
  Please take a full-screen screenshot of each alert (Shift-Command-3). After the answers, the operator's
  'scenario S3 end' lets the setup finish: click "Done" on its result.
EOF
    ;;
    S4) cat <<EOF
S4  Install and Relaunch while a setup is running. The operator has run 'busy on'.
  0. No setup screen may be open (S3's result closed with "Done").
  1. In the window's sidebar click "Settings". Under "Updates" click "Check now", then "Install Update". Wait
     until Sparkle's window shows "Install and Relaunch", but do NOT click it yet.
  2. Close the popover (Esc), click the Tadpole window's title bar (menu bar reads "Tadpole File Edit"), then
     File > "Set Up Tadpole…". "Continue" on each screen, then "Set Up". It stays on "working".
     Do NOT click "Install and Relaunch" before this: an early click installs at once (that is S1, not S4).
  3. Now click "Install and Relaunch" in Sparkle's window.
  Expected: Tadpole does NOT quit. The setup screen shows:
     "$HELD_LINE"
  4. Tell the operator "S4 waiting seen". They run 'busy off'. The setup ends and shows its result.
  5. Click "Done".
  Expected: within about 5 seconds Tadpole quits and comes back by itself as $NEW_VERSION. You did not quit it.
  FAIL: Tadpole quits while setup is working; no "An update is waiting" line; nothing happens 30 s after Done;
        Force Quit needed. Please take a full-screen screenshot (Shift-Command-3) of step 3.
EOF
    ;;
    S5) cat <<EOF
S5  Quit with no sheet open and nothing running
  1. If the Tadpole window is open, close it (red button), so no window or sheet is open.
  2. Click the Tadpole menu bar icon, then "Quit Tadpole".
  Expected: Tadpole quits at once (icon gone). No alert, no beep.
  FAIL: an alert, a beep, a delay over 2 seconds, or the icon stays.
EOF
    ;;
    *) return 1 ;;
    esac
}

scenario_questions() {
    case "$1" in
    S1) printf '%s\n' "Did Tadpole quit and come back by itself, with no Force Quit and not only a beep?" \
        "Was it back within about 10 seconds of clicking Install and Relaunch?" ;;
    S2) printf '%s\n' "With the About sheet open, did Quit Tadpole quit the app (icon gone, no Force Quit)?" ;;
    S3) printf '%s\n' "After Command-Q, did an alert appear IN FRONT of all other windows?" \
        "Did it show the one plain message 'Tadpole is still setting up or removing something…'?" \
        "From the menu bar icon with Finder in front, did the same alert come to the front?" ;;
    S4) printf '%s\n' "After Install and Relaunch, did Tadpole stay open, showing 'An update is waiting…' on the setup screen?" \
        "After you clicked Done, did Tadpole quit and come back by itself as the new version?" ;;
    S5) printf '%s\n' "Did Tadpole quit at once, with no alert, no beep and no delay?" ;;
    esac
}

# ---------- commands ----------

cmd_prepare() {
    local ref="origin/main" app_bin="" daemon_bin="" sparkle="" root evid sha real_build port sock d
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --ref|--app-bin|--daemon-bin|--sparkle-bin)
            [ "$#" -ge 2 ] && [ -n "$2" ] || die "$1 needs a value"
            case "$1" in --ref) ref="$2" ;; --app-bin) app_bin="$2" ;; --daemon-bin) daemon_bin="$2" ;; --sparkle-bin) sparkle="$2" ;; esac
            shift 2 ;;
        *) die "prepare: unknown argument $1" ;;
        esac
    done
    [ "$(uname -s)" = Darwin ] || die "needs macOS"
    [ "$(id -u)" != 0 ] || die "never run as root"
    [ -n "$PY" ] || die "python3 required"
    for t in clang codesign plutil ditto git; do command -v "$t" >/dev/null 2>&1 || die "missing tool: $t"; done
    [ -n "$ACCOUNT_HOME" ] && [ -d "$ACCOUNT_HOME" ] || die "cannot find this account's home folder"
    for d in "$TMP_PARENT"/tp-gui.*; do
        if is_root "$d"; then die "a prepared root already exists ($d); run teardown first"; fi
    done
    # The scratch builds must be newer than the installed real app, or Sparkle would never offer NEW over OLD... and
    # the identifiers differ anyway; this only keeps the numbers obviously apart. Read-only.
    real_build="$(plutil -extract CFBundleVersion raw -o - /Applications/Tadpole.app/Contents/Info.plist 2>/dev/null || echo 0)"
    case "$real_build" in ""|*[!0-9]*) real_build=0 ;; esac
    [ "$real_build" -lt "$OLD_BUILD" ] || die "the real app's build $real_build is not below $OLD_BUILD"
    sha="$(git -C "$REPO" rev-parse --verify --quiet "$ref^{commit}")" || die "unknown ref $ref"

    root="$(safe_tmp_dir tp-gui "$TMP_PARENT")" || die "cannot make the scratch root"
    : >"$root/.guirun-root"
    mkdir -p "$root/state" "$root/home/.tadpole" "$root/tmp" "$root/bin" "$root/src" "$root/probe" "$root/feed"
    evid="$(safe_tmp_dir tp-gui-evidence "$TMP_PARENT")" || { safe_rm_rf "$root"; die "cannot make the evidence folder"; }
    chmod 755 "$evid"
    printf '%s\n' "$evid" >"$root/state/evidence"
    say "Scratch root: $root"
    say "Evidence (kept after teardown): $evid"
    if ! prepare_in "$root" "$evid" "$sha" "$app_bin" "$daemon_bin" "$sparkle"; then
        warn "prepare failed; tearing the scratch down"
        if ! teardown_root "$root"; then warn "teardown after the failed prepare left something; see above"; fi
        return 2
    fi
}

prepare_in() { # prepare_in <root> <evidence> <sha> <app-bin> <daemon-bin> <sparkle-bin>
    local root="$1" evid="$2" sha="$3" app_bin="$4" daemon_bin="$5" sparkle="$6" port sock raw n out
    sock="$(sock_path "$root")"
    printf 'ref=%s\nold=%s (%s)\nnew=%s (%s)\nscratch id=%s\n' "$sha" "$OLD_VERSION" "$OLD_BUILD" "$NEW_VERSION" "$NEW_BUILD" "$SCRATCH_ID" >"$evid/run.txt"

    say "==> Owner canary (read-only): real service, socket, programs, install.json, /Applications/Tadpole.app"
    py canary-snapshot --home "$ACCOUNT_HOME" --out "$root/state/canary.raw" --public "$evid/canary-before.json" || return 1

    say "==> Source $sha (git archive, scratch)"
    git -C "$REPO" archive -o "$root/src.tar" "$sha" || return 1
    tar -xf "$root/src.tar" -C "$root/src" || return 1

    if [ -z "$app_bin" ]; then
        say "==> Building the app (swift build -c release, scratch build folder; log: $evid/build-app.log)"
        command -v swift >/dev/null 2>&1 || { warn "no swift; pass --app-bin"; return 1; }
        (cd "$root/src/app" && swift build -c release --product TadpoleMenuBar --scratch-path "$root/swift-build") >"$evid/build-app.log" 2>&1 || { warn "app build failed"; return 1; }
        app_bin="$(cd "$root/src/app" && swift build -c release --scratch-path "$root/swift-build" --show-bin-path)/TadpoleMenuBar" || return 1
    fi
    [ -f "$app_bin" ] && [ -x "$app_bin" ] || { warn "not an executable: $app_bin"; return 1; }
    if [ -z "$sparkle" ]; then
        sparkle="$(sparkle_bin_dir "$REPO")"
        [ -x "$sparkle/generate_appcast" ] || sparkle="$root/swift-build/artifacts/sparkle/Sparkle/bin"
    fi
    [ -x "$sparkle/generate_appcast" ] && [ -x "$sparkle/sign_update" ] || { warn "Sparkle tools not found; pass --sparkle-bin"; return 1; }

    if [ -z "$daemon_bin" ]; then
        say "==> Building tadpoled offline (scratch Cargo home; log: $evid/build-daemon.log)"
        py build-daemon --root "$root" --home "$root/home" --source "$root/src" --out "$root/bin/tadpoled" --log "$evid/build-daemon.log" || return 1
    else
        [ -f "$daemon_bin" ] && [ -x "$daemon_bin" ] || { warn "not an executable: $daemon_bin"; return 1; }
        cp "$daemon_bin" "$root/bin/tadpoled" || return 1
    fi

    say "==> Assembling the scratch bundle (scripts/make-app-bundle.sh from the scratch source)"
    bash "$root/src/scripts/make-app-bundle.sh" --bin "$app_bin" --out "$root/raw" --version "$OLD_VERSION" >"$evid/bundle.log" 2>&1 || { warn "bundle failed: see $evid/bundle.log"; return 1; }
    raw="$root/raw/Tadpole.app"
    mkdir -p "$raw/Contents/Helpers"
    clang -O2 -Wall -Wextra -Werror "$REPO/scripts/lib-gui-stub-launcher.c" -o "$raw/Contents/Helpers/tadpole" || return 1
    cp "$REPO/scripts/lib-gui-stub-tadpole.sh" "$raw/Contents/Resources/guirun-tadpole-stub.sh" || return 1
    codesign --force --sign - "$raw/Contents/Helpers/tadpole" || return 1

    say "==> LaunchServices probe app (background only; run only by start)"
    make_probe "$root" || return 1

    say "==> Scratch feed server on 127.0.0.1"
    py spawn --pidfile "$root/state/server.pid" --log "$root/state/http.log" --cwd "$root" -- \
        "$PY" -I -B "$LIB" serve --dir "$root/feed" --port-file "$root/state/port" >/dev/null || return 1
    n=0; while [ ! -s "$root/state/port" ] && [ "$n" -lt 40 ]; do sleep 0.25; n=$((n + 1)); done
    port="$(cat "$root/state/port" 2>/dev/null)"
    case "$port" in ""|*[!0-9]*) warn "feed server did not start"; return 1 ;; esac

    say "==> OLD and NEW bundles, throwaway EdDSA key (in memory only), signed feed"
    out="$(py bundles --root "$root" --home "$root/home" --raw "$raw" --socket "$sock" --sparkle-bin "$sparkle" \
        --old-version "$OLD_VERSION" --new-version "$NEW_VERSION" --old-build "$OLD_BUILD" --new-build "$NEW_BUILD" \
        --port "$port" --public-out "$root/state/public-key")" || return 1
    printf 'feed: %s\n' "$out" >>"$evid/run.txt"

    say "==> Sparkle feed override for $SCRATCH_ID only (user defaults SUFeedURL)"
    "$DEFAULTS_BIN" write "$SCRATCH_ID" SUFeedURL -string "http://127.0.0.1:$port/appcast.xml" || return 1

    say "==> Scratch home and daemon on $sock"
    printf '{"version":"%s"}\n' "$OLD_VERSION" >"$root/home/.tadpole/install.json"
    mkdir -p "$root/home/Library/Application Support/Tadpole" && chmod 700 "$root/home/Library/Application Support/Tadpole" || return 1
    py daemon-policy --root "$root" --out "$root/state/daemon.sb" || return 1
    py spawn --pidfile "$root/state/daemon.pid" --log "$root/state/daemon.log" --cwd "$root" \
        --env "HOME=$root/home" --env "CFFIXED_USER_HOME=$root/home" --env "TMPDIR=$root/tmp/" --env "PATH=/usr/bin:/bin:/usr/sbin:/sbin" --env "LC_ALL=C" -- \
        /usr/bin/sandbox-exec -f "$root/state/daemon.sb" "$root/bin/tadpoled" --socket "$sock" --db "$root/home/Library/Application Support/Tadpole/registry.db" >/dev/null || return 1
    n=0; while [ ! -S "$sock" ] && [ "$n" -lt 60 ]; do sleep 0.25; n=$((n + 1)); done
    py rpc-ping --socket "$sock" || { warn "scratch daemon does not answer; see $root/state/daemon.log"; return 1; }

    say "==> Owner canary after prepare"
    py canary-compare --home "$ACCOUNT_HOME" --before "$root/state/canary.raw" --public "$evid/canary-prepare.json" || return 1
    printf 'scenario\tverdict\tanswers\tobserved\ttime\n' >"$evid/results.tsv"
    owner_steps "$root" | tee "$evid/owner-steps.txt"
    say "READY: prepared headless. Nothing was launched. Run 'start --go' only after GO."
}

make_probe() { # make_probe <root>: background-only bundle with the same LSEnvironment as the scratch app
    local root="$1" app="$1/probe/GuirunProbe.app" info
    mkdir -p "$app/Contents/MacOS" || return 1
    clang -fobjc-arc -Wall -Wextra -Werror -framework Foundation "$REPO/scripts/lib-gui-ls-probe.m" -o "$app/Contents/MacOS/GuirunProbe" || return 1
    info="$app/Contents/Info.plist"
    plutil -create xml1 "$info" &&
        plutil -insert CFBundleIdentifier -string "$PROBE_ID" "$info" &&
        plutil -insert CFBundleExecutable -string GuirunProbe "$info" &&
        plutil -insert CFBundlePackageType -string APPL "$info" &&
        plutil -insert CFBundleName -string GuirunProbe "$info" &&
        plutil -insert LSBackgroundOnly -bool true "$info" &&
        plutil -insert LSEnvironment -dictionary "$info" &&
        plutil -insert LSEnvironment.CFFIXED_USER_HOME -string "$root/home" "$info" &&
        plutil -insert LSEnvironment.HOME -string "$root/home" "$info" &&
        plutil -insert LSEnvironment.TADPOLE_SOCKET -string "$(sock_path "$root")" "$info" &&
        plutil -insert LSEnvironment.TMPDIR -string "$root/tmp/" "$info" &&
        plutil -insert LSEnvironment.GUIRUN_PROBE_OUT -string "$root/state/probe.out" "$info" || return 1
    codesign --force --sign - "$app" >/dev/null 2>&1 || return 1
}

owner_steps() { # owner_steps <root>
    local s
    cat <<EOF

OWNER STEPS (docs/testing/gui-update-run.md). The scratch app looks exactly like Tadpole.
Before GO: quit your real Tadpole (menu bar icon > Quit Tadpole). Its background service keeps running.
Do not use: Settings toggles, Start service, Enroll, Launchers, Remove, Cleanup, Skip This Version.
Order (the operator runs each command; S1 and S4 each use up one update, so 'reset' sits between them):
  start --go -> scenario S5      start --go -> scenario S2      start --go -> scenario S1
  reset -> start --go -> scenario S3 -> scenario S4      teardown
EOF
    for s in S5 S2 S1 S3 S4; do printf '\n'; scenario_steps "$s"; done
    printf '\nRoot: %s\n' "$1"
}

cmd_start() {
    local go=0 given="" root sock n pid lock evid
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --go) go=1; shift ;;
        --root) [ "$#" -ge 2 ] || die "--root needs a value"; given="$2"; shift 2 ;;
        *) die "start: unknown argument $1" ;;
        esac
    done
    [ "$go" = 1 ] || die "start opens the scratch app on the display: run it only after GO, as 'start --go'"
    root="$(resolve_root "$given")" || exit 2
    [ -z "$(real_app_pids "$root")" ] || die "the real Tadpole app is running: quit it first (menu bar icon > Quit Tadpole); nothing was started"
    [ -z "$(scratch_app_pids "$root")" ] || die "the scratch app is already running; nothing was started"
    alive "$root/state/server.pid" "$root" || die "the scratch feed server is not running; run teardown and prepare again"
    alive "$root/state/daemon.pid" "$root" || die "the scratch daemon is not running; run teardown and prepare again"
    rm -f "$root/state/probe.out"
    "$OPEN_BIN" -g "$root/probe/GuirunProbe.app" || die "could not start the LaunchServices probe; nothing else was started"
    n=0; while [ ! -s "$root/state/probe.out" ] && [ "$n" -lt "$(( ${GUIRUN_PROBE_WAIT:-15} * 4 ))" ]; do sleep 0.25; n=$((n + 1)); done
    probe_ok "$root/state/probe.out" "$root" || die "LaunchServices did not hand the scratch home to a launched app; the scratch app was NOT started"
    sock="$(sock_path "$root")"
    "$OPEN_BIN" "$root/Applications/Tadpole.app" || die "open failed"
    n=0; pid=""
    while [ -z "$pid" ] && [ "$n" -lt 80 ]; do pid="$(scratch_app_pids "$root" | head -n 1)"; [ -n "$pid" ] || sleep 0.25; n=$((n + 1)); done
    [ -n "$pid" ] || { warn "the scratch app did not start"; exit 1; }
    # Confinement, measured on the running app: its single-instance lock must be the scratch one.
    n=0; lock=""
    while [ -z "$lock" ] && [ "$n" -lt 40 ]; do lock="$("$LSOF_BIN" -p "$pid" -Fn 2>/dev/null | sed -n 's/^n\(.*\/tray\.lock\)$/\1/p' | head -n 1)"; [ -n "$lock" ] || sleep 0.25; n=$((n + 1)); done
    if [ "${lock##*/}" != tray.lock ] || ! same_dir "${lock%/*}" "$root/home/Library/Application Support/Tadpole"; then
        warn "the scratch app's lock is '${lock:-none}', not in the scratch home: stopping it"
        kill_verified "$pid" "$root"
        exit 1
    fi
    evid="$(evidence_dir "$root")"
    printf '%s\tstart\tpid=%s\tversion=%s\tlock=scratch\n' "$(date '+%H:%M:%S')" "$pid" "$(installed_version "$root")" >>"$evid/starts.tsv"
    say "Scratch Tadpole $(installed_version "$root") is running (pid $pid), confined to $root/home."
}

cmd_status() {
    local root evid pid lock rc=0
    root="$(resolve_root "${1:-}")" || exit 2
    evid="$(evidence_dir "$root")"
    say "root:      $root"
    say "evidence:  $evid"
    if alive "$root/state/server.pid" "$root"; then say "feed:      http://127.0.0.1:$(cat "$root/state/port")/appcast.xml (pid $(cat "$root/state/server.pid"))"; else say "feed:      NOT running"; rc=1; fi
    if alive "$root/state/daemon.pid" "$root" && py rpc-ping --socket "$(sock_path "$root")" >/dev/null 2>&1; then say "daemon:    answering (pid $(cat "$root/state/daemon.pid"))"; else say "daemon:    NOT answering"; rc=1; fi
    say "installed: $(installed_version "$root")"
    for pid in $(scratch_app_pids "$root"); do
        lock="$("$LSOF_BIN" -p "$pid" -Fn 2>/dev/null | sed -n 's/^n\(.*\/tray\.lock\)$/\1/p' | head -n 1)"
        say "app:       pid $pid, lock ${lock:-none}"
    done
    [ -n "$(scratch_app_pids "$root")" ] || say "app:       not running"
    [ -z "$(real_app_pids "$root")" ] || say "WARNING:   the real Tadpole app is running"
    if [ -f "$root/state/setup-running" ]; then say "busy:      setup HELD (WorkGuard busy)"; elif [ -f "$root/state/hold" ]; then say "busy:      on (the next Set Up will be held)"; else say "busy:      off"; fi
    say "installer: $("$LAUNCHCTL_BIN" list 2>/dev/null | scratch_labels | tr '\n' ' ')"
    py canary-compare --home "$ACCOUNT_HOME" --before "$root/state/canary.raw" --public "$evid/canary-status.json" || rc=1
    [ -f "$evid/results.tsv" ] && sed -n '2,$p' "$evid/results.tsv"
    return "$rc"
}

cmd_busy() { # cmd_busy <on|off> [<root>]
    local mode="${1:-}" root
    root="$(resolve_root "${2:-}")" || exit 2
    case "$mode" in
    on) : >"$root/state/hold"; say "busy on: the next 'Set Up' in the scratch app is held until 'busy off'" ;;
    off) rm -f "$root/state/hold"; say "busy off: a held setup finishes within a second" ;;
    *) die "busy on|off" ;;
    esac
}

scenario_begin() { # scenario_begin <root> <S>
    local root="$1" s="$2" evid pid lines=0
    evid="$(evidence_dir "$root")"
    pid="$(scratch_app_pids "$root" | head -n 1)"
    [ -n "$pid" ] || die "$s needs the scratch app running: 'start --go' first"
    # A held setup that is still finishing would pick up this scenario's new hold and keep running.
    [ ! -f "$root/state/setup-running" ] || die "a held setup is still running: run 'busy off', click Done on its result, then begin $s again"
    case "$s" in S3|S4) : >"$root/state/hold"; say "(busy on)" ;; esac
    if [ -f "$root/state/stub.log" ]; then lines="$(wc -l <"$root/state/stub.log" | tr -d ' ')"; fi
    printf '%s\t%s\t%s\n' "$pid" "$(date '+%Y-%m-%d %H:%M:%S')" "$lines" >"$root/state/$s.before"
    [ -s "$root/state/$s.before" ] || die "could not record the state before $s"
    rm -f "$root/state/watch-$s.stop"
    py spawn --pidfile "$root/state/watch-$s.pid" --log "$root/state/watch.log" --cwd "$root" -- \
        "$PY" -I -B "$LIB" watch --exe "$(app_exe "$root")" --info "$root/Applications/Tadpole.app/Contents/Info.plist" \
        --out "$evid/timeline-$s.tsv" --stop "$root/state/watch-$s.stop" >/dev/null || warn "no timeline for $s"
    scenario_steps "$s"
}

scenario_end() { # scenario_end <root> <S> <answers or empty>
    local root="$1" s="$2" answers="$3" evid before since lines after version running=0 held=0 obs ok q given n tab want got
    evid="$(evidence_dir "$root")"
    [ -f "$root/state/$s.before" ] || die "run 'scenario $s begin' first"
    tab="$(printf '\t')"
    IFS="$tab" read -r before since lines <"$root/state/$s.before"
    if [ -z "$answers" ]; then
        [ -t 0 ] || die "no --answers and no terminal to ask"
        while IFS= read -r q; do
            given=""
            while [ "$given" != y ] && [ "$given" != n ]; do printf '%s [y/n] ' "$q"; IFS= read -r given </dev/tty || given=n; done
            answers="${answers:+$answers,}$given"
        done <<EOF
$(scenario_questions "$s")
EOF
    fi
    want="$(scenario_questions "$s" | wc -l | tr -d ' ')"
    got="$(printf '%s\n' "$answers" | tr ',' '\n' | grep -c .)"
    [ "$got" = "$want" ] || die "$s asks $want questions; got $got answers ('$answers'). Nothing was recorded; run 'scenario $s end' again"
    # S1/S4 relaunch: give Sparkle up to 30 s to bring the new process up.
    case "$s" in S1|S4) n=0; while { [ -z "$(scratch_app_pids "$root")" ] || [ "$(scratch_app_pids "$root" | head -n 1)" = "$before" ]; } && [ "$n" -lt 60 ]; do sleep 0.5; n=$((n + 1)); done ;; esac
    : >"$root/state/watch-$s.stop"
    after="$(scratch_app_pids "$root" | head -n 1)"
    version="$(installed_version "$root")"
    [ -f "$root/state/setup-running" ] && running=1
    if sed -n "$((lines + 1)),\$p" "$root/state/stub.log" 2>/dev/null | grep -q 'hold-start'; then held=1; fi
    obs="$(observed "$s" "$before" "$after" "$version" "$running" "$held")" && ok=1 || ok=0
    record_result "$evid" "$s" "$(verdict "$ok" "$answers")" "$obs" "$answers"
    scratch_processes "$root" >"$evid/ps-$s.txt"
    "$LOG_BIN" show --style compact --start "$since" --predicate "processImagePath BEGINSWITH \"$root\" OR processImagePath CONTAINS \"$SCRATCH_ID\"" >"$evid/log-$s.txt" 2>&1 || warn "log show failed for $s"
    rm -f "$root/state/watch-$s.pid"
    if [ "$s" = S3 ]; then
        # Recorded while held; now let the S3 setup finish so S4 starts from a closed setup.
        rm -f "$root/state/hold"
        n=0; while [ -f "$root/state/setup-running" ] && [ "$n" -lt 20 ]; do sleep 0.25; n=$((n + 1)); done
        say "S3: the held setup is released; the owner clicks Done on its result before S4."
    fi
    say "$s $(verdict "$ok" "$answers"): $obs (answers $answers)"
    [ "$(verdict "$ok" "$answers")" = PASS ]
}

cmd_scenario() {
    local s="${1:-}" phase="" answers="" given="" root
    [ "$#" -gt 0 ] && shift
    case "$s" in S1|S2|S3|S4|S5) ;; *) die "scenario S1|S2|S3|S4|S5 [begin|end] [--answers y,n]" ;; esac
    while [ "$#" -gt 0 ]; do
        case "$1" in
        begin|end) phase="$1"; shift ;;
        --answers) [ "$#" -ge 2 ] || die "--answers needs a value"; answers="$2"; shift 2 ;;
        --root) [ "$#" -ge 2 ] || die "--root needs a value"; given="$2"; shift 2 ;;
        *) die "scenario: unknown argument $1" ;;
        esac
    done
    root="$(resolve_root "$given")" || exit 2
    case "$phase" in
    begin) scenario_begin "$root" "$s" ;;
    end) scenario_end "$root" "$s" "$answers" || return 1 ;;
    "")
        [ -t 0 ] || die "interactive mode needs a terminal; use begin and end --answers"
        scenario_begin "$root" "$s"
        printf '\nDo the steps above, then press Return here. '
        IFS= read -r _ </dev/tty
        scenario_end "$root" "$s" "$answers" || return 1 ;;
    esac
}

quit_scratch_apps() { # quit_scratch_apps <root>
    local pid
    for pid in $(scratch_app_pids "$1"); do kill_verified "$pid" "$1"; done
}

wait_installer_gone() {
    local n=0
    while [ -n "$("$LAUNCHCTL_BIN" list 2>/dev/null | scratch_labels)" ] && [ "$n" -lt 30 ]; do sleep 1; n=$((n + 1)); done
}

cmd_reset() {
    local root
    root="$(resolve_root "${1:-}")" || exit 2
    drop_installer_jobs
    quit_scratch_apps "$root"
    wait_installer_gone
    rm -f "$root/state/hold"
    rm -rf -- "$root/Applications/Tadpole.app"
    ditto "$root/pristine/old/Tadpole.app" "$root/Applications/Tadpole.app" || die "could not put OLD back"
    printf '{"version":"%s"}\n' "$OLD_VERSION" >"$root/home/.tadpole/install.json"
    for key in SUSkippedVersion SULastCheckTime SUSkippedMinorVersion SUSkippedMajorVersion; do
        if ! "$DEFAULTS_BIN" delete "$SCRATCH_ID" "$key" >/dev/null 2>&1; then :; fi
    done
    say "reset: $(installed_version "$root") is back in place, setup released. Run 'start --go' when the owner is ready."
}

teardown_root() { # teardown_root <root>: returns 1 if anything is left or the canary changed
    local root="$1" evid f rc=0 left pid
    evid="$(evidence_dir "$root")"
    if [ -z "$evid" ] || [ ! -d "$evid" ]; then evid="$(safe_tmp_dir tp-gui-evidence "$TMP_PARENT")" || die "cannot make an evidence folder"; fi
    rm -f "$root/state/hold"
    for f in "$root"/state/watch-*.pid; do [ -f "$f" ] && stop_pidfile "$f" "$root"; done
    drop_installer_jobs
    quit_scratch_apps "$root"
    for pid in $(ps_table | awk -v exe="$root/probe/GuirunProbe.app/" '{ p = $1; sub(/^[ ]*[0-9]+[ ]+/, ""); if (index($0, exe) == 1) print p }'); do kill_verified "$pid" "$root"; done
    stop_pidfile "$root/state/server.pid" "$root"
    stop_pidfile "$root/state/daemon.pid" "$root"
    wait_installer_gone
    unregister_scratch "$root"
    clean_account_leftovers
    if [ -f "$root/state/canary.raw" ]; then
        py canary-compare --home "$ACCOUNT_HOME" --before "$root/state/canary.raw" --public "$evid/canary-after.json" || rc=1
    fi
    [ -f "$root/state/http.log" ] && cp "$root/state/http.log" "$evid/http.log"
    [ -f "$root/state/stub.log" ] && cp "$root/state/stub.log" "$evid/stub.log"
    [ -f "$root/state/daemon.log" ] && cp "$root/state/daemon.log" "$evid/daemon.log"
    safe_rm_rf "$root" || { warn "could not remove $root"; rc=1; }
    {
        printf 'teardown %s\n' "$(date '+%Y-%m-%d %H:%M:%S %Z')"
        printf 'processes:\n'; scratch_processes "$root"
        printf 'launchservices:\n'; ls_scratch_paths "$root"
        printf 'account files:\n'; account_leftovers
        printf 'launchd jobs:\n'; "$LAUNCHCTL_BIN" list 2>/dev/null | scratch_labels
        printf 'login agents naming the scratch:\n'
        for f in "$ACCOUNT_HOME"/Library/LaunchAgents/*.plist; do
            [ -f "$f" ] && grep -l -e "$root" -e "$SCRATCH_ID" "$f" 2>/dev/null
        done
        [ -d "$root" ] && printf 'root still present: %s\n' "$root"
    } >"$evid/teardown.txt" 2>&1
    left="$(sed -n '/^processes:$/,$p' "$evid/teardown.txt" | grep -v -e '^processes:$' -e '^launchservices:$' -e '^account files:$' -e '^launchd jobs:$' -e '^login agents naming the scratch:$')"
    if [ -n "$left" ]; then
        warn "still present after teardown:"; printf '%s\n' "$left" >&2; rc=1
    else
        say "teardown: nothing of the scratch remains (processes, LaunchServices, account files, launchd jobs, login agents)."
    fi
    say "Evidence: $evid"
    return "$rc"
}

cmd_teardown() {
    local root
    root="$(resolve_root "${1:-}")" || exit 2
    teardown_root "$root"
}

root_arg() { # root_arg <args...>: the value of --root, or nothing
    while [ "$#" -gt 0 ]; do
        if [ "$1" = --root ] && [ "$#" -ge 2 ]; then printf '%s' "$2"; return; fi
        shift
    done
}

main() {
    local cmd="${1:-}"
    [ "$#" -gt 0 ] && shift
    case "$cmd" in
    prepare) cmd_prepare "$@" ;;
    start) cmd_start "$@" ;;
    status) cmd_status "$(root_arg "$@")" ;;
    busy) cmd_busy "${1:-}" "$(root_arg "$@")" ;;
    scenario) cmd_scenario "$@" ;;
    reset) cmd_reset "$(root_arg "$@")" ;;
    teardown) cmd_teardown "$(root_arg "$@")" ;;
    -h|--help|help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//' ;;
    *) warn "unknown command '$cmd' (try --help)"; exit 2 ;;
    esac
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    main "$@"
fi

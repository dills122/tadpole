#!/usr/bin/env bash
# macOS Bash 3.2+. Controlled GUI check of the UI fixes (#682 to #687, later #667) on a real Mac, ALL IN SCRATCH.
# Owner checklist: docs/testing/gui-ui-check.md. Only `start --go` opens anything on the display; run it only after GO.
#
#   scripts/gui-ui-check.sh prepare [--fetch] [--replace] [--ref REF] [--app-bin PATH] [--daemon-bin PATH] [--sparkle-bin DIR]
#       Headless. Builds a scratch Tadpole.app (9.0.0-guirun.1, identifier io.github.dills122.tadpole.uicheck) and a
#       NEW one on a 127.0.0.1 feed (for the held update), a scratch daemon on a scratch socket, and the fixture
#       world: large-project (200 worktree rows), small-project (13 rows), moved-project (an Attention item).
#       --fetch runs `git fetch origin main` first; --replace tears down an earlier UI-check root first, so
#       `prepare --fetch --replace` rebuilds from the then-current main. Records the owner canary. Opens nothing.
#   scripts/gui-ui-check.sh start --go          ONLY after GO: launches the scratch app (its window may open).
#   scripts/gui-ui-check.sh scenario NAME       Switches the scratch world (the owner only clicks in the app):
#       service-down | service-up    stop / start the scratch daemon (the app shows the service Down / recovers)
#       space-fail                   the same as service-down, with the Space first-load steps (#686)
#       busy-setup | busy-off        hold / release the scratch setup run (the setup screen stays "working")
#       held-update                  busy-setup, after checking the installed scratch app is the OLD version
#       launchers-slow [SECONDS]     launcher previews answer after SECONDS (default 8); launchers-fast: at once
#       many | few | none            enrolled: large+small (200 and 13 rows) | small only | nothing
#   scripts/gui-ui-check.sh record U<n> pass|fail [NOTE]   Writes the owner's answer to the results file.
#   scripts/gui-ui-check.sh status | reset | teardown      As in scripts/gui-update-run.sh (reset puts OLD back).
# Every command but prepare takes [--root DIR]; without it the one prepared root in /private/tmp is used.
#
# Reuses scripts/gui-update-run.sh (sourced: its functions only) and its Python helpers: the same scratch bundle,
# LaunchServices probe, lock check, canary, feed and teardown, with its own identifier and root prefix (tp-ui.*), so
# the two never share preferences, caches or installer jobs. Outside the root, for the scratch identifiers only: the
# preferences domain io.github.dills122.tadpole.uicheck (Sparkle's feed override), Sparkle's cache and installer jobs,
# LaunchServices entries; teardown removes them and lists anything left. Never: the real app, ~/.tadpole, the real
# service/socket, the keychain, the release key, global Git config. Git for the fixture is /usr/bin/git with no
# global or system config. Tests: scripts/test-gui-ui-check.sh.
# Exit: 0 ok, 1 a check failed (canary changed, world wrong, leftovers), 2 usage, refusal or prerequisite.
set -u
umask 077
export LC_ALL=C
UI_REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=gui-update-run.sh
. "$UI_REPO/scripts/gui-update-run.sh"
REPO="$UI_REPO"

SCRATCH_ID="$REAL_ID.uicheck"
# shellcheck disable=SC2034 # read by the sourced harness (make_probe, account_leftovers, clean_account_leftovers)
PROBE_ID="$SCRATCH_ID.probe"
ROOT_PREFIX=tp-ui
UI_LIB="$REPO/scripts/lib-gui-ui-check.py"
DEFAULT_DELAY=8
GIT_BIN=/usr/bin/git
if [ "${GUIRUN_TEST_FAKES:-0}" = 1 ]; then GIT_BIN="${GUIRUN_GIT:-$GIT_BIN}"; fi

warn() { printf 'gui-ui-check: %s\n' "$*" >&2; }
die() { warn "$*"; exit 2; }
uipy() { "$PY" -I -B "$UI_LIB" "$@"; }

# ---------- the scratch root (overrides of the GUI-run harness) ----------

is_root() { # is_root <dir>: a root this script prepared
    [ -d "$1" ] && [ -f "$1/.uicheck-root" ] && [ -f "$1/$SAFE_TMP_MARKER" ] && [ -O "$1" ]
}

resolve_root() { # resolve_root [<dir>]: prints the real path of the one prepared UI-check root
    local given="${1:-}" d found="" n=0
    if [ -n "$given" ]; then
        d="$(cd "$given" 2>/dev/null && pwd -P)" || { warn "no such root: $given"; return 1; }
        is_root "$d" || { warn "not a prepared UI-check root: $d"; return 1; }
        printf '%s\n' "$d"; return 0
    fi
    for d in "$TMP_PARENT"/"$ROOT_PREFIX".*; do
        [ -d "$d" ] || continue
        if is_root "$d"; then found="$d"; n=$((n + 1)); fi
    done
    [ "$n" = 1 ] || { warn "found $n prepared UI-check roots in $TMP_PARENT; pass --root DIR"; return 1; }
    printf '%s\n' "$found"
}

scratch_processes() { # scratch_processes <root>: anything still running from the root or for the scratch id
    ps_table | awk -v root="$1" -v id="$SCRATCH_ID" -v me="$$" '{ pid = $1; line = $0; sub(/^[ ]*[0-9]+[ ]+/, "");
        if (pid != me && (index($0, root) || index($0, id)) && $0 !~ /gui-(ui-check|update-run)\.sh/ && $0 !~ /(^| )(awk|ps) /) print line }'
}

plan_file() { printf '%s/state/fixture-plan.json' "$1"; }
repo_main() { # repo_main <root> <large|small|moved>
    "$PY" -I -B -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]]["main"])' "$(plan_file "$1")" "$2"
}
log_scenario() { # log_scenario <root> <text>
    local evid
    evid="$(evidence_dir "$1")"
    [ -n "$evid" ] && printf '%s\t%s\n' "$(date '+%H:%M:%S')" "$2" >>"$evid/scenarios.tsv"
}

# ---------- the scratch daemon ----------

start_daemon() { # start_daemon <root>: the sandboxed scratch daemon on the scratch socket, answering within 15 s
    local root="$1" sock n
    sock="$(sock_path "$root")"
    if alive "$root/state/daemon.pid" "$root"; then return 0; fi
    rm -f "$root/state/daemon.pid"
    py spawn --pidfile "$root/state/daemon.pid" --log "$root/state/daemon.log" --cwd "$root" \
        --env "HOME=$root/home" --env "CFFIXED_USER_HOME=$root/home" --env "TMPDIR=$root/tmp/" --env "PATH=/usr/bin:/bin:/usr/sbin:/sbin" --env "LC_ALL=C" -- \
        /usr/bin/sandbox-exec -f "$root/state/daemon.sb" "$root/bin/tadpoled" --socket "$sock" --db "$root/home/Library/Application Support/Tadpole/registry.db" >/dev/null || return 1
    n=0; while ! py rpc-ping --socket "$sock" >/dev/null 2>&1 && [ "$n" -lt 60 ]; do sleep 0.25; n=$((n + 1)); done
    py rpc-ping --socket "$sock" || { warn "scratch daemon does not answer; see $root/state/daemon.log"; return 1; }
}

stop_daemon() { # stop_daemon <root>
    stop_pidfile "$1/state/daemon.pid" "$1"
}

# ---------- prepare ----------

cmd_prepare() {
    local ref="origin/main" fetch=0 replace=0 app_bin="" daemon_bin="" sparkle="" root evid sha real_build d old
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --fetch) fetch=1; shift ;;
        --replace) replace=1; shift ;;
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
    [ -x "$GIT_BIN" ] || die "missing $GIT_BIN"
    [ -n "$ACCOUNT_HOME" ] && [ -d "$ACCOUNT_HOME" ] || die "cannot find this account's home folder"
    for d in "$TMP_PARENT"/"$ROOT_PREFIX".*; do
        is_root "$d" || continue
        [ "$replace" = 1 ] || die "a prepared UI-check root already exists ($d); run teardown first, or prepare --replace"
        old="$d"
        say "==> --replace: tearing down $old first"
        teardown_root "$old" || die "teardown of $old left something; not preparing a new root"
    done
    real_build="$(plutil -extract CFBundleVersion raw -o - /Applications/Tadpole.app/Contents/Info.plist 2>/dev/null || echo 0)"
    case "$real_build" in ""|*[!0-9]*) real_build=0 ;; esac
    [ "$real_build" -lt "$OLD_BUILD" ] || die "the real app's build $real_build is not below $OLD_BUILD"
    if [ "$fetch" = 1 ]; then
        say "==> git fetch origin main (read-only for this checkout's files)"
        git -C "$REPO" fetch --quiet origin main || die "git fetch failed"
    fi
    sha="$(git -C "$REPO" rev-parse --verify --quiet "$ref^{commit}")" || die "unknown ref $ref"

    root="$(safe_tmp_dir "$ROOT_PREFIX" "$TMP_PARENT")" || die "cannot make the scratch root"
    # .guirun-root as well: the GUI-run setup stub and daemon policy accept only a marked root.
    : >"$root/.uicheck-root"; : >"$root/.guirun-root"
    mkdir -p "$root/state" "$root/home/.tadpole" "$root/tmp" "$root/bin" "$root/src" "$root/probe" "$root/feed"
    evid="$(safe_tmp_dir tp-ui-evidence "$TMP_PARENT")" || { safe_rm_rf "$root"; die "cannot make the evidence folder"; }
    chmod 755 "$evid"
    printf '%s\n' "$evid" >"$root/state/evidence"
    say "Scratch root: $root"
    say "Evidence (kept after teardown): $evid"
    if ! prepare_ui "$root" "$evid" "$sha" "$app_bin" "$daemon_bin" "$sparkle"; then
        warn "prepare failed; tearing the scratch down"
        if ! teardown_root "$root"; then warn "teardown after the failed prepare left something; see above"; fi
        return 2
    fi
}

fixes_in() { # fixes_in <sha>: which of the checked PRs the build contains, by their merge subjects
    local n
    for n in 682 683 684 685 686 687 667; do
        if git -C "$REPO" log --format=%s "$1" 2>/dev/null | grep -Eq "#$n([^0-9]|\$)"; then printf '#%s yes  ' "$n"; else printf '#%s NO  ' "$n"; fi
    done
    printf '\n'
}

prepare_ui() { # prepare_ui <root> <evidence> <sha> <app-bin> <daemon-bin> <sparkle-bin>
    local root="$1" evid="$2" sha="$3" app_bin="$4" daemon_bin="$5" sparkle="$6" port sock raw n out
    sock="$(sock_path "$root")"
    printf 'ref=%s\nold=%s (%s)\nnew=%s (%s)\nscratch id=%s\nfixes in this build: %s' "$sha" "$OLD_VERSION" "$OLD_BUILD" "$NEW_VERSION" "$NEW_BUILD" "$SCRATCH_ID" "$(fixes_in "$sha")" >"$evid/run.txt"

    say "==> Owner canary (read-only): real service, socket, programs, install.json, /Applications/Tadpole.app"
    py canary-snapshot --home "$ACCOUNT_HOME" --out "$root/state/canary.raw" --public "$evid/canary-before.json" || return 1

    # First, so its files are past the daemon's five-minute settle by the time the builds are done.
    say "==> Fixture world (git worktree add in the scratch root; /usr/bin/git, no global config)"
    uipy fixture --root "$root" --plan "$(plan_file "$root")" | tee -a "$evid/run.txt" || return 1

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
    # The launcher runs guirun-tadpole-stub.sh: here the UI-check stub (Launchers), which hands setup to the GUI-run stub.
    cp "$REPO/scripts/lib-gui-ui-check-stub.sh" "$raw/Contents/Resources/guirun-tadpole-stub.sh" || return 1
    cp "$REPO/scripts/lib-gui-stub-tadpole.sh" "$raw/Contents/Resources/guirun-setup-stub.sh" || return 1
    codesign --force --sign - "$raw/Contents/Helpers/tadpole" || return 1

    say "==> LaunchServices probe app (background only; run only by start)"
    make_probe "$root" || return 1

    say "==> Scratch feed server on 127.0.0.1 (the NEW build, for the held update)"
    py spawn --pidfile "$root/state/server.pid" --log "$root/state/http.log" --cwd "$root" -- \
        "$PY" -I -B "$LIB" serve --dir "$root/feed" --port-file "$root/state/port" >/dev/null || return 1
    n=0; while [ ! -s "$root/state/port" ] && [ "$n" -lt 40 ]; do sleep 0.25; n=$((n + 1)); done
    port="$(cat "$root/state/port" 2>/dev/null)"
    case "$port" in ""|*[!0-9]*) warn "feed server did not start"; return 1 ;; esac

    say "==> OLD and NEW bundles, throwaway EdDSA key (in memory only), signed feed"
    out="$(py bundles --root "$root" --home "$root/home" --raw "$raw" --socket "$sock" --sparkle-bin "$sparkle" --bundle-id "$SCRATCH_ID" \
        --old-version "$OLD_VERSION" --new-version "$NEW_VERSION" --old-build "$OLD_BUILD" --new-build "$NEW_BUILD" \
        --port "$port" --public-out "$root/state/public-key")" || return 1
    printf 'feed: %s\n' "$out" >>"$evid/run.txt"

    say "==> Sparkle feed override for $SCRATCH_ID only (user defaults SUFeedURL)"
    "$DEFAULTS_BIN" write "$SCRATCH_ID" SUFeedURL -string "http://127.0.0.1:$port/appcast.xml" || return 1

    say "==> Scratch home and daemon on $sock"
    printf '{"version":"%s"}\n' "$OLD_VERSION" >"$root/home/.tadpole/install.json"
    mkdir -p "$root/home/Library/Application Support/Tadpole" && chmod 700 "$root/home/Library/Application Support/Tadpole" || return 1
    py daemon-policy --root "$root" --out "$root/state/daemon.sb" || return 1
    start_daemon "$root" || return 1

    say "==> Enrolling the fixture repositories in the scratch daemon"
    uipy enroll --socket "$sock" --path "$(repo_main "$root" large)" || return 1
    uipy enroll --socket "$sock" --path "$(repo_main "$root" small)" || return 1
    uipy enroll --socket "$sock" --path "$(repo_main "$root" moved)" || return 1
    uipy after-enroll --root "$root" --plan "$(plan_file "$root")" || return 1
    uipy world --socket "$sock" --plan "$(plan_file "$root")" --expect many --wait 120 | tee "$evid/world-prepare.json" || return 1

    say "==> Owner canary after prepare"
    py canary-compare --home "$ACCOUNT_HOME" --before "$root/state/canary.raw" --public "$evid/canary-prepare.json" || return 1
    printf 'item\tanswer\tnote\ttime\n' >"$evid/results.tsv"
    : >"$evid/scenarios.tsv"
    owner_steps "$root" | tee "$evid/owner-steps.txt"
    say "READY: prepared headless. Nothing was launched. Run 'start --go' only after GO."
}

owner_steps() { # owner_steps <root>
    cat <<EOF

UI CHECK (docs/testing/gui-ui-check.md has every step, PASS and FAIL). The scratch app looks exactly like Tadpole.
Fixes in this build: $(fixes_in "$(sed -n 's/^ref=//p' "$(evidence_dir "$1")/run.txt")")
Before GO: quit the real Tadpole (menu bar icon > Quit Tadpole). Its background service keeps running.
Operator order (the owner only clicks in the app and answers 'U<n> pass' or 'U<n> fail: ...'):
  start --go                         U1 Worktrees table, U2 refresh/hidden window, U3 lazy lists, U4 narrow Cleanup,
                                     U5 one sheet at a time, U6 long path sheet
  scenario launchers-slow            U7 Launchers cancel and reopen;  then scenario launchers-fast
  scenario service-down              U8 steady Down banner, U9 Space first load (small-project), with service-up and
                                     service-down as the checklist says; end with scenario service-up
  scenario none                      U10 popover empty state;  then scenario many
  scenario held-update               U11 held update notice; scenario busy-off when the owner says so
  (U12 #667 contrast only when its fix is in this build)          teardown at the end
Root: $1
EOF
}

# ---------- scenarios ----------

cmd_scenario() {
    local name="${1:-}" given="" root sock delay="" plan
    [ "$#" -gt 0 ] && shift
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --root) [ "$#" -ge 2 ] || die "--root needs a value"; given="$2"; shift 2 ;;
        [0-9]*) delay="$1"; shift ;;
        *) die "scenario: unknown argument $1" ;;
        esac
    done
    case "$name" in
    service-down|service-up|space-fail|busy-setup|busy-off|held-update|launchers-slow|launchers-fast|many|few|none) ;;
    *) die "scenario service-down|service-up|space-fail|busy-setup|busy-off|held-update|launchers-slow [SECONDS]|launchers-fast|many|few|none" ;;
    esac
    root="$(resolve_root "$given")" || exit 2
    sock="$(sock_path "$root")"
    plan="$(plan_file "$root")"
    case "$name" in
    service-down|space-fail)
        stop_daemon "$root"
        [ ! -S "$sock" ] || rm -f "$sock"
        say "$name: the scratch service is stopped. The app shows it Down and retries on its own."
        [ "$name" = space-fail ] && say "Owner: open small-project > Space now (first time): 'Could not load the worktrees: …' with Retry, no spinner." ;;
    service-up)
        start_daemon "$root" || exit 1
        say "service-up: the scratch service answers again; the app reconnects on its next retry." ;;
    busy-setup|held-update)
        if [ "$name" = held-update ] && [ "$(installed_version "$root")" != "$OLD_VERSION" ]; then
            die "the scratch app is already $(installed_version "$root"): run 'reset', then 'start --go', then held-update again"
        fi
        : >"$root/state/hold"
        say "$name: the next Set Up in the scratch app stays on \"working\" until 'scenario busy-off'." ;;
    busy-off)
        rm -f "$root/state/hold"
        say "busy-off: a held setup finishes within a second; the owner clicks Done on its result." ;;
    launchers-slow)
        [ -n "$delay" ] || delay="$DEFAULT_DELAY"
        [ "$delay" -ge 1 ] && [ "$delay" -le 60 ] || die "launchers-slow takes 1 to 60 seconds"
        printf '%s\n' "$delay" >"$root/state/launchers-delay"
        rm -f "$root/state/launcher-previews"
        say "launchers-slow: each launcher preview answers after $delay s and is numbered from Preview 1." ;;
    launchers-fast)
        rm -f "$root/state/launchers-delay"
        say "launchers-fast: launcher previews answer at once." ;;
    many)
        uipy enroll --socket "$sock" --path "$(repo_main "$root" large)" || exit 1
        uipy enroll --socket "$sock" --path "$(repo_main "$root" small)" || exit 1
        uipy world --socket "$sock" --plan "$plan" --expect many --wait 60 || exit 1 ;;
    few)
        uipy unenroll --socket "$sock" --path "$(repo_main "$root" large)" || exit 1
        uipy enroll --socket "$sock" --path "$(repo_main "$root" small)" || exit 1
        uipy world --socket "$sock" --plan "$plan" --expect few --wait 30 || exit 1 ;;
    none)
        uipy unenroll --socket "$sock" --path "$(repo_main "$root" large)" || exit 1
        uipy unenroll --socket "$sock" --path "$(repo_main "$root" small)" || exit 1
        uipy unenroll --socket "$sock" --path "$(repo_main "$root" moved)" || exit 1
        uipy world --socket "$sock" --plan "$plan" --expect none --wait 10 || exit 1 ;;
    esac
    log_scenario "$root" "$name${delay:+ $delay}"
}

cmd_record() { # cmd_record U<n> pass|fail [note...] [--root DIR]
    local item="${1:-}" answer="${2:-}" note="" given="" root evid
    [ "$#" -ge 2 ] && shift 2
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --root) [ "$#" -ge 2 ] || die "--root needs a value"; given="$2"; shift 2 ;;
        *) note="${note:+$note }$1"; shift ;;
        esac
    done
    case "$item" in U[0-9]|U[0-9][0-9]) ;; *) die "record U<n> pass|fail [note]" ;; esac
    case "$answer" in pass|fail) ;; *) die "record U<n> pass|fail [note]" ;; esac
    [ "$answer" = pass ] || [ -n "$note" ] || die "a fail needs a note: what the owner saw"
    root="$(resolve_root "$given")" || exit 2
    evid="$(evidence_dir "$root")"
    printf '%s\t%s\t%s\t%s\n' "$item" "$answer" "$(printf '%s' "$note" | tr '\t\n' '  ')" "$(date '+%Y-%m-%d %H:%M:%S %Z')" >>"$evid/results.tsv"
    say "recorded $item $answer${note:+: $note}"
}

cmd_ui_status() {
    local root rc=0 evid
    root="$(resolve_root "${1:-}")" || exit 2
    cmd_status "$root" || rc=1
    evid="$(evidence_dir "$root")"
    say "launchers: preview delay $(cat "$root/state/launchers-delay" 2>/dev/null || echo 0) s, previews so far $(cat "$root/state/launcher-previews" 2>/dev/null || echo 0)"
    if alive "$root/state/daemon.pid" "$root"; then
        say "world:     $(uipy world --socket "$(sock_path "$root")" --plan "$(plan_file "$root")" --expect many --wait 0 2>&1 | head -n 1)"
    fi
    [ -s "$evid/scenarios.tsv" ] && { say "scenarios:"; sed 's/^/  /' "$evid/scenarios.tsv"; }
    return "$rc"
}

ui_main() {
    local cmd="${1:-}"
    [ "$#" -gt 0 ] && shift
    case "$cmd" in
    prepare) cmd_prepare "$@" ;;
    start) cmd_start "$@" ;;
    scenario) cmd_scenario "$@" ;;
    record) cmd_record "$@" ;;
    status) cmd_ui_status "$(root_arg "$@")" ;;
    reset) cmd_reset "$(root_arg "$@")" ;;
    teardown) cmd_teardown "$(root_arg "$@")" ;;
    -h|--help|help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//' ;;
    *) warn "unknown command '$cmd' (try --help)"; exit 2 ;;
    esac
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    ui_main "$@"
fi

#!/usr/bin/env bash
# Checks that Tadpole holds no network client and never asks Git to use the network (tenet 10,
# docs/design/trust-and-provenance.md section 5.1, docs/trust.md). Prints PASS or FAIL per rule,
# with the file and line of every match on a failure, and exits 1 if any rule fails.
#
#   scripts/audit-no-network.sh [repo-root] [--app Tadpole.app]
#
# Rules:
#   1  No crate on a deny list of network crates in the dependency tree of the shipped programs
#      (tadpole-cli, tadpole-daemon, tadpole-git-shim), checked with `cargo tree --offline`.
#   2  No shipped Rust code uses std::net, TcpStream, UdpSocket or TcpListener. Unix sockets are
#      allowed: the service socket is local.
#   3  No Swift code under app/Sources uses URLSession, URLRequest, NWConnection, NSURLConnection
#      or CFNetwork.
#   4  No shipped Rust code starts `git fetch`, `pull`, `push`, `clone`, `ls-remote` or
#      `submodule update` (a quoted "fetch", "pull", "push", "clone", "ls-remote" or "submodule").
#   5  app/Package.swift has no `.package(` dependency, except ONE, named on purpose: Sparkle, the update client, at
#      the exact version pinned in scripts/lib-sparkle.sh. THE TENET-10 EXCEPTION: the owner's decision of 2026-12-09
#      (docs/brief.md, docs/design/updates.md) is the consent for this one opt-in client and covers nothing else.
#      The app now HOLDS a network client; rules 6 to 8 hold it shut.
#   6  When Sparkle is a dependency, scripts/make-app-bundle.sh writes the off keys (SPARKLE_OFF_KEYS in lib-sparkle.sh:
#      no automatic check, no automatic install, no auto-install option, no system profile, SUSendProfileInfo being the
#      key Sparkle actually reads for that) as false, and the signature keys (SPARKLE_ON_KEYS: verify before extraction,
#      require a signed feed) as true. The check of the built app is rule 8.
#   7  Only app/Sources/App/SparkleUpdateChecker.swift imports Sparkle, so nothing else can reach it.
#   8  With --app: the BUILT Info.plist has those keys as rule 6 says and the update address is SPARKLE_FEED_URL.
#      Needs macOS (plutil). Without --app it is reported as not run.
#   9  SparkleUpdateChecker.swift turns nothing on by itself (#549): no background check, no controller that starts
#      itself, no `automaticallyChecksForUpdates = true`, and at most ONE place each that starts the client, checks, or
#      sets the daily check (the person's own actions; the logic around them is tested in UpdateClientTests).
#
# "Shipped" Rust code means crates/*/src outside test files (a tests/ folder, tests.rs, *_tests.rs,
# testutil.rs) and outside #[cfg(test)] items. Comment lines are skipped.
# Not scanned, on purpose: vfs/ (a separate parked experiment with loopback NFS only; it is not
# built into the app or the shipped programs), crates/conformance and crates/demo (test and demo
# harnesses that run real Git against local fixture repositories; not shipped).
# Needs cargo, grep, awk and find. Offline; installs nothing; writes nothing.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
ROOT=""
APP_PATH=""
while [ $# -gt 0 ]; do
    case "$1" in
        --app) [ $# -ge 2 ] || { echo "audit-no-network: --app needs a path" >&2; exit 2; }; APP_PATH="$2"; shift 2 ;;
        -*) echo "audit-no-network: unknown option: $1" >&2; exit 2 ;;
        *) [ -z "$ROOT" ] || { echo "audit-no-network: one repository root only" >&2; exit 2; }; ROOT="$1"; shift ;;
    esac
done
ROOT="${ROOT:-$HERE}"
ROOT="$(cd "$ROOT" 2>/dev/null && pwd -P)" || { echo "audit-no-network: no such directory" >&2; exit 2; }
FAILS=0

SHIPPED_PACKAGES="tadpole-cli tadpole-daemon tadpole-git-shim"
DENY_CRATES="reqwest hyper h2 ureq curl curl-sys isahc attohttpc openssl openssl-sys native-tls rustls tokio socket2 mio tungstenite"

pass() { echo "PASS rule $1: $2"; }
fail() { echo "FAIL rule $1: $2"; FAILS=$((FAILS + 1)); }
show() { sed "s|^$ROOT/||; s|^|     |"; } # indent matches, relative to the root

# Every shipped Rust line as file:line:text, with test files, #[cfg(test)] items and comments removed.
shipped_rust_lines() {
    [ -d "$ROOT/crates" ] || return 0
    # Paths are matched relative to the root, so a checkout that sits under a folder called "tests"
    # is still scanned.
    (cd "$ROOT" && find crates -name '*.rs' -path '*/src/*' \
        ! -path 'crates/conformance/*' ! -path 'crates/demo/*' \
        ! -path '*/tests/*' ! -name 'tests.rs' ! -name '*_tests.rs' ! -name 'testutil.rs' -print0 |
        sort -z | xargs -0 awk '
        FNR == 1 { skip = 0; pending = 0; depth = 0 }
        {
            line = $0
            opens = gsub(/\{/, "{", line); closes = gsub(/\}/, "}", line)
            if (!skip && !pending && $0 ~ /^[[:space:]]*#\[cfg\(test\)\]/) { pending = 1; next }
            if (pending) {
                # A header with no brace ends at ";" (mod, use, type) or "," (a struct field).
                if (opens == 0) { if ($0 ~ /[;,][[:space:]]*$/) pending = 0; next }
                pending = 0; depth = opens - closes; skip = (depth > 0); next
            }
            if (skip) { depth += opens - closes; if (depth <= 0) skip = 0; next }
            if ($0 ~ /^[[:space:]]*\/\//) next
            print FILENAME ":" FNR ":" $0
        }')
}

# Same, for Swift under app/Sources (comment lines skipped).
swift_lines() {
    [ -d "$ROOT/app/Sources" ] || return 0
    find "$ROOT/app/Sources" -name '*.swift' -print0 | sort -z | xargs -0 awk '
        $0 !~ /^[[:space:]]*\/\// { print FILENAME ":" FNR ":" $0 }'
}

# --- rule 1 ------------------------------------------------------------------------------------
rule1() {
    local label="no network crate in the dependency tree of the shipped programs"
    if ! command -v cargo >/dev/null 2>&1; then fail 1 "$label (cargo not found, so this could not be checked)"; return; fi
    if [ ! -f "$ROOT/Cargo.toml" ]; then fail 1 "$label (no Cargo.toml in the root)"; return; fi
    local pkg tree found="" err dir
    dir="$(safe_tmp_dir audit-tree)" || { fail 1 "$label (could not make a scratch folder)"; return; }
    err="$dir/err"
    for pkg in $SHIPPED_PACKAGES; do
        if ! tree="$(cargo tree --offline --manifest-path "$ROOT/Cargo.toml" -p "$pkg" -e normal --target all --prefix none -f '{p}' 2>"$err")"; then
            fail 1 "$label (cargo tree failed for $pkg: $(head -n 1 "$err"))"; safe_rm_rf "$dir"; return
        fi
        found="$found$(printf '%s\n' "$tree" | awk '{print $1}' | sort -u | grep -Fx -e "$(printf '%s\n' "$DENY_CRATES" | tr ' ' '\n')" | sed "s|^|$pkg depends on |")"$'\n'
    done
    safe_rm_rf "$dir"
    found="$(printf '%s' "$found" | sed '/^$/d')"
    if [ -z "$found" ]; then pass 1 "$label"; else fail 1 "$label"; printf '%s\n' "$found" | sed 's|^|     |'; fi
}

# --- rules 2 to 5: a search that must find nothing ----------------------------------------------
# no_match <rule> <label> <pattern> <stream function> [<allowed-line pattern>]
no_match() {
    local hits
    hits="$($4 | grep -E -e ":[0-9]+:.*($3)" | grep -Ev -e "${5:-^\$}")"
    if [ -z "$hits" ]; then pass "$1" "$2"; else fail "$1" "$2"; printf '%s\n' "$hits" | show; fi
}

rule1
no_match 2 "no TCP or UDP use in shipped Rust code" 'std::net|TcpStream|UdpSocket|TcpListener' shipped_rust_lines
no_match 3 "no URLSession or other network API in app/Sources" 'URLSession|URLRequest|NWConnection|NSURLConnection|CFNetwork' swift_lines
# "clone" is also the name of the clone backend (BackendId::new("clone")): that is a name, not a command.
no_match 4 "no Git command that contacts a remote in shipped Rust code" '"(fetch|pull|push|clone|ls-remote|submodule)"' shipped_rust_lines \
    '(BackendId|backend|as_str\(\)).*"clone"|"clone".*(BackendId|backend)' 
# --- rule 5: the one allowed package -------------------------------------------------------------
SPARKLE_LINE=".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"
HAS_SPARKLE=0
if [ -f "$ROOT/app/Package.swift" ]; then
    # Every .package( line except Sparkle at exactly the pinned version (leading space and a trailing comma ignored).
    hits=""
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        text="$(printf '%s' "$line" | sed -e 's/^[0-9]*://' -e 's/^[[:space:]]*//' -e 's/,[[:space:]]*$//')"
        if [ "$text" = "$SPARKLE_LINE" ]; then HAS_SPARKLE=1; else hits="$hits
app/Package.swift:$line"; fi
    done < <(grep -nE '^[^/]*\.package\(' "$ROOT/app/Package.swift")
    hits="$(printf '%s' "$hits" | sed '/^$/d')"
else
    hits="app/Package.swift: file not found, so it could not be checked"
fi
if [ -z "$hits" ]; then
    if [ "$HAS_SPARKLE" = 1 ]; then pass 5 "app/Package.swift has no package dependency except Sparkle $SPARKLE_PINNED_VERSION (the owner's named tenet-10 exception)"
    else pass 5 "app/Package.swift has no package dependency"; fi
else
    fail 5 "app/Package.swift has no package dependency except Sparkle $SPARKLE_PINNED_VERSION (exact:)"; printf '%s\n' "$hits" | sed 's|^|     |'
fi

# --- rule 6: the plist the app bundle script writes, when Sparkle is there ---------------------------
if [ "$HAS_SPARKLE" = 1 ]; then
    missing=""
    for k in $SPARKLE_OFF_KEYS; do
        grep -Eq "<key>$k</key><false/>" "$ROOT/scripts/make-app-bundle.sh" 2>/dev/null || missing="$missing $k(not false)"
        grep -Eq "<key>$k</key><true/>" "$ROOT/scripts/make-app-bundle.sh" 2>/dev/null && missing="$missing $k(true)"
    done
    for k in $SPARKLE_ON_KEYS; do
        grep -Eq "<key>$k</key><true/>" "$ROOT/scripts/make-app-bundle.sh" 2>/dev/null || missing="$missing $k(not true)"
        grep -Eq "<key>$k</key><false/>" "$ROOT/scripts/make-app-bundle.sh" 2>/dev/null && missing="$missing $k(false)"
    done
    if [ -z "$missing" ]; then pass 6 "scripts/make-app-bundle.sh writes the Sparkle off keys as false (no automatic check, no automatic install, no profile) and requires signed updates and a signed feed"
    else fail 6 "scripts/make-app-bundle.sh writes the Sparkle off keys as false and the signature keys as true"; echo "     wrong there:$missing"; fi
else
    pass 6 "no update client in the app, so no Sparkle keys to check"
fi

# --- rule 7: only one file imports Sparkle ------------------------------------------------------
sparkle_imports="$(swift_lines | grep -E ':[0-9]+:[[:space:]]*(@preconcurrency[[:space:]]+)?import[[:space:]]+Sparkle' | grep -v "app/Sources/App/SparkleUpdateChecker.swift:" || true)"
if [ -z "$sparkle_imports" ]; then pass 7 "only app/Sources/App/SparkleUpdateChecker.swift imports Sparkle"; else fail 7 "only app/Sources/App/SparkleUpdateChecker.swift imports Sparkle"; printf '%s\n' "$sparkle_imports" | show; fi

# --- rule 9: the Sparkle file starts nothing by itself --------------------------------------------
adapter="$ROOT/app/Sources/App/SparkleUpdateChecker.swift"
if [ -f "$adapter" ]; then
    code="$(grep -nEv '^[[:space:]]*//' "$adapter" | sed "s|^|app/Sources/App/SparkleUpdateChecker.swift:|")"
    count() { printf '%s\n' "$code" | grep -cE "$1" || true; }
    r9=""
    for pat in 'checkForUpdatesInBackground' 'automaticallyChecksForUpdates[[:space:]]*=[[:space:]]*true' 'startingUpdater:[[:space:]]*true' 'automaticallyDownloadsUpdates[[:space:]]*=' 'sendsSystemProfile[[:space:]]*='; do
        hits9="$(printf '%s\n' "$code" | grep -E "$pat" || true)"
        [ -z "$hits9" ] || r9="$r9$hits9"$'\n'
    done
    [ "$(count 'automaticallyChecksForUpdates[[:space:]]*=[^=]')" -le 1 ] || r9="${r9}more than one place sets automaticallyChecksForUpdates"$'\n'
    [ "$(count '\.startUpdater\(|\.start\(\)')" -le 1 ] || r9="${r9}more than one place starts the client"$'\n'
    [ "$(count '\.checkForUpdates\(')" -le 1 ] || r9="${r9}more than one place checks for updates"$'\n'
    if [ -z "$r9" ]; then pass 9 "SparkleUpdateChecker.swift starts nothing by itself (one start, one check, one daily-check setter, no background check)"
    else fail 9 "SparkleUpdateChecker.swift starts nothing by itself"; printf '%s' "$r9" | sed 's|^|     |'; fi
else
    pass 9 "no Sparkle adapter file, so nothing to check"
fi

# --- rule 8: the built app ----------------------------------------------------------------------
if [ -n "$APP_PATH" ]; then
    plist="$APP_PATH/Contents/Info.plist"
    if ! command -v plutil >/dev/null 2>&1; then fail 8 "the built app's Info.plist (plutil not found, so this could not be checked)"
    elif [ ! -f "$plist" ]; then fail 8 "the built app's Info.plist (no $plist)"
    else
        bad=""
        for k in $SPARKLE_OFF_KEYS; do
            [ "$(plutil -extract "$k" raw "$plist" 2>/dev/null || true)" = "false" ] || bad="$bad $k"
        done
        for k in $SPARKLE_ON_KEYS; do
            [ "$(plutil -extract "$k" raw "$plist" 2>/dev/null || true)" = "true" ] || bad="$bad $k(not true)"
        done
        [ "$(plutil -extract SUFeedURL raw "$plist" 2>/dev/null || true)" = "$SPARKLE_FEED_URL" ] || bad="$bad SUFeedURL(not $SPARKLE_FEED_URL)"
        if [ -z "$bad" ]; then pass 8 "the built app: automatic checks, automatic install, auto-install option and profiling are all off, updates and the feed must be signed, and the update address is $SPARKLE_FEED_URL"
        else fail 8 "the built app's Info.plist keeps the updater shut"; echo "     wrong or missing:$bad"; fi
    fi
else
    echo "NOTE rule 8 not run: no --app (pass --app Tadpole.app to check a built app's Info.plist; scripts/verify-release.sh does it for every release)"
fi

echo "NOTE not scanned: vfs/ (parked experiment, loopback only, not shipped), crates/conformance, crates/demo (test harnesses)"
if [ "$FAILS" -eq 0 ]; then echo "audit-no-network: all rules passed"; exit 0; fi
echo "audit-no-network: $FAILS rule(s) failed" >&2
exit 1

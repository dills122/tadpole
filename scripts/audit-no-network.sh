#!/usr/bin/env bash
# Checks that Tadpole holds no network client and never asks Git to use the network (tenet 10,
# docs/design/trust-and-provenance.md section 5.1, docs/trust.md). Prints PASS or FAIL per rule,
# with the file and line of every match on a failure, and exits 1 if any rule fails.
#
#   scripts/audit-no-network.sh [repo-root]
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
#   5  app/Package.swift has no `.package(` dependency.
#
# "Shipped" Rust code means crates/*/src outside test files (a tests/ folder, tests.rs, *_tests.rs,
# testutil.rs) and outside #[cfg(test)] items. Comment lines are skipped.
# Not scanned, on purpose: vfs/ (a separate parked experiment with loopback NFS only; it is not
# built into the app or the shipped programs), crates/conformance and crates/demo (test and demo
# harnesses that run real Git against local fixture repositories; not shipped).
# Needs cargo, grep, awk and find. Offline; installs nothing; writes nothing.
set -u

ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)}"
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
    local pkg tree found="" err
    err="$(mktemp "${TMPDIR:-/tmp}/audit-tree.XXXXXX")" || { fail 1 "$label (could not make a scratch file)"; return; }
    for pkg in $SHIPPED_PACKAGES; do
        if ! tree="$(cargo tree --offline --manifest-path "$ROOT/Cargo.toml" -p "$pkg" -e normal --target all --prefix none -f '{p}' 2>"$err")"; then
            fail 1 "$label (cargo tree failed for $pkg: $(head -n 1 "$err"))"; rm -f "$err"; return
        fi
        found="$found$(printf '%s\n' "$tree" | awk '{print $1}' | sort -u | grep -Fx -e "$(printf '%s\n' "$DENY_CRATES" | tr ' ' '\n')" | sed "s|^|$pkg depends on |")"$'\n'
    done
    rm -f "$err"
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
if [ -f "$ROOT/app/Package.swift" ]; then
    hits="$(grep -nE '^[^/]*\.package\(' "$ROOT/app/Package.swift" | sed 's|^|app/Package.swift:|')"
else
    hits="app/Package.swift: file not found, so it could not be checked"
fi
if [ -z "$hits" ]; then pass 5 "app/Package.swift has no package dependency"; else fail 5 "app/Package.swift has no package dependency"; printf '%s\n' "$hits" | sed 's|^|     |'; fi

echo "NOTE not scanned: vfs/ (parked experiment, loopback only, not shipped), crates/conformance, crates/demo (test harnesses)"
if [ "$FAILS" -eq 0 ]; then echo "audit-no-network: all rules passed"; exit 0; fi
echo "audit-no-network: $FAILS rule(s) failed" >&2
exit 1

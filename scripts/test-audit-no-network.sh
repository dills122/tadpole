#!/usr/bin/env bash
# Test for scripts/audit-no-network.sh (#388). Builds a small clean fixture tree in a disposable
# directory, checks that the audit passes on it, then breaks one rule at a time and checks that the
# audit fails with that rule's message. Offline: the "network crate" fixture is a local path crate.
# Needs cargo, grep, awk. Never touches the real repository or HOME.
#
#   scripts/test-audit-no-network.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
AUDIT="$ROOT/scripts/audit-no-network.sh"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SB="$(safe_tmp_dir audit-no-network-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }

# make_clean <dir>: a tiny workspace with the three shipped programs, a Swift source, a Package.swift.
make_clean() {
    local d="$1" p
    mkdir -p "$d/crates" "$d/app/Sources/Client"
    printf '[workspace]\nresolver = "2"\nmembers = ["crates/cli", "crates/daemon", "crates/git-shim"]\n' >"$d/Cargo.toml"
    for p in cli:tadpole-cli daemon:tadpole-daemon git-shim:tadpole-git-shim; do
        mkdir -p "$d/crates/${p%%:*}/src"
        printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\n' "${p##*:}" >"$d/crates/${p%%:*}/Cargo.toml"
        printf 'fn main() {}\n' >"$d/crates/${p%%:*}/src/main.rs"
    done
    # A Unix socket is allowed, and a test module may use anything.
    cat >"$d/crates/daemon/src/main.rs" <<'RS'
use std::os::unix::net::UnixListener;
fn main() { let _ = UnixListener::bind("x.sock"); }
#[cfg(test)]
mod tests {
    use std::net::TcpStream;
    fn t() { let _ = TcpStream::connect("127.0.0.1:1"); run(&["fetch", "origin"]); }
}
RS
    printf 'import Foundation\nstruct S {}\n' >"$d/app/Sources/Client/S.swift"
    printf '// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: "A", targets: [])\n' >"$d/app/Package.swift"
}

# expect_fail <name> <dir> <rule number> : the audit must exit 1 and print "FAIL rule N".
expect_fail() {
    local name="$1" dir="$2" n="$3" out rc
    out="$("$AUDIT" "$dir" 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ] && printf '%s\n' "$out" | grep -q "^FAIL rule $n:" && printf '%s\n' "$out" | grep -q "PASS rule"; then
        ok "$name"
    else
        bad "$name (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2
    fi
}

CLEAN="$SB/clean"
make_clean "$CLEAN"
out="$("$AUDIT" "$CLEAN" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ] && ! printf '%s\n' "$out" | grep -q '^FAIL'; then ok "clean fixture passes"; else bad "clean fixture passes (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

# Rule 1: a network crate in the dependency tree of a shipped program.
D="$SB/r1"; make_clean "$D"
mkdir -p "$D/fake/reqwest/src"
printf '[package]\nname = "reqwest"\nversion = "0.0.0"\nedition = "2021"\n' >"$D/fake/reqwest/Cargo.toml"
: >"$D/fake/reqwest/src/lib.rs"
printf '\n[dependencies]\nreqwest = { path = "../../fake/reqwest" }\n' >>"$D/crates/cli/Cargo.toml"
expect_fail "rule 1: network crate in the tree fails" "$D" 1

# Rule 2: a TCP client in shipped Rust code.
D="$SB/r2"; make_clean "$D"
printf 'fn go() { let _ = std::net::TcpStream::connect("127.0.0.1:9"); }\n' >>"$D/crates/cli/src/main.rs"
expect_fail "rule 2: TcpStream in shipped code fails" "$D" 2

# Rule 3: URLSession in the app.
D="$SB/r3"; make_clean "$D"
printf 'import Foundation\nlet s = URLSession.shared\n' >"$D/app/Sources/Client/Net.swift"
expect_fail "rule 3: URLSession in app sources fails" "$D" 3

# Rule 4: a git fetch in shipped code, and a subcommand written as an argument list.
D="$SB/r4"; make_clean "$D"
printf 'fn go() { let _ = std::process::Command::new("git").args(["fetch", "origin"]).status(); }\n' >>"$D/crates/daemon/src/main.rs"
expect_fail "rule 4: git fetch in shipped code fails" "$D" 4

# Rule 5: a Swift package dependency.
D="$SB/r5"; make_clean "$D"
printf '// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: "A", dependencies: [.package(url: "https://example.invalid/x", from: "1.0.0")], targets: [])\n' >"$D/app/Package.swift"
expect_fail "rule 5: .package( dependency fails" "$D" 5

# A match inside a test-only file or after #[cfg(test)] must not fail (shipped code only).
D="$SB/tests-ok"; make_clean "$D"
mkdir -p "$D/crates/cli/src/deep/tests"
printf 'fn t() { let _ = std::net::TcpStream::connect("x"); run(&["push"]); }\n' >"$D/crates/cli/src/deep/tests/a.rs"
printf 'fn t() { let _ = std::net::UdpSocket::bind("x"); }\n' >"$D/crates/cli/src/helper_tests.rs"
out="$("$AUDIT" "$D" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ]; then ok "test-only code is ignored"; else bad "test-only code is ignored (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

# A test-only struct field ends at its comma; the production code after it is still scanned.
D="$SB/field"; make_clean "$D"
cat >>"$D/crates/cli/src/main.rs" <<'RS'
struct S {
    a: u8,
    #[cfg(test)]
    hook: Option<u8>,
}
impl S {
    fn new() -> S {
        S {
            a: 1,
            #[cfg(test)]
            hook: Some(1),
        }
    }
    fn go(&self) { let _ = std::net::TcpStream::connect("127.0.0.1:9"); }
}
RS
expect_fail "rule 2: code after a test-only field is still scanned" "$D" 2

# A checkout under a folder called "tests" is still scanned.
D="$SB/tests/repo"; mkdir -p "$SB/tests"; make_clean "$D"
printf 'fn go() { let _ = std::net::TcpStream::connect("127.0.0.1:9"); }\n' >>"$D/crates/cli/src/main.rs"
expect_fail "rule 2: a root under a tests folder is still scanned" "$D" 2

# The real repository passes today.
out="$("$AUDIT" "$ROOT" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ]; then ok "this repository passes"; else bad "this repository passes (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

if [ "$FAILS" -ne 0 ]; then echo "test-audit-no-network: $FAILS failed" >&2; exit 1; fi
echo "test-audit-no-network: all passed"

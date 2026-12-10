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

# Rule 5 allows exactly one package: Sparkle at the pinned version (the owner's named tenet-10 exception).
# shellcheck source=lib-sparkle.sh
. "$ROOT/scripts/lib-sparkle.sh"
sparkle_manifest() { # sparkle_manifest <dir> <the dependency text>
    printf '// swift-tools-version:6.0\nimport PackageDescription\nlet package = Package(name: "A", dependencies: [\n    %s,\n], targets: [])\n' "$2" >"$1/app/Package.swift"
}
add_plist_template() { # the four keys the bundle script writes, as the real one does
    mkdir -p "$1/scripts"
    for k in SUEnableAutomaticChecks SUAutomaticallyUpdate SUAllowsAutomaticUpdates SUEnableSystemProfiling; do printf '    <key>%s</key><false/>\n' "$k"; done >"$1/scripts/make-app-bundle.sh"
}
D="$SB/sparkle-ok"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"; add_plist_template "$D"
mkdir -p "$D/app/Sources/App"; printf 'import Foundation\nimport Sparkle\nstruct U {}\n' >"$D/app/Sources/App/SparkleUpdateChecker.swift"
out="$("$AUDIT" "$D" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ] && printf '%s\n' "$out" | grep -q "^PASS rule 5: .*Sparkle $SPARKLE_PINNED_VERSION"; then ok "rule 5: Sparkle at the pinned version, with its plist keys and one importer, passes"; else bad "rule 5: Sparkle at the pinned version passes (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

D="$SB/sparkle-other-version"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"9.9.9\")"; add_plist_template "$D"
expect_fail "rule 5: Sparkle at another version fails" "$D" 5
D="$SB/sparkle-range"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", from: \"$SPARKLE_PINNED_VERSION\")"; add_plist_template "$D"
expect_fail "rule 5: Sparkle with a version range (not exact:) fails" "$D" 5
D="$SB/sparkle-and-other"; make_clean "$D"
printf '// swift-tools-version:6.0\nimport PackageDescription\nlet package = Package(name: "A", dependencies: [\n    .package(url: "%s", exact: "%s"),\n    .package(url: "https://example.invalid/x", exact: "1.0.0"),\n], targets: [])\n' "$SPARKLE_PACKAGE_URL" "$SPARKLE_PINNED_VERSION" >"$D/app/Package.swift"; add_plist_template "$D"
expect_fail "rule 5: Sparkle plus any other package fails" "$D" 5
D="$SB/sparkle-other-url"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"https://example.invalid/Sparkle\", exact: \"$SPARKLE_PINNED_VERSION\")"; add_plist_template "$D"
expect_fail "rule 5: a package named Sparkle from another address fails" "$D" 5

# Rule 6: the bundle script must write the four keys as false.
D="$SB/r6"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"
mkdir -p "$D/scripts"; printf '    <key>SUEnableAutomaticChecks</key><true/>\n    <key>SUAutomaticallyUpdate</key><false/>\n    <key>SUAllowsAutomaticUpdates</key><false/>\n    <key>SUEnableSystemProfiling</key><false/>\n' >"$D/scripts/make-app-bundle.sh"
expect_fail "rule 6: automatic checks turned on fails" "$D" 6
D="$SB/r6b"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"
mkdir -p "$D/scripts"; : >"$D/scripts/make-app-bundle.sh"
expect_fail "rule 6: a bundle script that does not write the keys fails" "$D" 6

# Rule 7: Sparkle imported anywhere but its one adapter file.
D="$SB/r7"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"; add_plist_template "$D"
printf 'import Sparkle\n' >"$D/app/Sources/Client/Other.swift"
expect_fail "rule 7: Sparkle imported outside SparkleUpdateChecker.swift fails" "$D" 7

# Rule 8: the built app's Info.plist (macOS only).
if command -v plutil >/dev/null 2>&1; then
    mkapp() { # mkapp <app> <checks> <auto> <allows> <feed>
        mkdir -p "$1/Contents"
        printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>SUFeedURL</key><string>%s</string><key>SUEnableAutomaticChecks</key><%s/><key>SUAutomaticallyUpdate</key><%s/><key>SUAllowsAutomaticUpdates</key><%s/><key>SUEnableSystemProfiling</key><false/></dict></plist>\n' "$5" "$2" "$3" "$4" >"$1/Contents/Info.plist"
    }
    D="$SB/r8"; make_clean "$D"; sparkle_manifest "$D" ".package(url: \"$SPARKLE_PACKAGE_URL\", exact: \"$SPARKLE_PINNED_VERSION\")"; add_plist_template "$D"
    mkapp "$SB/app-good.app" false false false "$SPARKLE_FEED_URL"
    out="$("$AUDIT" "$D" --app "$SB/app-good.app" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ] && printf '%s\n' "$out" | grep -q "^PASS rule 8"; then ok "rule 8: a built app with the updater shut passes"; else bad "rule 8: a built app with the updater shut passes (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
    for case_ in "true false false:automatic checks on" "false true false:automatic install on" "false false true:the auto-install option on"; do
        set -- ${case_%%:*}; mkapp "$SB/app-bad.app" "$1" "$2" "$3" "$SPARKLE_FEED_URL"
        out="$("$AUDIT" "$D" --app "$SB/app-bad.app" 2>&1)"; rc=$?
        if [ "$rc" -eq 1 ] && printf '%s\n' "$out" | grep -q "^FAIL rule 8"; then ok "rule 8: ${case_#*:} in the built app fails"; else bad "rule 8: ${case_#*:} in the built app fails (exit $rc)"; fi
    done
    mkapp "$SB/app-url.app" false false false "https://github.com/dills122/tadpole/releases/download/appcast/appcast.xml"
    out="$("$AUDIT" "$D" --app "$SB/app-url.app" 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ] && printf '%s\n' "$out" | grep -q "^FAIL rule 8"; then ok "rule 8: another update address in the built app fails"; else bad "rule 8: another update address in the built app fails (exit $rc)"; fi
else
    echo "SKIP rule 8 tests: no plutil"
fi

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

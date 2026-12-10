#!/usr/bin/env bash
# Checks for scripts/set-version.sh (#342). Works on a copy of the manifests in a throwaway
# directory under the system temp directory; the real workspace is only read. Needs cargo for the
# metadata checks; the bundle check needs macOS (skipped, and said so, elsewhere). Exits 1 on any
# mismatch.
#
#   scripts/test-set-version.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
SET="$ROOT/scripts/set-version.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir set-version-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT

ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { # eq <description> <got> <want>
    if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi
}
refuses() { # refuses <description> <command...>: must exit non-zero
    local d="$1"; shift
    if "$@" >/dev/null 2>&1; then bad "$d (it succeeded)"; else ok "$d"; fi
}

# refuses_fast <description> <command...>: must exit non-zero, and must not hang (a watchdog kills
# it after about five seconds; the time is not asserted, only that it ended).
refuses_fast() {
    local d="$1" pid i rc; shift
    "$@" >/dev/null 2>&1 &
    pid=$!
    for i in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; bad "$d (it hung)"; return; fi
    wait "$pid"; rc=$?
    if [ "$rc" = 2 ]; then ok "$d"; else bad "$d (exit $rc, want 2)"; fi
}

# A scratch copy of just the manifests, with empty sources so cargo can read them.
mktree() { # mktree <dir>
    local t="$1" c
    mkdir -p "$t/crates"
    cp "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$t/"
    for c in "$ROOT"/crates/*/; do
        c="$(basename "$c")"
        mkdir -p "$t/crates/$c/src"
        cp "$ROOT/crates/$c/Cargo.toml" "$t/crates/$c/"
        : > "$t/crates/$c/src/lib.rs"
        : > "$t/crates/$c/src/main.rs"
        : > "$t/crates/$c/src/stub.rs"
    done
}
# Every workspace member's version, one per line, sorted and de-duplicated.
member_versions() { # member_versions <tree>
    (cd "$1" && cargo metadata --no-deps --offline --format-version 1 2>/dev/null \
        | grep -o '"name":"tadpole-[a-z-]*","version":"[^"]*"' | sed 's/.*"version":"\([^"]*\)"/\1/' | sort -u)
}
member_licenses() { # member_licenses <tree>
    (cd "$1" && cargo metadata --no-deps --offline --format-version 1 2>/dev/null \
        | tr ',' '\n' | grep '"license":' | sed 's/.*"license"://; s/"//g' | sort -u)
}
lock_versions() { # versions of the workspace members in Cargo.lock
    awk '/^name = "tadpole-/ {m=1; next} m && /^version = / {gsub(/version = |"/, ""); print; m=0}' "$1/Cargo.lock" | sort -u
}
pin_versions() { # the version = "X" pins on tadpole-* path dependencies
    grep -h 'tadpole-[a-z]* = { version = ' "$1"/crates/*/Cargo.toml | sed 's/.*version = "\([^"]*\)".*/\1/' | sort -u
}

# 1. The licence: real workspace, Apache-2.0 everywhere (the LICENSE file is Apache-2.0).
eq "workspace license is Apache-2.0 in every member" "$(member_licenses "$ROOT")" "Apache-2.0"

# 2. Setting from a tag moves every place together.
T="$D/tree"; mktree "$T"
if "$SET" --root "$T" --tag v0.1.0-alpha.1 >"$D/set.log" 2>&1; then ok "set from tag exits 0"; else bad "set from tag exits 0"; cat "$D/set.log" >&2; fi
eq "manifest versions (cargo metadata)" "$(member_versions "$T")" "0.1.0-alpha.1"
eq "dependency pins" "$(pin_versions "$T")" "0.1.0-alpha.1"
eq "Cargo.lock members" "$(lock_versions "$T")" "0.1.0-alpha.1"
eq "--print agrees with what was set" "$("$SET" --root "$T" --print)" "0.1.0-alpha.1"
if "$SET" --root "$T" --check --tag v0.1.0-alpha.1 >/dev/null 2>&1; then ok "--check passes after set"; else bad "--check passes after set"; fi
refuses "--check fails when asked for another version" "$SET" --root "$T" --check --tag v0.1.0-alpha.2

# 3. One crate drifting is caught.
sed 's/^version.workspace = true$/version = "9.9.9"/' "$T/crates/core/Cargo.toml" > "$D/x" && cp "$D/x" "$T/crates/core/Cargo.toml"
refuses "--check fails when one crate has its own version" "$SET" --root "$T" --check

# 4. Same-value runs are stable, and --version works too.
T2="$D/tree2"; mktree "$T2"
"$SET" --root "$T2" --version 2.3.4 >/dev/null 2>&1
"$SET" --root "$T2" --version 2.3.4 >/dev/null 2>&1
eq "--version sets the workspace" "$(member_versions "$T2")" "2.3.4"
eq "setting twice leaves one value in the lock" "$(lock_versions "$T2")" "2.3.4"
"$SET" --root "$T2" --tag v0.1.0-alpha.7 >/dev/null 2>&1
eq "a later set replaces the earlier version" "$(member_versions "$T2")" "0.1.0-alpha.7"

# 5. Refusals: nothing odd becomes a version, and nothing is written.
T3="$D/tree3"; mktree "$T3"; BEFORE="$(cat "$T3/Cargo.toml" "$T3/Cargo.lock")"
refuses "a tag without v is refused" "$SET" --root "$T3" --tag 0.1.0
refuses "a tag that is not a version is refused" "$SET" --root "$T3" --tag vlatest
refuses "a tag with a space is refused" "$SET" --root "$T3" --tag "v0.1.0 x"
refuses "an empty version is refused" "$SET" --root "$T3" --version ""
refuses "two version sources are refused" "$SET" --root "$T3" --tag v1.0.0 --version 1.0.0
refuses_fast "--tag with no value is refused" "$SET" --root "$T3" --tag
refuses_fast "--version with no value is refused" "$SET" --root "$T3" --version
refuses_fast "--root with no value is refused" "$SET" --root
refuses "a directory with no workspace is refused" "$SET" --root "$D" --print
eq "refusals wrote nothing" "$(cat "$T3/Cargo.toml" "$T3/Cargo.lock")" "$BEFORE"

# 6. Version text from Git: exactly on a tag, after a tag, and with no tag at all.
G="$D/git"; mktree "$G"
git_() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$G" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false -c tag.gpgsign=false "$@"; }
git_ init -q . && git_ add -A && git_ commit -q -m one
H1="$(git_ rev-parse --short=7 HEAD)"
eq "no tag: workspace version and the short hash" "$("$SET" --root "$G" --print)" "0.0.0+$H1"
git_ tag v0.1.0-alpha.1
eq "exactly on a tag: the tag, no hash" "$("$SET" --root "$G" --print)" "0.1.0-alpha.1"
echo x > "$G/note.txt"; git_ add -A && git_ commit -q -m two
H2="$(git_ rev-parse --short=7 HEAD)"
eq "after a tag: the tag version plus the short hash" "$("$SET" --root "$G" --print)" "0.1.0-alpha.1+$H2"
"$SET" --root "$G" >/dev/null 2>&1
eq "no arguments sets that text" "$(member_versions "$G")" "0.1.0-alpha.1+$H2"
eq "and --print on a set tree does not stack hashes" "$("$SET" --root "$G" --print)" "0.1.0-alpha.1+$H2"

# 7. The app bundle's version is the same text (macOS only).
if [ "$(uname -s)" = "Darwin" ]; then
    mkdir -p "$D/bin/Tadpole_TadpoleApp.bundle"
    printf '#!/bin/sh\necho stub\n' > "$D/bin/TadpoleMenuBar"; chmod 755 "$D/bin/TadpoleMenuBar"
    echo png > "$D/bin/Tadpole_TadpoleApp.bundle/x.png"
    # The app carries the update client, so a bundle needs a Sparkle.framework beside the binary (a stand-in here).
    # shellcheck source=lib-fake-sparkle.sh
    . "$ROOT/scripts/lib-fake-sparkle.sh"
    fake_framework "$D/bin" "$D/bin/TadpoleMenuBar"
    if "$ROOT/scripts/make-app-bundle.sh" --bin "$D/bin/TadpoleMenuBar" --out "$D/out" >"$D/bundle.log" 2>&1; then
        eq "bundle CFBundleShortVersionString is the script's text" \
            "$(plutil -extract CFBundleShortVersionString raw "$D/out/Tadpole.app/Contents/Info.plist")" "$("$SET" --root "$ROOT" --print)"
    else
        bad "bundle builds with no --version"; cat "$D/bundle.log" >&2
    fi
    if "$ROOT/scripts/make-app-bundle.sh" --bin "$D/bin/TadpoleMenuBar" --out "$D/out2" --version 0.1.0-alpha.1 >/dev/null 2>&1; then
        eq "bundle with --version uses it" \
            "$(plutil -extract CFBundleShortVersionString raw "$D/out2/Tadpole.app/Contents/Info.plist")" "0.1.0-alpha.1"
    else
        bad "bundle builds with --version"
    fi
else
    echo "SKIP: bundle version check (needs macOS)"
fi

if [ "$FAILS" -eq 0 ]; then echo "All set-version checks passed."; else echo "$FAILS check(s) failed." >&2; exit 1; fi

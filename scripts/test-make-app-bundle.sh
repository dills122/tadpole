#!/usr/bin/env bash
# Checks for scripts/make-app-bundle.sh. Builds Tadpole.app from a stub executable into a
# throwaway directory under the system temp directory and asserts the Info.plist keys, the icon,
# the ad hoc signature and that the executable runs. Never touches ~/.tadpole or the real app.
# Needs macOS (codesign, plutil, iconutil). Exits 1 on any mismatch.
#
#   scripts/test-make-app-bundle.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
MAKE="$ROOT/scripts/make-app-bundle.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir app-bundle-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT

ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
check() { # check <description> <command...>
    local d="$1"; shift
    if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi
}
plist() { plutil -extract "$1" raw "$APP/Contents/Info.plist" 2>/dev/null; }
expect() { # expect <key> <value>
    local got; got="$(plist "$1")"
    if [ "$got" = "$2" ]; then ok "Info.plist $1 = $2"; else bad "Info.plist $1: got '$got', want '$2'"; fi
}

# A stub executable: compiled hello if a C compiler is there, else a shell script.
mkdir -p "$D/bin"
STUB="$D/bin/TreepoolMenuBar"
if command -v cc >/dev/null 2>&1 \
    && printf '#include <stdio.h>\nint main(void){puts("stub-ok");return 0;}\n' > "$D/hello.c" \
    && cc -o "$STUB" "$D/hello.c" >/dev/null 2>&1; then
    echo "stub: compiled"
else
    printf '#!/bin/sh\necho stub-ok\n' > "$STUB"
    chmod 755 "$STUB"
    echo "stub: shell script"
fi

mkdir -p "$D/bin/Treepool_TreepoolApp.bundle"
echo png > "$D/bin/Treepool_TreepoolApp.bundle/brand-mark-light.png"

OUT="$D/out"
LOG="$D/make.log"
if "$MAKE" --bin "$STUB" --out "$OUT" --version 1.2.3-test >"$LOG" 2>&1; then
    ok "make-app-bundle exits 0"
else
    bad "make-app-bundle exits 0"; cat "$LOG" >&2
fi
APP="$OUT/Tadpole.app"

check "bundle directory exists" test -d "$APP"
check "executable is runnable" test -x "$APP/Contents/MacOS/TreepoolMenuBar"
if [ "$("$APP/Contents/MacOS/TreepoolMenuBar" 2>&1)" = "stub-ok" ]; then ok "executable runs and prints stub-ok"; else bad "executable runs"; fi
check "Tadpole.icns present" test -s "$APP/Contents/Resources/Tadpole.icns"
check "icns is the brand icon" cmp "$APP/Contents/Resources/Tadpole.icns" "$ROOT/docs/brand/macos/Tadpole.icns"
check "Info.plist lints" plutil -lint "$APP/Contents/Info.plist"
expect CFBundleName Tadpole
expect CFBundleDisplayName Tadpole
expect CFBundleIdentifier io.github.dills122.tadpole
expect CFBundleExecutable TreepoolMenuBar
expect CFBundleIconFile Tadpole
expect CFBundlePackageType APPL
expect CFBundleShortVersionString 1.2.3-test
expect LSUIElement true
expect LSMinimumSystemVersion 14.0
expect NSHumanReadableCopyright "Copyright 2026 Tadpole contributors"
expect NSHighResolutionCapable true
build="$(plist CFBundleVersion)"
case "$build" in
    '' | *[!0-9]*) bad "CFBundleVersion is a number (got '$build')" ;;
    *) ok "CFBundleVersion is a number ($build)" ;;
esac
check "codesign verify --deep --strict" codesign --verify --deep --strict "$APP"
check "icns converts to an iconset" iconutil --convert iconset --output "$D/check.iconset" "$APP/Contents/Resources/Tadpole.icns"
check "iconset has the 1024 px image" test -f "$D/check.iconset/icon_512x512@2x.png"

# Re-running replaces the bundle it made, and still verifies.
if "$MAKE" --bin "$STUB" --out "$OUT" --version 1.2.4-test >"$LOG" 2>&1 \
    && [ "$(plist CFBundleShortVersionString)" = "1.2.4-test" ] \
    && codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "second run replaces the bundle"
else
    bad "second run replaces the bundle"
fi
check "no stage directory left behind" test -z "$(find "$OUT" -maxdepth 1 -name '.Tadpole.app.stage.*' 2>/dev/null)"

# A resource bundle next to --bin is copied into Contents/Resources (where BrandImages looks).
mkdir -p "$D/withres/Treepool_TreepoolApp.bundle"
echo png > "$D/withres/Treepool_TreepoolApp.bundle/brand-mark-light.png"
cp "$STUB" "$D/withres/TreepoolMenuBar"
if "$MAKE" --bin "$D/withres/TreepoolMenuBar" --out "$D/out3" >"$LOG" 2>&1 \
    && [ -f "$D/out3/Tadpole.app/Contents/Resources/Treepool_TreepoolApp.bundle/brand-mark-light.png" ] \
    && codesign --verify --deep --strict "$D/out3/Tadpole.app" 2>/dev/null; then
    ok "resource bundle copied into Contents/Resources and the bundle still verifies"
else
    bad "resource bundle copied into Contents/Resources and the bundle still verifies"; cat "$LOG" >&2
fi

# Safety refusals: a foreign Tadpole.app, a missing --bin file.
mkdir -p "$D/foreign/Tadpole.app/Contents"
if "$MAKE" --bin "$STUB" --out "$D/foreign" >"$LOG" 2>&1; then
    bad "refuses to replace a foreign Tadpole.app"
elif [ -d "$D/foreign/Tadpole.app/Contents" ]; then
    ok "refuses to replace a foreign Tadpole.app (and leaves it)"
else
    bad "foreign Tadpole.app was removed"
fi
# A prebuilt binary without its sibling resource bundle is refused and replaces nothing.
mkdir -p "$D/nores"
cp "$STUB" "$D/nores/TreepoolMenuBar"
before="$(plist CFBundleShortVersionString)"
if "$MAKE" --bin "$D/nores/TreepoolMenuBar" --out "$OUT" >"$LOG" 2>&1; then
    bad "refuses --bin without a resource bundle"
elif [ "$(plist CFBundleShortVersionString)" = "$before" ] && codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "refuses --bin without a resource bundle (existing app untouched)"
else
    bad "existing app changed after a refused --bin"
fi
if "$MAKE" --bin "$D/nope" --out "$D/o2" >"$LOG" 2>&1; then bad "refuses a missing --bin"; else ok "refuses a missing --bin"; fi

if [ "$FAILS" -gt 0 ]; then
    echo "$FAILS check(s) failed" >&2
    exit 1
fi
echo "all checks passed"

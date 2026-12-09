#!/usr/bin/env bash
# Checks for scripts/make-dmg.sh. Builds a disk image from a stub bundle in a throwaway directory
# under the system temp directory, mounts it read-only at a private mount point, lists it and
# detaches it. An image is never left mounted: the detach runs on every exit path. Signing is
# tried with a fake codesign (no certificate, no network). Needs macOS (hdiutil, codesign).
# Never touches ~/.tadpole, /Applications or the real app. Exits 1 on any mismatch.
#
#   scripts/test-make-dmg.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
MAKE="$ROOT/scripts/make-dmg.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir dmg-test)" || exit 2
MNT=""
cleanup() {
    if [ -n "$MNT" ] && [ -d "$MNT" ]; then hdiutil detach "$MNT" -force >/dev/null 2>&1 || true; fi
    safe_rm_rf "$D"
}
trap cleanup EXIT

ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
refuses() { local d="$1"; shift; if "$@" >/dev/null 2>&1; then bad "$d (it succeeded)"; else ok "$d"; fi; }

if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS (hdiutil)"; exit 0; fi

# A stub bundle: the parts make-dmg reads are the Info.plist version and a signature to carry.
mkapp() { # mkapp <dir> <version>
    local app="$1/Tadpole.app"
    mkdir -p "$app/Contents/MacOS"
    cat > "$app/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.dills122.tadpole</string>
<key>CFBundleExecutable</key><string>TadpoleMenuBar</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$2</string>
</dict></plist>
PL
    printf '#!/bin/sh\necho stub\n' > "$app/Contents/MacOS/TadpoleMenuBar"; chmod 755 "$app/Contents/MacOS/TadpoleMenuBar"
}
# Mount an image read-only at a private mount point, list the top level, detach.
mount_list() { # mount_list <dmg> : sets MNT while mounted, prints the listing
    MNT="$D/mnt.$$.$RANDOM"; mkdir -p "$MNT"
    if hdiutil attach "$1" -readonly -nobrowse -noverify -noautoopen -mountpoint "$MNT" >"$D/attach.log" 2>&1; then
        ls -A "$MNT" | sort | tr '\n' '|'
        hdiutil detach "$MNT" >/dev/null 2>&1 || hdiutil detach "$MNT" -force >/dev/null 2>&1
    else
        echo "ATTACH-FAILED"; cat "$D/attach.log" >&2
    fi
    MNT=""
}
mounted_here() { hdiutil info 2>/dev/null | grep -c "$D" || true; }

mkapp "$D/in" "0.1.0-alpha.1"
OUT="$D/out"
LOG="$D/make.log"

# 1. Unsigned (no --identity): named -unsigned, holds the app, a link to /Applications and a Read Me.
if "$MAKE" --app "$D/in/Tadpole.app" --out "$OUT" >"$LOG" 2>&1; then ok "make-dmg exits 0"; else bad "make-dmg exits 0"; cat "$LOG" >&2; fi
DMG="$OUT/Tadpole-0.1.0-alpha.1-unsigned.dmg"
[ -f "$DMG" ] && ok "image is named Tadpole-<version>-unsigned.dmg" || bad "image is named Tadpole-<version>-unsigned.dmg (have: $(ls "$OUT" 2>/dev/null | tr '\n' ' '))"
eq "image holds the app, the Applications link and Read Me.txt" "$(mount_list "$DMG")" "Applications|Read Me.txt|Tadpole.app|"
MNT="$D/mnt2"; mkdir -p "$MNT"
hdiutil attach "$DMG" -readonly -nobrowse -noverify -noautoopen -mountpoint "$MNT" >/dev/null 2>&1
eq "Applications is a link to /Applications" "$(readlink "$MNT/Applications")" "/Applications"
eq "the app inside is the app we gave" "$(plutil -extract CFBundleShortVersionString raw "$MNT/Tadpole.app/Contents/Info.plist")" "0.1.0-alpha.1"
if grep -qi "not notarized\|not been checked" "$MNT/Read Me.txt"; then ok "unsigned Read Me says it is not notarized"; else bad "unsigned Read Me says it is not notarized"; fi
if [ -s "$MNT/Read Me.txt" ] && [ "$(wc -l < "$MNT/Read Me.txt")" -le 30 ]; then ok "Read Me.txt is short"; else bad "Read Me.txt is short"; fi
hdiutil detach "$MNT" >/dev/null 2>&1 || hdiutil detach "$MNT" -force >/dev/null 2>&1; MNT=""
eq "nothing from this test is still mounted" "$(mounted_here)" "0"
eq "no staging directory is left in the output folder" "$(find "$OUT" -maxdepth 1 -name '.*stage*' | wc -l | tr -d ' ')" "0"

# 2. --identity: the signed name, and the image is signed (fake codesign, ad hoc underneath).
FAKEBIN="$D/fakebin"; mkdir -p "$FAKEBIN"; export FAKE_CODESIGN_LOG="$D/codesign.log"; : > "$FAKE_CODESIGN_LOG"
cat > "$FAKEBIN/codesign" <<'FAKE'
#!/bin/bash
echo "$*" >> "$FAKE_CODESIGN_LOG"
args=(); skip=0
for a in "$@"; do
    if [ "$skip" = 1 ]; then args+=("-"); skip=0; continue; fi
    case "$a" in --timestamp) ;; --sign) args+=("$a"); skip=1 ;; *) args+=("$a") ;; esac
done
exec /usr/bin/codesign "${args[@]}"
FAKE
chmod 755 "$FAKEBIN/codesign"
if PATH="$FAKEBIN:$PATH" "$MAKE" --app "$D/in/Tadpole.app" --out "$D/out2" --identity "Fake Identity (TEAM123456)" >"$LOG" 2>&1; then ok "make-dmg --identity exits 0 (fake codesign)"; else bad "make-dmg --identity exits 0 (fake codesign)"; cat "$LOG" >&2; fi
SDMG="$D/out2/Tadpole-0.1.0-alpha.1.dmg"
[ -f "$SDMG" ] && ok "signed image is named Tadpole-<version>.dmg" || bad "signed image is named Tadpole-<version>.dmg"
eq "the image was signed once, with the identity and a timestamp" "$(grep -c -- '--sign Fake Identity (TEAM123456).*--timestamp\|--timestamp.*--sign Fake Identity (TEAM123456)' "$FAKE_CODESIGN_LOG")" "1"
if codesign --verify "$SDMG" >/dev/null 2>&1; then ok "signed image verifies"; else bad "signed image verifies"; fi
MNT="$D/mnt3"; mkdir -p "$MNT"
hdiutil attach "$SDMG" -readonly -nobrowse -noverify -noautoopen -mountpoint "$MNT" >/dev/null 2>&1
if grep -qi "not notarized\|not been checked" "$MNT/Read Me.txt"; then bad "signed Read Me does not claim it is unchecked"; else ok "signed Read Me does not claim it is unchecked"; fi
hdiutil detach "$MNT" >/dev/null 2>&1 || hdiutil detach "$MNT" -force >/dev/null 2>&1; MNT=""
eq "nothing from this test is still mounted (signed)" "$(mounted_here)" "0"

# 3. Refusals: nothing is written when the input is wrong.
refuses "a missing app is refused" "$MAKE" --app "$D/nope/Tadpole.app" --out "$D/o3"
mkdir -p "$D/notapp/Tadpole.app"; refuses "a folder that is not a Tadpole bundle is refused" "$MAKE" --app "$D/notapp/Tadpole.app" --out "$D/o4"
refuses "an empty --identity is refused" "$MAKE" --app "$D/in/Tadpole.app" --out "$D/o5" --identity ""
refuses "--identity - (ad hoc) is refused" "$MAKE" --app "$D/in/Tadpole.app" --out "$D/o6" --identity -
refuses "no --app is refused" "$MAKE" --out "$D/o7"
eq "refusals made no image" "$(ls "$D"/o3 "$D"/o4 "$D"/o5 "$D"/o6 "$D"/o7 2>/dev/null | grep -c dmg)" "0"
# An existing image of the same name is replaced only by this script's own output.
echo old > "$D/out3-old.dmg"; mkdir -p "$D/out3"; echo mine > "$D/out3/Tadpole-0.1.0-alpha.1-unsigned.dmg"
refuses "an existing file that is not an image is not overwritten" "$MAKE" --app "$D/in/Tadpole.app" --out "$D/out3"
eq "and it is left as it was" "$(cat "$D/out3/Tadpole-0.1.0-alpha.1-unsigned.dmg")" "mine"
"$MAKE" --app "$D/in/Tadpole.app" --out "$OUT" >/dev/null 2>&1 && ok "a second run replaces the earlier image" || bad "a second run replaces the earlier image"

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

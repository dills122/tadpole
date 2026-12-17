#!/usr/bin/env bash
# Check a finished Tadpole disk image before anyone is told about it. Run by the release
# workflow and by hand:
#
#   scripts/verify-release.sh Tadpole-<version>[-unsigned].dmg [--sums FILE] [--no-smoke]
#
# Checks, each printed as PASS, FAIL or SKIP (with the reason), in this order:
#   1 checksum   the image's line in SHA256SUMS (next to the image, or --sums) matches
#   2 mount      the image mounts read-only at a private mount point (never under /Volumes)
#   3 layout     Tadpole.app, a link to /Applications, Read Me.txt, and Contents/Helpers with
#                tadpole, tadpoled and tadpole-git-shim, every program executable
#   4 version    the file name and the bundle's CFBundleShortVersionString say the same thing
#                (read from the files; nothing is run)
#   4b updates   the update client is carried and held shut (docs/design/updates.md): Contents/Frameworks holds
#                Sparkle.framework and nothing else, with its updater tools; the Info.plist has automatic checks,
#                automatic install, the auto-install option and system profiling (SUEnableSystemProfiling and
#                SUSendProfileInfo) all OFF, verify-before-extraction and a signed feed (SURequireSignedFeed) ON, and the update address scripts/lib-sparkle.sh names (the Cloudflare Pages appcast). The tenet-10
#                audit (scripts/audit-no-network.sh) reads the same keys.
#   5 signature  `codesign --verify --strict` on every Mach-O inside and on the app
#   6 Developer ID, only when the app is signed: the Authority is Developer ID Application, the
#                update public key (SUPublicEDKey) is a real key and not the placeholder, Sparkle.framework is
#                signed by the same team as the app, the hardened runtime is on (also for Sparkle's programs), `spctl --assess` accepts the app and the image, and
#                `stapler validate` accepts both (a ticket is stapled). When the app is not
#                signed (an ad hoc build) these are SKIP with that reason.
#   7 run        only if every check above passed (a rejected image is never executed):
#                `tadpole --version` says the same version, then scripts/alpha-smoke.sh against
#                the programs inside the image (copied to a scratch folder first; the shim is
#                passed under the name `git`). --no-smoke skips the smoke test. `-unsigned` in the
#                name must match an ad hoc signature (checked in step 6).
#
# Exit status: 0 nothing failed (SKIPs are not failures), 1 something failed, 2 usage.
# Needs macOS. No network, no installs, no sudo. The image is detached on every exit path.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
DMG=""
SUMS=""
SMOKE=1
while [ $# -gt 0 ]; do
    case "$1" in
        --sums) [ $# -ge 2 ] || { echo "verify-release: --sums needs a file" >&2; exit 2; }; SUMS="$2"; shift 2 ;;
        --no-smoke) SMOKE=0; shift ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "verify-release: unknown argument: $1 (try --help)" >&2; exit 2 ;;
        *) [ -z "$DMG" ] || { echo "verify-release: one image at a time" >&2; exit 2; }; DMG="$1"; shift ;;
    esac
done
[ -n "$DMG" ] || { echo "verify-release: give the image to check (try --help)" >&2; exit 2; }
[ "$(uname -s)" = "Darwin" ] || { echo "verify-release: needs macOS" >&2; exit 2; }
[ -f "$DMG" ] || { echo "verify-release: no such file: $DMG" >&2; exit 2; }
DMG="$(cd "$(dirname "$DMG")" && pwd -P)/$(basename "$DMG")"
NAME="$(basename "$DMG")"

FAILS=0
pass() { echo "PASS  $*"; }
fail() { echo "FAIL  $*"; FAILS=$((FAILS + 1)); }
skip() { echo "SKIP  $*"; }

D="$(safe_tmp_dir verify-release)" || exit 2
MNT="$D/mnt"
MOUNTED=0
cleanup() {
    if [ "$MOUNTED" = 1 ]; then hdiutil detach "$MNT" >/dev/null 2>&1 || hdiutil detach "$MNT" -force >/dev/null 2>&1; fi
    safe_rm_rf "$D"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

echo "==> Checking $NAME"

# 1. checksum
[ -n "$SUMS" ] || SUMS="$(dirname "$DMG")/SHA256SUMS"
if [ ! -f "$SUMS" ]; then
    fail "checksum: no SHA256SUMS file at $SUMS"
else
    LINE="$(awk -v n="$NAME" '{ f = $2; sub(/^\*/, "", f); if (f == n) print }' "$SUMS")"
    if [ -z "$LINE" ]; then
        fail "checksum: $NAME is not listed in $SUMS"
    else
        WANT="$(printf '%s' "$LINE" | awk '{print $1}')"
        GOT="$(shasum -a 256 "$DMG" | awk '{print $1}')"
        if [ "$WANT" = "$GOT" ]; then pass "checksum: sha256 matches ($GOT)"; else fail "checksum: sha256 differs (listed $WANT, file $GOT)"; fi
    fi
fi

# 2. mount
mkdir -p "$MNT"
if hdiutil attach "$DMG" -readonly -nobrowse -noverify -noautoopen -mountpoint "$MNT" >"$D/attach.log" 2>&1; then
    MOUNTED=1
    pass "mount: the image mounts read-only"
else
    fail "mount: the image does not mount ($(tail -1 "$D/attach.log"))"
    echo "==> $FAILS check(s) failed"
    exit 1
fi
APP="$MNT/Tadpole.app"
HELP="$APP/Contents/Helpers"

# 3. layout
LAYOUT_OK=1
[ -d "$APP" ] || { fail "layout: no Tadpole.app in the image"; LAYOUT_OK=0; }
[ "$(readlink "$MNT/Applications" 2>/dev/null)" = "/Applications" ] || { fail "layout: no link to /Applications"; LAYOUT_OK=0; }
[ -s "$MNT/Read Me.txt" ] || { fail "layout: no Read Me.txt"; LAYOUT_OK=0; }
for f in tadpole tadpoled tadpole-git-shim; do
    if [ -f "$HELP/$f" ] && [ ! -L "$HELP/$f" ] && [ -x "$HELP/$f" ]; then :; else
        fail "layout: Contents/Helpers/$f is missing or not an executable file"; LAYOUT_OK=0
    fi
done
[ "$LAYOUT_OK" = 1 ] && pass "layout: app, Applications link, Read Me.txt, three programs in Contents/Helpers"
if [ ! -d "$APP" ]; then echo "==> $FAILS check(s) failed"; exit 1; fi

# 4. version (read from the files only; nothing inside the image is run yet)
PV="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist" 2>/dev/null || true)"
NV="${NAME#Tadpole-}"; NV="${NV%.dmg}"; NV="${NV%-unsigned}"
if [ -z "$PV" ]; then
    fail "version: the bundle has no CFBundleShortVersionString"
elif [ "$PV" != "$NV" ]; then
    fail "version: the file name says $NV but the bundle says $PV"
else
    pass "version: the file name and the bundle both say $PV"
fi

# 4b. the update client is carried and held shut
UPD_BAD=0
FW="$APP/Contents/Frameworks/Sparkle.framework"
{ [ -f "$FW/Versions/B/Sparkle" ] && [ -L "$FW/Versions/Current" ] && [ -f "$FW/Versions/B/Autoupdate" ] && [ -d "$FW/Versions/B/Updater.app" ]; } \
    || { fail "updates: Contents/Frameworks/Sparkle.framework is missing or not whole (Versions/B/Sparkle, the Current link, Autoupdate, Updater.app)"; UPD_BAD=1; }
OTHER_FW="$(find "$APP/Contents/Frameworks" -mindepth 1 -maxdepth 1 ! -name Sparkle.framework 2>/dev/null | head -n 1)"
[ -z "$OTHER_FW" ] || { fail "updates: Contents/Frameworks holds something besides Sparkle.framework (${OTHER_FW##*/})"; UPD_BAD=1; }
for k in $SPARKLE_OFF_KEYS; do
    [ "$(plutil -extract "$k" raw "$APP/Contents/Info.plist" 2>/dev/null || true)" = "false" ] || { fail "updates: $k is not false in Info.plist"; UPD_BAD=1; }
done
for k in $SPARKLE_ON_KEYS; do
    [ "$(plutil -extract "$k" raw "$APP/Contents/Info.plist" 2>/dev/null || true)" = "true" ] || { fail "updates: $k is not true in Info.plist"; UPD_BAD=1; }
done
FEED="$(plutil -extract SUFeedURL raw "$APP/Contents/Info.plist" 2>/dev/null || true)"
[ "$FEED" = "$SPARKLE_FEED_URL" ] || { fail "updates: SUFeedURL is '$FEED', not $SPARKLE_FEED_URL"; UPD_BAD=1; }
[ "$UPD_BAD" = 0 ] && pass "updates: Sparkle is carried; automatic checks, automatic install and profiling are off; updates and the feed must be signed; the address is $SPARKLE_FEED_URL"

# 5. signature on every Mach-O and on the app
NBAD=0; NMACHO=0
while IFS= read -r f; do
    case "$(file -b "$f")" in
        *Mach-O*)
            NMACHO=$((NMACHO + 1))
            codesign --verify --strict "$f" >"$D/cs.log" 2>&1 || { NBAD=$((NBAD + 1)); echo "      not valid: ${f#"$MNT"/} ($(head -1 "$D/cs.log"))"; }
            ;;
    esac
done < <(find "$APP" -type f)
codesign --verify --deep --strict "$APP" >"$D/cs.log" 2>&1 || { NBAD=$((NBAD + 1)); echo "      app: $(head -1 "$D/cs.log")"; }
if [ "$NBAD" = 0 ] && [ "$NMACHO" -ge 1 ]; then pass "signature: codesign --verify --strict passes for $NMACHO program files and the app"; else fail "signature: $NBAD signature problem(s) among $NMACHO program files and the app"; fi

# 6. Developer ID checks, only for a signed app
codesign -dvv "$APP" >"$D/cd.log" 2>&1 || true
if grep -q '^Authority=Developer ID Application' "$D/cd.log"; then
    SIGNED=1
elif grep -q '^Authority=' "$D/cd.log"; then
    SIGNED=-1
elif grep -q 'Signature=adhoc' "$D/cd.log"; then
    SIGNED=0
else
    SIGNED=-1
fi
case "$SIGNED:$NAME" in
    0:*-unsigned.dmg) ;;
    0:*) fail "unsigned: the app is only ad hoc signed but the image is not named -unsigned; an unsigned build must never carry a release name" ;;
    1:*-unsigned.dmg) fail "unsigned: the app is signed with a Developer ID but the image is named -unsigned" ;;
esac
if [ "$SIGNED" = 1 ]; then
    UPD_KEY="$(plutil -extract SUPublicEDKey raw "$APP/Contents/Info.plist" 2>/dev/null || true)"
    if sparkle_key_is_real "$UPD_KEY"; then pass "Developer ID: the update public key is a real key"; else fail "Developer ID: SUPublicEDKey is not a real update key (it is the placeholder or missing): this release could never verify an update. Run scripts/sparkle-keygen.sh, commit scripts/sparkle-public-key.txt, rebuild"; fi
    team_of() { codesign -dvv "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p' | head -n 1; }
    if [ -d "$FW" ] && [ "$(team_of "$FW")" = "$(team_of "$APP")" ]; then pass "Developer ID: Sparkle.framework is signed by the same team as the app"; else fail "Developer ID: Sparkle.framework is not signed by the same team as the app (re-sign it; the app would refuse to load it)"; fi
    NOTRT=0
    while IFS= read -r f; do
        case "$(file -b "$f")" in *Mach-O*) codesign -dvv "$f" 2>&1 | grep -q 'flags=.*runtime' || { NOTRT=$((NOTRT + 1)); echo "      no hardened runtime: ${f#"$MNT"/}"; } ;; esac
    done < <(find "$APP/Contents/Helpers" "$APP/Contents/MacOS" "$APP/Contents/Frameworks" -type f 2>/dev/null)
    codesign -dvv "$APP" 2>&1 | grep -q 'flags=.*runtime' || NOTRT=$((NOTRT + 1))
    [ "$NOTRT" = 0 ] && pass "Developer ID: signed by a Developer ID Application, hardened runtime on" || fail "Developer ID: $NOTRT file(s) without the hardened runtime"
    if spctl --assess --type execute --verbose=2 "$APP" >"$D/sp.log" 2>&1; then pass "Developer ID: spctl accepts the app"; else fail "Developer ID: spctl rejects the app ($(head -1 "$D/sp.log"))"; fi
    if spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG" >"$D/sp.log" 2>&1; then pass "Developer ID: spctl accepts the image"; else fail "Developer ID: spctl rejects the image ($(head -1 "$D/sp.log"))"; fi
    if stapler validate "$APP" >"$D/st.log" 2>&1; then pass "Developer ID: the app has a stapled notarization ticket"; else fail "Developer ID: no valid stapled ticket on the app ($(tail -1 "$D/st.log"))"; fi
    if stapler validate "$DMG" >"$D/st.log" 2>&1; then pass "Developer ID: the image has a stapled notarization ticket"; else fail "Developer ID: no valid stapled ticket on the image ($(tail -1 "$D/st.log"))"; fi
elif [ "$SIGNED" = 0 ]; then
    skip "Developer ID: the update public key, the framework's team, hardened runtime, spctl and stapler skipped: the app is not signed with a Developer ID (ad hoc build, for testing only)"
else
    fail "Developer ID: the app is signed, but not by a Developer ID Application certificate"
fi

# 7. Run the programs, only when nothing above failed: a rejected image is never executed.
if [ "$FAILS" -gt 0 ]; then
    skip "version: tadpole --version was not run: an earlier check failed, so nothing inside the image is executed"
    skip "smoke: skipped for the same reason"
else
    CV="$("$HELP/tadpole" --version 2>/dev/null | head -1 || true)"
    if [ "$CV" = "tadpole $PV (Tadpole)" ]; then
        pass "version: tadpole --version says $PV too"
    else
        fail "version: the bundle says $PV but tadpole --version says '$CV'"
    fi
    if [ "$SMOKE" = 0 ]; then
        skip "smoke: alpha-smoke.sh skipped (--no-smoke)"
    elif [ "$FAILS" -gt 0 ]; then
        skip "smoke: skipped, tadpole --version did not match"
    else
        mkdir -p "$D/bin"
        cp "$HELP/tadpole" "$HELP/tadpoled" "$D/bin/" && cp "$HELP/tadpole-git-shim" "$D/bin/git"
        # A hand run on a Mac that has Tadpole set up has the live shim folder (~/.tadpole/...) on
        # PATH; the smoke test would take that shim for the real Git. Leave those entries out.
        CLEAN_PATH="$(printf '%s' "$PATH" | tr ':' '\n' | grep -v "^${HOME:-/nonexistent}/\.tadpole/" | paste -sd: -)"
        if PATH="$CLEAN_PATH" "$HERE/scripts/alpha-smoke.sh" --bin-dir "$D/bin" >"$D/smoke.log" 2>&1; then
            pass "smoke: alpha-smoke.sh passes against the programs in the image"
        else
            fail "smoke: alpha-smoke.sh failed against the programs in the image"
            grep '^FAIL' "$D/smoke.log" | sed 's/^/      /'
            tail -15 "$D/smoke.log" | sed 's/^/      /'
        fi
    fi
fi

if [ "$FAILS" -gt 0 ]; then echo "==> $FAILS check(s) failed"; exit 1; fi
echo "==> all checks passed"

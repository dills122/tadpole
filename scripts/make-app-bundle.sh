#!/usr/bin/env bash
# Assemble Tadpole.app around the TadpoleMenuBar tray binary, so macOS shows the Tadpole icon
# (Dock while a window is open, Cmd-Tab, Activity Monitor) instead of the generic terminal icon,
# and so Spotlight, the Dock and `open -a Tadpole` can find it.
#
#   scripts/make-app-bundle.sh                    build the release binary, make ~/.tadpole/Tadpole.app
#   scripts/make-app-bundle.sh --bin PATH         use this TadpoleMenuBar binary instead of building
#   scripts/make-app-bundle.sh --out DIR          put Tadpole.app inside DIR (default ~/.tadpole)
#   scripts/make-app-bundle.sh --version TEXT     override the version (default: scripts/set-version.sh --print)
#   scripts/make-app-bundle.sh --helpers DIR      also carry tadpole, tadpoled and the git shim from DIR
#                                                 in Contents/Helpers (DIR has tadpole, tadpoled and git,
#                                                 the names cargo builds; the shim is stored as tadpole-git-shim)
#   scripts/make-app-bundle.sh --identity NAME    sign for distribution with this signing identity: each
#                                                 program first, then the app, hardened runtime and a secure
#                                                 timestamp, never --deep. Without it the bundle is signed ad hoc.
#
# Layout: Tadpole.app/Contents/{Info.plist, MacOS/TadpoleMenuBar, Resources/Tadpole.icns, and
# Resources/Tadpole_TadpoleApp.bundle (the SwiftPM resource bundle with the in-app images; it
# is copied from the directory the binary sits in, and is required, also with --bin)}.
# SwiftPM's generated Bundle.module does not look in Contents/Resources (it checks the .app root,
# where codesign allows no loose content, then the absolute build path), so BrandImages
# (app/Sources/App/BrandImages.swift) looks in Contents/Resources first.
# Info.plist: LSUIElement is true, so there is no Dock icon at launch; the app switches itself
# to a Dock icon only while a window is open (docs/design/app-ui.md 4.11).
#
# Without --identity this is NOT A RELEASE: the bundle is signed ad hoc (`codesign --sign -`), so
# it runs on the Mac that built it. With --identity the bundle is signed with that Developer ID
# and the hardened runtime, ready to be notarized (notarizing and the disk image are separate
# steps: docs/release.md, scripts/make-dmg.sh). The identity is only a name; no certificate or
# key is read from the repository, and none is ever printed. Needs macOS (codesign, plutil,
# iconutil, sips) and, unless --bin is given, the Swift toolchain. No network of its own (a
# secure timestamp is requested from Apple's server by codesign, only with --identity), no
# installs, no sudo. It writes only into --out (and swift's own app/.build when it builds).
#
# Exit status: 0 bundle made and verified, 2 usage, build or verification error.
set -eu

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
BIN=""
OUT="$HOME/.tadpole"
VERSION=""
HELPERS=""
IDENTITY=""
HAVE_IDENTITY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --bin) BIN="${2:-}"; shift 2 ;;
        --out) OUT="${2:-}"; shift 2 ;;
        --version) VERSION="${2:-}"; shift 2 ;;
        --helpers) HELPERS="${2:-}"; [ -n "$HELPERS" ] || { echo "make-app-bundle: --helpers needs a directory" >&2; exit 2; }; shift 2 ;;
        --identity) IDENTITY="${2:-}"; HAVE_IDENTITY=1; shift 2 ;;
        -h | --help) sed -n '2,/^set -eu/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "make-app-bundle: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done

die() { echo "make-app-bundle: $*" >&2; exit 2; }

[ "$(uname -s)" = "Darwin" ] || die "needs macOS"
for t in codesign plutil iconutil sips; do
    command -v "$t" >/dev/null 2>&1 || die "missing tool: $t"
done
[ -n "$OUT" ] || die "--out needs a directory"
if [ "$HAVE_IDENTITY" = 1 ]; then
    [ -n "$IDENTITY" ] || die "--identity needs a signing identity name"
    [ "$IDENTITY" != "-" ] || die "--identity '-' is the ad hoc identity; leave --identity out instead"
fi
# The programs for Contents/Helpers are checked before anything is built or written.
SHIM_SRC=""
if [ -n "$HELPERS" ]; then
    [ -d "$HELPERS" ] || die "--helpers: not a directory: $HELPERS"
    HELPERS="$(cd "$HELPERS" && pwd -P)"
    if [ -e "$HELPERS/git" ]; then SHIM_SRC="$HELPERS/git"; else SHIM_SRC="$HELPERS/tadpole-git-shim"; fi
    for f in "$HELPERS/tadpole" "$HELPERS/tadpoled" "$SHIM_SRC"; do
        [ -e "$f" ] || die "--helpers: missing $f (need tadpole, tadpoled and git, the shim)"
        [ ! -L "$f" ] || die "--helpers: $f is a symbolic link; the bundle must carry the real file"
        [ -f "$f" ] && [ -x "$f" ] || die "--helpers: $f is not an executable file"
    done
fi

BUNDLE_ID="io.github.dills122.tadpole"
EXE="TadpoleMenuBar"
ICNS_SRC="$HERE/docs/brand/macos/Tadpole.icns"
[ -f "$ICNS_SRC" ] || die "missing icon: $ICNS_SRC"

# 1. The binary: given, or a release build of the one product.
if [ -z "$BIN" ]; then
    command -v swift >/dev/null 2>&1 || die "no swift toolchain; pass --bin PATH"
    echo "==> Building $EXE (swift build -c release, in app/.build)"
    (cd "$HERE/app" && swift build -c release --product "$EXE") || die "swift build failed"
    BIN_DIR="$(cd "$HERE/app" && swift build -c release --show-bin-path)" || die "cannot find the build output"
    BIN="$BIN_DIR/$EXE"
fi
[ -f "$BIN" ] && [ -x "$BIN" ] || die "not an executable file: $BIN"
BIN_DIR="$(cd "$(dirname "$BIN")" && pwd -P)"
RES_BUNDLE="$BIN_DIR/Tadpole_TadpoleApp.bundle"
[ -d "$RES_BUNDLE" ] || die "no resource bundle next to the binary: $RES_BUNDLE (a prebuilt --bin must stay beside its Tadpole_TadpoleApp.bundle; without it the app can crash at launch)"

# 2. Version: given, else the one text scripts/set-version.sh gives (the tag, or the tag plus
# +<short hash> off a tag), so the bundle agrees with `tadpole --version` (#342). Build number =
# commit count.
if [ -z "$VERSION" ]; then
    VERSION="$("$HERE/scripts/set-version.sh" --root "$HERE" --print 2>/dev/null || true)"
fi
[ -n "$VERSION" ] || VERSION="0"
VERSION="$(printf '%s' "$VERSION" | tr -c 'A-Za-z0-9._+-' '-')"
BUILD="$(git -C "$HERE" rev-list --count HEAD 2>/dev/null || true)"
[ -n "$BUILD" ] || BUILD="1"

# 3. Assemble in a staging directory next to the target, then swap it in.
mkdir -p "$OUT" || die "cannot create $OUT"
OUT="$(cd "$OUT" && pwd -P)"
APP="$OUT/Tadpole.app"
if [ -e "$APP" ]; then
    # Only replace something this script made.
    ID_OLD="$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist" 2>/dev/null || true)"
    [ "$ID_OLD" = "$BUNDLE_ID" ] || die "$APP exists and is not a Tadpole bundle; not touching it"
fi
STAGE="$(safe_stage_dir .Tadpole.app.stage "$OUT")" || die "cannot make a staging directory in $OUT"
trap 'safe_rm_rf "$STAGE"' EXIT
S="$STAGE/Tadpole.app"
mkdir -p "$S/Contents/MacOS" "$S/Contents/Resources"
cp "$BIN" "$S/Contents/MacOS/$EXE"
chmod 755 "$S/Contents/MacOS/$EXE"
cp "$ICNS_SRC" "$S/Contents/Resources/Tadpole.icns"
if [ -d "$RES_BUNDLE" ]; then
    cp -R "$RES_BUNDLE" "$S/Contents/Resources/"
fi

if [ -n "$HELPERS" ]; then
    # Programs setup copies to ~/.tadpole/bin (docs/design/install-and-setup.md section 4). The
    # shim is built as `git`; inside the bundle it is tadpole-git-shim so nothing named git is
    # ever on a path by accident.
    mkdir -p "$S/Contents/Helpers"
    cp "$HELPERS/tadpole" "$S/Contents/Helpers/tadpole"
    cp "$HELPERS/tadpoled" "$S/Contents/Helpers/tadpoled"
    cp "$SHIM_SRC" "$S/Contents/Helpers/tadpole-git-shim"
    chmod 755 "$S/Contents/Helpers/tadpole" "$S/Contents/Helpers/tadpoled" "$S/Contents/Helpers/tadpole-git-shim"
fi

cat > "$S/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Tadpole</string>
    <key>CFBundleDisplayName</key><string>Tadpole</string>
    <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
    <key>CFBundleExecutable</key><string>$EXE</string>
    <key>CFBundleIconFile</key><string>Tadpole</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$BUILD</string>
    <key>LSUIElement</key><true/>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>NSHumanReadableCopyright</key><string>Copyright 2026 Tadpole contributors</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# 4. Sign, then verify before anything is swapped in. Ad hoc as always, or with --identity: each
# program under Helpers first, then the app (no --deep), hardened runtime and a secure timestamp.
plutil -lint "$S/Contents/Info.plist" >/dev/null || die "Info.plist is not valid"
if [ "$HAVE_IDENTITY" = 1 ]; then
    for h in "$S"/Contents/Helpers/*; do
        [ -e "$h" ] || continue
        codesign --force --options runtime --timestamp --sign "$IDENTITY" "$h" 2>&1 || die "codesign failed for ${h##*/}"
    done
    codesign --force --options runtime --timestamp --sign "$IDENTITY" "$S" 2>&1 || die "codesign failed for the app"
else
    codesign --force --deep --sign - "$S" 2>&1 || die "codesign failed"
fi
codesign --verify --deep --strict "$S" 2>&1 || die "codesign verification failed"

ICON_TMP="$STAGE/icns.iconset"
iconutil --convert iconset --output "$ICON_TMP" "$S/Contents/Resources/Tadpole.icns" >/dev/null 2>&1 \
    || die "Tadpole.icns is not a valid icns file"
for f in icon_16x16.png icon_32x32.png icon_128x128.png icon_256x256.png icon_512x512.png icon_512x512@2x.png; do
    [ -f "$ICON_TMP/$f" ] || die "Tadpole.icns lacks $f"
done
W="$(sips -g pixelWidth "$ICON_TMP/icon_512x512@2x.png" | awk '/pixelWidth/ {print $2}')"
[ "$W" = "1024" ] || die "Tadpole.icns largest image is $W px wide, expected 1024"

# 5. Swap in. The signature does not depend on the path, so a move keeps it valid.
rm -rf "$APP"
mv "$S" "$APP"
codesign --verify --deep --strict "$APP" 2>&1 || die "codesign verification failed after the move"

echo "==> Made $APP (version $VERSION, build $BUILD, id $BUNDLE_ID)"
if [ "$HAVE_IDENTITY" = 1 ]; then
    echo "    Signed with the given identity (hardened runtime). Not notarized yet: docs/release.md."
else
    echo "    Ad hoc signed only: not a release (no Developer ID or notarization)."
fi
echo "    Open it:  open \"$APP\""
echo "    Quit it:  menu bar icon, "Quit Tadpole" (or: osascript -e 'quit app \"Tadpole\"')"

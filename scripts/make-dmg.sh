#!/usr/bin/env bash
# Make the disk image people download: Tadpole-<version>.dmg from a finished Tadpole.app. The
# image holds the app, a link to /Applications to drag it onto, and a short Read Me.txt.
#
#   scripts/make-dmg.sh --app PATH/Tadpole.app [--out DIR] [--identity NAME]
#
#   --app PATH       the finished bundle (scripts/make-app-bundle.sh); its CFBundleShortVersionString
#                    names the image, so the file, the bundle and `tadpole --version` agree
#   --out DIR        where the image goes (default: the folder holding the app)
#   --identity NAME  sign the image with this signing identity (secure timestamp). Without it the
#                    image is not signed and is named Tadpole-<version>-unsigned.dmg, a build for
#                    your own testing that must never be published. The identity is only a name;
#                    no certificate or key is read from the repository, and none is printed.
#
# Notarizing and stapling the image are separate steps (docs/release.md). Needs macOS (hdiutil,
# ditto, codesign, plutil). No network of its own (the timestamp is requested by codesign, only
# with --identity), no installs, no sudo. It writes only into --out and a staging folder next to
# it, which it removes. It never mounts anything.
#
# Exit status: 0 image made, 2 usage or a refusal (an existing file that is not an image is
# never overwritten).
set -eu

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
APP=""
OUT=""
IDENTITY=""
HAVE_IDENTITY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --app) APP="${2:-}"; shift 2 ;;
        --out) OUT="${2:-}"; shift 2 ;;
        --identity) IDENTITY="${2:-}"; HAVE_IDENTITY=1; shift 2 ;;
        -h | --help) sed -n '2,/^set -eu/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "make-dmg: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done

die() { echo "make-dmg: $*" >&2; exit 2; }

[ "$(uname -s)" = "Darwin" ] || die "needs macOS"
for t in hdiutil ditto codesign plutil; do
    command -v "$t" >/dev/null 2>&1 || die "missing tool: $t"
done
[ -n "$APP" ] || die "--app needs the path to Tadpole.app"
[ -d "$APP" ] || die "not a folder: $APP"
APP="$(cd "$APP" && pwd -P)"
BUNDLE_ID="io.github.dills122.tadpole"
[ "$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist" 2>/dev/null || true)" = "$BUNDLE_ID" ] \
    || die "$APP is not a Tadpole bundle (no Info.plist with the Tadpole identifier)"
if [ "$HAVE_IDENTITY" = 1 ]; then
    [ -n "$IDENTITY" ] || die "--identity needs a signing identity name"
    [ "$IDENTITY" != "-" ] || die "--identity '-' is the ad hoc identity; leave --identity out instead"
fi
VERSION="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist" 2>/dev/null || true)"
[ -n "$VERSION" ] || die "the bundle has no CFBundleShortVersionString"
VERSION="$(printf '%s' "$VERSION" | tr -c 'A-Za-z0-9._+-' '-')"

[ -n "$OUT" ] || OUT="$(dirname "$APP")"
mkdir -p "$OUT" || die "cannot create $OUT"
OUT="$(cd "$OUT" && pwd -P)"
if [ "$HAVE_IDENTITY" = 1 ]; then NAME="Tadpole-$VERSION.dmg"; else NAME="Tadpole-$VERSION-unsigned.dmg"; fi
TARGET="$OUT/$NAME"
if [ -e "$TARGET" ]; then
    hdiutil imageinfo "$TARGET" >/dev/null 2>&1 || die "$TARGET exists and is not a disk image; not touching it"
fi

STAGE="$(safe_stage_dir .Tadpole.dmg.stage "$OUT")" || die "cannot make a staging directory in $OUT"
trap 'safe_rm_rf "$STAGE"' EXIT
VOL="$STAGE/vol"
mkdir -p "$VOL"
ditto "$APP" "$VOL/Tadpole.app" || die "cannot copy the app"
ln -s /Applications "$VOL/Applications"
if [ "$HAVE_IDENTITY" = 1 ]; then
    cat > "$VOL/Read Me.txt" <<TXT
Tadpole $VERSION

To install: drag Tadpole onto the Applications folder, then open it from
Applications. The first time you open it, Tadpole shows what it would set up
and asks before it changes anything.

To remove it later: drag Tadpole from Applications to the Trash. Your
repositories and worktrees are ordinary files and are never deleted.

Project page: https://github.com/dills122/tadpole
TXT
else
    cat > "$VOL/Read Me.txt" <<TXT
Tadpole $VERSION (unsigned test build)

This build is not notarized: Apple has not checked it, and it is for testing
only. macOS will refuse to open it the first time. Drag Tadpole to
Applications; then Control-click it and choose Open (macOS 14), or use
System Settings, Privacy and Security, Open Anyway (macOS 15 and later).

To remove it later: drag Tadpole from Applications to the Trash. Your
repositories and worktrees are ordinary files and are never deleted.
TXT
fi

hdiutil create -quiet -volname Tadpole -srcfolder "$VOL" -fs HFS+ -format UDZO -ov "$STAGE/image" >/dev/null 2>&1 \
    || die "hdiutil could not make the image"
[ -f "$STAGE/image.dmg" ] || die "hdiutil made no image"
if [ "$HAVE_IDENTITY" = 1 ]; then
    codesign --force --timestamp --sign "$IDENTITY" "$STAGE/image.dmg" 2>&1 || die "codesign failed for the image"
    codesign --verify "$STAGE/image.dmg" 2>&1 || die "the image's signature does not verify"
fi
mv -f "$STAGE/image.dmg" "$TARGET"
echo "==> Made $TARGET"
if [ "$HAVE_IDENTITY" = 1 ]; then
    echo "    Signed with the given identity. Not notarized yet: docs/release.md."
else
    echo "    Not signed: for your own testing, never to be published."
fi

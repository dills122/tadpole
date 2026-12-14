#!/usr/bin/env bash
# Notarize a Tadpole.app or a disk image with Apple's notary service, wait for the answer and
# staple the ticket. Used by the release workflow and by hand (docs/release.md).
#
#   scripts/notarize.sh PATH (Tadpole.app | Tadpole-<version>.dmg) CREDENTIAL
#
# CREDENTIAL is one of
#   --keychain-profile NAME                  a profile made with `xcrun notarytool store-credentials`
#                                            (by hand: either an API key or an app-specific password)
#   --key FILE.p8 --key-id ID --issuer ID    an App Store Connect API key (what the workflow uses)
#
# An app is zipped with `ditto -c -k --keepParent` for the upload (the zip is removed); an image
# is uploaded as it is. If Apple's answer is not Accepted the issues log is printed, nothing is
# stapled and the exit status is 1. After Accepted the ticket is stapled and validated.
# Never prints a credential: the key file is only named, never read here.
#
# Exit status: 0 notarized and stapled, 1 not accepted or stapling failed, 2 usage.
# Needs macOS (xcrun notarytool and stapler, ditto, plutil) and the network (Apple's service).
set -u

# shellcheck source=lib-safe-tmp.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib-safe-tmp.sh"

TARGET=""
PROFILE=""
KEY=""
KEY_ID=""
ISSUER=""
while [ $# -gt 0 ]; do
    case "$1" in
        --keychain-profile | --key | --key-id | --issuer)
            [ $# -ge 2 ] || { echo "notarize: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in
                --keychain-profile) PROFILE="$2" ;;
                --key) KEY="$2" ;;
                --key-id) KEY_ID="$2" ;;
                --issuer) ISSUER="$2" ;;
            esac
            shift 2
            ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "notarize: unknown argument: $1 (try --help)" >&2; exit 2 ;;
        *) [ -z "$TARGET" ] || { echo "notarize: one file at a time" >&2; exit 2; }; TARGET="$1"; shift ;;
    esac
done
die() { echo "notarize: $*" >&2; exit 2; }
[ "$(uname -s)" = "Darwin" ] || die "needs macOS"
[ -n "$TARGET" ] || die "give the .app or .dmg to notarize (try --help)"
[ -e "$TARGET" ] || die "no such file or folder: $TARGET"
TARGET="$(cd "$(dirname "$TARGET")" && pwd -P)/$(basename "$TARGET")"
CRED=()
if [ -n "$PROFILE" ]; then
    { [ -z "$KEY$KEY_ID$ISSUER" ]; } || die "give a keychain profile or an API key, not both"
    CRED=(--keychain-profile "$PROFILE")
elif [ -n "$KEY" ]; then
    [ -n "$KEY_ID" ] && [ -n "$ISSUER" ] || die "an API key needs --key-id and --issuer too"
    [ -f "$KEY" ] || die "no such key file: $KEY"
    CRED=(--key "$KEY" --key-id "$KEY_ID" --issuer "$ISSUER")
else
    die "give --keychain-profile NAME, or --key FILE --key-id ID --issuer ID"
fi

WORK="$(safe_tmp_dir tadpole-notarize)" || die "cannot make a scratch folder"
trap 'safe_rm_rf "$WORK"' EXIT
case "$TARGET" in
    *.app) [ -d "$TARGET" ] || die "not a folder: $TARGET"; UPLOAD="$WORK/$(basename "$TARGET" .app).zip"
           ditto -c -k --keepParent "$TARGET" "$UPLOAD" || die "could not zip the app" ;;
    *.dmg) [ -f "$TARGET" ] || die "not a file: $TARGET"; UPLOAD="$TARGET" ;;
    *) die "$TARGET is neither a .app nor a .dmg" ;;
esac

echo "==> Uploading $(basename "$TARGET") to Apple's notary service and waiting for the answer"
xcrun notarytool submit "$UPLOAD" "${CRED[@]}" --wait --output-format json >"$WORK/result.json" 2>"$WORK/err.log"
STATUS="$(plutil -extract status raw -o - "$WORK/result.json" 2>/dev/null || true)"
ID="$(plutil -extract id raw -o - "$WORK/result.json" 2>/dev/null || true)"
if [ "$STATUS" != "Accepted" ]; then
    echo "notarize: Apple's answer was '${STATUS:-no answer}' for submission ${ID:-unknown}" >&2
    sed 's/^/  /' "$WORK/err.log" >&2
    if [ -n "$ID" ]; then
        echo "notarize: the issues Apple lists:" >&2
        xcrun notarytool log "$ID" "${CRED[@]}" 2>&1 | sed 's/^/  /' >&2
    fi
    exit 1
fi
echo "==> Accepted (submission $ID); stapling the ticket"
xcrun stapler staple "$TARGET" >/dev/null 2>"$WORK/err.log" || { echo "notarize: stapling failed" >&2; sed 's/^/  /' "$WORK/err.log" >&2; exit 1; }
xcrun stapler validate "$TARGET" >/dev/null 2>"$WORK/err.log" || { echo "notarize: the stapled ticket does not validate" >&2; sed 's/^/  /' "$WORK/err.log" >&2; exit 1; }
echo "==> Notarized and stapled: $TARGET"

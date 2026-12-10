#!/usr/bin/env bash
# Put the signed appcast on the update site: push it to the `site` branch, never to main (docs/design/updates.md,
# section 5). Cloudflare Pages deploys that branch to https://tadpole.shrimpworks.dev/, so the file appears at the one
# address every installed Tadpole asks (scripts/lib-sparkle.sh, SPARKLE_FEED_URL).
#
#   scripts/publish-appcast.sh --appcast FILE --dmg FILE [--dry-run]
#   scripts/release-local.sh --publish-appcast [--out DIR] [--dry-run]     (the same, with the files from the last release run)
#
# Run it AFTER you have published the release on GitHub (the draft made by release-local.sh --publish-draft): the
# appcast points at the disk image there, so a feed that goes live first sends every tester to a missing file.
#
# What it checks first, in plain words, and refuses (exit 2, nothing pushed) when any is wrong:
#   - the appcast has one signed entry whose download address is a GitHub release file of this project, that entry's
#     signature verifies against the disk image given, and the feed's own signature verifies (Sparkle's sign_update
#     --verify, both; the app accepts only a signed feed, #548). So this script is as safe run on its own as through
#     release-local.sh --publish-appcast.
#   - the feed on the site is not newer than this one (publishing an old dist/ would take every copy back a release)
#   - that release exists and is published (not a draft), and the disk image on GitHub is byte for byte the one that was
#     signed (a different image would fail every update's signature check)
#   - the branch is `site`: this script never pushes anything else, and refuses main or master
# What it does: a throwaway clone of the `site` branch (or a new one if it does not exist yet), the appcast copied in
# (nothing else: no headers file, so Pages sends its own defaults), ONE commit, and ONE normal (not forced) push of that branch. Nothing else is published, and
# nothing in your own checkout changes. Pushing to `site` starts no workflow here (.github/workflows run on main and tags
# only), so it costs no macOS run.
#
# One-time setup, by the owner, in the Cloudflare dashboard (no token is needed on this Mac): Workers & Pages, create a
# Pages project from this GitHub repository (Cloudflare's own git integration), production branch `site`, build command
# empty (or `exit 0`), output directory `/`, preview branches None, custom domain tadpole.shrimpworks.dev.
# docs/release/owner-signing-checklist.md, Part 11.
#
# Secrets: none. It reads no key and no token (gh and git use the login you already have). Needs git, gh and shasum.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
APPCAST=""
DMG=""
DRY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --appcast | --dmg)
            [ $# -ge 2 ] || { echo "publish-appcast: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in --appcast) APPCAST="$2" ;; --dmg) DMG="$2" ;; esac
            shift 2
            ;;
        --dry-run) DRY=1; shift ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "publish-appcast: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done
gitq() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git "$@"; }
refuse() { echo "publish-appcast: nothing was pushed. $*" >&2; exit 2; }

# The one branch this script will ever push.
case "$SPARKLE_SITE_BRANCH" in main | master | "") refuse "the site branch is set to '$SPARKLE_SITE_BRANCH' in scripts/lib-sparkle.sh; it must never be main (a push there starts a macOS run) or empty." ;; esac

[ -n "$APPCAST" ] && [ -f "$APPCAST" ] || refuse "give the signed appcast: --appcast FILE (release-local.sh writes it as appcast.xml in dist/)."
[ -n "$DMG" ] && [ -f "$DMG" ] || refuse "give the disk image that was signed: --dmg FILE (it is checked against the one on GitHub)."
for t in git gh shasum; do command -v "$t" >/dev/null 2>&1 || refuse "$t is not installed."; done
SP_BIN="$(sparkle_bin_dir "$HERE")"
[ -x "$SP_BIN/sign_update" ] || refuse "Sparkle's sign_update is not in $SP_BIN, so the signatures cannot be checked. SwiftPM fetches it with the pinned package: cd app && swift package resolve"

# 1. The appcast: one signed entry that points at a file of this project's releases.
grep -q 'sparkle:edSignature=' "$APPCAST" || refuse "$APPCAST has no signed entry (no sparkle:edSignature). Run scripts/release-local.sh on the release tag to make one."
URL="$(sed -n 's/.*<enclosure[^>]* url="\([^"]*\)".*/\1/p' "$APPCAST" | head -n 1)"
case "$URL" in "$SPARKLE_DOWNLOAD_BASE"/*/*.dmg) ;; *) refuse "the download address in the appcast ('$URL') is not a release file under $SPARKLE_DOWNLOAD_BASE/." ;; esac
REST="${URL#"$SPARKLE_DOWNLOAD_BASE"/}"
TAG="${REST%%/*}"
ASSET="${REST#*/}"
[ "$ASSET" = "$(basename "$DMG")" ] || refuse "the appcast names the file $ASSET, but the disk image given is $(basename "$DMG")."
SIG="$(sed -n 's/.*sparkle:edSignature="\([^"]*\)".*/\1/p' "$APPCAST" | head -n 1)"
"$SP_BIN/sign_update" --verify "$DMG" "$SIG" >/dev/null 2>&1 || refuse "the update signature in the appcast does not verify against $(basename "$DMG"). Every update would be refused. Run scripts/release-local.sh on the release tag again."
"$SP_BIN/sign_update" --verify "$APPCAST" >/dev/null 2>&1 || refuse "the appcast's feed signature does not verify (it is missing, or the file was edited after it was signed). The app refuses such a feed. Run scripts/release-local.sh on the release tag again."
NEW_BUILD="$(sed -n 's/.*<sparkle:version>\([0-9][0-9]*\)<\/sparkle:version>.*/\1/p' "$APPCAST" | head -n 1)"
[ -n "$NEW_BUILD" ] || refuse "the appcast has no build number (sparkle:version)."

# 2. The release is published and its image is the one that was signed.
REPO_SLUG="${SPARKLE_DOWNLOAD_BASE#https://github.com/}"; REPO_SLUG="${REPO_SLUG%/releases/download}"
DRAFT="$(gh release view "$TAG" --repo "$REPO_SLUG" --json isDraft --jq .isDraft 2>/dev/null)" || refuse "I could not ask GitHub about the release $TAG (is it made, and are you signed in? gh auth status)."
[ "$DRAFT" = "false" ] || refuse "the release $TAG is still a draft. Publish it on the Releases page first: the appcast points at its disk image, and a draft's files are not public."
T="$(safe_tmp_dir publish-appcast)" || refuse "I could not make a scratch folder."
trap 'safe_rm_rf "$T"' EXIT
gh release download "$TAG" --repo "$REPO_SLUG" --pattern "$ASSET" --dir "$T/dl" >/dev/null 2>&1 || refuse "I could not download $ASSET from the release $TAG to compare it."
if [ "$(shasum -a 256 "$T/dl/$ASSET" | awk '{print $1}')" != "$(shasum -a 256 "$DMG" | awk '{print $1}')" ]; then
    refuse "the disk image on GitHub is NOT the one that was signed for this appcast (the checksums differ). An appcast for it would fail every update's signature check. Rebuild and sign again from the release you published."
fi

# 3. Where to push: this project's own origin remote, from the checkout this script lives in.
ORIGIN="$(gitq -C "$HERE" remote get-url origin 2>/dev/null)" || refuse "this checkout has no 'origin' remote to push the site branch to."
NAME="$(gitq -C "$HERE" config user.name 2>/dev/null || true)"; EMAIL="$(gitq -C "$HERE" config user.email 2>/dev/null || true)"
[ -n "$NAME" ] && [ -n "$EMAIL" ] || refuse "git has no user.name and user.email for this checkout, so I cannot make the commit. Set them the way you do for your normal commits."

echo "==> Publishing the appcast for $TAG to the branch $SPARKLE_SITE_BRANCH of $REPO_SLUG (feed address $SPARKLE_FEED_URL)"
if [ "$DRY" = 1 ]; then
    echo "    Dry run: the checks above passed. I would clone (or start) the branch $SPARKLE_SITE_BRANCH, add appcast.xml,"
    echo "    make one commit, and push it with a normal push. Nothing was pushed."
    exit 0
fi

W="$T/site"
if gitq ls-remote --exit-code --heads "$ORIGIN" "$SPARKLE_SITE_BRANCH" >/dev/null 2>&1; then
    gitq clone --quiet --depth 1 --branch "$SPARKLE_SITE_BRANCH" --single-branch "$ORIGIN" "$W" || refuse "I could not clone the $SPARKLE_SITE_BRANCH branch."
else
    mkdir -p "$W" && gitq -C "$W" init --quiet -b "$SPARKLE_SITE_BRANCH" && gitq -C "$W" remote add origin "$ORIGIN" || refuse "I could not start the $SPARKLE_SITE_BRANCH branch."
fi
if [ -f "$W/appcast.xml" ]; then
    LIVE_BUILD="$(sed -n 's/.*<sparkle:version>\([0-9][0-9]*\)<\/sparkle:version>.*/\1/p' "$W/appcast.xml" | head -n 1)"
    if [ -n "$LIVE_BUILD" ] && [ "$LIVE_BUILD" -gt "$NEW_BUILD" ]; then
        refuse "the site already offers build $LIVE_BUILD, and this appcast is for the older build $NEW_BUILD. Publishing it would take every copy back a release. Publish the newest release's appcast instead."
    fi
fi
cp "$APPCAST" "$W/appcast.xml"
gitq -C "$W" add appcast.xml
if gitq -C "$W" diff --cached --quiet; then
    echo "    The site already has exactly this appcast; nothing to push."
    exit 0
fi
gitq -C "$W" -c user.name="$NAME" -c user.email="$EMAIL" commit --quiet -m "appcast: Tadpole $TAG" || refuse "I could not make the commit."
gitq -C "$W" push --quiet origin "HEAD:refs/heads/$SPARKLE_SITE_BRANCH" || { echo "publish-appcast: the push to $SPARKLE_SITE_BRANCH failed (the commit was not published). Check your access to the repository, and that nobody else pushed to $SPARKLE_SITE_BRANCH meanwhile." >&2; exit 1; }
echo "==> Pushed. Cloudflare Pages deploys the $SPARKLE_SITE_BRANCH branch in a minute or so; then $SPARKLE_FEED_URL serves this appcast."
echo "    Check it:  curl -sI $SPARKLE_FEED_URL | head -n 5   (expect 200 and an XML type)"

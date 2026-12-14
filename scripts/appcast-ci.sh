#!/usr/bin/env bash
# The ubuntu half of the update feed (docs/release.md, "Release in CI"; workflow .github/workflows/appcast.yml). It
# runs only after the owner has published the draft release. It holds NO key: the signed appcast.xml was made by the
# release workflow's sign job (the only place that has both the update key and Sparkle's macOS tools) and kept as a
# workflow artifact; this script checks it against what is now public, and commits it to the `site` branch.
#
#   scripts/appcast-ci.sh fetch  --dir NEW_DIR --tag TAG --repo OWNER/REPO
#   scripts/appcast-ci.sh check  --dir DIR --tag TAG
#   scripts/appcast-ci.sh commit --dir DIR --tag TAG --repo OWNER/REPO [--dry-run]
#
# DIR holds: appcast.xml, Tadpole-<version>.dmg.edsig, dmg.sha256 (from the sparkle-appcast artifact) and
# Tadpole-<version>.dmg and SHA256SUMS (downloaded from the PUBLISHED release).
#
# check (no network, no token; exit 0 all fine, 2 refused, nothing written either way):
#   - the published image's SHA-256 is the line in SHA256SUMS, and is the one the sign job recorded
#   - the appcast has exactly one item; its address is this tag's image, its length is the image's size, its
#     version text is the tag's, its signature is the one the sign job wrote
#   - that signature verifies against the image with the PUBLIC key committed in scripts/sparkle-public-key.txt
#     (OpenSSL 3, Ed25519): a key that is not the app's would make every update fail, so refuse it here
#   - the feed carries Sparkle's own signature trailer (its cryptographic check needs Sparkle's macOS tool and was
#     made by the sign job; it cannot be redone here, and so the bytes are committed unchanged)
# A rehearsal tag (a release tag plus -rc<number>, like v0.1.0-alpha.2-rc1) passes `check`, so the workflow can make its
#   draft; `commit` REFUSES it (exit 2), so a rehearsal never reaches the live appcast.
# commit: the same checks, then ONE commit of appcast.xml to the branch named in scripts/lib-sparkle.sh (`site`),
#   through GitHub's contents API with the job's own token (GH_TOKEN): an update of one file at a known blob, so it can
#   never overwrite a change made meanwhile, never force-pushes, never touches main, and the commit is made and
#   signed by GitHub. Refuses a feed older than the one the site already serves; does nothing if it is identical.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"

refuse() { echo "appcast-ci: nothing was committed. $*" >&2; exit 2; }
CMD="${1:-}"; [ $# -gt 0 ] && shift
DIR=""; TAG=""; REPO=""; DRY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --dir | --tag | --repo)
            [ $# -ge 2 ] || refuse "$1 needs a value"
            case "$1" in --dir) DIR="$2" ;; --tag) TAG="$2" ;; --repo) REPO="$2" ;; esac
            shift 2 ;;
        --dry-run) DRY=1; shift ;;
        -h | --help) sed -n '2,/^set -/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) refuse "unknown argument: $1" ;;
    esac
done
case "$CMD" in fetch | check | commit) ;; *) refuse "say fetch, check or commit (try --help)" ;; esac
[ -n "$DIR" ] || refuse "give the folder of files: --dir DIR"
if [ "$CMD" = fetch ]; then
    [ ! -e "$DIR" ] && [ ! -L "$DIR" ] || refuse "fetch needs a new folder: $DIR already exists."
else
    [ -d "$DIR" ] || refuse "give the folder of files: --dir DIR"
fi
[ -n "$TAG" ] || refuse "give the release tag: --tag vX.Y.Z"
case "$SPARKLE_SITE_BRANCH" in main | master | "") refuse "the site branch is '$SPARKLE_SITE_BRANCH' in scripts/lib-sparkle.sh; it must never be main or empty." ;; esac

sha256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi; }
filesize() { wc -c <"$1" | tr -d ' '; }

# Tag shapes (a subset of what scripts/set-version.sh accepts, which also allows hyphens anywhere in the suffix):
#   release:    v<number>.<number>.<number> with an optional -suffix of letters, digits and dots: v0.1.0-alpha.2
#   rehearsal:  a release tag, then -rc<number>: v0.1.0-alpha.2-rc1. The workflow makes a draft for it (the draft is
#               never published) so the whole route can be tried; the suffix says it is not the release.
# Sparkle compares the build number (CFBundleVersion, the commit count at build time), never this text, so a rehearsal
# is no "older" or "newer" than the release for any updater; and it never reaches the feed at all (see commit).
tag_is_release_shaped() {
    printf '%s' "$TAG" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$' \
        || printf '%s' "$TAG" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z.]+-rc[0-9]+$'
}
# A rehearsal is any tag that ENDS in -rc<number> (so v0.1.0-rc1 counts too: refusing too much here is the safe side).
tag_is_rehearsal() { printf '%s' "$TAG" | grep -Eq -e '-rc[0-9]+$'; }

# fetch prints only found=true/false for GITHUB_OUTPUT. Absence must be proved by a successful
# artifact-list response; a 404 (which may hide an auth failure) is never proof of absence.
# All GitHub reads get at most three attempts, with 1s/2s backoff for transient failures only.
retry_read() {
    local output="$1" attempt=1 delay=1 rc
    shift
    while :; do
        if "$@" >"$output" 2>"$FETCH_TMP/err"; then return 0; else rc=$?; fi
        cat "$FETCH_TMP/err" >&2
        if [ "$attempt" -ge 3 ] || ! grep -Eiq \
            'HTTP (5[0-9]{2}|429)|rate limit|dial tcp|connection (reset|refused)|TLS handshake timeout|i/o timeout|context deadline exceeded|EOF|network is unreachable|temporary failure in name resolution|no such host' "$FETCH_TMP/err"; then
            echo "::error::Appcast GitHub read failed after $attempt attempt(s); nothing was committed. See the error above." >&2
            return "$rc"
        fi
        echo "Appcast: transient GitHub error; retrying in $delay second(s)." >&2
        sleep "$delay" || return 1
        attempt=$((attempt + 1)); delay=$((delay * 2))
    done
}

download_once() {
    # A failed extraction may leave files: every retry starts in a distinct empty directory.
    FETCH_N=$((${FETCH_N:-0} + 1))
    FETCH_DOWNLOAD="$FETCH_TMP/artifact.$FETCH_N"
    mkdir "$FETCH_DOWNLOAD" || return 1
    gh run download "$RUN_ID" --repo "$REPO" --name sparkle-appcast --dir "$FETCH_DOWNLOAD"
}

fetch() {
    local count f ver="${TAG#v}"
    [ -n "$REPO" ] && [ -n "${GITHUB_SHA:-}" ] || refuse "fetch needs --repo and GITHUB_SHA."
    tag_is_release_shaped || refuse "'$TAG' is not a version tag."
    FETCH_TMP="$(safe_tmp_dir appcast-fetch)" || refuse "no scratch folder."
    trap 'safe_rm_rf "${FETCH_TMP:-}" || true' EXIT
    retry_read "$FETCH_TMP/runs.json" gh api \
        "repos/$REPO/actions/workflows/release.yml/runs?event=push&head_sha=$GITHUB_SHA&per_page=30" || return $?
    # Same-commit tags must never select one another's signing run (#636, R10).
    RUN_ID="$(jq -s -r --arg tag "$TAG" 'if length != 1 or (.[0].workflow_runs | type) != "array" then error("invalid Release run response") else [.[0].workflow_runs[] | select(.conclusion == "success" and .head_branch == $tag)] | sort_by(.created_at) | last | .id // empty end' "$FETCH_TMP/runs.json")" || return 1
    if [ -z "$RUN_ID" ]; then
        echo "::notice::No successful Release run for this tag and commit; nothing was committed." >&2
        echo "found=false"; return 0
    fi
    retry_read "$FETCH_TMP/artifacts.json" gh api \
        "repos/$REPO/actions/runs/$RUN_ID/artifacts?name=sparkle-appcast&per_page=100" --paginate || return $?
    count="$(jq -s -r 'if length == 0 or any(.[]; (.artifacts | type) != "array") then error("invalid artifact response") else [.[].artifacts[] | select(.name == "sparkle-appcast" and .expired == false)] | length end' "$FETCH_TMP/artifacts.json")" || return 1
    if [ "$count" = 0 ]; then
        echo "::notice::Release run $RUN_ID has no unexpired sparkle-appcast artifact; nothing was committed." >&2
        echo "found=false"; return 0
    fi
    retry_read "$FETCH_TMP/download.out" download_once || return $?
    for f in appcast.xml "Tadpole-$ver.dmg.edsig" dmg.sha256; do
        [ -s "$FETCH_DOWNLOAD/$f" ] || { echo "::error::Appcast artifact is incomplete: $f is missing or empty; nothing was committed." >&2; return 1; }
    done
    mv "$FETCH_DOWNLOAD" "$DIR" || return 1
    echo "found=true"
}

check() (
    local ver dmg sha line_sha recorded appcast sig len url want_url pub ossl
    tag_is_release_shaped || refuse "'$TAG' is not a version tag like v0.1.0-alpha.2 (or a rehearsal tag like v0.1.0-alpha.2-rc1)."
    ver="${TAG#v}"
    dmg="$DIR/Tadpole-$ver.dmg"
    appcast="$DIR/appcast.xml"
    for f in "$dmg" "$DIR/SHA256SUMS" "$appcast" "$DIR/Tadpole-$ver.dmg.edsig" "$DIR/dmg.sha256"; do
        [ -f "$f" ] || refuse "$(basename "$f") is missing from $DIR."
    done

    # 1. the published bytes are the recorded bytes
    sha="$(sha256 "$dmg")"
    line_sha="$(awk -v n="Tadpole-$ver.dmg" '$2 == n || $2 == "*" n { print $1 }' "$DIR/SHA256SUMS" | head -n 1)"
    [ -n "$line_sha" ] || refuse "SHA256SUMS has no line for Tadpole-$ver.dmg."
    [ "$sha" = "$line_sha" ] || refuse "the published image's SHA-256 ($sha) is not the one in SHA256SUMS ($line_sha)."
    recorded="$(awk '{print $1}' "$DIR/dmg.sha256" | head -n 1)"
    [ "$sha" = "$recorded" ] || refuse "the published image is not the one the signing job signed for updates (SHA-256 $sha, recorded $recorded). Nothing is offered."

    # 2. the appcast names exactly this image
    [ "$(grep -o '<item>' "$appcast" | wc -l | tr -d ' ')" = 1 ] || refuse "the appcast should hold exactly this one release."
    want_url="$SPARKLE_DOWNLOAD_BASE/$TAG/Tadpole-$ver.dmg"
    url="$(sed -n 's/.*<enclosure[^>]* url="\([^"]*\)".*/\1/p' "$appcast" | head -n 1)"
    [ "$url" = "$want_url" ] || refuse "the appcast points at '$url', not at $want_url."
    len="$(sed -n 's/.*<enclosure[^>]* length="\([0-9]*\)".*/\1/p' "$appcast" | head -n 1)"
    [ "$len" = "$(filesize "$dmg")" ] || refuse "the appcast says the image is $len bytes; the published one is $(filesize "$dmg")."
    grep -qF "<sparkle:shortVersionString>$ver</sparkle:shortVersionString>" "$appcast" || refuse "the appcast's version text is not $ver."
    sig="$(tr -d '[:space:]' <"$DIR/Tadpole-$ver.dmg.edsig")"
    [ -n "$sig" ] || refuse "the image's update signature file is empty."
    grep -qF "sparkle:edSignature=\"$sig\"" "$appcast" || refuse "the appcast's signature is not the one the signing job wrote for the image."
    grep -q 'sparkle-signatures:' "$appcast" || refuse "the appcast has no feed signature (the app accepts only a signed feed)."
    [ -n "$(sed -n 's/.*<sparkle:version>\([0-9][0-9]*\)<\/sparkle:version>.*/\1/p' "$appcast" | head -n 1)" ] || refuse "the appcast has no build number."

    # 3. the signature verifies against the PUBLIC key that is built into the app (Ed25519 over the image's bytes)
    ossl="${OPENSSL:-openssl}"
    command -v "$ossl" >/dev/null 2>&1 || refuse "openssl is not installed, so the update signature cannot be checked."
    case "$("$ossl" version 2>/dev/null)" in "OpenSSL 3"*) ;; *) refuse "this openssl is not OpenSSL 3 (it cannot check an Ed25519 signature of a whole file)." ;; esac
    pub="$(sparkle_public_key "$HERE")"
    sparkle_key_is_real "$pub" || refuse "scripts/sparkle-public-key.txt holds only the placeholder."
    local t; t="$(safe_tmp_dir appcast-ci)" || refuse "no scratch folder."
    # The check runs in a subshell: this EXIT trap covers refuse/exit as well as success,
    # and cannot replace commit()'s own EXIT trap (#636, R8).
    trap 'safe_rm_rf "$t" || true' EXIT
    # A raw 32-byte Ed25519 public key in a SubjectPublicKeyInfo wrapper, which OpenSSL reads.
    { printf '%b' "$(printf '%s' 302a300506032b6570032100 | sed 's/../\\x&/g')"; printf '%s' "$pub" | "$ossl" base64 -d -A; } >"$t/pub.der" 2>/dev/null
    [ "$(filesize "$t/pub.der")" = 44 ] || refuse "the committed public key is not a 32-byte Ed25519 key."
    printf '%s' "$sig" | "$ossl" base64 -d -A >"$t/sig.bin" 2>/dev/null
    [ "$(filesize "$t/sig.bin")" = 64 ] || refuse "the update signature is not 64 bytes."
    "$ossl" pkeyutl -verify -pubin -inkey "$t/pub.der" -keyform DER -rawin -in "$dmg" -sigfile "$t/sig.bin" >/dev/null 2>&1 \
        || refuse "the update signature does NOT verify against the public key in scripts/sparkle-public-key.txt. Every update would be refused. The update key in the release environment is not the app's key."
    echo "ok: $TAG: the published image matches SHA256SUMS and the signing job's record, and its update signature verifies against the committed public key."
)

commit() {
    local repo="$REPO" appcast="$DIR/appcast.xml" cur cur_sha cur_build new_build t body
    # First, before any file is read and before GitHub is asked anything: a rehearsal must never reach the update feed.
    tag_is_rehearsal && refuse "'$TAG' is a rehearsal tag (it ends in -rc<number>); a rehearsal never goes into the live appcast. Only the release tag itself (like v0.1.0-alpha.2) does."
    [ -n "$repo" ] || refuse "give --repo OWNER/REPO."
    case "$repo" in */*) ;; *) refuse "--repo must be OWNER/REPO." ;; esac
    check || exit $?
    for t in gh jq; do command -v "$t" >/dev/null 2>&1 || refuse "$t is not installed."; done
    new_build="$(sed -n 's/.*<sparkle:version>\([0-9][0-9]*\)<\/sparkle:version>.*/\1/p' "$appcast" | head -n 1)"
    # COMMIT_TMP is global on purpose: the EXIT trap runs after this function has returned, when a local is gone.
    COMMIT_TMP="$(safe_tmp_dir appcast-ci)" || refuse "no scratch folder."
    t="$COMMIT_TMP"
    trap 'safe_rm_rf "${COMMIT_TMP:-}" || true' EXIT
    cur_sha=""
    if cur="$(gh api "repos/$repo/contents/appcast.xml?ref=$SPARKLE_SITE_BRANCH" 2>"$t/err")"; then
        cur_sha="$(printf '%s' "$cur" | jq -r '.sha // empty')"
        printf '%s' "$cur" | jq -r '.content // empty' | tr -d '\n' | base64 -d >"$t/current.xml" 2>/dev/null || : >"$t/current.xml"
        if cmp -s "$t/current.xml" "$appcast"; then echo "The site already has exactly this appcast; nothing to commit."; exit 0; fi
        cur_build="$(sed -n 's/.*<sparkle:version>\([0-9][0-9]*\)<\/sparkle:version>.*/\1/p' "$t/current.xml" | head -n 1)"
        if [ -n "$cur_build" ] && [ "$cur_build" -gt "$new_build" ]; then
            refuse "the site already offers build $cur_build, and this appcast is for the older build $new_build. Publishing it would take every copy back a release."
        fi
    else
        grep -q -i 'not found' "$t/err" || refuse "I could not read appcast.xml on the $SPARKLE_SITE_BRANCH branch ($(head -n 1 "$t/err"))."
    fi
    echo "==> Committing the appcast for $TAG to the branch $SPARKLE_SITE_BRANCH of $repo (feed address $SPARKLE_FEED_URL)"
    if [ "$DRY" = 1 ]; then echo "    Dry run: the checks passed. Nothing was committed."; exit 0; fi
    body="$t/body.json"
    if [ -n "$cur_sha" ]; then
        jq -n --arg m "appcast: Tadpole $TAG" --arg b "$SPARKLE_SITE_BRANCH" --arg s "$cur_sha" --rawfile c <(base64 <"$appcast" | tr -d '\n') \
            '{message: $m, branch: $b, sha: $s, content: $c}' >"$body"
    else
        jq -n --arg m "appcast: Tadpole $TAG" --arg b "$SPARKLE_SITE_BRANCH" --rawfile c <(base64 <"$appcast" | tr -d '\n') \
            '{message: $m, branch: $b, content: $c}' >"$body"
    fi
    gh api -X PUT "repos/$repo/contents/appcast.xml" --input "$body" >/dev/null || { echo "appcast-ci: GitHub refused the commit (was the $SPARKLE_SITE_BRANCH branch changed meanwhile, or is it protected?). Nothing was changed." >&2; exit 1; }
    echo "==> Committed. Cloudflare Pages deploys the $SPARKLE_SITE_BRANCH branch in a minute or so; then $SPARKLE_FEED_URL serves this appcast."
}

case "$CMD" in fetch) fetch ;; check) check ;; commit) commit ;; esac

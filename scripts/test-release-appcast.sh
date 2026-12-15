#!/usr/bin/env bash
# Test of the update-feed half of the release (docs/release.md, "Release in CI"): the sign job's Sparkle step and
# scripts/appcast-ci.sh. Everything uses a THROWAWAY Ed25519 key made here, Sparkle's own command-line tools, a tiny
# disk image made with hdiutil and a fake `gh`; no keychain, no network, no real key, no GitHub. It needs a Mac with
# Sparkle's tools (cd app && swift package resolve, or TADPOLE_SPARKLE_BIN), OpenSSL 3 (OPENSSL=..., e.g. Homebrew's
# openssl@3) and ruby and jq; without them it says SKIP and exits 0 (CI's Linux job has no hdiutil).
#
#   scripts/test-release-appcast.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }
skip() { echo "SKIP $1"; exit 0; }

# Portable check/refusal coverage: OpenSSL signs dummy bytes, not a release image or a Sparkle feed.
# This catches the check() RETURN-trap leak even when the macOS Sparkle suite is unavailable.
portable_checks() (
    set -euo pipefail
    P="$(safe_tmp_dir appcast-portable)"
    trap 'safe_rm_rf "$P"' EXIT
    mkdir -p "$P/home" "$P/tmp" "$P/files" "$P/bin"
    export HOME="$P/home" TMPDIR="$P/tmp"
    local ossl="${OPENSSL:-openssl}" tag=v0.1.0-alpha.9 dmg=Tadpole-0.1.0-alpha.9.dmg
    case "$("$ossl" version)" in "OpenSSL 3"*) ;; *) ossl=/opt/homebrew/opt/openssl@3/bin/openssl ;; esac
    export OPENSSL="$ossl" TADPOLE_SPARKLE_KEY_FILE="$P/pub.txt"
    "$ossl" genpkey -algorithm ED25519 -out "$P/key.pem"
    "$ossl" pkey -in "$P/key.pem" -pubout -outform DER | tail -c 32 | base64 >"$P/pub.txt"
    printf 'dummy image bytes\n' >"$P/files/$dmg"
    ( cd "$P/files" && shasum -a 256 "$dmg" >SHA256SUMS )
    cp "$P/files/SHA256SUMS" "$P/files/dmg.sha256"
    "$ossl" pkeyutl -sign -inkey "$P/key.pem" -rawin -in "$P/files/$dmg" -out "$P/sig.bin"
    base64 <"$P/sig.bin" | tr -d '\n' >"$P/files/$dmg.edsig"
    local sig len rc=0
    sig="$(cat "$P/files/$dmg.edsig")"; len="$(wc -c <"$P/files/$dmg" | tr -d ' ')"
    cat >"$P/files/appcast.xml" <<XML
<rss><channel><item>
<sparkle:version>42</sparkle:version>
<sparkle:shortVersionString>0.1.0-alpha.9</sparkle:shortVersionString>
<enclosure url="https://github.com/dills122/tadpole/releases/download/$tag/$dmg" length="$len" sparkle:edSignature="$sig"/>
</item></channel></rss>
<!-- sparkle-signatures: fixture only; the real Sparkle suite below verifies a signed feed. -->
XML
    "$ROOT/scripts/appcast-ci.sh" check --dir "$P/files" --tag "$tag" >"$P/log" 2>&1
    [ -z "$(ls -A "$P/tmp")" ] || { cat "$P/log"; echo 'FAIL portable successful check cleanup' >&2; exit 1; }
    ok "portable signed-image check succeeds and cleans scratch files"
    cat >"$P/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$HOME/gh.log"
if [ "$1" = api ] && [ "$2" = -X ] && [ "$3" = PUT ]; then
    while [ $# -gt 0 ]; do
        if [ "$1" = --input ]; then cp "$2" "$HOME/body.json"; exit 0; fi
        shift
    done
fi
if [ "$1" = api ]; then echo 'gh: Not Found (HTTP 404)' >&2; exit 1; fi
exit 99
GH
    chmod +x "$P/bin/gh"
    PATH="$P/bin:$PATH" "$ROOT/scripts/appcast-ci.sh" commit --dir "$P/files" --tag "$tag" --repo o/r >"$P/log" 2>&1
    jq -r .content "$HOME/body.json" | tr -d '\n' | "$ossl" base64 -d -A >"$P/submitted.xml"
    cmp "$P/submitted.xml" "$P/files/appcast.xml"
    [ "$(jq -r .branch "$HOME/body.json")" = site ]
    [ -z "$(ls -A "$P/tmp")" ]
    ok "portable commit submits exactly the original feed bytes to site and cleans scratch files"
    rm "$HOME/gh.log" "$HOME/body.json"
    "$ossl" genpkey -algorithm ED25519 -out "$P/other.pem"
    "$ossl" pkey -in "$P/other.pem" -pubout -outform DER | tail -c 32 | base64 >"$P/pub.txt"
    cat >"$P/bin/gh" <<'GH'
#!/usr/bin/env bash
printf 'unexpected network call\n' >>"$HOME/gh.log"
exit 99
GH
    chmod +x "$P/bin/gh"
    for cmd in check commit; do
        rc=0
        PATH="$P/bin:$PATH" "$ROOT/scripts/appcast-ci.sh" "$cmd" --dir "$P/files" --tag "$tag" --repo o/r >"$P/log" 2>&1 || rc=$?
        [ "$rc" = 2 ] && grep -q 'does NOT verify' "$P/log" && [ ! -e "$HOME/gh.log" ] || { cat "$P/log"; echo "FAIL portable $cmd refusal" >&2; exit 1; }
        [ -z "$(ls -A "$P/tmp")" ] || { echo "FAIL portable $cmd refusal leaked scratch files" >&2; exit 1; }
        ok "portable $cmd refuses wrong-key bytes, cleans scratch files and never calls GitHub"
    done
)
portable_checks
portable_rc=$?
[ "$portable_rc" = 0 ] || exit 1

[ "$(uname -s)" = Darwin ] || skip "needs a Mac (hdiutil)"
SP="${TADPOLE_SPARKLE_BIN:-$ROOT/app/.build/artifacts/sparkle/Sparkle/bin}"
[ -x "$SP/generate_appcast" ] && [ -x "$SP/sign_update" ] || skip "Sparkle's tools are not in $SP (cd app && swift package resolve)"
OPENSSL="${OPENSSL:-openssl}"
case "$("$OPENSSL" version 2>/dev/null)" in "OpenSSL 3"*) ;; *) [ -x /opt/homebrew/opt/openssl@3/bin/openssl ] && OPENSSL=/opt/homebrew/opt/openssl@3/bin/openssl || skip "needs OpenSSL 3 (set OPENSSL=)" ;; esac
export OPENSSL
for t in jq ruby plutil hdiutil; do command -v "$t" >/dev/null 2>&1 || skip "needs $t"; done

SB="$(safe_tmp_dir release-appcast-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
export HOME="$SB/home"; mkdir -p "$HOME"          # a scratch HOME: nothing here may read the real keychain
TAG=v0.1.0-alpha.9; VER=0.1.0-alpha.9; DMG="Tadpole-$VER.dmg"

# A tree with the scripts under test, so the committed public key can be a throwaway one.
T="$SB/tree"; mkdir -p "$T/scripts"
cp "$ROOT/scripts/appcast-ci.sh" "$ROOT/scripts/lib-sparkle.sh" "$ROOT/scripts/lib-safe-tmp.sh" "$T/scripts/"
mkdir -p "$T/.github/workflows"; cp "$ROOT/.github/workflows/release.yml" "$T/.github/workflows/"

# A throwaway key (a 32-byte seed in base64, the format Sparkle reads) and its public half.
newkey() { # newkey <name>: writes <name>.key and <name>.pub
    head -c32 /dev/urandom | base64 >"$SB/$1.key"
    printf '%s' "302e020100300506032b657004220420$(base64 -D <"$SB/$1.key" | xxd -p -c 64)" | xxd -r -p >"$SB/$1.priv.der"
    "$OPENSSL" pkey -inform DER -in "$SB/$1.priv.der" -pubout -outform DER 2>/dev/null | tail -c 32 | base64 >"$SB/$1.pub"
}
newkey good; newkey other
GOODPUB="$(tr -d '\n' <"$SB/good.pub")"
printf '%s\n' "$GOODPUB" >"$T/scripts/sparkle-public-key.txt"

# The signing job's final folder: Tadpole.app (with the public key in its Info.plist) and the image holding it.
make_signed() { # make_signed <version> <folder>
    local v="$2" ver="$1"
    mkdir -p "$v/src/Tadpole.app/Contents/MacOS"
    cat >"$v/src/Tadpole.app/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>test.tadpole</string><key>CFBundleName</key><string>Tadpole</string><key>CFBundleExecutable</key><string>x</string><key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$ver</string><key>CFBundleVersion</key><string>4242</string><key>LSMinimumSystemVersion</key><string>14.0</string><key>SUPublicEDKey</key><string>$GOODPUB</string></dict></plist>
PL
    printf '#!/bin/sh\n' >"$v/src/Tadpole.app/Contents/MacOS/x"; chmod +x "$v/src/Tadpole.app/Contents/MacOS/x"
    hdiutil create -quiet -srcfolder "$v/src" -volname Tadpole -format UDZO "$v/Tadpole-$ver.dmg" || { echo "hdiutil failed" >&2; exit 2; }
    cp -R "$v/src/Tadpole.app" "$v/Tadpole.app"
    ( cd "$v" && shasum -a 256 "Tadpole-$ver.dmg" > SHA256SUMS )
}
SIGNED="$SB/runner/signed"; mkdir -p "$SB/runner/out"
make_signed "$VER" "$SIGNED"

# The sign job's Sparkle step, taken out of the workflow text and run as it is.
STEP="$SB/step.sh"
ruby -ryaml -e '
  wf = YAML.load_file(ARGV[0]); s = wf["jobs"]["sign"]["steps"].find { |x| x["id"] == "sparkle" } or abort("no sparkle step")
  File.write(ARGV[1], s["run"]) ' "$ROOT/.github/workflows/release.yml" "$STEP" || { bad "the Sparkle step is not in release.yml"; exit 1; }
run_step() { # run_step <key file or ""> <runner temp> [version tag signed-folder]: prints nothing the key could be in; leaves the files in <runner temp>/sparkle
    local keyfile="$1" rt="$2" key="" ver="${3:-$VER}" tag="${4:-$TAG}" src="${5:-$SIGNED}"
    [ -n "$keyfile" ] && key="$(cat "$keyfile")"
    mkdir -p "$rt"; rm -rf "$rt/signed"; cp -R "$src" "$rt/signed"; : >"$rt/gh_out"
    ( cd "$T" && env -i PATH="$PATH" HOME="$HOME" TADPOLE_SPARKLE_BIN="$SP" RUNNER_TEMP="$rt" GITHUB_OUTPUT="$rt/gh_out" \
        VERSION="$ver" GITHUB_REF_NAME="$tag" SPARKLE_ED25519_PRIVATE_KEY="$key" bash "$STEP" ) >"$rt/step.log" 2>&1
}

# --- the step ---------------------------------------------------------------------------------------------
R1="$SB/r1"
if run_step "$SB/good.key" "$R1" && grep -q '^made=true$' "$R1/gh_out" && [ -f "$R1/sparkle/appcast.xml" ] && [ -f "$R1/sparkle/$DMG.edsig" ] && [ -f "$R1/sparkle/dmg.sha256" ]; then
    ok "the Sparkle step signs the image and writes the signed appcast, the signature and the checksum"
else bad "the Sparkle step with a good key"; sed 's/^/     /' "$R1/step.log" >&2; fi
if grep -q -F "$(cat "$SB/good.key")" "$R1/step.log" "$R1/gh_out" 2>/dev/null || grep -rq -F "$(cat "$SB/good.key")" "$R1/sparkle" 2>/dev/null; then bad "the private key leaked into the log or the files"; else ok "the private key is in no log line and no output file"; fi

R2="$SB/r2"
if run_step "" "$R2" && grep -q '^made=false$' "$R2/gh_out" && grep -q 'NO update feed entry' "$R2/step.log" && [ ! -e "$R2/sparkle/appcast.xml" ]; then ok "without the secret the step warns, writes nothing and does not fail"
else bad "the step without the secret"; sed 's/^/     /' "$R2/step.log" >&2; fi

R3="$SB/r3"
if run_step "$SB/other.key" "$R3"; then bad "a key that is not the app's was accepted"; else
    if grep -q 'not the one committed' "$R3/step.log" && [ ! -e "$R3/sparkle/appcast.xml" ]; then ok "a key that is not the app's is refused and nothing is written"; else bad "wrong-key message"; sed 's/^/     /' "$R3/step.log" >&2; fi
fi

R4="$SB/r4"; printf '%s\n' "$(tr -d '\n' <"$SB/other.pub")" >"$T/scripts/sparkle-public-key.txt"
if run_step "$SB/good.key" "$R4"; then bad "an app whose public key is not the committed one was accepted"; else
    if grep -q 'not the public key committed' "$R4/step.log" && [ ! -e "$R4/sparkle/appcast.xml" ]; then ok "an app built with another public key than the committed one is refused before anything is signed"; else bad "app public key message"; sed 's/^/     /' "$R4/step.log" >&2; fi
fi
printf '%s\n' "$GOODPUB" >"$T/scripts/sparkle-public-key.txt"

# --- appcast-ci.sh check ----------------------------------------------------------------------------------
mkdir -p "$SB/pub"; cp "$R1/sparkle/"* "$SB/pub/"; cp "$SIGNED/$DMG" "$SIGNED/SHA256SUMS" "$SB/pub/"
check() { "$T/scripts/appcast-ci.sh" check --dir "$1" --tag "${2:-$TAG}"; }
expect() { # expect <name> <dir> <exit> <pattern> [tag]
    local out rc; out="$(check "$2" "${5:-$TAG}" 2>&1)"; rc=$?
    if [ "$rc" = "$3" ] && printf '%s' "$out" | grep -q -F -e "$4"; then ok "$1"; else bad "$1 (exit $rc, wanted $3)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
}
mut() { rm -rf "$SB/m"; cp -R "$SB/pub" "$SB/m"; }
expect "check passes on the published files" "$SB/pub" 0 "update signature verifies against the committed public key"
mut; printf 'x' >>"$SB/m/$DMG"; expect "a changed image is refused (not the checksum in SHA256SUMS)" "$SB/m" 2 "not the one in SHA256SUMS"
mut; sed -i.bak "s/^[0-9a-f]\{64\}/$(printf '0%.0s' $(seq 64))/" "$SB/m/dmg.sha256"; expect "an image other than the signed one is refused" "$SB/m" 2 "not the one the signing job signed"
mut; sed -i.bak 's#/v0.1.0-alpha.9/#/v0.1.0-alpha.8/#' "$SB/m/appcast.xml"; expect "an appcast pointing at another tag's image is refused" "$SB/m" 2 "points at"
mut; sed -i.bak 's/length="[0-9]*"/length="1"/' "$SB/m/appcast.xml"; expect "a wrong length is refused" "$SB/m" 2 "bytes"
mut; sed -i.bak 's/sparkle-signatures:/no-signatures:/' "$SB/m/appcast.xml"; expect "an unsigned feed is refused" "$SB/m" 2 "no feed signature"
mut; cp "$R1/sparkle/appcast.xml" "$SB/m/appcast.xml"; sed -i.bak 's#<item>#<item></item><item>#' "$SB/m/appcast.xml"; expect "two items are refused" "$SB/m" 2 "exactly this one release"
mut; sed -i.bak 's/sparkle:edSignature="[^"]*"/sparkle:edSignature="AAAA"/' "$SB/m/appcast.xml"; expect "a signature other than the signing job's is refused" "$SB/m" 2 "not the one the signing job wrote"
# a signature made by ANOTHER key, consistently written everywhere: only the public-key check can catch it
mut; sig2="$(cat "$SB/other.key" | "$SP/sign_update" --ed-key-file - -p "$SB/m/$DMG")"; old="$(tr -d '[:space:]' <"$SB/m/$DMG.edsig")"
sed -i.bak "s#$old#$sig2#" "$SB/m/appcast.xml"; printf '%s\n' "$sig2" >"$SB/m/$DMG.edsig"
expect "a signature from a key that is not the app's is refused" "$SB/m" 2 "does NOT verify against the public key"
mut; printf 'PLACEHOLDER\n' >"$T/scripts/sparkle-public-key.txt"; expect "the placeholder public key is refused" "$SB/m" 2 "placeholder"; printf '%s\n' "$GOODPUB" >"$T/scripts/sparkle-public-key.txt"
expect "a tag that is not a version is refused" "$SB/pub" 2 "not a version tag" "release-1"
# More tags that are NOT release tags: each must still be refused by the tag-shape check, before any file is read.
for bad_tag in v0.1.0-alpha.2-rc v0.1.0-alpha.2-rc1-x v0.1.0-alpha.2- v0.1.0-alpha.2-rcx 0.1.0-alpha.2-rc1 v0.1.0-alpha.2-rc1/../x 'v0.1.0-alpha.2-rc1 ' v0.1.0-alpha.2--rc1 v0.1-alpha.2-rc1; do
    expect "the tag '$bad_tag' is refused" "$SB/pub" 2 "not a version tag" "$bad_tag"
done

# --- the rehearsal tag (v<version>-rc<N>): passes `check` (the draft path), never reaches the live feed -----------------
# A real rehearsal of the sign job's Sparkle step on an image whose version is the rc version, so the appcast names it.
RCTAG=v0.1.0-alpha.9-rc1; RCVER=0.1.0-alpha.9-rc1; RCDMG="Tadpole-$RCVER.dmg"
RCSIGNED="$SB/runner/signed-rc"; make_signed "$RCVER" "$RCSIGNED"
R5="$SB/r5"
if run_step "$SB/good.key" "$R5" "$RCVER" "$RCTAG" "$RCSIGNED" && grep -q '^made=true$' "$R5/gh_out" && [ -f "$R5/sparkle/appcast.xml" ]; then
    ok "the Sparkle step signs a rehearsal (-rc) image and writes its appcast"
else bad "the Sparkle step on an rc tag"; sed 's/^/     /' "$R5/step.log" >&2; fi
mkdir -p "$SB/rcpub"; cp "$R5/sparkle/"* "$SB/rcpub/" 2>/dev/null; cp "$RCSIGNED/$RCDMG" "$RCSIGNED/SHA256SUMS" "$SB/rcpub/" 2>/dev/null
expect "check passes for the rehearsal tag $RCTAG (the draft path)" "$SB/rcpub" 0 "update signature verifies against the committed public key" "$RCTAG"
expect "check on the rehearsal files still needs the right tag (the real alpha tag does not match them)" "$SB/rcpub" 2 "is missing" "$TAG"
mkdir -p "$SB/rcbad"; cp "$SB/rcpub/"* "$SB/rcbad/"; printf 'x' >>"$SB/rcbad/$RCDMG"
expect "a changed rehearsal image is refused like any other" "$SB/rcbad" 2 "not the one in SHA256SUMS" "$RCTAG"

# --- appcast-ci.sh commit, with a fake gh -----------------------------------------------------------------
FAKE="$SB/fakebin"; mkdir -p "$FAKE"
cat >"$FAKE/gh" <<'GH'
#!/bin/bash
# fake gh: `gh api repos/R/contents/appcast.xml?ref=site` answers from $FAKE_SITE_JSON (or "Not Found"); a PUT records its body
echo "gh $*" >>"$FAKE_LOG"
if [ "$1" = api ] && [ "$2" = -X ] && [ "$3" = PUT ]; then
    while [ $# -gt 0 ]; do [ "$1" = --input ] && cp "$2" "$FAKE_BODY"; shift; done
    exit "${FAKE_PUT_RC:-0}"
fi
if [ "$1" = api ]; then
    if [ -n "${FAKE_SITE_JSON:-}" ] && [ -f "$FAKE_SITE_JSON" ]; then cat "$FAKE_SITE_JSON"; exit 0; fi
    echo "gh: Not Found (HTTP 404)" >&2; exit 1
fi
exit 1
GH
chmod +x "$FAKE/gh"
export FAKE_LOG="$SB/gh.log" FAKE_BODY="$SB/put.json"
commit() { rm -f "$FAKE_LOG" "$FAKE_BODY"; PATH="$FAKE:$PATH" "$T/scripts/appcast-ci.sh" commit --dir "$SB/pub" --tag "$TAG" --repo o/r "$@" 2>&1; }
site_json() { # site_json <appcast file or "">: a contents-API answer for it
    if [ -n "$1" ]; then jq -n --rawfile c <(base64 <"$1") '{sha: "abc123", content: $c}' >"$SB/site.json"; export FAKE_SITE_JSON="$SB/site.json"; else unset FAKE_SITE_JSON; fi
}
site_json ""; out="$(commit --dry-run)"; rc=$?
if [ "$rc" = 0 ] && ! [ -e "$FAKE_BODY" ] && printf '%s' "$out" | grep -q 'Nothing was committed'; then ok "dry run checks and commits nothing"; else bad "dry run"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
site_json ""; out="$(commit)"; rc=$?
if [ "$rc" = 1 ] || [ "$rc" = 0 ]; then :; fi
# no appcast yet on site: Not Found is treated as "new file" (no sha), and the body is exactly the signed file
if [ "$rc" = 0 ] && [ "$(jq -r '.branch' "$FAKE_BODY")" = site ] && [ "$(jq -r 'has("sha")' "$FAKE_BODY")" = false ] && [ "$(jq -r .content "$FAKE_BODY" | base64 -D | shasum -a 256 | cut -d' ' -f1)" = "$(shasum -a 256 <"$SB/pub/appcast.xml" | cut -d' ' -f1)" ]; then ok "commit: a new file on the site branch, byte for byte the signed appcast"; else bad "commit to an empty site"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
# an older feed on the site is replaced and its blob is named, so a change made meanwhile cannot be overwritten
printf '<rss><channel><item><sparkle:version>1</sparkle:version></item></channel></rss>' >"$SB/old.xml"; site_json "$SB/old.xml"; out="$(commit)"; rc=$?
if [ "$rc" = 0 ] && [ "$(jq -r .sha "$FAKE_BODY")" = abc123 ] && [ "$(jq -r .message "$FAKE_BODY")" = "appcast: Tadpole $TAG" ]; then ok "commit: replaces an older feed at the blob it read"; else bad "commit over an older feed"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
printf '<rss><channel><item><sparkle:version>999999</sparkle:version></item></channel></rss>' >"$SB/newer.xml"; site_json "$SB/newer.xml"; out="$(commit)"; rc=$?
if [ "$rc" = 2 ] && [ ! -e "$FAKE_BODY" ] && printf '%s' "$out" | grep -q 'older build'; then ok "commit: a feed older than the site's is refused"; else bad "older feed"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
site_json "$SB/pub/appcast.xml"; out="$(commit)"; rc=$?
if [ "$rc" = 0 ] && [ ! -e "$FAKE_BODY" ] && printf '%s' "$out" | grep -q 'nothing to commit'; then ok "commit: an identical feed is not committed again"; else bad "identical feed"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
# the scratch folder is removed after a SUCCESSFUL commit too, with no shell error from the exit trap (review finding on PR 619)
mkdir -p "$SB/tmpd"; site_json ""; out="$(TMPDIR="$SB/tmpd" commit)"; rc=$?
if [ "$rc" = 0 ] && [ -e "$FAKE_BODY" ] && ! printf '%s' "$out" | grep -q -i 'unbound' && [ -z "$(ls -A "$SB/tmpd")" ]; then ok "commit: a successful run leaves no scratch folder and no trap error"; else bad "scratch folder after a successful commit"; printf '%s\n' "$out" | sed 's/^/     /' >&2; ls -A "$SB/tmpd" >&2; fi
site_json ""; out="$(FAKE_PUT_RC=1 commit)"; rc=$?
if [ "$rc" = 1 ] && printf '%s' "$out" | grep -q 'refused the commit'; then ok "commit: GitHub refusing the commit is reported"; else bad "refused put"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
if grep -q -E 'main|--force|-f ' "$FAKE_LOG"; then bad "the commit touched main or forced something"; else ok "the commit names only the site branch and never forces"; fi
# --- a rehearsal tag never reaches the live appcast ------------------------------------------------------------------
rc_commit() { rm -f "$FAKE_LOG" "$FAKE_BODY"; PATH="$FAKE:$PATH" "$T/scripts/appcast-ci.sh" commit --dir "$SB/rcpub" --tag "$1" --repo o/r "${@:2}" 2>&1; }
for t in "$RCTAG" v0.1.0-rc1 v1.0.0-beta.2-rc12; do
    site_json ""; out="$(rc_commit "$t")"; rc=$?
    if [ "$rc" = 2 ] && [ ! -e "$FAKE_BODY" ] && [ ! -e "$FAKE_LOG" ] && printf '%s' "$out" | grep -q 'rehearsal' && printf '%s' "$out" | grep -q 'never goes into the live appcast'; then
        ok "commit: the rehearsal tag $t is refused, says so, and GitHub is not even asked"
    else bad "commit of the rehearsal tag $t (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
done
site_json ""; out="$(rc_commit "$RCTAG" --dry-run)"; rc=$?
if [ "$rc" = 2 ] && printf '%s' "$out" | grep -q 'rehearsal'; then ok "commit --dry-run refuses a rehearsal tag too"; else bad "dry run of a rehearsal tag (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
# the same rc files CAN be checked (so the refusal above is the rehearsal rule, not a failed check)
expect "the refused rehearsal files are valid: check passes on them" "$SB/rcpub" 0 "verifies against the committed public key" "$RCTAG"
# the real alpha tag is not taken for a rehearsal (its dry run still goes through)
site_json ""; out="$(commit --dry-run)"; rc=$?
if [ "$rc" = 0 ] && printf '%s' "$out" | grep -q 'Nothing was committed'; then ok "commit: a real alpha tag is not taken for a rehearsal"; else bad "real tag after the rehearsal rule"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

mut; printf 'x' >>"$SB/pub/$DMG"; site_json ""; out="$(commit)"; rc=$?
if [ "$rc" = 2 ] && [ ! -e "$FAKE_BODY" ]; then ok "commit: a failed check commits nothing"; else bad "commit after a failed check"; fi

[ "$FAILS" -eq 0 ] && { echo "all checks passed"; exit 0; }
echo "$FAILS check(s) failed" >&2
exit 1

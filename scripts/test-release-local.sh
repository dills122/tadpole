#!/usr/bin/env bash
# Checks for scripts/release-local.sh with fake `codesign`, `xcrun` (notarytool, stapler), `spctl`,
# `security`, `cargo` and `gh`: no certificate, no Apple account, no network, no GitHub. The test
# builds a throwaway Git repository holding a copy of the script, the real helper scripts it calls
# (set-version, notarize, make-dmg) and stubs for the three heavy ones (the app bundle, the
# release checks and the bill of materials, which have their own tests). HOME is a scratch folder.
# Needs macOS (hdiutil, ditto, plutil). Exits 1 on any mismatch.
#
#   scripts/test-release-local.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
SCRIPT="$ROOT/scripts/release-local.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir release-local-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT
ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
has() { if grep -qi -- "$2" "$3"; then ok "$1"; else bad "$1 (no '$2' in $3)"; sed 's/^/  | /' "$3" >&2; fi; }
hasnt() { if grep -q -- "$2" "$3"; then bad "$1 ('$2' is in $3)"; else ok "$1"; fi; }
if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS"; exit 0; fi
[ -f "$SCRIPT" ] || { bad "scripts/release-local.sh exists"; echo "$FAILS check(s) failed" >&2; exit 1; }

# --- fake tools ---------------------------------------------------------------------------------
FAKEBIN="$D/fakebin"; mkdir -p "$FAKEBIN"
export FAKE_LOG="$D/fake.log"
# A made-up secret that every fake tool can see and that must never appear in the script's output.
CANARY="CANARY-NOT-A-REAL-SECRET-7f3a9"
export APPLE_NOTARY_KEY_P8_BASE64="$CANARY-p8" APPLE_DEVELOPER_ID_CERT_PASSWORD="$CANARY-pw"
cat > "$FAKEBIN/security" <<'FAKE'
#!/bin/bash
echo "security $*" >> "$FAKE_LOG"
[ "$1" = find-identity ] && { cat "$FAKE_IDENTITIES"; exit 0; }
exit 0
FAKE
cat > "$FAKEBIN/codesign" <<'FAKE'
#!/bin/bash
echo "codesign $*" >> "$FAKE_LOG"
exit 0
FAKE
cat > "$FAKEBIN/spctl" <<'FAKE'
#!/bin/bash
echo "spctl $*" >> "$FAKE_LOG"
[ "${FAKE_SPCTL_FAIL:-0}" = 1 ] && { echo "rejected" >&2; exit 3; }
echo "accepted source=Notarized Developer ID" >&2
exit 0
FAKE
cat > "$FAKEBIN/xcrun" <<'FAKE'
#!/bin/bash
echo "xcrun $*" >> "$FAKE_LOG"
case "$1" in
    notarytool)
        case "$2" in
            history)
                if [ "${FAKE_HISTORY_FAIL:-0}" = 1 ]; then echo "Error: $FAKE_CANARY could not find the profile" >&2; exit 1; fi
                echo "Successfully received submission history. $FAKE_CANARY"; exit 0 ;;
            submit)
                [ -e "$3" ] || { echo "no such file $3" >&2; exit 1; }
                [ -z "${FAKE_EDIT_SOURCE:-}" ] || echo "// edited during the run" >> "$FAKE_EDIT_SOURCE"
                [ -z "${FAKE_EDIT_MANIFEST:-}" ] || echo "# edited during the run" >> "$FAKE_EDIT_MANIFEST"
                printf '{"id":"11111111-2222-3333-4444-555555555555","status":"%s"}\n' "${FAKE_STATUS:-Accepted}" ;;
            log) echo '{"issues":[{"message":"fake issue","path":"Tadpole.app/x"}]}' ;;
        esac ;;
    stapler) [ "${FAKE_STAPLE_FAIL:-0}" = 1 ] && exit 65; exit 0 ;;
esac
exit 0
FAKE
cat > "$FAKEBIN/cargo" <<'FAKE'
#!/bin/bash
echo "cargo $* [TADPOLE_BUILD_COMMIT=${TADPOLE_BUILD_COMMIT:-}]" >> "$FAKE_LOG"
mkdir -p target/release
for f in tadpole tadpoled git; do printf '#!/bin/sh\nexit 0\n' > "target/release/$f"; chmod 755 "target/release/$f"; done
exit 0
FAKE
cat > "$FAKEBIN/gh" <<'FAKE'
#!/bin/bash
echo "gh $*" >> "$FAKE_LOG"
if [ "$1" = release ] && [ "$2" = view ]; then [ "${FAKE_RELEASE_VIEW_FAIL:-0}" = 1 ] && exit 1; echo "${FAKE_RELEASE_DRAFT:-false}"; exit 0; fi
if [ "$1" = release ] && [ "$2" = download ]; then
    dir=""; pat=""; prev=""
    for a in "$@"; do case "$prev" in --dir) dir="$a" ;; --pattern) pat="$a" ;; esac; prev="$a"; done
    mkdir -p "$dir" && cp "${FAKE_DOWNLOAD_SRC:-/nonexistent}" "$dir/$pat" 2>/dev/null; exit $?
fi
if [ "$1" = api ]; then
    case "$*" in
        *compare*) [ "${FAKE_API_FAIL:-0}" = 1 ] && exit 1; echo "${FAKE_COMPARE_STATUS:-identical}" ;;
        *@tsv*) [ "${FAKE_API_FAIL:-0}" = 1 ] && exit 1; printf '%b\n' "${FAKE_MAC_ROWS:-rust\t1\tsuccess\nswift\t2\tsuccess\nmac\t3\tsuccess}" ;;
        *check-runs*) [ "${FAKE_API_FAIL:-0}" = 1 ] && exit 1; n="${FAKE_CHECK_COUNT:-1}"; i=0; while [ "$i" -lt "$n" ]; do echo "1000$i"; i=$((i + 1)); done ;;
    esac
fi
exit 0
FAKE
chmod 755 "$FAKEBIN"/*
export FAKE_CANARY="$CANARY"

# --- fake Sparkle tools and a made-up PUBLIC key (the real private key is never involved) ----------
# shellcheck source=lib-fake-sparkle.sh
. "$ROOT/scripts/lib-fake-sparkle.sh"
SPBIN="$D/sparkle-bin"; mkdir -p "$SPBIN"
export TADPOLE_SPARKLE_BIN="$SPBIN"
GOODKEY="$(fake_public_key)"
printf '# test key\n%s\n' "$GOODKEY" > "$D/key-good.txt"
printf '# placeholder only\n' > "$D/key-none.txt"
export TADPOLE_SPARKLE_KEY_FILE="$D/key-good.txt"
export FAKE_KEYCHAIN_PUB="$GOODKEY"
cat > "$SPBIN/generate_keys" <<'FAKE'
#!/bin/bash
echo "generate_keys $*" >> "$FAKE_LOG"
[ "$1" = "-p" ] && { printf '%s\n' "${FAKE_KEYCHAIN_PUB:-}"; exit 0; }
exit 0
FAKE
cat > "$SPBIN/generate_appcast" <<'FAKE'
#!/bin/bash
echo "generate_appcast $*" >> "$FAKE_LOG"
[ "${FAKE_APPCAST_FAIL:-0}" = 1 ] && { echo "keychain refused" >&2; exit 1; }
prefix=""; dir=""
while [ $# -gt 0 ]; do case "$1" in --download-url-prefix) prefix="$2"; shift 2 ;; -*) shift ;; *) dir="$1"; shift ;; esac; done
dmg="$(ls "$dir"/*.dmg | head -n 1)"; name="$(basename "$dmg")"
build="${FAKE_BUILD:-42}"
[ "${FAKE_NO_SIG:-0}" = 1 ] && sigattr="" || sigattr=' sparkle:edSignature="FAKESIGNATURE=="'
cat > "$dir/appcast.xml" <<XML
<?xml version="1.0" standalone="yes"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><title>Tadpole</title>
<item><title>test</title><sparkle:version>$build</sparkle:version><sparkle:shortVersionString>x</sparkle:shortVersionString>
<enclosure url="${FAKE_URL_OVERRIDE:-$prefix$name}"$sigattr length="1" type="application/octet-stream"/></item></channel></rss>
XML
# The real tool may sign the feed itself when the app requires a signed feed (its --help says so).
[ "${FAKE_APPCAST_SIGNS_FEED:-0}" = 1 ] && printf '<!-- sparkle-signatures:\nedSignature: FAKEFEEDSIG==\nlength: 1\n-->\n' >> "$dir/appcast.xml"
exit 0
FAKE
# Like Sparkle's sign_update: `--verify <image> <sig>` checks an image; `--verify <feed.xml>` checks the signature embedded
# in a feed; `<feed.xml>` alone signs the feed in place (with the key in the keychain; here, a made-up comment).
cat > "$SPBIN/sign_update" <<'FAKE'
#!/bin/bash
echo "sign_update $*" >> "$FAKE_LOG"
if [ "$1" = "--verify" ]; then
    case "$2" in
        *.xml) [ "${FAKE_FEED_VERIFY_FAIL:-0}" = 1 ] && exit 1; grep -q 'sparkle-signatures' "$2" || exit 1; exit 0 ;;
        *) [ "${FAKE_VERIFY_SIG_FAIL:-0}" = 1 ] && exit 1; exit 0 ;;
    esac
fi
case "$1" in
    *.xml) [ "${FAKE_FEED_SIGN_FAIL:-0}" = 1 ] && { echo "keychain refused" >&2; exit 1; }
           printf '<!-- sparkle-signatures:\nedSignature: FAKEFEEDSIG==\nlength: 1\n-->\n' >> "$1"; exit 0 ;;
esac
exit 0
FAKE
chmod 755 "$SPBIN"/*

two_ids() { cat > "$D/ids-two.txt" <<'IDS'
  1) 1111111111111111111111111111111111111111 "Developer ID Application: Test One (AAAAAAAAAA)"
  2) 2222222222222222222222222222222222222222 "Developer ID Application: Test Two (BBBBBBBBBB)"
     2 valid identities found
IDS
}
cat > "$D/ids-one.txt" <<'IDS'
  1) 3333333333333333333333333333333333333333 "Apple Development: Someone (CCCCCCCCCC)"
  2) 1111111111111111111111111111111111111111 "Developer ID Application: Test One (AAAAAAAAAA)"
     2 valid identities found
IDS
cat > "$D/ids-none.txt" <<'IDS'
  1) 3333333333333333333333333333333333333333 "Apple Development: Someone (CCCCCCCCCC)"
     1 valid identities found
IDS
two_ids
echo "     0 valid identities found" > "$D/ids-empty.txt"
# One name, two certificates (a renewal made before the old one expired).
cat > "$D/ids-same.txt" <<'IDS'
  1) 1111111111111111111111111111111111111111 "Developer ID Application: Test One (AAAAAAAAAA)"
  2) 4444444444444444444444444444444444444444 "Developer ID Application: Test One (AAAAAAAAAA)"
     2 valid identities found
IDS

# --- a throwaway repository ---------------------------------------------------------------------
REPO="$D/repo"
mkdir -p "$REPO/scripts" "$REPO/crates/core"
G() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$REPO" -c user.name=t -c user.email=t@example.invalid "$@"; }
G init -q -b main
G config user.name "Test Owner"; G config user.email "owner@example.invalid"   # the throwaway repo only
printf '[workspace.package]\nversion = "0.0.0"\n' > "$REPO/Cargo.toml"
printf '[package]\nname = "tadpole-core"\nversion.workspace = true\n' > "$REPO/crates/core/Cargo.toml"
printf '[[package]]\nname = "tadpole-core"\nversion = "0.0.0"\n' > "$REPO/Cargo.lock"
echo "// original" > "$REPO/crates/core/lib.rs"
printf 'dist/\ntarget/\n' > "$REPO/.gitignore"
for f in release-local.sh lib-safe-tmp.sh lib-sparkle.sh publish-appcast.sh set-version.sh notarize.sh make-dmg.sh ci-mac-gate.sh; do cp "$ROOT/scripts/$f" "$REPO/scripts/$f"; done
cat > "$REPO/scripts/make-app-bundle.sh" <<'STUB'
#!/usr/bin/env bash
# test stub: records its arguments and makes a Tadpole.app the real make-dmg.sh accepts
echo "make-app-bundle $*" >> "$FAKE_LOG"
OUT=""; VER=""
while [ $# -gt 0 ]; do case "$1" in --out) OUT="$2"; shift 2 ;; --version) VER="$2"; shift 2 ;; *) shift ;; esac; done
mkdir -p "$OUT/Tadpole.app/Contents"
cat > "$OUT/Tadpole.app/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.dills122.tadpole</string>
<key>CFBundleShortVersionString</key><string>$VER</string><key>CFBundleVersion</key><string>42</string></dict></plist>
PL
STUB
cat > "$REPO/scripts/verify-release.sh" <<'STUB'
#!/usr/bin/env bash
echo "verify-release $*" >> "$FAKE_LOG"
[ "${FAKE_VERIFY_FAIL:-0}" = 1 ] && { echo "FAIL  signature: fake"; exit 1; }
echo "PASS  checksum: fake"; exit 0
STUB
cat > "$REPO/scripts/make-sbom.sh" <<'STUB'
#!/usr/bin/env bash
echo "make-sbom $*" >> "$FAKE_LOG"
OUT="$1"; VER=""; shift
while [ $# -gt 0 ]; do case "$1" in --version) VER="$2"; shift 2 ;; *) shift ;; esac; done
mkdir -p "$OUT"; echo '{"bomFormat":"CycloneDX"}' > "$OUT/tadpole-$VER.sbom.cdx.json"
STUB
chmod 755 "$REPO"/scripts/*.sh
G add -A && G commit -q -m "fixture"
G tag v0.1.0-alpha.1

# A bare "origin" that holds the tag, so --publish-draft can confirm the tag is on GitHub.
env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git init -q --bare "$D/origin.git"
G remote add origin "$D/origin.git"
G push -q origin main v0.1.0-alpha.1 2>/dev/null

HOME_D="$D/home"; mkdir -p "$HOME_D"
export FAKE_IDENTITIES="$D/ids-one.txt"
# Run the script in the fixture repo with the fake tools first on PATH and a scratch HOME. XENV holds
# extra environment assignments for one call (they come last, so they can replace PATH).
XENV=()
rel() { (cd "$REPO" && env HOME="$HOME_D" PATH="$FAKEBIN:$PATH" ${XENV[@]+"${XENV[@]}"} "$REPO/scripts/release-local.sh" "$@" >"$D/out.log" 2>&1); }
reset_repo() { G checkout -q -f main 2>/dev/null; G reset -q --hard v0.1.0-alpha.1; G clean -q -fdx; rm -rf "$REPO/dist"; : > "$FAKE_LOG"; XENV=(); }
# refuses <description> <expected text> [NAME=value ...] -- [script arguments]: exit 2, and nothing
# was built, signed, uploaded or made.
refuses() {
    local d="$1" want="$2"; shift 2
    XENV=()
    while [ $# -gt 0 ] && [ "$1" != "--" ]; do XENV+=("$1"); shift; done
    [ $# -eq 0 ] || shift
    : > "$FAKE_LOG"; rel "$@"; local rc=$?
    XENV=()
    if [ "$rc" = 2 ] && grep -qi -- "$want" "$D/out.log"; then ok "$d"; else bad "$d (exit $rc, wanted 2 and '$want')"; sed 's/^/  | /' "$D/out.log" >&2; fi
    eq "  ...and it built, signed and sent nothing" "$(grep -c '^cargo \|^codesign .*--sign\|notarytool submit\|^make-app-bundle\|^gh release' "$FAKE_LOG")" "0"
    [ ! -e "$REPO/dist" ] && ok "  ...and made no dist folder" || bad "  ...and made no dist folder"
}

# --- 1. refusals (exit 2, plain words, nothing touched) ------------------------------------------
reset_repo
refuses "several Developer ID identities are refused" "pass --identity" FAKE_IDENTITIES="$D/ids-two.txt" --
has "  ...and both names are listed" "Test Two (BBBBBBBBBB)" "$D/out.log"
has "  ...and the first is listed too" "Test One (AAAAAAAAAA)" "$D/out.log"
refuses "two certificates with the SAME name are refused (codesign would call the name ambiguous)" "pass --identity" FAKE_IDENTITIES="$D/ids-same.txt" --
has "  ...and both hashes are shown, so one can be chosen" "4444444444444444444444444444444444444444" "$D/out.log"
refuses "the shared name given to --identity is refused too" "more than one" FAKE_IDENTITIES="$D/ids-same.txt" -- --identity "Developer ID Application: Test One (AAAAAAAAAA)"
refuses "no Developer ID identity is refused" "Developer ID Application" FAKE_IDENTITIES="$D/ids-none.txt" --
refuses "no identity at all is refused" "Developer ID Application" FAKE_IDENTITIES="$D/ids-empty.txt" --
refuses "an --identity that is not in the keychain is refused" "not one of" -- --identity "Developer ID Application: Nobody (ZZZZZZZZZZ)"
refuses "an --identity that is not a Developer ID Application is refused" "not one of" -- --identity "Apple Development: Someone (CCCCCCCCCC)"
refuses "no keychain profile is refused" "store-credentials" FAKE_HISTORY_FAIL=1 --
hasnt "  ...and Apple's raw answer is not echoed" "$CANARY" "$D/out.log"
# The update key (docs/design/updates.md): refused in plain words, before anything is built.
refuses "no update key committed yet (only the placeholder) is refused" "sparkle-keygen.sh" TADPOLE_SPARKLE_KEY_FILE="$D/key-none.txt" --
refuses "Sparkle's tools missing is refused, with how to fetch them" "swift package resolve" TADPOLE_SPARKLE_BIN="$D/no-such-bin" --
refuses "the update key missing from the keychain is refused" "not in your login keychain" FAKE_KEYCHAIN_PUB= --
refuses "a keychain key that is not the committed public key is refused" "different key" FAKE_KEYCHAIN_PUB="$(printf 'another-test-public-key-32-bytes!' | base64)" --
hasnt "  ...and the refusal never shows a private key or asks to export one" "generate_keys[\"']* -x\|private key:" "$D/out.log"
echo changed >> "$REPO/Cargo.toml"
refuses "a dirty checkout is refused" "uncommitted" --
G checkout -q -- Cargo.toml
refuses "a shim folder on PATH is refused" ".tadpole" PATH="$HOME_D/.tadpole/shims:$FAKEBIN:$PATH" --
refuses "too little free space is refused" "free space" TADPOLE_RELEASE_MIN_FREE_MB=999999999 --
refuses "an unknown option is refused" "unknown" -- --publish
refuses "--tag naming a tag that is not this commit is refused" "not this commit" -- --tag v9.9.9
# A commit past the tag, detached: neither a tag nor main.
G commit -q --allow-empty -m "later work"; G checkout -q --detach
refuses "a detached commit that is not a tag is refused" "not on a tag" --
reset_repo

# --- 2. --dry-run changes nothing ---------------------------------------------------------------
BEFORE="$(G status --porcelain; G rev-parse HEAD; cat "$REPO/Cargo.toml" "$REPO/Cargo.lock")"
: > "$FAKE_LOG"
if rel --dry-run; then ok "--dry-run exits 0 when everything is in place"; else bad "--dry-run exits 0 when everything is in place"; sed 's/^/  | /' "$D/out.log" >&2; fi
has "  ...and it prints the version" "0.1.0-alpha.1" "$D/out.log"
has "  ...and it names the identity it would use" "Test One (AAAAAAAAAA)" "$D/out.log"
has "  ...and it says nothing was done" "nothing was" "$D/out.log"
eq "  ...and the tree and version files are unchanged" "$(G status --porcelain; G rev-parse HEAD; cat "$REPO/Cargo.toml" "$REPO/Cargo.lock")" "$BEFORE"
eq "  ...and no dist folder was made" "$([ -e "$REPO/dist" ] && echo yes || echo no)" "no"
eq "  ...and nothing was built, signed or uploaded" "$(grep -c '^cargo \|^codesign\|notarytool submit\|^make-\|^gh \|stapler' "$FAKE_LOG")" "0"
if rel --dry-run --publish-draft; then ok "--dry-run with --publish-draft exits 0"; else bad "--dry-run with --publish-draft exits 0"; fi
has "  ...and it says a draft would be made" "draft" "$D/out.log"
eq "  ...and gh was not asked to create anything" "$(grep -c '^gh release' "$FAKE_LOG")" "0"
FAKE_HISTORY_FAIL=1 rel --dry-run; rc=$?
eq "--dry-run still reports a missing profile (exit 2)" "$rc" "2"

# --- 3. a full run on a tag ----------------------------------------------------------------------
reset_repo
if rel; then ok "a full run on a tag exits 0"; else bad "a full run on a tag exits 0"; sed 's/^/  | /' "$D/out.log" >&2; fi
DIST="$REPO/dist"
for f in Tadpole-0.1.0-alpha.1.dmg SHA256SUMS tadpole-0.1.0-alpha.1.sbom.cdx.json; do
    [ -f "$DIST/$f" ] && ok "dist has $f" || bad "dist has $f"
done
[ -d "$DIST/Tadpole.app" ] && ok "dist has the stapled Tadpole.app" || bad "dist has the stapled Tadpole.app"
eq "SHA256SUMS checks out" "$(cd "$DIST" && shasum -a 256 -c SHA256SUMS >/dev/null 2>&1 && echo ok || echo no)" "ok"
eq "SHA256SUMS lists the image and the bill of materials" "$(wc -l < "$DIST/SHA256SUMS" | tr -d ' ')" "2"
has "the programs were built with the build commit" "TADPOLE_BUILD_COMMIT=$(G rev-parse HEAD)" "$FAKE_LOG"
has "the build was release, locked, the three programs" "cargo build --release --locked -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim" "$FAKE_LOG"
has "the bundle was signed with the chosen identity, from the tag's version" "make-app-bundle .*--version 0.1.0-alpha.1 .*--identity Developer ID Application: Test One (AAAAAAAAAA)" "$FAKE_LOG"
has "the bundle carries the programs" "make-app-bundle .*--helpers .*target/release" "$FAKE_LOG"
has "the image was signed with the identity, hardened timestamp" "codesign --force --timestamp --sign Developer ID Application: Test One (AAAAAAAAAA)" "$FAKE_LOG"
eq "two notarizations, both with the keychain profile" "$(grep -c 'notarytool submit .*--keychain-profile tadpole-notary' "$FAKE_LOG")" "2"
eq "both were stapled" "$(grep -c 'stapler staple' "$FAKE_LOG")" "2"
eq "the profile was checked before the build" "$([ "$(grep -n 'notarytool history' "$FAKE_LOG" | head -1 | cut -d: -f1)" -lt "$(grep -n '^cargo ' "$FAKE_LOG" | head -1 | cut -d: -f1)" ] && echo yes || echo no)" "yes"
has "Gatekeeper was asked about the app" "spctl .*Tadpole.app" "$FAKE_LOG"
has "Gatekeeper was asked about the image" "spctl .*Tadpole-0.1.0-alpha.1.dmg" "$FAKE_LOG"
has "the release checks ran on the image" "verify-release .*Tadpole-0.1.0-alpha.1.dmg" "$FAKE_LOG"
eq "gh was not used" "$(grep -c '^gh ' "$FAKE_LOG")" "0"
has "the summary names the image" "Tadpole-0.1.0-alpha.1.dmg" "$D/out.log"
has "the summary says nothing was published" "nothing was published" "$D/out.log"
eq "the version edit was undone: the tree is clean" "$(G status --porcelain)" ""
eq "and the manifest is back to its development version" "$(grep '^version' "$REPO/Cargo.toml")" 'version = "0.0.0"'
hasnt "no secret from the environment is in the output" "$CANARY" "$D/out.log"
hasnt "and none is in anything the script wrote" "$CANARY" "$DIST/SHA256SUMS"
eq "and none is in any file under dist" "$(grep -rl "$CANARY" "$DIST" 2>/dev/null | wc -l | tr -d ' ')" "0"

# --- 3b. the appcast: signed last, checked, never pushed by this step ---------------------------------
reset_repo
rel; rc=$?
eq "the full run (tag) exits 0 with the update steps" "$rc" "0"
[ -f "$REPO/dist/appcast.xml" ] && ok "dist has appcast.xml" || bad "dist has appcast.xml"
[ ! -e "$REPO/dist/appcast-work" ] && ok "  ...and the work folder is gone" || bad "  ...and the work folder is gone"
has "generate_appcast was given the release's download address" "generate_appcast --download-url-prefix https://github.com/dills122/tadpole/releases/download/v0.1.0-alpha.1/ " "$FAKE_LOG"
has "the signature was checked again with sign_update --verify on the finished image" "sign_update --verify .*Tadpole-0.1.0-alpha.1.dmg FAKESIGNATURE==" "$FAKE_LOG"
eq "the update signing is the LAST thing done to the image: after stapling and verify-release" "$(awk '/stapler staple/ {s=NR} /^verify-release/ {v=NR} /^generate_appcast/ {g=NR} END {print (g > s && g > v) ? "yes" : "no"}' "$FAKE_LOG")" "yes"
eq "the keychain was asked only for the PUBLIC key (generate_keys -p)" "$(grep '^generate_keys' "$FAKE_LOG" | grep -vc -- ' -p$')" "0"
eq "the appcast step did not push anything" "$(grep -c '^git push\|^gh release' "$FAKE_LOG")" "0"
has "the summary says the appcast is not on the site yet and names the next command" "release-local.sh --publish-appcast" "$D/out.log"
# #548: the app requires a signed feed (SURequireSignedFeed), so the feed itself is signed with the same key and checked.
has "the feed was signed in place with sign_update" "^sign_update .*dist/appcast.xml$" "$FAKE_LOG"
has "  ...and its embedded signature was checked with sign_update --verify" "^sign_update --verify .*dist/appcast.xml$" "$FAKE_LOG"
grep -q 'sparkle-signatures' "$REPO/dist/appcast.xml" && ok "  ...and the appcast in dist carries the feed signature" || bad "  ...and the appcast in dist carries the feed signature"
eq "  ...and the feed is signed after the entry checks and checked last" "$(awk '/^sign_update --verify .*\.dmg / {d=NR} /^sign_update [^-].*appcast.xml$/ {s=NR} /^sign_update --verify .*appcast.xml$/ {v=NR} END {print (s > d && v > s) ? "yes" : "no"}' "$FAKE_LOG")" "yes"
reset_repo
XENV=(FAKE_APPCAST_SIGNS_FEED=1); rel; rc=$?; XENV=()
eq "a feed generate_appcast already signed passes (exit 0)" "$rc" "0"
eq "  ...and is not signed a second time" "$(grep -c '^sign_update [^-].*appcast.xml$' "$FAKE_LOG")" "0"
has "  ...and is still checked" "^sign_update --verify .*dist/appcast.xml$" "$FAKE_LOG"
reset_repo
XENV=(FAKE_FEED_VERIFY_FAIL=1); rel; rc=$?; XENV=()
eq "a feed whose signature does not verify fails with exit 1" "$rc" "1"
has "  ...and says so in plain words" "feed signature" "$D/out.log"
[ ! -e "$REPO/dist/appcast.xml" ] && ok "  ...and leaves no appcast to publish" || bad "  ...and leaves no appcast to publish"
reset_repo
XENV=(FAKE_FEED_SIGN_FAIL=1); rel; rc=$?; XENV=()
eq "a feed the keychain will not sign fails with exit 1" "$rc" "1"
[ ! -e "$REPO/dist/appcast.xml" ] && ok "  ...and leaves no appcast to publish" || bad "  ...and leaves no appcast to publish"
has "the plan counts nine steps on a tag" "\[9/9\] Signing the disk image for updates" "$D/out.log"
reset_repo
FAKE_APPCAST_FAIL=1 rel; rc=$?
eq "a failed generate_appcast fails with exit 1" "$rc" "1"
has "  ...and says the keychain may need Allow" "Allow" "$D/out.log"
[ ! -e "$REPO/dist/appcast.xml" ] && ok "  ...and leaves no appcast behind" || bad "  ...and leaves no appcast behind"
reset_repo
FAKE_NO_SIG=1 rel; rc=$?
eq "an appcast with no signature fails with exit 1" "$rc" "1"
reset_repo
FAKE_VERIFY_SIG_FAIL=1 rel; rc=$?
eq "a signature that does not verify fails with exit 1" "$rc" "1"
has "  ...and says not to publish the appcast" "not publish the appcast" "$D/out.log"
reset_repo
FAKE_URL_OVERRIDE="https://example.invalid/Tadpole-0.1.0-alpha.1.dmg" rel; rc=$?
eq "an appcast that points at another address fails with exit 1" "$rc" "1"
reset_repo
FAKE_BUILD=99 rel; rc=$?
eq "an appcast whose build number is not the app's fails with exit 1" "$rc" "1"
reset_repo
if rel --dry-run; then ok "--dry-run lists the appcast step"; else bad "--dry-run lists the appcast step"; fi
has "  ...and says it signs for updates" "sign the finished image for updates" "$D/out.log"
has "  ...and that it signs the feed" "sign the feed" "$D/out.log"
has "  ...and names the later --publish-appcast step without --publish-draft" "release-local.sh --publish-appcast" "$D/out.log"
reset_repo
rel --dry-run --publish-draft >/dev/null 2>&1
has "--dry-run --publish-draft names the later --publish-appcast step too (#549 F11)" "release-local.sh --publish-appcast" "$D/out.log"
eq "  ...and signed nothing" "$(grep -c '^generate_appcast\|^sign_update' "$FAKE_LOG")" "0"

# --- 3c. --publish-appcast: no rebuild; the files of the last run go to the site branch, never main ---------
# State: dist/ from a full tagged run, and a published release whose image is the very file that was signed.
reset_repo
rel >/dev/null 2>&1
DMGF="$REPO/dist/Tadpole-0.1.0-alpha.1.dmg"
LOCAL_BEFORE="$(G status --porcelain; G rev-parse HEAD)"
MAIN_BEFORE="$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git --git-dir="$D/origin.git" rev-parse refs/heads/main)"
: > "$FAKE_LOG"
XENV=(FAKE_DOWNLOAD_SRC="$DMGF"); rel --publish-appcast --dry-run; rc=$?; XENV=()
eq "--publish-appcast --dry-run passes the checks and pushes nothing" "$rc" "0"
eq "  ...no site branch exists yet" "$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git --git-dir="$D/origin.git" branch --list site | wc -l | tr -d ' ')" "0"
: > "$FAKE_LOG"
XENV=(FAKE_DOWNLOAD_SRC="$DMGF"); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 0 ]; then ok "--publish-appcast exits 0 when the release is public and its image is the signed one"; else bad "--publish-appcast exits 0 (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
OG() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git --git-dir="$D/origin.git" "$@"; }
eq "the site branch now exists on origin" "$(OG branch --list site | wc -l | tr -d ' ')" "1"
eq "  ...and holds exactly appcast.xml" "$(OG ls-tree --name-only site | tr '\n' ' ')" "appcast.xml "
eq "  ...and it is the appcast that was made" "$(OG show site:appcast.xml | shasum -a 256 | awk '{print $1}')" "$(shasum -a 256 "$REPO/dist/appcast.xml" | awk '{print $1}')"
eq "main on origin did not move" "$(OG rev-parse refs/heads/main)" "$MAIN_BEFORE"
eq "no build, no signing and no notarization ran" "$(grep -c '^cargo \|^generate_appcast\|notarytool submit\|^make-' "$FAKE_LOG")" "0"
eq "the local checkout's branch and files did not change" "$(G status --porcelain; G rev-parse HEAD)" "$LOCAL_BEFORE"
# A second push of the same appcast has nothing to add.
XENV=(FAKE_DOWNLOAD_SRC="$DMGF"); rel --publish-appcast; rc=$?; XENV=()
eq "publishing the same appcast again is harmless (exit 0)" "$rc" "0"
eq "  ...and adds no commit" "$(OG rev-list --count site)" "1"
# Refusals: nothing is pushed.
OG update-ref -d refs/heads/site
XENV=(FAKE_DOWNLOAD_SRC="$DMGF" FAKE_RELEASE_DRAFT=true); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "still a draft" "$D/out.log" && [ "$(OG branch --list site | wc -l | tr -d ' ')" = 0 ]; then ok "a release that is still a draft is refused, nothing pushed"; else bad "a draft release is refused (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
echo "not the signed image" > "$D/other.dmg"
XENV=(FAKE_DOWNLOAD_SRC="$D/other.dmg"); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "NOT the one that was signed" "$D/out.log" && [ "$(OG branch --list site | wc -l | tr -d ' ')" = 0 ]; then ok "a different image on GitHub is refused, nothing pushed"; else bad "a different image on GitHub is refused (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
XENV=(FAKE_RELEASE_VIEW_FAIL=1); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "could not ask GitHub" "$D/out.log"; then ok "a release GitHub cannot show is refused"; else bad "a release GitHub cannot show is refused (exit $rc)"; fi
# #549 F10: run on its own, publish-appcast checks both signatures itself, not only that one is present.
: > "$FAKE_LOG"
XENV=(FAKE_DOWNLOAD_SRC="$DMGF" FAKE_VERIFY_SIG_FAIL=1); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "does not verify" "$D/out.log" && [ "$(OG branch --list site | wc -l | tr -d ' ')" = 0 ]; then ok "an image signature that does not verify is refused, nothing pushed"; else bad "an image signature that does not verify is refused (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
has "  ...it was checked with sign_update --verify on the image" "^sign_update --verify .*Tadpole-0.1.0-alpha.1.dmg FAKESIGNATURE==" "$FAKE_LOG"
XENV=(FAKE_DOWNLOAD_SRC="$DMGF" FAKE_FEED_VERIFY_FAIL=1); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "feed signature" "$D/out.log" && [ "$(OG branch --list site | wc -l | tr -d ' ')" = 0 ]; then ok "a feed whose signature does not verify is refused, nothing pushed"; else bad "a feed whose signature does not verify is refused (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
# The feed on the site must never go back to an older build.
OLDW="$D/site-newer"; rm -rf "$OLDW"; mkdir -p "$OLDW"
OGW() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$OLDW" -c user.name=t -c user.email=t@example.invalid "$@"; }
OGW init -q -b site; sed 's|<sparkle:version>[0-9]*</sparkle:version>|<sparkle:version>99</sparkle:version>|' "$REPO/dist/appcast.xml" > "$OLDW/appcast.xml"
OGW add appcast.xml; OGW commit -q -m newer; OG update-ref -d refs/heads/site 2>/dev/null; OGW push -q "$D/origin.git" site:refs/heads/site
XENV=(FAKE_DOWNLOAD_SRC="$DMGF"); rel --publish-appcast; rc=$?; XENV=()
if [ "$rc" = 2 ] && grep -q "older" "$D/out.log" && [ "$(OG rev-list --count site)" = 1 ]; then ok "an appcast older than the one on the site is refused, nothing pushed"; else bad "an older appcast is refused (exit $rc)"; sed 's/^/  | /' "$D/out.log" >&2; fi
OG update-ref -d refs/heads/site
rm -rf "$REPO/dist"
rel --publish-appcast; rc=$?
if [ "$rc" = 2 ] && grep -q "no .*appcast.xml\|There is no" "$D/out.log"; then ok "no appcast from an earlier run is refused in plain words"; else bad "no appcast is refused (exit $rc)"; fi
reset_repo

# A hash settles a shared name, and the hash (not the name) is what codesign is given.
reset_repo
XENV=(FAKE_IDENTITIES="$D/ids-same.txt")
rel --identity 4444444444444444444444444444444444444444; rc=$?; XENV=()
eq "a hash chooses between two certificates with one name" "$rc" "0"
has "  ...and the hash is what signs" "--identity 4444444444444444444444444444444444444444" "$FAKE_LOG"
has "  ...and the image is signed with the hash too" "codesign --force --timestamp --sign 4444444444444444444444444444444444444444" "$FAKE_LOG"

# The identity named by the environment settles a choice between several.
reset_repo
XENV=(FAKE_IDENTITIES="$D/ids-two.txt" TADPOLE_SIGN_IDENTITY="Developer ID Application: Test Two (BBBBBBBBBB)")
rel; rc=$?; XENV=()
eq "an identity from TADPOLE_SIGN_IDENTITY resolves several" "$rc" "0"
has "  ...and that identity signed" "--identity Developer ID Application: Test Two (BBBBBBBBBB)" "$FAKE_LOG"

# Edits the owner saves while the run waits for Apple are never discarded by the clean-up.
reset_repo
XENV=(FAKE_EDIT_SOURCE="$REPO/crates/core/lib.rs")
rel; rc=$?; XENV=()
eq "a run during which a source file is edited still succeeds" "$rc" "0"
eq "  ...and those edits (one per notarization) are still there afterwards" "$(grep -c 'edited during the run' "$REPO/crates/core/lib.rs")" "2"
eq "  ...and the version files are back to the committed text" "$(G diff --name-only | tr '\n' ' ')" "crates/core/lib.rs "
reset_repo
XENV=(FAKE_EDIT_MANIFEST="$REPO/Cargo.toml")
rel; rc=$?; XENV=()
eq "a run during which a version file is edited by hand still succeeds" "$rc" "0"
eq "  ...and that file is left as the owner has it, not overwritten" "$(grep -c 'edited during the run' "$REPO/Cargo.toml")" "2"
has "  ...and the output says it was left alone" "left alone" "$D/out.log"
reset_repo

# --- 4. failures stop early and say what to do --------------------------------------------------
reset_repo
FAKE_STATUS=Invalid rel; rc=$?
eq "an Invalid notarization fails with exit 1" "$rc" "1"
has "  ...and it points at the help for a failed notarization" "If notarization fails" "$D/out.log"
[ ! -e "$REPO/dist/SHA256SUMS" ] && ok "  ...and no SHA256SUMS is written" || bad "  ...and no SHA256SUMS is written"
eq "  ...and the version edit is undone" "$(G status --porcelain)" ""
eq "  ...and the image was never uploaded after the app was rejected" "$(grep -c 'notarytool submit' "$FAKE_LOG")" "1"
reset_repo
FAKE_VERIFY_FAIL=1 rel; rc=$?
eq "a failed release check fails with exit 1" "$rc" "1"
has "  ...and it says not to publish" "do not publish" "$D/out.log"
reset_repo
FAKE_SPCTL_FAIL=1 rel; rc=$?
eq "Gatekeeper rejecting the app fails with exit 1" "$rc" "1"
reset_repo
FAKE_STAPLE_FAIL=1 rel; rc=$?
eq "a stapling failure fails with exit 1" "$rc" "1"

# --- 5. --publish-draft ---------------------------------------------------------------------------
reset_repo
if rel --publish-draft; then ok "--publish-draft on a tag exits 0"; else bad "--publish-draft on a tag exits 0"; sed 's/^/  | /' "$D/out.log" >&2; fi
GH="$(grep '^gh release create' "$FAKE_LOG")"
eq "exactly one release was created" "$(printf '%s\n' "$GH" | grep -c .)" "1"
case "$GH" in *" v0.1.0-alpha.1 "*) ok "  ...for the tag v0.1.0-alpha.1" ;; *) bad "  ...for the tag v0.1.0-alpha.1: $GH" ;; esac
case "$GH" in *" --draft"*) ok "  ...as a draft" ;; *) bad "  ...as a draft: $GH" ;; esac
case "$GH" in *" --prerelease"*) ok "  ...as a pre-release" ;; *) bad "  ...as a pre-release: $GH" ;; esac
case "$GH" in *" --verify-tag"*) ok "  ...without making a tag" ;; *) bad "  ...without making a tag: $GH" ;; esac
case "$GH" in *Tadpole-0.1.0-alpha.1.dmg*SHA256SUMS*sbom*|*Tadpole-0.1.0-alpha.1.dmg*sbom*SHA256SUMS*) ok "  ...with the image, the checksums and the bill of materials" ;; *) bad "  ...with the files: $GH" ;; esac
case "$GH" in *unsigned*) bad "  ...and no unsigned file: $GH" ;; *) ok "  ...and no unsigned file" ;; esac
has "the summary says to look at the draft and publish by hand" "publish" "$D/out.log"
# The tag on GitHub must be the commit that was built, and must be there at all.
reset_repo
G tag v0.1.0-alpha.2
refuses "--publish-draft with a tag that is not on GitHub is refused" "not on GitHub" -- --tag v0.1.0-alpha.2 --publish-draft
G tag -d v0.1.0-alpha.2 >/dev/null
reset_repo
G commit -q --allow-empty -m "the commit GitHub's tag does not point at"; G tag v0.1.0-alpha.3
G push -q origin v0.1.0-alpha.3 2>/dev/null
G tag -f v0.1.0-alpha.3 HEAD~1 >/dev/null 2>&1
G checkout -q --detach v0.1.0-alpha.3
refuses "--publish-draft with a GitHub tag on another commit is refused" "different commit" -- --tag v0.1.0-alpha.3 --publish-draft
G checkout -q main; G tag -d v0.1.0-alpha.3 >/dev/null
reset_repo
if rel --dry-run --publish-draft; then ok "--dry-run with --publish-draft checks the tag against GitHub and passes when it matches"; else bad "--dry-run with --publish-draft passes when the tag matches"; fi
reset_repo
FAKE_STATUS=Invalid rel --publish-draft
eq "a failed run never reaches gh" "$(grep -c '^gh release' "$FAKE_LOG")" "0"
# The draft route keeps the workflow's own guard: the commit is on main and CI's check passed.
reset_repo
refuses "--publish-draft for a commit that is not on main is refused" "not on main" FAKE_COMPARE_STATUS=ahead -- --publish-draft
refuses "--publish-draft for a commit that diverged from main is refused" "not on main" FAKE_COMPARE_STATUS=diverged -- --publish-draft
refuses "--publish-draft when CI's check has not passed is refused" "CI" FAKE_CHECK_COUNT=0 -- --publish-draft
refuses "--publish-draft when a macOS job was cancelled (starved, INFRA) is refused" "macOS tests have not passed" "FAKE_MAC_ROWS=rust\\t1\\tcancelled\\nswift\\t2\\tsuccess\\nmac\\t3\\tsuccess" -- --publish-draft
refuses "--publish-draft when the macOS verdict is missing is refused" "macOS tests have not passed" "FAKE_MAC_ROWS=rust\\t1\\tsuccess" -- --publish-draft
refuses "--publish-draft for a superseded commit (mac cancelled) is refused" "macOS tests have not passed" "FAKE_MAC_ROWS=rust\\t1\\tskipped\\nswift\\t2\\tskipped\\nmac\\t3\\tcancelled" -- --publish-draft
refuses "--publish-draft when GitHub cannot be asked is refused" "could not ask GitHub" FAKE_API_FAIL=1 -- --publish-draft
: > "$FAKE_LOG"; XENV=(FAKE_COMPARE_STATUS=behind); rel --dry-run --publish-draft; rc=$?; XENV=()
eq "a tagged commit that is behind main (main moved on) is accepted" "$rc" "0"
has "  ...the check-runs of exactly that commit were asked" "check-runs" "$FAKE_LOG"
reset_repo
# A build that is not on a tag has no tag to attach a release to.
reset_repo
G commit -q --allow-empty -m "later work on main"
refuses "--publish-draft off a tag is refused" "tag" -- --publish-draft
# ...but a build of main for the owner's own testing works, and says it is not a release.
: > "$FAKE_LOG"
if rel; then ok "a build of main (not a tag) runs"; else bad "a build of main (not a tag) runs"; sed 's/^/  | /' "$D/out.log" >&2; fi
has "  ...and the version carries the commit text" "0\.1\.0-alpha\.1+" "$D/out.log"
has "  ...and it says this is not a release" "not a release" "$D/out.log"
reset_repo

# --- 6. text checks over the script itself ------------------------------------------------------
# Never non-draft: every release command has --draft; the script never edits or publishes a release.
eq "every gh release create carries --draft" "$(grep -c 'gh release create' "$SCRIPT")" "$(grep 'gh release create' "$SCRIPT" | grep -c -- '--draft')"
hasnt "the script has no 'gh release edit' and no way to publish" "gh release edit\|--draft=false\|gh release publish" "$SCRIPT"
hasnt "the script never turns on command tracing" "set -x\|set -o xtrace\|xtrace\|bash -x" "$SCRIPT"
hasnt "the script reads no secret: no password, token, APPLE_ variable, base64 or key-file read" "--password\|APPLE_\|GH_TOKEN\|GITHUB_TOKEN\|base64\|read -s\|cat .*\.p8\|< *.*\.p8" "$SCRIPT"
hasnt "the script does not call git tag or git push" "git tag\|git push\|tag -a" "$SCRIPT"
# The one push there is lives in publish-appcast.sh, and it can only name the site branch.
has "publish-appcast.sh pushes only the site branch" 'push --quiet origin "HEAD:refs/heads/$SPARKLE_SITE_BRANCH"' "$ROOT/scripts/publish-appcast.sh"
eq "  ...and it has exactly one push command" "$(grep -c 'push --quiet' "$ROOT/scripts/publish-appcast.sh")" "1"
has "  ...and it refuses main as the site branch" "main | master" "$ROOT/scripts/publish-appcast.sh"
eq "  ...and the site branch is not main" "$(. "$ROOT/scripts/lib-sparkle.sh"; echo "$SPARKLE_SITE_BRANCH")" "site"
hasnt "  ...and it never forces a push" "push.*--force\|push.*-f \|+refs" "$ROOT/scripts/publish-appcast.sh"
hasnt "release-local.sh never reads or exports the private update key" "generate_keys[\"']* -x\|--ed-key-file\|private-key" "$SCRIPT"
hasnt "the script does not touch the global Git config or system settings" "config --global\|sudo \|defaults write\|spctl --master" "$SCRIPT"
[ -x "$SCRIPT" ] && ok "the script is executable" || bad "the script is executable"
# The help the script sends people to must exist: the heading it names, and Part 8 it reuses.
has "docs/release.md has the section the script points to" "^## If notarization fails" "$ROOT/docs/release.md"
has "  ...and it links the checklist's Part 8 (not a copy of it)" "owner-signing-checklist.md#8-if-notarization-fails" "$ROOT/docs/release.md"
has "  ...and the checklist still has Part 8" "^## 8. If notarization fails" "$ROOT/docs/release/owner-signing-checklist.md"
has "  ...and the script names that section" "If notarization fails" "$SCRIPT"

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

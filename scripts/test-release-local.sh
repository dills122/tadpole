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
printf '[workspace.package]\nversion = "0.0.0"\n' > "$REPO/Cargo.toml"
printf '[package]\nname = "tadpole-core"\nversion.workspace = true\n' > "$REPO/crates/core/Cargo.toml"
printf '[[package]]\nname = "tadpole-core"\nversion = "0.0.0"\n' > "$REPO/Cargo.lock"
echo "// original" > "$REPO/crates/core/lib.rs"
printf 'dist/\ntarget/\n' > "$REPO/.gitignore"
for f in release-local.sh lib-safe-tmp.sh set-version.sh notarize.sh make-dmg.sh ci-mac-gate.sh; do cp "$ROOT/scripts/$f" "$REPO/scripts/$f"; done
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
<key>CFBundleShortVersionString</key><string>$VER</string></dict></plist>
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
hasnt "the script does not touch the global Git config or system settings" "config --global\|sudo \|defaults write\|spctl --master" "$SCRIPT"
[ -x "$SCRIPT" ] && ok "the script is executable" || bad "the script is executable"
# The help the script sends people to must exist: the heading it names, and Part 8 it reuses.
has "docs/release.md has the section the script points to" "^## If notarization fails" "$ROOT/docs/release.md"
has "  ...and it links the checklist's Part 8 (not a copy of it)" "owner-signing-checklist.md#8-if-notarization-fails" "$ROOT/docs/release.md"
has "  ...and the checklist still has Part 8" "^## 8. If notarization fails" "$ROOT/docs/release/owner-signing-checklist.md"
has "  ...and the script names that section" "If notarization fails" "$SCRIPT"

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

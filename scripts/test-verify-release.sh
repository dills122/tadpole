#!/usr/bin/env bash
# Checks for scripts/verify-release.sh. Builds a small release from stub programs in a throwaway
# directory (bundle, image, SHA256SUMS), verifies it, then breaks it in turn and checks each break
# is reported. The signed branch (Developer ID checks) runs with a fake codesign, spctl and stapler
# that record their calls: no certificate, no network. Images are mounted read-only at private
# mount points and always detached. Never touches ~/.tadpole or the real app. The smoke step
# (scripts/alpha-smoke.sh against the real programs) is not run here: the stubs are not programs.
# Needs macOS. Exits 1 on any mismatch.
#
#   scripts/test-verify-release.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
VERIFY="$ROOT/scripts/verify-release.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir verify-release-test)" || exit 2
cleanup() {
    # Never leave an image mounted: detach anything still attached under the scratch directory.
    for m in "$D"/*/mnt* "$D"/mnt*; do [ -d "$m" ] && hdiutil detach "$m" -force >/dev/null 2>&1; done
    safe_rm_rf "$D"
}
trap cleanup EXIT

ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }

if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS"; exit 0; fi
command -v cc >/dev/null 2>&1 || { echo "SKIP: needs a C compiler for the stub programs"; exit 0; }

VER="0.1.0-alpha.1"
# Stub programs. `tadpole --version` prints what the real one prints; the others just run.
mkhelpers() { # mkhelpers <dir> <version printed by tadpole --version>
    mkdir -p "$1"
    # Running it leaves the file named by TP_MARKER, so a test can tell whether it was ever executed.
    printf '#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\nint main(int c,char**v){char*m=getenv("TP_MARKER");if(m){FILE*f=fopen(m,"w");if(f)fclose(f);}if(c>1&&!strcmp(v[1],"--version")){puts("tadpole %s (Tadpole)");return 0;}puts("stub");return 0;}\n' "$2" > "$D/t.c"
    cc -o "$1/tadpole" "$D/t.c" || exit 2
    printf '#include <stdio.h>\nint main(void){puts("stub");return 0;}\n' > "$D/o.c"
    cc -o "$1/tadpoled" "$D/o.c" || exit 2
    cc -o "$1/git" "$D/o.c" || exit 2
}
mkdir -p "$D/bin/Tadpole_TadpoleApp.bundle"; echo png > "$D/bin/Tadpole_TadpoleApp.bundle/x.png"
printf '#include <stdio.h>\nint main(void){puts("app");return 0;}\n' > "$D/a.c"; cc -o "$D/bin/TadpoleMenuBar" "$D/a.c" || exit 2
# The update client the app carries: a stand-in Sparkle.framework next to the binary, and a made-up PUBLIC key for the
# signed branch (a release build is refused while the key is the placeholder).
# shellcheck source=lib-fake-sparkle.sh
. "$ROOT/scripts/lib-fake-sparkle.sh"
# shellcheck source=lib-sparkle.sh
. "$ROOT/scripts/lib-sparkle.sh"
fake_framework "$D/bin" "$D/bin/TadpoleMenuBar"
printf '# test key\n%s\n' "$(fake_public_key)" > "$D/key.txt"

# Fake tools for the signed branch.
FAKEBIN="$D/fakebin"; mkdir -p "$FAKEBIN"; export FAKE_LOG="$D/fake.log"; : > "$FAKE_LOG"
cat > "$FAKEBIN/codesign" <<'FAKE'
#!/bin/bash
echo "codesign $*" >> "$FAKE_LOG"
args=(); skip=0; dv=0
for a in "$@"; do
    if [ "$skip" = 1 ]; then args+=("-"); skip=0; continue; fi
    case "$a" in --timestamp) ;; --sign) args+=("$a"); skip=1 ;; -dvv) dv=1; args+=("$a") ;; *) args+=("$a") ;; esac
done
if [ "$dv" = 1 ] && [ -n "${FAKE_AUTHORITY:-}" ]; then /usr/bin/codesign "${args[@]}" 2>&1; rc=$?; echo "Authority=$FAKE_AUTHORITY" >&2; exit $rc; fi
exec /usr/bin/codesign "${args[@]}"
FAKE
printf '#!/bin/bash\necho "spctl $*" >> "$FAKE_LOG"\nexit 0\n' > "$FAKEBIN/spctl"
printf '#!/bin/bash\necho "stapler $*" >> "$FAKE_LOG"\nexit 0\n' > "$FAKEBIN/stapler"
chmod 755 "$FAKEBIN/codesign" "$FAKEBIN/spctl" "$FAKEBIN/stapler"

# build <dir> <identity-or-empty> <tadpole-version>: bundle + image + SHA256SUMS in <dir>
build() {
    local dir="$1" ident="$2" tv="$3" hv="$D/helpers-$3"
    [ -d "$hv" ] || mkhelpers "$hv" "$tv"
    mkdir -p "$dir"
    local args=(--bin "$D/bin/TadpoleMenuBar" --out "$dir" --version "$VER" --helpers "$hv")
    local dargs=(--app "$dir/Tadpole.app" --out "$dir")
    if [ -n "$ident" ]; then args+=(--identity "$ident"); dargs+=(--identity "$ident"); fi
    TADPOLE_SPARKLE_KEY_FILE="${KEYFILE_FOR_BUILD:-$D/key.txt}" PATH="$FAKEBIN:$PATH" "$ROOT/scripts/make-app-bundle.sh" "${args[@]}" >"$dir/build.log" 2>&1 || { cat "$dir/build.log" >&2; return 1; }
    PATH="$FAKEBIN:$PATH" "$ROOT/scripts/make-dmg.sh" "${dargs[@]}" >>"$dir/build.log" 2>&1 || { cat "$dir/build.log" >&2; return 1; }
    (cd "$dir" && shasum -a 256 Tadpole-*.dmg > SHA256SUMS)
}
run() { # run <dmg> [verify args...]: output in $D/v.out, status returned
    local dmg="$1"; shift
    PATH="$FAKEBIN:$PATH" "$VERIFY" "$dmg" --no-smoke "$@" >"$D/v.out" 2>&1
}
expect_fail() { # expect_fail <description> <dmg> <text the report must show> [verify args...]
    local d="$1" dmg="$2" text="$3"; shift 3
    if run "$dmg" "$@"; then bad "$d (it passed)"; return; fi
    if grep -q "FAIL.*$text" "$D/v.out"; then ok "$d"; else bad "$d (no FAIL line mentioning '$text')"; sed 's/^/  | /' "$D/v.out" >&2; fi
}

# 1. A good unsigned release passes, says what it skipped and why, and leaves nothing mounted.
build "$D/u" "" "$VER" || exit 2
if run "$D/u/Tadpole-$VER-unsigned.dmg"; then ok "a good unsigned image passes"; else bad "a good unsigned image passes"; sed 's/^/  | /' "$D/v.out" >&2; fi
for what in "checksum" "layout" "version" "updates" "signature"; do
    if grep -qi "PASS.*$what" "$D/v.out"; then ok "report has a PASS for $what"; else bad "report has a PASS for $what"; fi
done
if grep -q "SKIP.*spctl.*not signed\|SKIP.*not signed.*spctl" "$D/v.out"; then ok "spctl is skipped with the reason"; else bad "spctl is skipped with the reason"; fi
if grep -q "SKIP.*stapler.*not signed\|SKIP.*not signed.*stapler" "$D/v.out"; then ok "stapler is skipped with the reason"; else bad "stapler is skipped with the reason"; fi
if grep -q "SKIP.*smoke" "$D/v.out"; then ok "smoke is skipped when asked"; else bad "smoke is skipped when asked"; fi
eq "no image is left mounted" "$(hdiutil info 2>/dev/null | grep -c "$D")" "0"
# The good image's programs are run to read their version.
rm -f "$D/marker"; TP_MARKER="$D/marker" run "$D/u/Tadpole-$VER-unsigned.dmg"
[ -e "$D/marker" ] && ok "a good image's tadpole is run for its version" || bad "a good image's tadpole is run for its version"

# 2. Each break is reported.
cp -R "$D/u" "$D/bad-sum"; echo "0000000000000000000000000000000000000000000000000000000000000000  Tadpole-$VER-unsigned.dmg" > "$D/bad-sum/SHA256SUMS"
expect_fail "a wrong checksum fails" "$D/bad-sum/Tadpole-$VER-unsigned.dmg" "checksum"
# A rejected image is never executed: a bad checksum, then a changed program, then a bad signature.
rm -f "$D/marker"; echo "0000000000000000000000000000000000000000000000000000000000000000  Tadpole-$VER-unsigned.dmg" > "$D/bad-sum/SHA256SUMS"
TP_MARKER="$D/marker" run "$D/bad-sum/Tadpole-$VER-unsigned.dmg" >/dev/null 2>&1
[ ! -e "$D/marker" ] && ok "a bad checksum: nothing inside the image is executed" || bad "a bad checksum: nothing inside the image is executed"
rm -f "$D/bad-sum/SHA256SUMS"
expect_fail "a missing SHA256SUMS fails" "$D/bad-sum/Tadpole-$VER-unsigned.dmg" "checksum"

mkdir -p "$D/signedname"; cp "$D/u/Tadpole-$VER-unsigned.dmg" "$D/signedname/Tadpole-$VER.dmg"
(cd "$D/signedname" && shasum -a 256 Tadpole-$VER.dmg > SHA256SUMS)
expect_fail "an unsigned app under a signed name fails" "$D/signedname/Tadpole-$VER.dmg" "unsigned"

# No helpers in the bundle.
mkdir -p "$D/nohelp"
PATH="$FAKEBIN:$PATH" "$ROOT/scripts/make-app-bundle.sh" --bin "$D/bin/TadpoleMenuBar" --out "$D/nohelp" --version "$VER" >/dev/null 2>&1
"$ROOT/scripts/make-dmg.sh" --app "$D/nohelp/Tadpole.app" --out "$D/nohelp" >/dev/null 2>&1
(cd "$D/nohelp" && shasum -a 256 Tadpole-*.dmg > SHA256SUMS)
expect_fail "a bundle without Helpers fails the layout check" "$D/nohelp/Tadpole-$VER-unsigned.dmg" "layout"

# tadpole --version disagrees with the bundle.
build "$D/wrongver" "" "9.9.9" || exit 2
expect_fail "a program that reports another version fails" "$D/wrongver/Tadpole-$VER-unsigned.dmg" "version"

# A program changed after signing.
mkdir -p "$D/tamper"; cp -R "$D/u/Tadpole.app" "$D/tamper/Tadpole.app"; echo x >> "$D/tamper/Tadpole.app/Contents/Helpers/tadpoled"
"$ROOT/scripts/make-dmg.sh" --app "$D/tamper/Tadpole.app" --out "$D/tamper" >/dev/null 2>&1
(cd "$D/tamper" && shasum -a 256 Tadpole-*.dmg > SHA256SUMS)
expect_fail "a program changed after signing fails the signature check" "$D/tamper/Tadpole-$VER-unsigned.dmg" "signature"

rm -f "$D/marker"; TP_MARKER="$D/marker" run "$D/tamper/Tadpole-$VER-unsigned.dmg" >/dev/null 2>&1
[ ! -e "$D/marker" ] && ok "a bad signature: nothing inside the image is executed" || bad "a bad signature: nothing inside the image is executed"
if grep -q "SKIP.*version.*earlier check" "$D/v.out"; then ok "and the report says the version run was skipped, with the reason"; else bad "and the report says the version run was skipped, with the reason"; fi

# The update client must be carried and held shut (docs/design/updates.md). Each break is made on a copy of a good app,
# re-signed ad hoc so only the break is wrong.
break_app() { # break_app <name> <shell snippet that edits "$APPCOPY"> -> image in $D/<name>
    local dir="$D/$1"; APPCOPY="$dir/Tadpole.app"
    mkdir -p "$dir"; ditto "${BASE_APP:-$D/u/Tadpole.app}" "$APPCOPY"
    eval "$2"
    /usr/bin/codesign --force --deep --sign - "$APPCOPY" >/dev/null 2>&1
    "$ROOT/scripts/make-dmg.sh" --app "$APPCOPY" --out "$dir" >/dev/null 2>&1
    (cd "$dir" && shasum -a 256 Tadpole-*.dmg > SHA256SUMS)
}
PL() { echo "$APPCOPY/Contents/Info.plist"; }
break_app autocheck 'plutil -replace SUEnableAutomaticChecks -bool true "$(PL)"'
expect_fail "automatic checks turned on fails the updates check" "$D/autocheck/Tadpole-$VER-unsigned.dmg" "updates: SUEnableAutomaticChecks"
break_app autoinstall 'plutil -replace SUAutomaticallyUpdate -bool true "$(PL)"'
expect_fail "automatic install turned on fails the updates check" "$D/autoinstall/Tadpole-$VER-unsigned.dmg" "updates: SUAutomaticallyUpdate"
break_app autooption 'plutil -replace SUAllowsAutomaticUpdates -bool true "$(PL)"'
expect_fail "the auto-install option turned on fails the updates check" "$D/autooption/Tadpole-$VER-unsigned.dmg" "updates: SUAllowsAutomaticUpdates"
break_app profile 'plutil -replace SUEnableSystemProfiling -bool true "$(PL)"'
expect_fail "system profiling turned on fails the updates check" "$D/profile/Tadpole-$VER-unsigned.dmg" "updates: SUEnableSystemProfiling"
break_app sendprofile 'plutil -replace SUSendProfileInfo -bool true "$(PL)"'
expect_fail "a system profile sent with the check fails the updates check" "$D/sendprofile/Tadpole-$VER-unsigned.dmg" "updates: SUSendProfileInfo"
break_app unsignedfeed 'plutil -remove SURequireSignedFeed "$(PL)"'
expect_fail "a feed that need not be signed fails the updates check" "$D/unsignedfeed/Tadpole-$VER-unsigned.dmg" "updates: SURequireSignedFeed"
break_app noverify 'plutil -replace SUVerifyUpdateBeforeExtraction -bool false "$(PL)"'
expect_fail "verify-before-extraction turned off fails the updates check" "$D/noverify/Tadpole-$VER-unsigned.dmg" "updates: SUVerifyUpdateBeforeExtraction"
break_app otherfeed 'plutil -replace SUFeedURL -string "https://github.com/dills122/tadpole/releases/download/appcast/appcast.xml" "$(PL)"'
expect_fail "another update address fails the updates check" "$D/otherfeed/Tadpole-$VER-unsigned.dmg" "updates: SUFeedURL"
break_app nofw 'rm -rf "$APPCOPY/Contents/Frameworks"'
expect_fail "a missing Sparkle.framework fails the updates check" "$D/nofw/Tadpole-$VER-unsigned.dmg" "updates: Contents/Frameworks/Sparkle.framework is missing"
break_app extrafw 'mkdir -p "$APPCOPY/Contents/Frameworks/Other.framework"'
expect_fail "another framework next to Sparkle fails the updates check" "$D/extrafw/Tadpole-$VER-unsigned.dmg" "updates: Contents/Frameworks holds something"

# A flag with no value is refused at once (it must not loop).
refuses_fast() {
    local d="$1" pid rc; shift
    "$@" >/dev/null 2>&1 &
    pid=$!
    for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; bad "$d (it hung)"; return; fi
    wait "$pid"; rc=$?
    if [ "$rc" = 2 ]; then ok "$d"; else bad "$d (exit $rc, want 2)"; fi
}
refuses_fast "--sums with no value is refused" "$VERIFY" "$D/u/Tadpole-$VER-unsigned.dmg" --sums

# Not an image / not there.
echo junk > "$D/junk.dmg"; (cd "$D" && shasum -a 256 junk.dmg > SHA256SUMS.junk)
expect_fail "a file that is not an image fails" "$D/junk.dmg" "mount" --sums "$D/SHA256SUMS.junk"
if "$VERIFY" "$D/none.dmg" --no-smoke >/dev/null 2>&1; then bad "a missing file fails"; else ok "a missing file fails"; fi

# 3. The signed branch: Developer ID checks run (fake tools record them).
FAKE_AUTHORITY="Developer ID Application: Fake (TEAM123456)" build "$D/s" "Fake Identity (TEAM123456)" "$VER" || exit 2
: > "$FAKE_LOG"
if FAKE_AUTHORITY="Developer ID Application: Fake (TEAM123456)" run "$D/s/Tadpole-$VER.dmg"; then ok "a good signed image passes (fake tools)"; else bad "a good signed image passes (fake tools)"; sed 's/^/  | /' "$D/v.out" >&2; fi
if grep -q "^spctl .*Tadpole.app" "$FAKE_LOG"; then ok "spctl assessed the app"; else bad "spctl assessed the app"; fi
if grep -q "^spctl .*\.dmg" "$FAKE_LOG"; then ok "spctl assessed the image"; else bad "spctl assessed the image"; fi
eq "stapler validated the app and the image" "$(grep -c '^stapler validate' "$FAKE_LOG")" "2"
if grep -q "SKIP.*not signed" "$D/v.out"; then bad "a signed image skips nothing for being unsigned"; else ok "a signed image skips nothing for being unsigned"; fi
# Signed with something that is not Developer ID Application.
if FAKE_AUTHORITY="Apple Development: Fake (TEAM123456)" run "$D/s/Tadpole-$VER.dmg"; then bad "a non-Developer-ID signature fails"; else
    if grep -q "FAIL.*Developer ID" "$D/v.out"; then ok "a non-Developer-ID signature fails"; else bad "a non-Developer-ID signature fails (no matching FAIL line)"; fi
fi
FAKE_AUTHORITY="Developer ID Application: Fake (TEAM123456)" run "$D/s/Tadpole-$VER.dmg"
if grep -q "PASS.*update public key is a real key" "$D/v.out"; then ok "a signed image with a real update key passes the key check"; else bad "a signed image with a real update key passes the key check"; fi
if grep -q "PASS.*Sparkle.framework is signed by the same team" "$D/v.out"; then ok "Sparkle.framework signed by the app's team passes"; else bad "Sparkle.framework signed by the app's team passes"; fi
# A signed release whose update key is still the placeholder is refused: it could never verify an update.
BASE_APP="$D/s/Tadpole.app"
break_app placeholder 'plutil -replace SUPublicEDKey -string "$SPARKLE_PLACEHOLDER_KEY" "$(PL)"'
rm -f "$D/placeholder"/Tadpole-*.dmg
PATH="$FAKEBIN:$PATH" "$ROOT/scripts/make-dmg.sh" --app "$D/placeholder/Tadpole.app" --out "$D/placeholder" --identity "Fake Identity (TEAM123456)" >/dev/null 2>&1 || true
(cd "$D/placeholder" && shasum -a 256 Tadpole-*.dmg > SHA256SUMS)
if FAKE_AUTHORITY="Developer ID Application: Fake (TEAM123456)" PATH="$FAKEBIN:$PATH" "$VERIFY" "$D/placeholder/Tadpole-$VER.dmg" --no-smoke >"$D/v.out" 2>&1; then bad "a signed release with the placeholder update key fails"
elif grep -q "FAIL.*SUPublicEDKey is not a real update key" "$D/v.out"; then ok "a signed release with the placeholder update key fails, and says what to do"; else bad "a signed release with the placeholder update key fails (no matching FAIL line)"; sed 's/^/  | /' "$D/v.out" >&2; fi
unset BASE_APP
eq "no image is left mounted at the end" "$(hdiutil info 2>/dev/null | grep -c "$D")" "0"

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

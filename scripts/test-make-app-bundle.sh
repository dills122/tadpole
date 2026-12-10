#!/usr/bin/env bash
# Checks for scripts/make-app-bundle.sh. Builds Tadpole.app from a stub executable into a
# throwaway directory under the system temp directory and asserts the Info.plist keys, the icon,
# the ad hoc signature and that the executable runs. Never touches ~/.tadpole or the real app.
# Needs macOS (codesign, plutil, iconutil). Exits 1 on any mismatch.
#
#   scripts/test-make-app-bundle.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
MAKE="$ROOT/scripts/make-app-bundle.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir app-bundle-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT

ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
check() { # check <description> <command...>
    local d="$1"; shift
    if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi
}
plist() { plutil -extract "$1" raw "$APP/Contents/Info.plist" 2>/dev/null; }
expect() { # expect <key> <value>
    local got; got="$(plist "$1")"
    if [ "$got" = "$2" ]; then ok "Info.plist $1 = $2"; else bad "Info.plist $1: got '$got', want '$2'"; fi
}

# A stub executable: compiled hello if a C compiler is there, else a shell script.
mkdir -p "$D/bin"
STUB="$D/bin/TadpoleMenuBar"
if command -v cc >/dev/null 2>&1 \
    && printf '#include <stdio.h>\nint main(void){puts("stub-ok");return 0;}\n' > "$D/hello.c" \
    && cc -o "$STUB" "$D/hello.c" >/dev/null 2>&1; then
    echo "stub: compiled"
else
    printf '#!/bin/sh\necho stub-ok\n' > "$STUB"
    chmod 755 "$STUB"
    echo "stub: shell script"
fi

mkdir -p "$D/bin/Tadpole_TadpoleApp.bundle"
echo png > "$D/bin/Tadpole_TadpoleApp.bundle/brand-mark-light.png"

# A stand-in for Sparkle.framework next to each stub (scripts/lib-fake-sparkle.sh); SwiftPM puts the real one there.
# shellcheck source=lib-fake-sparkle.sh
. "$ROOT/scripts/lib-fake-sparkle.sh"
fake_framework "$D/bin" "$STUB"
# A made-up PUBLIC key (32 bytes in base64), supplied through a file, so the release path can be tested without the owner's key.
GOODKEY="$(fake_public_key)"
KEYFILE="$D/sparkle-public-key.txt"; printf '# test key\n%s\n' "$GOODKEY" > "$KEYFILE"
# A key file with comments only, as the repository's file was before the owner made the key: the "no key yet" cases read this,
# never the committed file, so they keep working now that scripts/sparkle-public-key.txt holds the real key.
NOKEYFILE="$D/sparkle-no-key.txt"; printf '# no key line yet\n' > "$NOKEYFILE"
export TADPOLE_SPARKLE_KEY_FILE="$NOKEYFILE"   # the default for every build below; the release cases name $KEYFILE

OUT="$D/out"
LOG="$D/make.log"
if "$MAKE" --bin "$STUB" --out "$OUT" --version 1.2.3-test >"$LOG" 2>&1; then
    ok "make-app-bundle exits 0"
else
    bad "make-app-bundle exits 0"; cat "$LOG" >&2
fi
APP="$OUT/Tadpole.app"

check "bundle directory exists" test -d "$APP"
check "executable is runnable" test -x "$APP/Contents/MacOS/TadpoleMenuBar"
if [ "$("$APP/Contents/MacOS/TadpoleMenuBar" 2>&1)" = "stub-ok" ]; then ok "executable runs and prints stub-ok"; else bad "executable runs"; fi
check "Tadpole.icns present" test -s "$APP/Contents/Resources/Tadpole.icns"
check "icns is the brand icon" cmp "$APP/Contents/Resources/Tadpole.icns" "$ROOT/docs/brand/macos/Tadpole.icns"
check "Info.plist lints" plutil -lint "$APP/Contents/Info.plist"
expect CFBundleName Tadpole
expect CFBundleDisplayName Tadpole
expect CFBundleIdentifier io.github.dills122.tadpole
expect CFBundleExecutable TadpoleMenuBar
expect CFBundleIconFile Tadpole
expect CFBundlePackageType APPL
expect CFBundleShortVersionString 1.2.3-test
expect LSUIElement true
expect LSMinimumSystemVersion 14.0
expect NSHumanReadableCopyright "Copyright 2026 Tadpole contributors"
expect NSHighResolutionCapable true
build="$(plist CFBundleVersion)"
case "$build" in
    '' | *[!0-9]*) bad "CFBundleVersion is a number (got '$build')" ;;
    *) ok "CFBundleVersion is a number ($build)" ;;
esac
check "codesign verify --deep --strict" codesign --verify --deep --strict "$APP"
check "icns converts to an iconset" iconutil --convert iconset --output "$D/check.iconset" "$APP/Contents/Resources/Tadpole.icns"
check "iconset has the 1024 px image" test -f "$D/check.iconset/icon_512x512@2x.png"

# Re-running replaces the bundle it made, and still verifies.
if "$MAKE" --bin "$STUB" --out "$OUT" --version 1.2.4-test >"$LOG" 2>&1 \
    && [ "$(plist CFBundleShortVersionString)" = "1.2.4-test" ] \
    && codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "second run replaces the bundle"
else
    bad "second run replaces the bundle"
fi
check "no stage directory left behind" test -z "$(find "$OUT" -maxdepth 1 -name '.Tadpole.app.stage.*' 2>/dev/null)"

# A resource bundle next to --bin is copied into Contents/Resources (where BrandImages looks).
mkdir -p "$D/withres/Tadpole_TadpoleApp.bundle"
echo png > "$D/withres/Tadpole_TadpoleApp.bundle/brand-mark-light.png"
cp "$STUB" "$D/withres/TadpoleMenuBar"; fake_framework "$D/withres" "$STUB"
if "$MAKE" --bin "$D/withres/TadpoleMenuBar" --out "$D/out3" >"$LOG" 2>&1 \
    && [ -f "$D/out3/Tadpole.app/Contents/Resources/Tadpole_TadpoleApp.bundle/brand-mark-light.png" ] \
    && codesign --verify --deep --strict "$D/out3/Tadpole.app" 2>/dev/null; then
    ok "resource bundle copied into Contents/Resources and the bundle still verifies"
else
    bad "resource bundle copied into Contents/Resources and the bundle still verifies"; cat "$LOG" >&2
fi

# Safety refusals: a foreign Tadpole.app, a missing --bin file.
mkdir -p "$D/foreign/Tadpole.app/Contents"
if "$MAKE" --bin "$STUB" --out "$D/foreign" >"$LOG" 2>&1; then
    bad "refuses to replace a foreign Tadpole.app"
elif [ -d "$D/foreign/Tadpole.app/Contents" ]; then
    ok "refuses to replace a foreign Tadpole.app (and leaves it)"
else
    bad "foreign Tadpole.app was removed"
fi
# A prebuilt binary without its sibling resource bundle is refused and replaces nothing.
mkdir -p "$D/nores"
cp "$STUB" "$D/nores/TadpoleMenuBar"; fake_framework "$D/nores" "$STUB"
before="$(plist CFBundleShortVersionString)"
if "$MAKE" --bin "$D/nores/TadpoleMenuBar" --out "$OUT" >"$LOG" 2>&1; then
    bad "refuses --bin without a resource bundle"
elif [ "$(plist CFBundleShortVersionString)" = "$before" ] && codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "refuses --bin without a resource bundle (existing app untouched)"
else
    bad "existing app changed after a refused --bin"
fi
if "$MAKE" --bin "$D/nope" --out "$D/o2" >"$LOG" 2>&1; then bad "refuses a missing --bin"; else ok "refuses a missing --bin"; fi

# ---------------------------------------------------------------------------------------------
# #343: Contents/Helpers and the signing options.
# ---------------------------------------------------------------------------------------------
# Stub programs: compiled when there is a C compiler (so they are real Mach-O files that codesign
# treats as code), else the Mach-O checks are skipped and said so. The shim is built as `git`,
# the name cargo gives it; the bundle must carry it as tadpole-git-shim.
HELP="$D/helpers"
mkdir -p "$HELP"
HAVE_CC=0
for name in tadpole tadpoled git; do
    if command -v cc >/dev/null 2>&1 \
        && printf '#include <stdio.h>\nint main(int c,char**v){printf("stub-%s");for(int i=1;i<c;i++)printf(" %%s",v[i]);puts("");return 0;}\n' "$name" > "$D/h-$name.c" \
        && cc -o "$HELP/$name" "$D/h-$name.c" >/dev/null 2>&1; then
        HAVE_CC=1
    else
        printf '#!/bin/sh\necho stub-%s "$@"\n' "$name" > "$HELP/$name"; chmod 755 "$HELP/$name"
    fi
done
[ "$HAVE_CC" = 1 ] && echo "helper stubs: compiled" || echo "SKIP: no C compiler, helper stubs are scripts (Mach-O checks skipped)"

macho_files() { # every Mach-O file under a bundle
    find "$1" -type f | while read -r f; do
        case "$(file -b "$f")" in *Mach-O*) echo "$f" ;; esac
    done
}

# A fake codesign for the --identity path: records each call, then does what the real tool does
# with an ad hoc identity and no timestamp (a timestamp needs the network; no certificate is used).
FAKEBIN="$D/fakebin"; mkdir -p "$FAKEBIN"
cat > "$FAKEBIN/codesign" <<'FAKE'
#!/bin/bash
echo "$*" >> "$FAKE_CODESIGN_LOG"
args=(); skip=0
for a in "$@"; do
    if [ "$skip" = 1 ]; then args+=("-"); skip=0; continue; fi
    case "$a" in
        --timestamp) ;;
        --sign) args+=("$a"); skip=1 ;;
        *) args+=("$a") ;;
    esac
done
exec /usr/bin/codesign "${args[@]}"
FAKE
chmod 755 "$FAKEBIN/codesign"

# Without --helpers the bundle has no Helpers folder (existing behaviour).
check "no Helpers folder without --helpers" test ! -e "$APP/Contents/Helpers"

# With --helpers: the three programs, shim renamed, executable, regular files.
HOUT="$D/hout"
if "$MAKE" --bin "$STUB" --out "$HOUT" --version 1.2.3-test --helpers "$HELP" >"$LOG" 2>&1; then
    ok "make-app-bundle --helpers exits 0"
else
    bad "make-app-bundle --helpers exits 0"; cat "$LOG" >&2
fi
HAPP="$HOUT/Tadpole.app"
HD="$HAPP/Contents/Helpers"
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
eq "Helpers holds exactly tadpole, tadpole-git-shim, tadpoled" "$(ls "$HD" 2>/dev/null | tr '\n' ' ')" "tadpole tadpole-git-shim tadpoled "
for f in tadpole tadpoled tadpole-git-shim; do
    check "Helpers/$f is an executable regular file" bash -c "[ -f '$HD/$f' ] && [ ! -L '$HD/$f' ] && [ -x '$HD/$f' ]"
done
eq "Helpers/tadpole --version runs from the bundle" "$("$HD/tadpole" --version 2>&1)" "stub-tadpole --version"
eq "Helpers/tadpole-git-shim is the program built as git" "$("$HD/tadpole-git-shim" 2>&1)" "stub-git"
check "codesign --verify --strict passes (ad hoc)" codesign --verify --strict "$HAPP"
check "codesign --verify --deep --strict passes (ad hoc)" codesign --verify --deep --strict "$HAPP"
if [ "$HAVE_CC" = 1 ]; then
    unsigned=0; n=0
    while read -r f; do
        n=$((n + 1))
        codesign --verify --strict "$f" >/dev/null 2>&1 || { unsigned=$((unsigned + 1)); echo "  not signed: $f" >&2; }
    done < <(macho_files "$HAPP")
    if [ "$n" -ge 4 ] && [ "$unsigned" = 0 ]; then ok "every Mach-O inside is signed ($n files)"; else bad "every Mach-O inside is signed ($n files, $unsigned not)"; fi
fi

# --identity: each nested program is signed first, then the app; hardened runtime and a
# timestamp on every call; never --deep when signing.
IOUT="$D/iout"; export FAKE_CODESIGN_LOG="$D/codesign.log"; : > "$FAKE_CODESIGN_LOG"
if TADPOLE_SPARKLE_KEY_FILE="$KEYFILE" PATH="$FAKEBIN:$PATH" "$MAKE" --bin "$STUB" --out "$IOUT" --version 1.2.3-test --helpers "$HELP" --identity "Fake Identity (TEAM123456)" >"$LOG" 2>&1; then
    ok "make-app-bundle --identity exits 0 (fake codesign)"
else
    bad "make-app-bundle --identity exits 0 (fake codesign)"; cat "$LOG" >&2
fi
SIGNS="$(grep -- '--sign' "$FAKE_CODESIGN_LOG" || true)"
# Changed on purpose (updates, slice 1): the app now carries Sparkle, so three more things are signed (two updater tools and
# the framework): seven calls where there were four. The old checks (identity, runtime, timestamp, no --deep, programs
# first, app last) all stay, over every call.
eq "seven sign calls: three programs, Sparkle's two tools and framework, the app" "$(printf '%s\n' "$SIGNS" | grep -c .)" "7"
eq "every sign call names the identity" "$(printf '%s\n' "$SIGNS" | grep -c -- '--sign Fake Identity (TEAM123456)')" "7"
eq "every sign call has hardened runtime" "$(printf '%s\n' "$SIGNS" | grep -c -- '--options runtime')" "7"
eq "every sign call asks for a timestamp" "$(printf '%s\n' "$SIGNS" | grep -c -- '--timestamp')" "7"
eq "no sign call uses --deep" "$(printf '%s\n' "$SIGNS" | grep -c -- '--deep')" "0"
eq "the app is signed last" "$(printf '%s\n' "$SIGNS" | tail -1 | grep -c 'Tadpole.app$')" "1"
eq "the programs are signed before the app" "$(printf '%s\n' "$SIGNS" | head -3 | grep -c 'Contents/Helpers/')" "3"
IAPP="$IOUT/Tadpole.app"
check "identity bundle verifies (strict)" codesign --verify --strict "$IAPP"
if codesign -dvv "$IAPP/Contents/Helpers/tadpoled" 2>&1 | grep -q 'flags=.*runtime'; then ok "helper carries the runtime flag"; else bad "helper carries the runtime flag"; fi

# Without --identity the signing calls are unchanged: ad hoc, no hardened runtime, no timestamp.
: > "$FAKE_CODESIGN_LOG"
PATH="$FAKEBIN:$PATH" "$MAKE" --bin "$STUB" --out "$D/aout" --helpers "$HELP" >"$LOG" 2>&1
eq "no --identity: nothing asks for hardened runtime" "$(grep -c -- '--options runtime' "$FAKE_CODESIGN_LOG")" "0"
eq "no --identity: nothing asks for a timestamp" "$(grep -c -- '--timestamp' "$FAKE_CODESIGN_LOG")" "0"
eq "no --identity: every sign call is ad hoc" "$(grep -- '--sign' "$FAKE_CODESIGN_LOG" | grep -vc -- '--sign -')" "0"


# ---------------------------------------------------------------------------------------------
# Updates (docs/design/updates.md): the plist keys, the embedded Sparkle, the signing order, the key refusal.
# ---------------------------------------------------------------------------------------------
# shellcheck source=lib-sparkle.sh
. "$ROOT/scripts/lib-sparkle.sh"
expect SUFeedURL "$SPARKLE_FEED_URL"
eq "the update address is the Cloudflare Pages site, not github.com" "$SPARKLE_FEED_URL" "https://tadpole.shrimpworks.dev/appcast.xml"
expect SUEnableAutomaticChecks false
expect SUAutomaticallyUpdate false
expect SUAllowsAutomaticUpdates false
expect SUEnableSystemProfiling false
expect SUSendProfileInfo false
expect SUVerifyUpdateBeforeExtraction true
expect SURequireSignedFeed true
expect SUScheduledCheckInterval 86400
case "$(plist SUPublicEDKey)" in PLACEHOLDER-*) ok "with no key made yet SUPublicEDKey is the marked placeholder" ;; *) bad "SUPublicEDKey is the marked placeholder (got '$(plist SUPublicEDKey)')" ;; esac
FWAPP="$APP/Contents/Frameworks/Sparkle.framework"
check "Sparkle.framework is in Contents/Frameworks" test -x "$FWAPP/Versions/B/Sparkle"
check "the framework keeps its links (Versions/Current)" test -L "$FWAPP/Versions/Current"
check "the updater tools are carried (Autoupdate, Updater.app)" bash -c "[ -x '$FWAPP/Versions/B/Autoupdate' ] && [ -d '$FWAPP/Versions/B/Updater.app' ]"
check "the headers are left out" test ! -e "$FWAPP/Versions/B/Headers"
check "the XPC services are left out, with their link" bash -c "[ ! -e '$FWAPP/Versions/B/XPCServices' ] && [ ! -L '$FWAPP/XPCServices' ]"
check "the app and its framework verify (deep, strict)" codesign --verify --deep --strict "$APP"

# A real-looking key goes into the plist unchanged.
KOUT="$D/kout"
if TADPOLE_SPARKLE_KEY_FILE="$KEYFILE" "$MAKE" --bin "$STUB" --out "$KOUT" >"$LOG" 2>&1 \
    && [ "$(plutil -extract SUPublicEDKey raw "$KOUT/Tadpole.app/Contents/Info.plist")" = "$GOODKEY" ]; then
    ok "the public key from the key file goes into SUPublicEDKey"
else
    bad "the public key from the key file goes into SUPublicEDKey"; cat "$LOG" >&2
fi

# --identity: Sparkle's nested code is signed first, then the framework, after the helpers and before the app.
SOUT="$D/sout"; export FAKE_CODESIGN_LOG="$D/codesign2.log"; : > "$FAKE_CODESIGN_LOG"
if TADPOLE_SPARKLE_KEY_FILE="$KEYFILE" PATH="$FAKEBIN:$PATH" "$MAKE" --bin "$STUB" --out "$SOUT" --helpers "$HELP" --identity "Fake Identity (TEAM123456)" >"$LOG" 2>&1; then
    ok "make-app-bundle --identity with Sparkle exits 0 (fake codesign)"
else
    bad "make-app-bundle --identity with Sparkle exits 0 (fake codesign)"; cat "$LOG" >&2
fi
SS="$(grep -- '--sign' "$FAKE_CODESIGN_LOG" | sed 's|.*/Tadpole.app/||; s|.*Tadpole.app$|APP|')"
eq "seven sign calls: three programs, two updater tools, the framework, the app" "$(printf '%s\n' "$SS" | grep -c .)" "7"
eq "the three programs are signed first" "$(printf '%s\n' "$SS" | head -3 | grep -c '^Contents/Helpers/')" "3"
eq "then Autoupdate and Updater.app" "$(printf '%s\n' "$SS" | sed -n 4,5p | grep -c 'Frameworks/Sparkle.framework/Versions/B/\(Autoupdate\|Updater.app\)$')" "2"
eq "then the framework itself" "$(printf '%s\n' "$SS" | sed -n 6p | grep -c 'Frameworks/Sparkle.framework$')" "1"
eq "the app is signed last" "$(printf '%s\n' "$SS" | tail -1)" "APP"
eq "no Sparkle sign call uses --deep" "$(grep -- '--sign' "$FAKE_CODESIGN_LOG" | grep -c -- '--deep')" "0"
eq "every Sparkle sign call has the hardened runtime and a timestamp" "$(grep -- '--sign' "$FAKE_CODESIGN_LOG" | grep -c -- '--options runtime --timestamp')" "7"

# The key refusal: a release (--identity) with no real key is refused in plain words, and builds nothing.
BEFORE_REL="$(plist CFBundleShortVersionString)"
if PATH="$FAKEBIN:$PATH" "$MAKE" --bin "$STUB" --out "$D/nokey" --helpers "$HELP" --identity "Fake Identity (TEAM123456)" >"$LOG" 2>&1; then
    bad "refuses a release while the update key is the placeholder"
elif grep -q "sparkle-keygen.sh" "$LOG" && [ ! -e "$D/nokey/Tadpole.app" ]; then
    ok "refuses a release while the update key is the placeholder (and says to run scripts/sparkle-keygen.sh)"
else
    bad "refusal for the placeholder key is plain and builds nothing"; cat "$LOG" >&2
fi
eq "the refusal left the existing bundle alone" "$(plist CFBundleShortVersionString)" "$BEFORE_REL"
# A binary without its Sparkle.framework is refused: the app could not start.
mkdir -p "$D/nofw"; cp "$STUB" "$D/nofw/TadpoleMenuBar"; cp -R "$D/bin/Tadpole_TadpoleApp.bundle" "$D/nofw/"
if "$MAKE" --bin "$D/nofw/TadpoleMenuBar" --out "$D/nofwout" >"$LOG" 2>&1; then bad "refuses --bin without Sparkle.framework"; elif grep -q "Sparkle.framework" "$LOG" && [ ! -e "$D/nofwout/Tadpole.app" ]; then ok "refuses --bin without Sparkle.framework"; else bad "refuses --bin without Sparkle.framework (plain message)"; cat "$LOG" >&2; fi

# Refusals: nothing is built and an existing bundle is left alone.
BEFORE_ID="$(plist CFBundleShortVersionString)"
mkdir -p "$D/h-missing"; cp "$HELP/tadpole" "$HELP/tadpoled" "$D/h-missing/"
if "$MAKE" --bin "$STUB" --out "$OUT" --helpers "$D/h-missing" >"$LOG" 2>&1; then bad "refuses a helpers folder without the shim"; else ok "refuses a helpers folder without the shim"; fi
mkdir -p "$D/h-link"; cp "$HELP/tadpole" "$HELP/tadpoled" "$D/h-link/"; ln -s "$HELP/git" "$D/h-link/git"
if "$MAKE" --bin "$STUB" --out "$OUT" --helpers "$D/h-link" >"$LOG" 2>&1; then bad "refuses a symbolic link as a helper"; else ok "refuses a symbolic link as a helper"; fi
mkdir -p "$D/h-noexec"; cp "$HELP/tadpole" "$HELP/tadpoled" "$HELP/git" "$D/h-noexec/"; chmod 644 "$D/h-noexec/tadpoled"
if "$MAKE" --bin "$STUB" --out "$OUT" --helpers "$D/h-noexec" >"$LOG" 2>&1; then bad "refuses a helper that is not executable"; else ok "refuses a helper that is not executable"; fi
if "$MAKE" --bin "$STUB" --out "$OUT" --helpers "$D/nope" >"$LOG" 2>&1; then bad "refuses a missing helpers folder"; else ok "refuses a missing helpers folder"; fi
if "$MAKE" --bin "$STUB" --out "$OUT" --identity "" >"$LOG" 2>&1; then bad "refuses an empty --identity"; else ok "refuses an empty --identity"; fi
eq "refusals left the existing bundle alone" "$(plist CFBundleShortVersionString)" "$BEFORE_ID"
check "existing bundle still verifies after refusals" codesign --verify --deep --strict "$APP"

if [ "$FAILS" -gt 0 ]; then
    echo "$FAILS check(s) failed" >&2
    exit 1
fi
echo "all checks passed"

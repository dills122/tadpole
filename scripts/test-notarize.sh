#!/usr/bin/env bash
# Checks for scripts/notarize.sh with a fake `xcrun` (notarytool and stapler): no network, no
# credentials, no Apple account. The fake records its arguments and answers from FAKE_STATUS.
# Needs macOS (ditto, plutil). Exits 1 on any mismatch.
#
#   scripts/test-notarize.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
NOTARIZE="$ROOT/scripts/notarize.sh"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
D="$(safe_tmp_dir notarize-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT
ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS"; exit 0; fi

FAKEBIN="$D/fakebin"; mkdir -p "$FAKEBIN"; export FAKE_LOG="$D/fake.log"
cat > "$FAKEBIN/xcrun" <<'FAKE'
#!/bin/bash
echo "xcrun $*" >> "$FAKE_LOG"
case "$1" in
    notarytool)
        case "$2" in
            submit)
                # The submitted file must exist when we are asked about it.
                [ -e "$3" ] || { echo "no such file $3" >&2; exit 1; }
                printf '{"id":"11111111-2222-3333-4444-555555555555","status":"%s","message":"x"}\n' "${FAKE_STATUS:-Accepted}"
                ;;
            log) echo '{"issues":[{"message":"fake issue","path":"Tadpole.app/x"}]}' ;;
        esac
        ;;
    stapler) [ "${FAKE_STAPLE_FAIL:-0}" = 1 ] && exit 65; exit 0 ;;
esac
exit 0
FAKE
chmod 755 "$FAKEBIN/xcrun"
run() { PATH="$FAKEBIN:$PATH" "$NOTARIZE" "$@" >"$D/out.log" 2>&1; }

mkdir -p "$D/Tadpole.app/Contents"; echo x > "$D/Tadpole.app/Contents/x"
echo img > "$D/Tadpole-1.dmg"
echo key > "$D/key.p8"

# Accepted: app is zipped for the upload, then stapled; credentials are the API key.
: > "$FAKE_LOG"
if run "$D/Tadpole.app" --key "$D/key.p8" --key-id KEYID123 --issuer ISSUER-ID; then ok "an accepted app exits 0"; else bad "an accepted app exits 0"; cat "$D/out.log" >&2; fi
if grep -q "notarytool submit .*\.zip .*--key $D/key.p8 --key-id KEYID123 --issuer ISSUER-ID .*--wait" "$FAKE_LOG"; then ok "the app was uploaded as a zip with the API key and --wait"; else bad "the app was uploaded as a zip with the API key and --wait"; cat "$FAKE_LOG" >&2; fi
eq "the app was stapled" "$(grep -c "stapler staple $D/Tadpole.app" "$FAKE_LOG")" "1"
eq "the staple was validated" "$(grep -c "stapler validate $D/Tadpole.app" "$FAKE_LOG")" "1"
eq "no temporary zip is left beside the app" "$(find "$D" -maxdepth 1 -name '*.zip' | wc -l | tr -d ' ')" "0"

# A disk image is uploaded as it is.
: > "$FAKE_LOG"
run "$D/Tadpole-1.dmg" --keychain-profile my-profile && ok "an accepted image exits 0" || bad "an accepted image exits 0"
if grep -q "notarytool submit $D/Tadpole-1.dmg --keychain-profile my-profile" "$FAKE_LOG"; then ok "the image was uploaded as it is, with the keychain profile"; else bad "the image was uploaded as it is, with the keychain profile"; fi
eq "the image was stapled" "$(grep -c "stapler staple $D/Tadpole-1.dmg" "$FAKE_LOG")" "1"

# Not accepted: exit 1, the log is fetched and shown, nothing is stapled.
: > "$FAKE_LOG"
if FAKE_STATUS=Invalid run "$D/Tadpole-1.dmg" --keychain-profile my-profile; then bad "an Invalid result fails"; else ok "an Invalid result fails"; fi
eq "the log was fetched" "$(grep -c "notarytool log 11111111-2222-3333-4444-555555555555" "$FAKE_LOG")" "1"
if grep -q "fake issue" "$D/out.log"; then ok "the issues are shown"; else bad "the issues are shown"; fi
eq "nothing was stapled" "$(grep -c "stapler staple" "$FAKE_LOG")" "0"

# A stapling failure fails.
if FAKE_STAPLE_FAIL=1 run "$D/Tadpole-1.dmg" --keychain-profile my-profile; then bad "a stapling failure fails"; else ok "a stapling failure fails"; fi

# Refusals.
if run "$D/nope.dmg" --keychain-profile p; then bad "a missing file is refused"; else ok "a missing file is refused"; fi
if run "$D/Tadpole-1.dmg"; then bad "no credentials is refused"; else ok "no credentials is refused"; fi
if run "$D/Tadpole-1.dmg" --key "$D/key.p8" --key-id K; then bad "an API key without an issuer is refused"; else ok "an API key without an issuer is refused"; fi
if run "$D/Tadpole-1.dmg" --keychain-profile p --key "$D/key.p8" --key-id K --issuer I; then bad "two credential kinds are refused"; else ok "two credential kinds are refused"; fi
refuses_fast() {
    local d="$1" pid rc; shift
    PATH="$FAKEBIN:$PATH" "$@" >/dev/null 2>&1 &
    pid=$!
    for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; bad "$d (it hung)"; return; fi
    wait "$pid"; rc=$?
    if [ "$rc" = 2 ]; then ok "$d"; else bad "$d (exit $rc, want 2)"; fi
}
refuses_fast "--keychain-profile with no value is refused" "$NOTARIZE" "$D/Tadpole-1.dmg" --keychain-profile
refuses_fast "--key with no value is refused" "$NOTARIZE" "$D/Tadpole-1.dmg" --key
refuses_fast "--key-id with no value is refused" "$NOTARIZE" "$D/Tadpole-1.dmg" --key-id
refuses_fast "--issuer with no value is refused" "$NOTARIZE" "$D/Tadpole-1.dmg" --issuer
echo hi > "$D/a.txt"; if run "$D/a.txt" --keychain-profile p; then bad "a file that is not an app or image is refused"; else ok "a file that is not an app or image is refused"; fi

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

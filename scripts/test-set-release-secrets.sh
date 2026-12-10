#!/usr/bin/env bash
# Test of the owner scripts scripts/set-p8.sh, set-p12.sh, set-release-secrets.sh and set-sparkle-key.sh. A FAKE `gh`
# stands in for GitHub (it records its command lines and what it was given on standard input); the files are made up
# here, with canary text in place of values. Nothing real is read: no key, no keychain, no network, no secret.
# Proves: no value is on any command line or in any output; a dry run sets nothing; the right names are set from the
# right input; a wrong password, a certificate without its key and a missing environment are refused.
#
#   scripts/test-set-release-secrets.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SB="$(safe_tmp_dir release-secrets-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }
command -v openssl >/dev/null 2>&1 || { echo "SKIP needs openssl"; exit 0; }
export HOME="$SB/home"; mkdir -p "$HOME"

FAKE="$SB/bin"; mkdir -p "$FAKE"
cat >"$FAKE/gh" <<'GH'
#!/bin/bash
# fake gh. Records every command line; `secret set NAME` also saves its standard input as $FAKE_DIR/secret.NAME
echo "gh $*" >>"$FAKE_DIR/argv.log"
case "$1 $2" in
  "auth status") exit 0 ;;
  "secret set") cat >"$FAKE_DIR/secret.$3"; exit "${FAKE_SET_RC:-0}" ;;
esac
if [ "$1" = api ]; then
  case "$*" in
    *"--jq .permissions.admin"*) echo true; exit 0 ;;
    *"--jq .id"*) echo 12345; exit 0 ;;
    *"/environments/release/secrets"*) ls "$FAKE_DIR" | sed -n 's/^secret\.//p'; exit 0 ;;
    *"-X PUT"*|*"-X POST"*) cat >/dev/null; echo "PUT $*" >>"$FAKE_DIR/puts.log"; exit 0 ;;
    *"/environments/release"*) [ -n "${FAKE_NO_ENV:-}" ] && ! [ -f "$FAKE_DIR/puts.log" ] && exit 1; exit 0 ;;
  esac
fi
exit 0
GH
chmod +x "$FAKE/gh"
export FAKE_DIR="$SB/fake"
reset() { rm -rf "$FAKE_DIR"; mkdir -p "$FAKE_DIR"; : >"$FAKE_DIR/argv.log"; unset FAKE_NO_ENV FAKE_SET_RC; }
run() { # run <stdin text> <script> args...: output to $SB/out
    local input="$1"; shift
    printf '%b' "$input" | PATH="$FAKE:$PATH" bash "$ROOT/scripts/$1" "${@:2}" >"$SB/out" 2>&1
}
names() { ls "$FAKE_DIR" | sed -n 's/^secret\.//p' | sort | tr '\n' ' '; }
nothing_leaked() { # nothing_leaked <canary>...: none of them is on a command line or in the output
    local c; for c in "$@"; do grep -q -F -e "$c" "$FAKE_DIR/argv.log" "$SB/out" && return 1; done; return 0
}

# --- set-p8 -------------------------------------------------------------------------------------------
CAN_P8="CANARYP8KEYBODY0123456789"
mkdir -p "$SB/f"; P8="$SB/f/AuthKey_ABCDE12345.p8"
printf -- '-----BEGIN PRIVATE KEY-----\n%s\n-----END PRIVATE KEY-----\n' "$CAN_P8" >"$P8"
reset; run "" set-p8.sh "$P8" --dry-run
if [ -z "$(names)" ] && grep -q 'dry run' "$SB/out" && nothing_leaked "$CAN_P8"; then ok "set-p8 --dry-run sets nothing and prints no key"; else bad "set-p8 dry run"; cat "$SB/out" >&2; fi
reset; run "" set-p8.sh "$P8"
if [ "$(names)" = "APPLE_NOTARY_KEY_ID APPLE_NOTARY_KEY_P8_BASE64 " ] && [ "$(cat "$FAKE_DIR/secret.APPLE_NOTARY_KEY_ID")" = ABCDE12345 ] \
   && [ "$(base64 -D <"$FAKE_DIR/secret.APPLE_NOTARY_KEY_P8_BASE64")" = "$(cat "$P8")" ] && nothing_leaked "$CAN_P8" "$(base64 <"$P8" | tr -d '\n')"; then ok "set-p8 sets the two secrets from the file (key id from its name) and leaks nothing"; else bad "set-p8 real run"; cat "$SB/out" >&2; fi
printf 'not a key\n' >"$SB/f/AuthKey_ZZZZZ11111.p8"; reset; run "" set-p8.sh "$SB/f/AuthKey_ZZZZZ11111.p8"
if [ -z "$(names)" ] && grep -q 'not an Apple .p8' "$SB/out"; then ok "set-p8 refuses a file that is not a key"; else bad "set-p8 bad file"; fi
reset; export FAKE_NO_ENV=1; run "" set-p8.sh "$P8"; unset FAKE_NO_ENV
if [ -z "$(names)" ] && grep -q "environment does not exist" "$SB/out"; then ok "set-p8 refuses when the environment is missing"; else bad "set-p8 no env"; fi

# --- set-p12 -------------------------------------------------------------------------------------------
CAN_PW="canary-pw-8a7f3c"
mkcert() { # mkcert <name> <subject>: a self-signed certificate and key
    openssl req -x509 -newkey rsa:2048 -nodes -keyout "$SB/f/$1.key" -out "$SB/f/$1.crt" -days 2 -subj "$2" >/dev/null 2>&1
}
mkcert good "/CN=Developer ID Application: Test (3DDR84M4JS)"; mkcert wrongteam "/CN=Developer ID Application: Test (AAAAAAAAAA)"
openssl pkcs12 -export -inkey "$SB/f/good.key" -in "$SB/f/good.crt" -out "$SB/f/good.p12" -passout "pass:$CAN_PW" >/dev/null 2>&1
openssl pkcs12 -export -nokeys -in "$SB/f/good.crt" -out "$SB/f/nokey.p12" -passout "pass:$CAN_PW" >/dev/null 2>&1
openssl pkcs12 -export -inkey "$SB/f/wrongteam.key" -in "$SB/f/wrongteam.crt" -out "$SB/f/wrongteam.p12" -passout "pass:$CAN_PW" >/dev/null 2>&1
reset; run "$CAN_PW\n" set-p12.sh "$SB/f/good.p12" --dry-run
if [ -z "$(names)" ] && grep -q 'dry run' "$SB/out" && nothing_leaked "$CAN_PW"; then ok "set-p12 --dry-run checks the file, sets nothing, prints no password"; else bad "set-p12 dry run"; cat "$SB/out" >&2; fi
reset; run "$CAN_PW\n" set-p12.sh "$SB/f/good.p12"
if [ "$(names)" = "APPLE_DEVELOPER_ID_CERT_P12_BASE64 APPLE_DEVELOPER_ID_CERT_PASSWORD " ] && [ "$(cat "$FAKE_DIR/secret.APPLE_DEVELOPER_ID_CERT_PASSWORD")" = "$CAN_PW" ] \
   && cmp -s <(base64 -D <"$FAKE_DIR/secret.APPLE_DEVELOPER_ID_CERT_P12_BASE64") "$SB/f/good.p12" && nothing_leaked "$CAN_PW"; then ok "set-p12 sets the two secrets from the file and the typed password, and leaks nothing"; else bad "set-p12 real run"; cat "$SB/out" >&2; fi
reset; run "wrong-password\n" set-p12.sh "$SB/f/good.p12"
if [ -z "$(names)" ] && grep -q 'does not open' "$SB/out"; then ok "set-p12 refuses a wrong password"; else bad "set-p12 wrong pw"; fi
reset; run "$CAN_PW\n" set-p12.sh "$SB/f/nokey.p12"
if [ -z "$(names)" ] && grep -q 'NOT the private key' "$SB/out"; then ok "set-p12 refuses a certificate without its private key"; else bad "set-p12 no key"; cat "$SB/out" >&2; fi
reset; run "$CAN_PW\n" set-p12.sh "$SB/f/wrongteam.p12"
if [ -z "$(names)" ] && grep -q 'not for team' "$SB/out"; then ok "set-p12 refuses another team's certificate"; else bad "set-p12 wrong team"; fi

# --- set-release-secrets --------------------------------------------------------------------------------
ISSUER="69a6de70-1111-2222-3333-444455556666"
ANS="ABCDE12345\n$ISSUER\n$P8\n$SB/f/good.p12\n$CAN_PW\n"
reset; run "$ANS" set-release-secrets.sh --dry-run
if [ -z "$(names)" ] && grep -q 'dry run' "$SB/out" && nothing_leaked "$CAN_PW" "$CAN_P8"; then ok "set-release-secrets --dry-run sets nothing and prints no value"; else bad "set-release-secrets dry run"; cat "$SB/out" >&2; fi
reset; run "$ANS" set-release-secrets.sh
SIX="APPLE_DEVELOPER_ID_CERT_P12_BASE64 APPLE_DEVELOPER_ID_CERT_PASSWORD APPLE_NOTARY_ISSUER_ID APPLE_NOTARY_KEY_ID APPLE_NOTARY_KEY_P8_BASE64 APPLE_TEAM_ID "
if [ "$(names)" = "$SIX" ] && [ "$(cat "$FAKE_DIR/secret.APPLE_TEAM_ID")" = 3DDR84M4JS ] && [ "$(cat "$FAKE_DIR/secret.APPLE_NOTARY_ISSUER_ID")" = "$ISSUER" ] \
   && nothing_leaked "$CAN_PW" "$CAN_P8"; then ok "set-release-secrets sets exactly the six names and leaks nothing"; else bad "set-release-secrets real run (got: $(names))"; cat "$SB/out" >&2; fi
reset; export FAKE_NO_ENV=1; run "$ANS" set-release-secrets.sh; unset FAKE_NO_ENV
if [ -z "$(names)" ] && grep -q -- '--create-environment' "$SB/out" && [ ! -f "$FAKE_DIR/puts.log" ]; then ok "set-release-secrets does not create the environment unless asked"; else bad "set-release-secrets env not created by default"; fi
reset; export FAKE_NO_ENV=1; run "$ANS" set-release-secrets.sh --create-environment; unset FAKE_NO_ENV
if [ "$(names)" = "$SIX" ] && grep -q 'environments/release' "$FAKE_DIR/puts.log"; then ok "set-release-secrets --create-environment makes it, then sets the six"; else bad "set-release-secrets --create-environment"; cat "$SB/out" >&2; fi

# --- set-sparkle-key --------------------------------------------------------------------------------------
KEYTXT="$(head -c32 /dev/urandom | base64)"; printf '%s\n' "$KEYTXT" >"$SB/f/sparkle.key"
reset; run "no\n" set-sparkle-key.sh --from-file "$SB/f/sparkle.key"
if [ -z "$(names)" ] && grep -q 'not confirmed' "$SB/out"; then ok "set-sparkle-key stops unless the owner types the confirmation"; else bad "set-sparkle-key no confirm"; fi
reset; run "I CONFIRM\n" set-sparkle-key.sh --from-file "$SB/f/sparkle.key" --dry-run
if [ -z "$(names)" ] && grep -q 'dry run' "$SB/out" && nothing_leaked "$KEYTXT"; then ok "set-sparkle-key --dry-run sets nothing and prints no key"; else bad "set-sparkle-key dry run"; cat "$SB/out" >&2; fi
reset; run "I CONFIRM\n" set-sparkle-key.sh --from-file "$SB/f/sparkle.key"
if [ "$(names)" = "SPARKLE_ED25519_PRIVATE_KEY " ] && [ "$(cat "$FAKE_DIR/secret.SPARKLE_ED25519_PRIVATE_KEY")" = "$KEYTXT" ] && nothing_leaked "$KEYTXT"; then ok "set-sparkle-key sets only the one secret, from the file, and leaks nothing"; else bad "set-sparkle-key real run"; cat "$SB/out" >&2; fi
printf 'not base64 !!\n' >"$SB/f/bad.key"; reset; run "I CONFIRM\n" set-sparkle-key.sh --from-file "$SB/f/bad.key"
if [ -z "$(names)" ] && grep -q 'does not look like' "$SB/out"; then ok "set-sparkle-key refuses a file that is not a key"; else bad "set-sparkle-key bad file"; fi
if ls "${TMPDIR:-/tmp}"/tadpole-sparkle-key.* >/dev/null 2>&1; then bad "set-sparkle-key left its temporary folder behind"; else ok "set-sparkle-key removes its temporary folder"; fi

# --- a failed upload must stop the script and never end in DONE (review finding on PR 619)
failing() { # failing <name> <stdin> <script> args...
    local name="$1" input="$2"; shift 2
    reset; export FAKE_SET_RC=1; run "$input" "$@"; local rc=$?; unset FAKE_SET_RC
    if [ "$rc" -ne 0 ] && grep -q 'refused to set' "$SB/out" && ! grep -q 'DONE' "$SB/out"; then ok "$name: a failed upload stops the script (exit $rc, no DONE)"; else bad "$name: a failed upload did not stop it (exit $rc)"; cat "$SB/out" >&2; fi
}
failing set-p8 "" set-p8.sh "$P8"
failing set-p12 "$CAN_PW\n" set-p12.sh "$SB/f/good.p12"
failing set-release-secrets "$ANS" set-release-secrets.sh
failing set-sparkle-key "I CONFIRM\n" set-sparkle-key.sh --from-file "$SB/f/sparkle.key"

# --- none of the four may put a value on a command line by construction
if grep -n -E 'gh secret set [A-Z_0-9]+ .*(--body|-b)' "$ROOT"/scripts/set-p8.sh "$ROOT"/scripts/set-p12.sh "$ROOT"/scripts/set-release-secrets.sh "$ROOT"/scripts/set-sparkle-key.sh; then bad "a script passes a secret with --body"; else ok "no script passes a secret with --body"; fi

[ "$FAILS" -eq 0 ] && { echo "all checks passed"; exit 0; }
echo "$FAILS check(s) failed" >&2
exit 1

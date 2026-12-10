#!/usr/bin/env bash
# Checks for scripts/sparkle-keygen.sh with a FAKE generate_keys: no keychain, no real key, no network. The fake would
# print a made-up "private key" if the script ever showed what generate_keys says in its default mode; the test checks
# that the script prints only the public key, writes only a public file, and never asks for an export.
#
#   scripts/test-sparkle-keygen.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
FAILS=0
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
# shellcheck source=lib-fake-sparkle.sh
. "$ROOT/scripts/lib-fake-sparkle.sh"
D="$(safe_tmp_dir sparkle-keygen-test)" || exit 2
trap 'safe_rm_rf "$D"' EXIT
ok() { echo "PASS: $1"; }
bad() { echo "FAIL: $1" >&2; FAILS=$((FAILS + 1)); }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got '$2', want '$3'"; fi; }
if [ "$(uname -s)" != "Darwin" ]; then echo "SKIP: needs macOS"; exit 0; fi

PUB="$(fake_public_key)"
CANARY="CANARY-PRIVATE-KEY-DO-NOT-PRINT-9d2e"
mkdir -p "$D/bin"
cat > "$D/bin/generate_keys" <<'FAKE'
#!/bin/bash
echo "generate_keys $*" >> "$FAKE_LOG"
case "${1:-}" in
    -p) [ "${FAKE_NO_PUB:-0}" = 1 ] && exit 1; printf '%s\n' "${FAKE_PUB:-}"; exit 0 ;;
    -x | -f) echo "export asked: $*" >> "$FAKE_LOG"; exit 0 ;;
esac
# Default mode: the real tool prints the public key and how to use it. This fake also "leaks" a canary, to prove the script hides it.
echo "A key already exists. Private key: $FAKE_CANARY"
echo "SUPublicEDKey: $FAKE_PUB"
echo "private $FAKE_CANARY" >&2
[ "${FAKE_FAIL:-0}" = 1 ] && exit 1
exit 0
FAKE
chmod 755 "$D/bin/generate_keys"
export FAKE_LOG="$D/fake.log" FAKE_CANARY="$CANARY" FAKE_PUB="$PUB" TADPOLE_SPARKLE_BIN="$D/bin"

# A scratch copy of the repo's script area, so --write changes only a throwaway key file.
mkdir -p "$D/repo/scripts"
cp "$ROOT/scripts/sparkle-keygen.sh" "$ROOT/scripts/lib-sparkle.sh" "$ROOT/scripts/sparkle-public-key.txt" "$D/repo/scripts/"
K="$D/repo/scripts/sparkle-keygen.sh"

: > "$FAKE_LOG"
OUT="$("$K" 2>&1)"; rc=$?
eq "a plain run exits 0" "$rc" "0"
case "$OUT" in *"$PUB"*) ok "it prints the public key" ;; *) bad "it prints the public key" ;; esac
case "$OUT" in *"$CANARY"*) bad "it never prints what generate_keys says (the canary leaked)" ;; *) ok "it never prints what generate_keys says (no canary)" ;; esac
# Wording changed on purpose (owner decision X5, 2026-12-10): the backup and the GitHub secret are made by set-sparkle-key.sh, not by hand.
case "$OUT" in *"scripts/set-sparkle-key.sh --backup-to"*) ok "it points the owner to set-sparkle-key.sh for the offline backup and the secret" ;; *) bad "it points the owner to set-sparkle-key.sh for the backup" ;; esac
case "$OUT" in *"private-key"*"~/Desktop"*) bad "it must not tell the owner to export the key to the Desktop any more" ;; *) ok "it no longer suggests a plain export to the Desktop" ;; esac
eq "it never runs an export itself" "$(grep -c 'export asked' "$FAKE_LOG")" "0"
eq "it asked generate_keys for the public key only with -p" "$(grep '^generate_keys' "$FAKE_LOG" | grep -c -- ' -p$')" "1"
eq "without --write the public key file is untouched" "$(grep -c "$PUB" "$D/repo/scripts/sparkle-public-key.txt")" "0"

OUT="$("$K" --write 2>&1)"; rc=$?
eq "--write exits 0" "$rc" "0"
eq "  ...the key file now holds the public key" "$(sed -e '/^#/d' -e '/^[[:space:]]*$/d' "$D/repo/scripts/sparkle-public-key.txt")" "$PUB"
eq "  ...and keeps its comment lines" "$(grep -c '^# ' "$D/repo/scripts/sparkle-public-key.txt" | awk '{print ($1 > 3) ? "yes" : "no"}')" "yes"
eq "  ...and holds no private key" "$(grep -c "$CANARY" "$D/repo/scripts/sparkle-public-key.txt")" "0"
. "$D/repo/scripts/lib-sparkle.sh"
eq "  ...and the build scripts read that key back" "$(sparkle_public_key "$D/repo")" "$PUB"
# Run twice: the same key, not duplicated.
"$K" --write >/dev/null 2>&1
eq "a second --write leaves exactly one key line" "$(sed -e '/^#/d' -e '/^[[:space:]]*$/d' "$D/repo/scripts/sparkle-public-key.txt" | wc -l | tr -d ' ')" "1"

: > "$FAKE_LOG"; BEFORE="$(cat "$D/repo/scripts/sparkle-public-key.txt")"
OUT="$("$K" --dry-run --write 2>&1)"; rc=$?
eq "--dry-run exits 0" "$rc" "0"
eq "  ...and runs nothing" "$(grep -c '^generate_keys' "$FAKE_LOG")" "0"
eq "  ...and changes nothing" "$(cat "$D/repo/scripts/sparkle-public-key.txt")" "$BEFORE"

# Failures are plain and write nothing.
cp "$ROOT/scripts/sparkle-public-key.txt" "$D/repo/scripts/sparkle-public-key.txt"
OUT="$(FAKE_FAIL=1 "$K" --write 2>&1)"; rc=$?
if [ "$rc" = 1 ] && printf '%s' "$OUT" | grep -q "did not finish" && ! printf '%s' "$OUT" | grep -q "$CANARY"; then ok "a generate_keys failure stops, says what to do, and shows no secret"; else bad "a generate_keys failure stops plainly (exit $rc)"; fi
OUT="$(FAKE_PUB="not-a-key" "$K" --write 2>&1)"; rc=$?
if [ "$rc" = 1 ] && printf '%s' "$OUT" | grep -q "does not look like a public key"; then ok "something that is not a public key is refused"; else bad "something that is not a public key is refused (exit $rc)"; fi
eq "  ...and the key file was not changed by the failures" "$(grep -c "$PUB" "$D/repo/scripts/sparkle-public-key.txt")" "0"
OUT="$(TADPOLE_SPARKLE_BIN="$D/nope" "$K" 2>&1)"; rc=$?
if [ "$rc" = 1 ] && printf '%s' "$OUT" | grep -q "swift package resolve"; then ok "missing Sparkle tools: it says how to fetch them"; else bad "missing Sparkle tools: it says how to fetch them (exit $rc)"; fi
"$K" --bogus >/dev/null 2>&1; eq "an unknown option is refused (exit 2)" "$?" "2"

# Text checks over the script itself.
hasnt() { if grep -q -- "$2" "$3"; then bad "$1 ('$2' is in $3)"; else ok "$1"; fi; }
if grep -v 'echo\|^#' "$ROOT/scripts/sparkle-keygen.sh" | grep -q '"\$GK" -[xf]\|--ed-key-file'; then bad "the script never runs an export or import of the private key"; else ok "the script never runs an export or import of the private key"; fi
hasnt "the script does not call git or gh" '\bgit \|\bgh ' "$ROOT/scripts/sparkle-keygen.sh"
hasnt "the script does not use the network" 'curl\|wget' "$ROOT/scripts/sparkle-keygen.sh"

if [ "$FAILS" -gt 0 ]; then echo "$FAILS check(s) failed" >&2; exit 1; fi
echo "all checks passed"

#!/usr/bin/env bash
# OWNER SCRIPT, run once, by you, in Terminal. Sets two GitHub secrets in the "release" environment:
# APPLE_NOTARY_KEY_P8_BASE64 and APPLE_NOTARY_KEY_ID  (docs/release.md, "Release in CI").
#
#   bash scripts/set-p8.sh /path/to/AuthKey_XXXXXXXXXX.p8        (or no path: drag the file into the window)
#   bash scripts/set-p8.sh /path/to/AuthKey_XXXXXXXXXX.p8 --dry-run     (checks only; changes nothing)
#
# WHAT YOU DO:   (1) have the App Store Connect API key file (.p8) from checklist Part 3;
#                (2) the environment "release" must exist (docs/release.md, "One-time setup" step 1);
#                (3) run this and give it the file. About 2 minutes [unverified].
# WHAT IT DOES:  checks gh is signed in and the environment exists, checks the file looks like a .p8, reads the Key ID
#                from the file name, then sets the two secrets. It prints only names and the Key ID.
# NEVER:         prints, logs or echoes the key; puts it on a command line (it goes through a pipe into
#                `gh secret set`, which reads standard input); writes a copy of it anywhere; touches your keychain.
set -euo pipefail
REPO="dills122/tadpole"; ENVNAME="release"
DRY=0; ARGS=()
for a in "$@"; do if [ "$a" = "--dry-run" ]; then DRY=1; else ARGS+=("$a"); fi; done
P8="${ARGS[0]:-}"
if [ -z "$P8" ]; then read -r -p "Drag the .p8 file into this window, then press Enter: " P8; fi
# clean up what drag-and-drop adds: quotes, backslashes before spaces, spaces at the ends
P8="${P8//\\ / }"; P8="${P8#\'}"; P8="${P8%\'}"; P8="${P8#\"}"; P8="${P8%\"}"
P8="$(printf '%s' "$P8" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
case "$P8" in "~/"*) P8="$HOME/${P8#\~/}";; esac

die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }
# Sets one secret from standard input. A failed upload STOPS the script: a missing secret must never end in "DONE".
put_secret() {
  if gh secret set "$1" --env "$ENVNAME" --repo "$REPO" >/dev/null; then echo "set $1"; else die "GitHub refused to set $1 (nothing more was set). Check 'gh auth status' and that you may write secrets for $REPO, then run this again."; fi
}
command -v gh >/dev/null || die "the gh command is not installed"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (run: gh auth login)"
[ -f "$P8" ] || die "I cannot find a file at: $P8"
head -c 60 "$P8" | grep -q "BEGIN PRIVATE KEY" || die "that file is not an Apple .p8 key (it should start with BEGIN PRIVATE KEY)"

NAME="$(basename "$P8")"
KEY_ID="$(printf '%s' "$NAME" | sed -En 's/^AuthKey_([A-Za-z0-9]{10}).*\.p8$/\1/p')"
if [ -z "$KEY_ID" ]; then
  echo "I could not read a Key ID from the file name ($NAME)."
  read -r -p "Type the 10-character Key ID from App Store Connect: " KEY_ID
fi
printf '%s' "$KEY_ID" | grep -Eq '^[A-Za-z0-9]{10}$' || die "a Key ID is exactly 10 letters/digits; got: $KEY_ID"
KEY_ID="$(printf '%s' "$KEY_ID" | tr '[:lower:]' '[:upper:]')"

gh api "repos/$REPO/environments/$ENVNAME" >/dev/null 2>&1 || die "the '$ENVNAME' environment does not exist on $REPO. Make it first (docs/release.md, 'One-time setup', step 1)."

echo "Key file : $NAME"
echo "Key ID   : $KEY_ID"
echo "Target   : $REPO, environment '$ENVNAME'"
if [ "$DRY" = 1 ]; then echo "(dry run) would set APPLE_NOTARY_KEY_P8_BASE64 and APPLE_NOTARY_KEY_ID. Nothing changed."; exit 0; fi

base64 -i "$P8" | tr -d '\n' | put_secret APPLE_NOTARY_KEY_P8_BASE64 || exit 1
printf '%s' "$KEY_ID" | put_secret APPLE_NOTARY_KEY_ID || exit 1

echo; echo "Secrets now in the '$ENVNAME' environment (names only):"
gh api "repos/$REPO/environments/$ENVNAME/secrets" --jq '.secrets[].name' | sort | sed 's/^/  /'
echo; echo "DONE with the Apple key. The issuer ID and the certificate are separate: scripts/set-release-secrets.sh and scripts/set-p12.sh."

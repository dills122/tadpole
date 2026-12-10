#!/usr/bin/env bash
# OWNER SCRIPT, run once, by you, in Terminal. Sets two GitHub secrets in the "release" environment:
# APPLE_DEVELOPER_ID_CERT_P12_BASE64 and APPLE_DEVELOPER_ID_CERT_PASSWORD  (docs/release.md, "Release in CI").
#
#   bash scripts/set-p12.sh /path/to/tadpole-developer-id.p12      (or no path: drag the file into the window)
#   bash scripts/set-p12.sh /path/to/file.p12 --dry-run            (checks only; changes nothing)
#
# WHAT YOU DO:   (1) export the Developer ID Application certificate AND its private key from Keychain Access as a .p12
#                    with a password you choose (checklist Part 2) [about 3 minutes, unverified];
#                (2) the environment "release" must exist (docs/release.md, "One-time setup" step 1);
#                (3) run this, give it the file, and type the password at the hidden prompt. About 2 minutes [unverified].
#                (4) delete the .p12 afterwards (or keep it only in your password manager).
# WHAT IT DOES:  checks the password opens the file and that it holds a Developer ID Application certificate for the
#                team below AND the private key, then sets the two secrets. It prints only names.
# NEVER:         prints, logs or echoes the file or the password; puts either on a command line (the file and the
#                password go through pipes into `gh secret set`; OpenSSL reads the password from an environment
#                variable, `-passin env:`); writes a copy anywhere; touches your keychain.
set -euo pipefail
REPO="dills122/tadpole"; ENVNAME="release"; TEAM="3DDR84M4JS"
DRY=0; ARGS=()
for a in "$@"; do if [ "$a" = "--dry-run" ]; then DRY=1; else ARGS+=("$a"); fi; done
P12="${ARGS[0]:-}"
if [ -z "$P12" ]; then read -r -p "Drag the .p12 file into this window, then press Enter: " P12; fi
P12="${P12//\\ / }"; P12="${P12#\'}"; P12="${P12%\'}"; P12="${P12#\"}"; P12="${P12%\"}"
P12="$(printf '%s' "$P12" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
case "$P12" in "~/"*) P12="$HOME/${P12#\~/}";; esac

die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }
# Sets one secret from standard input. A failed upload STOPS the script: a missing secret must never end in "DONE".
put_secret() {
  if gh secret set "$1" --env "$ENVNAME" --repo "$REPO" >/dev/null; then echo "set $1"; else die "GitHub refused to set $1 (nothing more was set). Check 'gh auth status' and that you may write secrets for $REPO, then run this again."; fi
}
command -v gh >/dev/null || die "the gh command is not installed"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (run: gh auth login)"
[ -f "$P12" ] || die "I cannot find a file at: $P12"
gh api "repos/$REPO/environments/$ENVNAME" >/dev/null 2>&1 || die "the '$ENVNAME' environment does not exist on $REPO. Make it first (docs/release.md, 'One-time setup', step 1)."

if [ "${P12_PASS+x}" != x ]; then read -r -s -p "The .p12 password (typing is hidden): " P12_PASS; echo; fi
[ -n "$P12_PASS" ] || die "the password was empty"
export P12_PASS

try() { openssl pkcs12 "$@" -in "$P12" -passin env:P12_PASS 2>/dev/null; }
# Newer OpenSSL needs -legacy for the old encryption macOS uses when it exports a .p12
if   try -nokeys >/dev/null;           then LEG=""
elif try -legacy -nokeys >/dev/null;   then LEG="-legacy"
else die "that password does not open this .p12 file (or it is not a .p12). Re-export it and set the password again."; fi

CERTS="$(openssl pkcs12 $LEG -in "$P12" -passin env:P12_PASS -nokeys 2>/dev/null | openssl x509 -noout -subject 2>/dev/null || true)"
printf '%s' "$CERTS" | grep -q "Developer ID Application" || die "this .p12 does not contain a Developer ID Application certificate. In Keychain Access select the Developer ID Application certificate AND its private key before exporting."
printf '%s' "$CERTS" | grep -q "$TEAM" || die "the certificate in this file is not for team $TEAM"
openssl pkcs12 $LEG -in "$P12" -passin env:P12_PASS -nocerts -nodes 2>/dev/null | grep -q "PRIVATE KEY" \
  || die "this .p12 has the certificate but NOT the private key. Re-export: select the certificate and the key under it together, then File > Export Items."

echo "File        : $(basename "$P12")"
echo "Certificate : Developer ID Application, team $TEAM (private key present, password works)"
echo "Target      : $REPO, environment '$ENVNAME'"
if [ "$DRY" = 1 ]; then echo "(dry run) would set APPLE_DEVELOPER_ID_CERT_P12_BASE64 and APPLE_DEVELOPER_ID_CERT_PASSWORD. Nothing changed."; unset P12_PASS; exit 0; fi

base64 -i "$P12" | tr -d '\n' | put_secret APPLE_DEVELOPER_ID_CERT_P12_BASE64 || exit 1
printf '%s' "$P12_PASS" | put_secret APPLE_DEVELOPER_ID_CERT_PASSWORD || exit 1
unset P12_PASS

echo; echo "Secrets now in the '$ENVNAME' environment (names only):"
gh api "repos/$REPO/environments/$ENVNAME/secrets" --jq '.secrets[].name' | sort | sed 's/^/  /'
echo; echo "DONE with the certificate. Now delete the .p12 file (or keep it only in your password manager)."

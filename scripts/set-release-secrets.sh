#!/usr/bin/env bash
# OWNER SCRIPT, run once, by you, in Terminal: sets the SIX Apple signing secrets in the GitHub environment "release"
# (docs/release.md, "Release in CI"). The separate, optional update-key secret is scripts/set-sparkle-key.sh.
#
#   bash scripts/set-release-secrets.sh [--dry-run] [--create-environment]
#
# WHAT YOU DO, in order (about 15 minutes in all, mostly finding the values [unverified]):
#   1. Have ready: the Key ID and Issuer ID of the App Store Connect API key, its .p8 file (checklist Part 3), and the
#      Developer ID Application certificate with its private key exported as a .p12 with a password (checklist Part 2).
#   2. The environment "release" must exist, with you as required reviewer and deployments limited to v* tags
#      (docs/release.md, "One-time setup", step 1: a few clicks). If you would rather let this script make it, add
#      --create-environment (it makes one documented call, "Create or update an environment", and one tag rule).
#   3. Run this script. It asks for the values, checks them (the .p12 must open with the password, hold a Developer ID
#      Application certificate for the team below and its private key; the .p8 must look like a key), then sets:
#        APPLE_DEVELOPER_ID_CERT_P12_BASE64   APPLE_DEVELOPER_ID_CERT_PASSWORD   APPLE_TEAM_ID
#        APPLE_NOTARY_KEY_P8_BASE64           APPLE_NOTARY_KEY_ID                 APPLE_NOTARY_ISSUER_ID
#   4. Delete the .p12 and .p8 from the Desktop (or keep them only in your password manager).
#   Alternatives: scripts/set-p8.sh and scripts/set-p12.sh set two secrets each (then only the Team ID and the Issuer ID
#   are left, which you can type into Settings, Environments, release, by hand).
# NEVER: prints, logs or echoes a secret; puts one on a command line (values go through pipes into `gh secret set`, which
#   reads standard input; OpenSSL reads the password from an environment variable); writes a copy anywhere; touches your
#   keychain. It prints only secret NAMES. --dry-run changes nothing at all.
set -euo pipefail

REPO="dills122/tadpole"
ENVNAME="release"
TEAM_ID="3DDR84M4JS"
DRY=0; CREATE=0
for a in "$@"; do
  case "$a" in
    --dry-run) DRY=1 ;;
    --create-environment) CREATE=1 ;;
    *) printf 'unknown argument: %s\n' "$a" >&2; exit 2 ;;
  esac
done

say()  { printf '\n== %s\n' "$*"; }
die()  { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }

command -v gh >/dev/null || die "the gh command is not installed"
gh auth status >/dev/null 2>&1 || die "gh is not logged in: run 'gh auth login' first"
gh api "repos/$REPO" --jq .permissions.admin 2>/dev/null | grep -q true || die "your GitHub login is not an admin of $REPO"

say "1. Your values (typed here, stay on this Mac)"
read -r -p "Notarization Key ID (10 characters): " KEY_ID
read -r -p "Notarization Issuer ID (a long ID with dashes): " ISSUER_ID
read -r -p "Path to the .p8 file (drag it into this window): " P8_PATH
P8_PATH="${P8_PATH//\'/}"; P8_PATH="${P8_PATH# }"; P8_PATH="${P8_PATH% }"
read -r -p "Path to the .p12 file (drag it into this window): " P12_PATH
P12_PATH="${P12_PATH//\'/}"; P12_PATH="${P12_PATH# }"; P12_PATH="${P12_PATH% }"
read -r -s -p "The .p12 password (hidden): " P12_PASS; echo

[ -n "$KEY_ID" ] && [ -n "$ISSUER_ID" ] && [ -n "$P12_PASS" ] || die "a value was empty"
[ -f "$P8_PATH" ]  || die "no file at: $P8_PATH"
[ -f "$P12_PATH" ] || die "no file at: $P12_PATH"
printf '%s' "$KEY_ID" | grep -Eq '^[A-Z0-9]{10}$' || die "a Key ID is 10 letters/digits; check it"
printf '%s' "$ISSUER_ID" | grep -Eq '^[0-9a-fA-F-]{36}$' || die "an Issuer ID looks like 69a6de70-xxxx-xxxx-xxxx-xxxxxxxxxxxx; check it"
head -c 40 "$P8_PATH" | grep -q "BEGIN PRIVATE KEY" || die "that .p8 file does not look like an Apple key file"
# the .p12 must open with the password you typed, and hold the right certificate and its key (checked before anything is sent)
export P12_PASS
LEG=""
if ! openssl pkcs12 -in "$P12_PATH" -passin env:P12_PASS -noout >/dev/null 2>&1; then
  openssl pkcs12 -legacy -in "$P12_PATH" -passin env:P12_PASS -noout >/dev/null 2>&1 \
    && LEG="-legacy" || die "the .p12 password does not open that file"
fi
CERTS="$(openssl pkcs12 $LEG -in "$P12_PATH" -passin env:P12_PASS -nokeys 2>/dev/null | openssl x509 -noout -subject 2>/dev/null || true)"
printf '%s' "$CERTS" | grep -q "Developer ID Application" || die "the .p12 has no Developer ID Application certificate"
printf '%s' "$CERTS" | grep -q "$TEAM_ID" || die "the certificate in the .p12 is not for team $TEAM_ID"
openssl pkcs12 $LEG -in "$P12_PATH" -passin env:P12_PASS -nocerts -nodes 2>/dev/null | grep -q "PRIVATE KEY" \
  || die "the .p12 has the certificate but not its private key; export both together"

say "2. The '$ENVNAME' environment"
if gh api "repos/$REPO/environments/$ENVNAME" >/dev/null 2>&1; then
  echo "  it exists"
elif [ "$CREATE" = 1 ]; then
  MYID="$(gh api user --jq .id)"
  BODY="$(printf '{"wait_timer":0,"prevent_self_review":false,"reviewers":[{"type":"User","id":%s}],"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' "$MYID")"
  if [ "$DRY" = 1 ]; then
    echo "  (dry run) would create '$ENVNAME' with you (id $MYID) as the required reviewer and allow only tags matching v*"
  else
    printf '%s' "$BODY" | gh api -X PUT "repos/$REPO/environments/$ENVNAME" --input - >/dev/null
    printf '{"name":"v*","type":"tag"}' | gh api -X POST "repos/$REPO/environments/$ENVNAME/deployment-branch-policies" --input - >/dev/null 2>&1 || echo "  (the v* tag rule may already exist: fine)"
    echo "  made, you are the required reviewer, tags v* only"
  fi
else
  die "the '$ENVNAME' environment does not exist on $REPO. Make it by hand (docs/release.md, 'One-time setup', step 1), or run this again with --create-environment."
fi

say "3. Set the six environment secrets (values are not shown)"
setsecret() { # name, then the value on stdin
  if [ "$DRY" = 1 ]; then cat >/dev/null; echo "  (dry run) would set $1"; return 0; fi
  if gh secret set "$1" --env "$ENVNAME" --repo "$REPO" >/dev/null; then echo "  set $1"; else echo "STOP: GitHub refused to set $1 (nothing more was set). Check 'gh auth status' and your rights on $REPO, then run this again." >&2; return 1; fi
}
printf '%s' "$TEAM_ID"   | setsecret APPLE_TEAM_ID || exit 1
printf '%s' "$KEY_ID"    | setsecret APPLE_NOTARY_KEY_ID || exit 1
printf '%s' "$ISSUER_ID" | setsecret APPLE_NOTARY_ISSUER_ID || exit 1
printf '%s' "$P12_PASS"  | setsecret APPLE_DEVELOPER_ID_CERT_PASSWORD || exit 1
base64 -i "$P12_PATH" | tr -d '\n' | setsecret APPLE_DEVELOPER_ID_CERT_P12_BASE64 || exit 1
base64 -i "$P8_PATH"  | tr -d '\n' | setsecret APPLE_NOTARY_KEY_P8_BASE64 || exit 1
unset P12_PASS KEY_ID ISSUER_ID

say "4. Check (names only; GitHub never shows values)"
if [ "$DRY" = 1 ]; then echo "  (dry run) nothing changed"; else
  gh api "repos/$REPO/environments/$ENVNAME/secrets" --jq '.secrets[].name' | sort | sed 's/^/  /'
  echo; echo "  Environment settings:"
  gh api "repos/$REPO/environments/$ENVNAME" --jq '"  reviewers: \([.protection_rules[]?|select(.type=="required_reviewers")|.reviewers[]?.reviewer.login]|join(", "))  | custom tag/branch rules: \(.deployment_branch_policy.custom_branch_policies)"'
fi

cat <<'EOT'

DONE. Now:
  * Move the .p12 and .p8 files into your password manager, or delete them from the Desktop.
  * Optional, only once you have decided the update key may live in GitHub: scripts/set-sparkle-key.sh
  * Tell the orchestrator: "environment and six secrets are in place".
EOT

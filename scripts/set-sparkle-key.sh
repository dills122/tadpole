#!/usr/bin/env bash
# OWNER SCRIPT. ONLY AFTER THE OWNER CONFIRMS that the Sparkle update signing key may be stored as a GitHub secret.
# (Owner answer 2 of 2026-12-09 said the key never leaves your keychain; decision X5 of 2026-12-10 asked CI to sign the
# update feed, and whether the key may be a GitHub secret is PENDING your confirmation: docs/brief.md.) Without this
# secret the release workflow still builds, signs and notarizes; it only skips the update feed entry.
#
#   bash scripts/set-sparkle-key.sh [--from-file FILE] [--dry-run]
#
# What it does: sets ONE secret, SPARKLE_ED25519_PRIVATE_KEY, in the GitHub environment "release" (never a repository
# secret). The key comes from your own offline backup file (the one `generate_keys -x` writes; checklist Part 11), or,
# with no --from-file, from your login keychain through Sparkle's own tool (macOS asks you to allow it), written to a
# private temporary folder that is deleted when the script ends.
#
# WHAT YOU DO (about 3 minutes [unverified]): decide yes; run this; type the word shown to confirm; allow the keychain
# prompt if it appears. To undo: delete the secret in Settings, Environments, release (the key stays in your keychain).
# NEVER: prints, logs or echoes the key; puts it on a command line (it goes through a pipe into `gh secret set`, which reads
# standard input); keeps a copy (the temporary folder is removed on exit, also on an error or Ctrl-C).
set -euo pipefail
REPO="dills122/tadpole"; ENVNAME="release"
DRY=0; FROM=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1; shift ;;
    --from-file) [ $# -ge 2 ] || { echo "--from-file needs a path" >&2; exit 2; }; FROM="$2"; shift 2 ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done
die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

cat <<'EOT'
You are about to copy the update signing key into GitHub's secret store. Anyone who can run the release workflow in the
'release' environment (only you, once you approve a run) could then sign an update the installed apps accept.
EOT
read -r -p "Type  I CONFIRM  to go on (anything else stops): " ANSWER
[ "$ANSWER" = "I CONFIRM" ] || die "not confirmed; nothing was changed"

command -v gh >/dev/null || die "the gh command is not installed"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (run: gh auth login)"
gh api "repos/$REPO/environments/$ENVNAME" >/dev/null 2>&1 || die "the '$ENVNAME' environment does not exist on $REPO (docs/release.md, 'One-time setup', step 1)."

TMP="$(mktemp -d "${TMPDIR:-/tmp}/tadpole-sparkle-key.XXXXXX")"; chmod 700 "$TMP"
trap 'rm -rf "$TMP"' EXIT INT TERM
KEYFILE="$TMP/key"
if [ -n "$FROM" ]; then
  [ -f "$FROM" ] || die "no file at: $FROM"
  umask 077; cat "$FROM" > "$KEYFILE"
else
  GK="$HERE/app/.build/artifacts/sparkle/Sparkle/bin/generate_keys"
  [ -x "$GK" ] || die "Sparkle's generate_keys is not at $GK. Run: (cd app && swift package resolve)   or pass your backup with --from-file"
  umask 077; "$GK" -x "$KEYFILE" >/dev/null 2>&1 || die "Sparkle could not export the key from your keychain (did you allow it?)"
fi
# Shape only: text of base64 characters that decodes to at least 32 bytes. The length is the only thing printed.
tr -d '[:space:]' < "$KEYFILE" > "$KEYFILE.clean"
grep -Eq '^[A-Za-z0-9+/]+=*$' "$KEYFILE.clean" || die "that does not look like a Sparkle key file (base64 text)"
LEN="$(base64 -D < "$KEYFILE.clean" 2>/dev/null | wc -c | tr -d ' ')"
[ "$LEN" -ge 32 ] || die "the key decodes to $LEN bytes; an EdDSA key is at least 32"
echo "Key file shape ok ($LEN bytes). Target: $REPO, environment '$ENVNAME', secret SPARKLE_ED25519_PRIVATE_KEY"
echo "(The release workflow checks the key against the public key committed in scripts/sparkle-public-key.txt and refuses a mismatch.)"
if [ "$DRY" = 1 ]; then echo "(dry run) would set SPARKLE_ED25519_PRIVATE_KEY. Nothing changed."; exit 0; fi
if gh secret set SPARKLE_ED25519_PRIVATE_KEY --env "$ENVNAME" --repo "$REPO" < "$KEYFILE.clean" >/dev/null; then echo "set SPARKLE_ED25519_PRIVATE_KEY"; else die "GitHub refused to set SPARKLE_ED25519_PRIVATE_KEY; nothing was set. Check 'gh auth status' and that you may write secrets for $REPO, then run this again."; fi
echo; echo "Secrets now in the '$ENVNAME' environment (names only):"
gh api "repos/$REPO/environments/$ENVNAME/secrets" --jq '.secrets[].name' | sort | sed 's/^/  /'
echo; echo "DONE. The temporary copy is removed when this script ends. Tell the orchestrator the update key is in place."

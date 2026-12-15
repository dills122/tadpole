#!/usr/bin/env bash
# OWNER SCRIPT, run once, by you, in Terminal. Puts the Sparkle update signing key into the GitHub secret
# SPARKLE_ED25519_PRIVATE_KEY of the protected environment "release", and makes your OFFLINE backup of it on the way.
# (Owner decision 2026-12-10, docs/brief.md X5: the key MAY live there; you keep the offline backup.)
#
#   bash scripts/set-sparkle-key.sh --backup-to /Volumes/BACKUP-DISK-1 --backup-to /Volumes/BACKUP-DISK-2 [--dry-run]
#   bash scripts/set-sparkle-key.sh --already-backed-up          (you already made your offline backups yourself)
#   bash scripts/set-sparkle-key.sh --backup-to ... --from-file FILE     (take the key from a file you hold, not the keychain)
#
# ORDER, ONCE (docs/release.md, "The update key: made once, kept offline, loaded once"):
#   1. bash scripts/sparkle-keygen.sh --write       makes the key in your login keychain, prints and commits only the PUBLIC half
#   2. this script                                  exports it into a private temporary folder (mode 0700; file 0600), copies it to
#                                                   each backup disk you name, checks the copy, loads it into the secret, and
#                                                   removes the temporary folder before it ends (also on an error or Ctrl-C)
#   3. you: put each backup disk away (below) and write down the three things listed below
#
# WHAT IT REFUSES (nothing is changed when it refuses): no real public key committed yet; a key that is not the one
#   whose public half is committed in scripts/sparkle-public-key.txt (a wrong key means no in-app update for ever);
#   a backup place that is on your own disk (the same disk as your home folder), in iCloud, Dropbox, OneDrive, Google Drive
#   or any "CloudStorage" folder, or inside a Git checkout; no backup named at all (say --already-backed-up if you did it).
# NEVER: prints, logs or echoes the key; puts it on a command line (it goes by file redirect into `gh secret set`, which
#   reads standard input); sends it anywhere except that one secret and the disks you named.
set -euo pipefail
REPO="dills122/tadpole"; ENVNAME="release"
DRY=0; FROM=""; BACKED=0; BACKUPS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1; shift ;;
    --already-backed-up) BACKED=1; shift ;;
    --from-file) [ $# -ge 2 ] || { echo "--from-file needs a path" >&2; exit 2; }; FROM="$2"; shift 2 ;;
    --backup-to) [ $# -ge 2 ] || { echo "--backup-to needs a folder on a backup disk" >&2; exit 2; }; BACKUPS+=("$2"); shift 2 ;;
    -h|--help) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done
die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"

[ "${#BACKUPS[@]}" -gt 0 ] || [ "$BACKED" = 1 ] || die "name where the offline backup goes (--backup-to /Volumes/<a backup disk>, once per disk; two disks are advised), or say --already-backed-up if you made your backups yourself."
COMMITTED="$(sparkle_public_key "$HERE")"
sparkle_key_is_real "$COMMITTED" || die "no real update public key is committed yet (scripts/sparkle-public-key.txt holds the placeholder). Run first: bash scripts/sparkle-keygen.sh --write, and commit that file."

# --- backup places: checked before anything is exported
dev_of() { df -P "$1" 2>/dev/null | awk 'NR==2 {print $1}'; }
for B in "${BACKUPS[@]+"${BACKUPS[@]}"}"; do
  [ -d "$B" ] || die "the backup folder $B does not exist (is the disk plugged in?)."
  RB="$(cd "$B" && pwd -P)"
  case "$RB" in
    *iCloud*|*"Mobile Documents"*|*Dropbox*|*OneDrive*|*"Google Drive"*|*GoogleDrive*|*CloudStorage*) die "the backup place $B is a cloud-synced folder. Use a disk that is not synced." ;;
  esac
  if git -C "$RB" rev-parse --git-dir >/dev/null 2>&1; then die "the backup place $B is inside a Git checkout. A key must never be near Git."; fi
  if [ -z "${TADPOLE_TEST_SKIP_DISK_CHECK:-}" ]; then
    [ "$(dev_of "$RB")" != "$(dev_of "$HOME")" ] && [ "$(dev_of "$RB")" != "$(dev_of /)" ] || die "the backup place $B is on this Mac's own disk. A backup must be on a separate disk you can put away."
  fi
done

command -v gh >/dev/null || die "the gh command is not installed"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (run: gh auth login)"
gh api "repos/$REPO/environments/$ENVNAME" >/dev/null 2>&1 || die "the '$ENVNAME' environment does not exist on $REPO (docs/release.md, 'One-time setup')."

# --- the key, in a private temporary folder that is always removed
TMP="$(safe_tmp_dir tadpole-sparkle-key)" || die "cannot make a scratch folder"; chmod 700 "$TMP"
trap 'safe_rm_rf "$TMP"' EXIT INT TERM
KEYFILE="$TMP/key"; umask 077
if [ -n "$FROM" ]; then
  [ -f "$FROM" ] || die "no file at: $FROM"
  cat "$FROM" > "$KEYFILE"
else
  GK="$(sparkle_bin_dir "$HERE")/generate_keys"
  [ -x "$GK" ] || die "Sparkle's generate_keys is not at $GK. Run: (cd app && swift package resolve)   or give your file with --from-file"
  KC_PUB="$("$GK" -p 2>/dev/null | tr -d '[:space:]')" || KC_PUB=""
  [ "$KC_PUB" = "$COMMITTED" ] || die "the key in your login keychain is not the one whose public half is committed in scripts/sparkle-public-key.txt (or there is none). Nothing was exported."
  "$GK" -x "$KEYFILE" >/dev/null 2>&1 || die "Sparkle could not export the key from your keychain (did you click Allow?)"
fi
chmod 600 "$KEYFILE"
# Shape only: base64 text that decodes to at least 32 bytes. The length is the only thing ever printed about it.
tr -d '[:space:]' < "$KEYFILE" > "$KEYFILE.clean"; chmod 600 "$KEYFILE.clean"
grep -Eq '^[A-Za-z0-9+/]+=*$' "$KEYFILE.clean" || die "that does not look like a Sparkle key file (base64 text)"
LEN="$(base64 -D < "$KEYFILE.clean" 2>/dev/null | wc -c | tr -d ' ')"
[ "$LEN" -ge 32 ] || die "the key decodes to $LEN bytes; an EdDSA key is at least 32"
# When the key came from a file, compare its public half with the committed one if OpenSSL 3 is here (the workflow checks it again).
if [ -n "$FROM" ]; then
  OSSL="${OPENSSL:-openssl}"; [ -x /opt/homebrew/opt/openssl@3/bin/openssl ] && [ -z "${OPENSSL:-}" ] && OSSL=/opt/homebrew/opt/openssl@3/bin/openssl
  case "$("$OSSL" version 2>/dev/null)" in
    "OpenSSL 3"*)
      SEED="$(base64 -D < "$KEYFILE.clean" | head -c 32 | od -An -tx1 | tr -d ' \n')"
      DER_PUB="$(printf '%s' "302e020100300506032b657004220420$SEED" | sed 's/../\\x&/g' | { read -r h; printf '%b' "$h"; } | "$OSSL" pkey -inform DER -pubout -outform DER 2>/dev/null | tail -c 32 | base64 | tr -d '\n')" || DER_PUB=""
      [ "$DER_PUB" = "$COMMITTED" ] || die "the key in that file is not the one whose public half is committed in scripts/sparkle-public-key.txt. Nothing was set."
      echo "Public half of the file checked against the committed public key: same." ;;
    *) echo "(OpenSSL 3 is not here, so the file's public half was not compared; the release workflow compares it and refuses a wrong key before any draft exists.)" ;;
  esac
fi
echo "Key shape ok ($LEN bytes). Target: $REPO, environment '$ENVNAME', secret SPARKLE_ED25519_PRIVATE_KEY"
if [ "$DRY" = 1 ]; then
  for B in "${BACKUPS[@]+"${BACKUPS[@]}"}"; do echo "(dry run) would copy the key to $B"; done
  echo "(dry run) would set SPARKLE_ED25519_PRIVATE_KEY. Nothing changed."; exit 0
fi

# --- offline copies first: the secret is set only when every copy is checked
STAMP="$(date +%Y%m%d)"
for B in "${BACKUPS[@]+"${BACKUPS[@]}"}"; do
  DEST="$B/tadpole-sparkle-private-key-$STAMP"
  [ ! -e "$DEST" ] || die "$DEST already exists; I will not overwrite a backup. Move it away or pick another folder."
  cp "$KEYFILE" "$DEST" && chmod 600 "$DEST"
  cmp -s "$KEYFILE" "$DEST" || die "the copy at $DEST does not match; nothing was set."
  echo "backup copy written and checked: $DEST"
done
if gh secret set SPARKLE_ED25519_PRIVATE_KEY --env "$ENVNAME" --repo "$REPO" < "$KEYFILE.clean" >/dev/null; then echo "set SPARKLE_ED25519_PRIVATE_KEY"; else die "GitHub refused to set SPARKLE_ED25519_PRIVATE_KEY; nothing more was done. Check 'gh auth status' and that you may write secrets for $REPO, then run this again."; fi
echo; echo "Secrets now in the '$ENVNAME' environment (names only):"
gh api "repos/$REPO/environments/$ENVNAME/secrets" --jq '.secrets[].name' | sort | sed 's/^/  /'
rm -rf "$TMP"
echo; echo "The temporary copy is removed (on a solid-state disk a deleted file cannot be overwritten for sure; it sat in a private"
echo "folder only you can read, for seconds, and FileVault protects the disk; the real protection is that nothing else ever held it)."
echo
echo "NOW, BY HAND (docs/release.md, 'The update key'):"
echo "  1. Put each backup disk in a drawer or safe, in two different places if you can. Do not leave one plugged in."
echo "  2. Write down, in your password manager or on paper (not on the disk): what each disk holds (the file name"
echo "     tadpole-sparkle-private-key-$STAMP), where each disk is, and that the matching public key starts with ${COMMITTED:0:8}."
echo "  3. Never put the file in iCloud, Dropbox, Git, a chat or an email."

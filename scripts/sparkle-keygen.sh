#!/usr/bin/env bash
# One command to make the key that signs Tadpole updates. Run it ONCE, on your own Mac:
#
#   bash scripts/sparkle-keygen.sh --write
#   (or without --write to only see the public key; add --dry-run to see what would happen and change nothing)
#
# What it does:
#   1 runs Sparkle's own `generate_keys`. That makes a private signing key and keeps it in YOUR login keychain
#     (macOS may ask whether generate_keys may use the keychain: click Allow). If you already made a key, it is reused,
#     never replaced.
#   2 prints ONLY the PUBLIC key, the one line the app needs as SUPublicEDKey. With --write it also puts that line in
#     scripts/sparkle-public-key.txt (a public file; you commit it in a normal change).
#   3 tells you the next step. This script never prints, copies, exports or stores the private key, and it never reads it.
#
# Why it matters: the private key is what signs each update. If it is lost, every installed Tadpole needs a manual
# download to get the next version, so it is backed up offline. Since 2026-12-10 (owner decision, docs/brief.md X5) the
# key also lives in the GitHub secret SPARKLE_ED25519_PRIVATE_KEY of the protected environment "release", so CI can sign
# updates. Both the offline backup and the secret are made by the NEXT script, scripts/set-sparkle-key.sh, which reads
# the key from your keychain into a private temporary folder, copies it to your backup disks, loads the secret and
# deletes the temporary file. No worker or other script sees the key, and it never goes through chat, Git or a log.
#
# Needs: Sparkle's tools, which SwiftPM fetches with the pinned package:  cd app && swift package resolve
# (or set TADPOLE_SPARKLE_BIN to a folder holding generate_keys). No sudo, no installs, nothing leaves your Mac.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-sparkle.sh
. "$HERE/scripts/lib-sparkle.sh"
DRY=0
WRITE=0
for a in "$@"; do
    case "$a" in
        --dry-run) DRY=1 ;;
        --write) WRITE=1 ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) printf 'STOP: unknown option: %s (try --help)\n' "$a" >&2; exit 2 ;;
    esac
done
die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || die "this needs a Mac: the key is kept in the macOS keychain."
BIN="$(sparkle_bin_dir "$HERE")"
GK="$BIN/generate_keys"
[ -x "$GK" ] || die "I cannot find Sparkle's generate_keys at $GK. Fetch the pinned package once with:  cd \"$HERE/app\" && swift package resolve"

KEYFILE="$HERE/scripts/sparkle-public-key.txt"
if [ "$DRY" = 1 ]; then
    echo "Dry run. I would:"
    echo "  - run $GK (it keeps the private key in your login keychain, or reuses the one you already have)"
    echo "  - print only the public key"
    [ "$WRITE" = 1 ] && echo "  - put the public key line in $KEYFILE"
    echo "  - print how to back up the private key (I never touch it)"
    echo "Nothing was changed."
    exit 0
fi

echo "Making (or finding) your update signing key. macOS may ask whether generate_keys may use your keychain: click Allow."
# Nothing it says is shown, on success or on failure: only the public key is, below, from its lookup mode (-p).
"$GK" >/dev/null 2>&1 || die "generate_keys did not finish. If macOS asked for permission, say Allow and run this again. (Its own messages are not shown here, on purpose.)"
PUB="$("$GK" -p 2>/dev/null)" || die "I could not read the public key back from generate_keys. Run it by hand with -p to see why."
PUB="$(printf '%s' "$PUB" | tr -d '[:space:]')"
sparkle_key_is_real "$PUB" || die "what generate_keys gave back does not look like a public key (it should be 44 characters ending in =). Nothing was written."

echo
echo "YOUR PUBLIC KEY (safe to share; this is the only thing printed):"
echo
echo "    $PUB"
echo
if [ "$WRITE" = 1 ]; then
    TMP="$KEYFILE.new"
    if { sed -e '/^[[:space:]]*#/!d' "$KEYFILE" 2>/dev/null; printf '%s\n' "$PUB"; } > "$TMP" && mv "$TMP" "$KEYFILE"; then :; else die "I could not write $KEYFILE."; fi
    echo "Written to scripts/sparkle-public-key.txt. Commit that file in a normal change; release builds read it from there."
else
    echo "To put it in the app: run again with --write, or paste the line into scripts/sparkle-public-key.txt yourself."
fi
echo
echo "NEXT, ONCE (this script did not touch the private key):"
echo "  1. Commit scripts/sparkle-public-key.txt (a normal pull request; it holds only the public line above)."
echo "  2. Plug in your backup disk(s) and use each name Finder shows. Example (replace TadpoleBackup1 and TadpoleBackup2 with your disks), one --backup-to per disk:"
echo "     bash scripts/set-sparkle-key.sh --backup-to /Volumes/TadpoleBackup1 --backup-to /Volumes/TadpoleBackup2"
echo "     It backs the key up to those disks, loads it into the GitHub secret, and deletes its temporary copy."
echo "     Two separate disks, kept in two places, nothing in iCloud, Dropbox or Git: docs/release.md, 'The update key'."
echo

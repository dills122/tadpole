#!/usr/bin/env bash
# shellcheck disable=SC2034  # the values are used by the scripts that source this file
# Shared by the release scripts that handle Sparkle, the update client in the app (docs/design/updates.md).
# Source it; it defines values and small functions, runs nothing and reads no secret.
#
#   . "$HERE/scripts/lib-sparkle.sh"
#
# ONE place for the update address, the pinned Sparkle version and the public key's home, so the app bundle,
# the checks (verify-release.sh, audit-no-network.sh, make-sbom.sh) and the release script cannot disagree.

# The address baked into every shipped app as SUFeedURL. It can never change without a manual reinstall by every
# user (owner decision 2026-12-09, docs/brief.md): a Cloudflare Pages site on shrimpworks.dev, NOT a github.com address.
SPARKLE_FEED_URL="https://tadpole.shrimpworks.dev/appcast.xml"
# The one Swift package the app may have, at exactly this version (app/Package.swift `exact:`). A bump is an edit here
# and there together, so the audit and the bill of materials keep agreeing with the manifest.
SPARKLE_PACKAGE_URL="https://github.com/sparkle-project/Sparkle"
SPARKLE_PINNED_VERSION="2.10.1"
# The branch Cloudflare Pages deploys from (its "production branch"). Never main: a push to main starts a macOS CI run.
SPARKLE_SITE_BRANCH="site"
# Where the signed disk images stay: GitHub release files. The appcast points at them.
SPARKLE_DOWNLOAD_BASE="https://github.com/dills122/tadpole/releases/download"
# Info.plist keys that must be false in every built app (audit rules 6 and 8, verify-release.sh 4b). SUSendProfileInfo is
# the key Sparkle reads to decide whether a system profile goes with the check (Sparkle 2.10.1 SPUUpdaterSettings.m);
# SUEnableSystemProfiling only drives its permission prompt, which this app never shows. Both are written, both checked.
SPARKLE_OFF_KEYS="SUEnableAutomaticChecks SUAutomaticallyUpdate SUAllowsAutomaticUpdates SUEnableSystemProfiling SUSendProfileInfo"
# Keys that must be true: check an update's signature before unpacking it, and accept only a feed (appcast) signed with
# the same key (SURequireSignedFeed, Sparkle 2.9 and later, needs SUVerifyUpdateBeforeExtraction), so an edited site
# cannot show a made-up update link or release notes (#548).
SPARKLE_ON_KEYS="SUVerifyUpdateBeforeExtraction SURequireSignedFeed"
# What SUPublicEDKey holds until the owner has run scripts/sparkle-keygen.sh. It is not a key, on purpose.
SPARKLE_PLACEHOLDER_KEY="PLACEHOLDER-run-scripts-sparkle-keygen.sh-then-put-the-public-key-in-scripts-sparkle-public-key.txt"

# sparkle_public_key <repo-root>: the public key from scripts/sparkle-public-key.txt (the first line that is not blank
# and not a comment), or the placeholder. The PUBLIC key is not secret; it ships in every app. TADPOLE_SPARKLE_KEY_FILE
# names another file (tests).
sparkle_public_key() {
    local f="${TADPOLE_SPARKLE_KEY_FILE:-$1/scripts/sparkle-public-key.txt}" k=""
    [ -f "$f" ] && k="$(sed -e 's/[[:space:]]*$//' -e '/^[[:space:]]*#/d' -e '/^[[:space:]]*$/d' "$f" | head -n 1)"
    if [ -n "$k" ]; then printf '%s\n' "$k"; else printf '%s\n' "$SPARKLE_PLACEHOLDER_KEY"; fi
}

# sparkle_key_is_real <text>: an EdDSA public key is 32 bytes in base64: 43 letters and one "=".
sparkle_key_is_real() {
    printf '%s' "$1" | grep -Eq '^[A-Za-z0-9+/]{43}=$'
}

# sparkle_bin_dir <repo-root>: where Sparkle's tools (generate_keys, sign_update, generate_appcast) are. SwiftPM puts them
# there when it fetches the pinned package (`cd app && swift package resolve`); TADPOLE_SPARKLE_BIN overrides it (tests).
sparkle_bin_dir() {
    if [ -n "${TADPOLE_SPARKLE_BIN:-}" ]; then printf '%s\n' "$TADPOLE_SPARKLE_BIN"; else printf '%s\n' "$1/app/.build/artifacts/sparkle/Sparkle/bin"; fi
}

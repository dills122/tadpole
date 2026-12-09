#!/usr/bin/env bash
# Build, sign, notarize and check a Tadpole release on YOUR OWN Mac, with one command. This is the
# "sign on my Mac" route (docs/release.md): it needs no GitHub secret and no GitHub workflow.
#
#   scripts/release-local.sh [--dry-run] [--publish-draft] [--identity NAME]
#                            [--keychain-profile NAME] [--tag TAG] [--out DIR]
#
# Run it from a clean checkout of a release tag (`git checkout v0.1.0-alpha.1`), or of main for a
# build that is only for your own testing (its version text carries the commit, and it is not a
# release). It checks everything it needs first and says in plain words what is missing.
#
# What you need once, on this Mac (docs/release.md, "Sign on your own Mac"):
#   - the "Developer ID Application" certificate with its private key in your login keychain
#   - an App Store Connect API key stored in your keychain under the profile name tadpole-notary:
#       xcrun notarytool store-credentials "tadpole-notary" --key /path/to/AuthKey_KEYID.p8 \
#           --key-id KEYID --issuer ISSUER-UUID
#
# What it does, in order (the existing scripts do the work; nothing here repeats them):
#   1 set the version from the tag in this checkout (scripts/set-version.sh; undone at the end)
#   2 one release build of the three programs
#   3 the app, programs first, then the app, hardened runtime and secure timestamp (make-app-bundle.sh)
#   4 notarize and staple the app (notarize.sh)
#   5 the disk image, signed with the same identity (make-dmg.sh)
#   6 notarize and staple the image
#   7 the bill of materials (make-sbom.sh) and SHA256SUMS
#   8 checks: stapler validate, spctl (Gatekeeper), then scripts/verify-release.sh
#   9 only with --publish-draft: a DRAFT pre-release on GitHub with the files
# Everything is left in dist/ (or --out) with a short summary.
#
#   --identity NAME        the signing identity. Default: $TADPOLE_SIGN_IDENTITY, else the only
#                          "Developer ID Application" identity `security find-identity -v -p
#                          codesigning` shows. Zero or several without this option is refused.
#   --keychain-profile N   the notarytool keychain profile (default tadpole-notary)
#   --tag TAG              the release tag (default: the tag HEAD is on); it must be this commit
#   --out DIR              where the files go (default: dist/ in this checkout)
#   --publish-draft        make a DRAFT pre-release with the files, never a published one. Needs
#                          HEAD on a tag that is already on GitHub (it never makes a tag) and `gh`
#                          signed in. You publish it yourself from the Releases page.
#   --dry-run              run the checks, print the plan, change nothing
#
# Secrets: it never reads, prints, logs or writes one. The signing key stays in your keychain and the
# notary credential stays in the keychain profile; no secret is read from the environment or taken on
# the command line. The signing identity is a public name. It never turns on command tracing, never
# creates or pushes a tag, never changes global settings, and never publishes a release.
#
# Exit status: 0 done, 1 a step failed (the reason is printed; do not publish), 2 refused before
# changing anything (what is missing is printed). Needs macOS and Xcode's command line tools.
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
IDENT_GIVEN="${TADPOLE_SIGN_IDENTITY:-}"
PROFILE="tadpole-notary"
TAG_GIVEN=""
OUT=""
PUBLISH=0
DRY=0
MIN_FREE_MB="${TADPOLE_RELEASE_MIN_FREE_MB:-5000}"

while [ $# -gt 0 ]; do
    case "$1" in
        --identity | --keychain-profile | --tag | --out)
            [ $# -ge 2 ] || { echo "release-local: $1 needs a value (try --help)" >&2; exit 2; }
            case "$1" in
                --identity) IDENT_GIVEN="$2" ;;
                --keychain-profile) PROFILE="$2" ;;
                --tag) TAG_GIVEN="$2" ;;
                --out) OUT="$2" ;;
            esac
            shift 2
            ;;
        --publish-draft) PUBLISH=1; shift ;;
        --dry-run) DRY=1; shift ;;
        -h | --help) sed -n '2,/^set -u/p' "${BASH_SOURCE[0]}" | grep '^#' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "release-local: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done
[ -n "$PROFILE" ] || { echo "release-local: the keychain profile name is empty" >&2; exit 2; }
[ -n "$OUT" ] || OUT="$ROOT/dist"

gitq() { env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$ROOT" "$@"; }
say() { printf '%s\n' "$*"; }

# ---- 1. checks: collect everything that is missing, then stop once -------------------------------
PROBLEMS=()
problem() { PROBLEMS+=("$*"); }

IDENT=""
TAG=""
MODE=""         # tag | main
VERSION=""
COMMIT=""

check_all() {
    [ "$(uname -s)" = "Darwin" ] || { problem "This needs a Mac (macOS). It signs with Apple's tools."; return; }

    local t missing=""
    for t in git cargo xcrun codesign security spctl hdiutil ditto plutil shasum; do
        command -v "$t" >/dev/null 2>&1 || missing="$missing $t"
    done
    if [ -n "$missing" ]; then
        problem "These tools are missing:$missing. Install Xcode's command line tools ('xcode-select --install') and Rust (rustup), then run again."
    fi
    [ "$PUBLISH" = 0 ] || command -v gh >/dev/null 2>&1 || problem "--publish-draft needs the GitHub command line tool (gh), and it is not installed. Install it ('brew install gh') and sign in ('gh auth login'), or leave --publish-draft out."

    # The signing identity, looked up in the login keychain. Identities are counted by their hash,
    # not their name: two certificates can share a name (a renewal made before the old one expired),
    # and codesign refuses a name that matches two of them.
    if command -v security >/dev/null 2>&1; then
        local tab ids count
        tab="$(printf '\t')"
        ids="$(security find-identity -v -p codesigning 2>/dev/null \
            | sed -n "s/^ *[0-9][0-9]*) \([0-9A-Fa-f]\{40\}\) \"\(Developer ID Application: [^\"]*\)\".*/\1$tab\2/p" | sort -u)"
        count="$(printf '%s' "$ids" | grep -c . || true)"
        local listed
        listed="$(printf '%s\n' "$ids" | awk -F"$tab" 'NF { printf "%s%s [%s]", sep, $2, $1; sep = "; " }')"
        if [ -n "$IDENT_GIVEN" ]; then
            local by_hash by_name
            by_hash="$(printf '%s\n' "$ids" | awk -F"$tab" -v h="$IDENT_GIVEN" 'tolower($1) == tolower(h) { print $1 }' | head -1)"
            by_name="$(printf '%s\n' "$ids" | awk -F"$tab" -v n="$IDENT_GIVEN" '$2 == n { c++ } END { print c + 0 }')"
            if [ -n "$by_hash" ]; then
                IDENT="$by_hash"
            elif [ "$by_name" = 1 ]; then
                IDENT="$IDENT_GIVEN"
            elif [ "$by_name" -gt 1 ]; then
                problem "More than one certificate in your keychain has the name '$IDENT_GIVEN', and codesign cannot choose between them by name. Pass the 40-letter hash of the one you want instead: --identity <hash>. They are: $listed"
            else
                problem "The identity you gave ('$IDENT_GIVEN') is not one of the Developer ID Application identities in your keychain. Found: ${listed:-none}. Check the spelling, or leave --identity out when there is only one."
            fi
        elif [ "$count" = 0 ]; then
            problem "No 'Developer ID Application' identity with its private key is in your keychain ('security find-identity -v -p codesigning' shows none). Create the certificate on this Mac (docs/release/owner-signing-checklist.md, Part 1), or open Keychain Access and check it is not marked expired."
        elif [ "$count" -gt 1 ]; then
            problem "More than one Developer ID Application identity is in your keychain, and I will not guess which one signs a release: $listed. Pass --identity \"<the full name>\" (or --identity <hash> when two share a name) or set TADPOLE_SIGN_IDENTITY."
        else
            IDENT="$(printf '%s\n' "$ids" | awk -F"$tab" 'NF { print $2 }')"
        fi
    fi

    # The notary credential: a keychain profile. Only the exit status is used; what Apple answers
    # is not shown, so nothing from it can leak into this output.
    if command -v xcrun >/dev/null 2>&1; then
        if ! xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null 2>&1; then
            problem "The notary credential '$PROFILE' does not work (it is missing, mistyped or revoked, or there is no network). Store it once with: xcrun notarytool store-credentials \"$PROFILE\" --key /path/to/AuthKey_KEYID.p8 --key-id KEYID --issuer ISSUER-UUID  and test it with: xcrun notarytool history --keychain-profile \"$PROFILE\"  (docs/release.md, 'Sign on your own Mac')."
        fi
    fi

    # A clean checkout, so the build is exactly a commit.
    if ! gitq rev-parse --git-dir >/dev/null 2>&1; then
        problem "This is not a Git checkout, so I cannot tell which commit is being released."
        return
    fi
    if [ -n "$(gitq status --porcelain 2>/dev/null)" ]; then
        problem "This checkout has uncommitted changes ($(gitq status --porcelain | wc -l | tr -d ' ') files). A release is built from a commit and nothing else. Commit or discard them, or check out the tag in a fresh clone. ('git status' shows them.)"
    fi
    COMMIT="$(gitq rev-parse HEAD 2>/dev/null)"

    # Which tag, and so which version.
    local exact branch
    exact="$(gitq describe --tags --exact-match --match 'v[0-9]*' HEAD 2>/dev/null || true)"
    if [ -n "$TAG_GIVEN" ]; then
        if [ "$(gitq rev-parse -q --verify "refs/tags/$TAG_GIVEN^{commit}" 2>/dev/null)" = "$COMMIT" ]; then
            TAG="$TAG_GIVEN"; MODE=tag
        else
            problem "The tag $TAG_GIVEN is not this commit (or does not exist here). Check it out first: git checkout $TAG_GIVEN"
        fi
    elif [ -n "$exact" ]; then
        TAG="$exact"; MODE=tag
    else
        branch="$(gitq symbolic-ref -q --short HEAD 2>/dev/null || true)"
        if [ "$branch" = "main" ]; then
            MODE=main
        else
            problem "This checkout is not on a tag, and not on main. Check out the release tag (git checkout v0.1.0-alpha.1), or main for a build only for your own testing."
        fi
    fi
    if [ -n "$MODE" ]; then
        if [ "$MODE" = tag ]; then
            VERSION="$("$ROOT/scripts/set-version.sh" --root "$ROOT" --tag "$TAG" --print 2>/dev/null)" || { problem "The tag '$TAG' is not a version like v0.1.0-alpha.1."; VERSION=""; }
        else
            VERSION="$("$ROOT/scripts/set-version.sh" --root "$ROOT" --print 2>/dev/null)" || { problem "I cannot work out the version from Git."; VERSION=""; }
        fi
    fi
    if [ "$PUBLISH" = 1 ] && [ "$MODE" = main ]; then
        problem "--publish-draft needs a tag: a draft release is attached to a tag that already exists on GitHub, and this build of main is not a release. Check out the release tag."
    fi

    # Room to build.
    local free_mb
    free_mb="$(df -Pk "$ROOT" 2>/dev/null | awk 'NR == 2 { print int($4 / 1024) }')"
    if [ -z "$free_mb" ] || [ "$free_mb" -lt "$MIN_FREE_MB" ]; then
        problem "Only ${free_mb:-an unknown amount of} MB of free space on the disk holding this checkout; a release build needs about $MIN_FREE_MB MB. Empty the Trash or run 'cargo clean', then run again."
    fi

    # The live shim folder on PATH would be taken for the real Git by the tests and by the build.
    local p IFS=:
    for p in $PATH; do
        case "$p" in
            "${HOME:-/nonexistent}"/.tadpole | "${HOME:-/nonexistent}"/.tadpole/*)
                problem "Tadpole's own shim folder ($p) is on your PATH, and a release build must use the real Git. Run once without it: PATH=\"\$(printf %s \"\$PATH\" | tr ':' '\\n' | grep -v \"\$HOME/.tadpole/\" | paste -sd: -)\" scripts/release-local.sh"
                break
                ;;
        esac
    done
    unset IFS

    if [ "$PUBLISH" = 1 ] && command -v gh >/dev/null 2>&1; then
        gh auth status >/dev/null 2>&1 || problem "--publish-draft needs gh to be signed in to GitHub. Run: gh auth login"
    fi
    # The draft is attached to the tag GitHub has, so that tag must exist there and must be the
    # commit being built (an annotated tag lists its commit on a second, peeled line).
    if [ "$PUBLISH" = 1 ] && [ "$MODE" = tag ]; then
        local remote_commit
        if remote_commit="$(gitq ls-remote origin "refs/tags/$TAG" "refs/tags/$TAG^{}" 2>/dev/null)"; then
            remote_commit="$(printf '%s\n' "$remote_commit" | awk 'NF { c = $1 } END { print c }')"
            if [ -z "$remote_commit" ]; then
                problem "The tag $TAG is not on GitHub yet, and a draft release needs it there (this script never makes or pushes a tag). Push it yourself, then run again."
            elif [ "$remote_commit" != "$COMMIT" ]; then
                problem "The tag $TAG on GitHub points at a different commit (${remote_commit:0:7}) than the one you are building (${COMMIT:0:7}). Find out why before releasing; do not move a release tag."
            fi
        else
            problem "I could not ask GitHub (the 'origin' remote) whether the tag $TAG is there. Check your network and that 'git remote -v' shows origin."
        fi
    fi
    # The GitHub route refuses a tag that is not on main or whose CI has not passed; so does this one.
    # (Only a check run named `check` made by GitHub Actions counts, as in the workflow, and the macOS
    # verdict must be green too, scripts/ci-mac-gate.sh.)
    if [ "$PUBLISH" = 1 ] && [ "$MODE" = tag ] && command -v gh >/dev/null 2>&1; then
        local rel_status green mac_rows mac_gate
        if rel_status="$(cd "$ROOT" && gh api "repos/{owner}/{repo}/compare/main...$COMMIT" --jq .status 2>/dev/null)" \
            && green="$(cd "$ROOT" && gh api --paginate "repos/{owner}/{repo}/commits/$COMMIT/check-runs?per_page=100" \
                --jq '.check_runs[] | select(.name == "check" and .conclusion == "success" and .app.slug == "github-actions") | .id' 2>/dev/null | wc -l | tr -d ' ')" \
            && mac_rows="$(cd "$ROOT" && gh api --paginate "repos/{owner}/{repo}/commits/$COMMIT/check-runs?per_page=100" \
                --jq '.check_runs[] | select(.app.slug == "github-actions") | [.name, .id, (.conclusion // "none")] | @tsv' 2>/dev/null)"; then
            case "$rel_status" in
                identical | behind) ;;
                *) problem "The commit ${COMMIT:0:7} is not on main (GitHub says: $rel_status). Release tags are made on main only: merge the release changes, then tag main." ;;
            esac
            [ "$green" -ge 1 ] || problem "CI's check has not passed on the commit ${COMMIT:0:7} (GitHub shows no successful 'check' run for it). Wait for CI on main to go green, then tag again."
            # `check` is the ubuntu verdict only. The macOS tests must have passed on this commit too
            # (the same test as release.yml: scripts/ci-mac-gate.sh). The rows were fetched first, so
            # a failed API call is refused above, never read as "no problem".
            if ! mac_gate="$(printf '%s\n' "$mac_rows" | "$ROOT/scripts/ci-mac-gate.sh")"; then
                problem "The macOS tests have not passed on the commit ${COMMIT:0:7} ($(printf '%s' "$mac_gate" | tr '\n' ',')). A starved, superseded or failed macOS job is not a pass. Start CI again on it (gh workflow run ci.yml --ref main), wait for the 'mac' check to go green, then run again."
            fi
        else
            problem "I could not ask GitHub (with gh) whether the commit ${COMMIT:0:7} is on main and passed CI, so I will not draft a release. Check your network and 'gh auth status'."
        fi
    fi
    if [ -e "$OUT" ] && [ ! -d "$OUT" ]; then problem "$OUT exists and is not a folder."; fi
}

check_all
if [ "${#PROBLEMS[@]}" -gt 0 ]; then
    say "release-local: nothing was changed. ${#PROBLEMS[@]} thing(s) to fix first:" >&2
    n=0
    for p in "${PROBLEMS[@]}"; do n=$((n + 1)); say "  $n. $p" >&2; done
    exit 2
fi

DMG_NAME="Tadpole-$VERSION.dmg"
SBOM_NAME="tadpole-$VERSION.sbom.cdx.json"
if [ "$MODE" = tag ]; then WHICH="tag $TAG"; else WHICH="main, commit $(printf '%s' "$COMMIT" | cut -c1-7); this is NOT a release"; fi

# ---- 2. the plan ---------------------------------------------------------------------------------
say "==> Tadpole $VERSION ($WHICH)"
say "    signing identity:   $IDENT"
say "    notary credential:  keychain profile '$PROFILE' (works)"
say "    files will go to:   $OUT"
if [ "$MODE" = main ]; then
    say "    note: this is a build of main for your own testing, not a release. Do not upload it."
fi
if [ "$DRY" = 1 ]; then
    say "==> Plan (dry run: nothing is built, signed, uploaded or changed; the checks above only asked Apple and GitHub questions)"
    say "    1. set the version $VERSION in this checkout (undone at the end)"
    say "    2. build the three programs once, in release mode"
    say "    3. make Tadpole.app and sign it with the identity above (hardened runtime, secure timestamp)"
    say "    4. send the app to Apple's notary service, wait, staple the ticket"
    say "    5. make $DMG_NAME and sign it"
    say "    6. send the image to Apple, wait, staple the ticket"
    say "    7. write $SBOM_NAME (bill of materials) and SHA256SUMS"
    say "    8. check with stapler, spctl (Gatekeeper) and scripts/verify-release.sh"
    if [ "$PUBLISH" = 1 ]; then
        say "    9. make a DRAFT pre-release $TAG on GitHub with the image, SHA256SUMS and the bill of materials; it is never published"
    else
        say "    9. no GitHub release (add --publish-draft for a draft)"
    fi
    say "==> Dry run finished. Nothing was changed."
    exit 0
fi

# ---- 3. the run ----------------------------------------------------------------------------------
VERSION_SET=0
EDITED_LIST=""      # "<file>\t<hash of its text right after set-version.sh wrote it>", one per line
# Put the development version back: only the files set-version.sh rewrote (the manifests and the
# lockfile), and only if each is still exactly as it left it. A file you edited during the run, or any
# other file, is never touched.
restore_version() {
    [ "$VERSION_SET" = 1 ] || return 0
    VERSION_SET=0
    local f want now
    while IFS="$(printf '\t')" read -r f want; do
        [ -n "$f" ] || continue
        now="$(gitq hash-object -- "$f" 2>/dev/null || true)"
        if [ "$now" = "$want" ]; then
            gitq checkout -- "$f" >/dev/null 2>&1 || say "release-local: could not put $f back; run: git checkout -- $f" >&2
        else
            say "release-local: $f was changed while the script ran, so it was left alone. 'git diff $f' shows the version text to undo." >&2
        fi
    done <<EOF_LIST
$EDITED_LIST
EOF_LIST
}
note_version_files() { # after set-version.sh: remember what it wrote, to restore exactly that
    local f
    for f in Cargo.toml Cargo.lock $(gitq ls-files -- 'crates/*/Cargo.toml'); do
        [ -f "$ROOT/$f" ] || continue
        gitq diff --quiet -- "$f" 2>/dev/null && continue
        EDITED_LIST="$EDITED_LIST$f$(printf '\t')$(gitq hash-object -- "$f")
"
    done
}
trap restore_version EXIT
trap 'restore_version; exit 130' INT TERM

STEP=0
step() { STEP=$((STEP + 1)); say "==> [$STEP/8] $*"; }
fail() { # fail <what> <what to do>
    say "" >&2
    say "release-local: STOPPED. $1" >&2
    say "    $2" >&2
    say "    Do not publish anything from dist/. Nothing was published." >&2
    exit 1
}
NOTARY_HELP="Read the list of problems printed above. The common causes and fixes are in docs/release.md, 'If notarization fails' (and docs/release/owner-signing-checklist.md, Part 8). Fix the cause, then run this script again."

mkdir -p "$OUT" || fail "Cannot make the folder $OUT." "Check the path and your permissions."
OUT="$(cd "$OUT" && pwd -P)"
rm -f "$OUT/SHA256SUMS" "$OUT/RELEASE_NOTES.md"

step "Setting the version $VERSION in this checkout (it is put back at the end)"
VERSION_SET=1
"$ROOT/scripts/set-version.sh" --root "$ROOT" --version "$VERSION" || { note_version_files; fail "Could not set the version." "Run scripts/set-version.sh --help."; }
note_version_files

step "Building the three programs (one release build)"
( cd "$ROOT" && TADPOLE_BUILD_COMMIT="$COMMIT" cargo build --release --locked -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim ) \
    || fail "The build failed." "Read cargo's messages above. Try 'cargo build --release --locked' by hand."
case "${CARGO_TARGET_DIR:-}" in "") TARGET_DIR="$ROOT/target" ;; /*) TARGET_DIR="$CARGO_TARGET_DIR" ;; *) TARGET_DIR="$ROOT/$CARGO_TARGET_DIR" ;; esac

step "Making Tadpole.app and signing it with your Developer ID"
"$ROOT/scripts/make-app-bundle.sh" --helpers "$TARGET_DIR/release" --out "$OUT" --version "$VERSION" --identity "$IDENT" \
    || fail "Making or signing the app failed." "Read the message above. If it says the signing key is not available, unlock your login keychain (Keychain Access) and run again."
APP="$OUT/Tadpole.app"

step "Sending the app to Apple and waiting (a few minutes; sometimes longer)"
"$ROOT/scripts/notarize.sh" "$APP" --keychain-profile "$PROFILE" || fail "Apple did not accept the app, or stapling failed." "$NOTARY_HELP"

step "Making the disk image and signing it"
"$ROOT/scripts/make-dmg.sh" --app "$APP" --out "$OUT" --identity "$IDENT" || fail "Making or signing the disk image failed." "Read the message above."
DMG="$OUT/$DMG_NAME"
[ -f "$DMG" ] || fail "The disk image $DMG was not made." "Read the messages above."

step "Sending the disk image to Apple and waiting"
"$ROOT/scripts/notarize.sh" "$DMG" --keychain-profile "$PROFILE" || fail "Apple did not accept the disk image, or stapling failed." "$NOTARY_HELP"

step "Writing the bill of materials and SHA256SUMS"
"$ROOT/scripts/make-sbom.sh" "$OUT" --version "$VERSION" || fail "The bill of materials was not written." "Read the message above; 'cargo fetch --locked' may be needed."
( cd "$OUT" && shasum -a 256 "$DMG_NAME" "$SBOM_NAME" > SHA256SUMS ) || fail "Could not write SHA256SUMS." "Check that $OUT is writable."
sed 's/^/    /' "$OUT/SHA256SUMS"

step "Checking the result (stapler, Gatekeeper, scripts/verify-release.sh)"
xcrun stapler validate "$APP" >/dev/null 2>&1 || fail "The app has no valid notarization ticket stapled." "Run this script again."
say "    PASS  stapler: the app has a ticket"
xcrun stapler validate "$DMG" >/dev/null 2>&1 || fail "The disk image has no valid notarization ticket stapled." "Run this script again."
say "    PASS  stapler: the disk image has a ticket"
spctl --assess --type execute --verbose "$APP" >/dev/null 2>&1 || fail "Gatekeeper (spctl) does not accept the app." "$NOTARY_HELP"
say "    PASS  spctl: Gatekeeper accepts the app"
spctl --assess --type open --context context:primary-signature --verbose "$DMG" >/dev/null 2>&1 || fail "Gatekeeper (spctl) does not accept the disk image." "$NOTARY_HELP"
say "    PASS  spctl: Gatekeeper accepts the disk image"
"$ROOT/scripts/verify-release.sh" "$DMG" || fail "scripts/verify-release.sh found a problem (above)." "Fix it and run this script again."

restore_version

{
    echo "Tadpole $VERSION, an early alpha for testers."
    echo
    echo "- Download $DMG_NAME, open it and drag Tadpole to Applications."
    echo "- The image is signed with a Developer ID and notarized by Apple. It was built and signed on the"
    echo "  owner's Mac from commit $COMMIT, and scripts/verify-release.sh passed on exactly this file."
    echo "- $SBOM_NAME is the software bill of materials (CycloneDX)."
    echo "- Check your download: put SHA256SUMS next to the files and run: shasum -a 256 -c SHA256SUMS"
    echo "- Apple silicon Macs, macOS 14 or later."
    echo
    echo "This is a pre-release. Known gaps are in the project's alpha guide."
} > "$OUT/RELEASE_NOTES.md"

if [ "$PUBLISH" = 1 ]; then
    say "==> Making a DRAFT pre-release for $TAG (it stays a draft until you publish it yourself)"
    ( cd "$ROOT" && gh release create "$TAG" "$DMG" "$OUT/SHA256SUMS" "$OUT/$SBOM_NAME" --verify-tag --draft --prerelease --title "Tadpole $VERSION" --notes-file "$OUT/RELEASE_NOTES.md" ) \
        || fail "GitHub did not make the draft (the files are fine and are in $OUT)." "The draft needs the tag $TAG to be on GitHub already (this script never makes a tag). Once it is there, run again, or upload the files by hand from the Releases page."
fi

say ""
say "==> DONE: Tadpole $VERSION is built, signed with your Developer ID, notarized by Apple and checked."
say "    Folder: $OUT"
say "      $DMG_NAME   the signed, notarized disk image (this is what testers download)"
say "      SHA256SUMS            its checksum and the bill of materials' checksum"
say "      $SBOM_NAME   the bill of materials"
say "      RELEASE_NOTES.md      text for the release page"
say "      Tadpole.app           the stapled app (not uploaded; the image holds a copy)"
say "    Checks that passed: stapler (app and image), Gatekeeper (app and image), scripts/verify-release.sh."
say "    The version edit in this checkout was undone; 'git status' is clean."
if [ "$PUBLISH" = 1 ]; then
    say "    A DRAFT pre-release exists on GitHub. Nothing was published: open the Releases page, read the draft,"
    say "    keep 'Set as a pre-release' ticked and click Publish release yourself."
else
    say "    Nothing was uploaded and nothing was published. For a draft on GitHub, run again with --publish-draft"
    say "    on the tag (it is only ever a draft)."
fi
if [ "$MODE" = main ]; then
    say "    This was a build of main, not a release: do not upload it. Check out a release tag to make one."
fi
exit 0

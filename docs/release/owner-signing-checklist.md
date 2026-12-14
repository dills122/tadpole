# Owner checklist: sign and notarize the first Tadpole release

2026-12-08 · for the owner, written for someone who has never signed a Mac app · part of the [install and setup design](../design/install-and-setup.md) (section 7.3) · decided by the owner on 2026-12-08: **signed from day one**, so the first alpha is **not published** until Parts 1 to 6 below are done ([brief](../brief.md)).

**Update 2026-12-10 (owner decision X5 and final answers, [brief](../brief.md#2026-12-09-and-2026-12-10-owner-answers)): releases now go through GitHub Actions, and this supersedes the 2026-12-09 note below.** The path is [Release in CI](../release.md#release-in-ci-the-path): Parts 1, 2, 3, 6 and 11 are now the **required** one-time setup (not optional, not "later"), the update key **may** be a GitHub secret in the protected environment `release` (you keep the offline backup), approval of that environment stays one click on every release, and on release day you type no release command (Part 7). The "sign on your own Mac" route (Parts 4 and 5 and the section below) is the **fallback** and a dev tool. The one-time secrets are set by scripts (`scripts/set-release-secrets.sh`, `set-p8.sh`, `set-p12.sh`, `set-sparkle-key.sh`), which never print a value; they replace the paste-by-hand steps in Part 6 (those stay as the manual way).

~~Superseded 2026-12-10, kept as written:~~ **Update 2026-12-09 (owner request): sign on your own Mac.** Signing through GitHub (Part 6: an environment and six secrets) proved too painful, so the **recommended route is now your own Mac**, with one script. It needs only Parts 0, 1, 3 and 4 below: the Developer ID certificate in your login keychain and the API key stored once in your keychain as `tadpole-notary`. Parts 2 and 6 (the `.p12` export and the GitHub environment and secrets) and Part 7 (release day on GitHub) are the **optional, later** GitHub route; they are kept, not removed. The two routes are side by side in [`docs/release.md`](../release.md#sign-on-your-own-mac). This supersedes the earlier line above that Parts 1 to 6 must all be done before the first alpha: for the Mac route, Parts 0, 1, 3 and 4 are enough. See also [Sign on your own Mac](#sign-on-your-own-mac) below.

**Rules that never change.** No certificate, password, key file or secret value goes into this repository, an issue, a pull request, a log or a message to a worker or to the orchestrator. Only **names** appear in the repository. If a step below asks you to paste something, you paste it into Apple's or GitHub's own page, never anywhere else.

**Labels.** **[verified: URL]** means the step was checked against that page on 2026-12-08. **[unverified]** means it was not found in Apple's or GitHub's documentation, so look at the real screen and tell the orchestrator if it differs. Short forms used for the sources:

- **A-cert** = <https://developer.apple.com/help/account/certificates/create-developer-id-certificates/>
- **A-csr** = <https://developer.apple.com/help/account/certificates/create-a-certificate-signing-request/>
- **A-xcode** = <https://developer.apple.com/documentation/xcode/sharing-your-teams-signing-certificates>
- **A-kc** = <https://support.apple.com/guide/keychain-access/import-and-export-keychain-items-kyca35961/mac>
- **A-key** = <https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api>
- **A-notary** = <https://developer.apple.com/documentation/security/customizing-the-notarization-workflow>
- **A-issues** = <https://developer.apple.com/documentation/security/resolving-common-notarization-issues>
- **A-pw** = <https://support.apple.com/en-us/102654>
- **G-env** = <https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments>
- **G-sec** = <https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/use-secrets>
- **G-bill** = <https://docs.github.com/en/billing/concepts/product-billing/github-actions>

**Time:** about 1 to 1.5 hours the first time, mostly waiting on Apple's pages. **Cost:** see [Part 9](#9-what-it-costs).

## Sign on your own Mac

The short version for release day. Everything needed is in your own keychain; no GitHub secret is involved. The details, what the script checks and what it never does are in [`docs/release.md`](../release.md#sign-on-your-own-mac).

**Before (once):** Part 1 is done (`security find-identity -v -p codesigning` shows one `Developer ID Application` line) and Part 3 gave you the `.p8` file, the Key ID and the Issuer ID.

**Also once (Part 11):** make the update key and commit its public half, or the script refuses to build a release: `cd app && swift package resolve && cd .. && bash scripts/sparkle-keygen.sh --write`, then commit `scripts/sparkle-public-key.txt`. The full ordered list for the second alpha, with checks and rollback, is the [alpha.2 release-day checklist](alpha2-checklist.md).

**The commands**

```sh
# 1. Once: store the notary credential in your keychain (your key file path, Key ID and Issuer ID)
xcrun notarytool store-credentials "tadpole-notary" --key /path/to/AuthKey_KEYID.p8 --key-id KEYID --issuer ISSUER-UUID

# 2. Release day: first merge the release changes and check CI on main is green. Then tag main yourself
#    (check first so you do not push a bad tag; --publish-draft refuses one that is not on main or has no green CI),
#    and build from a clean checkout of that tag
git checkout main && git pull && git tag v0.1.0-alpha.1 && git push origin v0.1.0-alpha.1
git checkout v0.1.0-alpha.1
(cd app && swift package resolve)           # Sparkle's signing tools; the script refuses without them
scripts/release-local.sh --dry-run          # optional: checks everything, changes nothing
scripts/release-local.sh --publish-draft

# 3. Check the draft (it is only a draft; nothing is public)
gh release list --limit 3
(cd dist && shasum -a 256 -c SHA256SUMS && xcrun stapler validate Tadpole-*.dmg)

# 4. After you have clicked Publish release: put the signed update feed on the update site
scripts/release-local.sh --publish-appcast --dry-run
scripts/release-local.sh --publish-appcast
```

Pushing the tag also starts the GitHub Release run; only its `sign` job failing with "These secrets are missing" is expected on this route. If its `verify` job fails, stop and do not publish. Then open the Releases page, read the draft and click **Publish release** yourself, and only then run command 4 (it refuses while the release is a draft). If the script stops, it says what is missing and how to fix it; if Apple rejects a file, Part 8 below lists the usual causes. [Not yet run on a real Mac: unverified.]

## What you end up with

| You make | Used for | Goes to |
|---|---|---|
| A **Developer ID Application** certificate and its private key | Signing `Tadpole.app` and its programs so macOS trusts the developer | Your login keychain, and (as a password-protected `.p12`) one GitHub secret |
| An **App Store Connect API key**: a `.p8` file, a **Key ID**, an **Issuer ID** | Letting the build upload the app to Apple's notary service without your Apple ID password | Three GitHub secrets (and your keychain, for local tests) |
| An **update key** (Sparkle EdDSA): private half in your login keychain, public half committed in `scripts/sparkle-public-key.txt` | Signing the disk image and the update feed so the app can verify an update | Your login keychain (never GitHub); the public file in this repository |
| A GitHub **environment** named `release` with you as the required reviewer | Holding the secrets so the signing job cannot read them until you click Approve | GitHub repository settings |

## 0. Before you start

- [ ] You can sign in to <https://developer.apple.com/account> and the membership shows as active. Developer ID certificates can only be created by the **Account Holder** role [verified: A-cert]. For an individual membership that is you.
- [ ] Xcode is installed (this Mac has Xcode 26.6; any current Xcode is fine). Open it once so it finishes installing its components.
- [ ] You are an admin of the GitHub repository (you need the Settings tab).
- [ ] You have a password manager open. You will generate two passwords and one file you can never download again.

## 1. Create the Developer ID Application certificate

**Which one.** It must be **Developer ID Application** ("a certificate used to sign a Mac app") [verified: A-cert]. **Not** Developer ID **Installer** (that is for `.pkg` files, which Tadpole does not use in the alpha) [verified: A-cert]. **Not** "Apple Development", "Apple Distribution" or "Mac App Distribution": notarization rejects them with "The binary is not signed with a valid Developer ID certificate" [verified: A-issues]. You may have up to five Developer ID Application certificates [verified: A-cert].

**Easiest way, in Xcode** (it creates the private key in your keychain for you):

1. Xcode → **Settings** → **Accounts** [verified: A-xcode].
2. Select your Apple Account, then your team.
3. Click **Manage Certificates**.
4. In the lower-left corner click the **+** button and choose **Developer ID Application** from the menu [the menu and the **+** button: verified: A-xcode; that this menu offers *Developer ID Application*: verified only by a community answer in Apple's developer forums, so look for it].
5. Click **Done**.

**Other way, on the website** [verified: A-cert, A-csr]:

1. Keychain Access → menu **Keychain Access → Certificate Assistant → Request a Certificate from a Certificate Authority**. Enter your email, a **Common Name** (any name, for example `Tadpole signing key`), leave **CA Email Address** empty, choose **Saved to disk**, click **Continue**, save the `.certSigningRequest` file.
2. <https://developer.apple.com/account> → **Certificates, Identifiers & Profiles** → **Certificates** → the **+** button → under **Software** select **Developer ID** → **Continue** → select **Developer ID Application** → **Continue**.
3. **Choose File**, pick the `.certSigningRequest` file, **Continue**, **Download**. A `.cer` file appears in Downloads.
4. Double-click the `.cer` file. It appears under **My Certificates** in Keychain Access.

**Check it worked.** In Terminal:

```sh
security find-identity -v -p codesigning
```

You should see a line like `"Developer ID Application: Your Name (ABCDE12345)"`. The ten characters in the brackets are your **Team ID** (that bracket format is standard for these names [inferred]). Write down the whole quoted name and the Team ID. If the line is missing, the private key is not in your login keychain: redo step 1 in Xcode on this Mac.

## 2. Export the certificate as a `.p12` file with a password (for the CI route)

You need a copy of the certificate **with its private key** for GitHub. Choose a strong password now and save it in your password manager as "Tadpole signing p12 password".

**In Xcode** [verified: A-xcode]: Settings → Accounts → your team → **Manage Certificates** → **Control-click** the Developer ID Application certificate → **Export Certificate** → choose a folder, a file name (for example `tadpole-developer-id.p12`) and the password → **Save**.

**Or in Keychain Access** [verified: A-kc]: select the certificate **and its private key** under **My Certificates** (expand the certificate with the arrow and select both) → **File → Export Items** → choose the **Personal Information Exchange (.p12)** format [the format name: unverified] → **Save** → enter the password. If **Export Items** is dimmed, one selected item cannot be exported [verified: A-kc]; export from Xcode instead.

Then turn it into text for GitHub and put it on the clipboard:

```sh
base64 -i tadpole-developer-id.p12 | pbcopy
```

[`base64 -i` and `pbcopy` are standard macOS tools [inferred]; GitHub accepts a base64 text secret, and the 48 KB limit is far above a `.p12`: verified: G-sec.] Keep the clipboard until Part 6, step 5, or run the command again later. When you are finished with Part 6, **delete the `.p12` file** or keep it only in your password manager. Base64 is not encryption [verified: G-sec]: treat the text like the file.

## 3. Create the notarization credential: an App Store Connect API key

**Which one: a Team key.** Apple's page says there are Team keys and Individual keys, and that "Individual keys aren't able to use Provisioning endpoints, access [other areas], or `notaryTool`" (words lost in the page's text; read the sentence) [verified: A-key]. But the `notarytool` program on this Mac documents the issuer id as "Required for Team API Keys. Do not provide for Individual API Keys", which suggests individual keys are accepted [verified: `xcrun notarytool store-credentials --help`, Xcode 26.6, run on 2026-12-08]. The two disagree, so use a **Team key**, which is the documented route for `notarytool`'s Issuer ID [inferred]. Generating a Team key needs an **Admin** account in App Store Connect [verified: A-key]; as the account holder of an individual membership you should have that [inferred, [unverified] that an individual membership shows the **Team Keys** tab at all; if it does not, use Part 3b].

1. Sign in at <https://appstoreconnect.apple.com> [verified: A-key].
2. **Users and Access** → the **Integrations** tab → **App Store Connect API** in the left column → make sure the **Team Keys** tab is selected → **Generate API Key** (or the **+** button) [verified: A-key].
3. **Name:** `tadpole-notary` (for you only, not part of the key) [verified: A-key].
4. **Access (role):** choose **Developer** first [verified that a role is chosen: A-key; that **Developer** is enough for notarization: unverified]. If `notarytool` later answers that the key is not allowed, make a new key with **Admin**, and revoke the first one.
5. Click **Generate** [verified: A-key].
6. **Write down three things** (save all three in your password manager): the **Key ID** (shown in the key's row), the **Issuer ID** (a UUID shown above the list of keys [the location: unverified]), and the **`.p8` file**.
7. Click **Download API Key** next to the key. **You can download the `.p8` once.** Apple keeps no copy; if you lose it you must make a new key [verified: A-key]. Save it as `AuthKey_<KEYID>.p8` in a safe folder (not in the repository).
8. Turn the file into text: `base64 -i AuthKey_XXXXXXXXXX.p8 | pbcopy` (replace the name) [standard tools, [inferred]].

**Part 3b, the fallback: an app-specific password.** Use this if Part 3 does not work. It is used with your Apple ID email and your Team ID, and only for signing by hand from your own Mac (the release workflow supports the API key only). Your Apple Account needs two-factor authentication [verified: A-pw]. Sign in at <https://account.apple.com>, **Sign-In and Security** → **App-Specific Passwords** → **Generate an app-specific password**, name it `tadpole-notary` and follow the screen [verified: A-pw]. Save the password in your password manager.

**If the key is ever exposed** (pasted by mistake, seen in a log): revoke it in App Store Connect at once and make a new one [verified: A-key].

## 4. Put the credential in your own keychain, for testing

This stores the credential on **your Mac only**, under a name you choose, so you can test without typing it again. Replace the three values with yours [flags and the validation default verified: `xcrun notarytool store-credentials --help` on this Mac; see also A-notary].

```sh
xcrun notarytool store-credentials "tadpole-notary" \
  --key /path/to/AuthKey_XXXXXXXXXX.p8 \
  --key-id XXXXXXXXXX \
  --issuer 00000000-0000-0000-0000-000000000000
```

By default it sends a request to Apple to **validate** the credential before saving it, so a typo fails here [verified: `--validate/--no-validate (default: true)` in the same help]. Check it later with:

```sh
xcrun notarytool history --keychain-profile "tadpole-notary"
```

An empty list is fine; an error means the credential is wrong [`history` exists: verified in `xcrun notarytool history --help` on this Mac; the empty-list behaviour: unverified].

(Part 3b instead: `xcrun notarytool store-credentials "tadpole-notary" --apple-id you@example.com --team-id ABCDE12345` and it asks for the password at a secure prompt [verified: same help; A-notary].)

## 5. Test signing and notarizing on your Mac, before touching GitHub

The release workflow runs the **same scripts** you run here, so a pass on your Mac means the workflow's signing is very likely to pass [inferred]. The scripts are built by issues [#343](https://github.com/dills122/tadpole/issues/343) (bundle, signing options, disk image) and [#345](https://github.com/dills122/tadpole/issues/345) (workflow and `scripts/verify-release.sh`). **Until they merge, do 5a only; when they merge, do 5b.**

**5a. Today: check the certificate and credential (nothing is built).**

```sh
security find-identity -v -p codesigning        # shows your Developer ID Application line
xcrun notarytool history --keychain-profile "tadpole-notary"
```

**Update 2026-12-09:** the full rehearsal is now the one script `scripts/release-local.sh` ([Sign on your own Mac](#sign-on-your-own-mac)); `--dry-run` runs the checks of 5a and more without changing anything. The by-hand shape below stays for reference.

**5b. After #343 and #345 merge: a full rehearsal on a throwaway copy.** The exact flag names are written by those issues and will be in `docs/release.md`; the shape is:

```sh
scripts/make-app-bundle.sh --out /tmp/tadpole-sign-test \
  --identity "Developer ID Application: Your Name (ABCDE12345)"      # signs each program, then the app
xcrun notarytool submit /path/to/the.zip --keychain-profile "tadpole-notary" --wait
xcrun stapler staple /tmp/tadpole-sign-test/Tadpole.app
spctl -vvv --assess --type exec /tmp/tadpole-sign-test/Tadpole.app   # expect: accepted, source=Notarized Developer ID
scripts/verify-release.sh <the .dmg>
```

What each Apple command does:

- Signing uses **hardened runtime** and a **secure timestamp**; notarization fails without them [verified: A-issues]. `codesign -dvv <file>` shows a `Timestamp` line when it is there [verified: A-issues].
- You cannot upload a bare `.app`; you upload a zip made with `ditto -c -k --keepParent`, or a disk image (UDIF), which the notary service accepts [verified: A-notary]. The scripts do this.
- `notarytool submit … --wait` waits until Apple finishes. Most software finishes within 5 minutes and 98 percent within 15; Apple says "typically less than an hour" [verified: A-notary].
- `stapler staple` attaches the ticket so the app opens without a network. You can staple an app, a disk image or a package, but **not a zip** (staple the items first, then zip) [verified: A-notary].
- `spctl -vvv --assess --type exec <app>` asks Gatekeeper's question [verified: A-issues]. The `source=Notarized Developer ID` wording is [unverified].

Real files from a rehearsal go in `/tmp`, never in the repository.

## 6. Set up GitHub: the `release` environment and the secrets (the CI route; required)

**This is the path since 2026-12-10.** The quickest way to set the six secrets is the script, `bash scripts/set-release-secrets.sh` (run it with `--dry-run` first): it asks for the values, checks the files and sets the secrets, printing no value. The numbered steps below are the same thing by hand. **You do not need this part to sign on your own Mac** (the fallback).

**Do this before the first release run.** A workflow that names an environment that does not exist *creates it with no protection rules* [verified: G-env], which would let the signing job start with no approval gate.

1. In the repository on GitHub: **Settings** (top tab) → **Environments** (left sidebar) → **New environment** [verified: G-env]. Name it exactly `release`.
2. Tick **Required reviewers** and add **yourself** [verified: G-env]. Leave **Prevent self-review** **off**: you will be the one who pushes the tag and the one who approves, and that option blocks approving a run you started [verified: G-env]. (If a second reviewer ever exists, turn it on.)
3. Under deployment branches and tags, allow only tags matching `v*`, so that no other branch can use the secrets [the option exists: verified: G-env; the exact screen wording and how a tag pattern is entered: unverified].
4. Under **Environment secrets** click **Add secret**, enter the **name**, paste the **value**, click **Add secret**, once per row [verified: G-env]. Names are exact. Values come from the places in the last column.

| Secret name | What it is, in one line | Used for | Value comes from |
|---|---|---|---|
| `APPLE_DEVELOPER_ID_CERT_P12_BASE64` | The certificate and private key as base64 text | The job imports it into a temporary keychain and signs the programs, the app and the disk image | Part 2, the `pbcopy` text |
| `APPLE_DEVELOPER_ID_CERT_PASSWORD` | The password you chose when exporting | Unlocks the `.p12` in the job | Your password manager, Part 2 |
| `APPLE_TEAM_ID` | The ten-character Team ID | Names the signing identity; not secret in itself | The bracket in `security find-identity` output, Part 1 |
| `APPLE_NOTARY_KEY_P8_BASE64` | The `.p8` file as base64 text | Lets the job upload to Apple's notary service | Part 3, step 8 |
| `APPLE_NOTARY_KEY_ID` | The Key ID | Identifies the API key | Part 3, step 6 |
| `APPLE_NOTARY_ISSUER_ID` | The Issuer ID (a UUID) | Identifies your team to the API | Part 3, step 6 |

These secrets are only available to jobs that use the `release` environment, and only after its rules (your approval) pass [verified: G-env]. They are not passed to workflows triggered from a fork [verified: G-sec]. GitHub redacts a secret's exact value in logs, but encoded or changed forms are not always caught, which is why the workflow never prints them [verified: G-sec says to mask sensitive values and that secrets must not be printed]. After the values are saved, GitHub does not show them again; to change one you enter a new value [inferred].

5. Tell the orchestrator **"the `release` environment and six secrets are in place"** (names only). It cannot see them. The workflow ([#345](https://github.com/dills122/tadpole/issues/345)) uses them; nothing else needs them.

## 7. Release day on GitHub (the path)

Superseded in its details 2026-12-10: the current steps, with no release command typed, are in the [alpha.2 release-day checklist](alpha2-checklist.md) (section 3 onwards) and [Release in CI](../release.md#per-release). The older list below is kept for the record. On your own Mac (the fallback), see [Sign on your own Mac](#sign-on-your-own-mac) above.

1. `main` is green and the release issues are merged.
2. ~~In Terminal: `git tag v0.1.0-alpha.1 && git push origin v0.1.0-alpha.1`~~ **Now:** create the tag on GitHub's web page (Code, the branch dropdown, Tags, type the name, Create tag; [alpha.2 checklist 3.2](alpha2-checklist.md)). Workers and the orchestrator never make a release tag.
3. **Actions** tab → the **Release** run. It stops at the signing job and shows **Review deployments**. Click it, tick `release`, click **Approve and deploy**. [The button wording is [unverified]; the approval gate itself: verified: G-env.]
4. When the run ends, open **Releases**. There is a **draft pre-release** with the disk image and `SHA256SUMS`. Read the notes.
5. On your own Mac, download both files from the draft and run `shasum -a 256 -c SHA256SUMS`, `xcrun stapler validate Tadpole-*.dmg` and `spctl -vvv --assess --type open --context context:primary-signature Tadpole-*.dmg` [the second and third commands exist on macOS [inferred]; their exact output is [unverified]]. Then follow the [clean-account walkthrough](https://github.com/dills122/tadpole/issues/351).
6. Click **Publish release** only when all of it passes. Because of the decision of 2026-12-08, an unsigned image is **not** published; unsigned builds from the workflow stay as downloadable artifacts for your own testing.

## 8. If notarization fails

**On your own Mac,** start with the short first-run helper in [`docs/release.md`](../release.md#if-notarization-fails); it points back here for Apple's full list.

First get the log; do it even when a run succeeds, because warnings show up there [verified: A-notary]:

```sh
xcrun notarytool submit the.zip --keychain-profile "tadpole-notary" --wait    # prints an id
xcrun notarytool log <the id> --keychain-profile "tadpole-notary" log.json
```

The log is JSON with a list of `issues`, each with a `message`, a `path` and a `severity` [verified: A-notary]. The usual ones, from Apple's own list [verified: A-issues]:

| Message | Cause | Fix |
|---|---|---|
| The signature of the binary is invalid. | Something was not signed, or the bundle was changed after signing | Re-run the signing script from a clean build; test with `codesign -vvv --deep --strict <app>` |
| The binary is not signed with a valid Developer ID certificate. | A different certificate type was used | Use the **Developer ID Application** identity (Part 1) |
| The signature does not include a secure timestamp. | Signed without `--timestamp` (or offline) | Re-sign with the timestamp option; the Mac or runner needs internet access |
| The executable does not have the hardened runtime enabled. | Signed without `--options runtime` | Re-sign with it |
| The executable requests the com.apple.security.get-task-allow entitlement. | A debug build entitlement | Build for release; do not sign with that entitlement |
| The binary uses an SDK older than the 10.9 SDK. | A very old build tool | Not expected here; report it |

Fix the cause, build again, and submit again; a rejected submission cannot be repaired in place. If the problem is not in the list, send the orchestrator the **log's `issues` entries** (message and path only; no credentials). Other problems:

- **A credential error** (for example "invalid credentials" or a 401): the key, the Key ID or the Issuer ID is wrong or revoked. Run `xcrun notarytool history --keychain-profile "tadpole-notary"` on your Mac; if that works, the GitHub secret text is wrong (check the base64 text has no line breaks added when pasted).
- **It stays "In Progress" for a long time:** Apple says most finish in minutes and "typically less than an hour" [verified: A-notary]. Wait; do not submit again at once.
- **A certificate that expires later:** macOS checks the certificate when someone installs the app, and an app signed while the certificate was valid keeps opening after the certificate expires [verified: A-cert]. You will need a new certificate for later releases.
- **The certificate or key was exposed:** revoke the certificate in Certificates, Identifiers & Profiles (the page "Revoke a certificate" exists under the same help section [listed in A-cert's navigation]) and revoke the API key in App Store Connect [verified: A-key]; then repeat Parts 1 to 3 and update the secrets.

## 9. What it costs

- **Apple:** the Apple Developer Program membership you already have, 99 USD per membership year [verified: <https://developer.apple.com/programs/>]. **Nothing more** for the certificate, the API key or notarization: an Apple forum answer says membership covers notarizing Mac apps at no additional fee [community answer: <https://developer.apple.com/forums/thread/746992>; no Apple page found that says it directly, so [unverified] officially].
- **GitHub:** nothing. Environments and environment secrets are available in public repositories on all current plans [verified: G-env], and standard GitHub-hosted runners are free in public repositories [verified: G-bill]. The release job uses a standard macOS runner. If the repository were ever made private on a free plan, environment protection would stop applying [verified: G-env]: do not do that without redoing Part 6.

## 10. What you can do without any of this

Everything except signing and notarizing: build, ad hoc sign, an unsigned disk image, checksums, the draft release and the whole install flow on your own Macs. Those unsigned builds are for **your own testing** (workflow artifacts), **not a published release**. See [section 7.2 of the design](../design/install-and-setup.md#72-what-works-without-signing-the-unsigned-build-and-gatekeeper).

## 11. Updates: the update key and the Cloudflare site

For the in-app updater ([design/updates.md](../design/updates.md)). You do these once. **Since 2026-12-10 the private key also goes into the GitHub secret `SPARKLE_ED25519_PRIVATE_KEY`** (owner decision), by `scripts/set-sparkle-key.sh`, which also makes your offline backups; no deploy token is created on your Mac.

1. **Fetch Sparkle's tools** (they come with the pinned package; nothing is installed): `cd app && swift package resolve`.
2. **Make the update key**: `bash scripts/sparkle-keygen.sh --write`. macOS may ask whether `generate_keys` may use your keychain: click **Allow**. The script prints **only the public key** and puts it in `scripts/sparkle-public-key.txt`; the private key stays in your login keychain and is never shown. Commit that one public file.
3. **Back up the key and load the secret with one script**: plug in two backup disks, run `cd /Users/dsteele/tadpole-release`, then `bash scripts/set-sparkle-key.sh --backup-to /Volumes/TadpoleBackup1 --backup-to /Volumes/TadpoleBackup2` (replace those example names with your disks' names as Finder shows them; `--dry-run` first; one `--backup-to` per disk). It exports the key to a private temporary folder, copies it to both disks, sets the secret and deletes its temporary file. Then unplug the disks, keep them in two places, and write down (not on the disks) the file name, where each is and the first eight characters of the public key. Nothing in iCloud, Dropbox or Git. ~~Export by hand to the Desktop~~ is superseded. Details: [release guide](../release.md#the-update-key-made-once-kept-offline-loaded-once). If you lose all copies and the secret, every installed Tadpole needs a manual download for the next version.
4. **Create the Cloudflare Pages project** (the one dashboard visit): Workers & Pages, create a Pages project **from this GitHub repository** (authorize Cloudflare's GitHub app when asked). Production branch: **`site`** (it may not exist yet: the first appcast push creates it; set it under Settings, Build, Branch control). Build command: empty (or `exit 0`). **Preview branches: None**, or every branch anyone pushes starts a build against the 500 a month of the free plan. Custom domain: `tadpole.shrimpworks.dev`. [Facts and what is unverified: design/updates.md, section 5.2.]
5. **On release day (CI):** the `sign` job signs the image **and the feed** (`appcast.xml`) with the secret key, and the `Appcast` workflow puts the feed on `site` by itself after you click Publish ([release guide](../release.md#the-update-feed-after-you-publish)); you type nothing. **On the fallback Mac route:** `scripts/release-local.sh` on the tag signs the image **and the feed** with the key in your keychain; the keychain may ask once more for the feed: choose Allow. The app accepts only a signed feed (`SURequireSignedFeed`, #548). After the draft release is checked and **published** on GitHub, run `scripts/release-local.sh --publish-appcast`. It refuses unless the release is public, its disk image is exactly the one that was signed, both signatures verify and the site does not already offer a newer build, then pushes `appcast.xml` to the `site` branch (never `main`). Do not edit `appcast.xml` by hand after it is signed: any edit breaks its signature and every copy of the app ignores it.
6. **Test a real update** before wider sharing. Install an older signed build that supports in-app updates. Publish the newer release and wait for its signed feed to go live. In the older app, open **Settings** in the sidebar and choose **Updates** > **Check now**. Install the update. After the app relaunches, choose **Finish Updating…** if offered and follow the guide to update the helper programs. Record what happened.

## Quick checklist

- [ ] 0. Membership active, Xcode installed, GitHub admin
- [ ] 1. Developer ID **Application** certificate; `security find-identity` shows it; Team ID noted
- [ ] 2. `.p12` exported with a password (the script `set-release-secrets.sh` reads it)
- [ ] 3. API key: Key ID, Issuer ID, `.p8` saved (downloaded once); base64 text ready
- [ ] 4. `store-credentials` done; `history` works
- [ ] 5a. Certificate and credential checked · 5b. Rehearsal passed (after #343 and #345)
- [ ] 6. Environment `release` with you as reviewer; six secrets by name (`scripts/set-release-secrets.sh`); deployment limited to `v*` tags
- [ ] 7. CI route: tag made on the web page, **Approve** clicked, draft looked at, then **Publish release** (fallback on your Mac: `scripts/release-local.sh --publish-draft`)
- [ ] 11. (Updates) `swift package resolve`, `scripts/sparkle-keygen.sh --write` and committed, `scripts/set-sparkle-key.sh --backup-to ... --backup-to ...` (two disks, kept apart), Cloudflare Pages project (production branch `site`, previews None, domain set); per release the feed is committed by the `Appcast` workflow after you publish; one real update tested

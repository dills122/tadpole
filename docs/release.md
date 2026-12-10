# Releasing Tadpole

2026-12-09 · how a Tadpole release is built, checked and published · the design is [install and setup, section 7](design/install-and-setup.md#7-release-pipeline); the owner's one-time Apple and GitHub setup is the [owner signing checklist](release/owner-signing-checklist.md); the ordered release-day commands for the second alpha are in the [alpha.2 release-day checklist](release/alpha2-checklist.md). Evidence labels as in the [swarm charter](swarm-charter.md): [measured], [inferred], [unverified].

**The rule (owner decision 7): signed from day one.** A release is published only as a signed, notarized disk image. **The easy way to sign is on your own Mac** with one script and your own keychain ([Sign on your own Mac](#sign-on-your-own-mac)); it needs no GitHub secret. The GitHub workflow can also sign and notarize, but only when the owner has added the signing secrets behind the approval gate described in section 2, which is now an optional, later route. An unsigned image is a build for the owner's own testing; nothing publishes it. No certificate, key or password is ever stored in this repository; only the secret **names** appear here.

## What is where

| Piece | What it does |
|---|---|
| `.github/workflows/release.yml` | The release workflow: tag to build, optional sign and notarize, disk image, checksums, **draft** pre-release |
| `scripts/release-local.sh` | **The sign-on-my-Mac route**: one command that checks what it needs, then builds, signs, notarizes, staples, checksums and checks a release on your own Mac and leaves it in `dist/`; with `--publish-draft` it also makes a **draft** pre-release (see [Sign on your own Mac](#sign-on-your-own-mac)). It calls the scripts below; it does not repeat them |
| `scripts/publish-appcast.sh` | Puts the signed `appcast.xml` on the `site` branch (never `main`) that Cloudflare Pages serves at `https://tadpole.shrimpworks.dev/`; run through `scripts/release-local.sh --publish-appcast`, after the release is public. Refuses unless the release is published, its image is the signed one, both signatures verify and the site has no newer build |
| `scripts/sparkle-keygen.sh`, `scripts/sparkle-public-key.txt`, `scripts/lib-sparkle.sh` | The update key: made once into your login keychain (`--write` puts only the public half in the text file, which is committed), and the one place that names the feed address, the pinned Sparkle version and the `site` branch |
| `scripts/set-version.sh` | One version for every program, from the tag (`v0.1.0-alpha.1` gives `0.1.0-alpha.1`); off a tag the text is `0.1.0-alpha.1+<short hash>` |
| `scripts/make-app-bundle.sh` | Builds `Tadpole.app`; `--helpers` adds `tadpole`, `tadpoled` and the shim (as `tadpole-git-shim`) under `Contents/Helpers`; `--identity` signs for distribution (programs first, then the app, hardened runtime, no `--deep`) |
| `scripts/make-dmg.sh` | Makes `Tadpole-<version>.dmg` (the app, a link to Applications, a short Read Me); without `--identity` the file is named `-unsigned` |
| `scripts/notarize.sh` | Sends the app or the image to Apple, waits, staples the ticket |
| build commit | The workflow builds the programs with `TADPOLE_BUILD_COMMIT` set to the commit, so `tadpole trust` can show which commit a build came from. By hand, set it yourself: `TADPOLE_BUILD_COMMIT=$(git rev-parse HEAD) cargo build --release ...` (section 3) |
| `scripts/make-sbom.sh` | Writes `tadpole-<version>.sbom.cdx.json`, a CycloneDX 1.5 bill of materials: the three programs and every crate they link, with the versions and SHA-256 checksums from `Cargo.lock`. Offline; fails if the Swift app ever gains a package. The workflow runs it after the build, checksums it in `SHA256SUMS` and attaches it to the release |
| `scripts/verify-release.sh` | Checks a finished image: checksum, mount, layout, versions, signatures, Developer ID checks when signed, then the alpha smoke test on the programs inside |

## Sign on your own Mac

2026-12-09 · owner request (relayed by the orchestrator; kept outside Git): signing through GitHub, an environment plus six secrets, is too much to set up. This is the way to a signed release that needs only your Mac. Nothing here needs a GitHub secret, and no secret is ever read, printed or written by the script. The GitHub route (section 2) stays documented as an optional, later way. Evidence: the script's own test passes with fake signing tools [measured, one Mac]; a real signature, a real notarization and the first open on another Mac have **not** been seen [unverified on a real Mac].

**You need three things on this Mac**, all made once ([checklist](release/owner-signing-checklist.md), Parts 1, 3, 4 and 11):

- the **Developer ID Application** certificate with its private key in your login keychain. Check: `security find-identity -v -p codesigning` shows one line starting `Developer ID Application:`.
- an App Store Connect **API key**, stored in your keychain under the name `tadpole-notary` (command 1).
- the **update signing key** (a Sparkle EdDSA key): its private half in your login keychain, its public half committed in `scripts/sparkle-public-key.txt` (`bash scripts/sparkle-keygen.sh --write`; [checklist Part 11](release/owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site)). **Without a real key committed the script refuses every release**, because the app could never verify an update. Sparkle's tools come with the pinned package: `cd app && swift package resolve` (in the checkout you release from).

**The commands** (the full ordered list, with checks and rollback, is the [alpha.2 release-day checklist](release/alpha2-checklist.md))

1. **Once:** store the notary credential. Use your own key file path, Key ID and Issuer ID; Apple checks them before they are saved, and the key file is read by Apple's tool only.

   ```sh
   xcrun notarytool store-credentials "tadpole-notary" --key /path/to/AuthKey_KEYID.p8 --key-id KEYID --issuer ISSUER-UUID
   ```

2. **Release day:** first merge the release changes and confirm CI on `main` is green. Then make the tag **on `main`** and push it (your own step; the script never makes a tag. With `--publish-draft` it refuses a tag that is not on `main` or whose CI has not passed, and so does the `verify` job of the Release run the push starts, but check first so you do not push a bad tag): `git checkout main && git pull && git tag v0.1.0-alpha.1 && git push origin v0.1.0-alpha.1`. Then, from a clean checkout of that tag, run the script. `--dry-run` first is free: it checks everything, prints the plan and changes nothing.

   ```sh
   git checkout v0.1.0-alpha.1
   (cd app && swift package resolve)      # Sparkle's signing tools; the script refuses without them
   scripts/release-local.sh --dry-run
   scripts/release-local.sh --publish-draft
   ```

   Use a full clone, not a shallow one: the app's build number is the commit count, and Sparkle compares build numbers. The version in the repository stays `0.0.0`; the script sets the tag's version in its own checkout and puts it back (`scripts/set-version.sh` touches `Cargo.toml`, `Cargo.lock` and two crate manifests only).

3. **Check the draft:** the release is only a **draft** pre-release, so nobody can see it yet.

   ```sh
   gh release list --limit 3                                      # the new entry shows Draft and Pre-release [the wording of this list is unverified]
   (cd dist && shasum -a 256 -c SHA256SUMS && xcrun stapler validate Tadpole-*.dmg)
   ```

   Then open the Releases page, open the draft, read the notes, keep **Set as a pre-release** ticked and click **Publish release** only when you are happy. That click is the only thing that makes it public, and the script never makes it. Run the clean-account walkthrough ([#351](https://github.com/dills122/tadpole/issues/351)) on the downloaded image before telling testers.

4. **Updates, after the release is public:** the draft run also wrote `dist/appcast.xml`, signed with your update key (the image and the feed itself). It is **not** on the update site yet. Once you have clicked **Publish release**, run `scripts/release-local.sh --publish-appcast --dry-run`, then `scripts/release-local.sh --publish-appcast`. It does not build again (a new build would be a different image that the signature would not fit). It pushes one commit to the `site` branch, nothing else.

Pushing the tag also starts the GitHub **Release** workflow. If you have not set up its environment and secrets (the optional route), its `sign` job stops with "These secrets are missing" and nothing is signed or published; **only that one failure is expected.** Look at the run: if its `verify` job failed ("The tagged commit is not on main" or "CI's check has not passed"), the tag is on the wrong commit or CI has not finished. Stop: do not publish the draft, delete the tag and draft, and tag again after fixing. If you ever turn the GitHub route on, do the environment steps of checklist Part 6 first.

**What the script checks first** (it lists everything that is wrong at once, in plain words, with the fix, and changes nothing until all of it is right): this is a Mac with the needed tools; exactly one `Developer ID Application` identity is in the keychain (zero or several is refused unless you pass `--identity "<full name>"` or set `TADPOLE_SIGN_IDENTITY`; if two certificates share one name, pass the 40-letter hash that the refusal prints); `xcrun notarytool history --keychain-profile tadpole-notary` works; the Git checkout is clean and is on a tag (a build of `main` is allowed for your own testing and says it is not a release; it refuses `--publish-draft`; with `--publish-draft` it also asks GitHub whether the tag is there and points at the commit being built, whether that commit is on `main` and whether CI's `check` passed on it, and refuses if not); a real update public key is committed, Sparkle's tools are present and the private key in your keychain is the one that public key belongs to (the private half is never read); the version comes from the tag through `scripts/set-version.sh`; at least 5 GB are free; no `~/.tadpole/` folder is on `PATH`.

**What it does**, with the scripts you already know: sets the version, one release build, `scripts/make-app-bundle.sh` (programs first, then the app, hardened runtime, secure timestamp), `scripts/notarize.sh` on the app, `scripts/make-dmg.sh`, `scripts/notarize.sh` on the image, `scripts/make-sbom.sh`, `SHA256SUMS`, then `stapler validate`, `spctl` and `scripts/verify-release.sh`. It puts the development version back, and on a tag it then signs the finished image for updates and writes `appcast.xml` (Sparkle's `generate_appcast`), checks that signature, the address and the build number, and signs the feed itself (`sign_update`, because the app accepts only a signed feed, #548). It leaves everything in `dist/` and ends with a short summary of what was made and what passed. `--out DIR` puts the files elsewhere.

**What it never does:** read or print a secret (the signing key stays in your keychain and the notary credential in its profile; the update key is only asked to sign, its public half only looked up), turn on command tracing, make or push a tag, publish a release (only a draft; every release command carries `--draft`), or change a setting outside this checkout and `dist/`. The one thing it can send anywhere is the separate `--publish-appcast` run above, which pushes `appcast.xml` to the `site` branch and nothing to `main`.

## If notarization fails

A first-run helper for [Sign on your own Mac](#sign-on-your-own-mac). `scripts/release-local.sh` stops at the first problem, says what stopped and leaves nothing published; running it again is safe (it replaces its own files in `dist/` and puts the version back each time). The full beginner list, with Apple's pages, is [checklist Part 8](release/owner-signing-checklist.md#8-if-notarization-fails); this is the short path, in the order to try.

1. **Read what was printed.** When Apple's answer is anything but Accepted, the script prints the submission id and Apple's list of issues (a message and a path each). Nothing was stapled and nothing went to GitHub.
2. **Get Apple's full log** if the list is not enough. The id is in the output; `history` lists recent ones:

   ```sh
   xcrun notarytool history --keychain-profile "tadpole-notary"
   xcrun notarytool log <the id> --keychain-profile "tadpole-notary"
   ```

3. **Match the message.** The script always signs with a Developer ID Application identity, the hardened runtime and a secure timestamp, so the usual causes below are the ones left [inferred from the script; not seen on a real Mac]:

   | Apple's message | Most likely cause here | What to do |
   |---|---|---|
   | The signature does not include a secure timestamp. | The Mac could not reach Apple's timestamp service while signing | Check the internet connection and run the script again |
   | The signature of the binary is invalid. | A file changed after it was signed | Run the script again; never repackage a signed app by hand |
   | The binary is not signed with a valid Developer ID certificate. | Not expected: the script refuses any other identity type | Run `security find-identity -v -p codesigning`; send the message and path below |
   | The executable does not have the hardened runtime enabled, or requests `com.apple.security.get-task-allow`. | Not expected from a release build | Send the message and path below |

   The rest of Apple's list is in [checklist Part 8](release/owner-signing-checklist.md#8-if-notarization-fails).
4. **A credential error** (a 401, "invalid credentials", "could not find the profile"). The script checks the profile before it builds, so this means the key was revoked or expired in the meantime. Fix the stored credential: make a new API key if needed ([checklist Part 3](release/owner-signing-checklist.md#3-create-the-notarization-credential-an-app-store-connect-api-key)), store it again with `xcrun notarytool store-credentials "tadpole-notary" ...` (command 1 above), and run the script again.
5. **A long wait.** Apple says most submissions finish in minutes and "typically less than an hour". Wait; do not stop and start again at once. If you do press Ctrl-C, the submission carries on at Apple's end and the script's next run makes a new one; that costs only time.
6. **Gatekeeper (`spctl`) refuses after Apple said Accepted.** Run `spctl -a -vvv -t exec dist/Tadpole.app` and send its output [unverified: what it prints in this case].
7. **A password prompt when signing** [unverified on a real Mac]. macOS may ask to let `codesign` use the private key in your login keychain. Enter your Mac password and choose Always Allow. If the script says the key is not available, unlock the login keychain in Keychain Access and run again.

If the cause is not in this list, send the orchestrator the **message and path** of each issue, and nothing else: no key file, Key ID, Issuer ID, password or token.

## 1. Rehearse without any secret (a manual run)

This builds an **unsigned** image and keeps it as a workflow artifact. It does not sign, does not read a secret and does not create a release.

1. GitHub, **Actions**, **Release**, **Run workflow**, pick a branch, **Run workflow**. Or: `gh workflow run release.yml --ref <branch>`.
2. When it ends, open the run and download the artifact `unsigned-image`: `Tadpole-<version>-unsigned.dmg` and `SHA256SUMS`. It is kept for 14 days.
3. To open it on your own Mac, follow [install and setup, section 7.2](design/install-and-setup.md#72-what-works-without-signing-the-unsigned-build-and-gatekeeper) [the first-open steps are [unverified] on a real Mac; issue [#351](https://github.com/dills122/tadpole/issues/351)].

The same steps run on a tag too, so a tag run also leaves an `unsigned-image` artifact; only the signed files are ever attached to a release.

## 2. Release day on GitHub (optional, later)

**This is the optional route.** The easy way is [Sign on your own Mac](#sign-on-your-own-mac), which needs none of the GitHub setup below. Use this route only if you later want GitHub to sign for you. The first alpha is not published unsigned on either route.

One-time setup first: [owner signing checklist](release/owner-signing-checklist.md), Parts 1 to 6 (Part 6 is the GitHub environment and the six secrets).

1. Merge the release changes and confirm CI on `main` is green.
2. Tag `main` and push the tag (a worker or the orchestrator never pushes a release tag; this is the owner's step):
   `git tag v0.1.0-alpha.1 && git push origin v0.1.0-alpha.1`
3. The **Release** run starts and runs `verify` (the tag is a version, the commit is on `main`, CI's `check` passed on exactly that commit; the full test suite is not run again) and `build` (one release build, an unsigned image, the checks, the smoke test).
4. The `sign` job waits for you: **Actions, the run, Review deployments, Approve**. Only then are the secrets available to it. **Before you click Approve, look at the approval screen and check two things:** the ref is the tag you just pushed, and its commit is the one you merged on `main`. The tag's own copy of `release.yml` is what runs, so approve only a tag you made.
5. `sign` imports the certificate into a temporary keychain, signs the programs and the app, notarizes and staples the app, makes and signs the image, and then **deletes the keychain and its private key** (a step checks that no signing identity is left on the runner). Only after that does it notarize and staple the image and run `scripts/verify-release.sh` with the Developer ID checks on, because that script runs the programs inside the image and they contain code from third-party crates. A step that always runs deletes the keychain again as a backstop.
6. `publish` (the only job with permission to write to the repository) creates a **draft pre-release** with the image, `SHA256SUMS` and the notes.
7. **Releases, the draft, Edit.** Read the notes, check the files, keep **Set as a pre-release** ticked, click **Publish release**. That click is the only thing that makes it public.
8. Run the clean-account walkthrough ([#351](https://github.com/dills122/tadpole/issues/351)) on the downloaded image before telling testers.

If the secrets are missing, the `sign` job stops with a message naming the missing ones; nothing is signed or published.

### The six secrets

Environment `release` (repository Settings, Environments), required reviewer = the owner, deployments limited to `v*` tags. They must be **environment secrets** of `release`, never repository secrets: a repository secret can be read by a workflow on any branch, which defeats the `v*` rule. Also add a **tag ruleset** (Settings, Rules, Rulesets, target tags, pattern `v*`) that lets only you create `v*` tags: the approval gate is only as good as who can push a tag [the screen wording is [unverified]]. Exactly these names:

| Name | What it is |
|---|---|
| `APPLE_DEVELOPER_ID_CERT_P12_BASE64` | the Developer ID Application certificate and its private key (`.p12`), as base64 text |
| `APPLE_DEVELOPER_ID_CERT_PASSWORD` | the `.p12` password |
| `APPLE_TEAM_ID` | the ten-character Team ID in the signing identity's name |
| `APPLE_NOTARY_KEY_P8_BASE64` | the App Store Connect API key file (`.p8`), as base64 text |
| `APPLE_NOTARY_KEY_ID` | the API key's Key ID |
| `APPLE_NOTARY_ISSUER_ID` | the team's Issuer ID |

The workflow supports notarizing with an App Store Connect API key only. An app-specific password is for signing by hand (section 3).

How the workflow keeps them out of logs: only the steps that need a secret receive it; decoded files are made readable by the job's user only, live in the runner's temporary folder and are deleted in the same job; the temporary keychain password is made inside the job, masked and never kept; the signing identity is passed by its hash, so no certificate name is printed; no step turns on command tracing. One thing was weighed and accepted: `security import` can only take the certificate password on its command line, so for a moment another process on the same runner could read it with `ps`. The runner is a single-job virtual machine that is thrown away, and the value is masked in the log. The private key may be used without a prompt only by `codesign` and `security`, not by any program. [inferred from the workflow text: the first approved run is the real test of the log; look at it once.]

## 3. Signing and notarizing by hand

This route needs no GitHub secrets. **`scripts/release-local.sh` ([Sign on your own Mac](#sign-on-your-own-mac)) runs exactly these steps for you, with checks first;** the commands below are the same steps written out, for a first rehearsal or if you want to run them one at a time. Either credential works with a keychain profile (checklist Part 4): an API key (`xcrun notarytool store-credentials "tadpole-notary" --key … --key-id … --issuer …`) or an app-specific password (`xcrun notarytool store-credentials "tadpole-notary" --apple-id … --team-id …`, which asks for the password at a prompt).

From a clean checkout of the tag, on your Mac:

```sh
V=0.1.0-alpha.1
IDENT="Developer ID Application: Your Name (ABCDE12345)"    # the line from: security find-identity -v -p codesigning
OUT="$HOME/tadpole-release"

scripts/set-version.sh --version "$V"          # edits Cargo.toml and Cargo.lock in this checkout only
TADPOLE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --release --locked -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim
scripts/make-app-bundle.sh --helpers target/release --out "$OUT" --version "$V" --identity "$IDENT"
scripts/notarize.sh "$OUT/Tadpole.app" --keychain-profile tadpole-notary
scripts/make-dmg.sh --app "$OUT/Tadpole.app" --out "$OUT" --identity "$IDENT"
scripts/notarize.sh "$OUT/Tadpole-$V.dmg" --keychain-profile tadpole-notary
(cd "$OUT" && shasum -a 256 "Tadpole-$V.dmg" > SHA256SUMS)
scripts/verify-release.sh "$OUT/Tadpole-$V.dmg"
git checkout -- Cargo.toml Cargo.lock crates   # put the development version back
```

Then upload by hand: `gh release create "v$V" "$OUT/Tadpole-$V.dmg" "$OUT/SHA256SUMS" --draft --prerelease --title "Tadpole $V" --notes "…"`, and publish it from the Releases page as in section 2, step 7. With an API key instead of a profile, `scripts/notarize.sh` also takes `--key FILE.p8 --key-id ID --issuer ID`. This by-hand route makes no appcast and signs nothing for updates; only `scripts/release-local.sh` does (section 4).

The two notarizations (app first, then the image) are on purpose: the app then carries its own ticket and opens offline even when it is dragged out of the image [inferred]. Pass the same `$V` to `set-version.sh` and `make-app-bundle.sh`: without `--version`, the bundle takes its text from Git, which off a tag adds `+<short hash>`.

## Turning on the build provenance attestation (#391)

The SBOM ([#390](https://github.com/dills122/tadpole/issues/390)) is in the workflow. The attestation is not: it adds an action and publishes a signed record, so it waits for the owner's yes in [#387](https://github.com/dills122/tadpole/issues/387). Until then the release notes carry the tag, the full commit, the run link and the SHA-256 lines, and nothing claims an attestation. When the owner says yes, enabling it is four pastes into `.github/workflows/release.yml`. The text below was checked against the action's README on 2026-12-09 [measured: `gh api repos/actions/attest`], but no attested run has happened, so the first real tag run is the test [unverified].

**1. In the `sign` job, replace its `permissions:` block** (this job only; `contents: write` stays in `publish`):

```yaml
    permissions:
      contents: read
      id-token: write
      attestations: write
      artifact-metadata: write
```

**2. After the step "Write SHA256SUMS and the release notes, then check the image" and before "Keep the signed release files", add:**

```yaml
      # Attest the final bytes: after signing, stapling and checksumming.
      - name: Attest where these files were built (build provenance)
        uses: actions/attest@1e69f48acb82d1966a394da916b4c1698aa569d6 # v4.2.2
        with:
          subject-path: |
            ${{ runner.temp }}/signed/Tadpole-*.dmg
            ${{ runner.temp }}/signed/SHA256SUMS
            ${{ runner.temp }}/signed/tadpole-*.sbom.cdx.json
```

With no `predicate-type` and no `sbom-path` the action makes a SLSA build provenance attestation. Re-check the SHA before pasting: `gh api repos/actions/attest/tags -q '.[] | select(.name=="v4.2.2") | .commit.sha'` must print `1e69f48acb82d1966a394da916b4c1698aa569d6`; a newer tag needs its own SHA in the same line.

**3. In the release notes step, add these lines inside the `{ ... } > RELEASE_NOTES.md` block, replacing the `TODO(#391` comment there:**

```sh
            echo "- Where it was built: gh attestation verify Tadpole-$VERSION.dmg --repo $GITHUB_REPOSITORY"
            echo "- The same check works for SHA256SUMS and the bill of materials."
```

**4. Delete the `TODO(#391` comment in the `sign` job.** After the first attested tag run, confirm by hand: `gh attestation verify Tadpole-<version>.dmg --repo <owner>/<repo>` passes on the downloaded file, then record the output in the PR. The claim in the docs is "SLSA build level 2 at most" and only after that verification ([trust design, section 3.2](design/trust-and-provenance.md)).

**Optional, a second record** [unverified]: an SBOM attestation that ties the bill of materials to the image, as a further step after step 2:

```yaml
      - name: Attest the bill of materials against the image
        uses: actions/attest@1e69f48acb82d1966a394da916b4c1698aa569d6 # v4.2.2
        with:
          subject-path: ${{ runner.temp }}/signed/Tadpole-*.dmg
          sbom-path: ${{ runner.temp }}/signed/tadpole-*.sbom.cdx.json
```

## 4. Checking a download

How the app itself finds and installs a new release (decided 2026-12-09: Sparkle for the app bundle, Finish updating for the programs; **slice 1 is built, not yet run on a real Mac**): `release-local.sh` signs the finished image for updates with an EdDSA key in your login keychain (made once with `scripts/sparkle-keygen.sh`; never a GitHub secret) and writes `dist/appcast.xml`; after you publish the release, `scripts/release-local.sh --publish-appcast` puts it on the update site, a Cloudflare Pages site fed from the `site` branch, at `https://tadpole.shrimpworks.dev/appcast.xml`. The one-time steps are Part 11 of the [owner signing checklist](release/owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site); the design and its labelled vendor facts are in [design/updates.md](design/updates.md). **The GitHub workflow route does not make an appcast** and would need the private key as a secret, which the owner decided against. The earlier own-updater plan is superseded: [design/updates-own-updater.md](design/updates-own-updater.md).


```sh
shasum -a 256 -c SHA256SUMS      # in the folder holding the image and SHA256SUMS
scripts/verify-release.sh Tadpole-<version>.dmg
```

`verify-release.sh` prints PASS, FAIL or SKIP for each check. A SKIP always says why (for example, an unsigned image has no Developer ID checks to run). Any FAIL means do not publish. The script runs the programs inside the image (`tadpole --version`, then the smoke test) only after the checksum, signature and Developer ID checks have all passed; a rejected image is never executed. On a Mac where Tadpole is already set up, it leaves the live shim folder out of the smoke test's search path so the test cannot mistake it for the real Git.

## 5. If something fails

| What you see | What it means | What to do |
|---|---|---|
| `verify`: "The tagged commit is not on main" | The tag was made on another branch | Delete the tag, tag the commit on `main` |
| `verify`: "CI's check has not passed" | CI has not finished or failed on that commit | Wait for CI on `main`, fix if red, then tag again (new tag name if the old one was pushed) |
| `sign`: "These secrets are missing" | Part 6 of the checklist is not finished | Add the named secrets; nothing was published |
| `notarize.sh`: "Apple's answer was 'Invalid'" | Apple rejected a file; the issues list is printed below it | Read the issues; the common ones are in checklist Part 8 [Apple's list] |
| `release-local.sh`: "STOPPED. Apple did not accept ..." | Apple rejected a file when signing on your own Mac | [If notarization fails](#if-notarization-fails) |
| `release-local.sh`: "There is no update key yet" / "Sparkle's tools ... are not in" / "The update signing key is not in your login keychain" / "a different key from the public key committed" | The update key is not made, not committed, or not the one in this keychain, or `swift package resolve` was not run | Follow the message: [checklist Part 11](release/owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site); never overwrite either key by hand |
| `publish-appcast.sh`: "the release ... is still a draft" / "the disk image on GitHub is NOT the one that was signed" / "the site already offers build ..." | The release is not public yet, a different image was uploaded, or the site has a newer build | Publish the draft first; never replace the image after signing; do not publish an older feed |
| `verify-release.sh`: FAIL on `signature` | A program was changed after signing, or a program is unsigned | Rebuild; never repackage a signed app by hand |
| `verify-release.sh`: FAIL "unsigned ... named" | An unsigned app is under a release name | Do not publish; find why the image was built without `--identity` |

## 6. What is and is not verified

- [measured, 2026-12-09, one Mac] The unsigned path end to end on a scratch folder: version set from a tag, one release build (about 26 seconds of compiling, programs only), bundle and image built, and `verify-release.sh` printed PASS for checksum, mount, layout, version and signature, SKIP for the Developer ID checks, and PASS for the smoke test once the live shim folder was kept off the search path (with it on the path, 4 of 73 smoke steps failed, which is why `verify-release.sh` now leaves it out).
- [measured] Each script's own test (`scripts/test-set-version.sh`, `test-make-app-bundle.sh`, `test-make-dmg.sh`, `test-notarize.sh`, `test-verify-release.sh`) passes, using fake `codesign`, `xcrun`, `spctl` and `stapler`; no certificate and no network.
- [measured, 2026-12-09, one Mac] `scripts/test-release-local.sh` (fake `codesign`, `xcrun`, `spctl`, `security`, `cargo` and `gh`, a throwaway repository, a scratch `HOME`) passes: it refuses several identities, no identity, no working profile, a dirty tree, a shim folder on `PATH`, low free space and a build off a tag with `--publish-draft`; `--dry-run` changes nothing; a full run leaves the image, `SHA256SUMS` and the bill of materials; a canary secret in the environment never reaches the output or `dist/`; the only release command carries `--draft`.
- [unverified when written; partly superseded 2026-12-09, see the next line] A real Developer ID signature, a real notarization, stapling, `spctl` acceptance, the first-open experience on another Mac, and the workflow's `sign` and `publish` jobs. The GitHub jobs cannot run until the owner has added the six secrets and the environment, and the sign-on-your-own-mac run needs the owner's keychain and Apple credentials; neither has been run. The first real run is the test; read its output once. Also unverified for `scripts/release-local.sh`: the exact text `security find-identity` prints on the owner's Mac, and `gh release create --verify-tag` against the real repository.
- [measured, 2026-12-09] The published `v0.1.0-alpha.1` image has a real Developer ID signature, a stapled notarization ticket, and `spctl` accepts it as `Notarized Developer ID` ([trust page, section 1](trust.md#1-is-this-the-real-tadpole), checks 2 to 4). Still not seen: the first-open experience on another Mac, and the workflow's `sign` and `publish` jobs (the release has no build attestation, trust page check 7).
- [measured, 2026-12-09] The manual run on a free `macos-latest` runner (run 48252199086, branch `main`, no secrets): `verify` and `build` succeeded, `sign` and `publish` were skipped as designed, and the `unsigned-image` artifact (about 5.6 MB) was kept. The whole run took 2 minutes 24 seconds: about 39 seconds for the release build and about 65 seconds for the app, image and Swift build. `verify-release.sh` printed PASS for checksum, mount, layout, version, signature and the smoke test, and SKIP for the Developer ID checks. The version text on that run was `0.0.0+<short hash>`, as designed for a build that is not on a tag.
- [measured, 2026-12-10, one Mac, scratch copy of `main`, scratch `HOME`, no key] The version-bump path: `scripts/set-version.sh --tag v0.1.0-alpha.2` changed 4 files in 9 places (`Cargo.toml`, `Cargo.lock`, `crates/cli/Cargo.toml`, `crates/daemon/Cargo.toml`), `--check` then agreed, and `cargo metadata --locked --offline` accepted the lock file. `scripts/release-local.sh --dry-run` refused cleanly, exit status 2, nothing written, listing the missing identity, notary profile and update key (the placeholder in `scripts/sparkle-public-key.txt`) in one message; with stand-in key and tools it printed the "Sparkle's tools ... are not in" and "update signing key is not in your login keychain" refusals; `--publish-appcast --dry-run` with no `dist/appcast.xml` refused. `scripts/test-release-local.sh` and `scripts/test-set-version.sh` passed. Still unverified: everything that needs the owner's real identity, notary credential or update key, listed in the [alpha.2 checklist](release/alpha2-checklist.md#8-what-was-not-verified).

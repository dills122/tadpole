# Releasing Tadpole

2026-12-09 · how a Tadpole release is built, checked and published · the design is [install and setup, section 7](design/install-and-setup.md#7-release-pipeline); the owner's one-time Apple and GitHub setup is the [owner signing checklist](release/owner-signing-checklist.md). Evidence labels as in the [swarm charter](swarm-charter.md): [measured], [inferred], [unverified].

**The rule (owner decision 7): signed from day one.** A release is published only as a signed, notarized disk image. The workflow signs and notarizes only when the owner has added the signing secrets behind the approval gate described below. An unsigned image is a build for the owner's own testing; nothing publishes it. No certificate, key or password is ever stored in this repository; only the secret **names** appear here.

## What is where

| Piece | What it does |
|---|---|
| `.github/workflows/release.yml` | The release workflow: tag to build, optional sign and notarize, disk image, checksums, **draft** pre-release |
| `scripts/set-version.sh` | One version for every program, from the tag (`v0.1.0-alpha.1` gives `0.1.0-alpha.1`); off a tag the text is `0.1.0-alpha.1+<short hash>` |
| `scripts/make-app-bundle.sh` | Builds `Tadpole.app`; `--helpers` adds `tadpole`, `tadpoled` and the shim (as `tadpole-git-shim`) under `Contents/Helpers`; `--identity` signs for distribution (programs first, then the app, hardened runtime, no `--deep`) |
| `scripts/make-dmg.sh` | Makes `Tadpole-<version>.dmg` (the app, a link to Applications, a short Read Me); without `--identity` the file is named `-unsigned` |
| `scripts/notarize.sh` | Sends the app or the image to Apple, waits, staples the ticket |
| build commit | The workflow builds the programs with `TADPOLE_BUILD_COMMIT` set to the commit, so `tadpole trust` can show which commit a build came from. By hand, set it yourself: `TADPOLE_BUILD_COMMIT=$(git rev-parse HEAD) cargo build --release ...` (section 3) |
| `scripts/make-sbom.sh` | Writes `tadpole-<version>.sbom.cdx.json`, a CycloneDX 1.5 bill of materials: the three programs and every crate they link, with the versions and SHA-256 checksums from `Cargo.lock`. Offline; fails if the Swift app ever gains a package. The workflow runs it after the build, checksums it in `SHA256SUMS` and attaches it to the release |
| `scripts/verify-release.sh` | Checks a finished image: checksum, mount, layout, versions, signatures, Developer ID checks when signed, then the alpha smoke test on the programs inside |

## 1. Rehearse without any secret (a manual run)

This builds an **unsigned** image and keeps it as a workflow artifact. It does not sign, does not read a secret and does not create a release.

1. GitHub, **Actions**, **Release**, **Run workflow**, pick a branch, **Run workflow**. Or: `gh workflow run release.yml --ref <branch>`.
2. When it ends, open the run and download the artifact `unsigned-image`: `Tadpole-<version>-unsigned.dmg` and `SHA256SUMS`. It is kept for 14 days.
3. To open it on your own Mac, follow [install and setup, section 7.2](design/install-and-setup.md#72-what-works-without-signing-the-unsigned-build-and-gatekeeper) [the first-open steps are [unverified] on a real Mac; issue [#351](https://github.com/dills122/tadpole/issues/351)].

The same steps run on a tag too, so a tag run also leaves an `unsigned-image` artifact; only the signed files are ever attached to a release.

## 2. Release day (the signed route)

One-time setup first: [owner signing checklist](release/owner-signing-checklist.md), Parts 1 to 6. The first alpha is not published before that is done.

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

This route needs no GitHub secrets. Use it for a first rehearsal with your own credentials, or if the workflow is unavailable. Either credential works with a keychain profile (checklist Part 4): an API key (`xcrun notarytool store-credentials "tadpole-notary" --key … --key-id … --issuer …`) or an app-specific password (`xcrun notarytool store-credentials "tadpole-notary" --apple-id … --team-id …`, which asks for the password at a prompt).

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

Then upload by hand: `gh release create "v$V" "$OUT/Tadpole-$V.dmg" "$OUT/SHA256SUMS" --draft --prerelease --title "Tadpole $V" --notes "…"`, and publish it from the Releases page as in section 2, step 7. With an API key instead of a profile, `scripts/notarize.sh` also takes `--key FILE.p8 --key-id ID --issuer ID`.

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
| `verify-release.sh`: FAIL on `signature` | A program was changed after signing, or a program is unsigned | Rebuild; never repackage a signed app by hand |
| `verify-release.sh`: FAIL "unsigned ... named" | An unsigned app is under a release name | Do not publish; find why the image was built without `--identity` |

## 6. What is and is not verified

- [measured, 2026-12-09, one Mac] The unsigned path end to end on a scratch folder: version set from a tag, one release build (about 26 seconds of compiling, programs only), bundle and image built, and `verify-release.sh` printed PASS for checksum, mount, layout, version and signature, SKIP for the Developer ID checks, and PASS for the smoke test once the live shim folder was kept off the search path (with it on the path, 4 of 73 smoke steps failed, which is why `verify-release.sh` now leaves it out).
- [measured] Each script's own test (`scripts/test-set-version.sh`, `test-make-app-bundle.sh`, `test-make-dmg.sh`, `test-notarize.sh`, `test-verify-release.sh`) passes, using fake `codesign`, `xcrun`, `spctl` and `stapler`; no certificate and no network.
- [unverified] A real Developer ID signature, a real notarization, stapling, `spctl` acceptance, the first-open experience on another Mac, and the workflow's `sign` and `publish` jobs. They cannot run until the owner has added the six secrets and the environment. The first real tag run is the test; read its log once.
- [measured, 2026-12-09] The manual run on a free `macos-latest` runner (run 48252199086, branch `main`, no secrets): `verify` and `build` succeeded, `sign` and `publish` were skipped as designed, and the `unsigned-image` artifact (about 5.6 MB) was kept. The whole run took 2 minutes 24 seconds: about 39 seconds for the release build and about 65 seconds for the app, image and Swift build. `verify-release.sh` printed PASS for checksum, mount, layout, version, signature and the smoke test, and SKIP for the Developer ID checks. The version text on that run was `0.0.0+<short hash>`, as designed for a build that is not on a tag.

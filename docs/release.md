# Releasing Tadpole

2026-12-10 · how a Tadpole release is built, checked and published · the design is [install and setup, section 7](design/install-and-setup.md#7-release-pipeline); the owner's one-time Apple and GitHub setup is the [owner signing checklist](release/owner-signing-checklist.md); the ordered release-day steps for the second alpha are in the [alpha.2 release-day checklist](release/alpha2-checklist.md). Evidence labels as in the [swarm charter](swarm-charter.md): [measured], [inferred], [unverified].

**The rule (owner decision 7): signed from day one. The path (owner decision X5, 2026-12-10, [brief](brief.md#2026-12-09-and-2026-12-10-owner-answers)): real releases are built, signed and notarized by GitHub Actions, not on the owner's Mac and not by hand.** [Release in CI](#release-in-ci-the-path) is the path. `scripts/release-local.sh` ([Sign on your own Mac](#sign-on-your-own-mac)) is now a **fallback** and a dev tool: use it if Actions is down or a secret is missing, or to rehearse. A release is published only as a signed, notarized disk image; an unsigned image is a build for the owner's own testing and nothing publishes it. No certificate, key or password is ever stored in this repository; only the secret **names** appear here. **Not yet run for real:** no tag run of the Release workflow has happened; see [section 6](#6-what-is-and-is-not-verified).

## What is where

| Piece | What it does |
|---|---|
| `.github/workflows/release.yml` | **The release workflow**: tag to `verify`, `build`, `sign` (environment `release`: sign, notarize, staple, checksums, the update signature), `attest` (build provenance of the final files), `publish` (**draft** pre-release). A manual run builds only an unsigned image |
| `.github/workflows/appcast.yml`, `scripts/appcast-ci.sh` | The update feed, after the owner publishes the draft: re-checks the published image against `SHA256SUMS`, its attestation and the signing job's record, then commits the signed `appcast.xml` to the `site` branch (see [The update feed](#the-update-feed-after-you-publish)) |
| `scripts/set-release-secrets.sh`, `set-p8.sh`, `set-p12.sh`, `set-sparkle-key.sh` | The owner's one-time secret scripts (values only through pipes into `gh secret set`, never printed). `set-sparkle-key.sh` is separate and only after the owner confirms the key may live in GitHub |
| `scripts/test-release-workflow.sh`, `test-release-appcast.sh`, `test-set-release-secrets.sh` | Their tests: the workflow rules and 16 mutated copies; the Sparkle step and `appcast-ci.sh` with a throwaway key; the secret scripts with a fake `gh` and canary values |
| `scripts/release-local.sh` | **The fallback and dev tool (sign on my Mac)**: one command that checks what it needs, then builds, signs, notarizes, staples, checksums and checks a release on your own Mac and leaves it in `dist/`; with `--publish-draft` it also makes a **draft** pre-release (see [Sign on your own Mac](#sign-on-your-own-mac)). It calls the scripts below; it does not repeat them |
| `scripts/publish-appcast.sh` | Puts the signed `appcast.xml` on the `site` branch (never `main`) that Cloudflare Pages serves at `https://tadpole.shrimpworks.dev/`; run through `scripts/release-local.sh --publish-appcast`, after the release is public (the fallback route; CI uses `scripts/appcast-ci.sh`). Refuses unless the release is published, its image is the signed one, both signatures verify and the site has no newer build |
| `scripts/sparkle-keygen.sh`, `scripts/sparkle-public-key.txt`, `scripts/lib-sparkle.sh` | The update key: made once into your login keychain (`--write` puts only the public half in the text file, which is committed), and the one place that names the feed address, the pinned Sparkle version and the `site` branch |
| `scripts/set-version.sh` | One version for every program, from the tag (`v0.1.0-alpha.1` gives `0.1.0-alpha.1`); off a tag the text is `0.1.0-alpha.1+<short hash>` |
| `scripts/make-app-bundle.sh` | Builds `Tadpole.app`; `--helpers` adds `tadpole`, `tadpoled` and the shim (as `tadpole-git-shim`) under `Contents/Helpers`; `--identity` signs for distribution (programs first, then the app, hardened runtime, no `--deep`) |
| `scripts/make-dmg.sh` | Makes `Tadpole-<version>.dmg` (the app, a link to Applications, a short Read Me); without `--identity` the file is named `-unsigned` |
| `scripts/notarize.sh` | Sends the app or the image to Apple, waits, staples the ticket |
| build commit | The workflow builds the programs with `TADPOLE_BUILD_COMMIT` set to the commit, so `tadpole trust` can show which commit a build came from. By hand, set it yourself: `TADPOLE_BUILD_COMMIT=$(git rev-parse HEAD) cargo build --release ...` (section 3) |
| `scripts/make-sbom.sh` | Writes `tadpole-<version>.sbom.cdx.json`, a CycloneDX 1.5 bill of materials: the three programs and every crate they link, with the versions and SHA-256 checksums from `Cargo.lock`. Offline; fails if the Swift app ever gains a package. The workflow runs it after the build, checksums it in `SHA256SUMS` and attaches it to the release |
| `scripts/verify-release.sh` | Checks a finished image: checksum, mount, layout, versions, signatures, Developer ID checks when signed, then the alpha smoke test on the programs inside |

## Release in CI (the path)

2026-12-10 · owner decision X5 and the owner's final answers of the same day ([brief](brief.md#2026-12-09-and-2026-12-10-owner-answers)): the update key **may** be a GitHub secret in the protected environment `release` (the owner keeps an offline backup); **no bridge release** (alpha.2 waits for this route, rehearsed); one-click approval of the environment `release` stays for **every** release; attestation kept. **Nothing here has been run on a tag yet**; the unsigned part ran on a branch ([section 6](#6-what-is-and-is-not-verified)). Do the one-time setup before the first tag. **On release day the owner types no release command**: two clicks (Approve, Publish) and one tag created in the GitHub web page.

### One-time setup (owner)

Typed commands in this whole route are the secret scripts below, once. Times are [unverified; never timed on the owner's Mac].

1. **Make the environment `release`** (clicks; the screen wording is [unverified]): GitHub, repository **Settings**, **Environments**, **New environment**, name `release`, tick **Required reviewers** and add yourself, save; then **Deployment branches and tags**, **Selected branches and tags**, add a rule of type **Tag** with pattern `v*`. Add a **tag ruleset** too (Settings, Rules, Rulesets, target tags, pattern `v*`, only you may create them): the approval is only as good as who can push a tag. (Or `bash scripts/set-release-secrets.sh --create-environment` makes the environment with one documented call, "Create or update an environment"; it is not read-only, so nothing makes it unless you ask.) About 5 minutes.
2. **The six Apple secrets**: `bash scripts/set-release-secrets.sh --dry-run`, then `bash scripts/set-release-secrets.sh`. It asks for the Key ID, the Issuer ID, the `.p8` path, the `.p12` path and the `.p12` password at a hidden prompt, checks them, and sets the six secrets. Then delete the `.p8` and `.p12` from the Desktop. (`scripts/set-p8.sh` and `scripts/set-p12.sh` do two each.) About 10 to 20 minutes, mostly finding the values.
3. **The update key** (next section): `bash scripts/sparkle-keygen.sh --write`, commit the public line by a pull request, then the backup script with one `--backup-to` per disk, as written out in [step 2.6 of the alpha.2 checklist](release/alpha2-checklist.md#2-before-the-day-once). About 15 minutes plus the pull request. (Done for alpha.2: the owner made the key and its public line is committed.)
4. **The site is live** (Cloudflare Pages, the `site` branch): [alpha.2 checklist](release/alpha2-checklist.md), step 2.3.

### The update key: made once, kept offline, loaded once

Sparkle's update key is an Ed25519 key. The **private** half signs each update; the **public** half is built into every app (`SUPublicEDKey`, from `scripts/sparkle-public-key.txt`). **A wrong or lost private key means no in-app update for ever** for the copies already installed (each needs a manual download). So the key is made once, backed up offline, and loaded once. [Evidence: Sparkle's pages as read for [updates.md](design/updates.md); how the tools behave here: the scripts' tests with a throwaway key.]

1. **Make it** (once, on your Mac): `cd app && swift package resolve && cd .. && bash scripts/sparkle-keygen.sh --write`. Sparkle's `generate_keys` makes the key in your login keychain (macOS asks to allow it: click Allow); the script prints and writes **only the public half**. Commit `scripts/sparkle-public-key.txt` by a pull request. alpha.2 bakes that public half in.
2. **Export, back up, load, delete, in one script**: plug in your backup disks (each shows in Finder with its name; it appears under `/Volumes`), then in the terminal go to the folder you release from with `cd /Users/dsteele/tadpole-release` and run the script with one `--backup-to` per disk. Example with two disks named `TadpoleBackup1` and `TadpoleBackup2` (replace them with your disks' names): `bash scripts/set-sparkle-key.sh --backup-to /Volumes/TadpoleBackup1 --backup-to /Volumes/TadpoleBackup2`. Run it with `--dry-run` first (the same line with `--dry-run` after the script name). This is the only backup route: do not export the key by hand to the Desktop. The script exports the key **into a private temporary folder** (made with mode 0700, the file 0600), refuses a key that is not the committed public key's, **copies it to each disk you named** (never overwriting, then compares the copy), loads it into the secret `SPARKLE_ED25519_PRIVATE_KEY` of the environment `release` (from the file by redirect: never printed, never on a command line, never in a log), and **removes the temporary folder** (also on an error or Ctrl-C). It refuses a backup place that is on your Mac's own disk, in iCloud, Dropbox, OneDrive, Google Drive or a `CloudStorage` folder, or inside a Git checkout.
3. **The offline backup, in plain words** [owner policy of 2026-12-09; the numbers are this document's advice, [inferred]]: **two copies on two separate, ordinary USB disks** (not network drives, not the Mac's disk), kept **in two different places** (a drawer at home and, say, a safe or another building), **unplugged** except while writing. Nothing in iCloud, Dropbox, Git, a chat or an email, ever. **Write down** (password manager or paper, **not** on the disks): the file name (it starts `tadpole-sparkle-private-key-` and ends in the date), where each disk is, and the first eight characters of the public key (the script prints them), so a future you can tell the right key. Check a disk once a year by plugging it in and looking that the file is there. If a disk is lost, make a new one from the other and treat the lost one as seen by a stranger only if the file could be opened without your help (it is not encrypted; keep the disks physically safe, or put the copies in an encrypted disk image: your choice, [unverified] that Sparkle's tool accepts such a file from a mounted image, which is plain file reading).
4. **The temporary file.** The script's folder is deleted at once. On a solid-state disk a deleted file is not overwritten for sure (macOS has no reliable secure-erase for it, [inferred]); what protects it is that it lived seconds in a folder only you can read, on a disk FileVault encrypts, and that no other program was given it. Turn FileVault on if it is off.
5. **Rotation.** If the key is ever exposed: delete the secret (Settings, Environments, release), stop offering updates ([alpha.2 checklist, section 9](release/alpha2-checklist.md#9-roll-back)), make a new key, commit the new public half, and ship a new build; every installed copy needs one manual download.

**Why a wrong key cannot reach a user:** three checks fail the run **before any draft exists**: the `sign` step compares the public key inside the finished app with the committed one; Sparkle's own check that the key matches the app's public key (a mismatch is only a warning in Sparkle, so the step turns it into a failure); and `publish` verifies the update signature against the committed public key with OpenSSL before it creates the draft. The `Appcast` job checks it a fourth time after you publish.

No secret goes through chat, Git, a log or an artifact: the key reaches Sparkle's tools on standard input in one step, the artifact `sparkle-appcast` holds only the signed feed, the signature and a checksum, and the workflow prints no key. [inferred from the workflow text and the tests; the first tag run is the real test of the log: look at it once.]

### Per release

You type no release command. 

1. **Merge the release changes; CI on `main` is green** (both the `check` verdict and the macOS `rust` and `swift` jobs: the `verify` job refuses a tag whose macOS jobs were starved or cancelled). The public release text is the file `docs/release-notes/<version>.md` in that merge: the workflow puts it on the draft by itself.
2. **Create the tag on GitHub's web page** (a click and the name; wording [unverified]): the repository's **Code** tab, the branch dropdown, **Tags**... type `v0.1.0-alpha.2` in the box, then **Create tag: v0.1.0-alpha.2 from main**. The tag is made on the current tip of `main`. The tag ruleset lets only you do it. **Trade-off to know:** a tag made in the web page is not signed with your GPG key; the owner's answer 12 (sign release tags with GPG) is met only if you instead type `git tag -s v0.1.0-alpha.2 && git push origin v0.1.0-alpha.2` on your Mac (the one release command that remains, your choice).
3. **Approve the run**: Actions, the Release run, `sign` waits, **Review deployments**, check the ref is your tag and the commit is the one you merged, **Approve**. This click is kept for every release. `verify` and `build` need no click.
4. **Wait.** `sign` signs, notarizes (two waits for Apple, usually minutes) and staples; `attest` records where the files were built; `publish` checks the update signature, then makes a **draft** pre-release with your notes. Nothing is public and the update feed has not changed.
5. **Look at the draft** (Releases, the draft: read the notes; the file names and sizes). Optional checks, if you want them (`gh release download ... && shasum -a 256 -c SHA256SUMS && gh attestation verify ...`): the workflow already ran them, and the notes carry the commands.
6. **Click Publish release** (keep **Set as a pre-release** ticked). That click is the only thing that makes it public.
7. **The `Appcast` workflow starts by itself** when you publish and puts the feed on `site`. Look at its run (Actions, Appcast): green. Cloudflare Pages then builds `site` on its own.

### The jobs, in order

| Job | Runs | Reads | Writes |
|---|---|---|---|
| `verify` (ubuntu) | every run | check runs of the tagged commit; the committed update public key | nothing |
| `build` (macOS) | every run | nothing secret | the unsigned image artifact; on a tag the compiled programs for `sign`. It also **rehearses** the signing job's first step on those files on every run, ad hoc, so a manual run proves the handoff is complete |
| `sign` (macOS, environment `release`, waits for you) | tags only | the six Apple secrets and `SPARKLE_ED25519_PRIVATE_KEY` | the signed, notarized, stapled image, `SHA256SUMS`, the SBOM, the notes; the update signature and signed `appcast.xml` as the artifact `sparkle-appcast` (30 days) |
| `attest` (ubuntu) | tags only | the files `sign` kept | a build provenance attestation of the image, `SHA256SUMS` and the SBOM. Holds `id-token: write` and `attestations: write` and nothing else; no environment, no secret |
| `publish` (ubuntu) | tags only, after `attest` | the files `sign` kept, the signed appcast artifact, the committed public key | first the update-signature check (OpenSSL, before any draft exists), then a **draft** pre-release (`contents: write`, this job only) |
| `Appcast` / `appcast` (ubuntu, own workflow) | when you publish the release | the published files, the attestation, the artifact | one commit of `appcast.xml` to `site` (`contents: write`, this job only) |

What `sign` does is what `scripts/release-local.sh` does, step for step: the same scripts (`make-app-bundle.sh` with the hardened runtime and secure timestamp, `notarize.sh` on the app, `make-dmg.sh`, `notarize.sh` on the image, `verify-release.sh` with the Developer ID checks, which also run `stapler validate` and `spctl` on both), `SHA256SUMS` and notes. Two gaps were found and closed on 2026-12-10 by reading the workflow against the script: the compiled-programs handoff left out `Sparkle.framework` (the signing job would have stopped at `make-app-bundle.sh` after a full build), and the placeholder update key was refused only late. One difference is on purpose: in CI the signing keychain is deleted **before** the programs are run by `verify-release.sh`, which the local script cannot do.

### The attestation

`attest` makes a SLSA build provenance attestation with `actions/attest` (pinned by commit SHA, as in `ci.yml`), over exactly the bytes `publish` attaches. The release notes say how to check it: in a folder holding the files, `gh attestation verify Tadpole-<version>.dmg --repo dills122/tadpole`, and the same for `SHA256SUMS` and the SBOM. It says which commit and workflow made the file, not that the code is bug free; claim "SLSA build level 2 at most", and only after the first attested tag run has been verified by hand ([trust design, section 3.2](design/trust-and-provenance.md)). `create-storage-record` is off because it needs a further permission (`artifact-metadata: write`) a personal repository has no use for [inferred from the action's README, read 2026-12-10]. Only tag runs attest: a manual rehearsal is unsigned, and a public record about an unsigned test file helps nobody. A public repository, so it costs nothing [inferred].

### The update feed after you publish

The feed (`appcast.xml` on the `site` branch, served at `https://tadpole.shrimpworks.dev/appcast.xml`) is **not touched** when the draft is made, because a feed that goes live before the image is public sends every tester to a missing file. The `Appcast` workflow runs only when you **publish** the release. It finds the successful Release run for that commit, downloads the artifact `sparkle-appcast`, downloads the **published** image, and refuses unless: the image's SHA-256 is the line in `SHA256SUMS` **and** the one the signing job recorded; `gh attestation verify` passes for the image and `SHA256SUMS`; the appcast has one item pointing at this tag's image with the image's length and version; and the update signature verifies against the **public** key committed in `scripts/sparkle-public-key.txt` (OpenSSL 3, Ed25519). Only then it commits `appcast.xml` to `site`. If the key secret was never set there is no artifact and the job says so and does nothing.

**One deviation from the first brief's wording, on purpose:** the appcast is **generated and signed in the `sign` job**, not on the ubuntu job. The app requires a signed feed (`SURequireSignedFeed`, #548), the feed signature needs the private key, and Sparkle's signing tool is a macOS program. The ubuntu job holds no key; it re-checks everything it can without one and commits the bytes unchanged. It cannot re-verify the feed's own signature (that needs Sparkle's macOS tool); it checks the trailer is there and that the item matches.

### How the appcast reaches `site`, with the least permission

What was chosen: the job's own `GITHUB_TOKEN` with **job-level** `contents: write` (and `actions: read`, `attestations: read`), in **one** job of a **separate** workflow that runs only when a release is published. It makes **one** call: "update a file" of the contents API for `appcast.xml` on the branch `site`, naming the blob it just read, so it can only add or replace that one file, cannot overwrite a change made meanwhile, creates no merge, never force-pushes and is made and signed by GitHub. `scripts/lib-sparkle.sh` refuses `main` and `master` as the branch. Cloudflare Pages builds `site` on the push by itself; no Cloudflare token is in GitHub.

**What `GITHUB_TOKEN` can and cannot restrict, honestly:** `contents: write` is **repository-wide**, not branch-scoped and not path-scoped: the token could in principle write any branch or file. What keeps it off `main` is **not the token** but the `main` ruleset: pull request required, the `check` status required, signatures required, no force push, no deletion, and **no bypass actors** [measured, 2026-12-10: `gh api repos/dills122/tadpole/rulesets/28907076`], so a token cannot push to `main` or change a workflow there without a pull request that passes. The default workflow permission of the repository is read-only [measured, same day: `gh api repos/dills122/tadpole/actions/permissions/workflow`]. The `site` branch has **no ruleset** [measured, same day: the repository has one ruleset, for the default branch], so nothing technical stops a force push to `site` except the job never doing it. **Option for the owner, not done here:** a second ruleset on `site` that forbids deletion and force push (it would not block the job's ordinary update); [unverified] whether the contents API's commit passes a signature rule if the owner adds one for `site`.

**Why not a finer-grained route:** a deploy key, a fine-grained personal access token or a GitHub App key are also repository-scoped for writing (none can be limited to one branch or one file), and each adds a long-lived secret that is a bigger risk than a job token that exists for one job and then expires. A Cloudflare direct upload (Wrangler with an API token) would bypass `site` and Git entirely, but it needs a Cloudflare token stored in GitHub and drops the committed record of every feed. So the job token is the smallest practical grant [inferred, not a security audit].

### The macOS runner

Standard GitHub-hosted macOS runners are **free in a public repository**: [GitHub Actions billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions) and [GitHub-hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), both verified by the orchestrator on **2026-12-10** and earlier by the owner's checklist ([Part 9](release/owner-signing-checklist.md#9-what-it-costs), [verified: G-bill 2026-12-08]). The wait for a runner is not predictable: on `main`, macOS queue waits were measured between **5 seconds and about 1180 seconds**, and one job was **cancelled after 1785 seconds** without a runner [measured on `main`, relayed by the orchestrator 2026-12-10; see also [ci.md](ci.md) and [ci-measurements](ci-measurements-2026-12-09.md)]. A release can wait; **it never blocks merges**, because pull requests run only the ubuntu checks and a release is a separate workflow. If a release job is cancelled for starvation, run it again (Actions, the run, Re-run failed jobs); the build artifacts it needs are kept for 3 days, and a re-run of `sign` makes a new signed image (so do it before you publish anything). The `verify` job also refuses a tag whose commit had a starved macOS test job: start CI on it again first.

## Sign on your own Mac

**Since 2026-12-10 this is the fallback and a dev tool, not the path** ([Release in CI](#release-in-ci-the-path)). 2026-12-09 · owner request (relayed by the orchestrator; kept outside Git): signing through GitHub, an environment plus six secrets, was too much to set up, so this route was built first. It is still the way to a signed release that needs only your Mac: use it if Actions is down or a secret is missing, or to rehearse. Nothing here needs a GitHub secret, and no secret is ever read, printed or written by the script. An image made here and one made by CI are different files (different timestamps), so never publish one release's feed with the other's image. Evidence: the script's own test passes with fake signing tools [measured, one Mac]; a real signature, a real notarization and the first open on another Mac have **not** been seen [unverified on a real Mac].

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

## 2. The release workflow, reference

The ordered steps are in [Release in CI](#release-in-ci-the-path). This section keeps the details the steps point at.

`sign` imports the certificate into a temporary keychain, signs the programs and the app, notarizes and staples the app, makes and signs the image, and then **deletes the keychain and its private key** (a step checks that no signing identity is left on the runner). Only after that does it notarize and staple the image and run `scripts/verify-release.sh` with the Developer ID checks on, because that script runs the programs inside the image and they contain code from third-party crates. A step that always runs deletes the keychain again as a backstop. Before you click Approve, look at the approval screen and check two things: the ref is the tag you just pushed, and its commit is the one you merged on `main`. The tag's own copy of `release.yml` is what runs, so approve only a tag you made. If the secrets are missing, `sign` stops with a message naming the missing ones; nothing is signed or published.

### The secrets

Six Apple secrets and the update-key secret. Environment `release` (repository Settings, Environments), required reviewer = the owner, deployments limited to `v*` tags. They must be **environment secrets** of `release`, never repository secrets: a repository secret can be read by a workflow on any branch, which defeats the `v*` rule. Also add a **tag ruleset** (Settings, Rules, Rulesets, target tags, pattern `v*`) that lets only you create `v*` tags: the approval gate is only as good as who can push a tag [the screen wording is [unverified]]. Exactly these names (set by the [owner scripts](#one-time-setup-owner)):

| Name | What it is |
|---|---|
| `APPLE_DEVELOPER_ID_CERT_P12_BASE64` | the Developer ID Application certificate and its private key (`.p12`), as base64 text |
| `APPLE_DEVELOPER_ID_CERT_PASSWORD` | the `.p12` password |
| `APPLE_TEAM_ID` | the ten-character Team ID in the signing identity's name |
| `APPLE_NOTARY_KEY_P8_BASE64` | the App Store Connect API key file (`.p8`), as base64 text |
| `APPLE_NOTARY_KEY_ID` | the API key's Key ID |
| `APPLE_NOTARY_ISSUER_ID` | the team's Issuer ID |
| `SPARKLE_ED25519_PRIVATE_KEY` | the Sparkle update signing key (owner decision 2026-12-10), set by `scripts/set-sparkle-key.sh`; read by one step of `sign`, given to Sparkle's tools on standard input, never printed. Without it a release still builds, signs and notarizes but has no update feed entry |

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

## Attestation: what changed (#391)

The attestation of the former "turning on" section is built (the `attest` job; [Release in CI](#the-attestation)). The earlier plan, four pastes into the `sign` job with `id-token: write` there, is **superseded 2026-12-10**: a separate job keeps `id-token` and `attestations` away from the job that holds the Apple secrets. The optional second record (an SBOM attestation tied to the image, `sbom-path` of `actions/attest`) is not built [unverified]. Not run yet: the first tag run is the test, and until a person has run `gh attestation verify` on a downloaded file no document here says it passes.

## 4. Checking a download

How the app itself finds and installs a new release (decided 2026-12-09: Sparkle for the app bundle, Finish updating for the programs; **slice 1 is built, not yet run on a real Mac**): `release-local.sh` signs the finished image for updates with an EdDSA key in your login keychain (made once with `scripts/sparkle-keygen.sh`; a copy in the protected GitHub environment too, since 2026-12-10) and writes `dist/appcast.xml`; after you publish the release, `scripts/release-local.sh --publish-appcast` puts it on the update site, a Cloudflare Pages site fed from the `site` branch, at `https://tadpole.shrimpworks.dev/appcast.xml`. The one-time steps are Part 11 of the [owner signing checklist](release/owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site); the design and its labelled vendor facts are in [design/updates.md](design/updates.md). **Since 2026-12-10 the feed is made in CI** ([Release in CI](#the-update-feed-after-you-publish)); on the fallback Mac route above it is made on the Mac, and a CI image and a Mac image are never mixed. The earlier own-updater plan is superseded: [design/updates-own-updater.md](design/updates-own-updater.md).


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
| `verify`: "scripts/sparkle-public-key.txt holds only the placeholder" | The update public key is not committed | [alpha.2 checklist 2.1 and 2.2](release/alpha2-checklist.md); tag again |
| `sign`: "These secrets are missing" | The one-time setup is not finished | [One-time setup](#one-time-setup-owner); add the named secrets; nothing was published |
| `sign`: "The update key in the release environment is not the one committed" | `SPARKLE_ED25519_PRIVATE_KEY` is not the key whose public half is in the app | Nothing was published. Run `scripts/set-sparkle-key.sh` again with the right key; a re-run signs a new image |
| `sign`: warning "SPARKLE_ED25519_PRIVATE_KEY is not in the release environment" | The update-key secret was not set | The release has no update entry; set it ([the update key](#the-update-key-made-once-kept-offline-loaded-once)) and tag a new version, because a re-run signs a different image |
| `attest` failed | `sha256sum -c` found a file other than the one signed, or attestation is not available | Nothing was published (`publish` needs `attest`); read the log; re-run the failed jobs |
| `Appcast`: "nothing was committed" and a reason | A check failed (checksum, attestation, signature, an older feed) | Nothing changed on the site; fix the cause; Actions, the run, Re-run jobs |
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
- [measured, 2026-12-10, free `macos-latest` runner, no secrets] The manual (unsigned) run of the new workflow on the PR branch `ao/release-ci/ci-release-path` ([run 48650772289](https://github.com/dills122/tadpole/actions/runs/48650772289)), started with `gh workflow run release.yml --ref ao/release-ci/ci-release-path`: **success** in **2 minutes 29 seconds** from the request to the end. `verify` 9 s (21:23:27 to 21:23:36 UTC); the macOS runner was picked up **4 seconds** after `verify` ended (queue wait about 4 s, at the fast end of the 5 s to about 20 min range seen on `main`), `build` 2 min 8 s: release build 36 s, app and image 64 s, image checks 12 s (checksum, mount, layout, versions, updates and signature PASS, Developer ID SKIP as designed, smoke test PASS). The new step "Rehearse the signing job's first step" passed: the handed-over files (programs, `TadpoleMenuBar`, its resource bundle and `Sparkle.framework`) made a valid ad hoc app with the framework inside. `sign`, `attest` and `publish` were **skipped** as designed; they were never run. One run is one sample; the wait can be much longer. **Second run on the final branch head, same day** ([run 48655834400](https://github.com/dills122/tadpole/actions/runs/48655834400), 2026-12-10): **success**, 13 minutes 56 seconds in all: `verify` 6 s, then the `build` job waited **10 minutes 5 seconds** for a macOS runner (queued 21:50:37, started 22:00:42 UTC) and ran 3 min 40 s; `sign`, `attest` and `publish` skipped. The two samples (4 s and 10 min) show the spread, and that a release can wait while merges are unaffected.
- [measured, 2026-12-10, one Mac, scratch `HOME`, throwaway Ed25519 key, Sparkle 2.10.1's own tools from another checkout's build] `scripts/test-release-workflow.sh` (17 checks: the real workflows keep every rule, 16 mutated copies are each refused), `scripts/test-release-appcast.sh` (25 checks: the Sparkle step text taken out of `release.yml` and run as it is signs a tiny image and writes a feed whose signature verifies, writes nothing and warns without the secret, refuses a key that is not the app's, never prints the key; `scripts/appcast-ci.sh check` accepts the published files and refuses a changed image, another tag's address, a wrong length, an unsigned feed, a second item, a signature from another key and the placeholder; `commit` with a fake `gh` commits byte for byte the signed file to `site`, at the blob it read, refuses an older feed, skips an identical one, and leaves no scratch folder after a successful run) and `scripts/test-set-release-secrets.sh` (32 checks, fake `gh`, canary values: no value on a command line or in output, dry runs set nothing, a failed upload stops each script with no DONE, and `set-sparkle-key.sh` makes two 0600 backup copies and refuses cloud folders, Git checkouts, the Mac's own disk, a wrong key and the placeholder). `actionlint` and `scripts/check-actions-pinned.sh` pass.
- [unverified] Everything in the workflows that needs GitHub or Apple to be real: a tag run; the environment approval; the six Apple secrets; the notarization waits; `actions/attest` and its permissions (`create-storage-record: false` was chosen so no `artifact-metadata` permission is needed [inferred from the action's README]); `gh attestation verify` on a downloaded file; the `Appcast` workflow's trigger (`release: published`), `gh run download` of a past run's artifact, the contents-API commit to `site` and any branch rule on `site`; whether `generate_keys -x` writes the key format `sign_update --ed-key-file -` reads (a throwaway 32-byte key worked; the real file was not seen); OpenSSL 3 on the ubuntu runner checking the signature of a larger image than the 18 kB test one.

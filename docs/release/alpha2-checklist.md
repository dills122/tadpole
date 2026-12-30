# Release day: Tadpole 0.1.0-alpha.2

2026-12-10, updated 2026-12-11 · for the owner · the ordered steps for the second alpha, what each one does, how to check the result, and how to undo it. **Revised 2026-12-10 for owner decision X5: the release goes through GitHub Actions** ([release guide, Release in CI](../release.md#release-in-ci-the-path)); on release day you create a tag on GitHub's web page and click **Approve** and **Publish**: **you type no release command, and nothing is signed, built or notarized on your Mac**. The only commands you type are the one-time secret scripts in section 2. Owner answers of 2026-12-10 now final ([brief](../brief.md#2026-12-09-and-2026-12-10-owner-answers)): the update key may be a GitHub secret (you keep the offline backup); no bridge release (alpha.2 waits for this route, rehearsed); the one-click approval stays on every release; attestation kept. The old Mac route (`scripts/release-local.sh`) is the fallback ([section 9](#9-roll-back), last row). **Updated 2026-12-11: the whole route has now been rehearsed with two test tags** (`v0.1.0-alpha.2-rc1`, which failed at publish and was fixed by #626, and `v0.1.0-alpha.2-rc2`, all jobs green; see [section 0](#0-where-things-stand-2026-12-10) and [3.0](#30-the-rehearsal-with-an--rc-tag-done-twice-nothing-was-published-into-the-feed)). **The real tag, the real appcast commit and a real in-app update have not happened**, and several steps below were written before the rehearsal and are still [unverified] (the list is in [section 8](#8-what-was-not-verified)). Background: [release guide](../release.md), [owner signing checklist](owner-signing-checklist.md), [update design](../design/updates.md). Words and notes for the release page: [release notes](../release-notes/0.1.0-alpha.2.md); text for the alpha.1 page: [alpha.1 known issues](../release-notes/0.1.0-alpha.1-known-issues.md).

Labels as in the [swarm charter](../swarm-charter.md): [measured] was run on 2026-12-10 in a scratch copy with a scratch `HOME` and no key; [inferred] read from the scripts; [unverified] not seen; [owner statement] an answer the owner gave, relayed by the orchestrator, not checked here.

**The order matters.** Update key first (it goes into the app), site live second (the appcast needs a home), the GitHub environment and secrets third, then tag (web page), approve, look at the draft, publish the release; the workflow then puts the appcast on the site by itself. A feed that goes live before the disk image is public sends every tester to a missing file, which is why the feed job runs only after you publish.

## 0. Where things stand (2026-12-10)

| Fact | State | How it was seen |
|---|---|---|
| The update public key, `scripts/sparkle-public-key.txt` | **the real key, committed by this change** (it was the placeholder until then; a release is refused while it is the placeholder) | [measured 2026-12-10] the 44-character line matches the copy `scripts/sparkle-keygen.sh --write` wrote in the owner's release folder; `sparkle_key_is_real` accepts it. [unverified] against the keychain: the owner read the key off their own keychain |
| The update site `https://tadpole.shrimpworks.dev/` | **answers 200 and serves the empty placeholder feed** (it did not answer on the morning of 2026-12-10: no DNS record; the owner's OpenTofu run then put it online) | [measured 2026-12-11] `curl` printed `200` for `/` and the placeholder `appcast.xml`; the earlier "does not answer" reading was `dig` printing nothing and `curl` exit code 6 on 2026-12-10 |
| The `site` branch on GitHub | exists, holds the static pages and an **empty placeholder** `appcast.xml`; still untouched by the rehearsal | [measured 2026-12-11] `git ls-remote origin site` printed `5c76d0eb`, and the live feed has no item |
| The version in the repository | `0.0.0` on purpose: the tag is the version, set at build time and put back | [measured] `scripts/set-version.sh --print` and `--check` |
| `v0.1.0-alpha.1` | a lightweight tag on `15aecbf8`, a published pre-release with three files | [measured] `git cat-file -t`, `gh release view` |
| alpha.1 has **no updater** | nobody on alpha.1 can be updated by Tadpole; alpha.2 is a manual download for them | [measured] trust page, install guide |
| The tag-signing key (owner answer 12, [brief](../brief.md#2026-12-09-and-2026-12-10-owner-answers)) | **GPG, ed25519, key id `6D77AE7A`** (the public key id only; the private key stays on your Mac, and no key material is in this repository) | [owner statement], recorded 2026-12-10; not checked against a keyring here [unverified] |
| When to cut alpha.2 (owner answer 41, 2026-12-10) | **Cut it soon. Do not wait for the updater test.** Superseded in part on 2026-12-11: the installed rc2 (below) lets alpha.2 itself be the first real in-app update test (see 6.3) | [owner statement] |
| **Rehearsal 1: `v0.1.0-alpha.2-rc1`** (run [48669283839](https://github.com/dills122/tadpole/actions/runs/48669283839)) | `verify`, `build`, `sign` (Developer ID signed, notarized, stapled, Gatekeeper `Notarized Developer ID`) and `attest` passed, and the update signature verified against the committed public key; **`publish` failed** at the tag-name check, which did not accept a tag like `v0.1.0-alpha.2-rc1`. Fixed by #626 (`ffe63429`) | [measured 2026-12-10] Actions run |
| **Rehearsal 2: `v0.1.0-alpha.2-rc2`** (Release run [48680184442](https://github.com/dills122/tadpole/actions/runs/48680184442), built from `ffe63429`) | **All five jobs green** (`verify`, `build`, `sign`, `attest`, `publish`). The image was signed with the Developer ID, notarized and stapled, and Gatekeeper said `Notarized Developer ID`. `gh attestation verify` passed for the DMG, `SHA256SUMS` and the SBOM. The Sparkle EdDSA signature verified against the public key committed in the repository. The draft carries three files: the DMG, `SHA256SUMS` and the SBOM | [measured 2026-12-11] Actions run, owner's checks of the draft |
| The `Appcast` run for rc2 (run [48685043872](https://github.com/dills122/tadpole/actions/runs/48685043872)) | When the owner published the rc2 draft, the workflow **refused the rehearsal tag, as designed**: `appcast-ci: nothing was committed. 'v0.1.0-alpha.2-rc2' is a rehearsal tag (it ends in -rc<number>); a rehearsal never goes into the live appcast.` and exit code 2 (so the run shows red; that red is the refusal working). **The live appcast was not touched**: it is still the empty placeholder and the `site` branch is still at `5c76d0eb` | [measured 2026-12-11] run log, `git ls-remote origin site`, `curl` of the live feed (HTTP 200, placeholder text, no item) |
| **What is installed on the owner's Mac** | The owner's live install was swapped to **rc2: build 464 on `ffe63429`**. The real alpha.2 will have a **higher** build number (its commit count is larger, because this documentation change lands on `main` first), so **the update from rc2 to alpha.2 is the first real in-app update test**: a real Sparkle check against the real site and feed, a real download, a real install | [owner statement], 2026-12-11; build number is the commit count, `git rev-list --count origin/main` printed 464 on `ffe63429` [measured] |
| The GitHub environment `release` and its secrets | exist and work: the rehearsal's `sign` job waited for the owner's approval and used them; the environment holds six Apple names and `SPARKLE_ED25519_PRIVATE_KEY` | [measured 2026-12-11] `gh api .../environments/release/secrets` listed `APPLE_DEVELOPER_ID_CERT_P12_BASE64`, `APPLE_DEVELOPER_ID_CERT_PASSWORD`, `APPLE_NOTARY_ISSUER_ID`, `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_KEY_P8_BASE64`, `APPLE_TEAM_ID`, `SPARKLE_ED25519_PRIVATE_KEY` (names only) |

## 1. The version bump: there is nothing to commit

The release script sets the version from the tag in its own checkout and puts it back at the end. **Do not edit a version number by hand and do not commit one.** What the script changes while it runs [measured, scratch copy of `main`, `scripts/set-version.sh --tag v0.1.0-alpha.2`]:

| File | Lines changed |
|---|---|
| `Cargo.toml` | the workspace `version`: `0.0.0` becomes `0.1.0-alpha.2` |
| `crates/cli/Cargo.toml` | the `tadpole-core` pin |
| `crates/daemon/Cargo.toml` | the `tadpole-core` pin |
| `Cargo.lock` | the six Tadpole crates' own versions |

That is 4 files and 9 places; it printed `set version 0.1.0-alpha.2 in 9 places`, `--check` then printed `all versions agree: 0.1.0-alpha.2`, and `cargo metadata --locked --offline` still accepted the lock file. The app takes the same text from the script (`make-app-bundle.sh --version`), and its build number (`CFBundleVersion`) is the number of commits in the checkout (`git rev-list --count HEAD` [inferred from the script]). **So build from a full clone, not a shallow one**: a shallow clone would give a wrong, smaller build number, and Sparkle compares build numbers.

## 2. Before the day (once)

These need your Mac and your keychain once. Estimated time for all of section 2: about 45 to 90 minutes the first time, mostly waiting for Cloudflare and finding Apple values [unverified: never timed].

- [x] **2.1 Make the update key** (Part 11, steps 1 to 3 of the [signing checklist](owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site)). **Done by the owner on 2026-12-10**: the key is in your login keychain and its public half (44 characters, ending in `=`, starting `m9CIT9J4`) is committed in `scripts/sparkle-public-key.txt` by this change (2.2). Nothing to run again. If you ever need to see the public key again, it is safe to repeat the command: it finds the key already in your keychain, makes no new one and prints only the public half. In the terminal, first go to the folder you release from:

  ```sh
  cd /Users/dsteele/tadpole-release
  ```

  then:

  ```sh
  bash scripts/sparkle-keygen.sh
  ```

  **The backup is not step 2.1 and is not done by hand.** Do not export the private key to the Desktop, and do not copy it anywhere yourself. The backup to your two disks is done by one script, in step 2.6 below, which exports the key to a private temporary folder, copies it to each disk, and deletes its temporary copy. If the key is ever lost, every installed alpha.2 needs a manual download for the next version.
- [x] **2.2 Commit that one file to `main`** through a pull request (the file holds the public key and nothing secret). **Done: #625 (`84c37671`).** Check it is real: `bash -c '. scripts/lib-sparkle.sh && sparkle_key_is_real "$(sparkle_public_key .)" && echo real'` prints `real`. CI on `main` must stay green. The Release workflow refuses a tag while the file holds the placeholder.
- [x] **2.3 Put the update site online** (done: the site answers 200 and serves the placeholder feed, [measured 2026-12-11]; the check below can be repeated) (Part 11, step 4; the click-by-click list is in the README of the `site` branch). In short: Cloudflare, Workers & Pages, create a Pages project from `dills122/tadpole`, production branch `site`, empty build command, output directory `/`, **preview branches: None**, custom domain `tadpole.shrimpworks.dev`. Then check, from any shell:

  ```sh
  curl -s -o /dev/null -w '%{http_code}\n' https://tadpole.shrimpworks.dev/            # expect 200
  curl -sI https://tadpole.shrimpworks.dev/appcast.xml | head -n 5                      # expect 200 and an XML type
  ```

  The feed is still the empty placeholder at this point; that is right. The address is baked into every app that is built and can never change without a manual reinstall for everyone ([updates design](../design/updates.md)). Since the owner's OpenTofu run of 2026-12-10 the site answered 200 ([brief, X3 and X4](../brief.md#2026-12-09-and-2026-12-10-owner-answers)); re-check.
- [x] **2.4 Make the GitHub environment `release`** (done: the rehearsal's `sign` job waited in it for approval [measured 2026-12-11]; whether the `v*` tag ruleset exists was not checked [unverified]) ([release guide, one-time setup](../release.md#one-time-setup-owner), step 1): Settings, Environments, New environment, name `release`, Required reviewers: you; Deployment branches and tags: tag rule `v*`. Add the tag ruleset for `v*`. [click wording unverified] About 5 minutes.
- [x] **2.5 Set the six Apple secrets** (done: all six names are in the environment, and the rehearsal signed and notarized with them [measured 2026-12-11]), first the check, then the real run (each prints only secret names):

  ```sh
  bash scripts/set-release-secrets.sh --dry-run
  bash scripts/set-release-secrets.sh
  ```

  It asks for the Key ID, the Issuer ID, the `.p8` path, the `.p12` path and the `.p12` password (hidden). Then delete the `.p8` and `.p12` from the Desktop. (`scripts/set-p8.sh` and `scripts/set-p12.sh` do two secrets each.) Check: `gh api repos/dills122/tadpole/environments/release/secrets --jq '.secrets[].name'` lists six names. About 10 to 20 minutes.
- [ ] **2.6 Back up the update key offline and load it as the secret** (the **secret half is done**: `SPARKLE_ED25519_PRIVATE_KEY` is in the environment and rc2's update signature verified against the committed public key [measured 2026-12-11]; **the offline backup to two disks is not recorded as done, so this box stays open until the owner says it is** [unverified]) (owner decision: the key may be a GitHub secret; you keep the backup). **Do this before you tag**: without the secret alpha.2 is signed and notarized but gets no update feed entry, and a re-run would make a different image. You need two separate backup disks, kept in two different places. Do it in this order:

  1. Plug in the first disk. Its name is the one Finder shows in the sidebar (it appears under `/Volumes`). In the commands below the example name is `TadpoleBackup1`: replace it with your disk's name.
  2. In the terminal, go to the folder you release from:

     ```sh
     cd /Users/dsteele/tadpole-release
     ```

  3. The check first (it changes nothing). One `--backup-to` per disk. With one disk plugged in:

     ```sh
     bash scripts/set-sparkle-key.sh --dry-run --backup-to /Volumes/TadpoleBackup1
     ```

  4. The real run, with both disks plugged in (the second example name is `TadpoleBackup2`: replace it with your second disk's name):

     ```sh
     bash scripts/set-sparkle-key.sh --backup-to /Volumes/TadpoleBackup1 --backup-to /Volumes/TadpoleBackup2
     ```

  It exports the key into a private temporary folder, copies it to both disks (and compares the copies), refuses a key that is not the one committed in 2.2, sets `SPARKLE_ED25519_PRIVATE_KEY` and deletes its temporary file. Then, by hand: unplug both disks and put them in two different places; write down (not on the disks) the file name, where each disk is and the first eight characters of the public key (`m9CIT9J4`). Nothing in iCloud, Dropbox or Git. About 5 minutes. Details: [release guide, The update key](../release.md#the-update-key-made-once-kept-offline-loaded-once). The old advice to export the key by hand to the Desktop is gone: use only this script.
- [ ] **2.7 Read the notes once more** and re-check the known-issue list against the tracker (`gh issue list --label safety --state open`): [release notes](../release-notes/0.1.0-alpha.2.md). **This file is what the workflow puts on the draft**, as it is, so fix the text in a pull request now, before you tag.

## 3. Release day: tag and approve (two clicks and a tag name)

- [ ] **3.1 `main` is what you want and CI is green on it**, including the macOS jobs (the workflow refuses a tag whose macOS tests were starved or cancelled). Look at the Actions page, or `gh run list --branch main --limit 5` (optional).
- [ ] **3.2 Create the tag on GitHub's web page** (no Mac command): the repository's **Code** tab, the branch dropdown, **Tags**, type `v0.1.0-alpha.2` in the box, choose **Create tag: v0.1.0-alpha.2** on `main` (the latest commit, which must come after `ffe63429`; see 3.0, build numbers). [wording and the base branch choice are unverified: check on the screen that it is made from `main`]. **Trade-off:** a tag made in the web page is not signed with your GPG key `6D77AE7A` (owner answer 12). If you want a GPG-signed tag instead, that is the one release command you may type: `git tag -s v0.1.0-alpha.2 && git push origin v0.1.0-alpha.2` [unverified: not run]. Either way the **Release** run starts. Open it (Actions, Release). `verify` and `build` run by themselves: **expected** `verify` green in seconds and `build` a few minutes (a macOS runner may queue [measured on `main`: 5 s to about 1180 s, one job cancelled after 1785 s; the release waits and never blocks a merge]). If `verify` is red ("The tagged commit is not on main", "CI's check has not passed", "The macOS tests have not passed", or the placeholder key), nothing was built: delete the tag (section 9) and tag again after fixing.
- [ ] **3.3 Click Approve.** `sign` waits: **Review deployments**, check the ref is `v0.1.0-alpha.2` and the commit is the one you merged, **Approve**. This one-click approval stays for every release. It then signs, notarizes (two waits for Apple, usually minutes, "typically less than an hour"), staples and checks. Then `attest` and `publish` run by themselves; `publish` first checks the update signature against the committed public key. The run ends green with a **draft** pre-release carrying the notes file of 2.7. **If it stops** (red), nothing is public; read the failing step ([release guide, failures](../release.md#5-if-something-fails)), fix the cause and use **Re-run failed jobs** (a re-run of `sign` makes a new image), or fall back to section 9's last row.

### 3.0 The rehearsal with an `-rc` tag: done twice, nothing was published into the feed

**Done on 2026-12-10 and 2026-12-11** (facts in [section 0](#0-where-things-stand-2026-12-10)). rc1 (run 48669283839) passed `verify`, `build`, `sign` and `attest` and then failed at `publish` on the tag-name check; #626 fixed it. rc2 (run 48680184442, from `ffe63429`) went green through all five jobs, and the `Appcast` run refused the rehearsal tag when the owner published the draft, as designed, leaving the live feed untouched. The route in this file has therefore now run for real up to the draft; **not yet run:** the real tag's `Appcast` commit to `site` and the real publish.

- [x] **3.0.1 Make the rehearsal tag** (`v0.1.0-alpha.2-rc1`, then `v0.1.0-alpha.2-rc2` on `ffe63429`; approved `sign` as in 3.3). rc2 ended green with a **draft** pre-release titled `Tadpole 0.1.0-alpha.2-rc2` and the short generic note, three files (DMG, `SHA256SUMS`, SBOM).
- [x] **3.0.2 Look at it.** Looked at it by the owner: signed with the Developer ID, notarized, stapled, Gatekeeper `Notarized Developer ID`; `gh attestation verify` for the DMG, `SHA256SUMS` and the SBOM; the Sparkle EdDSA signature against the committed public key. **Publishing a rehearsal draft is not part of the plan** (the text said never to click Publish on one). The owner did publish rc2; the `Appcast` run refused it (red, exit code 2, "a rehearsal never goes into the live appcast") and the feed stayed the empty placeholder [measured 2026-12-11]. That red run is the guard working, not a fault; expect the same red run again if a rehearsal is ever published by mistake.
- [ ] **3.0.3 Clean up:** delete the rc2 draft **and** its tag together: `gh release delete v0.1.0-alpha.2-rc2 --cleanup-tag --yes` (or the draft's **Delete** button, then the tag on the Tags page). **Do this only after the rc2 to alpha.2 update test (6.3) is done**, because the rc2 image is the only way to put rc2 back if it is replaced by accident; the installed rc2 app does not depend on the release page. Also remove the rc1 tag if it is still there. [unverified: that the tag ruleset lets you delete a tag] Undo: nothing else to undo; the run's artifacts expire by themselves.
- **Build numbers.** The build number (`CFBundleVersion`, the commit count, which is what Sparkle compares) of rc2 is **464** (`ffe63429`). **A real alpha.2 tagged on `ffe63429` would also be build 464, and the in-app updater would offer nothing.** That is why this documentation change (and nothing else) lands on `main` first: the real tag must be created on a commit **after** it, so the real alpha.2 has a build number above 464. **Check before you tag:** `git rev-list --count origin/main` must print more than 464, and tag that commit.
- The real tag then goes through 3.2 as written.

## 4. Check the result before anyone can see it

- [ ] **4.1 Look at the draft** (Releases, the draft: the notes read right; three files: `Tadpole-0.1.0-alpha.2.dmg`, `SHA256SUMS`, `tadpole-0.1.0-alpha.2.sbom.cdx.json`). **Optional second look**, by command (the workflow already ran all of it on exactly these files, including `scripts/verify-release.sh`):

  ```sh
  mkdir -p /tmp/alpha2-download && cd /tmp/alpha2-download
  gh release download v0.1.0-alpha.2 --repo dills122/tadpole   # [unverified: that gh can download a draft]
  shasum -a 256 -c SHA256SUMS                       # Tadpole-0.1.0-alpha.2.dmg: OK  and  tadpole-0.1.0-alpha.2.sbom.cdx.json: OK
  gh attestation verify Tadpole-0.1.0-alpha.2.dmg --repo dills122/tadpole       # the files were built by the Release workflow
  gh attestation verify SHA256SUMS --repo dills122/tadpole
  xcrun stapler validate Tadpole-0.1.0-alpha.2.dmg  # The validate action worked!
  codesign --verify --strict --verbose=2 Tadpole-0.1.0-alpha.2.dmg
  spctl -a -vv -t open --context context:primary-signature Tadpole-0.1.0-alpha.2.dmg    # accepted, source=Notarized Developer ID
  ```

  These are the commands of the [trust page](../trust.md#1-is-this-the-real-tadpole) as they were run on alpha.1, plus the attestation.
- [ ] **4.2 Optional: the app inside carries the real key and the right address** (the workflow checked it; this is a second look):

  ```sh
  hdiutil attach -readonly -nobrowse -mountpoint /tmp/alpha2-mnt Tadpole-0.1.0-alpha.2.dmg
  plutil -p /tmp/alpha2-mnt/Tadpole.app/Contents/Info.plist | grep -E 'CFBundleShortVersionString|CFBundleVersion|SUFeedURL|SUPublicEDKey|SURequireSignedFeed|SUEnableAutomaticChecks'
  hdiutil detach /tmp/alpha2-mnt
  grep -v '^#' scripts/sparkle-public-key.txt
  ```

  Expect version `0.1.0-alpha.2`, `SUFeedURL` = `https://tadpole.shrimpworks.dev/appcast.xml`, `SUPublicEDKey` equal to the line in the key file (not `PLACEHOLDER`), `SURequireSignedFeed` true, `SUEnableAutomaticChecks` false.
- [ ] **4.3 The update signature** (set in 2.6): the run's artifact `sparkle-appcast` holds `appcast.xml` and the image's signature (Actions, the run, Artifacts). **Do not edit `appcast.xml` by hand**: any change breaks its signature and every copy of the app then ignores it. The workflow checked that the signature verifies against the key committed in the repository; the `Appcast` workflow checks it again after you publish.
- [ ] **4.4b The shim refresh the notes promise** (found 2026-12-10 when a review caught the notes naming `tadpole shim install` without `--dir`; verified by running the real binaries, below). On the Mac you upgrade from alpha.1, **Finish updating** (or `/Applications/Tadpole.app/Contents/Helpers/tadpole setup`) replaces the shim. Check afterwards: `shasum -a 256 ~/.tadpole/shimbin/git /Applications/Tadpole.app/Contents/Helpers/tadpole-git-shim` prints the same checksum twice. [measured, 2026-12-10, one Mac, scratch `HOME` under `/tmp`, alpha.1 built from the tag, new programs built from `main` at `8c36a180`, both debug builds, `env -i`, shim folder first on `PATH`]: after an alpha.1 `setup`, the shim's checksum began `27f0f3fad8ba` (alpha.1's); `tadpole setup --yes --no-service --from <new>` printed `  5 shim          done          installed the shim in ~/.tadpole/shimbin, pinning /usr/bin/git`, exit 0, and the checksum became `16a43d583457` (the new shim's); `git-shim.conf` still said `real_git = /usr/bin/git` (setup skips any folder holding a `git-shim.conf` when it looks for the real Git, so the shim folder being first on `PATH` does not make it pin itself), and `type -a git` listed the shim, then `/usr/bin/git`. A bare `tadpole shim install` printed "`shim install` needs --dir <dir>: the directory to put the shim in. Tadpole never picks a directory on your PATH for you." and exit status 2 [measured]. `tadpole shim install --dir ~/.tadpole/shimbin --shim <new shim>` also worked in the same setup (exit 0, `real_git = /usr/bin/git`, "This directory is already first on this terminal's PATH."), but it bypasses setup's record of what it installed, so the notes name only the setup route. Not seen: that `claude_cli` then reads `managed` in a real Claude Code session.
- [ ] **4.5 The clean-account walkthrough** ([#351](https://github.com/dills122/tadpole/issues/351)) on the downloaded image, on a Mac account that has never had Tadpole, and the upgrade from alpha.1 (`docs/install.md`, "Update": drag over, **Finish updating**). **Do not run the alpha.1 upgrade, or install the downloaded alpha.2 image, on the Mac that holds the rc2 install until 6.3 is done:** dragging alpha.2 over rc2 replaces it, and the rc2 to alpha.2 in-app update can then no longer be tested (Check now would say "up to date"). Do the alpha.1 upgrade and the clean-account walkthrough on a separate Mac or a separate machine account with its own `/Applications`, or run 6.3 first and the manual walkthroughs after it. This is the first time the manual update from alpha.1 is run on a real Mac [unverified]. The in-app update from rc2 is separate: see 6.3.

## 5. Publish the release

- [ ] **5.1 The notes are already on the draft.** The workflow wrote the whole public body from `docs/release-notes/0.1.0-alpha.2.md` (step 2.7) and added where the files came from and how to verify the attestation. There is no `gh release edit` step. Read the draft; keep **Set as a pre-release** ticked.
- [ ] **5.2 Click Publish release** on the Releases page. That click is the only thing that makes the release public; nothing else publishes it, and it is also what starts the feed job (section 6).
- [ ] **5.3 Put the alpha.1 warning on the alpha.1 page**, by the web page: Releases, `v0.1.0-alpha.1`, Edit, paste the block between the two lines of [alpha.1 known issues](../release-notes/0.1.0-alpha.1-known-issues.md) above the old text, **Update release**. (No command; alpha.1's page is not part of the CI route.)

## 6. Updates turn on by themselves, after the release is public

- [ ] **6.1 Watch the `Appcast` run** (Actions, Appcast; it starts when you publish). It finds the Release run's signed appcast, downloads the **published** image, re-checks it against `SHA256SUMS`, its attestation and the signing job's record, checks the update signature against the committed public key, and makes one commit named `appcast: Tadpole v0.1.0-alpha.2` on the **`site`** branch through GitHub's API (one file, no force, never `main`, so no macOS CI run starts). Cloudflare deploys in about a minute. **If the update key secret was not set (2.6)** the run says "kept no sparkle-appcast artifact" and does nothing: alpha.2 then has no update entry. [unverified: this job has never run; the contents-API commit to `site`. [Measured 2026-12-10: `site` has no ruleset, so nothing blocks it; the job token is repository-wide and `main`'s ruleset has no bypass actors, see [how the appcast reaches `site`](../release.md#how-the-appcast-reaches-site-with-the-least-permission)]]
- [ ] **6.2 Optional: check what the world sees** (the live copy must be byte for byte the signed one, because a proxy that changes bytes breaks the signature; the job already checked what it committed):

  ```sh
  curl -sI https://tadpole.shrimpworks.dev/appcast.xml | head -n 5
  curl -s https://tadpole.shrimpworks.dev/appcast.xml -o /tmp/live-appcast.xml
  gh run download "$(gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')" -n sparkle-appcast -D /tmp/sparkle-appcast
  cmp /tmp/live-appcast.xml /tmp/sparkle-appcast/appcast.xml && echo "live feed is identical"
  git ls-remote origin site                          # the new commit is at the top
  for p in / /download/ /trust/ /appcast.xml; do curl -s -o /dev/null -w "$p %{http_code}\n" "https://tadpole.shrimpworks.dev$p"; done
  ```

- [ ] **6.3 The first real update test: rc2 (build 464) to alpha.2.** *Changed 2026-12-11.* The text written on 2026-12-10 said alpha.2 could only be tested for "up to date", because no older Sparkle build existed, and that alpha.3 would be the first real update. That is **superseded**: the owner's live install is now the rehearsal build rc2 (build 464, which carries the updater, the real public key and the real feed address), so **publishing the real alpha.2 (a higher build) gives the first real in-app update test**. **This is not a result yet, it is the plan; nothing in it has been seen.** **Keep the rc2 install untouched until this test is done**: do not drag the downloaded alpha.2 over it, and do not run step 4.5's manual alpha.1 upgrade on this Mac first (4.5 comes earlier in the list, so reorder: 6.3 first on this Mac, or do 4.5 on another Mac or account). If rc2 was already replaced, put rc2 back before 6.3 (download the rc2 image from the rc2 release, if you kept it: this is why 3.0.3, deleting the rc2 draft and tag, should wait until 6.3 is done) or the test cannot be run. Steps, once the `Appcast` run for the real tag is green and 6.2 shows the live feed has the item: on the owner's Mac, open Tadpole (rc2), About, **Check now**; expect it to offer `0.1.0-alpha.2` (the exact words are [unverified]); install; relaunch; **Finish updating** for the programs. Record what you saw in the [brief](../brief.md) and the [update design](../design/updates.md). **If nothing is offered**, first check the build number of the published alpha.2 is above 464 (`plutil -p` of the app's `Info.plist`, as in 4.2) and that the live feed has the item (6.2); a build number of 464 means the tag was made on `ffe63429` and the real release must be redone as `0.1.0-alpha.3` with a newer commit. Also try on the same install the half that needs no second release: installed alpha.2, About, **Check now**, "up to date" (words [unverified]). Say what you see; it is the first time any of this has run for real.

## 7. Afterwards

- [ ] **7.1 A documentation pull request** (a worker can do it once you say the release is public): `README.md` line 38 and `docs/install.md` line 30 say alpha.1 is "the first alpha"; `SECURITY.md` line 23 names the supported version; `docs/trust.md` was "checked against the real release `v0.1.0-alpha.1`" and must be re-checked against alpha.2; `adopt-alpha-live.sh` (removed 2026-12-30) defaults to alpha.1; `docs/brief.md` gets a dated line that alpha.2 was released. No version text in the repository changes otherwise.
- [ ] **7.2 Remove the release clone and the scratch files**: `rm -rf /tmp/alpha1-*.md /tmp/live-appcast.xml /tmp/alpha2-download /tmp/sparkle-appcast /tmp/alpha2-mnt`. The clone's `dist/` holds the signed image and the feed; keep a copy of `appcast.xml` and `SHA256SUMS` if you want a record.

## 8. What was not verified

*Rewritten 2026-12-11 after the two rehearsals.* **Now seen for real** (rc1 and rc2, see [section 0](#0-where-things-stand-2026-12-10)): a tag run of the Release workflow through `verify`, `build`, `sign` (the environment approval, the Apple secrets, a real signature, a real notarization, `stapler`, Gatekeeper `Notarized Developer ID`), `attest` and `publish` to a draft; `gh attestation verify` on the DMG, `SHA256SUMS` and the SBOM; the Sparkle EdDSA signature checked against the committed public key; the `-rc` tag route after #626; the `Appcast` workflow's trigger (`release: published`) and its refusal of a rehearsal tag with the live feed untouched; the real key file in the secret.

**Still not verified** (the honest list; every item here is [unverified]):

- **The real appcast commit on publish.** The `Appcast` run has refused a rehearsal, but has never made the commit on a real tag: `gh run download` of the Release run's artifact, the contents-API commit to `site` (one file, no force), whether any branch rule on `site` blocks it, and whether the live copy matches the signed one byte for byte (Cloudflare Pages).
- **A clean-account walkthrough** of the downloaded image on a Mac account that has never had Tadpole ([#351](https://github.com/dills122/tadpole/issues/351)), and the manual update from alpha.1 (drag over, **Finish updating**).
- **A real in-app update.** Not run in either direction. The first one will be rc2 (build 464) to alpha.2, see 6.3. The "Finish updating" step after an in-app update, and the guard that stops Quit and Relaunch while setup runs ([#524](https://github.com/dills122/tadpole/issues/524)), have not been seen on a real Mac.
- **The backup of the update key** to two disks (step 2.6) is not recorded as done; `set-sparkle-key.sh` with real backup disks was not seen.
- **The old Mac route** (`scripts/release-local.sh`). Its own test passes with fake tools [measured, 2026-12-10, "all checks passed"], as does `scripts/test-set-version.sh`; the fallback has not been run for real. What it prints when it refuses is in the earlier version of this file in Git history.
- **`gh release download` of a draft** (only the optional second look in 4.1 uses it), and the optional app check in 4.2, on the real alpha.2 files.
- **The real alpha.2 draft itself**: the real tag has not been made, so none of the checks of section 4 has been run on it.

### Earlier list of 2026-12-10, kept as a record (superseded: the first bullets below are now seen, see above)

Everything below was written before the rehearsals. Bullets about a tag run, the `-rc` route and the `Appcast` trigger are **superseded by the 2026-12-11 list above**; the measurements stay as they were.

Everything below needs your keys or a real second Mac, so it was **not** run.

- **The fixed `-rc` rehearsal route, end to end.** The tag check and the refusal to write a rehearsal into the live appcast are tested (`scripts/test-release-appcast.sh`, `scripts/test-release-workflow.sh`), but no `-rc` tag has been run since the fix, and nothing here ran `gh release create` for a rehearsal draft or deleted one with `--cleanup-tag` [unverified].
- **A tag run of the Release workflow, end to end.** Never run: the `sign`, `attest` and `publish` jobs, the environment approval, the Apple secrets, a real signature, a real notarization, `stapler`, `spctl`, and `gh attestation verify` on a real file. What did run: the manual (unsigned) run on the PR branch ([release guide, section 6](../release.md#6-what-is-and-is-not-verified)), the workflow-rule test with 13 mutations, the Sparkle step and `scripts/appcast-ci.sh` against a throwaway key, and the secret scripts with a fake `gh`.
- **The `Appcast` workflow.** Never run: the `release: published` trigger, `gh run download` of an earlier run's artifact, the contents-API commit to `site`, and whether `site` has a branch rule that blocks it. Its checks are tested with a fake `gh`.
- **The real key file.** The format `generate_keys -x` writes was not seen (the scripts check only its shape and the committed public key; a throwaway 32-byte key worked with Sparkle's tools), and neither `set-sparkle-key.sh` with the real keychain nor the backup disks were tried.
- **The old Mac route.** The script's own test, `scripts/test-release-local.sh`, passes with fake tools [measured, 2026-12-10, "all checks passed"], and so does `scripts/test-set-version.sh`; neither touches a real key.
- **What `release-local.sh --dry-run` prints when everything is right.** Run in a scratch copy of `main` with a scratch `HOME`, a made-up notary profile name and no key it refuses cleanly: nothing written, exit status 2 [measured]. The three problems it printed, word for word:
  1. `No 'Developer ID Application' identity with its private key is in your keychain ('security find-identity -v -p codesigning' shows none). Create the certificate on this Mac (docs/release/owner-signing-checklist.md, Part 1), or open Keychain Access and check it is not marked expired.`
  2. `The notary credential 'w7-nonexistent-profile' does not work (it is missing, mistyped or revoked, or there is no network). Store it once with: xcrun notarytool store-credentials ...`
  3. `There is no update key yet: scripts/sparkle-public-key.txt holds only the placeholder. Make it once on this Mac with:  bash scripts/sparkle-keygen.sh --write  then commit that file (docs/release/owner-signing-checklist.md, Part 11). Without it the app could never verify an update.`

  With a made-up public key line but no Sparkle tools: `Sparkle's tools (generate_keys, generate_appcast, sign_update) are not in <folder>. SwiftPM fetches them with the pinned package: cd app && swift package resolve`. With stand-in tools and no key in the keychain: `The update signing key is not in your login keychain (generate_keys found none), so this release could not be signed for updates. If you made it on another Mac, import your offline backup there; otherwise make a new one with scripts/sparkle-keygen.sh --write (and commit the new scripts/sparkle-public-key.txt: every installed Tadpole would then need one manual download).` With a key in the keychain that is not the committed one: `The update key in your keychain is a different key from the public key committed in scripts/sparkle-public-key.txt. Shipping this would make every update fail its signature check. ...` (this last one is [inferred], covered by the fake-tool test only). `scripts/release-local.sh --publish-appcast --dry-run` with no `dist/` printed `nothing was changed. There is no .../appcast.xml: run scripts/release-local.sh on the release tag first (and publish the draft release), then this.` [measured]
- **The build itself on this commit with the release flags**, and the real size of the image.
- **`gh release download` of a draft** (only the optional second look uses it) against the real repository; and **Cloudflare Pages serving the feed byte for byte**.
- **In-app updating on a real Mac, in either direction.** Section 6.3 says why alpha.2 cannot test it.
- **The manual update from alpha.1** (drag over, **Finish updating**).

## 9. Roll back

Decide by how far you got. Never move or reuse a tag that was public; use the next version number instead.

| You are at | Do this |
|---|---|
| **Before the tag is pushed** | Nothing is public. Fix, then start again at 3.1. |
| **Tag pushed, draft only** (nobody can see it) | `gh release delete v0.1.0-alpha.2 --yes --cleanup-tag` removes the draft and the tag on GitHub (if the run never got as far as a draft, `git push origin :refs/tags/v0.1.0-alpha.2`); then `git tag -d v0.1.0-alpha.2` in your own checkout. Fix the cause, tag again (the same name is fine only because nobody could fetch it), run section 3 again. **Fallback if Actions itself is the problem:** `scripts/release-local.sh` on your Mac ([release guide](../release.md#sign-on-your-own-mac); its image and feed are made together there, never mix them with a CI image). |
| **Release published, appcast not committed yet** (the `Appcast` run is red or not started) | Make it a draft again so downloads stop: `gh release edit v0.1.0-alpha.2 --draft`. Nothing was ever offered through updates. Say on the release page what was wrong if people already downloaded it, then release `0.1.0-alpha.3` with a new tag. |
| **Appcast committed** | Take the update offer down first. Neither `scripts/publish-appcast.sh` nor the `Appcast` workflow will do it (it refuses to publish an older feed), so revert the one commit on `site` by hand: `git clone --branch site --single-branch https://github.com/dills122/tadpole.git /tmp/site-fix`, look at `git -C /tmp/site-fix log --oneline -3`, then `git -C /tmp/site-fix revert --no-edit <the commit named "appcast: Tadpole v0.1.0-alpha.2">` and `git -C /tmp/site-fix push origin site` (a normal push). That brings back the empty placeholder feed; check it as in 6.2 (the feed has no `<item>`). Then do the row above. |
| **A person already updated to the bad build** | Sparkle does not move anyone back. Ship a fixed build with a **higher** build number (a later commit, so a higher commit count) and a new version, and offer it through the appcast. A person can also go back to the programs they had before with `tadpole setup --rollback`, which alpha.2 has fixed; the app itself they replace by hand with a download. |
| **The update key was exposed** (the private key left your control but is still in your keychain; **delete the GitHub secret first**: Settings, Environments, release) | Stop offering updates (row above). **`bash scripts/sparkle-keygen.sh --write` alone does not make a new key**: it calls Sparkle's `generate_keys`, which finds the key already in your login keychain and reuses it, so the public key would not change and a recovery build would still trust the exposed key [read from the script and Sparkle 2.10.1's `generate_keys`, not run]. So: (1) if you may need the old key later, keep an offline copy first with `generate_keys -x <file>`; (2) in Keychain Access, login keychain, find Sparkle's private-key item (search for "sparkle" or "ed25519"; the exact item name is [unverified]) and delete it yourself; no script of ours deletes it; (3) run `bash scripts/sparkle-keygen.sh --write`; (4) **check the public key changed** before you commit: `git diff scripts/sparkle-public-key.txt` must show a different line, and `app/.build/artifacts/sparkle/Sparkle/bin/generate_keys -p` must print the new one; (5) commit that file by pull request, then ship a new build (`0.1.0-alpha.3`). Every installed alpha.2 trusts only the old key and will not accept a build signed with the new one, so each needs one manual download, and until then whoever holds the old key could sign an update those copies accept: say so on the release page. |
| **The update key was lost** (not in the keychain, no backup) | Nothing can sign for the old public key any more. `release-local.sh` refuses ("The update signing key is not in your login keychain"). Make a new key with `bash scripts/sparkle-keygen.sh --write` (there is none to reuse, so this one does make a new key), check the public key in `scripts/sparkle-public-key.txt` changed, commit it, and ship a new build; installed copies need one manual download. If you find the backup instead, import it (`generate_keys -f <file>` [unverified: the flag is from memory of Sparkle's help; run `generate_keys --help` first]) and nothing changes. |
| **The Developer ID certificate or the notary key was exposed** | Revoke it in Apple's pages and make a new one ([signing checklist, Part 8](owner-signing-checklist.md#8-if-notarization-fails)); do not publish what was signed with it. |

Cloudflare Pages also keeps earlier deployments in its dashboard, which can bring back an older site version [unverified: the button and its wording]; reverting the commit on `site` is the way written down here because it leaves a record in Git.

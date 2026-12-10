# In-app updates: Sparkle for the app, "Finish updating" for the helpers

2026-12-09 · revised after the updater spike · **Status: decided by the owner on 2026-12-09** ([brief, 2026-12-09 design decisions](../brief.md#2026-12-09-design-decisions)): "Go with Sparkle for the app bundle plus the existing Finish updating step. Skip the Homebrew tap." **Feed hosting and key custody decided by the owner the same day** (owner answers 1 and 2, [brief entry](../brief.md#2026-12-09-owner-decision-appcast-hosting-and-key-custody), [S112]): the appcast lives on a Cloudflare Pages site at `https://tadpole.shrimpworks.dev/appcast.xml`, and the private key stays in the owner's login keychain. **Slice 1 is built** (one pull request, [section 10](#10-build-plan-estimates-and-open-questions)); slice 2 is not. What slice 1 could not test (a real update on a real Mac, the Cloudflare site, the real keychain) is listed in section 10 and is **[unverified]** until the owner's one real update. No workflow file is changed: releases stay on `scripts/release-local.sh`.

Labels follow the [swarm charter](../swarm-charter.md): **[measured]**, **[inferred]** (read from code or docs, not run), **[unverified]**. **[verified: page]** means a web page read on 2026-12-09. The reasoning behind this choice is in the updater spike report (session treepool-247, 2026-12-09, kept outside Git; no source id assigned; its claims are re-labelled here). The 360-line own-updater plan is kept as [updates-own-updater.md](updates-own-updater.md).

> **Superseded by this revision** (marked, not deleted; the reasoning stays in [updates-own-updater.md](updates-own-updater.md)): the own-updater **slices 2 and 3**; **U-10** ("our own updater, not Sparkle"), which is reversed; **U-1 and U-3** (GitHub Releases feed, curl); **U-4** ("verify before execute") in part, because Sparkle's EdDSA check plus Developer ID and notarization replace the DMG-level checks; the spike's **Homebrew tap** option; and the `--from`, `--resume`, `--auto`, `--status`, `--forget-previous`, `update.json` and `quiesce` ideas. U-2 (opt-in) is kept. The U-n labels are the old plan's "Proposal U-n" rows, not the numbered owner questions of its section 13 (see the note in the superseded file). Carried over: opt-in and off by default, no automatic install in the alpha, helper copies under `~/.tadpole/bin`, the doctor `[ok]` line idea, and "compare to Git, not the daemon's cache".

## 1. The plan in five lines

1. **Sparkle 2 replaces `Tadpole.app` only.** It finds the update, shows its own window, downloads, checks the EdDSA signature and replaces the bundle in `/Applications`, then relaunches.
2. **The helpers are not in its path.** `~/.tadpole/bin` (`tadpole`, `tadpoled`, the shim) stays as copies. Launchd and the shim keep pointing there, **never into the bundle** (spike section 4: an in-place overwrite can crash a running signed binary, trashing the app would leave a dead launchd path, and the safe-point/stop/start work would remain anyway).
3. **After the relaunch the app sees its helpers are older** than `install.json` says and shows the **existing "Finish Updating…" banner**. That step is `tadpole setup`, the upgrade engine with its freeze checks, one previous version in `~/.tadpole/previous` and `--rollback` ([install guide, section 8](../install.md#8-update)).
4. **Off by default, opt-in, no automatic install.** One **Check now** button; an optional "once a day" switch. Sparkle is configured so it never asks and never installs by itself.
5. **One new secret:** an EdDSA key in the owner's login keychain. It authenticates the appcast entry; Apple's Developer ID signature and notarization still authenticate the app.

## 2. What existed before slice 1

This table is the state before slice 1 (kept as the record; section 10 says what slice 1 changed). In short: the About screen now has the opt-in switch and **Check now**, the release script signs for updates, and the tenet-10 audit allows exactly Sparkle.

| Piece | Today |
|---|---|
| About screen | "Tadpole never checks for updates by itself and sends nothing anywhere." **Check for Updates…** opens the Releases page; **Finish Updating…** appears when the app is newer than the programs it set up ([`AboutStrings.swift`](../../app/Sources/Settings/AboutStrings.swift), [`SetupNeed.swift`](../../app/Sources/Setup/SetupNeed.swift)). |
| Finish Updating | The banner opens a **guide with one line to paste in Terminal** (`<app>/Contents/Helpers/tadpole setup`); the app's own setup sheet refuses to run an upgrade because the upgrade would quit the app ([#435](https://github.com/dills122/tadpole/issues/435)). **`tadpole setup --keep-app`** (does not ask the app to quit) is merged ([PR #490](https://github.com/dills122/tadpole/pull/490)); the app does not pass the flag yet. |
| Release | [`scripts/release-local.sh`](../../scripts/release-local.sh) (owner's Mac) or the workflow: signed, notarized, stapled DMG, `SHA256SUMS`, SBOM; a **draft pre-release** ([release guide](../release.md)). `CFBundleVersion` is the commit count (`git rev-list --count HEAD`, [`make-app-bundle.sh`](../../scripts/make-app-bundle.sh)), so it already increases with every release [inferred]. |
| No-network rule | [Tenet 10](../standards/core-tenets.md#10-no-telemetry-and-no-network-calls-without-consent): opt-in, described first, owner decision. [`scripts/audit-no-network.sh`](../../scripts/audit-no-network.sh) rule 5 says `app/Package.swift` has no `.package(`; [`make-sbom.sh`](../../scripts/make-sbom.sh) stops if the app gains a package. |

## 3. The flow

1. The user presses **Check now** (or turned on "once a day"). Sparkle fetches the appcast, compares `sparkle:version` with `CFBundleVersion`, and shows its standard window. Nothing is downloaded until the user chooses **Install Update**.
2. Sparkle downloads the DMG, verifies its EdDSA signature (`SUVerifyUpdateBeforeExtraction` = YES, so before extraction), replaces the app, relaunches it.
3. The new app starts, sees `install.json` older than its own version, and shows **Finish Updating…**. Until the user finishes it, the **old daemon keeps running** and `git` keeps working through the old shim.
4. **Finish Updating** runs `tadpole setup --keep-app` from `Contents/Helpers` of the new app. Slice 1 keeps today's Terminal guide unchanged. **Not done in slice 1 (follow-up, not in section 10's list):** adding `--keep-app` to the pasted line now that #490 is merged; until then the pasted line asks the running app to quit, as it does today. Slice 2 lets the app run it itself.

**Skew while step 3 waits [inferred, not tested]:** a new app talks to an old daemon over the local socket. This already happens whenever the user drags a new app in, and `tadpole doctor` has a "protocol" check; the test that the new app tells the user, in words, if the daemon answers with an older protocol, instead of failing silently, was **not built in slice 1** (follow-up; it is not in section 10's list).

## 4. Sparkle configuration (opt-in, off by default)

Keys and meaning read from [sparkle-project.org/documentation/customization](https://sparkle-project.org/documentation/customization/) on 2026-12-09.

| Info.plist key | Value | Why | Status |
|---|---|---|---|
| `SUFeedURL` | `https://tadpole.shrimpworks.dev/appcast.xml` ([section 5](#5-the-appcast)); written by `make-app-bundle.sh` from `scripts/lib-sparkle.sh` | the only network address the app holds | [verified: page] |
| `SUPublicEDKey` | public half of the EdDSA key, from `scripts/sparkle-public-key.txt`; **a marked placeholder until the owner has run `scripts/sparkle-keygen.sh`** (a release is refused while it is the placeholder, and the app keeps the updater off) | verifies every update | [verified: page] |
| `SUEnableAutomaticChecks` | **NO** | "disables automatic checking for updates by default, also without asking your users for permission". **Unset would prompt on the second launch**, which is a consent we do not want Sparkle to phrase for us. | [verified: page] |
| `SUAutomaticallyUpdate` | **NO** (also the default) | no silent download and install | [verified: page] |
| `SUAllowsAutomaticUpdates` | **NO** | removes the "download and install automatically" option from Sparkle's window, so the alpha cannot be switched into auto-install | [verified: page]; the Sparkle version that added it was not checked |
| `SUEnableSystemProfiling` | **NO** (default) | no hardware or OS profile is sent | [verified: page] |
| `SUVerifyUpdateBeforeExtraction` | YES | check the signature before unpacking; the page says use it only if you are unlikely to lose the private key, which is why key custody is question 2 | [verified: page] |
| `SUScheduledCheckInterval` | 86400 | one day, written out so it is not a default we rely on | [verified: page] |
| `SURequireSignedFeed` | not used | needs Sparkle 2.11, which the page labels beta; revisit when it is final | [verified: page] |

**Runtime.** The About switch **Check for updates once a day** sets `automaticallyChecksForUpdates` (the documented runtime pair of `SUEnableAutomaticChecks`); **Check now** calls `checkForUpdates`. The switch is stored by Sparkle in the app's own preferences. The interval default is one day (`SUScheduledCheckInterval` 86400 [verified: page]). **What Sparkle's request contains** is read from its source in [section 5.2](#52-sparkles-own-request-read-from-its-source-2101-2026-12-09-s115): the `User-Agent` is `Tadpole/<version> Sparkle/2.10.1` [verified: source]; the headers Apple's networking adds to every request on top of that (for example the language) were **not captured** [unverified], so the About text says "the ordinary headers any web request carries" and does not claim more. A capture on a real Mac belongs to the owner's one real update test (section 10).

## 5. The appcast

A Sparkle appcast is an `appcast.xml` with one `<item>` per release: version, the DMG's URL, `sparkle:edSignature`, length, optional release notes. `generate_appcast` writes it from a folder of archives and signs with the key in the keychain; `sign_update` signs or verifies one file [verified: [publishing page](https://sparkle-project.org/documentation/publishing/)]. DMG archives are supported; Sparkle recommends APFS with lzfse, and ours is HFS+/UDZO ([`make-dmg.sh`](../../scripts/make-dmg.sh)) [**unverified** that Sparkle accepts it; the owner's one real update test is the first time].

**Hosting: decided by the owner on 2026-12-09 [S112].** The appcast is served from a **Cloudflare Pages site**, at exactly **`https://tadpole.shrimpworks.dev/appcast.xml`**. That is the `SUFeedURL` baked into the app; it is **not** a github.com URL, and it can never change without a manual reinstall. The DMGs stay GitHub release assets (the appcast's enclosure URLs point at them). The owner owns `shrimpworks.dev` and its DNS is on Cloudflare.

- **Source of the site:** a branch named **`site`** of this repository, with only static files at its root (`index.html`, `download/`, `trust/`, `assets/`, `appcast.xml`, `_headers`; owner steps in that branch's README, [site PR #501](https://github.com/dills122/tadpole/pull/501)). Cloudflare Pages is connected to the repository by the owner's own dashboard step through Cloudflare's Git integration, with **production branch = `site`**, no build command and preview builds off. **No deploy token and no Cloudflare API key exist on the owner's Mac or in the repository.**
- **Per release:** the release script commits the regenerated `appcast.xml` to `site` and pushes `site`. **Never `main`**, so a release adds no macOS CI run (CI runs on pull requests and pushes to `main` only, [`ci.yml`](../../.github/workflows/ci.yml)). Each push to `site` is one Pages build. The appcast is regenerated from all published DMGs each release, so a lost file is rebuilt. **(As built in slice 1 the feed holds only the release just made: the earlier DMGs are not in `dist/`, so earlier items are not rebuilt. Sparkle offers the newest item, so installed copies still update; keeping older items is a follow-up if anyone needs it.)**
- **Options considered earlier: superseded by this decision, kept for the record.** The owner chose a URL on the project's own domain, so the host can change without touching the app (A would have put a github.com URL into every shipped app).

| | A. Release `appcast` with one asset, replaced each release (was recommended [inferred]) | B. `appcast.xml` committed on `main` (Maccy, Hammerspoon do this) | C. GitHub Pages |
|---|---|---|---|
| URL | `github.com/dills122/tadpole/releases/download/appcast/appcast.xml` | `raw.githubusercontent.com/.../main/appcast.xml` | `<owner>.github.io/tadpole/appcast.xml` |
| Per-release cost | `gh release upload --clobber` in `release-local.sh` | **a commit to `main` per release** (a PR and a macOS run) | a push to a Pages branch |
| Owner setting | none | none | enable Pages |

What was chosen is closest to C (a pushed branch served as a site), on Cloudflare Pages and the project's own domain instead of `github.io`.
- **Vendor facts, read 2026-12-09 [S113]** (each row's page is linked in the [`site` README](https://github.com/dills122/tadpole/blob/site/README.md)):

| Fact | Status |
|---|---|
| Cloudflare Pages Free: 500 builds a month, 1 concurrent build, 20,000 files per site, 25 MiB per file, 100 custom domains per project | [verified: page] |
| Production branch may be a non-default branch (Settings, Build, Branch control); the branch must have been pushed first; other branches get preview deployments unless "Preview branch: None" | [verified: page] |
| Build command may be blank; custom domain on a zone already in Cloudflare gets its CNAME automatically | [verified: page] |
| Default static `Cache-Control: public, max-age=0, must-revalidate` with `Etag`; `_headers` can override | [verified: page] |
| Bandwidth limit; the output directory value `/`; the GitHub app's exact permissions | **[unverified]** (not stated on the pages read) |
| Sparkle requires an HTTPS appcast (ATS blocks HTTP by default); the appcast User-Agent is `<App>/<version> Sparkle/<version>`; system profiling is off by default | [verified: page or Sparkle source] |
| A plain https host needs no ATS exception; how Sparkle follows **redirects**; whether HTTP cache headers affect the appcast fetch; whether Sparkle checks the appcast's **Content-Type** | **[unverified]**. Until slice 1's real update test settles them: serve the appcast directly (no redirect) at the final URL. |

### 5.1 How slice 1 publishes the feed (built; not yet run on a real Mac)

The `site` branch is the website of section 5 (its `index.html`, `_headers` and the rest belong to that site PR). Slice 1 touches **only `appcast.xml`** on it. **Order matters:**

1. `release-local.sh` builds, signs, notarizes, then signs the finished image for updates and writes `dist/appcast.xml`. It publishes nothing and has no push command.
2. The owner publishes the draft release on GitHub. The appcast points at the disk image there, so a feed that goes live first would send every tester to a missing file.
3. `release-local.sh --publish-appcast` does **not** rebuild (a rebuild is a different image and the signature would not fit). It hands the appcast and the image to [`scripts/publish-appcast.sh`](../../scripts/publish-appcast.sh), which refuses (exit 2, nothing pushed) unless the release is public (not a draft) and the image on GitHub has the same SHA-256 as the one that was signed. It then clones `site` (or starts it), replaces `appcast.xml`, leaves every other file alone, makes one commit and **one normal (not forced) push of `site` only**. It refuses `main`, `master` or an empty branch name, and its test checks that it has exactly one push command. Pushing to `site` starts no workflow (`ci.yml` and `release.yml` do not trigger on it [measured: read 2026-12-09]).

The owner's Pages settings are in the checklist ([Part 11](../release/owner-signing-checklist.md#11-updates-the-update-key-and-the-cloudflare-site)): production branch `site`, build command empty, **preview branches None** (otherwise every pushed worker branch starts a Pages build against the 500 a month).

### 5.2 Sparkle's own request, read from its source (2.10.1, 2026-12-09) [S115]

| Fact | Label |
|---|---|
| The `User-Agent` is `<app name>/<app display version> Sparkle/<Sparkle version>`, for us `Tadpole/<version> Sparkle/2.10.1` (the name is non-ASCII-cleaned). Source: `SPUUserAgent+Private.m`. | [verified: source] |
| The feed request is a GET with `Accept: application/rss+xml,*/*;q=0.1`, the local cache ignored, and the headers above. Source: `SUAppcastDriver.m`, `SPUDownloadDriver.m`. | [verified: source] |
| It is sent through a URL session with the **default** configuration (`SPUDownloader.m`, line 84). Whatever headers Apple's networking adds to every request (for example `Accept-Encoding`, and likely `Accept-Language`, which shows the system language) were **not captured**. | [verified: source] for the configuration; [unverified] for the added headers (a capture on a real Mac is the owner's real update test) |
| Replies with a status from 200 to 399 are accepted; anything else fails with a message. No check of `Content-Type` is made in the downloader files (the MIME type is passed on, not tested). | [verified: source] |
| Redirects: the downloader files set no redirect handler, so Apple's default (follow) applies. We serve the file directly, no redirect. | [inferred] |
| Cloudflare Pages: requests to static assets are free and unlimited on free and paid plans. Any bandwidth cap was not found. A Git-connected project cannot later become a Direct Upload project (it can stop auto-deploying). | [verified: Pages pricing and Git integration pages]; [unverified] for a bandwidth cap |
| **Risk:** Cloudflare now points new static sites at Workers Static Assets and the Pages pages carry a "Migrate to Workers" link. Pages works today; a move would keep the same git integration and the same address. | [verified: the pages]; the owner chose Pages |

## 6. Signing the update

- **Key:** `generate_keys` (Sparkle's tool) creates the EdDSA key in the **owner's login keychain** and prints the public key for `SUPublicEDKey`; the owner runs it once through [`scripts/sparkle-keygen.sh`](../../scripts/sparkle-keygen.sh), which prints only the public key (and with `--write` puts it in `scripts/sparkle-public-key.txt`) and tells the owner how to export an offline backup by hand. **Key custody (owner answer 2): the private key lives only in the owner's login keychain; it is never a GitHub secret.** The owner backs it up as an export kept offline. No worker ever sees it (same rule as the Developer ID key and the notary profile). Rotation is possible if the app is Developer ID signed, one of certificate or key at a time [verified: page, per the spike].
- **What must be added (not added here):** (1) the Sparkle package and `Sparkle.framework` embedded in the app and signed inside-out, no `--deep`, in `make-app-bundle.sh`; (2) in `release-local.sh`, after the image is notarized, **stapled** and checked (the staple changes the bytes, so sign last): `generate_appcast` (which signs with the keychain key) and `sign_update --verify` on the finished image, then checks that the entry names this image's address and build; the appcast reaches the site in a separate step after the release is public ([section 5.1](#51-how-slice-1-publishes-the-feed-built-not-yet-run-on-a-real-mac)); and plain-words refusals before anything is built: no committed public key, Sparkle's tools missing, the keychain has no key (`generate_keys -p` prints nothing), or the keychain key is not the committed public key. Only the public half is ever looked up [measured by the tests: fake tools, no keychain]; (3) `verify-release.sh` checks the framework layout and the plist keys of section 4; (4) the owner checklist gets the key steps ([owner signing checklist](../release/owner-signing-checklist.md)); (5) the **workflow** route gets the same only if the owner moves releases back to CI, which would put the private key in a GitHub secret (question 3).
- **Two signatures, two jobs:** the EdDSA signature says "the owner published this appcast entry"; Developer ID plus notarization says "Apple knows who built this app". Losing the EdDSA key means a rotation or a manual download, never silent harm to installed users.

## 7. What changes in the SBOM, the trust page and the tenet-10 audit

- **SBOM** ([`make-sbom.sh`](../../scripts/make-sbom.sh)), **as built in slice 1**: the only allowed `.package(` line is Sparkle at `exact: "2.10.1"` (the pin lives in [`scripts/lib-sparkle.sh`](../../scripts/lib-sparkle.sh) and `app/Package.swift` together), `app/Package.resolved` is committed and must hold exactly that one pin; the file lists Sparkle (version, git revision, the license note, how it is carried: framework, `Autoupdate`, `Updater.app`, XPC services removed) and the app `TadpoleMenuBar` depending on it, and fails on any other package or any other version. **Superseded:** "swift-packages: none".
- **[docs/trust.md](../trust.md):** the sentence "There is no telemetry, no update check" becomes true-with-a-condition: "the app contains an update client (Sparkle) that is **off until you press Check now or turn on the daily check**; it then asks one address for the appcast; it sends nothing else and installs nothing without your click." Section 2's "the menu bar app uses no third-party packages" gains Sparkle. Both are edited in slice 1; the header capture was not done (section 10), so the page says what is verified and what is not.
- **Tenet-10 audit** ([`audit-no-network.sh`](../../scripts/audit-no-network.sh)): the app now **holds** a network client, held shut by configuration, not absent. **As built in slice 1**, rule 5 allows exactly Sparkle at the pinned version, named in the script as the owner's tenet-10 exception; rule 6 fails unless `make-app-bundle.sh` writes `SUEnableAutomaticChecks`, `SUAutomaticallyUpdate`, `SUAllowsAutomaticUpdates` and `SUEnableSystemProfiling` as false; rule 7 allows `import Sparkle` in one file only (`app/Sources/App/SparkleUpdateChecker.swift`); rule 8 (`--app Tadpole.app`) reads the **built** `Info.plist` and fails unless those four are false and `SUFeedURL` is the one address. `scripts/verify-release.sh` checks the same keys on the image of every release, and that `Contents/Frameworks` holds only `Sparkle.framework`, signed by the app's team with the hardened runtime. The daemon, shim and CLI rules stay unchanged (still no network library). The tenet's own example sentence ("the app sources hold no network client") is updated in slice 1's PR. **The owner's decision of 2026-12-09, recorded in the brief, is the tenet-10 consent for this one opt-in client**; it covers nothing else.

## 8. Failure matrix

"Nothing changed" means the old app, the helpers, the service and the user's data are as before.

| Failure | What happens |
|---|---|
| **Offline**, DNS, proxy | Sparkle says it could not check; nothing changed; no retry loop beyond the next user press or daily tick. |
| **Bad EdDSA signature**, tampered or wrong-key DMG | Sparkle refuses before extracting; nothing installed; the message names no hostile detail. |
| **Appcast edited or broken** | No usable update; at worst the user is not offered one. It cannot make the app install a DMG the key did not sign. |
| **Disk full** | Download or replace fails; Sparkle keeps the old app; nothing changed. |
| **Crash or power loss after the bundle is replaced, before the helpers are swapped** | New app, old helpers, **old daemon still running**, shim still fails open. On the next launch `install.json` is older than the app, so **Finish Updating** appears again and `tadpole setup` runs the normal upgrade. Same state as a drag-and-drop update [inferred]. |
| **Crash during `tadpole setup`** | Setup replaces `tadpole` and `tadpoled` one after the other, so a crash between them leaves a mixed pair. **Fixed by [#494](https://github.com/dills122/tadpole/issues/494):** a rerun now leaves the kept `~/.tadpole/previous` copy alone when it comes from an upgrade that never passed its check (and was not rolled back to), finishes the update, and `tadpole setup --rollback` still restores the complete old pair [measured: tests that stop between the two replacements, on a throwaway home with a fake service; [unverified] on a real Mac]. Before the fix a rerun deleted `previous/` and copied the mixed pair, so the old pair was lost (**superseded**, kept here for the record). Install guide: [if an update is interrupted](../install.md#8-update). |
| **Crash during `tadpole setup --rollback`, or a rollback that has to restore data** | **Fixed by [#514](https://github.com/dills122/tadpole/issues/514):** the rollback marks the kept record `rolling_back` (synced) before the first copy and clears it at the end. While it is set, or while the programs in `~/.tadpole/bin` are not the ones `install.json` records, a plain `tadpole setup` refuses and leaves `previous/` alone; `--rollback` again finishes it. Before the fix a rerun after a verified upgrade deleted `previous/` and kept a mixed set (**superseded**). **Fixed by [#513](https://github.com/dills122/tadpole/issues/513):** the saved state is restored only when the old daemon says the registry schema is too new for it, or with `--restore-state`, and only after the current state is copied (checked, synced) to `previous/<v>/state-at-rollback/`; stale `-wal`/`-shm` files go with it; any failure says so and leaves the live state. Before the fix any start failure overwrote the live registry with no copy (**superseded**). [measured: tests on a throwaway home with a fake service; [unverified] on a real Mac.] Install guide: [section 8](../install.md#8-update). |
| **Quit, or the update's relaunch, while a setup or a removal is running** (audit finding F4, [#524](https://github.com/dills122/tadpole/issues/524)) | Built in slice 1. The app answers Quit and Command-Q with `terminateCancel` and one plain sentence ("Tadpole is still setting up or removing something... Wait for it to finish, then quit."), and Sparkle's `shouldPostponeRelaunchForUpdate` is held back by a gate that releases only when no setup (real run), normal removal, force removal or cleanup removal is running (`WorkGuard`, `RelaunchGate`). Without this, a relaunch would replace the bundle that `tadpole setup` copies its programs from (the #494 class) and end the app before a removal's outcome is shown [measured: model tests with a fake sleeper and a fake notice]. **[unverified on a real Mac]:** that Sparkle waits for the block and then relaunches normally, and what Sparkle does if a termination it asked for is cancelled after the hold was released. |
| **New app will not start** | The daemon and shim are untouched and keep working. The user reinstalls the previous app (below). |

**While any of this is half done:** the daemon keeps doing what it does (isolation of worktrees, the removal journal, fail-open `git`) because nothing in the app update touches it.

## 9. Rollback

- **The app:** keep the previous DMG (the owner's release folder and the GitHub release assets stay) and reinstall it by hand. Sparkle offers no downgrade [**unverified**; the pages read say nothing about it].
- **The helpers:** `tadpole setup --rollback` already restores the one kept previous version ([install guide](../install.md#8-update); [measured: 30 PASS in the cut-over rehearsal, per the superseded doc]). It still asks the app to quit.
- **Data:** migrations stay expand-then-contract (owner answer U7) and the daemon refuses a registry newer than itself (`SchemaTooNew`) rather than downgrading, so rollback never meets a database it cannot read [inferred].

## 10. Build plan, estimates and open questions

Estimates are agent-days [inferred]. **Each slice is one task and one PR** (owner rule 2026-12-09), several commits inside.

| Slice | Delivers | Effort |
|---|---|---|
| **1. Sparkle in the app, opt-in. BUILT 2026-12-09 (one pull request).** | SwiftPM Sparkle **exactly 2.10.1** (`app/Package.swift`, `app/Package.resolved`); `Info.plist` keys of section 4 written by `make-app-bundle.sh`; About: the opt-in switch "Check for updates once a day" (off), **Check now**, plain-words text, behind an `UpdateChecking` protocol (Sparkle is imported in one file; tests use a fake, no real network); `make-app-bundle.sh` embeds `Sparkle.framework` (headers and XPC services left out) and signs inside out, no `--deep`; `make-sbom.sh`, `audit-no-network.sh` (rules 5 to 8) and `verify-release.sh` as in section 7; `release-local.sh`: key and tool checks before anything is built, signing for updates last, `--publish-appcast` (no rebuild) through `publish-appcast.sh` to the `site` branch; a quit guard and a relaunch hold (`applicationShouldTerminate` and Sparkle's postpone hook, audit F4) so neither cuts off a setup or a removal; `scripts/sparkle-keygen.sh` for the owner; the prerequisite [#494](https://github.com/dills122/tadpole/issues/494) fix was already merged. | about **4.5 to 5** + a short owner click-through |
| **2. Only if needed** | The app runs **Finish Updating** itself with `--keep-app` instead of the Terminal guide ([#435](https://github.com/dills122/tadpole/issues/435) wish 1; the flag itself is in #490), and `--relaunch-app`, `update_pending` (wishes 2 and 3); release-workflow route if releases move to CI. Build it only if testers find the Terminal step a problem. | about **1.5 to 2** |

**What slice 1 did NOT do, and could not test** (all **[unverified]** until the owner's one real update):

- **A real update on a real Mac.** No update was run, no appcast was served, no real keychain was touched; every script test uses fake tools and a made-up public key. The owner needs, once, after the steps below: install an older signed build, publish a newer one, press **Check now**, and see it update and then offer **Finish Updating**. Whether Sparkle accepts our HFS+/UDZO disk image, whether the Cloudflare certificate meets ATS, which headers Apple's networking adds to the request, and how the updater's window behaves in a menu bar app with no Dock icon are all first seen there.
- **A capture of the real request** (needs a run of the updater): the `User-Agent` is read from source, but the headers Apple's networking adds were not seen.
- **`generate_keys -p`** behaviour when the keychain holds no key (the script treats empty output as "no key"; not run against a real keychain).
- **The Cloudflare Pages project** (owner dashboard visit) and the `site` branch's first push.
- **The workflow route** (`release.yml`) is untouched: it builds the app with `make-app-bundle.sh`, which now needs the Sparkle framework and refuses a release with the placeholder key. It was not run; it matters only if releases move back to CI, which would put the update key in a GitHub secret (owner answer 2 says no).

**Owner steps, once, in order** (docs/release/owner-signing-checklist.md, Part 11): (1) `cd app && swift package resolve`; (2) `bash scripts/sparkle-keygen.sh --write`, back up the private key by hand as the script says, commit `scripts/sparkle-public-key.txt`; (3) in the Cloudflare dashboard create the Pages project from this repository (production branch `site`, build command empty, preview branches None, custom domain `tadpole.shrimpworks.dev`); (4) cut a release as usual with `scripts/release-local.sh`, publish the draft, then `scripts/release-local.sh --publish-appcast`.

**What was cut and why.** About 11 of the old plan's 15 agent-days (journaled swap supervisor, state snapshot, self-quit and progress UI, `quiesce`, `update.json`, download host allow-list) rebuilt what Sparkle already does for the bundle, and no app in the spike's sample of eight built a supervisor around a daemon with user data, because none has one. The part that did need care (helpers) already exists as `tadpole setup`. The Homebrew tap was dropped by the owner. Evidence: the spike report, sections 2 to 5 (outside Git).

**Owner questions 1 and 2: answered 2026-12-09 [S112].** What they asked, kept for the record: (1) hosting: a release named `appcast` (recommended, A), a file on `main` (B) or GitHub Pages (C), and which URL to bake into every shipped app; (2) key custody: the EdDSA key only in the owner's login keychain with an offline backup, releases staying on `release-local.sh`, a GitHub secret only if the workflow route keeps signing. Answers:

1. **Appcast hosting: decided.** Cloudflare Pages at `https://tadpole.shrimpworks.dev/appcast.xml`, source on the `site` branch ([section 5](#5-the-appcast)). Still for the owner: the one-time Cloudflare dashboard connection (steps in the `site` branch README).
2. **Key custody and CI: decided, yes.** The EdDSA key lives only in the owner's login keychain, with an offline backup the owner keeps; never a GitHub secret. Releases stay on `release-local.sh`; the script comes with slice 1.

**Truly still open:** the maker name for the site's credit (a marked placeholder until the owner supplies it) and whether the Cloudflare setup is later written as code (a separate, pending owner decision; nothing is written here).

Everything else from the 14 update answers carries over as the brief records; a signing identity change means a manual download (U6), the alpha is the only channel (U5).

Related: [install and setup](install-and-setup.md) · [trust and provenance](trust-and-provenance.md) · [core tenets](../standards/core-tenets.md) · [release guide](../release.md) · [install guide](../install.md) · [brief](../brief.md) · [superseded own-updater plan](updates-own-updater.md)

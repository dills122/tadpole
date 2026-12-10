# In-app updates: Sparkle for the app, "Finish updating" for the helpers

2026-12-09 · revised after the updater spike · **Status: decided by the owner on 2026-12-09** ([brief, 2026-12-09 design decisions](../brief.md#2026-12-09-design-decisions)): "Go with Sparkle for the app bundle plus the existing Finish updating step. Skip the Homebrew tap." Nothing below is built. Feed hosting and key custody were **decided by the owner on 2026-12-09 [S112]** (section 5, section 10, [brief entry](../brief.md#2026-12-09-owner-decision-appcast-hosting-and-key-custody)); everything still marked **proposal** (key handling details, slices) needs the owner's word where section 10 says so. No product code, workflow or release file is changed by this document.

Labels follow the [swarm charter](../swarm-charter.md): **[measured]**, **[inferred]** (read from code or docs, not run), **[unverified]**. **[verified: page]** means a web page read on 2026-12-09. The reasoning behind this choice is in the updater spike report (session treepool-247, 2026-12-09, kept outside Git; no source id assigned; its claims are re-labelled here). The 360-line own-updater plan is kept as [updates-own-updater.md](updates-own-updater.md).

> **Superseded by this revision** (marked, not deleted; the reasoning stays in [updates-own-updater.md](updates-own-updater.md)): the own-updater **slices 2 and 3**; **U-10** ("our own updater, not Sparkle"), which is reversed; **U-1 and U-3** (GitHub Releases feed, curl); **U-4** ("verify before execute") in part, because Sparkle's EdDSA check plus Developer ID and notarization replace the DMG-level checks; the spike's **Homebrew tap** option; and the `--from`, `--resume`, `--auto`, `--status`, `--forget-previous`, `update.json` and `quiesce` ideas. U-2 (opt-in) is kept. The U-n labels are the old plan's "Proposal U-n" rows, not the numbered owner questions of its section 13 (see the note in the superseded file). Carried over: opt-in and off by default, no automatic install in the alpha, helper copies under `~/.tadpole/bin`, the doctor `[ok]` line idea, and "compare to Git, not the daemon's cache".

## 1. The plan in five lines

1. **Sparkle 2 replaces `Tadpole.app` only.** It finds the update, shows its own window, downloads, checks the EdDSA signature and replaces the bundle in `/Applications`, then relaunches.
2. **The helpers are not in its path.** `~/.tadpole/bin` (`tadpole`, `tadpoled`, the shim) stays as copies. Launchd and the shim keep pointing there, **never into the bundle** (spike section 4: an in-place overwrite can crash a running signed binary, trashing the app would leave a dead launchd path, and the safe-point/stop/start work would remain anyway).
3. **After the relaunch the app sees its helpers are older** than `install.json` says and shows the **existing "Finish Updating…" banner**. That step is `tadpole setup`, the upgrade engine with its freeze checks, one previous version in `~/.tadpole/previous` and `--rollback` ([install guide, section 8](../install.md#8-update)).
4. **Off by default, opt-in, no automatic install.** One **Check now** button; an optional "once a day" switch. Sparkle is configured so it never asks and never installs by itself.
5. **One new secret:** an EdDSA key in the owner's login keychain. It authenticates the appcast entry; Apple's Developer ID signature and notarization still authenticate the app.

## 2. What exists today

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
4. **Finish Updating** runs `tadpole setup --keep-app` from `Contents/Helpers` of the new app. Slice 1 keeps today's Terminal guide (and adds `--keep-app` to the pasted line, now that #490 is merged); slice 2 lets the app run it itself.

**Skew while step 3 waits [inferred, not tested]:** a new app talks to an old daemon over the local socket. This already happens whenever the user drags a new app in, and `tadpole doctor` has a "protocol" check; slice 1 adds one test that the new app tells the user, in words, if the daemon answers with an older protocol, instead of failing silently.

## 4. Sparkle configuration (opt-in, off by default)

Keys and meaning read from [sparkle-project.org/documentation/customization](https://sparkle-project.org/documentation/customization/) on 2026-12-09.

| Info.plist key | Value | Why | Status |
|---|---|---|---|
| `SUFeedURL` | the appcast URL ([section 5](#5-the-appcast)) | the only network address the app holds | [verified: page] |
| `SUPublicEDKey` | public half of the EdDSA key | verifies every update | [verified: page] |
| `SUEnableAutomaticChecks` | **NO** | "disables automatic checking for updates by default, also without asking your users for permission". **Unset would prompt on the second launch**, which is a consent we do not want Sparkle to phrase for us. | [verified: page] |
| `SUAutomaticallyUpdate` | **NO** (also the default) | no silent download and install | [verified: page] |
| `SUAllowsAutomaticUpdates` | **NO** | removes the "download and install automatically" option from Sparkle's window, so the alpha cannot be switched into auto-install | [verified: page]; the Sparkle version that added it was not checked |
| `SUEnableSystemProfiling` | **NO** (default) | no hardware or OS profile is sent | [verified: page] |
| `SUVerifyUpdateBeforeExtraction` | YES | check the signature before unpacking; the page says use it only if you are unlikely to lose the private key, which is why key custody is question 2 | [verified: page] |
| `SURequireSignedFeed` | not used | needs Sparkle 2.11, which the page labels beta; revisit when it is final | [verified: page] |

**Runtime.** The About switch **Check for updates once a day** sets `automaticallyChecksForUpdates` (the documented runtime pair of `SUEnableAutomaticChecks`); **Check now** calls `checkForUpdates`. The switch is stored by Sparkle in the app's own preferences. The interval default is one day (`SUScheduledCheckInterval` 86400 [verified: page]). **What Sparkle's request contains is [unverified]**: slice 1 captures the headers against a local test feed and writes the exact list into [trust.md](../trust.md); if it includes more than the app name and version, the About text says so.

## 5. The appcast

A Sparkle appcast is an `appcast.xml` with one `<item>` per release: version, the DMG's URL, `sparkle:edSignature`, length, optional release notes. `generate_appcast` writes it from a folder of archives; `sign_update` signs one file [verified: [publishing page](https://sparkle-project.org/documentation/publishing/)]. DMG archives are supported; Sparkle recommends APFS with lzfse, and ours is HFS+/UDZO ([`make-dmg.sh`](../../scripts/make-dmg.sh)) [**unverified** that Sparkle accepts it; slice 1 tests one real update first].

**Hosting: decided by the owner on 2026-12-09 [S112].** The appcast is served from a **Cloudflare Pages site**, at exactly **`https://tadpole.shrimpworks.dev/appcast.xml`**. That is the `SUFeedURL` baked into the app; it is **not** a github.com URL, and it can never change without a manual reinstall. The DMGs stay GitHub release assets (the appcast's enclosure URLs point at them). The owner owns `shrimpworks.dev` and its DNS is on Cloudflare.

- **Source of the site:** a branch named **`site`** of this repository, with only static files at its root (`index.html`, `download/`, `trust/`, `assets/`, `appcast.xml`, `_headers`; owner steps in that branch's README, [site PR #501](https://github.com/dills122/tadpole/pull/501)). Cloudflare Pages is connected to the repository by the owner's own dashboard step through Cloudflare's Git integration, with **production branch = `site`**, no build command and preview builds off. **No deploy token and no Cloudflare API key exist on the owner's Mac or in the repository.**
- **Per release:** the release script commits the regenerated `appcast.xml` to `site` and pushes `site`. **Never `main`**, so a release adds no macOS CI run (CI runs on pull requests and pushes to `main` only, [`ci.yml`](../../.github/workflows/ci.yml)). Each push to `site` is one Pages build. The appcast is regenerated from all published DMGs each release, so a lost file is rebuilt.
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

## 6. Signing the update

- **Key:** `generate_keys` (Sparkle's tool) creates the EdDSA key in the **owner's login keychain** and prints the public key for `SUPublicEDKey`. The owner backs it up as an export kept offline. No worker ever sees it (same rule as the Developer ID key and the notary profile). Rotation is possible if the app is Developer ID signed, one of certificate or key at a time [verified: page, per the spike].
- **What must be added (not added here):** (1) the Sparkle package and `Sparkle.framework` embedded in the app and signed inside-out, no `--deep`, in `make-app-bundle.sh`; (2) in `release-local.sh`, after the image is notarized and **stapled** (the staple changes the bytes, so sign last): `sign_update` on the DMG, `generate_appcast`, then commit `appcast.xml` to the `site` branch and push it, never `main` ([section 5](#5-the-appcast)); and a plain-words refusal if the key is not in the keychain, like the existing identity checks; (3) `verify-release.sh` checks the framework layout and the plist keys of section 4; (4) the owner checklist gets the key steps ([owner signing checklist](../release/owner-signing-checklist.md)); (5) the **workflow** route gets the same only if the owner moves releases back to CI, which would put the private key in a GitHub secret (question 3).
- **Two signatures, two jobs:** the EdDSA signature says "the owner published this appcast entry"; Developer ID plus notarization says "Apple knows who built this app". Losing the EdDSA key means a rotation or a manual download, never silent harm to installed users.

## 7. What changes in the SBOM, the trust page and the tenet-10 audit

- **SBOM** ([`make-sbom.sh`](../../scripts/make-sbom.sh)): it fails on any `.package(` line and writes "swift-packages: none". It must learn one allowed component, Sparkle at a pinned version (SwiftPM `exact:`) with its license and its nested XPC helpers, and still fail on any other package.
- **[docs/trust.md](../trust.md):** the sentence "There is no telemetry, no update check" becomes true-with-a-condition: "the app contains an update client (Sparkle) that is **off until you press Check now or turn on the daily check**; it then asks one address for the appcast; it sends nothing else and installs nothing without your click." Section 2's "the menu bar app uses no third-party packages" gains Sparkle. Both are edited in slice 1, after the header capture of section 4.
- **Tenet-10 audit** ([`audit-no-network.sh`](../../scripts/audit-no-network.sh)): the app now **holds** a network client, held shut by configuration, not absent. Rule 5 allows exactly Sparkle at the pinned version; a new check reads the built `Info.plist` and **fails unless `SUEnableAutomaticChecks` is NO, `SUAutomaticallyUpdate` is NO and `SUAllowsAutomaticUpdates` is NO**; the daemon, shim and CLI rules stay unchanged (still no network library). The tenet's own example sentence ("the app sources hold no network client") is updated in slice 1's PR. **The owner's decision of 2026-12-09, recorded in the brief, is the tenet-10 consent for this one opt-in client**; it covers nothing else.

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
| **New app will not start** | The daemon and shim are untouched and keep working. The user reinstalls the previous app (below). |

**While any of this is half done:** the daemon keeps doing what it does (isolation of worktrees, the removal journal, fail-open `git`) because nothing in the app update touches it.

## 9. Rollback

- **The app:** keep the previous DMG (the owner's release folder and the GitHub release assets stay) and reinstall it by hand. Sparkle offers no downgrade [**unverified**; the pages read say nothing about it].
- **The helpers:** `tadpole setup --rollback` already restores the one kept previous version ([install guide](../install.md#8-update); [measured: 30 PASS in the cut-over rehearsal, per the superseded doc]). It still asks the app to quit.
- **Data:** migrations stay expand-then-contract (owner answer U7) and the daemon refuses a registry newer than itself (`SchemaTooNew`) rather than downgrading, so rollback never meets a database it cannot read [inferred].

## 10. Build plan, estimates and open questions

Estimates are agent-days [inferred; none built]. **Each slice is one task and one PR** (owner rule 2026-12-09), several commits inside.

| Slice | Delivers | Effort |
|---|---|---|
| **1. Sparkle in the app, opt-in** | SwiftPM Sparkle at a pinned version; `Info.plist` keys of section 4; About: switch, **Check now**, plain-words text; tests with a fake updater (no real network); `make-app-bundle.sh` nested signing; `make-sbom.sh` and `audit-no-network.sh` changes; `release-local.sh`: `sign_update`, `generate_appcast`, appcast commit to and push of the `site` branch, key-missing refusal; `verify-release.sh` and trust docs ([section 7](#7-what-changes-in-the-sbom-the-trust-page-and-the-tenet-10-audit)); header capture on a local feed; **prerequisite, now done: the fix for [#494](https://github.com/dills122/tadpole/issues/494) and its test (see the crash row of [section 8](#8-failure-matrix)); it was a small change in `crates/cli/src/setup/upgrade.rs`, owned code, no frozen file**. Needs the owner once: `generate_keys`, then one real update on the owner's Mac or a second user account. | about **4.5 to 5** + a short owner click-through |
| **2. Only if needed** | The app runs **Finish Updating** itself with `--keep-app` instead of the Terminal guide ([#435](https://github.com/dills122/tadpole/issues/435) wish 1; the flag itself is in #490), and `--relaunch-app`, `update_pending` (wishes 2 and 3); release-workflow route if releases move to CI. Build it only if testers find the Terminal step a problem. | about **1.5 to 2** |

**What was cut and why.** About 11 of the old plan's 15 agent-days (journaled swap supervisor, state snapshot, self-quit and progress UI, `quiesce`, `update.json`, download host allow-list) rebuilt what Sparkle already does for the bundle, and no app in the spike's sample of eight built a supervisor around a daemon with user data, because none has one. The part that did need care (helpers) already exists as `tadpole setup`. The Homebrew tap was dropped by the owner. Evidence: the spike report, sections 2 to 5 (outside Git).

**Owner questions 1 and 2: answered 2026-12-09 [S112].** What they asked, kept for the record: (1) hosting: a release named `appcast` (recommended, A), a file on `main` (B) or GitHub Pages (C), and which URL to bake into every shipped app; (2) key custody: the EdDSA key only in the owner's login keychain with an offline backup, releases staying on `release-local.sh`, a GitHub secret only if the workflow route keeps signing. Answers:

1. **Appcast hosting: decided.** Cloudflare Pages at `https://tadpole.shrimpworks.dev/appcast.xml`, source on the `site` branch ([section 5](#5-the-appcast)). Still for the owner: the one-time Cloudflare dashboard connection (steps in the `site` branch README).
2. **Key custody and CI: decided, yes.** The EdDSA key lives only in the owner's login keychain, with an offline backup the owner keeps; never a GitHub secret. Releases stay on `release-local.sh`; the script comes with slice 1.

**Truly still open:** the maker name for the site's credit (a marked placeholder until the owner supplies it) and whether the Cloudflare setup is later written as code (a separate, pending owner decision; nothing is written here).

Everything else from the 14 update answers carries over as the brief records; a signing identity change means a manual download (U6), the alpha is the only channel (U5).

Related: [install and setup](install-and-setup.md) · [trust and provenance](trust-and-provenance.md) · [core tenets](../standards/core-tenets.md) · [release guide](../release.md) · [install guide](../install.md) · [brief](../brief.md) · [superseded own-updater plan](updates-own-updater.md)

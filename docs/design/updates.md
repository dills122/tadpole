# In-app updates: Sparkle for the app, "Finish updating" for the helpers

2026-12-09 · revised after the updater spike · **Status: decided by the owner on 2026-12-09** ([brief, 2026-12-09 design decisions](../brief.md#2026-12-09-design-decisions)): "Go with Sparkle for the app bundle plus the existing Finish updating step. Skip the Homebrew tap." Nothing below is built. Everything marked **proposal** (feed hosting, key handling details, slices) still needs the owner's word where section 10 says so. No product code, workflow or release file is changed by this document.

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

**Hosting (proposal; question 1).** `/releases/latest/download/` cannot serve it, because it skips pre-releases and every alpha is one [verified: GitHub REST docs, in the superseded doc]. Options:

| | A. Release `appcast` with one asset, replaced each release | B. `appcast.xml` committed on `main` (Maccy, Hammerspoon do this) | C. GitHub Pages |
|---|---|---|---|
| URL | `github.com/dills122/tadpole/releases/download/appcast/appcast.xml` | `raw.githubusercontent.com/.../main/appcast.xml` | `<owner>.github.io/tadpole/appcast.xml` |
| Per-release cost | `gh release upload --clobber` in `release-local.sh` | **a commit to `main` per release** (a PR and a macOS run) | a push to a Pages branch |
| Owner setting | none | none | enable Pages |
| Fit | no repo churn; reviewable only by reading the file | review in a PR, but one PR per release | extra branch and site |

**Recommended: A** [inferred; the tag-asset URL behaviour is unverified until tried]. It adds no commit and no setting. The appcast is regenerated from all published DMGs each release, so a lost file is rebuilt.

## 6. Signing the update

- **Key:** `generate_keys` (Sparkle's tool) creates the EdDSA key in the **owner's login keychain** and prints the public key for `SUPublicEDKey`. The owner backs it up as an export kept offline. No worker ever sees it (same rule as the Developer ID key and the notary profile). Rotation is possible if the app is Developer ID signed, one of certificate or key at a time [verified: page, per the spike].
- **What must be added (not added here):** (1) the Sparkle package and `Sparkle.framework` embedded in the app and signed inside-out, no `--deep`, in `make-app-bundle.sh`; (2) in `release-local.sh`, after the image is notarized and **stapled** (the staple changes the bytes, so sign last): `sign_update` on the DMG, `generate_appcast`, then upload `appcast.xml` ([section 5](#5-the-appcast)); and a plain-words refusal if the key is not in the keychain, like the existing identity checks; (3) `verify-release.sh` checks the framework layout and the plist keys of section 4; (4) the owner checklist gets the key steps ([owner signing checklist](../release/owner-signing-checklist.md)); (5) the **workflow** route gets the same only if the owner moves releases back to CI, which would put the private key in a GitHub secret (question 3).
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
| **Crash during `tadpole setup`** | `tadpole setup` replaces each program by temp file and rename, so each file is whole, but the two programs are replaced one after the other, so a crash between them leaves a **mixed pair** [inferred: `crates/cli/src/setup/upgrade.rs`]. **A plain rerun is not safe today:** `is_upgrade()` still says "upgrade", and `UpgradePrep::apply` deletes the whole `~/.tadpole/previous` folder (`remove_dir_all`) before it backs up what is installed, so the rerun would keep the mixed pair as "previous" and lose the only complete old pair [inferred from the code, not run]. What is safe by the same reading: run **`tadpole setup --rollback` first**, while `previous/` still holds the complete old pair taken before anything was replaced; then update again. **Prerequisite in slice 1:** make an interrupted setup safe to rerun (do not discard an existing `previous/` while the installed pair is half-replaced) and prove it with a test that stops between the two replacements, or else the doc and the app tell the user to roll back first. Until that test passes, this row is a plan, not a guarantee. |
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
| **1. Sparkle in the app, opt-in** | SwiftPM Sparkle at a pinned version; `Info.plist` keys of section 4; About: switch, **Check now**, plain-words text; tests with a fake updater (no real network); `make-app-bundle.sh` nested signing; `make-sbom.sh` and `audit-no-network.sh` changes; `release-local.sh`: `sign_update`, `generate_appcast`, appcast upload, key-missing refusal; `verify-release.sh` and trust docs ([section 7](#7-what-changes-in-the-sbom-the-trust-page-and-the-tenet-10-audit)); header capture on a local feed; **the interrupted-setup fix and test of [section 8](#8-failure-matrix)** (small change in `crates/cli/src/setup/upgrade.rs`, which is owned code, not a frozen file [inferred; check the charter list first]). Needs the owner once: `generate_keys`, then one real update on the owner's Mac or a second user account. | about **4.5 to 5** + a short owner click-through |
| **2. Only if needed** | The app runs **Finish Updating** itself with `--keep-app` instead of the Terminal guide ([#435](https://github.com/dills122/tadpole/issues/435) wish 1; the flag itself is in #490), and `--relaunch-app`, `update_pending` (wishes 2 and 3); release-workflow route if releases move to CI. Build it only if testers find the Terminal step a problem. | about **1.5 to 2** |

**What was cut and why.** About 11 of the old plan's 15 agent-days (journaled swap supervisor, state snapshot, self-quit and progress UI, `quiesce`, `update.json`, download host allow-list) rebuilt what Sparkle already does for the bundle, and no app in the spike's sample of eight built a supervisor around a daemon with user data, because none has one. The part that did need care (helpers) already exists as `tadpole setup`. The Homebrew tap was dropped by the owner. Evidence: the spike report, sections 2 to 5 (outside Git).

**Open questions for the owner (only what truly remains):**

1. **Appcast hosting:** a release named `appcast` with one replaced asset (recommended, A), a file on `main` (B) or GitHub Pages (C)? Which URL do you want baked into every shipped app, since it can never change without a manual reinstall?
2. **Key custody and CI:** the EdDSA key lives only in your login keychain, with an offline backup you keep (a lost key means a manual download for every user). Do releases stay on `release-local.sh` only? If the workflow route keeps signing, the private key must become a GitHub secret.

Everything else from the 14 update answers carries over as the brief records; a signing identity change means a manual download (U6), the alpha is the only channel (U5).

Related: [install and setup](install-and-setup.md) · [trust and provenance](trust-and-provenance.md) · [core tenets](../standards/core-tenets.md) · [release guide](../release.md) · [install guide](../install.md) · [brief](../brief.md) · [superseded own-updater plan](updates-own-updater.md)

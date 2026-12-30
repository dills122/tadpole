# Finish updating without Terminal: the app refreshes its own helpers

2026-12-11 · worker session treepool-334 · **Status: design, not built. The owner answered its six questions on 2026-12-11 ([section 12](#12-decisions-owner-2026-12-11)); it ships in alpha.4, not alpha.3 (decision 5).** The owner's decision of 2026-12-11 ("yes, doc first", relayed by the coordinating orchestrator, [brief entry](../brief.md#2026-12-11-owner-decision-a-no-terminal-finish-updating-design-first)) asked for this document before any code. It changes no code, workflow or script. It expands **slice 2** of the [update plan](updates.md#10-build-plan-estimates-and-open-questions) ("the app runs Finish Updating itself"); where it differs from that row (scope, size), this page is the newer proposal and the row is kept as the record. The owner's answers to its six questions are recorded in [section 12](#12-decisions-owner-2026-12-11); where an answer differs from this page's recommendation (decision 5), the answer wins and the text below follows it.

> **Superseded in part on 2026-12-17** (owner decisions, [brief entry](../brief.md#2026-12-17-owner-decisions-zero-touch-update-finish-and-the-update-footer-909-s137), tracker [#909](https://github.com/dills122/tadpole/issues/909)). The in-app finish was not built for alpha.4. It is now **zero-touch**: after an update the app runs the finish **by itself** when nothing needs a decision, with no offer page and no Finish Update press. Superseded, kept below as the record: decisions 1 to 3 of [section 12](#12-decisions-owner-2026-12-11) (consent once per update by a press; the offer opening by itself; no in-app undo), the offer and press of [section 3.1](#31-step-by-step) steps 3 and 4, the consent text of [section 5.1](#51-what-the-person-agrees-to), and "rollback stays manual" in [section 10](#10-what-stays-manual-and-why). The exact command-line contract that replaces the sketches of [section 4.2](#42-flags-what-exists-and-what-is-new) is [section 13](#13-the-command-line-contract-for-the-automatic-finish-2026-12-17). **Built:** the command line in #910, the sidebar footer in #911, and the app's finish controller, bundle check and wiring in PR 3 of #909 (`app/Sources/Settings/UpdateFinishController.swift`, `BundleVerifier.swift`, `UpdateFinishRun.swift`); [unverified] on a real Mac until the release gate. Kept: the engine, the bundle checks of section 5.2, the failure table of section 6 and the rehearsal of section 8.

Labels: **[measured]** a run, a test or an observation on a real Mac, with the evidence named; **[read in code]** read from `main` at `d535ed93` (or from the named pull request), not run; **[inferred]** reasoned from the above; **[unverified]** not checked. "Old" and "new" mean the version installed before and after the update.

## 1. The problem

Today, after the app bundle is updated (by Sparkle or by dragging a new `Tadpole.app` in), the programs Tadpole runs from `~/.tadpole` are still the old ones. The app shows a **Finish Updating…** banner. Pressing it opens a guide whose only instruction is "Open Terminal, paste this line and press Return": `'/Applications/Tadpole.app/Contents/Helpers/tadpole' setup` (`app/Sources/Setup/UpdateGuide.swift`, `app/Sources/Setup/SetupStrings.swift`, `finishGuideStep`) [read in code]. The app does not run it itself because the upgrade asks the recorded app to quit before it replaces the programs, so the app would end its own run half way ([#435](https://github.com/dills122/tadpole/issues/435)) [read in code: `upgrade-prep` in `crates/cli/src/setup/upgrade.rs` calls `quit_app` unless `--keep-app`].

What the first real updates on the owner's Mac showed:

| Date | What happened | Evidence | Status |
|---|---|---|---|
| 2026-12-10, about 19:56 | The Terminal line (`setup --yes`) from 0.1.0-alpha.1 to 0.1.0-alpha.2-rc2 **stopped at step 3**: "Something still answers on the service's socket after stopping it." Nothing was replaced; the same command a few minutes later finished. Cause: setup checked the socket the instant `launchctl bootout` returned, while the old service was still exiting. | [#627](https://github.com/dills122/tadpole/issues/627) [measured: owner's run; cause read in code] | Fixed by [PR #646](https://github.com/dills122/tadpole/pull/646) (a bounded wait, about 10 s), merged 2026-12-11; was "open" when this page was first written |
| 2026-12-10 | Sparkle's **Install and Relaunch hung** (rc2 build 464 to alpha.2 build 466): a beep, the app stayed up, a force quit was needed; the bundle on disk had already been replaced. Cause: while any sheet is attached (About is a sheet, and Check now lives in it), AppKit drops `terminate` without asking the app delegate, so Sparkle's quit Apple Event is lost and its installer waits for ever. With no sheet, the quit worked and the new build relaunched in 0.3 s. | [#647](https://github.com/dills122/tadpole/issues/647) [measured by worker treepool-332 in scratch builds] | Fixed by [PR #650](https://github.com/dills122/tadpole/pull/650) (one quit path, `QuitRequest`), merged 2026-12-11; was "in progress" when this page was first written |
| 2026-12-11 | After a clean `setup` run **from the app's Helpers copy**, doctor said the launch agent points at the wrong program and told the owner to run `tadpole service install`, which would point the agent into the app bundle. A false alarm: the same doctor from `~/.tadpole/bin` was clean. | [#644](https://github.com/dills122/tadpole/issues/644) [measured] | Fixed by [PR #651](https://github.com/dills122/tadpole/pull/651) (the service program is read from the install record), merged 2026-12-11; was "in progress" when this page was first written |

The owner finds the Terminal step itself a problem (decision of 2026-12-11). A person who updated by pressing a button in the app is then asked to open a different program, paste a command they cannot read, and judge its output. On the first real try that output was a refusal telling them to stop a service that had already stopped (#627).

## 2. Goals and non-goals

**Goals**

1. After an update, the person finishes it **inside the app**: one offer, one click, visible progress, a plain result. No Terminal on the normal path.
2. **The same engine.** The app runs the `tadpole setup` upgrade that exists, with its freeze checks, one kept previous version, interrupted-upgrade recovery (#494, #514) and record lock. No second upgrade implementation in Swift.
3. **Nothing new is trusted.** The app runs only the helper inside its own bundle, after checking that bundle's signature, and it runs only the upgrade steps.
4. Every claim in [the trust page](../trust.md#3-what-does-it-do-on-my-mac) stays true, or the implementation pull request changes it in the same pull request ([section 5.5](#55-what-changes-on-the-trust-page)).
5. Every failure ends in a state the person can read and leave: nothing changed, finished, or "stopped part way, press Try Again". Plain `git` keeps working throughout (fail open).

**Non-goals**

- **No automatic install** of anything (brief U9: no automatic install in the alpha; Sparkle stays opt-in and off by default). The helper refresh runs only after the person's click.
- Not a new updater. Sparkle still replaces the bundle; this page starts after Sparkle's relaunch.
- No change to what a first install asks (the PATH line, login items, repositories). Finish updating never asks those questions and never acts on them.
- No in-app downgrade and no in-app rollback in the first build ([section 10](#10-what-stays-manual-and-why), [decision 3](#12-decisions-owner-2026-12-11)).
- No helper that runs as root, no privileged helper tool, no `SMJobBless`, no authorization prompt.

## 3. The flow, from Sparkle's relaunch to "Done"

### 3.1 Step by step

1. **Sparkle has installed the new bundle and relaunched it.** (How it gets there, including the #647 quit fix, is [section 7](#7-interplay-with-sparkles-relaunch-and-the-quit-path-of-647).) The old service is still running from `~/.tadpole/bin`; `git` goes through the old shim [read in code; [updates.md section 3](updates.md#3-the-flow)].
2. **The new app looks, read-only.** At launch it already runs `tadpole --json setup --dry-run --app <bundle>` from its own Helpers when an install record exists (`SetupModel.checkForUpdate`) [read in code]. Proposed: the dry run reports a top-level `update` object (new, [section 4.2](#42-flags-what-exists-and-what-is-new)), and the app trusts that, not a version-string compare. Today `SetupNeed.decide` compares version strings with a numeric compare [read in code]; that compare puts `0.1.0-alpha.2-rc2` after `0.1.0-alpha.2`, so it would not see the rc2-to-alpha.2 update; the dry-run look does, because the engine compares checksums [inferred, not run].
3. **The offer opens by itself, once per new build.** When an update is pending and this build has not yet offered it (a per-build flag in the app's own preferences), the app opens its main window in front (`NSApp.activate`) with the **Finish updating** page. Nothing runs. If the person closes it, the offer stays as a line in the popover, a line in About, and the existing banner; it never opens by itself again for that build ([decision 2](#12-decisions-owner-2026-12-11)).
4. **The person reads what will happen and presses Finish Update.** That press is the consent ([section 5](#5-consent-and-trust)).
5. **The app checks its bundle** (signature of the app and of each helper, then the checksums it will compare after the run; [section 5.2](#52-checks-before-anything-runs)). A failed check ends here with nothing run.
6. **The app runs the helper**: `<bundle>/Contents/Helpers/tadpole --json setup --yes --keep-app --upgrade-only --events --app <bundle>` ([section 4](#4-mechanism)). `WorkGuard` marks a setup as running, so Quit is refused with its existing sentence and any further Sparkle relaunch is held (`RelaunchGate`) [read in code: `app/Sources/Core/WorkGuard.swift`].
7. **Progress**: one row per step, driven by the helper's events. The connection banner ("lost its connection to the service") is held back while the run is going, because the service is stopped on purpose.
8. **The result**: the helper's final JSON report, plus the app's own after-check (the installed programs equal the bundle's, by checksum). The page shows **Tadpole is up to date** or one of the failure results of [section 3.3](#33-copy-drafts). The page stays until the person closes it (`outcomeOnScreen`, so a waiting Sparkle relaunch is held until then, as today).
9. **The app reconnects** to the new service and refreshes its lists. Done.

### 3.2 Where it shows, and the sheet problem

- **A page in the main window, not a sheet stacked on About.** #647 showed that an attached sheet makes AppKit drop every quit. Before the quit fix ([PR #650](https://github.com/dills122/tadpole/pull/650)), a Finish updating sheet would have made the same hang possible after it closed. The design shows Finish updating as the main window's content (closing the About sheet first if it is open). With the #647 fix in place a sheet would also be safe, because an allowed quit ends attached sheets first [read in code: `app/Sources/App/Window/QuitRequest.swift`, merged in #650; unverified on a real Mac]; the page is still the recommendation, because a sheet on a sheet is what failed.
- **Nothing hidden in an accessory app.** Tadpole is a menu bar app (`LSUIElement`): a window or alert it opens can land behind other apps. The offer and the result therefore always activate the app and show in its main window, never as a free-floating alert, never as a system notification (that needs a new permission prompt, which [review checklist 5.6](../standards/review-checklist.md) rules out without an owner decision). The popover line and the About line are the backup when the window was missed.
- **No Return key on Finish Update.** As with Set Up today ("pressed on purpose: it never answers Return", `app/Sources/Setup/SetupModel.swift`) [read in code]. Escape is Not Now before the run and does nothing during it.

### 3.3 Copy drafts

Plain words; `{old}` and `{new}` are versions. Drafts for the owner's review, not final text.

**Offer.** Title: **Finish updating Tadpole**

> Tadpole {new} is installed. Its background service and Git helper are still version {old}. Finishing the update switches them to {new}.
>
> What happens:
> - Tadpole's service stops for a moment. Git keeps working the whole time. A worktree you create in that moment is made by plain Git.
> - The service and the Git helper in your home folder (in `~/.tadpole`) are replaced with the ones inside this app. The old ones are kept in `~/.tadpole/previous`, so you can go back.
> - The service starts again, and Tadpole checks that your repositories and worktrees are as they were.
>
> What does not change: your shell files, your Git settings, your repositories and worktrees, and your login items.
>
> Nothing changes until you press Finish Update.

Buttons: **Not Now** · **Finish Update**

**Working.** Title: **Finishing the update…** Rows (each with a state word and a symbol: Waiting, Working…, Done, Skipped, Stopped):

1. Checking that now is a good moment
2. Stopping the service
3. Keeping a copy of version {old}
4. Replacing the service and the `tadpole` command
5. Replacing the Git helper
6. Starting the service
7. Checking your repositories and worktrees

Note under the list: "Keep Tadpole open until this finishes. Git keeps working meanwhile." After 60 s without a new event: "Still working. Stopping the service can take a little longer when it has a lot to save." Buttons: **Cancel**, disabled, with the help text "The update cannot be stopped half way. It finishes in a minute or two."

**Done.** Title: **Tadpole is up to date**

> Version {new} is running. The app, the service and the Git helper all match. A copy of version {old} is kept in `~/.tadpole/previous` until the next update.

Buttons: **Copy Report** · **Done**. If doctor found something (exit 5): title **Updated. One thing needs a look**, then doctor's own sentences under it; its "Run: …" advice is shown as text, never as a button.

**Refused, nothing changed.** Title: **The update was not finished**

> Nothing was changed. Version {old} is still running, and Git works as before.
>
> {reason}

Reasons, in the person's terms:

| Cause | Sentence |
|---|---|
| A worktree is being made, or an unfinished creation (freeze check) | "A worktree is being created right now. Wait for it to finish, then press Try Again." |
| Another setup holds the lock | "Another Tadpole change is running on this Mac, perhaps from Terminal. Wait for it to finish, then press Try Again." |
| The service did not stop in time (after the #646 wait) | "Tadpole's service did not stop in time, so nothing was replaced. Press Try Again. If it happens again, restart your Mac and open Tadpole: it offers to finish the update again." |
| Not enough space for the copy of the old version | "There is not enough free space in your home folder to keep a copy of version {old}. Free some space, then press Try Again." |

Buttons: **Copy Report** · **Try Again** · **Close**

**Stopped part way** (something was replaced). Title: **The update stopped part way**

> {reason} Your repositories and worktrees were not touched, and Git still works. Press Try Again: Tadpole finishes the update from where it stopped and keeps the copy of version {old}.

Buttons: **Copy Report** · **Try Again** · **Close**. A disclosure, **Go back to version {old} instead**, explains the manual route ([section 10](#10-what-stays-manual-and-why)).

**The bundle does not check out.** Title: **This copy of Tadpole cannot finish the update**

> Its signature does not check out, so Tadpole did not run anything from it. Nothing was changed. Download Tadpole again from the Releases page and drag it to Applications.

Buttons: **Open Releases Page** · **Close**

**Older app than programs (downgrade).** Title: **This app is older than its programs**

> The programs Tadpole set up are version {installed}, newer than this app ({bundle}). Finishing would go backwards, so Tadpole does not do it from here. To go back a version, follow "Roll back" in the install guide.

Buttons: **Open Install Guide** · **Close**

**A build without a release signature** (a developer build, signed ad hoc): the existing Terminal guide, unchanged.

### 3.4 Accessibility and VoiceOver

- Every row is one accessibility element: "Step 3 of 7, Keeping a copy of version 0.1.0-alpha.2, done". State is words plus a symbol, never colour alone; red only for Stopped ([review checklist 5.2](../standards/review-checklist.md)).
- Each step change posts an announcement (`NSAccessibility` announcement request, normal priority); the result posts a high-priority one with the title, and keyboard focus moves to the result title.
- The progress indicator has an accessibility value ("3 of 7 steps done"); with Reduce Motion it is a static count, no spinner.
- Buttons have labels that name the action ("Finish Update", "Try Again"); the disabled Cancel has its help text as its accessibility hint.
- Type and spacing from the tokens (`UIType`, `UISpacing`); light and dark checked.

## 4. Mechanism

### 4.1 What runs, as whom, where

| Question | Answer |
|---|---|
| Which program | Exactly `<the running app's bundle>/Contents/Helpers/tadpole`. **Never** the fallback to `~/.tadpole/bin/tadpole` that `SetupProgramLocator` has for the first-run sheet [read in code: `app/Sources/Setup/SetupRunner.swift`]; that copy is the old program, which is the thing being replaced. |
| How it is started | `Process` with an argument list, no shell, no `/bin/sh -c`, the same way `ProcessSetupRunner` starts setup today [read in code]. |
| As which user | The logged-in person, the same user as the app. Setup refuses to run as root [read in code: preflight]. No `sudo`, no authorization prompt, no privileged helper. |
| Environment | The fixed environment `ProcessSetupRunner` already builds: `HOME`, `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `SHELL` [read in code]. The pinned real Git does not depend on it: the pin is kept across upgrades unless `--repin` ([install-and-setup 5.2](install-and-setup.md#52-the-setup-steps)) [read in docs]. |
| Working folder | An empty temporary folder, never a repository, as today [read in code]. |
| Network | None. Setup never downloads anything ([install-and-setup 5.2](install-and-setup.md#52-the-setup-steps), rules) [read in docs]. |

### 4.2 Flags: what exists and what is new

| Flag | Exists? | Role here |
|---|---|---|
| `--json` (global) | yes | One final JSON report on stdout, read by `SetupReply.parse` [read in code]. |
| `--yes` | yes | Accepts the questions whose default is yes. It never adds the PATH line or a login agent by itself [read in code: setup help text]. |
| `--keep-app` | yes ([PR #490](https://github.com/dills122/tadpole/pull/490), merged) | `upgrade-prep` does not ask the running app to quit [read in code]. This is what lets the app survive its own run. |
| `--app <path>` | yes | The bundle path, so the record keeps the right app. |
| `--dry-run` | yes | The read-only look of step 2. |
| `--only <step>` | yes ([PR #594](https://github.com/dills122/tadpole/pull/594), merged) | Not used: one process under one lock is simpler and avoids [#605](https://github.com/dills122/tadpole/issues/605)'s stale snapshot between calls. Kept as the fallback if `--events` is not built. |
| **`--upgrade-only`** | **new** | The "`--yes` scoped to upgrade" guard. Runs only the upgrade steps (`upgrade-prep`, `binaries`, `shim`, `service`, `upgrade-verify`) and keeps the doctor report at the end. **Refuses before anything changes** (exit 4) unless the plan is an upgrade of an install that setup made, or the finishing of an interrupted one, in the upward direction. Refused together with `--rollback`, `--restore-state`, `--add-path-line`, `--login-service`, `--login-app`, `--repo`, `--repin`, `--git`, `--shell`, `--from`, `--only`, `--self-test` and `--no-service`. |
| **`--events`** | **new** | Progress as JSON Lines on **stderr**, one object per line: `{"event":"step","n":3,"id":"upgrade-prep","state":"started"}`, `…"state":"done"` (or `failed`, `skipped`), and `{"event":"waiting","id":"upgrade-prep","for":"service_stop","seconds":4}` while #646's wait runs. Ids and states only: no paths, no repository names; the sentences stay in the final report. Stdout is unchanged. Today the runner writes stderr to a temporary file and reads it at the end [read in code]; the new runner reads it line by line. |
| **`update` in the dry-run JSON** | **new** ([#435](https://github.com/dills122/tadpole/issues/435) wish 3) | `{"pending": true, "from": "<old>", "to": "<new>", "direction": "upgrade" \| "downgrade" \| "same_version", "interrupted": false}`. The direction comes from the engine's own version order, not from the app. |
| `--relaunch-app` | not built (#435 wish 2) | **Not needed.** The app that runs the refresh is already the new build; nothing has to be reopened. |

**One new CLI behaviour (not a flag):** today, if `upgrade-prep` fails **after** it stopped the service and **before** any program is replaced (for example the copy to `previous/` runs out of space), setup stops and leaves the service stopped [read in code: `UpgradePrep::apply` returns the error; nothing starts the service again]. Git then works as plain Git until the next run. Proposed: in that window setup starts the old service again (the old programs are untouched), and the report says so. It applies to Terminal runs as well.

### 4.3 Who owns the service while the app is running

**The helper alone.** `upgrade-prep` stops the old service with the installed (old) programs, the #646 wait confirms nothing answers, `binaries` and `shim` replace files by write-temporary-then-rename, and `service` starts the new one; the launch agent already names `~/.tadpole/bin/tadpoled`, so it needs no rewrite [read in code and [install-and-setup 6](install-and-setup.md#6-upgrade)]. The app must not touch the service during the run:

- it does not reconnect in a loop or show "connection lost" while the run is going (it waits for the `service` step's done event, then reconnects once);
- the **Start service** button (`ServiceManagementRegistrar`, which registers an agent from inside the bundle [read in code: `app/Sources/Client/ServiceManagementRegistrar.swift`]) is disabled during the run: starting the service from there in the middle would race setup, and an agent pointing into the bundle is exactly what the install design forbids;
- **Check now** is disabled during the run (a relaunch is held anyway by `RelaunchGate`).

### 4.4 How the app survives its own helper refresh

The refresh replaces files under `~/.tadpole`, never the app bundle. The app runs from `/Applications/Tadpole.app`, which setup only reads [read in code and docs: setup "never copies [the app], it only records where it is", [install guide 8](../install.md#8-update)]. With `--keep-app` nothing asks the app to quit. What the app loses for a moment is its service connection, which section 4.3 covers. What would end the app mid-run is a crash, a force quit or a logout; the logout is refused while a setup runs (the existing quit guard). A child started by `Process` is not killed when its parent ends on macOS [inferred; #524 lists it as [unverified]], so the run finishes or stops on its own, and the next launch reads the state with the dry run ([section 6](#6-failure-and-rollback)).

### 4.5 Timeouts and cancellation

- **No cancel once the run starts.** Killing setup between "service stopped" and "service started" is the worst moment to stop it. Before the press, Not Now changes nothing; after it, the steps are bounded by the engine itself: the stop wait is about 10 s (#646), the lock wait 2 s (40 tries of 50 ms, `crates/cli/src/setup/manifest.rs`) [read in code].
- **A soft timeout in the app, never a kill.** After 60 s without an event the page says it is still working; after 5 minutes it offers **Close and let it finish** (the run keeps going; the quit guard and the relaunch hold stay on until the child process has exited, tracked by its process id). The app never sends a signal to the helper.

## 5. Consent and trust

### 5.1 What the person agrees to

One press of **Finish Update**, after reading the offer of [section 3.3](#33-copy-drafts), agrees to exactly this: stop Tadpole's service for a moment, replace `tadpole`, `tadpoled` and the Git shim under `~/.tadpole` with the copies in this app's bundle, keep the old ones in `~/.tadpole/previous`, start the service again, and check the result. Nothing else: no shell file, no login item, no repository, no Git setting.

**Once per update**, decided by the owner ([decision 1](#12-decisions-owner-2026-12-11)). Each update brings new programs; asking each time matches "no automatic install in the alpha" (U9) and costs one click. "Once ever" would make the helper refresh an automatic install by another name. Counting Sparkle's **Install Update** click as this consent would ask before the person can see what the helper step does.

### 5.2 Checks before anything runs

In this order, all in the app, before the helper is started:

1. **The app bundle's signature.** Security framework static check of the bundle on disk (strict validation, nested code included) against a requirement: Apple-anchored Developer ID chain, the app's bundle id, and the **team id of the running app itself** (read from its own signing information). An ad hoc build has no team id and fails this check by design: it falls back to the Terminal guide. Nothing outside the bundle is run; no `codesign` process is started [proposed].
2. **Each helper's own signature.** `tadpole`, `tadpoled` and `tadpole-git-shim` are each signed with the Developer ID and the hardened runtime before the app is signed [read in code: `scripts/make-app-bundle.sh`, inside-out]. Each is checked against the same team id.
3. **The checksums, against the install record.** The app computes the SHA-256 of the three helpers (CryptoKit, no process) and keeps them. Then it reads `~/.tadpole/install.json`: (a) the installed copies must still be the ones the record lists (otherwise something other than setup changed them, and setup's own refusal applies; the app shows it); (b) the bundle's helpers must **differ** from the record, or there is nothing to finish. After the run, (c) the installed copies and the record must equal the checksums the app computed in this step. That closes the loop: what was checked is what was installed.

**What these checks prove, honestly:** they catch a damaged or partly copied bundle, a helper replaced after install by anything that cannot re-sign the whole app with the owner's Developer ID, and a developer build. They do **not** defend against software already running as the same user: it can write `~/.tadpole/bin` and `install.json` directly without Tadpole's help [inferred]. Authenticity of the bundle as a whole is established when it is installed (Sparkle's EdDSA signature, Developer ID, notarization, [updates.md section 6](updates.md#6-signing-the-update)); the run-time check confirms that is still the bundle on disk.

### 5.3 Why running a helper from the signed bundle is safe

- It is the **same program and the same engine** the person would run from Terminal today, with fewer powers (`--upgrade-only`).
- It comes from the bundle Sparkle verified before extraction (`SUVerifyUpdateBeforeExtraction`) and Apple notarized, and the app re-checks it right before use.
- It runs as the person, without root, without the network, and only after a click.
- The bundle is never the thing the service runs: the helper **copies** itself into `~/.tadpole/bin`, and launchd keeps pointing there, so a later Sparkle swap of the bundle cannot replace a running service program ([updates.md section 1](updates.md#1-the-plan-in-five-lines)).

### 5.4 What the app must never do

- Add, change or remove the **PATH line** or any shell file. The existing ask on the first-run screen (default No) is the only route ([install-and-setup 5.3](install-and-setup.md#53-the-path-line)). The finish run never passes `--add-path-line`, and `--upgrade-only` refuses it.
- Install or change **login agents**, **enrol** or touch any **repository**, **repin** Git, or pass any flag outside [section 4.2](#42-flags-what-exists-and-what-is-new)'s list.
- Run **anything outside its own bundle**, or the old `~/.tadpole/bin/tadpole`, or through a shell.
- Send a **signal** to the helper, or start or stop the **service** itself during the run.
- Run before the click, or run again by itself after a failure (Try Again is a click).
- Show the helper's raw output on screen (plain words only; the raw report is in Copy Report).

### 5.5 What changes on the trust page

[docs/trust.md section 3](../trust.md#3-what-does-it-do-on-my-mac) stays true with these edits, made in the app's implementation pull request, not here:

- "After a new app arrives, the app offers **Finish Updating**, which runs `tadpole setup` on your say-so, as today." becomes: the app runs its own bundled `tadpole setup --keep-app --upgrade-only` after you press Finish Update, after checking its own signature; it changes only the programs in `~/.tadpole` and keeps the old ones.
- "What it runs": `osascript` is no longer used by Finish updating (the Terminal route without `--keep-app`, `--rollback` and `uninstall` still use it).
- No new network use, no new write location, no new permission. The writes listed for `~/.tadpole/previous/` already cover the kept copy.

## 6. Failure and rollback

"Nothing changed" means the old programs, the old service and the person's data are as before. In every row plain `git` keeps working: the shim runs the real Git unchanged when it cannot do its job (tenet 2, fail open) [read in docs: [trust.md](../trust.md#3-what-does-it-do-on-my-mac)]; while the service is stopped, `git worktree add` makes an ordinary, unmanaged worktree [inferred].

| Failure | What happens | What the person sees |
|---|---|---|
| **Stop race (#627)** | With #646: setup waits up to about 10 s for the old service to let go of its socket, then refuses with nothing replaced. Without #646 the refusal comes at once. | "Refused, nothing changed" with the stop sentence; **Try Again**. #646 is merged (2026-12-11). |
| **Relaunch hang (#647)** | The update never reaches this page: Sparkle's quit is dropped while a sheet is open. | Prevented by the #647 quit fix ([PR #650](https://github.com/dills122/tadpole/pull/650), merged 2026-12-11; ships in alpha.3) and by not using a sheet on About ([section 3.2](#32-where-it-shows-and-the-sheet-problem)). |
| **Service will not stop** | After the wait something still answers: refused, nothing replaced. | Same as above; a second failure suggests restarting the Mac, then the offer comes back. |
| **New service will not start, or fails its check** | `upgrade-verify` fails: "STOPPED at step N"; the old version is kept in `previous/`. | "Stopped part way"; Try Again; or the manual rollback ([section 10](#10-what-stays-manual-and-why)). |
| **Disk full** | During `upgrade-prep`'s copy: nothing replaced; today the service stays stopped (proposed: start it again, [section 4.2](#42-flags-what-exists-and-what-is-new)). During `binaries`: an interrupted upgrade, finished by the next run (#494). | "Not enough free space"; Try Again after freeing space. |
| **Helper signature or checksum mismatch** | The app refuses before running anything. | "This copy of Tadpole cannot finish the update"; download again. |
| **Installed programs are not the recorded ones** | Setup's own refusal (#514): `previous/` is left alone. | Its sentence, in plain words; the manual route. |
| **Power loss or crash mid-upgrade** | Recovered by the engine: a rerun finishes an interrupted upgrade and keeps the complete old copy (#494); an interrupted rollback blocks a plain setup until `--rollback` finishes (#514) [measured: tests with a fake service; [unverified] on a real Mac]. | Next launch: the dry run says "interrupted", the offer reads "An earlier update did not finish. Finish it now." and runs the same flow. |
| **The app crashes or is force-quit mid-run** | The helper keeps running [inferred] and finishes or stops by itself, under the record lock. | Next launch: if the lock is still held, "Another Tadpole change is running"; then the dry run shows the real state. |
| **A second app instance** (two copies of Tadpole open) | Both may show the offer. The record lock (2 s wait, then "another Tadpole change is running") and the recheck of `install.json` let only one run apply [read in code: `lock_and_recheck`]. The other gets "already done" or the lock sentence. | Harmless; one of them says "already up to date". |
| **Two setups at once** (Terminal and app; #605) | The same lock: applies are serialized; a run whose plan was made from an older record stops before writing ("install.json changed after this plan was made") [read in code]. #605's other item (a stale snapshot between `--only` calls) does not arise: this design uses one process. | "Another Tadpole change is running"; Try Again. |
| **Downgrade** (an older app dragged in by hand) | The engine treats any checksum difference as an upgrade today [read in code: `is_upgrade`]; an older daemon may then refuse the newer registry (`SchemaTooNew`). Proposed: `--upgrade-only` refuses a downgrade, and the app does not offer it. | "This app is older than its programs"; the manual rollback route. |
| **A Sparkle update arrives during the run** | The relaunch is held (`RelaunchGate`) until the run ends and its result is closed [read in code]. | The existing line "An update is waiting…". |
| **A worktree is being created** | The freeze check refuses before anything changes [read in code]. | "A worktree is being created right now…"; Try Again. |
| **Doctor false alarm (#644)** | Doctor run from the Helpers copy compares the agent against the wrong folder. | Would read "Updated. One thing needs a look" after a clean run and print harmful advice. Fixed by #651 (merged 2026-12-11). |

**Getting back to a working state, without guessing:**

- **Finish the update** (the default): Try Again. The engine is idempotent and finishes a half-done run.
- **Go back one version of the programs:** `tadpole setup --rollback` restores `~/.tadpole/previous/<old>`; data is restored only when the old service says it is too new, after a copy is kept in `previous/<old>/state-at-rollback/` (#513) [read in docs: [install guide 8](../install.md#8-update)]. For the app itself, reinstall the previous DMG by hand ([updates.md section 9](updates.md#9-rollback)). Both are manual in this design.

## 7. Interplay with Sparkle's relaunch and the quit path of #647

1. The person presses Check now (Settings > Updates; it was in About until 2026-12-11), then **Install Update**, then **Install and Relaunch** in Sparkle's window.
2. Sparkle's installer asks the app to quit with a quit Apple Event. With the #647 fix, every quit goes through one path: ask `WorkGuard` first; if refused, say why in front; if allowed, end the attached sheets, then terminate; a refused quit Apple Event is answered with -128 ("User canceled"), which `tadpole setup` already reads [read in code: `app/Sources/App/Window/QuitRequest.swift`, merged in #650; [measured] in scratch builds per #650; unverified on a real Mac end to end]. Before that fix, an open About sheet dropped the quit and the installer waited for ever (#647). **alpha.3 ships this fix**, so the first update a fixed updater delivers is alpha.3 to alpha.4 ([decision 5](#12-decisions-owner-2026-12-11)).
3. Sparkle swaps the bundle and relaunches the new build (0.3 s with no sheet, [measured in #647]).
4. The new app does the dry-run look and opens the offer ([section 3.1](#31-step-by-step)).
5. During the run `WorkGuard.setupRunning` is true: the person's Quit is refused with the existing sentence, and a further `shouldPostponeRelaunchForUpdate` is held by `RelaunchGate` until the run ends **and** the result is closed [read in code].
6. The finish run never sends a quit (`--keep-app`). A Terminal `tadpole setup` without `--keep-app` still does; it goes through the same quit path and is refused while the in-app run is going.

What this design needs from the #647 work (#650, merged): the quit path must treat an in-app finish run exactly like any other setup run (refuse, hold), and the finish page must not be an attached sheet on top of another sheet. #650 refuses through `WorkGuard.answerQuit`, which already counts a running setup [read in code]; the app phase must set that flag for the finish run. Nothing else; it does not need its own quit handling.

## 8. The update rehearsal

The rehearsal harness is merged ([PR #652](https://github.com/dills122/tadpole/pull/652), 2026-12-11): `scripts/rehearse-update.sh`, documented in [docs/testing/update-rehearsal.md](../testing/update-rehearsal.md). It runs in a scratch `HOME` with a scratch socket and a Sparkle-signed local feed, never the owner's install, and today runs the Terminal route (the new `Helpers/tadpole setup`) through its failure scenarios. Its own report lists what it skips: real launchd and the GUI (Sparkle's updater window, `WorkGuard`, the relaunch) [read in docs]. (When this page was first written the harness had no commits.) **Release gate for the in-app finish (decision 5):** the harness passes against the new code (phase 1 and 2) with the additions below, **and** a GUI run on the owner's real Mac (item 8). For this design it must add or check:

1. **The exact command line.** It runs the helper with the argument list the app will use, copied from one shared constant (a golden list), so the app and the rehearsal cannot drift.
2. **Order of events.** `--events` lines arrive in step order, each started before done, and the last stdout document agrees with them.
3. **The end state.** Installed programs and the record equal the new bundle's helpers by SHA-256; `previous/<old>` holds the complete old set; a second run reports every step already done and changes nothing.
4. **Nothing else was written.** A before and after listing of the scratch `HOME` differs only under `~/.tadpole` and the service state folder: no shell file, no `LaunchAgents` change, no repository change.
5. **No quit was sent.** The service seam records no `quit_app` call.
6. **Git through the shim works during the run.** A loop of `git status` and one `git worktree add` in a scratch repository during the stop all exit 0 (the worktree is plain Git's).
7. **Failure injections**, each ending in the documented state: a service that answers for 3 s after the stop (#627 class: passes with #646, refuses with nothing replaced if the answer outlasts the wait); no room for `previous/` (the old service is started again, if [section 4.2](#42-flags-what-exists-and-what-is-new)'s change is built); a process killed between the two program copies, then a rerun (#494); a held record lock (the lock sentence); an older bundle (refused as a downgrade); a damaged helper (the app-side check, with a fake verifier).
8. **The real-Mac GUI run, once, by the owner** (launchd and Sparkle's window cannot be rehearsed in a scratch `HOME`), from an installed **alpha.3** to the **alpha.4** candidate, because alpha.3 is the first build with the fixed quit path (decision 5): Check now, Install and Relaunch with the About sheet open (no hang), the offer opens in front, Finish Update, time to Done [unverified until then], VoiceOver reads each step, the popover and About lines clear.

## 9. Test plan

**CLI** (crate `tadpole-cli`, fake services, scratch `HOME`; mutation-minded: each guard has a test that fails when the guard is removed):

- `--upgrade-only` refuses, with nothing changed: a fresh install, `same_version`, a downgrade, every incompatible flag; it never acts on `path-line`, login agents or `enrol` even when they would act without it.
- `--upgrade-only` runs the five steps and the doctor epilogue, and finishes an interrupted upgrade.
- `--events`: one line per state change, valid JSON each, no path or repository name in any line; stdout unchanged with and without the flag.
- The dry-run `update` object: `pending`, `direction` for upgrade, downgrade and same version, `interrupted`.
- The old service is started again after a failure in `upgrade-prep` that comes after the stop and before any replacement; not started again after a replacement.
- Existing upgrade, rollback and `--keep-app` tests unchanged and passing.

**App** (`swift test`, fakes only; no test runs the real helper or reads the real home, as `SetupModel.live` already requires):

- A finish model with a fake runner, a fake bundle verifier and a fake clock: states offer, checking, running, done, refused, stopped; the copy of each.
- With a failing verifier the runner is **never called** (asserted).
- The program URL is the bundle's helper, never `~/.tadpole/bin`, and the arguments equal the golden list.
- `WorkGuard.isBusy` is true for the whole run and `outcomeOnScreen` until the result is closed; Check now and Start service are disabled during the run.
- The offer opens by itself once per build and never runs anything by itself.
- Accessibility: every row and button has a label; an announcement is posted per step change (fake announcer).
- The after-check: a mismatch between the computed and installed checksums reads as a failure, not as Done.

**Docs:** `scripts/test-docs-links.sh` on every changed page.

**Real Mac:** the owner's run of [section 8](#8-the-update-rehearsal), item 8.

## 10. What stays manual, and why

| Stays manual | Why |
|---|---|
| **Rollback** (`tadpole setup --rollback`) | Rare, and it ends in a mixed state the app cannot explain well: a new app with old helpers would offer Finish updating again at once. It also asks the app to quit, by design. The "Stopped part way" result shows the line with a Copy button ([decision 3](#12-decisions-owner-2026-12-11)). |
| **Going back to an older app** | Sparkle offers no downgrade [unverified, updates.md section 9]; the previous DMG is reinstalled by hand, then the rollback above. |
| **The PATH line, login agents, repositories, repinning Git** | First-run questions with their own consent; the finish run must not ask or act on them (section 5.4). They stay in the Set Up sheet and the CLI. |
| **Developer builds** (ad hoc signed) | No release signature to check, so the app keeps today's Terminal guide for them. |
| **A failure that Try Again does not fix** | Copy Report and the install guide; the Terminal line stays available behind a "Do it in Terminal instead" disclosure for the release that ships the in-app finish (alpha.4), then goes ([decision 4](#12-decisions-owner-2026-12-11)). |
| **Uninstall** | Unchanged: `tadpole uninstall`. |

## 11. Effort, phases, releases and risks

Estimates are agent-days [inferred]. **Two sequential tasks, one pull request each** ([decision 6](#12-decisions-owner-2026-12-11)); both are **HIGH RISK** (install and upgrade path).

**Releases ([decision 5](#12-decisions-owner-2026-12-11)):** **alpha.3 is a fix-only release.** It carries the prerequisite fixes (#646, #650, #651) and keeps Finish updating as the Terminal step, which those fixes make reliable [read in code; unverified on a real Mac until alpha.3 is installed]. Nothing in [docs/trust.md](../trust.md#3-what-does-it-do-on-my-mac) changes for alpha.3 because of this design. **The in-app finish ships in alpha.4.** Reason (the owner's): the quit fix of #650 only helps when updating **from** a build that has it, so alpha.3 to alpha.4 is the first update delivered by a fixed updater, and therefore the first real end-to-end test of Sparkle's relaunch followed by the in-app finish.

| Phase | Delivers | Release | Effort |
|---|---|---|---|
| **0. Prerequisites. Done 2026-12-11.** | #646 (#627 stop wait), #650 (#647 quit path), #651 (#644 doctor from Helpers), #652 (the rehearsal harness). All merged. (When this page was first written they were in flight.) | alpha.3, fix-only | done |
| **1. CLI (task 1)** | `--upgrade-only`, `--events`, the dry-run `update` object with direction, starting the old service again after an early failure; tests; `tadpole setup --help` and [install guide 8](../install.md#8-update). Usable from Terminal on its own. | alpha.4 | about **1.5 to 2** |
| **2. App (task 2, after task 1 is merged)** | The finish page and model, the bundle verifier and checksum after-check, the once-per-build offer, the event-reading runner, `WorkGuard` wiring, Check now and Start service disabled during the run, VoiceOver, strings; the Terminal guide kept behind a "Do it in Terminal instead" disclosure (and as the only route for ad hoc builds); the trust page edits of [section 5.5](#55-what-changes-on-the-trust-page). | alpha.4 | about **2 to 3** |
| **3. Release gate for alpha.4** | The rehearsal harness passes against the code of phases 1 and 2, with the additions of [section 8](#8-the-update-rehearsal); then a GUI run on the owner's real Mac: alpha.3 to the alpha.4 candidate through Check now, Install and Relaunch, the offer, Finish Update, Done (item 8). | alpha.4 | about **0.5 to 1**, plus about 20 minutes of the owner |

Total about **4 to 6 agent-days**, against the 1.5 to 2 of the slice 2 row in [updates.md](updates.md#10-build-plan-estimates-and-open-questions); the difference is the bundle check, the scoped flag, the progress events and the failure copy, which that row did not include [inferred].

**Risks**

1. **A prerequisite fix regresses.** #646, #650 and #651 are merged and unit- or scratch-tested; none has been seen on a real Mac in a real update yet [unverified]. Mitigation: alpha.3 is fix-only, so they meet real Macs before anything is built on them; the alpha.4 gate repeats the GUI run.
2. **A real-Mac difference the fakes hide** (launchd timing, `Process` children after a crash, Security framework results on a notarized bundle). The harness skips real launchd and the GUI by its own account [read in docs]. Mitigation: the owner's GUI run is part of the gate; until then every such line stays [unverified].
3. **Old app, new service, for a moment**, or the reverse after a failure. The protocol check in doctor exists; the app saying so in words when the service is older is a known follow-up (updates.md section 3) [read in docs].
4. **The version-string compare in `SetupNeed`** misses rc-to-final updates [inferred]; the dry-run `update` object replaces it as the signal.
5. **A run that outlives the app** cannot report to anyone; the next launch reads the state. Low impact, because the engine is idempotent and locked.
6. **Scope creep into a supervisor.** The superseded own-updater plan ([updates-own-updater.md](updates-own-updater.md)) built a swap supervisor; this design deliberately adds none.

## 12. Decisions (owner, 2026-12-11)

The owner answered the six questions of the first version of this page on **2026-12-11**, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. Recorded in the [brief](../brief.md#2026-12-11-owner-decision-a-no-terminal-finish-updating-design-first). Each question is kept as asked, with its options; the answer follows.

1. **When does the person agree?** Options: (a) once per update, one press of Finish Update after each update; (b) once ever, an "always finish updates for me" switch; (c) Sparkle's Install Update click also counts. **Decided 2026-12-11: (a), once per update** (as recommended).
2. **Should the offer open by itself after an update?** Options: (a) yes, once per new build, the main window comes to the front with the offer, running nothing; (b) no, only the banner, the popover line and About. **Decided 2026-12-11: (a), it opens by itself once per new build** (as recommended).
3. **Undo in the app?** Options: (a) no in the alpha; after a failed run that Try Again did not fix, show the `--rollback` line with a Copy button; (b) a "Go back to version {old}" button now. **Decided 2026-12-11: (a), no in-app undo in the alpha; a Copy button for the rollback line** (as recommended).
4. **Keep the Terminal line visible for one release?** Options: (a) keep it behind a "Do it in Terminal instead" disclosure for the release that ships this, then remove it; (b) remove it now. **Decided 2026-12-11: (a), keep it behind the disclosure for one release** (as recommended). That release is alpha.4 (decision 5).
5. **Release gate.** Recommended: ship the in-app finish once #646, the #647 fix and #644 were merged and the owner's real-Mac run passed, targeting alpha.3. **Decided 2026-12-11: (b), differs from the recommendation.** alpha.3 is a **fix-only** release: Finish updating stays the Terminal step in alpha.3, which the fixes now make reliable. **The in-app finish ships in alpha.4**, because alpha.3's quit fix first helps when updating **from** alpha.3, so alpha.4 is the first update delivered by a fixed updater and the real end-to-end test. Gate: the update rehearsal harness passes against the new code, and a GUI run on the owner's real Mac ([section 11](#11-effort-phases-releases-and-risks)). **Superseded:** the recommendation "target alpha.3".
6. **Two tasks or one?** Options: (a) two sequential tasks, each one pull request, CLI flags first, then the app; (b) one task, one larger pull request. **Decided 2026-12-11: (a), two sequential tasks** (as recommended).

**Still open:** none of the six. The copy drafts of [section 3.3](#33-copy-drafts) are drafts for the owner's review when the app task starts.

**Superseded 2026-12-17:** decisions 1, 2 and 3 above, by the owner's decisions on [#909](https://github.com/dills122/tadpole/issues/909) ([brief entry](../brief.md#2026-12-17-owner-decisions-zero-touch-update-finish-and-the-update-footer-909-s137)): installing an update counts as consent and the app finishes by itself (1); the offer no longer opens by itself, the sidebar footer shows progress (2); a one-click "Go back to {old}" on the failure state, with a hold so the next launch does not undo it (3). Decision 4 stands for alpha.5 (the Terminal line, now with `--keep-app`). Decision 6 is kept in spirit: three pull requests, command line first.

## 13. The command-line contract for the automatic finish (2026-12-17)

Pull request 1 of 3 for alpha.5 ([#909](https://github.com/dills122/tadpole/issues/909)). The app (pull request 3) is built against exactly this. Every key below is **additive**: existing keys (`outcome`, `changed`, `steps`, `doctor`, `what_now`) keep their meaning, and a reader ignores keys and event types it does not know. All JSON is printed on stdout with the global `--json`; progress events go to stderr. Paths and repository names never appear in `update`, `finish` or any event.

### 13.1 The `update` object

Every `tadpole --json setup` run that goes through the steps (with or without `--dry-run`; not `--rollback` or `--retire-rollback`) has a top-level `update`, worked out **read-only before any step runs**:

```json
"update": {
  "pending": true,
  "from": "0.1.0-alpha.4",
  "to": "0.1.0-alpha.5",
  "direction": "upgrade",
  "interrupted": false,
  "held": false
}
```

| Key | Type | Meaning |
|---|---|---|
| `pending` | bool | The programs this helper would place differ (SHA-256 of `tadpole` or `tadpoled`) from the installed ones that setup recorded in `install.json`, or an earlier upgrade was interrupted, or a program `install.json` records (`bin/tadpole`, `bin/tadpoled`, `shimbin/git`) is missing, not executable or changed. `false` when there is no install record, or the installed programs were not placed by setup. |
| `from` | string or null | The version in `install.json`; `null` without a record. |
| `to` | string | This helper's own version. |
| `direction` | `"upgrade"`, `"downgrade"`, `"same_version"` or null | `null` when not pending. Order: the numbers, then the pre-release by SemVer, and a trailing `-rc<N>` sorts **before** the same version without it (the rule `SetupNeed.swift` uses since #875). `same_version` means the bytes differ but the version text is the same (a development build). |
| `interrupted` | bool | An earlier upgrade stopped before its check; a run finishes it and keeps the complete old copy (#494). |
| `held` | bool | The person went back from version `to` with `--rollback` and has not chosen to update again ([13.5](#135-the-hold-after-a-rollback)). |

The app's launch policy (decision 1 of [#909](https://github.com/dills122/tadpole/issues/909)) reads only this object to decide whether to start the finish: it starts when `pending` is true, `direction` is `upgrade` (or `interrupted` is true) and `held` is false.

### 13.2 `tadpole setup --upgrade-only`

What the app runs (one shared constant in the app and the rehearsal harness):

```text
<bundle>/Contents/Helpers/tadpole --json setup --yes --keep-app --upgrade-only --events --app <bundle>
```

plus `--release-hold` after the person presses **Update now** on a held install, and `--git <path>` after the person picks a Git on the `pinned_git_missing` page (decision 6).

- **Steps run:** `preflight`, `manifest`, `upgrade-prep`, `binaries`, `shim`, `service-login` (only reloads a login agent the person chose before; it never asks for or adds one, even in a terminal without `--yes`), `service`, `upgrade-verify`, then the doctor report as after any full run. **Never** `path-line`, `enrol`, `selftest`, `app`, `app-login`: no shell file, login item, repository or app record is touched.
- **Allowed with it:** `--yes`, `--keep-app`, `--app`, `--events`, `--release-hold`, `--git`, and the global `--json`. **Usage error (exit 2), nothing read or changed,** with any of `--dry-run`, `--rollback`, `--restore-state`, `--retire-rollback`, `--add-path-line`, `--shell`, `--login-service`, `--login-app`, `--no-service`, `--repo`, `--self-test`, `--only`, `--from`. `--release-hold` without `--upgrade-only` is a usage error.
- **Gates, in this order, before anything is changed.** The first that applies ends the run with `finish.result = "refused_needs_decision"` (or `up_to_date`) and exit 4 (exit 0 for `up_to_date`). No event is printed.

| # | Gate | `needs_attention_kind` / result |
|---|---|---|
| 1 | No `install.json` | `not_set_up` |
| 2 | More than one kept version, or a rollback that did not finish (#514) | `kept_version_blocks` |
| 3 | Not interrupted, and a program `install.json` records (`bin/tadpole`, `bin/tadpoled`, `shimbin/git`) is missing, not an executable file, or not the file it records | `changed_outside_tadpole` |
| 4 | Not pending and not interrupted | result `up_to_date` (exit 0) |
| 5 | `held` and no `--release-hold` | `held_after_rollback` |
| 6 | `direction` is `downgrade` | `downgrade` |
| 7 | `git-shim.conf` pins a Git that is no longer an executable file, and no `--git` | `pinned_git_missing` |

  With `--release-hold`, once the gates pass, the hold is removed before anything else is written (the person's choice is recorded even if the run then fails).

### 13.3 The `finish` object

Only with `--upgrade-only`, next to the usual keys:

```json
"finish": {
  "result": "done",
  "needs_attention_kind": null,
  "retry_reason": null,
  "service_restarted": false,
  "reason": null,
  "from": "0.1.0-alpha.4",
  "to": "0.1.0-alpha.5"
}
```

| `result` | What is true afterwards | Footer state (S0 to S12, #909) |
|---|---|---|
| `done` | Every step done or already done; `upgrade-verify` passed; `install.json` is at `to`; the hold, if any, is gone. Doctor findings stay in `doctor`, as today. | S9 after the app's own checksum after-check |
| `up_to_date` | Nothing was pending (another run finished it). Nothing changed. | S1, or S9 if this launch saw it pending |
| `refused_retryable` | Nothing was changed; the old service still runs (or was never stopped). `retry_reason` says why. | S8, retried by the app |
| `refused_needs_decision` | Nothing was changed. `needs_attention_kind` says which page to show. | S10 |
| `failed_before_replace` | The old service was stopped, then the run failed before any program was replaced. Setup tried to start the old service again: `service_restarted` says whether it answers. | S11 if `service_restarted`, else S12 |
| `failed_after_replace` | A program was replaced, or a later step failed. Running the same command again finishes the run (#494). | the app retries once, then S12 |

- `needs_attention_kind`: `not_set_up`, `kept_version_blocks`, `changed_outside_tadpole`, `held_after_rollback`, `downgrade`, `pinned_git_missing`, or `other` (a step refused for any other reason, for example preflight); `null` unless `result` is `refused_needs_decision`. The app adds its own two kinds, `bundle_check_failed` and `repeated_failure`, which the command line never reports.
- `retry_reason`: `worktree_being_created` (the freeze check), `another_setup_running` (the record lock, or `install.json` changed after the plan), `service_did_not_stop` (the stop or the wait for it failed), and `app_did_not_quit` (only without `--keep-app`: the app refused the quit request); `null` unless `result` is `refused_retryable`.
- `service_restarted`: `true` only for `failed_before_replace` when the old service answers again.
- `reason`: the plain sentences (what happened, then how to fix it) for Details and Copy Report; `null` for `done` and `up_to_date`.
- **Exit codes** are those of any setup run (0, 1 failure, 4 refused) and are not a second signal: the app reads `finish.result`.

### 13.4 Progress events (`--events`)

JSON Lines on **stderr**, one object per line, written and flushed as each happens. Stdout is unchanged. `--events` goes with any `setup` run that applies steps (not `--dry-run`, `--rollback` or `--retire-rollback`).

```text
{"event":"plan","of":6,"ids":["manifest","upgrade-prep","binaries","shim","service","upgrade-verify"]}
{"event":"step","n":1,"of":6,"id":"manifest","state":"started"}
{"event":"step","n":1,"of":6,"id":"manifest","state":"done"}
{"event":"step","n":2,"of":6,"id":"upgrade-prep","state":"started"}
{"event":"waiting","id":"upgrade-prep","for":"service_stop"}
{"event":"step","n":2,"of":6,"id":"upgrade-prep","state":"done"}
...
```

- `plan` comes once, when applying starts (after the look, the gates and the lock): `of` is the number of steps that will run, `ids` their ids in order. A run that refuses or finds nothing to do prints no events.
- `step` `state` is `started`, then one of `done`, `failed` or `skipped`. `n` counts from 1 among the steps that run (the footer's "n of m"), not the step's place in the full list.
- `waiting` (`for: "service_stop"`) comes once while setup waits for the old service to let go of its socket (up to about 10 s, #646).

### 13.5 The hold after a rollback

A successful `tadpole setup --rollback` (from Terminal or from the app) writes `~/.tadpole/update-hold.json`:

```json
{ "schema": 1, "rolled_back_from": "0.1.0-alpha.5", "rolled_back_to": "0.1.0-alpha.4", "at": "2026-12-17T10:00:00Z" }
```

- The hold is removed **before** `upgrade-verify` moves `install.json` forward and marks the kept record verified, so a failure to remove it leaves an unverified upgrade that the same command finishes later.
- `rolled_back_from` is the version the upgrade was going to, read from the kept record (`previous/<old>/before.json`, `to_version`): after a finish that failed after replacing, `install.json` still names the old version.
- `update.held` is `true` when the file is there and `rolled_back_from` equals this helper's version. A **newer** helper is not held: installing another update is a new choice.
- **Cleared** by a successful `upgrade-verify` (any setup run that finishes an upgrade), and by `--upgrade-only --release-hold` once its gates pass. `tadpole uninstall` removes it. Older versions never read it.
- The rollback's JSON gains `"held": true` when the file was written.

### 13.6 Going back from the app ("Go back to {old}")

```text
<bundle>/Contents/Helpers/tadpole --json setup --rollback --keep-app --yes
```

`--keep-app` now also applies to `--rollback`: the app is not asked to quit (it guards its own work). Everything else about the rollback is unchanged: the same refusals, the kept state copy, and the outcomes `rolled_back`, `refused`, `declined`, `stopped`, `failed`. After `rolled_back` the hold of 13.5 is in place, so the next launch shows S10 `held_after_rollback` instead of upgrading again.

**Not to 0.1.0-alpha.1, alpha.2 or alpha.3 (2026-12-30, [S147](../sources.md)).** `--rollback` refuses these and says how to install that version again. After an update from one of them, the `fix` of any failed step, and so `finish.reason`, ends with the same steps until the update has passed its check. S12 shows **Open install guide** in place of **Go back to {old}**.

### 13.7 The old service is started again after an early failure

This also applies to Terminal runs. When `upgrade-prep` has stopped the old service and then fails before any program is replaced (it cannot create or fill `~/.tadpole/previous`), it starts the old service again from the untouched old programs. The step's detail ends with "The old service was started again." or "The old service could not be started again: {why}." `finish` reports `failed_before_replace` with `service_restarted`.

### 13.8 The Terminal line

The guide behind **Details** (alpha.5 only, decision 5 of #909) and the only route for ad hoc builds: `'<app>/Contents/Helpers/tadpole' setup --keep-app`. It no longer asks the app to quit, so there is nothing to reopen.

Related: [update plan](updates.md) · [install and setup](install-and-setup.md) · [launcher setup](launcher-setup.md) (section 10: an update never rewires) · [release guide](../release.md#the-update-key-made-once-kept-offline-loaded-once) · [trust page](../trust.md) · [install guide](../install.md#8-update) · [brief](../brief.md)

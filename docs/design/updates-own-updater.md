> **SUPERSEDED 2026-12-09 (kept for its reasoning and measurements; do not build from it).** The owner decided on 2026-12-09 to use **Sparkle 2 for the app bundle only**, plus the existing **Finish updating** step for the helpers, and to **skip the Homebrew tap** ([brief, 2026-12-09 design decisions](../brief.md#2026-12-09-design-decisions)). The current plan is [updates.md](updates.md). In this file these are superseded: (1) **slices 2 and 3** (the journaled swap supervisor, state snapshot, self-quit and progress UI, `--from`, `--resume`, `--auto`, `--status`, `update.json`, `quiesce`); (2) **U-10**, the own-updater decision ("our own updater, not Sparkle"), which is reversed; (3) **U-1 and U-3** (GitHub Releases feed; network code through curl), because Sparkle now makes the network request and reads an appcast; (4) **U-4** ("verify before execute", section 4), in part: Sparkle's EdDSA check plus Apple's Developer ID signature and notarization take over the check of the downloaded app, and the DMG-level checks of section 4 are no longer built; (5) **the Homebrew tap idea** from the spike. **U-2 (opt-in, off by default) is kept.** Still valid and carried into the new plan: opt-in and off by default, no automatic install in the alpha, the `~/.tadpole/bin` helper copies, and the "compare to Git, not to the daemon's cache" lesson in section 6.2. Note on numbering: this file has two schemes. The "Proposal U-n" rows of section 1 (U-1 to U-10) are used in this banner. The numbered owner questions of section 13 (1 to 14) are what the owner's answers call U1 to U14, and question 4 asks about row U-10; the brief's table uses these question numbers. The text below is unchanged from the 2026-12-09 proposal.

# In-app updates: how Tadpole finds, checks, installs and, if needed, undoes a new version

2026-12-09 · worker session treepool-239 · request: the orchestrator's task "design and document the in-app UPDATE process so it can be built into Tadpole" (relayed in a brief kept outside Git; no source id assigned) · **Status: design proposal for the owner's decision. Nothing here is decided until a dated line in the [brief](../brief.md) says so.** Every "Proposal U-n" below is a recommendation the owner can accept, change or drop. No product code, workflow, script or release file is changed by this document.

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** a run or test with the evidence named; **[inferred]** read from code or docs, not run; **[unverified]** not checked. A platform fact read on a web page carries **[verified: page]** and the date, 2026-12-09. Facts about the live alpha swap come from worker 232's final report and the restage plan of worker 215, both kept outside Git, plus the script `adopt-alpha-live.sh` (off the main branch since 2026-12-30, [where it is](../archived/harnesses-and-demo-2026-12-30.md)); I did not run any of it.

## 1. Summary

**What is decided today, and what this document would change.** The owner approved *manual updates only* on 2026-12-08 ([install decision 5](install-and-setup.md#11-owner-decisions)): the app makes no network call, and About has a button that opens the Releases page. Tenet 10 ([core tenets](../standards/core-tenets.md)) says an update check is allowed only if it is opt-in, described first, and an owner decision. So **everything that touches the network below is a proposal that needs the owner's yes**, and the first slice is built so that the owner can say yes to the *verification* half without saying yes to any *network* half.

**Proposals in one table**

| # | Proposal | Short reason |
|---|---|---|
| U-1 | The feed is the **GitHub Releases list endpoint** (one `GET`, no new server). A small `update.json` release asset is added in slice 3 only if we need fields the API does not give. **No separate update-signing key.** | Zero new infrastructure; the payload is authenticated by Apple's Developer ID signature, not by the feed ([section 3](#3-source-and-feed)). |
| U-2 | Two channels, `alpha` (default while every release is a pre-release) and `stable` (later). Checks are **off by default**; a check is one request; nothing about the user is sent. | Tenet 10. |
| U-3 | The network code lives in **one place: the `tadpole update` command**, which runs `/usr/bin/curl`. The daemon, the Git shim and the app's Swift sources stay free of network code. | Keeps the "no network" audit (`scripts/audit-no-network.sh`) meaningful: one named exception. |
| U-4 | **Verify before execute**: checksum, then Developer ID requirement pinned to team `3DDR84M4JS` on the image and on the app, Gatekeeper and notarization assessment, a version that is strictly newer, all **before** anything from the download is mounted for use, copied into place or run. | [Section 4](#4-verification-before-anything-is-replaced). |
| U-5 | The swap is a **journaled, supervised sequence** driven by the *installed* (old) `tadpole`, in the order the cut-over and the alpha swap proved, with a **safe point** first and an **automatic rollback** on any hard health failure. | [Sections 5 and 6](#5-the-swap). |
| U-6 | One previous version (programs, app, launch agents, a state snapshot) is kept **until the next successful update replaces it**, never deleted by a timer. | Owner decision 6 already says one previous version; "never delete on doubt" (tenet 3). |
| U-7 | The app shows a quiet "update available" line and a sheet in plain words. Never forced, never a modal, never automatic in slices 1 and 2. | [Section 7](#7-what-the-owner-sees). |
| U-8 | `tadpole update` with `--check`, `--verify <image>`, `--from <image>`, `--rollback`, `--status`. `tadpole setup --rollback` stays as an alias. Doctor reads the local record only and never touches the network. | [Section 8](#8-the-command-line-and-doctor). |
| U-9 | Build it in three slices, each one task and one PR: **1 know and verify** (about 4 agent-days), **2 guided install** (about 7), **3 hands-off** (about 4). | [Section 10](#10-slices-effort-and-what-reuses-the-alpha-swap-script). |
| U-10 | **Do our own updater, not Sparkle**, for now; revisit if the app-bundle swap proves painful. | [Section 11](#11-sparkle-evaluated-honestly). |

**Two things the owner should see first**

1. **The alpha swap's first attempt rolled itself back for a reason that was not a fault** [measured, per worker 232's report]. The strict "worktrees equal the baseline" check failed because the new daemon dropped `/private/tmp/audit-main`, a *stale record*: the folder was gone from disk and absent from `git worktree list`. A daemon restart prunes such records, and the old build did the same after the rollback (19 to 18 records). The rollback itself worked, byte for byte. The design lesson is in [section 6.2](#62-what-counts-as-failed-and-what-does-not): compare against **Git, the oracle** (tenet 1), and treat a record Git no longer has as an expected tidy-up, not a failure.
2. **The daemon cannot be told to finish what it is doing and then stop.** `service stop` sends a signal and waits [inferred: `crates/cli/src/service.rs`, a `kill` of the recorded process]; `crates/daemon/src` has no signal handler or drain [inferred: a search found none]. Safety comes from the journal (an interrupted removal reads as "unfinished", tenet 3), not from a graceful stop. Slice 2 therefore defines the safe point from signals that already exist; a real drain is slice 3 and needs a change request because the daemon's protocol file is frozen ([section 5.2](#52-the-safe-point)).

## 2. What exists today (the ground this is built on)

| Piece | What it is today | Used by this design as |
|---|---|---|
| Release pipeline | [`.github/workflows/release.yml`](../../.github/workflows/release.yml) (tag `v*` to a **draft pre-release**), or [`scripts/release-local.sh`](../../scripts/release-local.sh) on the owner's Mac. Assets: `Tadpole-<version>.dmg`, `SHA256SUMS`, a CycloneDX SBOM (`tadpole-<version>.sbom.cdx.json`), optionally a GitHub build attestation ([release guide](../release.md)). Tags are `v0.1.0-alpha.N`, always a pre-release ([brief](../brief.md#2026-12-08-owner-decisions-on-the-install-and-setup-design-section-11)). | The feed and the payload. Unchanged by this design. |
| Check of a finished image | [`scripts/verify-release.sh`](../../scripts/verify-release.sh): checksum, read-only mount, layout, version text, `codesign --verify --strict` on every Mach-O, Developer ID Authority, hardened runtime, `spctl --assess`, `stapler validate`; runs the programs **only after** all of that passed. [`scripts/make-dmg.sh`](../../scripts/make-dmg.sh) and [`scripts/notarize.sh`](../../scripts/notarize.sh) make the image and the ticket. | The model for [section 4](#4-verification-before-anything-is-replaced). It is a developer script (bash, run from a checkout); a product needs the same checks in the `tadpole` binary. |
| Upgrade engine | `tadpole setup` detects "programs differ" and runs the cut-over order: freeze checks, record BEFORE, stop, keep one previous version in `~/.tadpole/previous/`, replace, start, verify; `tadpole setup --rollback` ([`crates/cli/src/setup/upgrade.rs`](../../crates/cli/src/setup/upgrade.rs), [install design section 6](install-and-setup.md#6-upgrade)). Rehearsed on a throwaway home: 30 PASS [measured, restage plan]. | The inside of slice 2. It has gaps ([section 10.2](#102-reuse-map-adopt-alpha-livesh-and-the-existing-upgrade-engine)). |
| The live alpha swap | [`adopt-alpha-live.sh`](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/scripts/adopt-alpha-live.sh): `baseline`, `backup`, `rollback [--dry-run]`, `run`, `verify`. Stops tray and both launch agents, backs up programs, shim, tray app, both plists, the whole state folder and each enrolled repository's `.git/tadpole`, checksums the backup, runs the alpha's own `setup`, verifies, and **rolls back by itself** on any failed check. Worker 232 ran it on the owner's Mac on 2026-12-09: attempt 1 rolled back by itself; attempt 2 passed [measured, per worker 232]. | The reference implementation and test oracle for slice 2. Not shipped, not reused as a script. |
| State and schema | The daemon alone migrates its registry, once, in transactions, `PRAGMA user_version`; each migration has an `up` and a `down`; a database written by a newer build is refused with `SchemaTooNew`, never downgraded [inferred: `crates/daemon/src/registry/schema.rs`, `registry/mod.rs`]. Current schema is 2 [measured: restage plan]. `installed_at` and `epochs.json` are kept across swaps [measured: attempt 2]. | [Section 5.4](#54-state-and-version-compatibility). |
| Crash safety | Creation and removal are journaled before they act; an `Intent` with no closing line is "unfinished" and shows in `tadpole doctor` ([`crates/daemon/src/removal_journal.rs`](../../crates/daemon/src/removal_journal.rs)). The shim **fails open**: with the daemon down, `git` is plain Git [measured: cut-over and restage rehearsal; tenet 2]. | The reason an interrupted swap does not endanger the user's work. |
| About screen | Says "Tadpole never checks for updates by itself and sends nothing anywhere"; **Check for Updates…** opens the Releases page; **Finish Updating…** appears when the app is newer than the programs it set up ([`app/Sources/Settings/AboutStrings.swift`](../../app/Sources/Settings/AboutStrings.swift)). | The surface the new UI extends. Those two sentences change only if the owner accepts U-2. |
| Network audit | Tenet 10's example: the app sources hold no network client; [trust design 5.1](trust-and-provenance.md#51-no-network-calls-no-telemetry) lists the checks. | Why U-3 puts network code in exactly one place. |

## 3. Source and feed

### 3.1 Options compared

| | A. GitHub Releases API | B. `update.json` asset on each release | C. Signed manifest (own key) at a fixed URL | D. Sparkle appcast |
|---|---|---|---|---|
| New infrastructure | none | none (one more file the release script writes) | a key to guard, a place to host | a key, an appcast, a framework ([section 11](#11-sparkle-evaluated-honestly)) |
| What the client reads | the JSON list of releases | one small JSON file | one signed JSON file | XML |
| Pre-releases | in the **list** endpoint; **not** in "latest" | same | any | any, with channels |
| Plain-words release notes | the release body (written for GitHub readers) | a short field the owner writes for this purpose | same | same |
| Extra facts (minimum version to upgrade from, registry schema, helper hashes) | no | **yes** | yes | partly |
| Protects against | nothing by itself | nothing by itself (covered by the release's checksums and attestation) | a tampered feed | a tampered feed |
| Cost | lowest | low | owner key custody | highest |

**Proposal U-1.** Slice 1 uses **A**. Slice 3 adds **B** if the owner wants plain-words notes and the "minimum version" and "registry schema" facts as data. **C is not proposed.** Reason, stated plainly: the feed only *suggests* a version. The thing that authenticates what we install is the Apple signature on the downloaded image and app, checked against team `3DDR84M4JS` inside our own program ([section 4](#4-verification-before-anything-is-replaced)). A second key would guard the suggestion and add a secret to lose or leak. The rule that makes this safe: **no value from the feed is trusted for a safety decision; each is re-derived from the verified download** (the version from the app's own `Info.plist`, the helper hashes from the helpers themselves). What a hostile or broken feed *can* still do: hide a new release (the user stays on an old version), or point at an old validly-signed release (refused by the downgrade rule, [4.2](#42-refusals)). It cannot make us install code the owner's certificate did not sign. If the feed ever moves off GitHub, revisit C.

**Two facts that shape A** [verified: GitHub REST docs, 2026-12-09]:
- "Get the latest release" returns "the most recent non-prerelease, non-draft release". Every alpha is a pre-release, so **`/releases/latest` can never find an alpha**. The client must use `GET /repos/dills122/tadpole/releases` and pick the highest version for its channel itself.
- Unauthenticated requests are limited to **60 per hour per originating IP**; rate-limited replies are 403 or 429 with `x-ratelimit-remaining: 0` and a reset time in `x-ratelimit-reset`. A conditional request that returns 304 does not count against the limit "if ... correctly authorized"; whether that also holds for **unauthenticated** requests is [unverified]. We do not rely on it: one check a day is far under 60 an hour, and a limited reply is a calm "try again later" ([section 9](#9-failure-matrix)).

### 3.2 Channels

- **`alpha`** (the default while every release is `v0.1.0-alpha.N`): the highest version, pre-releases included.
- **`stable`** (when the first non-pre-release exists): the highest version that is not a pre-release.
- The user picks it in About ("Which releases do you want to hear about?") or `tadpole update --channel`; stored locally. A user on `stable` is never offered an alpha; a user on `alpha` is offered the final release that follows (semantic-version order, [4.2](#42-refusals)).
- Draft releases are never visible without push access to the repository [verified: GitHub REST docs], so a draft cannot be offered by accident.

### 3.3 How the app checks, how often, what is sent

- **Off by default** (U-2). Two ways a check happens: the user presses **Check now** (or runs `tadpole update --check`), which is the user's own consent for that one request; or the user turned on **Check for updates automatically**, in which case a check runs at most **once every 24 hours**, only when the app or `tadpole` is started by the user, never from the daemon, never from a timer in the background of a closed app.
- **The request:** one `GET https://api.github.com/repos/dills122/tadpole/releases?per_page=10` with `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, a fixed `User-Agent: Tadpole-update-check` (no version, no machine name; whether GitHub requires a User-Agent was not found on the pages read, so we send one) and, after the first reply, `If-None-Match` with the opaque `ETag` GitHub sent. **Nothing else:** no installed version, no repository name or path, no counts, no identifiers, no operating-system version. The version comparison happens on the Mac.
- **What the other side can see regardless:** the internet address the request came from and the time, as with any web page [inferred]. The About text says so.
- **The download** (only after the user chooses **Update**) is a second kind of request, to the asset URL in the release. GitHub redirects asset downloads to its own storage hosts; the client allows only `https` and only the hosts `github.com`, `api.github.com`, `objects.githubusercontent.com` and `release-assets.githubusercontent.com` [the last two host names are [unverified]; read them from a real redirect before building the allow-list].
- **Local record:** `~/.tadpole/update.json` (owned by the command line, like `install.json`; not part of the daemon's API): `checks` on or off, `channel`, `last_checked_at`, `etag`, `latest_seen`, `skipped_version`, `rolled_back_from`. No history, nothing identifying.

### 3.4 Where the network code lives (U-3)

The `tadpole` command gets a module (proposed name `update/`) and **runs `/usr/bin/curl`** as a child with fixed arguments: ignore any `~/.curlrc` (`-q` first), `--proto =https --proto-redir =https`, `--fail`, `--max-time`, `--max-filesize`, no cookies, a scrubbed environment. Reasons: no networking crate and no TLS stack enters the dependency tree and the SBOM ([trust design 4.1](trust-and-provenance.md#41-the-dependency-list)); curl uses the system's trust store; tests inject a fake `curl` exactly as other tests inject a fake `launchctl`, so **no test touches the network** (tenet 15). Cost: curl does not read macOS system proxy settings, only environment variables, so a Mac behind a proxy set only in System Settings reads as "offline" [inferred]. The app never makes the request itself: it runs `tadpole update --check --json` from `~/.tadpole/bin/tadpole`, as it already does for login items. **Effect on the audit:** `scripts/audit-no-network.sh` gets one named allowance for the `update/` module; the daemon, the shim and `app/Sources` still have none, and the page [docs/trust.md](../trust.md) can say "the only code that can reach the network is `tadpole update`, and only when you ask or opted in" [inferred; the audit script's current rules were not changed or re-run here].

## 4. Verification before anything is replaced

**The rule: never run code that came from the network before it is authenticated, and never replace anything before all checks pass.** The checks are the ones `verify-release.sh` already makes, moved into the `tadpole` binary, plus the ones an updater needs that a release check does not (team pin, downgrade). Downloads are untrusted data: they go to a fresh directory `~/.tadpole/updates/<version>/` (mode 0700, empty when created) and are parsed only by Apple's own tools until step 7.

### 4.1 The sequence (stop at the first failure; nothing outside `updates/` has changed)

| # | Check | How | Runs downloaded code? |
|---|---|---|---|
| 1 | The asset is the right shape | name matches `Tadpole-<version>.dmg`; size under a cap (the unsigned image was 5.6 MB [measured: release guide]; cap 100 MB [proposal]); host on the allow-list | no |
| 2 | Checksum | sha256 of the image equals its line in `SHA256SUMS` fetched from the **same release**, and equals the `update.json` value once slice 3 has it | no |
| 3 | Signature on the **image**, before it is mounted | `codesign --verify --strict` on the `.dmg`, then `codesign --verify -R=<requirement>` where the requirement pins Apple's chain and the team (below) | no (a signature check reads bytes) |
| 4 | Gatekeeper and notarization on the image | `spctl --assess --type open --context context:primary-signature`, `xcrun stapler validate` | no |
| 5 | Mount read-only, private mount point, no browse | `hdiutil attach -readonly -nobrowse -mountpoint <private dir>`; copy `Tadpole.app` out with `ditto` into `updates/<version>/staged/`; **detach** | Apple's disk-image code parses the image; ours does not run it |
| 6 | Signature and assessment on the **staged app** | `codesign --verify --deep --strict` plus the same requirement on the app and on each Mach-O in `Contents/Helpers`, `spctl --assess --type execute`, `stapler validate`; hardened runtime is on (as in `verify-release.sh`) | no |
| 7 | Identity and version, read from files | `CFBundleIdentifier` is `io.github.dills122.tadpole`; the version in `Info.plist` and in `Helpers` text agree and are **strictly newer** than the installed one ([4.2](#42-refusals)); read by parsing the plist, not by running anything | no |
| 8 | First execution | only now: `staged/Tadpole.app/Contents/Helpers/tadpole --version` must print the same version | **yes, after 1 to 7 passed** |
| 9 | Extras that inform but do not gate | the SBOM's checksum is in `SHA256SUMS` (shown under "what is in it"); if `gh` is present the attestation can be verified by the user with the [recipe](trust-and-provenance.md#36-what-a-user-does-with-all-this-the-verification-recipe); neither gates an update | no |

**The requirement in step 3 and 6** (written to be run on the real signed image before it is trusted; [unverified] until then): Apple's chain, the Developer ID Application certificate, and the team `3DDR84M4JS`, in the standard form `anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = "3DDR84M4JS"` [inferred from Apple's code-signing requirement language]. The alpha swap already checks `TeamIdentifier=3DDR84M4JS` on the installed programs with `codesign -dvv` [measured: `adopt-alpha-live.sh`, `VERIFY 1`]. The team id is compiled into the installed `tadpole`, so **the trust anchor is the version the user already runs**, not anything in the feed. A future change of signing team or certificate type therefore cannot be shipped through the updater; it needs a manual download ([open question 6](#13-open-questions-for-the-owner)).

**Why we assess explicitly.** A file fetched by `curl` carries no quarantine flag, so macOS would not run its own first-open check on it [inferred; [install design 7.2](install-and-setup.md#72-what-works-without-signing-the-unsigned-build-and-gatekeeper)]. Our checks 3, 4 and 6 are the only gate; they do not depend on the flag.

**The time-of-check problem.** What is checked is what is installed: the verified `staged/` copy is the only source for the swap, and the swap re-checks the sha256 of each program immediately before it copies it (`copy_checked` in `setup/steps_files.rs` already does this for setup [inferred]).

### 4.2 Refusals

Each is a plain-words message and leaves the Mac as it was:

- **Unsigned, ad hoc signed, signed by another team, not notarized, or a ticket that does not validate.** Also an image named `-unsigned`.
- **Not strictly newer.** Versions compare as semantic versions: `0.1.0-alpha.2` is newer than `0.1.0-alpha.1` (numeric parts compared as numbers), `0.1.0` is newer than any `0.1.0-alpha.N`, build text after `+` is ignored. **Equal or older is refused**, including a validly signed older release a hostile feed points to (the *replay* case). The one way down is `--rollback` to the kept previous version.
- **A version the user rolled back from**, until a newer one exists (`rolled_back_from`, [section 6.3](#63-after-a-rollback)).
- **Wrong bundle identifier**, a missing helper, a helper not signed by the same team.
- **A `min_from` the installed version does not meet** (slice 3, from `update.json`): the message says to install an intermediate version first, by name.
- **Not enough free space**, an app location that is not writable, an app running from a quarantined or translocated path ([section 9](#9-failure-matrix)).

## 5. The swap

### 5.1 Who does what

The **installed (old) `tadpole`** supervises the whole run. It is the program that knows how to freeze, back up and restore *this* install, and it is the one that must still work if the new version does not. The **new** programs (from the verified `staged/` copy) do only the part that needs to know the new layout: `tadpole setup` from the new `Contents/Helpers` copies the programs, installs the shim with the **same pinned real Git**, and starts the service, exactly as the alpha swap did [measured: attempt 2]. The supervisor survives the app quitting: it starts detached, writes its progress to `~/.tadpole/updates/progress.json`, and opens the app again at the end. **One model for what is shown, stated plainly:** the tray *is* `Tadpole.app`, and step 2 quits it, so **the app can draw progress only before step 2 and after step 8**. From step 2 to step 8 **no app process exists**; the only live display is `tadpole update` in a terminal, which prints each step as it runs (and `tadpole update --status` from another terminal reads `progress.json`). The app is not the installer, so quitting it is safe; the result is waiting for it when it opens again ([section 7](#7-what-the-owner-sees)). A separate always-on progress helper is **not** proposed (new scope, a new process to sign and keep alive; [open question 14](#13-open-questions-for-the-owner)).

### 5.2 The safe point

A swap starts only at a safe point, checked once when the user presses **Update**, and again immediately before the stop:

1. **No creation or removal in flight.** No `git worktree add` or `remove` process; no unfinished creation or removal in `tadpole doctor` (the cut-over's two freeze checks, `freeze_problems` in `upgrade.rs`). An unfinished item is settled by the **old** build first.
2. **No cleanup run in progress** and no pending adoption (read through `status --json`) [inferred: field names to be confirmed against the daemon's status output].
3. **Nothing else is updating** (a lock file in `updates/`) and no other `tadpole setup` is running.
4. **Quiet means quiet:** if any of 1 to 3 fails, the update **waits** (the app shows "Waiting for a quiet moment…") and re-checks every few seconds for up to 60 seconds, then gives up with "Tadpole is busy; try again in a minute". It never interrupts an operation.

**Slice 3 improvement (proposed, needs a change request).** A daemon method `quiesce` that answers `busy` (the error kind already exists: `Busy`, code -32008 [inferred: `server.rs`]) to new mutating requests, waits for the ones in flight, and replies idle; plus a graceful stop on SIGTERM that finishes the current operation. Both change the protocol contract, so they go through the owner's change-request process (tenet 6; frozen files are listed in the [charter](../swarm-charter.md)). Slice 2 does not wait for them: the journal already makes an interrupted operation recoverable, and the safe-point checks above make an interruption very unlikely.

### 5.3 The steps

Every step is written to `~/.tadpole/updates/swap.json` (flushed to disk) **before** and **after** it runs: step number, name, state (`intent` or `done`), time, and a **`phase`**: `preparing` (steps 0 and 1, the app may run), `frozen` (written before step 2; any app that starts quits itself), `reopening` (written before the step 8 `open`, and before the reopen in a rollback; the app stays open) and `finished`. The app reads `phase`, never the step number, to decide whether to quit. That file is what makes a crash or power loss recoverable ([section 9](#9-failure-matrix)); it is the same idea as the removal journal (tenet 3, checklist 2.4).

| # | Step | Detail | Undo if the next check fails |
|---|---|---|---|
| 0 | **Preflight** (nothing changes) | Not root; verified `staged/` exists and was verified by this version of `tadpole`; free space; the app's folder is writable (a temp file is made and removed); programs on disk still match `install.json` (otherwise say so and stop: someone changed them by hand); safe point passes; remember **what was running** (service, tray, each launch agent loaded or not) so we restore exactly that | none needed |
| 1 | **Record BEFORE** | The baseline of `adopt-alpha-live.sh baseline`: `status --json`, `inventory --json`, `doctor` and its exit code, version, daemon pid, `installed_at`, `epochs.json`, registry schema, sha256 of every installed program, both plists, per repository `git status`, worktree list, refs hash, the marker bytes | none |
| 2 | **Stop** (**the app closes here; the last point where Cancel works**) | Quit the tray; `launchctl bootout` of the app agent and the service agent (as the script does); stop any stray `tadpoled`; **prove it**: no `tadpoled`, no tray, nothing answers on the socket (a connect test, not `nc`, per the cut-over lesson). From here until step 6 the shim fails open: `git` works as plain Git and Tadpole sees nothing | restart what was running (`restart_old`, [measured: script]) |
| 3 | **Backup** | `cp -cR` (APFS clone, [measured: "no noticeable time", cut-over]) into `previous/<old version>.partial/`: programs, shim folder, the tray app, both plists, `install.json`, the **whole state folder**, each enrolled repository's `.git/tadpole`; then write `SHA256` for every file and **verify it**; **only then** rename the folder to `previous/<old version>/` and remove the older kept copy. An unfinished backup has no `SHA256` and is never used; the older one stays until the new one is complete | restart what was running |
| 4 | **Install programs** | The new `tadpole setup` from `staged/…/Helpers`: temp file, check, rename for `tadpole` and `tadpoled`; reinstall the shim next to `git-shim.conf` **keeping `real_git`** and compare it with BEFORE; the service plist already names `~/.tadpole/bin/tadpoled`, so it is **not rewritten**, unless the new version's plist text differs, in which case the supervisor does `service uninstall`, then `service install` inside the window (the cut-over's "stop, then install" lesson) | full rollback ([6.1](#61-automatic-rollback)) |
| 5 | **Start and migrate** | `service start` through launchd; the new daemon alone migrates the registry, once, in transactions | full rollback |
| 6 | **Health gate** ([6.2](#62-what-counts-as-failed-and-what-does-not)) | Hard and soft checks against BEFORE | full rollback on a hard failure |
| 7 | **Swap the app** | **First make sure no Tadpole app is running:** quit any `TadpoleMenuBar` that was opened by hand since step 2 (a graceful quit, then a stop if it does not go within 10 seconds) and check none is left; the app also quits itself when it sees an update in progress ([section 7](#7-what-the-owner-sees)), so this is the second guard, not the only one. Then copy `staged/Tadpole.app` to `<app path>.new` on the same volume; atomically exchange or rename so the old bundle becomes `previous/<old version>/Tadpole.app` and the new one takes its place (`renamex_np` with `RENAME_SWAP`, or two renames; a rename is atomic [inferred]); **repoint the app's login agent only if the app path changed** (`tadpole app install-login` with the recorded path, [#341](https://github.com/dills122/tadpole/issues/341)). The app is swapped **last** because it is the part the user sees and the cheapest to put back, and so a bad daemon never costs the user their working app | put the old bundle back, then full rollback |
| 8 | **Open and settle** | **Write `phase: reopening` first**, then `open` the new app, which therefore stays open instead of quitting itself (nothing is running by then, so macOS cannot resolve the open to an old process); exactly one `TadpoleMenuBar`, **and its executable path is inside the new bundle** (a process still running from the old one fails this check, so a stray old tray cannot pass it); watch for two minutes that the daemon pid does not change (a crash loop is a failure) | full rollback |
| 9 | **Finish** | Write `install.json` (new version, app path, previous kept), `last-update.json` (result, version, time, one plain sentence), delete `staged/` and the download, release the lock | none |

### 5.4 State and version compatibility

- **User data is never an input to the swap.** `~/Library/Application Support/Tadpole/` (registry, `installed_at`, `epochs.json`, logs) and every `.git/tadpole/` are not replaced. Only the daemon changes them, by migrating, and `installed_at` is never overwritten ([brief](../brief.md#2026-12-08-install-date-worktrees-made-before-tadpole-was-installed-are-not-tadpoles-to-manage)). The swap compares both before and after [measured: attempt 2 kept both].
- **Forward only.** The new daemon migrates the registry up in transactions that carry the version bump, so a half-applied migration cannot exist [inferred: `schema.rs`]. A database newer than the daemon is refused, never downgraded.
- **Going back.** The old daemon may refuse a registry the new one migrated. So the rule is: **rollback restores the state snapshot from step 3 when `user_version` is not what it was, or when the old daemon will not start on the current state; otherwise it leaves the current state as it is** (nothing is lost). This is what `adopt-alpha-live.sh rollback` and `setup --rollback` already do [inferred from both]. Cost of restoring: whatever the registry recorded after the backup (a minute or two) is dropped, and what is Git-derived is rebuilt from Git. The update screen says so in plain words **before** the user presses Update when `update.json` says the schema changes (slice 3); until then the first update with a new schema is announced in the release notes.
- **Aim for "expand, then contract" migrations** from the second release on (a release may add columns the previous release ignores, and removes nothing until a later one), so a rollback rarely needs the snapshot [proposal; a discipline for the daemon's owner, not enforced by this design].
- **Protocol.** The app and the daemon talk over a local socket; the app that is waiting stays stopped until the daemon is the new version, and `doctor` already has a "protocol" check [measured: listed `[ok]` in the restage baseline].
- **The shim during the swap.** The shim file is replaced by temp file and rename, so a running `git` keeps the old file; with the daemon down it is plain Git. What the window costs: a worktree created during the window is made by plain Git and is not managed by Tadpole (later it reads as unmanaged) [inferred from the restage plan]. The plan expects the freeze to be about one to two minutes, [inferred, not timed on the alpha swap]; the UI says "about a minute" only once a real update has been timed.
- **launchd.** The service agent's path (`~/.tadpole/bin/tadpoled`) is stable by design ([install design section 4](install-and-setup.md#4-distribution-for-the-alpha-one-signed-app-download)), so normally nothing is repointed. The one thing that can change is the **app agent's** path, handled in step 7. After the swap `doctor`'s existing "recorded path differs" check ([#288](https://github.com/dills122/tadpole/issues/288)) must be clean.
- **If the service was not running** before the update (the user stopped or paused it), it is not started afterwards: the supervisor restores what was running, nothing more (tenet 4).

## 6. Rollback

### 6.1 Automatic rollback

Triggered inside the swap by any **hard** failure at steps 4 to 8 (and by a failure to start at step 5). It is the order `adopt-alpha-live.sh rollback` uses [inferred from the script]:

1. Check the backup is intact (`shasum -a 256 -c SHA256`); if it is not, **refuse to roll back from a damaged backup** and say what to do by hand (below).
2. **Write `phase: frozen` first** (a rollback can start from step 8, where the phase is `reopening`; without this a hand-opened app would stay open during the restore). Then stop the tray and any app opened since, both agents and any stray daemon; prove nothing answers and no tray is left.
3. Restore the programs and shim by temp file and rename, the tray app folder, both plists, `install.json` (or remove the one the update wrote if there was none).
4. Restore the state snapshot **only** under the rule in [5.4](#54-state-and-version-compatibility); the current folder is moved aside as `*.after-update.<time>`, never deleted.
5. Compare restored files to the backup byte for byte; start the old service through launchd; wait for the socket; set `phase: reopening` and open the old app (so it stays open and shows the result); `status`, exactly one `tadpoled` and one tray; run `doctor`.
6. Honest ending, as the script learned in review (#468): print **"went back to X because: <reason>"** only if every step above passed. If any did not, print **"could not go back automatically"** with the exact by-hand commands and the folder, never "rolled back".

By hand, if even the supervisor is unusable, the restore commands are the ones in the cut-over and restage plans (stop, copy back with temp and rename, `service install`, `open`); `docs/install.md` links to the folder and `tadpole update --status` prints it.

### 6.2 What counts as failed, and what does not

The alpha swap's first attempt shows why this needs writing down. Its check "the service's worktrees equal the baseline" treated a **stale record** as a failure.

| **Hard** (roll back) | **Soft** (continue, tell the user in plain words) |
|---|---|
| The new daemon does not answer within 30 seconds, answers with the wrong version, or is not the installed program | A record that is **gone from the service and also absent from disk and from `git worktree list`**: a stale record the daemon tidied up. Say "1 old record for a folder that no longer exists was removed". *(This is the exact case that made attempt 1 roll back.)* |
| `user_version` is higher than the new version expects, or the registry cannot be opened | Cleanup counts (`needs_review`, `ready_to_remove`) that settle within 30 seconds |
| `doctor` has a failing line, or an `[ok]` line that was `[ok]` before is not | A branch moved or the main checkout's `git status` changed because **another worker or the user** worked meanwhile (the swap never writes to either) |
| A repository's marker bytes, `installed_at` or `epochs.json` changed | A worktree created or removed by someone else during the window, **when Git moved by the same amount** (the script already explains this case) |
| Two daemons, no tray after one retry, or the daemon pid changing during the two-minute settle | |
| The shim file, the pinned `real_git` or a program's signature differs from what was verified | |
| A worktree that Git lists is **missing** from the service afterwards | |

The comparison is always against **Git** (tenet 1), not against the old daemon's cache. Soft items are written to `last-update.json` and shown; they never trigger a rollback by themselves.

### 6.3 After a rollback

`rolled_back_from` is recorded, so the app does not offer the same version again until a newer one exists and does not nag. The user sees one sentence: "Tadpole went back to 0.1.0-alpha.1 because the update did not pass its checks. Nothing of yours was changed." A **Copy details** button gives a short text with step names and reasons and no paths or repository names, for an issue report (privacy, [checklist section 7](../standards/review-checklist.md)).

### 6.4 Manual rollback, and how long the old version is kept

- **Manual:** `tadpole update --rollback` (alias `tadpole setup --rollback`; `--dry-run` first checks that the backup is intact and every restore step has its source, like `adopt-alpha-live.sh rollback --dry-run` [measured: dry run used before the live swap]). In the app: About, "Having trouble?", **Go back to version X**. Both use the same code as the automatic path.
- **Kept until the next successful update replaces it, and never deleted by a timer** (U-6). It is about 15 MB: 4 MB of state, 6 MB of programs and the tray, mostly APFS clones [measured: restage plan]. After 30 days `doctor` says so once, with `tadpole update --forget-previous` to remove it (a deliberate act, shown with its size); the app says the same under About. The older, hand-made folders (`rollback-r1`, `rollback-alpha-*`) are not touched or managed by this: they belong to the operations in which they were made.
- **A rollback is itself verified** (steps 4 and 5 above), and after it the kept copy is the version that was just left, so going forward again needs a new download; there is no "redo".

## 7. What the owner sees

**Rules for every screen** ([tenet 8 and 9](../standards/core-tenets.md), [review checklist section 5](../standards/review-checklist.md)): plain words, no error codes or type names, no colour alone, every control labelled for VoiceOver, keyboard complete, Escape cancels, **Return never starts the update** (the default button is **Not now**). **Never forced:** no modal at launch, no badge, no sound, no notification (a notification would ask macOS for a new permission, which needs an owner decision under checklist 5.6), no automatic install in slices 1 and 2.

**Where it shows**

| Place | What |
|---|---|
| Menu bar popover | When an update is known: one quiet line at the bottom: "Tadpole 0.1.0-alpha.2 is ready to install." with **What's new** and **Update…**. Nothing when none. The menu bar icon does not change. |
| Tray menu | A single item "Update available…", present only when known. |
| About, Updates section | The permanent home. Replaces today's two update sentences ([section 2](#2-what-exists-today-the-ground-this-is-built-on), pending the owner's yes). |
| `tadpole update` | The same, in a terminal ([section 8](#8-the-command-line-and-doctor)). |

**About, Updates: the states** (draft wording; the real strings go in an `UpdateStrings` enum like `AboutStrings`, for the owner's review, before the screen is built)

| State | Text | Buttons |
|---|---|---|
| Checks off (default) | "Tadpole does not look for updates by itself. When you press the button it asks GitHub for the list of Tadpole releases. It sends nothing about you, your projects or your Mac. GitHub can see your internet address, like any web page." | **Check now**, switch **Check for updates once a day** (off) |
| Checking | "Looking for updates…" | **Cancel** |
| Up to date | "You have the newest version (0.1.0-alpha.1). Checked just now." | **Check now** |
| Update available | "Version 0.1.0-alpha.2 is available. You have 0.1.0-alpha.1." then **What changed** (three plain sentences from the release; slice 1 shows the release page link until `update.json` brings them) | **Update…**, **Not now**, **Skip this version**, **Read the full notes** (opens the browser) |
| Confirm (sheet) | "Tadpole will close, update itself and open again; you will not see it while it works. It tells you the result when it opens. This usually takes about a minute. Your projects and worktrees are not touched. Git keeps working while this happens, but a worktree you create in that minute will not be managed by Tadpole. A copy of the current version is kept so you can go back." | **Update**, **Cancel** (default) |
| Progress, **before Tadpole closes** (the app is still running) | A list that names the running step in words: "Downloading (5 MB)", "Checking that it is genuine", "Waiting for a quiet moment". Then one line: "Closing Tadpole now. It will open again by itself in about a minute." | **Cancel** (works until that line; a cancel here deletes the download and changes nothing) |
| While it works (**no app is running**) | Nothing is drawn by the app. In a terminal, `tadpole update` prints the steps as they run ("Saving a copy of the version you have", "Installing", "Checking that everything works", "Opening the new version"). **Cancel:** Ctrl-C in that terminal works until the stop step; after that the supervisor ignores it and says "This cannot be cancelled now; it is short and it goes back by itself if anything fails." Anyone can read the live state with `tadpole update --status`. | none in the app |
| After it opens (the new app, or the old one after a rollback) | The Done or Failed screen below, read from `last-update.json`. If the user opens the app by hand mid-swap (it reads `swap.json` and a live lock): if its `phase` is **`frozen`** (steps 2 to 7) it shows "An update is in progress. Tadpole will open again when it is finished." for a few seconds and then **quits itself**, so no app process lives through steps 3 to 7; it offers nothing else. If the `phase` is **`reopening`** (written by the supervisor just before the step 8 `open`, for the new app, and just before the reopen of the old app in a rollback) the app does **not** quit: it stays open and shows the progress line, then the result from `last-update.json` | **Done** |
| Done | "Updated to 0.1.0-alpha.2. Everything checked out." plus any soft notes in plain words | **Done** |
| Failed, nothing changed | "The update did not go through, and nothing changed. You still have 0.1.0-alpha.1. Reason: <one sentence>. What to do: <one sentence>." | **Try again**, **Copy details** |
| Failed, went back | the [6.3](#63-after-a-rollback) sentence | **Copy details**, **Report a problem** |
| Interrupted | "An update was interrupted. Tadpole can go back to the version you had." | **Go back**, **Try to finish** |
| Not possible here | "This copy of Tadpole is running from the download. Move it to the Applications folder first, then update." | **Show in Finder** |

"About a minute" is [inferred] from the cut-over and restage plans; the alpha swap's real freeze time was not recorded in what I read. The sentence is worded as an estimate and replaced by a measured one after the first real update (tenet 7).

**Not in the first screens, on purpose:** release-note rendering beyond plain text, a progress bar with a percentage for steps with no honest percentage, any language about "protected".

## 8. The command line and doctor

| Command | Does | Network |
|---|---|---|
| `tadpole update --check [--json] [--channel alpha\|stable]` | One check ([3.3](#33-how-the-app-checks-how-often-what-is-sent)). Exit **0** up to date, **6** an update is available (new), **7** could not check (offline, limited; new). Existing codes stay: 0 done, 1 generic failure, 2 usage, 3 service not running, 4 refused, 5 doctor found something [inferred: `args.rs`] | one request |
| `tadpole update` | Check, show what changed, ask, download, verify, swap. `--yes` skips the question only; it never skips a step or a check | yes |
| `tadpole update --dry-run` | Check and print the plan and the safe-point result. "Nothing was downloaded or changed." | one request |
| `tadpole update --verify <image>` | Run [section 4](#41-the-sequence-stop-at-the-first-failure-nothing-outside-updates-has-changed) on a file the user already has (a DMG downloaded by hand). Prints PASS or FAIL per check. | none |
| `tadpole update --from <image>` | `--verify`, then the swap, **with no network at all**. For a Mac that must not call out, and the way slice 2 can be tested end to end without a feed. | none |
| `tadpole update --rollback [--dry-run]` | [6.4](#64-manual-rollback-and-how-long-the-old-version-is-kept) | none |
| `tadpole update --status` | The installed version, what is kept as previous (size, date, folder), the last check and result, an interrupted swap if any | none |
| `tadpole update --resume` / `--forget-previous` | Finish or abandon an interrupted swap; delete the kept copy | none |
| `tadpole update --checks on\|off`, `--auto on\|off` | The two opt-in switches, in `update.json` | none |

`tadpole setup` stays the installer and the upgrade engine; `update` fetches, verifies, supervises and undoes. Every command has `--json`. All of it refuses as root and refuses to run when `HOME` is not the user's (no `sudo`, [install design 2.1](install-and-setup.md#21-decided-not-re-asked)).

**Doctor** reads the local record only; **doctor never touches the network** (tenet 10). New lines: (1) an interrupted swap is a `[look]` with the fix (`tadpole update --rollback` or `--resume`); (2) "update: 0.1.0-alpha.2 was seen on 12 Dec; run `tadpole update`" is an **`[ok  ]` line**, not `[look]`, so doctor's exit status 5 keeps meaning "something needs a look" and scripts do not break because a release exists; (3) one line about the kept previous version after 30 days; (4) the two checks already filed ([#259](https://github.com/dills122/tadpole/issues/259) programs older than the app, [#288](https://github.com/dills122/tadpole/issues/288) plist path) are what verify a finished swap and are required before slice 2.

## 9. Failure matrix

"Nothing changed" means: no file outside `~/.tadpole/updates/` differs from before, the service and tray are as they were.

| Failure | When | What happens | Outcome |
|---|---|---|---|
| **Offline**, DNS, proxy, timeout | check or download | `curl` fails or times out; no retry loop. Message: "Could not reach GitHub. Nothing changed." Last good result stays on screen | Nothing changed |
| **Rate limited** (403/429, `x-ratelimit-remaining: 0`) | check | Read `x-ratelimit-reset`; "GitHub asked us to wait. Try again after 3:40 PM." No automatic retry before that time | Nothing changed |
| **Feed shape wrong**, no `.dmg` asset, no `SHA256SUMS`, release edited while read | check or download | Treated as "no usable update"; nothing is guessed | Nothing changed |
| **Redirect to a host not on the list**, or plain `http` | download | Refused by `--proto-redir` and the allow-list | Nothing changed |
| **Truncated or oversized download** | download | Size cap or checksum fails; the partial file is deleted | Nothing changed |
| **Checksum mismatch** | verify 2 | "The download is damaged or has been altered." Deleted; one retry offered, never silent | Nothing changed |
| **Bad signature, wrong team, ad hoc, not notarized** | verify 3 to 6 | "This file is not signed by the Tadpole maker, so it was not used." Deleted. No override in the app. Message gives the issue link | Nothing changed |
| **Not newer** (equal, older, replayed) | verify 7 | "You already have this version or a newer one." | Nothing changed |
| **Disk full** | before download (free-space check), or mid-download | Check first (need about 5 times the image plus 50 MB [modeled, a guess to be confirmed on a real update]); `ENOSPC` mid-download deletes `staged/` | Nothing changed |
| **Disk full** | step 3 (backup) | Backup is incomplete (no `SHA256`), so it is not used and the older kept copy is untouched; the supervisor restarts what was stopped | Nothing replaced; service back |
| **Disk full or write fails** | step 4 (install) | Temp-file-and-rename means no half-written program; rollback runs | Back to the old version |
| **App folder not writable**, or app running from a read-only or translocated path | preflight | Caught before anything is stopped | Nothing changed |
| **Busy** (creation, removal or cleanup in flight, unfinished item, another updater) | safe point | Waits up to 60 s, then "Tadpole is busy; try again in a minute". An unfinished item must be settled with the old build first | Nothing changed |
| **A hard health check fails** | steps 4 to 8 | Automatic rollback ([6.1](#61-automatic-rollback)) | Back to the old version, verified |
| **Rollback itself fails** | rollback | Says so plainly ("could not go back automatically"), prints the folder and the by-hand commands; the shim keeps Git working; the backup is untouched | Needs the user; data intact |
| **Crash or kill of the supervisor, sleep, or app force-quit** | any step | `swap.json` shows the last `intent` without its `done`. Next `tadpole update`, `doctor`, or app launch says "An update was interrupted at <step in words>". Default action is **go back** (the known state); **try to finish** is offered only if the backup is complete | Back to the old version, or finished, by the user's choice |
| **Power loss mid-swap** | any step | Same record. Files are replaced by rename (atomic), the backup counts only when its `SHA256` exists, and the registry migrates in transactions, so there is no half-written program, backup or migration [inferred; APFS journaling and `fsync` of `swap.json` are assumed, [unverified] under a real power cut]. If the Mac restarts and launchd starts the service at login before the user acts, it starts whichever program is in `~/.tadpole/bin`, which is always a complete file; `doctor` then reports the interrupted update | Recoverable; data intact |
| **Daemon killed mid-removal** (should be prevented by the safe point) | step 2 | The removal journal's `Intent` stays unfinished; `doctor` lists it; the freeze rule means the old build settles it before any later update | Data intact; update refused until settled |
| **Release deleted or replaced after the check** | download | Checksum or asset missing | Nothing changed |
| **User quits the app or logs out during the swap** | steps 2 to 8 | The supervisor is detached and continues; if the Mac is logged out the interrupted-swap rule applies | As above |

## 10. Slices, effort and what reuses the alpha swap script

Sizes use the install design's scale (S about half an agent-day, M about one and a half, L about three) [inferred; [install design 10.3](install-and-setup.md#103-size-and-critical-path)]. **Each slice is one task and one PR** (owner rule, 2026-12-09); the work inside is several commits. Estimates are [inferred]; none has been built.

### 10.1 The slices

| Slice | Delivers | Owner decisions needed first | Effort | Notes |
|---|---|---|---|---|
| **0. Spike on a real Mac** (half a day, human or one worker with the owner's Mac) | Run the section 4 commands on the real signed `0.1.0-alpha.1` image downloaded with `curl`: the team requirement string, `spctl --assess --type open` on a DMG, `stapler validate`, what the redirect hosts are, whether `/Applications` is writable without a prompt, whether `renamex_np` (or two renames) replaces an app bundle in `/Applications` (the app is already stopped at that point, so a running bundle is not a case), how long a real freeze takes, the 304 behaviour without authorization. Records [measured] facts here. | none | S | Removes the biggest [unverified] items before code depends on them. |
| **1. Know and verify (the MVP)** | `tadpole update --check` and `--verify <image>` (section 4 in Rust, tests with fake `curl`, `codesign`, `spctl`, `hdiutil`); `update.json` record; the About Updates section with the opt-in switch and **Check now**; when an update exists the button **opens the release page in the browser** (a manual download, as today) and the user can verify the file with `--verify`; doctor reads the cache. **No install, no swap, no change to the user's Mac** beyond a small local file. | U-1 to U-4, U-7 (wording), the changed About text; the allowance in the network audit | about **4 agent-days** (M feed, curl wrapper, semver, record; M verify wrappers; S CLI and docs; S to M app section and strings) | The owner can say yes to this slice and no to everything else. |
| **2. Guided install** | `tadpole update` download plus staged verify plus the supervised swap and rollback of section 5 and 6; `--from`, `--rollback`, `--status`, `--resume`; the sheet and progress in the app; the interrupted-swap record. Safe point from existing signals. | U-5, U-6, rollback wording | about **7 agent-days** (L supervisor and journal; M backup, restore, baseline in Rust; M health gate with the Git-oracle comparison; M app sheet; S doctor lines) plus **an owner or fresh-account click-through** (launchd and the tray cannot be rehearsed in tests, [install design section 9](install-and-setup.md#9-testing-how-each-step-is-rehearsed)) | Needs #259 and #288 done. Test with `--from` and a fake `launchctl`, then on a **second macOS user account**, never on the owner's live agents (checklist 3.5). |
| **3. Hands-off** | Opt-in daily check; opt-in "install updates when Tadpole is idle" (only same channel, only with a clean doctor and no unfinished item, result shown at next open, **no notification**); `update.json` asset with plain-words notes, `min_from`, schema facts and helper hashes; `quiesce` and graceful stop in the daemon; the stable channel | U-2 (auto), change request for the daemon methods, a release-script change (owner files) | about **4 agent-days** | Each part is optional. |

### 10.2 Reuse map: `adopt-alpha-live.sh` and the existing upgrade engine

The script is bash, needs `jq` and `sqlite3`, reads fixed alpha names, and is an operations script that is not shipped inside the app; it is **a specification and a test oracle, not a component**. What carries over:

| From the script | Becomes |
|---|---|
| `do_baseline`, `print_baseline` (the list of what is recorded) | The BEFORE record, step 1, in Rust |
| `do_backup` (layout, `SHA256` completeness marker, refuses while `tadpoled` runs) | Step 3 exactly; the `.partial` rename is the one improvement |
| `do_rollback` including `--dry-run`, "backup is intact" check, restore order, "state only if the schema changed or asked", `*.after-*` move-aside | [6.1](#61-automatic-rollback) |
| `do_verify` list (programs equal Helpers, team id, one daemon, version, `installed_at`, `epochs.json`, schema, per-repository comparison, doctor `[ok]` list, launchd state, plist lint, tray signature, new log lines) | The health gate, with the **Git-oracle fix** for stale records ([6.2](#62-what-counts-as-failed-and-what-does-not)) |
| `fail()` and `restart_old()`, and the review fix that stops it printing "ROLLED BACK" when it was not | The honest ending of [6.1](#61-automatic-rollback) |
| `probe_cleanup` and the physical-path lesson (#469) | **The deep probe is left out of automatic updates**: enrolling a disposable repository in the **live** registry for a check is exactly the step that, when a check failed after it, left a probe enrolled. The update's shim check is read only: `git --version` and `git status` through the shim in a temp repository that is never enrolled. The enrol-and-create probe stays a manual `--deep` option |
| The pre-flight (`spctl`, `codesign`, version text) | Section 4 |

From the existing engine (`setup/upgrade.rs`): `Snapshot` and its `differences`, `freeze_problems`, `copy_checked`, `previous/` handling, `setup --rollback`. **Gaps to close in slice 2:** it does not quit the tray, does not back up the app or the plists, does not capture the full baseline, does not roll back by itself, and the restage plan found it cannot adopt an install with no `install.json` [measured: restage plan, scratch HOME dry run]. After the alpha swap wrote `install.json` that last point no longer applies to the owner's Mac.

## 11. Sparkle, evaluated honestly

Sparkle is the standard, long-lived updater for outside-the-store Mac apps. It would solve a real part of this: finding the update, an update UI, replacing the app bundle and relaunching. Facts below are **[verified: sparkle-project.org documentation pages, read 2026-12-09]** unless marked.

**What it would give us**
- Authentication of the update archive by an **EdDSA (ed25519)** signature in the appcast, **and/or** Apple code signing; the documentation recommends both ("Notarize and code sign" and "Sign the published update archive"). Neither is strictly required by Sparkle itself; some options require EdDSA (`SUVerifyUpdateBeforeExtraction`, `SURequireSignedFeed`).
- Channels (`sparkle:channel`), a "minimum autoupdate version", automatic or manual checks, the UI, installer helpers (`Installer.xpc`, `Downloader.xpc`), signed with the hardened runtime and, for our own signing script, "do not use `--deep`", which matches how `make-app-bundle.sh` already signs.
- Years of field use and review of the swap-and-relaunch problem.

**What it would cost**
1. **A second key.** `generate_keys` puts the EdDSA private key "in your login Keychain"; the public key goes in `Info.plist` as `SUPublicEDKey`. Someone must guard and back it up; the release scripts must run `sign_update` or `generate_appcast`. A lost key is recoverable only through **key rotation, which Sparkle allows if the app is Developer ID signed and rotates "either the Apple certificate or the EdDSA key, but not both"** (the rotation rule is the page's, so the key does not stand alone: our Developer ID is still the anchor). One more secret in the owner's keychain, in a project whose release story is "no worker ever sees a secret" ([install design 7.3](install-and-setup.md#73-what-the-owner-does-by-hand-for-the-first-signed-release)).
2. **A dependency in an app that has none.** Added by Swift Package Manager (or a binary framework). [`scripts/make-sbom.sh`](../../scripts/make-sbom.sh) is written to **fail if the Swift app ever gains a package** [documented: release guide]; the SBOM, the signing script (nested helpers), `verify-release.sh`'s layout check and notarization all change. These are release files; this document does not touch them.
3. **Network code in the app.** Tenet 10's evidence is "the app sources hold no network client". With Sparkle the app **contains** a network client even if every check is off, and the "no network" audit and [trust page](../trust.md) claims have to be rewritten. Sparkle can be configured to stay quiet: if `SUEnableAutomaticChecks` is **unset** it asks permission on the second launch; set to **NO** it disables checks without asking; `SUAutomaticallyUpdate` defaults to NO; `SUEnableSystemProfiling` defaults to NO. So opt-in is possible, but it is configuration we must hold, not a property of the code.
4. **It does not do the hard half.** It replaces the app and relaunches. It knows nothing about our daemon, its launch agent, the shim, the state folder, the safe point, the schema, or going back. The pages read say nothing about downgrade protection or keeping the previous app for rollback (**not found**; [unverified] whether Sparkle offers either). We would build [sections 5 and 6](#5-the-swap) anyway, around it.
5. **Control.** Its installer runs a helper after the user agrees; the order "supervise, back up, stop the daemon, then replace" would have to be wedged into its lifecycle hooks, and a failure in the middle would be Sparkle's flow, not ours.

**Verdict (U-10).** Do our own updater first. We need about a third of Sparkle's scope (one feed, one payload, one channel), the part we would still have to write is the larger part, and it keeps tenet 10 as a property of the code instead of a plist setting. We **reuse its good ideas**: signed archive plus Apple signature, channels, "minimum version", and an update that never runs before it is authenticated. **Revisit if** the app-bundle swap in slice 2 proves fragile on real Macs (translocation, permission, a running bundle) or if the owner wants delta updates, in which case adopt Sparkle for *only* the "replace the app bundle" step and keep our supervisor around it. That would mean adding its key to the owner's checklist and an SBOM change; both owner decisions.

## 12. What stays unverified

- Every command and requirement string in [section 4](#4-verification-before-anything-is-replaced) on the **real signed image**: the Developer ID requirement, `spctl --assess --type open` on a DMG, `stapler validate`, `codesign` on a mounted copy. Slice 0 is the check [unverified].
- Whether an app bundle can be replaced atomically by one rename or exchange (the app is stopped by then), and whether `/Applications` is writable without a prompt on the owner's Mac [unverified].
- The real freeze time of an update, and so the sentence "about a minute" [inferred, not timed].
- GitHub's behaviour for unauthenticated conditional requests, the exact asset redirect hosts, and whether a User-Agent is required [unverified].
- Power loss and `fsync` behaviour of `swap.json` [unverified].
- That the daemon has no signal handler or drain: read by search, not by a test [inferred].
- The status fields the safe point needs ([5.2](#52-the-safe-point)) [inferred].
- Nothing in this document was run against the owner's live install; the live facts come from the cited reports, and from reading `adopt-alpha-live.sh`.

## 13. Open questions for the owner

1. **May the app, opt-in and off by default, make one GitHub request?** (U-2, tenet 10, changes install decision 5 "manual only".) If no: slice 1 is only `--verify` and an About button that opens the Releases page, and the rest waits.
2. **Network code in `tadpole update` through `/usr/bin/curl`, with one named exception in the no-network audit (U-3), or a Rust HTTP client in the dependency tree?** Recommended: curl.
3. **Feed:** the GitHub Releases list endpoint now, an `update.json` asset in slice 3 (U-1)? Or an `update.json` from the first slice? Should it ever be signed with its own key (not recommended)?
4. **Sparkle or our own** (U-10)? If Sparkle, who holds the EdDSA key, and are we willing to add a Swift package to an app that has none?
5. **Channels:** is `alpha` the only channel until the first final release, and is a user ever moved from `alpha` to `stable` automatically?
6. **Signing identity change.** The team id is compiled into the updater. If the owner's signing identity ever changes (a different team, an organisation account, [brief item 10](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording)), the update path breaks by design and needs a manual download. Accept that, or add a signed "key change" step?
7. **Rollback and the state snapshot.** Is it acceptable that a rollback after a schema change drops the registry's own records from the last minute or two (Git-derived data is rebuilt)? And should future migrations be "expand, then contract" (a rule for the daemon's owner)?
8. **How long the previous version stays.** Proposed: until the next successful update, never on a timer, a note after 30 days. Different?
9. **Automatic install (slice 3).** Allowed at all? If so, only when idle, only for the same channel, and with no notification. Or never automatic in the alpha?
10. **The daemon.** Approve change requests for `quiesce` and a graceful stop (slice 3, frozen protocol files)? Until then the safe point is made from existing signals.
11. **Who tests the swap on a real Mac.** Slice 2 needs a second macOS user account (or the owner) for the launchd and tray steps; which?
12. **Wording** of the About Updates section and the confirm sheet ([section 7](#7-what-the-owner-sees)), including whether "Skip this version" exists.
13. **The release side.** When the owner is ready, someone with ownership of the release files adds the `update.json` asset to `scripts/release-local.sh` and the workflow. This document does not do that.

14. **Progress while the app is closed.** The proposal is that the app shows progress only before it closes and after it opens, and the terminal shows it live in between ([5.1](#51-who-does-what)). A small separate progress helper that stays visible while the tray is stopped is possible but adds a process to build, sign and keep alive in slice 2 (about 2 to 3 more agent-days [inferred]); is the quiet minute acceptable?

Related: [install and setup](install-and-setup.md) · [trust and provenance](trust-and-provenance.md) · [core tenets](../standards/core-tenets.md) · [release guide](../release.md) · [install guide](../install.md) · [swarm charter](../swarm-charter.md) · [brief](../brief.md)

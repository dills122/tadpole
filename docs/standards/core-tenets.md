# Tadpole core tenets

**STATUS: APPROVED 2026-12-09.** Drafted 2026-12-08 from decisions and incidents already in this repository. The owner approved all 16 tenets on 2026-12-09 as the project's guideposts and confirmed tenet 10 as a rule. Source: the owner's answers of 2026-12-09, relayed by the coordinating orchestrator session and recorded in [the brief](../brief.md#2026-12-09-owner-approves-the-core-tenets-and-the-review-checklist): "APPROVED all 16 core tenets as the project's guideposts"; "CONFIRMED tenet 10 (no telemetry, no network calls without consent) as a rule"; "the review checklist ... is REQUIRED reading in worker briefs and quoted in reviewer prompts". The owner may still edit or drop a tenet; such a change is a dated line in the brief.

These are guideposts for the project and for the apps. They are short on purpose. When a design, a PR or a review is unclear, ask which tenet it touches. If a change breaks one, it needs the owner's written decision (recorded in [the brief](../brief.md)), not a reviewer's judgement.

Where these sit: the [standards map](README.md) says how the files are used; the [review checklist](review-checklist.md) turns each tenet into a check; the [Swift and macOS guide](swift-macos-guide.md) shows how the app follows them.

Evidence labels used below follow the [swarm charter](../swarm-charter.md): [measured], [modeled], [inferred], [unverified].

## A. Safety of the user's work

### 1. Git is the source of truth, and plain Git is the test oracle.
- **In practice:** Tadpole never invents its own idea of what a repository contains. Behaviour that differs from plain Git is a bug. A test compares against what plain Git does, not against what we expect Git to do.
- **Example:** the conformance crate runs every case against plain Git first ([`crates/conformance/src/oracle.rs`](../../crates/conformance/src/oracle.rs)). The shim pass-through check ran 3,926 command pairs, plain Git against the shim, and listed every difference ([passthrough-1](../usability/passthrough-1.md)).

### 2. Fail open: never block the user's Git.
- **In practice:** if Tadpole cannot do its job (daemon down, pin lost, odd flag), the user's `git` command still runs as plain Git. A missing helper costs a saving, never a blocked commit.
- **Example:** SHIM-3 made the shim fall through to the next real `git` when its pinned one is gone ([`crates/git-shim/src/fallback.rs`](../../crates/git-shim/src/fallback.rs)). Worktree-add forms the shim does not handle pass through unchanged (decision SHIM-2 in the [brief](../brief.md)).

### 3. Never delete on doubt. Journal before you act.
- **In practice:** "Unknown" never means "yes". If we cannot tell that something is safe to remove, we refuse and say why. A multi-step change writes its intent to a journal first, so a crash can be recovered or undone.
- **Example:** clone-backend creation journals `Intent` then `Done` for every step ([`crates/core/src/clone/backend/create/operation.rs`](../../crates/core/src/clone/backend/create/operation.rs), [`journal.rs`](../../crates/core/src/clone/journal.rs)). The strict idle policy returns Unknown rather than Yes ([brief, 2026-12-06 decision 1](../brief.md)).

### 4. Reversible by default; every install step has an undo.
- **In practice:** nothing is registered, written or started without a user action, and each thing we add can be removed by name. A shell line is one exact line that can be removed by that exact line. Login items and services are opt-in.
- **Example:** the app "never registers anything with launchd" on start; only the Start service button does ([`app/Sources/App/AppModel.swift`](../../app/Sources/App/AppModel.swift)). The install design approves one reversible PATH line with a preview, default No ([brief, install decisions](../brief.md), [install design](../design/install-and-setup.md)).

### 5. Loosening a deletion rule is the owner's decision.
- **In practice:** a change that lets Tadpole remove more, sooner, or with fewer checks is not a worker's or reviewer's call. It is written up, and the owner decides in writing.
- **Example:** lenient removal of clean, settled worktrees (B1, option B) and the idle-detector allow-list (FIX-3) were each an owner decision recorded in the [brief](../brief.md). The cleanup default moving from 30 to 14 days was the owner's too, with every other gate kept.

### 6. Frozen contracts change only by an approved change request.
- **In practice:** the files the [charter](../swarm-charter.md) lists as frozen are not edited in a feature PR. If a feature needs a change, stop, write the change request, and wait for the owner.
- **Example:** SHIM-2 form 2 (`git worktree add <path> <existing-branch>`) was skipped because it needed a frozen type change; it passes through to plain Git instead ([brief](../brief.md), issue #163). D3c went through an owner-approved change request at Gate 1.

## B. Honesty with the user

### 7. Say what is measured, what is estimated and what is unknown.
- **In practice:** every number the UI or a doc shows says which of the three it is. A missing measurement is shown as missing, never as zero or a guess. We do not use the word "protected" for anything we have not proven.
- **Example:** the Cleanup screen carries a Time Machine caveat because "freed X" can differ from the space really returned ([brief, decision 8](../brief.md); it was on the Space screen until 2026-12-30, [S147](../sources.md)). `StatusMapping` words only `managed` as covered ([`app/Sources/UI/StatusMapping.swift`](../../app/Sources/UI/StatusMapping.swift)).

### 8. Plain words, no jargon, never colour alone.
- **In practice:** screen text is something a non-expert can act on: what happened, what it means, what to do. Every status has words; colour and symbols only add. Error text never shows a raw error code on its own.
- **Example:** the owner approved the plain-words rewrites of the Launcher coverage and Attention copy ([brief, item 11](../brief.md); [app-ui.md 4.6.7 and 4.6.8](../design/app-ui.md)). A test over `app/Sources` rejects colour-only chips ([`ui-10`](../usability/ui-10/README.md)).

### 9. Accessibility is not optional.
- **In practice:** every control has a label VoiceOver can read, everything works from the keyboard, contrast and motion settings are respected. Accessibility is part of "done", not a later polish pass.
- **Example:** UI-10 (#329) gave destructive buttons labels that say what they remove ("Remove worktree <path>") and recorded a written manual script for what tests cannot check ([ui-10](../usability/ui-10/README.md)).

### 10. No telemetry, and no network calls without consent.
- **In practice:** the app and the programs do not report usage anywhere and do not call out to the network on their own. Anything that would (an update check, a crash report) is opt-in, described first, and needs an owner decision. **Confirmed as a rule by the owner, 2026-12-09.**
- **Example:** [inferred: code read on 2026-12-08] the app sources hold no network client; the only URL is a documentation link string in the Space screen's build advice (removed 2026-12-30). The install design makes updates manual ([brief, install decision 5](../brief.md)). **Updated 2026-12-09 with the owner's decision for one opt-in client** ([brief, decision A](../brief.md#2026-12-09-design-decisions)): the app now holds Sparkle, an update client that is off until the person presses **Check now** or turns on the daily check, never installs by itself, and asks one address (`tadpole.shrimpworks.dev`) for the list of versions; an update the person chooses to install downloads from `github.com`, where the release is published (#549); `scripts/audit-no-network.sh` names it as the one exception and checks the shipped `Info.plist` keeps it shut. The example before this update is kept above as the record. The rule itself is unchanged.

## C. How we work

### 11. MVP only.
- **In practice:** only work that moves the first release forward: a real feature with tests for the normal paths and for the safety refusals. Ideas outside that go in an issue or a PR follow-up note.
- **Example:** owner rule of 2026-12-07 ([brief](../brief.md)); [CONTRIBUTING.md](../../CONTRIBUTING.md) repeats it.

### 12. Test first, against a reference.
- **In practice:** write the failing test before the behaviour. A test checks against plain Git or a written expectation, never against "whatever the code does now". Never weaken, skip or delete a test to get green; a test that cannot pass is a stop and a report.
- **Example:** the `RefreshCoalescer` flake (#354) was fixed by driving it with a manual sleeper so no assertion depends on the clock ([`RefreshCoalescerTests`](../../app/Tests/TadpoleClientTests/RefreshCoalescerTests.swift), PR #355). The owner-approved copy changes in UI-8 change tests deliberately, never delete them.

### 13. Label every claim with its evidence.
- **In practice:** [measured] means a recorded run with raw data; [modeled] is arithmetic on stated inputs; [inferred] is reasoned from code; [unverified] is a claim nobody checked. Never invent a number. Preserve old measurements and mark them superseded.
- **Example:** [charter section 7](../swarm-charter.md). Even code comments carry labels, for example `[unverified on a real Mac]` in [`TadpoleMainWindowScene.swift`](../../app/Sources/App/Window/TadpoleMainWindowScene.swift).

### 14. Small PRs: one item, one PR, owned paths only.
- **In practice:** a PR touches only the paths its item owns and does one thing. It says what ran and what did not. Nobody merges their own PR.
- **Example:** the [charter](../swarm-charter.md) merge rule (section 4) checks the file list, not the description. The UI-10 PR dropped a shortcut after three review rounds instead of growing the PR (#329, follow-up #357).

### 15. Tests never touch the owner's machine; no secrets or private names in the repo.
- **In practice:** tests run in disposable directories with a temporary HOME and fake services. No test registers a login item, talks to the live daemon or reads the owner's repositories. No credentials, private repository names or paths enter Git, a PR or a log.
- **Example:** `CLILoginItem` and `ServiceManagementLaunchAgentRegistrar` say "NO TEST may construct this", and guard tests read the test sources to enforce it ([`LoginItem.swift`](../../app/Sources/Settings/LoginItem.swift), [`ServiceManagementRegistrar.swift`](../../app/Sources/Client/ServiceManagementRegistrar.swift)). [Charter section 8](../swarm-charter.md) keeps the census list outside Git.

### 16. Compute is free-tier only; compute is not free.
- **In practice:** use the cheap local check first (`scripts/check.sh fast`). macOS CI runners are scarce, so a PR runs cheap Linux checks and the macOS suite runs on `main` and nightly. No benchmark loops, no background jobs that outlive their task.
- **Example:** [measured] on 2026-12-08 five approved PRs waited 15 to 50+ minutes for macOS runners ([ci.md](../ci.md)); the owner's rule is in the [brief, 2026-12-07](../brief.md).

## Decided

On 2026-12-09 the owner approved all 16 tenets and confirmed tenet 10 as a rule (see the status line). Tenets 15 and 16 each fold two ideas together; the owner approved them as written. A change to any tenet needs a new dated owner decision in [the brief](../brief.md); a worker or reviewer does not edit a tenet to fit a PR.

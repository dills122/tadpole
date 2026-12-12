# Pull request review checklist

**STATUS: APPROVED 2026-12-09. Required reading in every worker brief, and quoted in reviewer prompts** (owner decision, recorded in [the brief](../brief.md#2026-12-09-owner-approves-the-core-tenets-and-the-review-checklist); see the [map](README.md)).

One page. Run it on every PR, as the author before opening and as the reviewer before approving. Answer each line **yes**, **no** or **n/a**; a **no** needs a fix or a written reason in the PR. Reasons for each rule are in the [core tenets](core-tenets.md); how-to detail for app code is in the [Swift and macOS guide](swift-macos-guide.md).

The reviewer prompt can quote this file whole. Quote the numbers (for example "fails 4.2") when you write a comment.

## 1. Scope and process

- 1.1 One item, one PR, from a fresh branch; the title says what it does.
- 1.2 The diff touches only the item's owned paths (the file list, not the description).
- 1.3 No frozen file touched: `crates/core/src/backend.rs`, `crates/core/src/types.rs`, `api/schema.json`, `api/golden/*`, and any file the owner named frozen later. A needed change is a change request, not an edit.
- 1.4 MVP only: no benchmarks, exotic edge cases or speculative extras; follow-ups are listed in the PR, not built.
- 1.5 No CI, workflow or test-suite change unless the item is that change. A red check on a test the PR did not touch is reported, not patched.
- 1.6 No new dependency, entitlement, installer, signing or publishing step without an owner decision.

## 2. Safety (the user's work)

- 2.1 Plain Git is still the reference: nothing here makes behaviour differ from plain Git, or the difference is named and tested.
- 2.2 Fails open: if the new code cannot do its job, the user's Git and files are left as they were.
- 2.3 "Unknown" never counts as "yes" for anything that deletes or overwrites; a refusal says why.
- 2.4 A multi-step change is journaled before it acts, and has a way back.
- 2.5 Anything that loosens a deletion rule (more removed, sooner, fewer checks) cites a written owner decision.
- 2.6 Every install, login item, service or shell change is opt-in, previewed, and has an undo that removes exactly what was added.

## 3. Tests

- 3.1 Behaviour has a test, written first, with a reference to compare against.
- 3.2 Normal paths and the safety refusals both have tests.
- 3.3 No existing test was weakened, skipped, deleted or loosened to pass. (An approved wording change updates the test on purpose and says so.)
- 3.4 No test waits on wall-clock time or asserts elapsed time; time is injected.
- 3.5 No test touches the real HOME, login items, Dock policy, live daemon or a real repository; fixtures are disposable and use made-up names.
- 3.6 The PR says what ran, what it printed, and what was not run.

## 4. Honesty of claims

- 4.1 Every number and claim has an evidence label ([measured], [modeled], [inferred], [unverified]) or a cited source; none is invented.
- 4.2 Anything not seen on a real Mac is marked "[unverified] on a real Mac", and the PR does not say "should work".
- 4.3 Docs and UI say what is measured, what is estimated and what is unknown. The word "protected" is not used for anything unproven.
- 4.4 Earlier measurements are kept and marked superseded, not deleted. A dated decision is in `docs/brief.md`; owner decisions and design proposals are not mixed.

## 5. User-facing text and accessibility

- 5.1 Plain words: what happened, what it means, what to do. No error codes, type names, Rust or Swift jargon, or raw `"\(error)"` text on a screen.
- 5.2 No status is colour alone (words always, a symbol for any colour); red is for errors only.
- 5.3 Every control has an accessibility label; a destructive button names what it removes; decorative images are hidden from VoiceOver.
- 5.4 Keyboard works: Escape cancels, Return never confirms a destructive step, and no delete or remove key equivalent exists (issue #357).
- 5.5 Type, spacing and colour come from the tokens (`UIType`, `UISpacing`, system colours); light and dark both checked.
- 5.6 The app makes no network call, no telemetry and no new permission request unless the owner decided it.

## 6. Code (Swift app; for Rust see [rust-notes](rust-notes.md))

- 6.1 Behaviour sits in a model or presentation type; `body` is pure; no I/O in a view.
- 6.2 View-facing models are `@MainActor`; anything crossing isolation is `Sendable`. Each new `@unchecked Sendable` or `nonisolated(unsafe)` has a comment naming what protects the state.
- 6.3 `Bundle.main.resourceURL` is checked before `Bundle.module`; resource lookups have a fallback.
- 6.4 Real system controls (launchd, login items, `NSApplication` activation) are built in one place behind a protocol with a fake.
- 6.5 Errors become plain words in one place; the previous good data stays on screen when a read fails.
- 6.6 A new model, window root or `NSViewRepresentable` has an `assertFreed` test that checks the object is freed **and** its event stream ended ([guide ADR-3](swift-macos-guide.md#adr-3--model-lifetime-owner-pause-dispose-and-a-safety-net)); `scripts/check.sh swift` printed no more warning sites than the baseline.

## 7. Privacy and hygiene

- 7.1 No secrets, tokens, credentials, keys or `.env` content.
- 7.2 No private repository names, paths or contents (the census candidate list stays outside Git); paths in docs and fixtures are made up.
- 7.3 Nothing outside the repo and its disposable temp directories was touched; no global Git config, no system settings.
- 7.4 New relative links and file paths in docs resolve; source IDs exist in `docs/sources.md`.

## 8. Result

Verdict: **approve**, **changes requested** (list the numbers that failed), or **stop and report** (a frozen file, a hard stop in the [charter](../swarm-charter.md), or a safety test that cannot pass).

The reviewer does not merge, does not approve its own PR, and does not treat a green CI run as an answer to sections 2 and 4.

# Standards

**STATUS: APPROVED 2026-12-09 (tenets and checklist); the guide is approved as reference; `rust-notes.md` is still a draft stub.** Written 2026-12-08 at the owner's request: "a good steering and guidance document for this repo on Swift macOS development: patterns, recommendations, pitfalls, so we ensure we do the best Swift development we can and conform to standards; and set a core tenet of standards for the project and apps so we keep them as guideposts." On 2026-12-09 the owner approved the 16 tenets, confirmed tenet 10 as a rule and made the checklist required reading (see the [brief](../brief.md#2026-12-09-owner-approves-the-core-tenets-and-the-review-checklist)). The existing rules in [AGENTS.md](../../AGENTS.md), the [swarm charter](../swarm-charter.md) and [CONTRIBUTING.md](../../CONTRIBUTING.md) stay in force and win on any conflict.

## The files

| File | What it is | Read it when |
|---|---|---|
| [core-tenets.md](core-tenets.md) (approved) | Sixteen short guideposts for the project and the apps, each with what it means in practice and a real example from our history. | Before any design or safety decision; when two choices look equal. |
| [swift-macos-guide.md](swift-macos-guide.md) (approved as reference) | How we write Swift for the `app/` package: concurrency, SwiftUI on macOS, the daemon client, errors, resources, accessibility, signing, launchd, testing, pitfalls we hit, and a checklist before a UI PR. Apple-platform claims are labelled `[verified: link]`, `[inferred]` or `[unverified]`. | Before you touch anything under `app/`. |
| [review-checklist.md](review-checklist.md) (approved, required reading) | One page of numbered yes/no checks for the author and the reviewer of every PR. | Before opening a PR and before approving one. |
| [rust-notes.md](rust-notes.md) | A stub of the Rust conventions that can be read from the code today. Brief, grow later. | Before you touch `crates/`. |

## How the standards are used

1. **Workers** read the tenets and the checklist before they start (the checklist is **required reading in every worker brief**, owner decision 2026-12-09), and the Swift guide before any `app/` change. They put the checklist result in the PR body.
2. **Reviewers** (people and the native reviewer) check each PR against [review-checklist.md](review-checklist.md) and quote the number of any line that fails; the checklist is **quoted in reviewer prompts**.
3. **The owner** approves, edits or drops tenets. The 16 tenets are approved (2026-12-09); the guide's open recommendations (marked RECOMMENDATION) stay open until the owner decides each. A change to a tenet is recorded as a dated line in [the brief](../brief.md), as any other owner decision is.
4. **When the code and a standard disagree**, the code is not automatically right. Either the code is fixed, or the standard is changed by a decision; a worker does not quietly follow one and ignore the other. Gaps found while writing these files are listed in the guide (section 9 and the pitfalls table) as issues to file, not fixed in the docs PR.
5. **Evidence labels** from the charter apply to every claim in these files: [measured], [modeled], [inferred], [unverified].

## What is not in here

No lint or formatter configuration, and no CI change. The guide only recommends a tool and says "do not add it to CI" without the owner's decision. Nothing here is signed, notarized or published.

## Keeping it current

- A PR that changes how something in the guide works updates the guide in the same PR (one place).
- When an incident teaches a rule, add a row to the guide's pitfalls table with the issue or PR number.
- Re-check each `[verified: ...]` link when the minimum macOS version or the Xcode version changes; Apple's pages move.

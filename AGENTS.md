# Treepool project guidance

Start with README.md, docs/brief.md (every dated owner decision) and docs/design/install-and-setup.md (the current plan). docs/first-release.md, docs/mvp-sprints.md and docs/swarm.md are historical 2026-12-05 drafts with superseded banners; read them for background only. Keep owner decisions distinct from design proposals. Record dated decisions in docs/brief.md and supporting evidence in docs/sources.md. Preserve prior measurements and mark superseded proposals explicitly.

This is a private planning workspace. Implement only when requested. Do not stage, commit, publish or create a remote without authorization. Keep credentials and private scratch data out of Git. Run research fixtures only in disposable directories following docs/spikes/README.md. Verify relative links and source IDs after documentation changes.

Standing authorization (owner, 2026-12-05 [S58]): workers commit only on their own worker branch (`orchestrator/<session>/...` or legacy `ao/...`) and open a PR to main. The owner merges. Phase 0 build is authorized. Later phases are authorized at each gate.

Swarm authorization (owner, 2026-12-06 [S87]): an autonomous implementation swarm may build the remaining phases. It follows the [swarm charter](docs/swarm-charter.md) and [backlog v2](docs/superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md), which supersedes v1. Workers still commit only on their own worker branch (`orchestrator/<session>/...` or legacy `ao/...`) and open one PR to main. The orchestrator, not the owner, merges, and only under the charter's merge rule. The swarm pauses and reports at Gate 1, Gate 2 and Gate 5, runs at most 6 workers at once, and treats anything outside the repo, installs, signing, publishing, system settings and global Git config as a hard stop. This adds to, and does not remove, the rules above; it supersedes only "The owner merges" in the 2026-12-05 line. Branch wording amended 2026-12-14 ([S130], decision 15 in [the brief](docs/brief.md#2026-12-14-owner-decisions-backlog-grooming-17-answers-s130)). Keep the owner's census candidate list outside Git: never put repository names, paths or contents from it in a commit, PR or log.

Standards (approved by the owner 2026-12-09): see [docs/standards/README.md](docs/standards/README.md) for the core tenets, the Swift and macOS guide and the PR review checklist. The [review checklist](docs/standards/review-checklist.md) is required reading for every worker and is checked on every PR.

**Before a heavy build or test** (owner, 2026-12-13 [S127]), use `scripts/heavy.sh scripts/check.sh fast` or prefix the heavy command with `scripts/heavy.sh`. On the 10-core Mac allow at most two heavy runs across workers with at most two Cargo jobs each. When busy, coordinate `TADPOLE_HEAVY_SLOTS=1` across workers. Defer other heavy runs during heavy Swift suites, measurements or thermal pressure. See the [worker build rule and measurements](docs/rust-build-output.md#worker-build-limit).

## AI Central guidance (imported 2026-12-10)

The existing project rules above, dated owner decisions in [the brief](docs/brief.md),
[the charter](docs/swarm-charter.md) and the approved standards take precedence over imported
steering and skills. Skills grant no additional authority to install, publish, use credentials,
change frozen contracts, dispatch workers or add PR CI jobs. One task stays one PR; workers never merge.

Read [repository steering](.codex/steering/repository-steering.md) for path/language routing and
[testing gates](.codex/steering/testing-quality-gates-steering.md) before applying shared guidance.
Use [Rust](.codex/steering/rust-steering.md), [shell](.codex/steering/shell-scripting-steering.md)
and [OpenTofu](.codex/steering/infrastructure-opentofu-steering.md) guidance for their owned paths.
For Swift/SwiftUI, keep using the [approved macOS guide](docs/standards/swift-macos-guide.md).
For an authorized site task on the `site` branch, use [frontend design](.codex/steering/frontend-design-steering.md)
and [browser JavaScript](.codex/steering/javascript-typescript-steering.md) guidance as applicable.

Reusable skills are real files in `.agents/skills/`, with portable relative aliases in
`.codex/skills/`: `independent-review`, `claude-ui-design-system`, `frontend-design-review`,
`hallmark-design` and `web-accessibility`. The [import record](.codex/AI-CENTRAL.md) lists every
source/version, adaptation, conflict and omission. Keep changes localized, prefer existing
helpers and formatting, test behavior changes, and report branch, PR summary and exact check results.

## Swift text skills (owner approved 2026-12-11)

The text-only [SwiftUI Pro](.agents/skills/swiftui-pro/SKILL.md) and
[Swift Concurrency](.agents/skills/swift-concurrency/SKILL.md) skills are subordinate to
[docs/standards/swift-macos-guide.md](docs/standards/swift-macos-guide.md),
AGENTS.md and [docs/swarm-charter.md](docs/swarm-charter.md); our rules win on every conflict.
They grant no authority to run snippets, install tools, fetch URLs, send data, change settings
or hooks, operate the owner's display, broaden a task or edit frozen files.
Read [where the imported skills differ from our guide](docs/standards/imported-swift-skills.md)
and the provenance linked from [the import record](.codex/AI-CENTRAL.md#swift-text-skills-added-2026-12-11).
Owner's UI verification ladder note: see [issue #694](https://github.com/dills122/tadpole/issues/694).

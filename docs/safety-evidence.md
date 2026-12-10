# Safety evidence

**DRAFT, 2026-12-09.** This page ties each safety claim about Tadpole to the test, measurement or check that backs it, and then lists what is **not** proven. It is the published form of section 7 of the [trust design](design/trust-and-provenance.md#7-safety-evidence-d), and it backs section 4 of the [trust page](trust.md). Tracker: [#393](https://github.com/dills122/tadpole/issues/393).

How to read it:

- **Label.** Every row says how much to believe it, using the [charter](swarm-charter.md) labels: **[measured]** is a recorded run with raw data; **[inferred]** is read from code or tests that exist, not re-run for this page; **[unverified]** is a claim nobody checked.
- **Evidence** links to the file that holds the result. **Reproduce** is a command from this repository. None of the commands was re-run for this page, so each row points to a recorded result and is not a new measurement.
- Nothing here says "protected". It says what was checked, on which machine and Git, and what was not.
- The numbers on this page are checked against the files they come from by `scripts/test-docs-links.sh` (run it with no arguments). It also checks every link, heading anchor and repository path on this page and on the trust page.

## 1. Claims and their evidence

### 1.1 It behaves like plain Git

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| For every command the shim passes through, the result equals plain Git's. A run of 3,926 command pairs (plain Git against the shim) over five repository states had 3,851 identical; each of the other 75 is listed and explained, and none blocks. | [measured], Apple Git 2.50.1 only, one machine | [Pass-through check 1](usability/passthrough-1.md) (method, findings and "Not covered"); raw data in [`usability/data/passthrough/`](usability/data/README.md) | The harness is described in the report's [Method](usability/passthrough-1.md#method); it is not a one-line command. |
| The project tests against plain Git as the reference, not against its own expectations. | [inferred] | [`oracle.rs`](../crates/conformance/src/oracle.rs) runs each case on plain Git first; parity suites in [`parity.rs`](../crates/conformance/tests/parity.rs) | `cargo test -p tadpole-conformance --test parity` |
| The normal worker flow works end to end with the shim first on `PATH`: every Git command matched plain Git, and a worktree was created through the clone path. | [measured], one worktree on one machine | [Dogfood trial 1](usability/dogfood-trial-1.md) (three differences, accepted by the owner and listed there) | Not repeatable by one command; the trial's steps are in the report. |

### 1.2 It fails open

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| If the shim cannot do its job (config missing, pinned Git gone, odd flag) it runs the next real `git` unchanged, and only with no Git at all does it exit 127. | [inferred] (the tests exist; not re-run here) | [`fallback.rs`](../crates/git-shim/src/fallback.rs); the `fail_open_*` tests in [`shim.rs`](../crates/git-shim/tests/shim.rs); [alpha guide, gap 8](alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha). The earlier "fail closed" finding (P4 in the pass-through check) is superseded and kept as measured. | `cargo test -p tadpole-git-shim --test shim fail_open` |
| Repositories with submodules, LFS, filters or a `post-checkout` hook are handed to plain Git. | [measured] for what the shim delegated in the pass-through run | Finding F2 in [pass-through check 1](usability/passthrough-1.md#findings); [alpha guide](alpha.md) | See the report. |

### 1.3 A failed creation loses nothing

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| Creating a worktree writes its intent to a journal before each step, and a creation killed at every step is recovered in place or rolled back. | [inferred] (tests exist; run in CI) | [`journal.rs`](../crates/core/src/clone/journal.rs); the kill-at-every-step test in [`recovery.rs`](../crates/core/src/clone/recovery.rs); [clone engine and journal](architecture/04-clone-engine-and-journal.md) | `cargo test -p tadpole-core a_creation_killed_at_every_step` |
| **Known open failure:** during the dogfood trial one creation in about 12 failed and left a half-built worktree. | [measured] once; diagnosis open | [#262](https://github.com/dills122/tadpole/issues/262); [design, section 7](design/trust-and-provenance.md#7-safety-evidence-d) | n/a |

### 1.4 Normal removal never deletes what it cannot prove is safe (force removal is the exception you confirm)

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| The removal engine re-reads everything just before acting and refuses the main checkout, locked worktrees, worktrees in use or changed recently, dirty or untracked files, unmerged branches, detached HEADs, secret-looking ignored files, a repository or worktree inside an ignored directory (audit A F1) and any check that could not run. Unknown is never "yes". | [inferred] (rules and their tests read; not re-run here) | [`remove.rs`](../crates/daemon/src/remove.rs) (header and tests); scenario S12 in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) <!-- legacy-name: the link target is a historical file whose name is kept --> | `cargo test -p tadpole-daemon remove` |
| Git's own refusal is a second guard: normal removal and cleanup run `git worktree remove` without `--force`, and the normal engine never escalates. (Force removal, the next row, is the one path that passes `--force`.) | [inferred] | The test `git_itself_refuses_a_dirty_worktree_and_the_engine_never_escalates` in [`remove.rs`](../crates/daemon/src/remove.rs) | `cargo test -p tadpole-daemon git_itself_refuses` |
| Force removal is a separate path in the app, one worktree at a time, after the user types the full path. It runs `git worktree remove --force`, so it does delete uncommitted changes, untracked and ignored files, nested repositories and the worktree of an unmerged branch (the branch stays). It never overrides the hard blocks: main checkout, locked, in use, missing or unreadable, and any check that could not run. | [inferred] | [`force.rs`](../crates/daemon/src/force.rs) | `cargo test -p tadpole-daemon force` |
| No removal of an existing worktree happens without a confirmation from the client. | [inferred] from reading the callers; **no test scans for it** | [Design 5.2, item 3](design/trust-and-provenance.md#52-what-tadpole-reads-writes-runs-and-deletes) | n/a |

### 1.5 It does not use the network

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| The shipped programs and the app hold no network client, and Tadpole starts no Git command that contacts a remote. | [measured] by `grep` and `cargo tree` on 2026-12-09; the script makes it repeatable | [Design 5.1](design/trust-and-provenance.md#51-no-network-calls-no-telemetry); [tenet 10](standards/core-tenets.md) | `scripts/audit-no-network.sh` |

### 1.6 Numbers are labelled, and the tests stay off your machine

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| "Space freed" figures are shown as estimates, with a Time Machine caveat. | [inferred]; the real-snapshot test never ran, see section 2 | [tenet 7](standards/core-tenets.md); [ui-6](usability/ui-6/README.md); [E7 evidence](gates/evidence/e7.md) | n/a |
| Tests never touch a user's machine (no real login item, no live service). | [inferred] | [tenet 15](standards/core-tenets.md); the guard comments in [`LoginItem.swift`](../app/Sources/Settings/LoginItem.swift) | n/a |

### 1.7 What the measurements say about the saving, and how changes are gated

| Claim | Label | Evidence | Reproduce |
|---|---|---|---|
| The saving and the speed were measured, and the misses are kept: Gate 1 does not pass as written, because line 2 (creation latency) is missed. | [measured], honest misses kept | [Gates and evidence](gates/README.md); [Gate 1](gates/gate-1.md) | See the gate files. |
| Changes are gated by CI and a written merge rule. | [inferred] process; CI runs are public on GitHub | [CI](ci.md); [swarm charter, section 4](swarm-charter.md) | n/a |

## 2. What we have NOT proven

Each item is also said on the [trust page](trust.md#4-why-believe-it-is-safe-and-what-is-not-proven).

- **No third-party audit.** No security audit or penetration test, and no human outside the project has reviewed the code [unverified; the owner can say otherwise].
- **It is an alpha**, for macOS on Apple silicon with APFS. The first signed release does not exist yet.
- **Git coverage is narrow.** Only Apple Git 2.50.1 was compared. No real interactive session (an editor, `rebase -i`, `add -p`), no real network remote and no keychain was compared ([pass-through check, Not covered](usability/passthrough-1.md#not-covered)). Repositories with submodules, LFS, filters or some hooks go to plain Git, so Tadpole neither helps nor changes anything there.
- **A lost-write window in removal.** A process can start using a worktree between the engine's last check and `git worktree remove`. Git's refusal covers files it can see (tracked changes, untracked files, locks); an open file or a working directory is not something Git checks. This is the engine's own "Known limits" ([`remove.rs`](../crates/daemon/src/remove.rs)).
- **Ignored files go with the worktree.** Names that look like secrets, a repository or worktree inside an ignored directory, and anything the bounded look inside ignored directories could not check hold a removal back; other ignored data (a local database, say) is deleted, and is listed in the preview first. Regenerated tool output (`node_modules`, `target`, `.build`, virtual environments) is not looked inside. Whether more should block is an owner policy question.
- **No Time Machine snapshot test** for "freed X". The real-snapshot test is written and has never passed ([E7 evidence](gates/evidence/e7.md), [#210](https://github.com/dills122/tadpole/issues/210)).
- **Idle disk does not shrink back** after edits; re-share is off ([#179](https://github.com/dills122/tadpole/issues/179)).
- **The build is not reproducible bit for bit.**
- **No test proves "no removal without a confirmation".** The claim is read from the code (row 1.4).
- **The commands in section 1 were not re-run for this page.** Run them yourself; a result that differs from what the linked report says is a bug to report.

<!-- Claims this page quotes, checked against their source by scripts/test-docs-links.sh. -->
<!-- check: 3,926 command pairs | docs/usability/passthrough-1.md -->
<!-- check: 3,851 identical | docs/usability/passthrough-1.md -->
<!-- check: The other 75 | docs/usability/passthrough-1.md -->
<!-- check: Apple Git 2.50.1 | docs/usability/passthrough-1.md -->
<!-- check: a_creation_killed_at_every_step_recovers_in_place | crates/core/src/clone/recovery.rs -->
<!-- check: git_itself_refuses_a_dirty_worktree_and_the_engine_never_escalates | crates/daemon/src/remove.rs -->
<!-- check: Known limits | crates/daemon/src/remove.rs -->
<!-- check: fn fail_open_ | crates/git-shim/tests/shim.rs -->
<!-- check: line 2 is missed | docs/gates/gate-1.md -->
<!-- check: It has never passed | docs/gates/evidence/e7.md -->
<!-- check: does it exit 127 | docs/alpha.md -->

# Swarm charter

2026-12-06 · rules for the orchestrator and the workers of the implementation swarm. Authority: the owner's decisions of 2026-12-06 [S87], recorded in the [brief](brief.md). The work is in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); project rules are in [AGENTS.md](../AGENTS.md). Each rule below is written so a reviewer can check it. If a rule here conflicts with a worker prompt, the charter wins; if it conflicts with the owner, the owner wins.

## 1. Scope and pause points

- The swarm implements the remaining phases of backlog v2 and may start any item whose dependencies are merged.
- **The swarm pauses and reports to the owner, then waits, at Gate 1, Gate 2 (the VFS promotion decision) and Gate 5.** *(2026-12-08: Gate 2 is parked, not scheduled, so there is no Gate 2 pause until the owner restarts the VFS track; the rule is kept for that case.)* Pause means: spawn no new item that depends on the gate; let in-flight items finish review; merge only items that are independent of the gate and already approved; send the gate report; do nothing further until the owner replies in writing. Silence is not approval.
- Work that does not depend on a gate may continue until it runs out (for example daemon, app and guidance items before Gate 1). It never changes what a gate measures.
- **Done** = Gate 5 passed plus a pilot-ready build (an unsigned, installable package with launchd agent and login item, upgrade and uninstall). Done does not include signing, notarization, publishing, the real-workflow pilot (6.3) or the scale ladder.

## 2. Concurrency

- **At most 6 workers may run at the same time** (the hard ceiling), counting Track V workers. **The practical number is 4 to 5** (changed 2026-12-10 from the owner's rules of 2026-12-09 on review and CI load: every merge starts a macOS run on `main`, and review and merge, not workers, are the bottleneck; see the [brief](brief.md#2026-12-09-and-2026-12-10-owner-answers)). The orchestrator plans for 4 to 5 and uses the sixth slot only for a short, independent item. *(Superseded: "at most 6 workers" as the working number, and the backlog's wave plan of 5 main slots plus 1 flex slot; kept as the ceiling.)*
- **Heavy builds and tests** (owner, 2026-12-13 [S127]) have a separate limit. On the 10-core Mac run at most two at a time across workers with `scripts/heavy.sh` and at most two Cargo jobs each. Coordinate one slot when busy. Defer other heavy runs during a full Swift suite, a measurement or thermal pressure. See the [worker build rule and measurements](rust-build-output.md#worker-build-limit).
- There is no heartbeat. The orchestrator acts when a worker reports, when CI changes, or when the owner writes. A worker that has nothing to report does not ping.

## 3. Spawn rules

1. **One item per worker.** The prompt names the item id from backlog v2.
2. **Owned paths.** The prompt copies the item's **Owns** list. A worker edits nothing else, except the path exemption in backlog v2 (a one-line `pub mod` registration, a dependency in the item's own crate manifest).
3. **Never two workers on one path.** Before spawning, the orchestrator checks the owned paths of every running worker. An overlap blocks the spawn.
4. **Review focus is pinned in the prompt**: the numbered lines from backlog v1 (1 to 5) and v2 (6 to 10) that the item pins, copied verbatim.
5. The prompt also carries: the item's tests and **Done check**, the evidence rules (section 7), the data rules (section 8), and the hard stops (section 6).
6. A worker never uses the runtime's built-in subagent tools and never spawns workers. Extra help is requested from the orchestrator.
7. The worker rules in backlog v2 (Section 8) apply to every worker.

## 4. Merge rule

The orchestrator merges a PR **only when all of these hold**; it records each check in the merge note:

1. The native review **approved the exact head commit** being merged (a later push resets this).
2. CI is **green** on that head.
3. The diff touches **only the item's owned paths** (plus the path exemption). The orchestrator checks the file list, not the description.
4. **No frozen file is touched**: `crates/core/src/backend.rs`, `crates/core/src/types.rs`, `api/schema.json`, `api/golden/*`, and any file the owner names frozen at a later gate. **Frozen contracts change only at a gate, through a change request the owner approves.** The one planned change is D3c at Gate 1 (backlog v2). Decision 6 says only that the change happens at Gate 1; it does not name the types. **The owner approves the exact types in writing before D3c starts**; the orchestrator never writes the types and treats decision 6 as sufficient. With that written approval, W4 is an approved gate window for this one change, and merging D3c is allowed in it. A D3c PR whose types differ from the approved ones is not mergeable.
5. For items with numbers: the evidence file and raw data are in the diff (section 7).
6. The PR is not paused by a gate (section 1) and no hard stop (section 6) is open. The one exception is the self-mend fix PR, which merges while hard stop 1 is open (section 6, self-mend exception).

7. **HIGH RISK pull requests get two independent reviews (owner rule, 2026-12-09, restated 2026-12-10).** A PR whose body says HIGH RISK needs the native review to approve the exact head, **and** a second independent review by the other model family (Claude Code with `claude-opus-5-5`, or Codex with `gpt-6.1-sol` at high effort, whichever the first reviewer was not), run after the native approval and on the same head. The worker reads the second review's comments and fixes what it finds before it reports done. Both reviews are internal: neither is a GitHub approval, and neither replaces the gate reviews of section 5. No Grok model or harness is ever used for a review, an implementation or a fallback.

Workers never merge. The orchestrator never merges its own edits; documentation-only orchestrator edits go through the same PR and review path. Merging does not authorize the next gate: gates need the owner.

## 5. Independent review at each gate

At Gate 1, Gate 2 and Gate 5, before the gate report, the orchestrator runs an independent review of the **integrated code** on the gate's frozen commit:

- **Four reviewers**: two Claude Code and two Codex, each with one of the two lenses used for the design review: **A**, storage correctness and safety; **B**, scaling, measurement honesty and product feasibility.
- Each reviewer is **read-only** (no edits, no builds that write outside a temp directory, no installs), reads the frozen commit, and writes **one report**. Reports are kept, with a short list of findings and what each reviewer ran or did not run.
- Their findings are summarized in the gate report with disagreements shown side by side. Blockers named by any reviewer are listed even if the others disagree. The orchestrator does not resolve a disagreement about safety in the code's favour.

## 6. Hard stops

A hard stop **pauses the whole swarm**: no new spawns, no merges, in-flight workers told to stop at a safe point. The orchestrator reports to the owner immediately (section 9) and waits. Hard stops:

1. **Red CI on main.** It stops new feature merges and spawns. The only way past it is the self-mend exception below.
2. **Any lost-write or safety test fails**, on any branch that is a candidate for merge or on main.
3. A worker reports that **an acceptance test cannot pass**.
4. A **frozen-contract change request** (section 4, rule 4) outside an approved gate window, or any frozen-file edit that is not the owner-approved D3c change.
5. Anything **outside the repository**, or requiring **an install**, **signing**, **publishing**, **sandbox-off beyond the approved V.1 mount commands**, **system settings** or **global Git config**. Examples: `sudo`, `purge`, editing System Settings, installing macFUSE or an FSKit extension, `git config --global`, pushing to another remote, publishing an artifact.
6. **Two review rejections on one item.**
7. A worker is **unresponsive after the interrupt procedure**: the orchestrator sends an interrupt, waits a stated time (default 15 minutes), sends a second, and if there is still no reply, stops that worker and reports.
8. **The owner's stop.**

The approved exception: V.1 loopback NFS mounts in disposable directories, with sandbox-off limited to those mount commands as already approved by the owner (2026-12-05, [S86]); V.1 itself resumes only after the owner confirms the Network Volumes privacy approval (decision 7).

### Self-mend exception (red CI on main)

Owner decision, 2026-12-06 [S88]. The orchestrator may fix a red main **without asking** only when **all four** of these hold:

1. The cause is **identified from the CI log**.
2. It **reproduces locally**.
3. The fix is **small**. Guideline: a few lines in one or two files inside an owning item's paths, and no frozen file (section 4, rule 4).
4. The break is **one of**: a lint or format failure; a lockfile or mod-line conflict; a merge-order conflict between two merged PRs; a broken doc link; a build break from an obviously missing import or rename.

Procedure:

- The orchestrator **never edits code itself**. It spawns **one** worker to make the fix.
- The fix is a normal PR: native review approves the exact head, CI is green on that head, the orchestrator merges (section 4). It then **verifies that main is green**.
- **No other merge** happens while main is red. The fix PR is the only one. In-flight workers are not told to stop, but their PRs wait for green main.
- **Suspected flake**: rerun once. If it passes, record it as a tracked item and do not loop. If it fails again, it is not a flake; apply the four conditions above.
- **Limit**: two failed fix attempts means stop and ask (hard stop 1 applies in full).
- **Report**: for a self-mend the immediate hard-stop report (above) is replaced by one factual line to the owner after the fix: what broke, the cause, the PR.

**Always stop and ask** (hard stop 1 applies in full) for:

- a failing correctness, safety, parity, S1 to S12 or lost-write test (hard stop 2 also applies to a lost-write or safety test);
- any failure whose cause is not understood;
- a failure that happens only on the runner;
- anything needing a frozen-file change or a CI workflow change;
- anything touching data safety;
- any break that is not on the list in condition 4.

## 7. Evidence rules

- **Label every number**: [measured] (a committed or PR-recorded run), [reviewer-measured], [worker-reported] (reported, not re-run), [modeled] (arithmetic on stated inputs), [inferred], [unverified], [PROPOSED].
- **Never weaken a test** to make it pass. A test that cannot pass is a hard stop (section 6, rule 3).
- **Never invent a number.** A missing measurement is written as missing.
- **Raw data is committed** for any number used at a gate: `docs/gates/data/<id>/`. Evidence files go in `docs/gates/evidence/<id>.md`. A claim without raw data is [worker-reported].
- Numeric pass lines are fixed before the run and are not changed afterwards; a miss is a result.
- Say what ran and what did not, with the setup (host, OS, tool versions, image, concurrency, cache state, number of pairs). Earlier measurements are preserved and marked superseded, not deleted.
- Observer-on correctness runs and observer-off timing runs are separate.

## 8. Data rules

- No private repository contents, names or paths in logs, reports or committed docs. Census results use class labels and numbers (R1, R2, …) and aggregates only (bytes, counts, timings).
- The owner's census candidate list is kept **outside Git**. The orchestrator holds it; a PR never contains names or paths from it. Before merging an E0 or Gate 1 PR the orchestrator greps the diff against the list.
- Originals are never modified, built in or given worktrees. Experiments that create worktrees, install or build run on **disposable copies** (a fresh `git clone` into a temp directory, preferably on an isolated APFS image), deleted afterwards. No `.env`, credentials or untracked private files are copied.
- Research fixtures run only in disposable directories ([spikes/README.md](spikes/README.md)). No credentials or private scratch data in Git.

## 9. Reporting

- **When**: at each gate; at each hard stop; whenever an owner decision is needed; when "done" is reached; and, after each self-mend (section 6), one factual line. Nothing else needs an owner message.
- **Form**: short and factual. State, in this order: what happened, what was verified and how, what was **not** verified, what the owner must decide, and what the swarm will do next. Link evidence files; do not paste data.
- Say plainly if a test failed, a step was skipped, or a number is [worker-reported]. Do not hedge a verified result.
- A gate report also carries: the pass lines with pass or miss and raw data paths, the four reviewers' findings, open risks, and the decision requested.

## 10. What is human-only

The swarm never does these; each needs the owner or a person:

- **Apple Developer account decisions** (Q4, signing and notarization) and whether Treepool is sold or bundled (Q5).
- **The Network Volumes privacy approval** (the owner performs it in System Settings; V.1 resumes after the owner confirms).
- **The real-workflow pilot (6.3)**, which needs the owner's machine and agents.
- **Signing, notarization and publishing** of any build or artifact.
- Confirming the final census list; enabling re-share or adoption by default; approving the exact types of a frozen-contract change (D3c) and any later one; approving a gate.

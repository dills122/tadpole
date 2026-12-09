# Use cases and evaluation matrix

2026-12-05 · S3 relabelled 2026-12-06 [S87] · Source [S51, S55, S56] · Defines what every backend and release is judged against. Numeric thresholds are provisional and fixed before each run, never after.

## The four use cases

| ID | Use case | In the owner's words | What must be true |
|---|---|---|---|
| UC1 | **Plain Git worktree flows** | Normal `git worktree` use, with disk savings like pnpm gives node dependencies | Git behaves identically. The developer notices nothing except free disk |
| UC2 | **Agent swarm on one repo** | A harness runs about ten agents at once, each in its own worktree. Agents edit the same files in different worktrees | Isolation, no lost write, burst creation works, no agent is slowed or blocked |
| UC3 | **Accumulation over time** | Agent flows and agent-built apps create many worktrees over weeks | Disk growth follows distinct data, not worktree count. Idle and finished worktrees are reclaimed safely |
| UC4 | **Management and source of truth** | The app is where we see every repo and worktree and decide what to reclaim | Inventory matches Git exactly. Space numbers are honest. Cleanup is conservative and reversible where possible |

Assumption for UC2: "same repo and files" means separate worktrees containing the same paths, each with private edits. Several processes writing in one worktree (an agent plus its build and a formatter) is a required correctness case inside UC2.

## Scenarios

| Scenario | Use case | Description | Main checks |
|---|---|---|---|
| S1 Manual flow | UC1 | add, edit, stage, commit, switch, merge, rebase, remove with ordinary Git | Bytes, index, status, diff, hooks and exit codes equal plain Git at every step |
| S2 Restore and rewrite | UC1, UC3 | Edit, stage, save again by atomic rename, restore from the index ([lifecycle.md](lifecycle.md)) | Git-visible equality. Disk returns toward baseline after idle |
| S3 Burst creation | UC2 | Ten worktrees requested within a second at one or several revisions while main moves | **Relabelled 2026-12-06 (see below): no worse than plain Git, flagged Pending until complete.** One lock-free winner per source, no leak between worktrees, nothing a Tadpole step writes replaces another process's file or index. *Superseded wording:* "All appear complete, no half-built tree" |
| S4 Conflicting edits | UC2 | Ten agents edit overlapping files, stage and commit independently | Every edit stays private to its worktree. Commits match plain Git |
| S5 Parallel writers | UC2 | In one worktree an editor, build and formatter write at once, including atomic saves and mmap writers | No lost or torn write. Open handles keep working |
| S6 Build-heavy | UC2, UC3 | Real build per worktree with shared compiler cache | Build output correct, no stale artifact, generated files stay private |
| S7 Long accumulation | UC3 | Create, work and finish hundreds of worktrees over a compressed timeline, some left idle, some dirty, some locked | Disk growth curve vs worktree count. Idle re-share and cleanup reclaim measured, not estimated |
| S8 Service failure | UC2, UC3 | Kill the service during creation, adoption, re-share, write and collection. Restart twice | No lost acknowledged edit, no duplicate enrollment, workspaces still readable |
| S9 Adopt and leave | UC3, UC4 | Adopt busy existing worktrees later. Pause, remove repo from app, uninstall | Untouched when uncertain. Ordinary Git resumes with original index and files |
| S10 Inventory truth | UC4 | Create, remove and move worktrees through Git, the shim and by hand, including offline volume | App list equals `git worktree list` plus unmanaged entries. Missing path is never treated as deleted |
| S11 Space truth | UC4 | Compare shown shared, private, reclaimable against measured volume deltas | Estimate error bounded. Reclaimed is reported separately from pending |
| S12 Cleanup safety | UC4 | Integrated, pushed-only, squash-merged, dirty, locked, busy and resumed-activity worktrees | Only confirmed ready items are selectable. Recheck withdraws changed ones. Force is single-item |

## S3 relabelled 2026-12-06 (E20 decision rule)

Owner decision D1 (decided 2026-12-06 [S87]) set a rule: adopt a hidden creation path (build out of sight, then `git worktree move` into place) if it stays safe across interruption **and** keeps creation latency at 2,000 files within the Gate 1 line; otherwise relabel S3. Item E20 measured both halves ([evidence](gates/evidence/e20.md)):

- **Interruption half: met** [measured]. The hidden-path prototype survived a kill at every journaled step (14 of 14 kill points); no worktree was visible under the final name until complete.
- **Latency half: not met** [measured]. At 2,000 files the prototype's creation median was 3,193 ms against a plain-Git median of 486 ms; the Gate 1 line for that Git median is 736 ms [modeled]. The in-place path misses the same line (3,158 ms), as did the code before E20 (3,299 ms): the miss is the clone path's existing cost, which E1 reconciles. Six paired images, shared host, load 3.7 to 4.0 before each timing.
- **Outcome: the hidden path is not adopted.** It stays in the code as an opt-in prototype (`Publication::Hidden`); the default is `Publication::InPlace`. A latency miss on the prototype is a result, not a reason to loosen the rule.

S3 therefore reads, in the wording the E20 evidence proposed: *Creation is no worse than plain Git: the worktree is visible to Git and to other tools from registration until it is complete, and Tadpole flags it Pending until then. Nothing a Tadpole step writes replaces a file or an index another process created in that window, which plain Git does not guarantee; if something is there, creation stops and says so.* The S3 results from item 1.8r are **Pending until complete** cases, not passes on the old "no half-built tree" wording ([evidence](gates/evidence/1.8r.md)).

The early-writer exposure itself is closed: an editor save or a staged index landing between registration and fill now survives and creation stops visibly. Plain Git has the same exposure [measured, 3 of 3 trials]: `git worktree add` overwrote an early editor save and reset an early staged index. The trace flip in the conformance suite (`half_built` policy) stays at `pending-until-complete`.

## Scale ladder

Run S3, S7 and S11 at 1, 10, 50 and 200 worktrees. UC2's target is 10 concurrent. UC3's target is the 200 end.

## Fixtures

Disposable, secret-free, generated by script. Small-file repo, large-asset repo, build-heavy repo (Go or Rust with real build), multi-revision history with a moving main, a repo with transforming attributes and one with submodules (both must fall back to plain Git). Run per [spikes/README.md](spikes/README.md).

## Backend comparison matrix

Every scenario is run against three arms with the same traces. Plain Git is the oracle for correctness and the baseline for cost.

| Arm | Purpose |
|---|---|
| Plain Git | Oracle and baseline |
| Clone backend (Track 1) | MVP path |
| VFS backend (Track V) | Promotion gate candidate |

Record per run: physical bytes over time, peak, byte-hours, creation latency, status and build time, CPU, correctness diffs, recovery result, bypass rate. Report ranges, not single numbers.

## Provisional acceptance by use case

| Use case | Release blocker | Targets chosen before the run |
|---|---|---|
| UC1 | Any silent Git difference | Time to first clean status vs plain Git |
| UC2 | Lost write, torn file, leaked edit, half-built worktree | Burst latency, agent slowdown, bypass rate |
| UC3 | Growth tracks worktree count, unsafe reclamation | Bytes per additional worktree, reclaim after idle |
| UC4 | Wrong inventory, unsafe deletion, misleading space | Estimate vs measured error, cleanup false-ready rate (must be zero) |

## Where each scenario is built

The backlog assigns every scenario a fixture work item in Phase 0 and a runner in the conformance suite. Phase gates in the plan cite scenario IDs, so a phase cannot close without its scenarios passing on the clone arm. The VFS promotion gate cites S3, S4, S5, S8 and S12 at the 10-worktree rung.

[MVP design](superpowers/specs/2026-12-05-treepool-mvp-design.md) · [First release](first-release.md) · [Sprint draft](mvp-sprints.md) <!-- legacy-name: the link target is a historical file whose name is kept -->

# MVP sprint plan · Shared storage for Git worktrees

> **Historical, superseded (marked 2026-12-08, fixes [#187](https://github.com/dills122/tadpole/issues/187)).** This is the 2026-12-05 draft sprint plan. It is no longer the plan. It leads with a virtual filesystem; since the owner's 2026-12-06 decisions the **clone backend** (APFS file clones, Git as the source of truth) is the MVP path and the virtual filesystem is a research track whose Gate 2 is **parked, not scheduled** (owner, 2026-12-08, [#192](https://github.com/dills122/tadpole/issues/192); there is no Gate 2 record). Its six sprints were replaced by the phased backlog, and Phase 0 and the swarm build were authorized ([AGENTS.md](../AGENTS.md), [S58], [S87]); implementation has happened, so "planning only" below is no longer true.
>
> **Where to read now.** The current plan is the [install and setup design](design/install-and-setup.md) and the [brief](brief.md) (every owner decision, dated). The [README](../README.md) is the short current summary; the [alpha guide](alpha.md) has the real status, known gaps and what to report; measured results and owner gate records are in [docs/gates](gates/README.md); every owner decision, dated, is in the [brief](brief.md); the build plan that superseded this file is [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); open work is in the GitHub milestones [Alpha polish](https://github.com/dills122/tadpole/milestone/1) and [Next features](https://github.com/dills122/tadpole/milestone/2). The text below is kept as the 2026-12-05 record and is not edited.

2026-12-05 · Draft for owner review [S50] · Planning only

The release is a background tray app that reduces duplicate storage throughout a worktree's life. A repository dashboard alone does not meet the release goal. The [first-release scope](first-release.md) governs behavior. [Owner decisions](sources.md) [S37, S41–S45, S48, S49] cover automatic sharing, enrollment, limits, cleanup and settings.

## Planning assumptions

- Start on one local Mac with APFS. Target Orchestrator with both agents, Claude Code CLI and direct Codex desktop. Verify each in the pilot. A missed route must be visible. Multi-platform launch would change the estimates.
- Lead with a virtual filesystem backed by a local, repository-scoped central store. Compare a native-file backend against the same lifecycle contract if necessary. The backend decision follows the first demo [S19, S30, S37].
- Six ordered sprint goals, each ending in a working demo. No staffing, sprint duration, delivery date or implementation stack assumed. Size the later work after the first proof. Split a sprint if its exit criteria exceed capacity.
- Quiet tray counts for routine events. Notify on low space or when action is needed. Detailed notification preferences, historical counters and session shortcuts can wait.
- Start with tracked-file sharing. Keep generated and ignored data private and measure its contribution. Decide after the first benchmark whether automatic deduplication of independently produced outputs is required for the pilot. Never copy arbitrary ignored directories or skip builds.

## Delivery sequence

| Sprint | Developer can demonstrate | Exit decision |
|---|---|---|
| 1 · Sharing through a restore | Start two isolated worktrees, edit one and watch identical bytes share again after a restore | Select a viable backend or continue the proof |
| 2 · Tray and enrollment | Opt in a project, start tasks normally, see all worktrees and coverage | Verify automatic management and honest reporting |
| 3 · Adoption and recovery | Let a busy worktree join later, restart the service and leave safely | Prove preservation before managing valuable data |
| 4 · Space and cleanup guidance | Understand disk growth, configure limits and see why each worktree is classified | Verify thresholds and conservative recommendations |
| 5 · Reviewed cleanup | Review and remove selected worktrees, including a separate force flow | Demonstrate protection against stale reviews and unintended loss |
| 6 · Pilot and release | Install, run real agent workflows, recover, export and uninstall | Decide release scope from measured savings, parity and coverage |

## Sprint 1 backlog

Use disposable fixtures only. Keep the file cases small enough to debug. Preserve logs with aggregate measurements, never user contents. Areas below name responsibilities, since no implementation repository or language has been chosen.

| ID | Work and dependency | Acceptance and verification |
|---|---|---|
| 1A | Test harness. No prerequisite. | Replay the [file lifecycle](lifecycle.md) with ordinary Git. Capture bytes, index, staged and unstaged diffs and physical allocation before and after restore. |
| 1B | Filesystem and store. After 1A. | Expose one pinned revision at two registered worktree paths. Read the same payload from each, verify one shared allocation and independent Git indexes. Record mount permissions and installation requirements. |
| 1C | Private writes. After 1B. | Edit in place, stage, save again via rename and restore from the index. Compare both worktrees against 1A after every step. |
| 1D | Automatic re-sharing. After 1C. | Independently save identical bytes. Verify physical reuse without a commit or manual cleanup. Resume writing during verification and prove the newer write survives. Measure delay to sharing and delay to reclamation separately. |
| 1E | Architecture decision. After 1D. | Repeat 20 edit/restore cycles. Demonstrate that duplicate payload allocation returns toward baseline after writers release and does not accumulate per cycle. Include seed, journal and cache costs. Stop and restart once with an unfinished edit. Record recovery, peak disk and latency. |

**Gate.** Require matching Git-visible results, measurable re-sharing and survival of acknowledged durable edits. Set a stabilization window and metadata allowance before measuring. If the proof fails, isolate the failed property and compare the alternative backend under the same conditions. Do not silently drop lifetime sharing or commit to a release date.

## Sprint 2 backlog

| ID | Work and dependency | Acceptance and verification |
|---|---|---|
| 2A | Tray, repository registry and local service. Can start alongside 1B. | Add a local folder, then a linked checkout of that repo. One enrollment appears. Close and reopen the UI and verify the service keeps running. |
| 2B | Repository inventory. After 2A. | Compare displayed paths and branches or detached revisions with Git registrations. Include main and unmanaged entries. An unavailable volume shows unknown coverage. |
| 2C | New-worktree integration. After 1E and 2B. | Create a branch and detached checkout through scoped launchers. Verify actual storage sharing, Git options and status. Bypass one launcher and confirm the miss appears. Leave global Git unchanged. |
| 2D | Pause and resume. After 2C. | Pause enrollment, create a worktree, resume and reconcile. Existing managed work stays usable. Existing worktrees awaiting safe adoption remain pending until Sprint 3. |

## Sprints 3–6 backlog

These are feature slices to split into implementation tickets after backend selection. Within each sprint follow row order unless a parallel path is noted.

| ID | Slice | Demo and verification |
|---|---|---|
| 3A | Safe adoption after 2D | Hold a writer open, show Pending, release it and verify quiet adoption at the same path. Compare staged, unstaged, ignored and untracked contents. Leave uncertain cases untouched. |
| 3B | Restart and interruption recovery | Interrupt publication, adoption and reclamation. Restart twice. Recover durable files and Git state without duplicate enrollment, lost edits or an empty mounted view. |
| 3C | Export and remove repository from app | Simulate insufficient space and a busy workspace. Retain service dependencies until export succeeds. Verify ordinary Git can resume with the original index and files. |
| 4A | Storage view and volume limits after 2C | Count shared data once. Separate private growth, estimated reclaimable and available bytes. Simulate low space with warning-only and optional limit. Decline new managed requests below the limit without stopping running tasks or silently falling back. |
| 4B | Idle setting and merge checks after 2B | Test 30 days, repo override and inheritance with a simulated clock. Compare a pushed-only branch, integrated branch, squash, stale remote and new checkout at an old commit. Show target, freshness and uncertainty. |
| 4C | Cleanup groups after 4A–4B | Show Current, Needs review and Ready to remove with reasons. Unknown activity, age alone, local files or unconfirmed integration cannot produce readiness. |
| 5A | Normal and bulk cleanup after 3C and 4C | Preview losses and combined reclaim estimate. Confirm, recheck and withdraw changed entries. Refuse protected or busy worktrees. Report each result. Verify branches and surviving shared data remain intact. |
| 5B | Force removal after 5A | Use disposable dirty fixtures. Separate single-item confirmation names the path and risks. Test cancellation, resumed activity and locks. Never auto-escalate or bulk-force. |
| 5C | External removal and collection | Remove a checkout through Git or a launcher. Reconcile and collect only unused data. Disconnect a volume and verify missing paths are never treated as deletion. |
| 6A | Packaging and recovery after 3C | Test install, permissions, service restart, upgrade and uninstall on a clean supported machine. Never strand dependent worktrees. |
| 6B | Launcher and workload pilot after 5C and 6A | Run both Orchestrator harnesses, Claude CLI and a real Codex desktop creation. Compare ordinary Git across large tracked and build-heavy projects. Test hooks, filters, switches and concurrent writers. Record bypasses, peak and retained disk, latency and recovery. |
| 6C | Release decision | Publish an internal support matrix and known limitations. Block release for silent Git differences, lost work, unsafe deletion or failure to demonstrate lifetime savings. Require owner approval of supported routes and measured tradeoffs. |

## Decisions at the right time

Before estimating, confirm target platforms, team capacity and sprint length. During Sprint 1 choose the backend and acceptable installation requirements. Before pilot choose representative projects and numerical disk and latency targets. Earlier benchmark hurdles were exploratory. No user approval of those numbers is implied.

Inventory and read-only cleanup guidance can progress alongside storage work. Destructive cleanup depends on recovery, safe adoption and classification. Pilot depends on all three. Each implementation slice needs separate build authorization under the repository workflow.

[Developer walkthrough](developer-walkthrough.md) · [Architecture](architecture.md) · [Experiments](study.md) · [Launcher evidence](launcher-check.md)

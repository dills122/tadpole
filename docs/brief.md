# Copy-on-write Git worktrees

Researching · 2026-12-05 · Decision owner is the project owner

## Current direction · 2026-12-05

The owner reopened the full design [S30]. How can ordinary Git worktrees keep disk growth close to the distinct data still in use throughout creation, editing, staging, builds, restores and removal? Explore a virtual filesystem, a managed store of checkout generations or file contents, and a combination. No architecture is selected.

Start with the [product overview and plan](overview.md). The owner requires automatic re-sharing once safe [S37]. Enrollment is settled [S41]. Existing worktrees join automatically once safe [S42]. Review the [Draft MVP sprint plan](mvp-sprints.md) alongside the [First-release tray app plan](first-release.md) [S45] and the [developer walkthrough](developer-walkthrough.md). The earlier restricted-helper recommendation is superseded.

## Earlier recommendation · 2026-12-05

Advance restricted reuse of tracked files to the planning swarm. Park the global store and universal Git replacement. The direct backend saved 79.2% of incremental mapped data on a large tracked-file workload, 18.6% on a small-file workload and 4.3% on a small Go build. Both tools failed checkout byte parity in some clean-looking worktrees. A selective proof delegated transformed paths to Git and kept an 8 MiB file shared [S17, S18, S19].

Next decide which representative workflows justify a restricted helper. Use the [feasibility study](study.md), [design and decision agenda](planning.md) and [reproducible experiments](spikes/README.md). The earlier entries below preserve the progression of the investigation. The latest recommendation supersedes their untested status and next actions. No product implementation or global installation.

## The decision

Can an existing tool give parallel coding agents isolated, full Git worktrees at substantially lower physical disk cost? If it can, is there a missing integration worth building?

The owner describes many concurrent checkouts with perhaps 5% or fewer files changed [S0]. That fraction is an estimate. The proposed experience is a pnpm-like shared store with private writes, while Git continues to own history, refs, staging, merges and worktree registration. No product implementation or installation in this round.

## Opening round

Budget one review of primary documentation and comparable tools. Stop when we have a credible baseline, a safe sharing mechanism and a test that could rule out custom development. See the [source register](sources.md).

| Option | Documented behavior | Implication for this workflow |
| --- | --- | --- |
| Ordinary linked worktrees [S1] | Git shares the object database and most refs. Each worktree has its own HEAD and index. | Keep as the baseline. The opportunity is in checked-out files and locally generated data. |
| Native file clones [S2, S4, S7] | Files have independent identities and share data blocks. git-cow-worktree registers with Git using `--no-checkout` and reuses matching paths. git-worktree-apfs also targets macOS. | Try reuse from an existing checkout first. Directory entries and index costs remain. Check volume support and fail visibly or offer an ordinary checkout. |
| Central checkout [S3] | git-cow maintains an extra checkout and can seed ignored directories. | Closest analogue to the proposed store. Count its cold cost and audit what it imports. Ignored folders can contain private files or incompatible outputs. |
| Mounted view [S5] | Linux OverlayFS combines lower and upper layers, copies up on write access and records deletions. | Closer to literal lazy copying. Requires a stable base, mount lifecycle and crash recovery. Consider if native clones cannot serve the target host or file enumeration dominates. |

## Design constraints inferred from the evidence

A hard link shares the writable file itself. An in-place write can reach every sibling before a watcher reacts. A symlink redirects writes and changes the file type Git sees. Native clones give each checkout an ordinary file immediately and defer allocation of divergent data. They do not defer reads or guarantee that later Git rewrites re-share identical bytes.

If a store proves necessary, start with a clean per-repository checkout pinned to a commit. Never serve a live moving main branch. A blob ID alone cannot identify working bytes across path-specific filters, encodings and line endings [S6]. Delegate uncertain paths to Git. Keep ignored files private by default. Git worktrees share repository state and provide no security boundary against hostile agents [S1].

## 2026-12-05 recommendation

Continue research. Test adoption before designing a store. Confidence is high in the sharing mechanism and low in the net savings or integration gap. No benchmark, installation, checkout or tool audit has been performed. Next identify who creates the worktrees and whether that creation step can be changed.

## Proposed first experiment

Assume one Mac on a single APFS volume for planning. Cap the first pass at two hours. First inspect a representative workload locally for tracked bytes, ignored dependencies, build outputs and worktree lifetimes. Record aggregates only. If tracked files contribute little, investigate build storage separately.

In a disposable, secret-free repository representative of that workload, compare ordinary Git with git-cow-worktree at the same pinned commit. Add git-cow if a central seed or build reuse matters. Use five concurrent worktrees and three sequential trials per option. Record versions, filesystem, commit, commands and cold versus warm seed costs. Measure volume free-space deltas on a quiet volume before setup, after creation, after representative edits and builds, and after cleanup. Include extra seeds and metadata. Summed file sizes double-count shared data. Repeat or mark inconclusive if snapshots or background activity swamp the signal.

Require identical checkout bytes and modes to Git, clean initial status, isolated in-place writes and atomic saves, and correct diff, staging, commit and removal. Check dirty sources, ignored sentinel files, executable bits, symlinks, filters and a different target commit. Verify siblings and source remain unchanged. A leak or mismatch rules out adoption for that case.

Provisional target is at least 50% less incremental physical space after the workload and median time to first usable status within 20% of Git. Adopt a passing tool if the launcher supports it. If only launcher support fails, scope a thin integration. If savings disappear after builds, park tracked-file optimization. Missing measurements leave the decision open.

## 2026-12-05 follow-up · Unchanged Git commands

Agents generally initiate creation [S8]. This shifts the next gate to executable selection. Local observation from this planning shell only on 2026-12-05: `which -a git` lists /usr/bin/git first and a runtime fallback second. `git --version` reports Apple Git 2.50.1 (Apple Git-155). `git worktree add -h` lists no clone option. Agent launchers remain unobserved.

Git ignores an alias shadowing this built-in [S10]. The documented post-checkout hook runs after population and is skipped for --no-checkout [S9, S11]. It cannot save initial writes or peak space. Replacing files afterward risks losing concurrent edits.

Proposed route is an opt-in executable named git earlier on the launcher's PATH. Dispatch only supported worktree-add forms to a verified clone backend [S7]. Invoke the original Git by pinned path and prevent child recursion. Pass all other invocations unchanged, including uncertain global options and unsupported filesystems, before mutating state. Never blindly retry after registration or branch creation. Require parity for hooks, exit status, output, filters and interrupted cleanup. Native Git support would cover callers of an updated binary even by absolute path. Embedded libraries and other binaries would still bypass it.

Next action before storage benchmarks is a launcher coverage check. Observe actual creation in each priority host, including GUI and sandbox, in a disposable fixture. Record only binary selection, invocation shape and filesystem. Test bare git, -C, -c, --detach, -b, --no-checkout and absolute-path bypass. A shell lookup alone is insufficient. If a priority launcher bypasses the wrapper, do not claim universal coverage. No wrapper installed or agent creation observed.

## 2026-12-05 launcher check

The [coverage check](launcher-check.md) supersedes the earlier unobserved-launcher status [S12, S13, S14, S15]. Claude CLI reached a temporary probe. Orchestrator likely covers both providers through its daemon. Codex desktop remains conditional on worker PATH. Next verify desktop and daemon creation with a scoped forwarding probe. Storage savings remain untested.

## 2026-12-05 forwarding experiment

Both Orchestrator harnesses and the installed Codex desktop Git worker reached a scoped forwarding wrapper and created clean worktrees [S16]. The desktop test replayed the utility PATH outside the GUI. Live GUI coverage remains conditional. Next test clone-backend checkout parity and physical allocation in the isolated daemon. See the [experiment](launcher-check.md).

## 2026-12-05 decision update

Storage and compatibility spikes completed [S19]. See the current recommendation above. Owner deferred the full swarm until after the investigation.

## 2026-12-05 scope correction

Owner intent [S30] changes the decision, not the measurements [S19]. A single older template does not model a multi-revision or content-addressed store. Checkout-only benchmarks do not measure lifecycle deduplication. Both full architectures remain open for the swarm.

## 2026-12-05 owner decision

Re-share automatically as soon as safe [S37]. The combined architecture is under exploration. The synchronization and recovery design remains a proposal.

## 2026-12-05 planning transition

Owner requested product-level planning [S40]. Technical questions remain available as supporting material. No build decision.

## 2026-12-05 enrollment decision

Enable once per repository, automatically manage supported worktrees and flag misses [S41]. Existing-worktree adoption was open at this point.

## 2026-12-05 existing-worktree decision

Automatically adopt supported existing worktrees once safe. Show busy ones as pending and retry without interrupting agents [S42]. Next discuss whether low disk space should ever block a new managed checkout.

## 2026-12-05 low-space decision

Warn by default. An optional minimum free-space setting per volume declines new managed worktrees below the limit. Running tasks continue [S43]. Next discuss who initiates removal of retained worktrees.

## 2026-12-05 app decision

Track all opted-in repositories in the app and offer reviewed worktree removal with explicit confirmation [S44]. Next discuss how much task context to show.

## 2026-12-05 release scope

[First-release tray app plan](first-release.md) [S45] supersedes the open choice of UI. Next discuss stale worktrees with unconfirmed integration.

## 2026-12-05 cleanup decision

Separate current worktrees, older or apparently unused worktrees needing review, and worktrees that pass removal checks [S48]. Next review idle-period and notification settings.

## 2026-12-05 inactivity setting

Flag worktrees for review after 30 days of observed inactivity by default. Allow a configurable app default and a per-repository override [S49]. Next review notification preferences. (Default changed from 30 to 14 days on 2026-12-08, owner decision, [#166](https://github.com/dills122/tadpole/issues/166); the text above is the original 2026-12-05 wording, superseded on the number only.)

## 2026-12-05 sprint planning

[Draft MVP sprint plan](mvp-sprints.md) [S50]. Product decisions suffice for planning. Next review platform scope and the first sharing demo. No build authorization or delivery commitment.

## 2026-12-05 swarm-readiness decisions

Owner chose to ship the MVP on native APFS clones and build the virtual filesystem on a parallel track behind one storage interface, merged only after it passes conformance [S52]. The MVP is macOS-only [S53]. This supersedes the Sprint 1 gate that blocked later work on selecting a backend in [mvp-sprints.md](mvp-sprints.md). Stack and structure are proposals awaiting approval [S54]. See the [MVP design](superpowers/specs/2026-12-05-treepool-mvp-design.md). Next: owner approves the design, then the swarm backlog is written. No build authorization.

## 2026-12-05 two tracks with promotion gate

The main workload is a harness running about ten agents on separate worktrees. Live-file swaps are unsafe there, so the clone backend shares at creation and re-shares only idle worktrees through a reversible swap. The VFS runs on a parallel track and becomes the primary backend if it clears the gate in the [MVP design](superpowers/specs/2026-12-05-treepool-mvp-design.md) [S55]. This narrows [S37] for the clone backend until the gate decides.

## 2026-12-05 swarm backlog

Owner approved the design and asked for the backlog [S57]. [Backlog](superpowers/plans/2026-12-05-treepool-mvp-backlog.md) has phases 0–6 plus Track V, with gates, owned paths and scenario links. It supersedes the sprint grouping in [mvp-sprints.md](mvp-sprints.md), which stays as the earlier draft. No build authorization.

## 2026-12-05 kickoff decisions

Owner decided [S58]: code lives in this repository (Rust workspace at the root, `app/` and `vfs/`, per the backlog layout table). Workers commit on their own `ao/` branches and open PRs to main. The owner merges. Phase 0 build is authorized, and later phases are authorized at each gate. The [backlog](superpowers/plans/2026-12-05-treepool-mvp-backlog.md) was patched: new item 1.12 builds S6 (build-heavy) on the clone arm and S6 is added to Gate 1 and rerun in item 6.3, closing a gap where S6 had no item. Claims and state move from `docs/gates/board.md` to Orchestrator, tracked by the coordinating orchestrator, because a shared board file conflicts across parallel branches. Worker rules now require commits only on `ao/` branches with PRs to main, and constrain `Cargo.lock`, the root `Cargo.toml` and target directories. Track V item V.0 is research only. Installing any mount tooling needs separate explicit owner approval. This supersedes the earlier "No build authorization" statements for Phase 0 and the earlier rule 5 ("Do not stage, commit or publish without the owner authorizing that slice") and the board claim mechanism in the backlog. Those texts stay in the backlog marked superseded.

## 2026-12-05 Gate 0 decisions

Gate 0 passed and the contracts are frozen at commit `1feaec7aae92fc9316fe323750843b5fa3600c75` [S59]. Owner approved all nine review questions as recommended: six on the trait and types (`Capability { volume, support }`, exhaustive enums, variant names and `BackendError::Conflict`, `ViewHandle` and `Expectation` shapes, `backend_contract` always compiled, `ContractOptions` with `real_backend()` for every real backend) and three on the RPC (per-request `treepool` version member kept, `repo_override` stays inside `settings.set`, `settings.get` takes an optional `repo_id`). One detail is an orchestrator call listed for owner awareness: `merge_target` has no app-wide default, so its `app_default` is `null`. Evidence from `scripts/check.sh` on a fresh checkout of that commit, with counts per crate and for Swift, and the runner notes are in [gate-0.md](gates/gate-0.md).

Decision on measuring shared bytes [S59]: new backlog item 0.8 measures physical extents through `F_LOG2PHYS_EXT`, classifies unmappable files as `Unmeasurable`, takes an isolated `hdiutil` APFS volume free-space delta as ground truth, and reports `st_blocks` only as a labelled allocated-unshared upper bound. It stays independent of the production space accounting in item 4.1. The [backlog](superpowers/plans/2026-12-05-treepool-mvp-backlog.md) was updated by addition: item 0.7 marked done, 0.8 added, notes on 1.1, 1.5, 1.6, 1.7 and 1.8, and acceptance for 1.5, 1.7 and 1.8 now requires `backend_contract` with `ContractOptions::real_backend()`. Earlier text stays. Nothing exercises the trait with a real backend until item 1.5, and `hdiutil` on CI is unverified until item 0.8 reports. Later phases are authorized at each gate [S58].

## 2026-12-05 V.0 mount study: owner answers

The V.0 [mount study](gates/vfs-mounts.md) is done and the owner answered its eleven questions [S86]. Decided: no Reduced Security, so the macFUSE kernel backend is dropped. A one-time System Settings or privacy toggle counts as not lowering system protections for gate test 1. V.1 is approved for loopback NFS mounts in disposable directories only (see the [spike rules](spikes/README.md)). Installing an FSKit extension or macFUSE still needs separate explicit approval. A loopback listener is acceptable with access limited to the local user. On service death the mount hangs until restart (hard mount) and the app shows a visible service-down banner. The mount is case-insensitive and case-preserving like default APFS. The first V.1 run uses this machine on macOS 26.6.2 only. The study's mount order is accepted: loopback NFS first, FSKit second, macFUSE kernel backend dropped, macFUSE FSKit backend parked.

Gate test 2 numbers are fixed before the V.1 run, as the [design](superpowers/specs/2026-12-05-treepool-mvp-design.md) requires: `git status` at most 1.5x plain Git and a real build at most 1.3x plain Git. The editor-style scan multiple is not yet an owner decision. It is provisionally 1.5x, an orchestrator proposal for the owner to confirm.

Deferred: the minimum macOS version, which does not constrain the MVP. Still open, owner to answer: the paid Apple Developer account and Developer ID versus App Store distribution, which blocks FSKit signing and Phase 6, and whether Treepool will be sold or bundled, which decides whether the macFUSE license matters. Nothing else in the study changes. Earlier text stays.

## 2026-12-06 swarm preparation decisions

The owner made twelve decisions on 2026-12-06 [S87] so the implementation swarm can run. They are numbered as the owner listed them; the reviewers' positions behind them are in the [tech design](design/tech-design.md#decisions). The work is in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) and the rules are in the [swarm charter](swarm-charter.md).

1. **Re-share.** PR 39 (item 1.10, the reversible re-share engine) is merged as dormant code. Re-share ships **off by default**. The strict idle policy stays the default and Unknown never means Yes. Adoption of existing worktrees that depends on re-share is not available until E4 and E5 resolve. The 1.10 worker reported a final-protocol stress run of 150 trials: attempted 150, acknowledged 150, lost 0, shared 41, swap-backs 37, kept-copy 72, conflicts 0, NotIdle 5, mmap regression passing, reliable only for processes libproc can describe. The strict default returns `Skipped(IdleUnknown)` on a stock Mac, so re-share is effectively off. These are [worker-reported] numbers, not independently re-run.
2. **D8, Gate 1 scope.** Gate 1 is creation-only numbers with re-share off. S2's idle-disk return is reported separately. The owner accepts this narrower gate. It narrows the written Gate 1 in backlog v1.
3. **D9, fixes before Gate 1.** File-journal durability and torn-tail tolerance (E21), shim signal handling and process groups (E22), and creation publication that cannot overwrite an early writer (E20).
4. **D1, S3.** Prototype the hidden creation path plus `git worktree move`. Adopt it if registration and the final path stay safe across interruption and latency holds. Otherwise relabel S3 as "no worse than plain Git, flagged Pending until complete".
5. **D4, extended attributes.** Test `CLONE_NOXATTR` (E23). If parity holds for xattrs, mode, gid and ACL, use it; otherwise Git fills those files. One policy for creation and re-share.
6. **D3, contract.** A typed Delegate outcome and an "unmeasurable" slot are a frozen-trait change made at Gate 1, together, before any space number is published.
7. **D5, Network Volumes.** The owner grants the Network Volumes privacy approval for V.1. The owner performs it in System Settings. V.1 resumes after the owner confirms. Sandbox-off for V.1 mount commands stays limited as already approved.
8. **D6, editor-scan multiple.** 1.5x with an absolute floor. This replaces the "provisional, orchestrator proposal" status of the editor-style scan multiple in the 2026-12-05 entry above and in [vfs-v1-targets.md](gates/vfs-v1-targets.md); the floor's value is not yet set. Q4 (Apple Developer account) and Q5 (sold or bundled) stay open and block only Phase 6 signing and notarization.
9. **D7, dependency-heavy repositories.** Tier A (measure and guide) in the MVP app. A Tier B spike after Gate 1, conditional on writer safety. No Tier C. **Superseded 2026-12-07 (Tier B part only):** Tier B for npm and yarn classic is now an MVP item with a design and backlog items, see [the 2026-12-07 entry](#2026-12-07-gate-1-owner-answers-and-tier-b-scoped-as-an-mvp-item). Tier A and "no Tier C" are unchanged.
10. **D10, index lock.** Lock the worktree's `index.lock` only for the index-refresh step. Decide whole-batch locking after E19 and E4.
11. **Gate 1 numbers, fixed before the run.** Creation latency, median time to first clean `git status`, at most max(1.5 x plain Git median, plain Git median + 250 ms) at 2,000 and at 20,000 files. Incremental cost of one added worktree at most 2 MiB on the tracked-only 160 MiB fixture. At least 50% less incremental physical space than plain Git on each of at least 3 real repositories from the census after the S6 workload. Coverage (Delegate and Unmanaged rates) reported with no pass line. Peak, retained and byte-hours recorded. Method: fresh paired images, arm order alternated, at least 5 pairs, warm and cold reported, raw values committed, observer-on correctness separate from observer-off timing. Also report whether the brief's 1.2x (the earlier provisional target above) is met. The 1.5x line supersedes the 20% line for Gate 1 only; the earlier hurdle stays exploratory [S19].
12. **Census.** The owner will confirm the final census list. The candidates are kept outside Git.

**Swarm scope.** The swarm may implement the remaining phases, pausing and reporting to the owner at Gate 1, Gate 2 (VFS promotion decision) and Gate 5. At most 6 workers run at once. There is no heartbeat; the orchestrator is woken by worker reports. Done means Gate 5 passed plus a pilot-ready build. Packaging and notarization wait on Q4. The real-workflow pilot (6.3) needs the owner's machine and agents and is a human-involved step.

**Merging.** The owner authorized the orchestrator to merge worker PRs after the native review approves the exact head, CI is green, the diff stays in the item's owned paths and no frozen file is touched. Gates stay with the owner. This supersedes "The owner merges" in the 2026-12-05 kickoff decisions [S58]; the rest of [S58] stands.

**Not decided on 2026-12-06:** D2 (the shim creates in-process or through the daemon; in-process stays the working assumption), the final census list, the editor-scan floor value, and the noise-floor value for measured reclaim. Earlier text stays.

## 2026-12-06 self-mend for red CI on main

The owner decided on 2026-12-06 [S88]: if CI on main is failing and the fix looks small and easy, the orchestrator self-mends it without asking; if the failure is odd and its cause is not understood, it stops and asks. The [swarm charter](swarm-charter.md#6-hard-stops) section 6 turns this into a self-mend exception to the red-CI hard stop, with conditions, procedure and a stop-and-ask list. Those details are the worker's drafting, not the owner's wording. Earlier text stays.

## 2026-12-06 owner approvals: D2, V.1 floor, noise floor, census copies

Later on 2026-12-06 the owner approved four more items [S88], relayed by the orchestrator. They resolve items the [swarm preparation decisions](#2026-12-06-swarm-preparation-decisions) left open.

- **D2.** The shim creates worktrees in-process, not through the daemon, with the D9 fixes (E20 to E22) as prerequisites.
- **V.1 editor-scan floor: 250 ms.** The 1.5x multiple was already decided. V.1 passes if the scan median is at most max(1.5 x plain Git median, plain Git median + 250 ms). `docs/gates/vfs-v1-targets.md` is not edited: it states the multiple as provisional but says nothing about a floor, so there is no open floor to replace there, and it carries a rule that a change is recorded with its date elsewhere. This entry is that record.
- **Reclaim noise floor: 64 MiB.** The app claims a measured reclaim only above it; below it shows the estimate and says it cannot be confirmed.
- **Census copies.** The owner confirmed the census list may be cloned into disposable temp directories (copies only). The list stays outside Git; no names, paths or contents appear in a commit, PR or log. The final list itself is still not recorded here.

[Backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) and the [tech design](design/tech-design.md) now say "decided 2026-12-06" where they had these as proposed or open. Their earlier text stays and is marked superseded. Earlier text in this brief stays.

## 2026-12-06 E20 outcome: early-writer overwrite closed, hidden path not adopted, S3 relabelled

This entry records a result and the application of a rule the owner fixed before the run (D1, decision 4 above [S87]). It is **not a new owner decision**: the orchestrator applied the owner's rule to the worker's measurements ([E20 evidence](gates/evidence/e20.md), PR 54).

- **Early-writer overwrite is closed.** An occupied destination is a preservation failure. An editor save or a staged index landing between registration and fill survives, and creation stops visibly (`NeedsRecovery`, `Pending`).
- **Plain Git has the same exposure** [measured, 3 of 3 trials]: `git worktree add` overwrote an early editor save, reset an early staged index and overwrote a save during fill. How wide the window is for an unassisted writer on a real tree was not measured.
- **The hidden-path prototype met the interruption half of the rule** (kill at every step, 14 of 14 kill points; registration and the caller's final path correct; nothing visible under the final name until complete) **and missed the latency half**. At 2,000 files: prototype median 3,193 ms, in-place 3,158 ms, plain Git 486 ms; the Gate 1 line for that Git median is 736 ms [modeled] (6 fresh isolated images, arm order rotated, shared host with load 3.7 to 4.0 before each timing; [raw data](gates/data/README.md)). The code before E20 measured 3,299 ms in a separate run, so the miss is the clone path's existing cost (E1 reconciles it), not something the hidden path added.
- **Outcome under the rule: not adopted.** The prototype stays in the code as opt-in (`Publication::Hidden`); the default is `Publication::InPlace`. S3 is relabelled "no worse than plain Git, flagged Pending until complete" in [use-cases.md](use-cases.md#s3-relabelled-2026-12-06-e20-decision-rule). Earlier text stays and is marked superseded there.
- **Still open:** the prototype's recovery (a killed hidden build leaves a complete tree under the operation directory) is item 1.11; the clone path's creation latency miss against the Gate 1 line is E1's question and Gate 1's to record.

## 2026-12-06 V.1 corrected run: plan and decision rule

Decided 2026-12-06 by the owner [S89], after two independent final reviews of Track V [S90] that agree. The fixed V.1 targets in [vfs-v1-targets.md](gates/vfs-v1-targets.md) are **not changed**: `git status` at most 1.5x plain Git, real build at most 1.3x, editor-style scan at most max(1.5x, plain Git + 250 ms) (the 250 ms floor is decided, see "owner approvals" above). A miss is a result.

**Reviews' conclusions** (reviewer positions, not decisions; see [the tech design](design/tech-design.md#vfs-status)): keep NFS loopback provisionally; own the `nfsserve` fork; defer V.2; FSKit stays the fallback; one worker for at most about two engineer days; Track 1 keeps 80 to 90% of engineering. The owner approved that investment shape in the same message.

**Part 1, fixes first (one PR, test-first, under `vfs/` plus one CI line):**

1. Harness: timers span first launch to last exit with `rmtree`, target-directory creation and output validation outside every timed window; isolated `HOME` with explicit existing `RUSTUP_HOME` and `CARGO_HOME`; record `ulimit -n`, binary hash, mount options and revision; assert clean status and an index with stat data after the warm-ups; sample both arms identically and report server CPU apart from client and system CPU; per-pass `nfsstat -c` delta, synchronously flushed dispatch-level counters and server rusage; one absolute deadline across all process groups; stop at the first unexpected I/O error, dirty status, checksum mismatch or timeout; cleanup that ignores SIGINT, bounds unmounts, checks all mounts under the temp root, and counts a cleanup failure as a failed run; a fresh `CARGO_TARGET_DIR` per build trial.
2. Tracker (`vfs/vendor/nfsserve`): disable it for TCP connections or replace it with a small bounded per-connection ring; in-progress entries expire; `PATCHES.md` stays accurate; tests for a dropped response, reconnect and xid reuse.
3. File descriptors: map EMFILE and ENFILE to `NFS3ERR_JUKEBOX`; key the cache by source inode; close evicted files outside the lock; budget outstanding opens; a test that builds the filesystem after lowering the limit and reads concurrently.
4. Docs honesty: correct `vfs/DIAGNOSIS.md` and [vfs-v1.md](gates/vfs-v1.md) where the reviews showed overclaims (the 49 to 123 ms READDIRPLUS floor; the "20,777 operations" figure; the unattributed `TimedOut 1120` counter).
5. CI: add the `vfs/` unit tests to `scripts/check.sh` only if they add under about 30 seconds on CI; otherwise leave CI alone and say so.

**Part 2, the corrected full run** (a script the owner runs in Terminal.app, as before): the workloads exactly as in the targets file (status, scan, build; modes S and C; 9 status and scan trials and 5 build trials, arm order alternated), plus **informational, ungated** arms: a cold-client remount of the same server and source with a saved refreshed index, a revisit after 65 s idle, and `cargo check` as a low-CPU build. Informational arms are not compared against an invented cold-APFS baseline.

**Run controls, fixed before the run:** `--diagnose` must pass first (status 1 clean, status 2 at most 3x the plain single-view time, zero open failures, no errors besides NOENT). Hard deadlines: 30 s per status pass, 60 s per scan pass, 120 s per build pass, 15 minutes for the run, 90 seconds for cleanup. If the preflight projects the full sample cannot fit, stop before starting and report. Futility: after the warm-ups and 3 trials per mode, an NFS median above 2x the limit is recorded NOT MET and the run moves on; a pass longer than 10x the plain median plus 2 s also stops that workload. Aborted samples are incomplete, never passing. Safety cutoffs do not redefine the targets. No retry-to-pass. A projection is printed after the first trial of each workload.

**Predictions** (predictions, not measurements, not to be tuned to): warm status 1.3 to 2.0x (S) and 1.5 to 3x (C); scan 1.3 to 8x, the likeliest miss; build 1.0 to 1.5x; server RSS bounded after the tracker fix.

**Decision rule (owner, fixed now):** if all three targets are met in both modes with zero correctness failures and complete telemetry, Track V continues with a bounded V.2 durability prototype (a handle scheme plus an in-process kill and restart test), which is **not** promotion. Anything else parks Track V behind FSKit, and the docs say the NFS route was tried twice. The orchestrator applies the rule and records it.

**Status:** the Part 1 fixes and the owner's run are queued ([backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#1-status-of-every-v1-item)); no corrected-run number exists. The earlier, aborted run and the diagnosis stay as recorded in [vfs-v1.md](gates/vfs-v1.md).

## 2026-12-06 D3c change request approved as written

The owner approved the [D3c change request](gates/evidence/d3c-change-request.md) in writing on 2026-12-06 [S92], with no changes. This is the written approval that charter section 4, rule 4 and [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#d3c-contract-change-typed-delegate-outcome-and-an-unmeasurable-slot) require before the D3c worker starts. The text in the evidence file is the exact text approved; a D3c PR whose declarations differ from its section 3 is not mergeable. The checklist answers (section 11 of the request), as the owner gave them:

- **A. Types:** as written (`DelegateReason`, `CreateOutcome`, `Unmeasurable`, the two new fields, `BackendError` unchanged).
- **B. Wire:** as written (`WorktreeSpace.unmeasurable`; `DelegateReason`, `DelegationCount`, `diagnostics.status.delegations`; goldens and Swift as listed).
- **1. Trait shape:** outcome value. `create_view` returns `Result<CreateOutcome, BackendError>`.
- **2. Volume reasons:** one `VolumeUnsupported`.
- **3. Zero-length files:** excluded from the slot.
- **4. Delegations on the wire:** now, in `diagnostics.status`.
- **5. Not measured versus measured zero:** left as documented; item 4.1 gates on `coverage == Managed`.
- **6. Wire version:** no bump; no external client of `treepool/0` exists. This is the owner's statement; the repository does not check it.
- **7. Reclaim slot:** `ReclaimEstimate` carries the `unmeasurable` slot.

Approval makes W4 an approved gate window for this one change only. D3c is not started by this entry: it still waits for every W1 to W3 code item to be merged or stopped. The earlier text of the change request, the backlog and the charter is unchanged.

## 2026-12-06 Product name Tadpole adopted, and vocabulary scope

Decided 2026-12-06 by the owner, answering the orchestrator's questions in private chat; relayed to the worker by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id is assigned yet. The full record is [naming.md](naming.md).

- **Name:** the product is **Tadpole**. Adopted, availability on crates.io, Homebrew, GitHub and trademark **unchecked**. New user-facing strings and documents say Tadpole.
- **Internal identifiers stay `treepool`** (crates, binary, the `treepool/0` protocol string, the `<git common dir>/treepool/` paths, the app bundle) until a **single rename PR (R1) after Gate 1**, before W6. Nothing mechanical is renamed before then.
- **Vocabulary:** Pond (repository registry), Silt (storage backend), Hatchery (create path), Ripple (events), Skimmer (removal and cleanup) are documentation and internal names only. The UI and CLI say "worktree" and "repository". Clutch (batch create) is post-MVP.
- **Not adopted** from the [greenfield proposal](design/tadpole-naming-proposal.md): REST `/v1` routes, mount, unmount, lease, overlay and materialize in the MVP, "tadpole" as the noun for a worktree. The proposal is superseded by [the tech design](design/tech-design.md) where they conflict.
- **Also decided the same day:** the alpha lane (1.6b, 2.2b, 2.5, a savings demo) starts now, in parallel with D3c. That is recorded in the backlog, not here.

This entry changes no frozen contract and no measured number. R1 needs its own owner-approved change request, because it touches frozen files ([backlog v2, R1](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check)).

## 2026-12-06 Brand kit received, Undercurrent follows the kit provisionally

The owner worked with another agent on a logo and brand identity and handed the result to the swarm as a zip (`tadpole-brand-assets.zip`, 175 files, kept outside Git; no source id is assigned). The owner's request to the worker was relayed by the coordinating orchestrator (session treepool-1). The summary, the committed assets and the open questions are in [brand.md](brand.md); the kit's own README is kept in [brand/README-source.md](brand/README-source.md).

- **Recorded as a fact, not an owner decision:** the kit README names **Undercurrent** the official product mark and **Pip** a friendly alternate mascot and alternate app icon. The repository followed that. **The owner's explicit confirmation of the choice is not on file**, so the choice is **provisional**; Pip is kept in `docs/brand/alt/` so it can be chosen instead.
- **Palette** (kit values): deep pine `#164E38`, pond sage `#78A88D`, warm ivory `#F7F4EA`, optional dark surface `#132B22`, dark-mode adaptations `#B5DDC5` and `#83B79A`.
- **Not checked, not claimed:** trademark and name availability (the kit says it did not check either), the licence and ownership of the artwork, fonts (the kit specifies none), and whether the concept images the marks were reconstructed from raise any rights question. These are listed for the owner in [brand.md, Open questions](brand.md#5-open-questions-for-the-owner-not-decided-here).
- **Not yet seen on a real Dock or menu bar** by anyone, per the kit and this repository.

This entry changes no frozen contract and no measured number. It adds brand items to [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#brand-and-identity-items-added-2026-12-06).

## 2026-12-07 Gate 1 decision 5, option (a): run the S6 build workload on disposable copies

Decided 2026-12-07 by the owner, in writing, answering Gate 1 decision 5 ([gate-1.md](gates/gate-1.md)); relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git ([S93](sources.md)).

- **Approved:** run the S6 build workload (install, build, rebuild in every worktree) on **disposable copies** of census repositories, with install scripts off and each lockfile checked first. The copies live on a fresh isolated image and are deleted; originals are only read; nothing is copied from an original but what `git clone` produces; a repository whose scripts reach outside the copy, whose lockfile is absent or looks wrong, or whose toolchain is missing is skipped, not worked around; Rust is allowed only offline and locked after reading the direct crates' build scripts.
- **Not changed:** the pass line. Line 4 stays "at least 50% less incremental physical space than plain Git on each of at least 3 census repos, after the S6 workload", with the 64 MiB floor. A miss is a result.
- **Run:** item G1b, result in [gate-1b.md](gates/gate-1b.md): **line 4 MISS**, 0 of 4 repositories at 50% (best 24.7%); installed dependencies are 89 to 97% of the clone arm's bytes. The questions it leaves to the owner are listed there.

This entry changes no frozen contract.

## 2026-12-07 Gate 1 owner answers and Tier B scoped as an MVP item

Decided 2026-12-07 by the owner, in writing, "as recommended" for every open Gate 1 decision, and asking for Tier B to be scoped: "Scope Tier B (dependency sharing for npm/yarn classic) as an MVP item: draft the plan and owned paths, and answer the open Gate 1 decisions as recommended so we can move on." Relayed to the worker (item PLAN-1) by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id was assigned when this entry was written; **assigned later: [S94](sources.md)**. The full per-decision record, with the reasons, is in [gate-1.md, Owner answers, 2026-12-07](gates/gate-1.md#owner-answers-2026-12-07).

**Gate 1 as written does not pass.** Line 2 is a MISS (2.85x at 2,000 files, 3.03x at 20,000 files, small files, width 1) and line 4 is a MISS (13.2% to 24.7% on three repositories above the floor, in G1b). The owner **accepts proceeding to the next waves with both recorded as misses** and with the items below scheduled. No pass line is changed. No measured number is changed.

1. **Line 2 fixture and width.** Judged on the small-file shape at width 1, the stricter reading that E1, E1b and E17 used. MISS stands. The large-file result (1.12x) is reported alongside, not substituted.
2. **About 3x plain Git for the pilot is acceptable**, and is disclosed in `docs/alpha.md` and the pilot kit (about +0.8 s per added 2,000-file worktree, about +7 s at 20,000 files), because the disk saving is the point and the pilot users are agent workflows.
3. **Speed work after the miss is scoped, post-pilot and not blocking:** a long-lived Git helper process (backlog item **E1c**) and a sound form of stat trust, only if proven against the CRLF and normalization failure that removed the earlier form (**E1d**). Both are recorded in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#e1c-and-e1d-creation-speed-levers-added-2026-12-07) and **not started**.
4. **Census set confirmed** as G1b used it (repositories by class). R8 and R9 sit below the 64 MiB floor and are shown, not claimed. Larger replacements are welcome later.
5. **Line 4** (option a, already run): MISS. The pass line is unchanged. Line 4 stays MISS until re-measured; it is **re-evaluated after Tier B and with the realistic same-volume package-manager store setup** (G1b ran with the store on a different volume from the image, so pnpm copied). That re-measurement is items T0 and T3 of the [Tier B design](design/tier-b-dependency-sharing.md#7-items).
6. **S8 recovery evidence.** The kill-at-every-step and recovery tests (E21, 1.11) are accepted for Gate 1. A service-kill run of a built daemon moves into Gate 5.
7. **CI.** Pushes to `main` use the same path classification as pull requests, **except** that a code change on `main` runs **both** macOS jobs (the full post-merge check) and a docs-only push skips them. **Note for the record:** the relayed brief called this "restoring current behaviour for docs-only pushes", but [docs/ci.md](ci.md) and `scripts/ci-changes.sh` say the opposite today: any push to `main` runs everything, docs-only pushes included. So for docs-only pushes this is a **change** from the documented rule, not a restoration; for code pushes it matches it. The CI change is requested separately and is **not** part of this entry; until it lands, docs/ci.md describes the current rule.
8. **R1 (rename to Tadpole) and R1b (name availability).** R1b runs now as a research item (a separate worker). **R1 no longer blocks W6: W6 starts now.** R1 is re-slotted to run alone just before packaging (6.1a), after the owner has seen the R1b result. The earlier text "R1 runs between W5 and W6" is **superseded** and kept, marked, in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check). The 2026-12-06 entry above ("a single rename PR (R1) after Gate 1, before W6") is superseded in the same way; its other content stands.
9. **Tier B is an MVP item, npm and yarn classic only.** Decision D7 (item 9 of the 2026-12-06 swarm preparation decisions) said "a Tier B spike after Gate 1, conditional on writer safety". **That is superseded**: Tier B is built, not spiked, for **npm and yarn classic only**, off by default for the alpha; Tier A and "no Tier C" are unchanged. Basis: the [node dependency sharing spike](gates/evidence/node-deps-spike.md) and the dependency share of the clone arm's bytes in G1b (89 to 97%). The plan, with owned paths, tests and the open owner decisions, is in the [Tier B design](design/tier-b-dependency-sharing.md); the items are in [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#tier-b-dependency-sharing-items-added-2026-12-07). The tech design's D7 text ([tech-design.md](design/tech-design.md#decisions)) still says "B spike"; read it as superseded by this item.

Not decided here and left to the owner: whether Tier B is on by default in the pilot, the scripts-on policy, whether Tadpole may install a seed on the user's behalf, and the change request that adds a setting to the frozen schema (all in the design's [open decisions](design/tier-b-dependency-sharing.md#10-risks-stop-conditions-and-open-owner-decisions)).

This entry changes no frozen contract and no measured number.

## 2026-12-07 R1b answered: the owner keeps the name Tadpole and accepts the remaining risk

Decided 2026-12-07 by the owner, who reviewed the worker's availability report ([naming-availability.md](naming-availability.md), PR #109); relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id was assigned when this entry was written; **assigned later: [S95](sources.md)**.

- **Decision:** the product name stays **Tadpole**. The owner judged the same-name Mac app (`Tadpole-App/tadpole`, last pushed 2026-11-19) **a non-issue** after the owner and the orchestrator read its README. It is a Claude Code session switchboard with PR review, **not a worktree or disk tool**. The overlap with this product is the name, the platform (macOS) and the audience (developers running Claude Code), not the function. The report's original wording "direct conflict" for that app was the worker's claim of a same-market product and has been corrected in the report.
- **Risk accepted, in writing, plainly:**
  - **No official trademark register was checked.** USPTO, EUIPO, WIPO and TMview could not be queried by the worker, and the mirror sites refused automated reads. Nobody has searched them since.
  - **An unverified signal exists** of a live US class 42 "TADPOLE" word mark (serial 97720747, registration 7075320) held by an individual. Goods, status and ownership were not read from an official record.
  - **The owner may still commission a real trademark search** (their own, or an attorney's) at any time, and a result could change this decision.
  - The domains `tadpole.com`, `.dev`, `.app`, `.ai`, `.cloud`, `.org` and `.net` are registered by others; npm `tadpole` and `tadpole-cli` and PyPI `tadpole` are taken by stale projects; the crates.io and Homebrew names are free as of 2026-12-07. All of this is as recorded in the report; nothing in it is retracted.
- **What this answers:** R1b is **answered by "accept risk in writing"**. That satisfies R1's precondition ([backlog v2, R1](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check)) and the R1b requirement before 6.1a puts a name on an artifact.
- **What this does not do:** R1 stays slotted **alone, just before packaging (6.1a)**, and still needs its **own owner-approved change request** for the frozen files. This entry does not authorize publishing a crate, a tap, a domain registration, a release asset or any other registration; each of those stays under its own item and approval. No worker is asked to register or buy anything to protect the name.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Gate 1c re-registered: O2 answered (allow `fsevents` and `esbuild` scripts), npm check made read-only, T0 re-run once

Decided 2026-12-08 by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id was assigned when this entry was written; **assigned later: [S96](sources.md)**. The owner authorized one re-run of the Tier B seed-clone measurement (item T0, npm and yarn classic) with the two corrections that [Gate 1c](gates/gate-1c.md#what-i-recommend-the-owner-decides) named, and answered **O2** of the [Tier B design](design/tier-b-dependency-sharing.md#10-risks-stop-conditions-and-open-owner-decisions).

- **O2 answer, quoted:** "allow fsevents and esbuild scripts for the seed-clone re-run" (2026-12-08). **Only those two packages.** Every other package that declares an install script (`install`, `preinstall`, `postinstall`) or ships a `binding.gyp` is still refused, and a repository that has one is refused.
- **Corrected rule, NC-G1:** the npm invisibility check is read only: `npm ls --all --offline` alone, plus Tadpole's own lockfile-against-tree verifier. `npm install --dry-run` is removed (it rewrote `node_modules/.package-lock.json` on G1c P4).
- **Corrected rule, NC-G2:** the scripts policy is "refuse any package with an install script except `fsevents` and `esbuild`". Those two may run their scripts **only** inside the existing per-process `sandbox-exec` profile (no network, `env_clear`, throwaway `HOME`, real caches denied), and what they produced is recorded. The allow-list is matched by exact package name; a lookalike, a scoped package or an alias never reaches it.
- **Unchanged, as registered:** the go rule numbers. **Go** needs at least 2 qualifying repositories, each saving at least 50% of its dependency bytes by free-space delta, **all** invisibility checks passing on every qualifying repository, and the 64 MiB noise floor for any gap that is quoted. The 2026-12-07 verdict (NO-GO) is kept as written in [Gate 1c](gates/gate-1c.md); the re-run has its own verdict in the dated section appended there.
- **Not changed by this entry:** the safety envelope (disposable images, per-process `sandbox-exec`, `env_clear`, throwaway `HOME`, per-image cache, one preflight fetch of lockfile-pinned packages per repository per image, no secrets, no sudo, no global configuration change, the user's own npm, pnpm and yarn stores and caches never opened). No Tier B product item is started. The measurement is the only work authorized.

This entry changes no frozen contract and no measured number.

## 2026-12-07 R1 change request approved as written, bundle prefix chosen, R1 slot confirmed

Decided by the owner, in writing, 2026-12-07 and 2026-12-08; relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git ([S97](sources.md)). The owner's literal reply text is not in this repository. What follows is the relayed content, not a quotation.

- **Name:** the product name **Tadpole** stays (the R1b entry above is unchanged and still stands; no trademark register was checked).
- **R1 change request approved as written:** [r1-rename-to-tadpole.md](change-requests/r1-rename-to-tadpole.md) (PR #132), **items A to J as recommended**, with no changes. That is: A the frozen-file edits (`api/schema.json` and 20 files in `api/golden/`, regenerated from the schema); B wire key and value `"tadpole"` and `"tadpole/0"`, version number stays 0; C CLI binary `tadpole` (and `tadpoled`, `tadpole-stub`, `tadpole-demo`; the Git shim stays `git`); D crate prefix `tadpole-`; E per-repository state under `<git common dir>/tadpole/`; F per-user directory `~/Library/Application Support/Tadpole/`; G daemon-only atomic migration, the shim never migrates; H `TADPOLE_*` environment names with the old recursion guard honoured for one release; J no old-name binary, symlink or alias left on a PATH. The request file is the specification; where this summary and the file differ, the file wins.
- **Item I, reverse-DNS and bundle prefix:** **`io.github.dills122.tadpole`**. It replaces the placeholder `dev.tadpole.*` in the request.
- **Slot:** R1 runs **alone, after the usability pass and before packaging 6.1a**. The order the owner confirmed: the wiring PRs merge, then the real end-to-end usability pass, then R1 alone, then packaging. This confirms the slot of the 2026-12-07 Gate 1 entry (item 8) and adds "after the usability pass".
- **Not done by this entry:** the request file's own status line still reads "DRAFT for owner approval"; this PR does not edit it (not an owned path). The R1 PR is where the status line is updated and the owner's reply text is quoted. R1 has **not started**. Nothing is published, registered or bought under the name.

This entry changes no frozen contract and no measured number. The frozen files change only in the R1 PR.

## 2026-12-08 License, copyright holder, Apple Developer account and open source

Decided by the owner on 2026-12-07 (license, brand assets, Apple Developer account, open source) and 2026-12-08 (copyright holder); relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git ([S98](sources.md)).

- **Code license: Apache-2.0.** The earlier lean toward "MIT or Apache-2.0" is closed; exactly one was chosen.
- **Brand assets stay all-rights-reserved.** `docs/brand/` is not under the code license.
- **Copyright holder: "Tadpole contributors"** (confirmed 2026-12-08). The owner's personal name is not used for the line.
- **Where it lands:** `LICENSE`, `NOTICE` and a brand note (all rights reserved for `docs/brand/`) go in with **packaging 6.1a**. **No license file is added by this PR** and none exists in the repository yet.
- **Apple Developer account:** the owner **has one**. **The app is open source** (not sold, not bundled with another product). This answers Q4 and Q5 of the [charter's human-only list](swarm-charter.md#10-what-is-human-only) and the V.0 question 4 in [vfs-mounts.md](gates/vfs-mounts.md) that [S86] left open. Signing and notarization (6.1b) are no longer blocked on the owner's answers. They stay human-only: **the owner performs signing**. **No certificate, key, token or other secret goes into the repository, a worker prompt or a log**; the owner provides what a step needs themselves.
- **Not decided here:** FSKit or any Apple entitlement request, a distribution channel (Homebrew tap, release asset, crate), and publishing. Each stays under its own item and approval.

This entry changes no frozen contract and no measured number.

## 2026-12-07 MVP-only rule, "compute is not free", and the cheap-checks CI shape

Owner rules of 2026-12-07, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git ([S99](sources.md)). The wording below is the brief's, not a quotation of the owner.

- **MVP-only rule.** Only work that moves the MVP release forward. A real feature, with real tests for normal paths and safety refusals. **No benchmarks, no exotic edge cases, no speculative extras, no CI or test-suite side quests.** Anything a real user does not need goes in the PR as a follow-up note. This rule overrides any worker instruction that suggests extras. It does not change a registered gate, a pass line or an evidence run the owner has authorized.
- **Compute is not free.** Workers run `scripts/check.sh fast` and the tests of their own path. They do not run the slow, extended or clone suites in loops; a heavy suite runs at most once, at the end, and only if the item's paths need it. Hard timeouts on everything started; no background loop outlives its task.
- **CI shape.** Pull requests run only the cheap checks (the fast gate); the full suite, including the slow tiers on macOS, runs on pushes to `main` and nightly. A one-off flake on a test the PR did not touch is reported and re-run, not patched around. The implementation is CI-5 (#117) and is described in [ci.md](ci.md); **where ci.md and this summary differ, ci.md describes what runs.** This entry refines the CI item (7) of the 2026-12-07 Gate 1 entry and does not change ci.md.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Node dependencies: no own package manager, seed clone chosen, pnpm engine on hold

Decided by the owner 2026-12-07 and 2026-12-08, after the two measurements below; relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git ([S100](sources.md) direction, [S102](sources.md) choice). The measurements were run under the authorizations in the next entry. Supporting design: [node-pnpm-engine.md](design/node-pnpm-engine.md), [tier-b-dependency-sharing.md](design/tier-b-dependency-sharing.md).

1. **No Tadpole-owned package manager** (2026-12-07 and 2026-12-08). **Option D of [node-pnpm-engine.md](design/node-pnpm-engine.md#3-the-options-tested-against-the-spine), "own content store and materializer, no pnpm", is struck.** Tadpole will not build its own package manager, content store or materializer. If it ever drives one, it uses an existing one (pnpm), out of the box or forked. The note's own text still lists D as "Later, L"; read it as **superseded by this entry** (the note is not edited here).
2. **The pnpm-under-the-hood idea is kept, not dropped**, and was to be measured first. Early versions would be an **explicit opt-in helper**, `tadpole node setup` (the note's option A+), and **never an automatic change to a repository**. The bar the owner set is "installs, builds, runs, tests pass", not full package-manager mimicry; a feature the engine does not support falls back to the native manager.
3. **NB1, the pnpm engine go/no-go, ran 2026-12-08: NO-GO on the registered rule** ([np1.md](gates/evidence/np1.md)). On 10 public repositories the engine tree builds and tests the same as the native tree except for one timing-flake reading (N5); 6 were admitted by detection; 2 of the 6 (P4, N4) fail the lockfile check S1; the yarn classic profile has no working case (`pnpm import` refuses it); the saving at N=5 was 52% at the median, with P1 (52.3%) and N4 (56.5%) at or above 50% and four of the ten repositories below. The thresholds were not changed after the run. The report's sensitivity note (the npm profile alone would pass if a failure caught by S1 counts as "sent to fallback") is **not** adopted; reading the rule that way was left to the owner; this entry does not adopt it, and the owner chose the seed clone (item 5).
4. **NC-1, the seed-clone re-run, ran 2026-12-08: GO on the numbers registered 2026-12-07** (the dated re-run section of [gate-1c.md](gates/gate-1c.md#2026-12-08-re-run-nc-g1-and-nc-g2-o2-answered)). 7 repositories qualify (5 public, 2 census, labels C2 and C7), saving 93.5% to 98.0% by free-space delta, **every invisibility check passed in 14 of 14 pairs**, gap above the 64 MiB floor on all 7. **Line 4 stays "not evaluable":** only 2 census repositories qualify and NC-G2 asks for 3. The 2026-12-07 NO-GO verdict stays as written in that file.
5. **Decision: the seed clone (Tier B) is the chosen Node dependency path** (items T1a to T3 of [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#tier-b-dependency-sharing-items-added-2026-12-07)), npm and yarn classic only, off by default, as already scoped on 2026-12-07. **The pnpm engine items after NB1 are on hold**: not cancelled, not started. Nothing in the pnpm note is deleted.
6. **O2 answer, restated:** **yes** for the `fsevents` and `esbuild` install scripts, **only inside the sandbox profile**, only those two packages (exact name match), as recorded in the 2026-12-08 Gate 1c entry above. This entry does not widen it. A product-level scripts policy beyond the measured re-run is **not** recorded as decided here.
7. **Frozen-file consequence.** The setting and reporting fields the Tier B items need (CR-DEPS-1, CR-DEPS-2, item **T2c**) touch `api/schema.json` and `api/golden/*`. **T2c does not start without the owner's written approval of that change request at a gate window** (charter section 4, rule 4). That approval is **not given**; it is listed under [open owner questions](#2026-12-08-open-owner-questions-at-the-end-of-the-2026-12-08-session) below.

The Tier B default-state question (O1) of the 2026-12-07 entry is not answered here and stays open in the design.

## 2026-12-08 Authorizations for the evidence runs and their scope limits

Authorizations given by the owner on 2026-12-07 and 2026-12-08 for measurement and research runs; relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git ([S101](sources.md)). **Each authorizes the one run named, under the limits below, and nothing else.** Limits are taken from each report's own "what ran" section; read the report for the full list. Results are recorded in the reports, not repeated here.

| Run | Authorized | Scope limits (as stated in the report) | Result |
|---|---|---|---|
| **G1d** line 4 on non-Node repositories | 2026-12-07, same terms as G1b ([S93](sources.md)) | Disposable copies only; no secrets, no sudo, no global install or configuration change; scripts read before they run, a repository whose scripts could not be judged is skipped; one network fetch of lockfile-pinned packages per repository; census repositories by label only | [gate-1d.md](gates/gate-1d.md): **1 of 5 repositories reaches 50%** with the gap above the floor (R12 94.7%; R13 49.4%, 0.6 points short; R3 39.7%; R14 5.7%; R8 1.3%). The pass line is unchanged. What decides the number is the share of tracked bytes, not the language |
| **NC-1** seed-clone re-run (O2 answered) | 2026-12-08, the entry above | Only `fsevents` and `esbuild` scripts, only in the sandbox; npm check read only; no Tier B product item started by it | GO, line 4 still not evaluable; see the Node entry above |
| **NB1** pnpm engine go/no-go | 2026-12-08, on the lowered bar of rev 2 of the note | **Public repositories only** (no census or private repository, no token, no private registry); every process under its own `sandbox-exec` profile, cleared environment, throwaway `HOME`; network denied except one fetch per image; the user's own pnpm, npm and yarn stores and caches never opened (read-back guard did not fire); no sudo, no global configuration | [np1.md](gates/evidence/np1.md): NO-GO as registered |
| **SPIKE-RUST** sharing Cargo `target/` | 2026-12-08 | Research plus a throwaway harness, **no product code**; this repository at commit `28eef5d` as the only subject, in fresh disposable images; no toolchain fetched; one public fetch of lockfile-pinned crates per image; the owner's own `~/.cargo` and `~/.rustup` not opened by any build; network denied for every build; builds niced, one run, no retry loops; M4 documentation only, nothing installed | [rust-target.md](gates/evidence/rust-target.md): as pre-registered, **M1, M2 and M3 are NO-GO** (M1 saves 33.7% and 33.2%; M2 and M3 silently run the other worktree's code in 2 of 2 pairs). The exploratory **M1b** (seed clone plus a file-time carry) passed all four of its lines in **one run** and is a candidate, not a result to build on |
| **Usability pass 1** | ordered 2026-12-07 | Test and report only, **no code changed**; disposable copies under a temporary directory; isolated service directory and socket; no launchd item, no global Git or `PATH` change, no browser, no keychain; run on `d54d2cb` | [pass-1.md](usability/pass-1.md): one blocker (B1, nothing removable), four major (M1 to M4) and eight minor (m1 to m8); informational times only (host load about 40) |

The run reports were the first places these authorizations were written down. The SPIKE-RUST report asked for its authorization and its M4 sources to be registered; both are registered in [sources.md](sources.md) ([S101], [S105] to [S109]).

This entry changes no frozen contract and no measured number.

## 2026-12-08 Usability pass 1 decisions: B1, FIX-3, CLI remove, SHIM-2, dogfood plan

Decided by the owner on 2026-12-08 after reading [pass-1.md](usability/pass-1.md); relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git ([S103](sources.md)).

- **B1 (no worktree could be removed), option B.** Removal becomes **lenient for clean, settled worktrees, with an explicit confirmation**: a worktree with no change, no commit at risk, not main and not locked, past the 5-minute settle and idle under the lenient policy is removable through `worktrees.remove` after the usual dry run and typed confirmation, without the 30-day and merge requirements. Dirty trees, commits at risk, readable holders and force removal keep their strict rules. Merged as #144 (item FIX-2).
- **Real-Mac idle fix, FIX-3.** B1's lenient path still answered Unknown on a real Mac because own-uid system agents refuse the descriptor call or hold files under directories this user cannot read. The owner chose a fix in the idle detector: a permission refusal by a process whose path is under a short fixed system allow-list is ignored; a process whose path cannot be read, or is elsewhere, still gives Unknown; readable holders still block. Merged as #152. The Tier B capture rows of the conformance test that had used a test-only fallback are re-run with the real scan in the open PR #153.
- **CLI `remove`, cleanup, space and settings commands (M3): deferred.** Removal and cleanup stay app-only for the MVP; the usability pass said so as a gap. Not scheduled.
- **SHIM-2 form 1 done, form 2 skipped.** The shim takes over `git worktree add -b <new> <path> <remote-tracking ref>` (merged #140). **Form 2, `git worktree add <path> <existing-branch>`, is skipped by owner decision**: it needs the frozen `Target::ExistingBranch` in `crates/core/src/types.rs`, which needs a change request. That form still passes through to plain Git unchanged, with no sharing.
- **Dogfood plan approved.** To let Orchestrator-made worktrees reach the shim, **one reversible line** puts the shim directory first on the owner's **login-shell `PATH`**, so the Agent Orchestrator daemon, which inherits the login-shell `PATH`, runs the Tadpole shim. Removing the line undoes it. **It is added only after the shim's pass-through comparison is PASS** (no record of that comparison exists in this repository yet), and **the owner restarts Agent Orchestrator themselves**. No worker edits a shell startup file, the user's global Git configuration or any system setting; those stay hard stops. The dogfood trial was to start after SHIM-2, FIX-1 and FIX-2 merged (#140, #142, #144), which they have.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Remote branch cleanup done by the owner

Reported by the owner 2026-12-08 through the coordinating orchestrator ([S104](sources.md)): the owner **deleted 104 merged remote branches** on the GitHub repository. No worker did this and none is asked to. Two old unmerged branches were not part of it and are an open question below.

## 2026-12-08 App UI design approved: all ten section 6 answers "as recommended"

Decided by the owner on 2026-12-08; relayed by the coordinating orchestrator (session treepool-1) in the UI-0 brief kept outside Git ([S110](sources.md)). The relay is the blanket phrase "all ten answers as recommended"; the owner's literal reply is not in this repository, and this entry is the relayed content, not a quotation. The design is [design/app-ui.md](design/app-ui.md) (PR #233); its section 6 marks each answer DECIDED.

- **Decided, as the recommendation in section 6 reads:** (1) the Dock icon shows only while a Tadpole window is open; (2) Settings is a sidebar item and `⌘,` selects it; (3) the summary popover, not a plain menu; (4) the plain-words rewrites of Launcher coverage (4.6.8) and the grouped attention copy (4.6.7) are approved, so tests that assert the old sentences are changed deliberately in item UI-8, never deleted or skipped; (5) keep the system accent, no brand tint; (6) keep macOS 14 and guard the two macOS 15 calls with `#available`; (7) open the window at first launch only when no repository is enrolled; (8) the attention badge counts groups needing a look; (9) the owner does the click-checks, on macOS 26, with a ten-line script per stage.
- **Question 10 (menu bar attention dot) is not settled.** Its text carried no recommendation, so "as recommended" cannot be taken to mean the dot. The worker read the recommendation in 4.6.1 and item UI-2 (a dot "if feasible") into it. **That reading is the worker's, not the owner's: the owner is asked to confirm it or say no.** Until then UI-2 treats the dot as optional and needs no new asset.
- **Not decided here:** the sizes and layouts in section 4 stay [PROPOSED] until the owner has seen them on a real Mac; no item is started by this entry beyond UI-0.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Open owner questions at the end of the 2026-12-08 session

**These are open questions, not decisions.** The owner paused for the night on 2026-12-08. Work resumes from this list and from the [status update in backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#status-update-2026-12-08-main-at-d872ea9).

1. **T2c, the Tier B schema change.** Approve or change CR-DEPS-1 and CR-DEPS-2 (drafted in [the design](design/tier-b-dependency-sharing.md#10-risks-stop-conditions-and-open-owner-decisions), section 6.2, not applied). T2c and T3 stay unstarted until the owner approves in writing at a gate window.
2. **The flake-fix item.** An item that fixes a flaky test is waiting for an owner decision. The detail of the question is on the orchestrator's board and is **not recorded in this repository**; the repository holds only the open questions at the end of [flakes.md](gates/evidence/flakes.md). The orchestrator should add the exact question here when the owner resumes.
3. **Rust build output against Gate 1 line 4, and the M1b follow-up.** Whether and how a Rust build output enters the Gate 1 line 4 claim (the owner's question in [rust-target.md](gates/evidence/rust-target.md#recommendation), item 5), and whether to run the pre-registered M1b follow-up (2 pairs on this repository and one more Rust workspace, which would need the owner's authorization for a census Rust repository) before any Rust adapter is designed. Not authorized. Line 4 stays as fixed and stays a recorded MISS on the Node census.
4. **Two old unmerged branches.** `ao/clone-backend/reshare` (the 1.10 re-share work; 2 commits not in `main`'s ancestry on 2026-12-08, tip 2026-12-06, no open PR) and `ao/swarm-conformance/swarm-s3-s5` (the WIP 1.8 harness, superseded by 1.8r #49; 1 commit not in `main`'s ancestry, no open PR). Keep or delete is the owner's call; the orchestrator does not delete either.
5. **Still open from before, unchanged:** Tier B on or off by default in the pilot (O1), the dependency scripts policy beyond the measured re-run, whether Tadpole may install a seed for the user, the census growing to 3 repositories above the floor so line 4 can be evaluated, and the gates (Gate 1 as written does not pass; Gates 2 and 5 are the owner's).

This entry changes no frozen contract and no measured number.

## 2026-12-08 Install date: worktrees made before Tadpole was installed are not Tadpole's to manage

Decided 2026-12-08 by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id assigned. The owner's spec: record an install date (epoch) once, at the first service start, never overwrite it on update, and treat any worktree created before it as outside Tadpole's management and counts, so pre-existing plain-Git worktrees stop showing as `missed` and inflating the tray's attention count.

- **Refinement, same day, from the owner:** two dates, not one. The app **install date** (once, immutable) and a per-repository **"managed since"** date (first enrollment, in the registry); a repository's cutoff is the later of the two, and a worktree made before its repository's cutoff is `unmanaged`, with text saying which. **Worker proposal, not an owner decision (relayed as "unless you find a reason against it"):** releasing then enrolling the same repository starts a new "managed since" date; pause and resume do not change it.
- **Built as:** the existing `unmanaged` coverage state (no wire-schema change; the registry schema goes to v2 for `enrolled_at`); creation time is the birth of the worktree's admin directory, falling back to the mtime of its `gitdir` file; the install date is kept in the registry and a sidecar file next to it. The CLI shows the dates from a read-only `epochs.json` the service writes beside its socket, because the wire has no field for them. See [alpha.md](alpha.md) known limit 9 for behavior and caveats.
- **Not decided here:** how an update flow preserves the sidecar (documented in the module header; updates are handled later), and whether to cross-check the date against a clock set far into the future.

This entry changes no frozen contract and no measured number.

## 2026-12-08 GitHub repository renamed to dills122/tadpole

Done 2026-12-08 by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. No source id assigned. The GitHub repository `dills122/treepool` is now `dills122/tadpole` ([measured]: `gh repo view` reports `dills122/tadpole` on 2026-12-08), and GitHub redirects the old name, so old issue, pull request and clone links still work. This answers the "repository name" line left open in [the R1 change request](change-requests/r1-rename-to-tadpole.md): the GitHub name is decided and done; the crates, binaries and paths keep `treepool` until R1 renames them in code. Live issue links in the app UI docs now use the new name; dated records (earlier entries here, change requests, gate evidence, data files) keep the old name as written at the time.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Docs brought in line with `main`

2026-12-08, from the owner's priority list of the same day ("an alpha user reads the docs first, and they must not lie"), relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. [`mvp-sprints.md`](mvp-sprints.md) and [`first-release.md`](first-release.md) now open with a "historical, superseded" banner; the [alpha guide](alpha.md) known gaps (gap 4 states the measured Gate 1 creation cost and the owner's disclosure decision of 2026-12-07 [S94]), the Gate 1 line 4 status ([gate-1.md](gates/gate-1.md)), the shim status in the [tech design](design/tech-design.md) and three older evidence "open" lists carry dated notes. Issues [#186](https://github.com/dills122/tadpole/issues/186), [#187](https://github.com/dills122/tadpole/issues/187), [#188](https://github.com/dills122/tadpole/issues/188). This entry changes no decision, frozen contract or measured number.

## 2026-12-08 R1 change request marked APPROVED, re-counted on `297315b`, extended before the R1 worker runs

Recorded 2026-12-08, from the owner's reminder of the same day ("we are renaming everything to our new naming conventions and the overall app is tadpole"), relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. This **decides nothing new**: the owner's approval of [the R1 change request](change-requests/r1-rename-to-tadpole.md) (items A to J as recommended, prefix `io.github.dills122.tadpole`, 2026-12-07, [S97](sources.md)) stands, and the request's status line now says APPROVED instead of DRAFT, with the checklist ticked and its history kept. The request was re-counted on `297315b` (550 tracked files carry the name, up from 330 on `238ed7e`) and gained three sections written for the R1 worker, all [PROPOSED] and labelled so: **section 7**, post-approval names and hazards the owner did not see when approving (the per-worktree `treepool-managed` file, the launchd plist mark and embedded paths, the dependency-seed hash domain, the per-user directory that the CLI and tray create before the daemon can move it); **section 8**, the live cut-over of the owner's running install with a check for each step and a rollback; **section 9**, the sequencing rule (R1 runs alone; what merges first and what rebases after). Section 7's defaults are confirmed or changed by the orchestrator in the R1 worker's brief and listed in the R1 PR for the owner. R1 has not started. No command that changes the owner's machine was run.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Git hooks: design proposal, owner decision pending

2026-12-08, from the owner's request ("we need to look into how we can support repos with git hooks, they are way too common to not support"), relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. [`design/git-hooks.md`](design/git-hooks.md) is a **worker proposal, not an owner decision**: only an enabled `post-checkout` hook sends a repository to plain Git today (other hooks already clone), and the proposal is to keep the clone path and have the shim run that hook itself after the worktree is complete, with Git's arguments and environment, keeping the worktree if the hook fails. **Decision needed from the owner:** may Tadpole start a repository's `post-checkout` hook. Measurements are [measured] on Apple Git 2.50.1 in disposable directories; real husky, lefthook and git-lfs binaries were not installed. Follow-ups: [#293](https://github.com/dills122/tadpole/issues/293), [#294](https://github.com/dills122/tadpole/issues/294); acceptance of [#183](https://github.com/dills122/tadpole/issues/183) is unchanged.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Owner decision D-H1: the shim may run a repository's post-checkout hook

Decided 2026-12-08 by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. Owner's words: "Yes, the shim may run a repo's post-checkout hook itself, queue it behind R1." This answers D-H1 of [`design/git-hooks.md`](design/git-hooks.md) in favour of rule (a): keep the clone path, resolve the hook file the way Git does before anything is created (plain Git when unsure), run it from the shim after the worktree is complete with Git's arguments and environment, and keep the worktree and return the hook's exit status if it fails (D-H2, approved with it). **Not built:** the work is queued behind the R1 rename ([change request](change-requests/r1-rename-to-tadpole.md)); the design's test-first list is its start. Until then today's rule stands (an enabled `post-checkout` sends the repository to plain Git). Related issues: [#183](https://github.com/dills122/tadpole/issues/183), [#293](https://github.com/dills122/tadpole/issues/293), [#294](https://github.com/dills122/tadpole/issues/294).

This entry supersedes the "owner decision pending" status of the 2026-12-08 hooks entry above and changes no frozen contract and no measured number.

## 2026-12-08 R1 implemented: the rename to Tadpole, as one pull request

Implemented 2026-12-08 on branch `ao/tadpole-rename/r1-rename-to-tadpole`, from the approved [R1 change request](change-requests/r1-rename-to-tadpole.md) (items A to J as approved, prefix `io.github.dills122.tadpole`). Tests first: the migration, wire, guard, shim fail-safe, app-name and bundle-script tests of section 3a and the grep test of section 3b were committed red before the rename. The frozen `api/schema.json` and 20 files in `api/golden/` changed as section 1.1 says (the protocol is `tadpole/0`); no method name, error kind, field or type changed. The post-approval defaults of section 7 (7.1 to 7.9) were used as written; the pull request description lists each so the owner can veto one. The live cut-over (section 8) was not run by the worker and needs the owner's word.

This entry changes no frozen contract beyond the approved ones and no measured number.

## 2026-12-08 Owner decisions 2026-12-08 (cleanup default, T2c, Rust, VFS, CI, old branches, design record, E7, brand, signing, UI wording)

Decided 2026-12-08 (evening) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git ([S111](sources.md)). The owner's answers are quoted as relayed, one per item. They answer the owner questions listed in [the end-of-session entry](#2026-12-08-open-owner-questions-at-the-end-of-the-2026-12-08-session) (items 1, 3, 4 and the Gate 2 part of 5) and the decision issues named below. Where an answer needs code, the code is **not** changed by this entry; the issue that carries it is named.

1. **Cleanup default, [#166](https://github.com/dills122/tadpole/issues/166): "CHANGE to 14 days inactive (all other gates, dry run, confirmation stay; setting adjustable)."** The default of the `inactivity_days` setting changes from 30 to 14. Every other cleanup rule stays: the 5-minute `changing` refusal, the merged and clean checks, the dry run and the confirmation. The setting stays adjustable. **Built (2026-12-08, core lane PR, "Fixes #166"):** the built-in default, the daemon's app-setting default and the tests now say 14 days; the 5-minute settle, the merge and clean checks, the dry run and the confirmation are untouched, and the setting and the per-repository override stay adjustable. [measured by the updated unit tests; not re-run on a real Mac] Superseded: "30 days" in the 2026-12-05 entry above. The Swift settings screen keeps a 30-day fallback for the moment the service cannot be reached; that is a follow-up, not part of this change.
2. **T2c schema change (CR-DEPS-1, CR-DEPS-2, `deps_share`), [#168](https://github.com/dills122/tadpole/issues/168): "DEFERRED until after alpha; marker-file opt-in stays."** The frozen schema is not changed for the alpha. Tier B stays off by default and is turned on per repository by the `<git common dir>/tadpole/deps-share` marker file, as built. This also answers O1 for the alpha (see item 7). #168 stays open, label `later`. This supersedes the "T2c ... stays unstarted until the owner approves" wording only in that approval is now scheduled after the alpha, not refused.
3. **Rust build output, [#170](https://github.com/dills122/tadpole/issues/170): "does NOT count toward Gate 1 line 4; park Rust sharing and the M1b repeat; the app keeps only the Cargo shared-target-dir warning."** Gate 1 line 4 stays as fixed and stated in [gate-1.md](gates/gate-1.md): Rust build output is not part of it. Rust sharing is parked, not scheduled, and the pre-registered M1b follow-up in [rust-target.md](gates/evidence/rust-target.md) is not run. The only Rust behaviour the app keeps is the warning about a shared Cargo target directory. [#226](https://github.com/dills122/tadpole/issues/226) (the dogfood measurement) stays open.
4. **VFS and Gate 2, [#192](https://github.com/dills122/tadpole/issues/192): "PARKED, not scheduled."** Track V (V.1 to V.6) and Gate 2 are parked: no item is scheduled, no Gate 2 record will be written, and the swarm's "pause at Gate 2" rule has nothing to pause on until the owner restarts the track. The clone backend is the product. Nothing is deleted: `vfs/`, [vfs-v1.md](gates/vfs-v1.md), the V.2 evidence and the backlog items stay as the record. Lines that read as scheduled now say "parked, not scheduled" ([README](../README.md) had none; [mvp-sprints.md](mvp-sprints.md), [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md), [backlog v1](superpowers/plans/2026-12-05-treepool-mvp-backlog.md), [how-it-works.md](how-it-works.md), [gates/README.md](gates/README.md) and the [charter](swarm-charter.md)).
5. **CI gating of docs data files and `vfs/`, [#190](https://github.com/dills122/tadpole/issues/190): "KEEP STRICT, no change."** `docs/` data files nobody is seen to read and `vfs/` keep failing closed (both macOS and Linux jobs run). The sensitivity paragraph in [ci.md](ci.md) stays as written and gets one dated line. No script or workflow changed.
6. **Two old unmerged branches, [#176](https://github.com/dills122/tadpole/issues/176): "ARCHIVE AS TAGS then DELETE the remote branches."** Done 2026-12-08, checked before and after. `ao/clone-backend/reshare` was at `6356ee9698faed2bccfea44393538ea7fb003ae9` and is kept as the annotated tag `archive/clone-backend-reshare`; `ao/swarm-conformance/swarm-s3-s5` was at `f51f4d54e06269842ddef848fdbd6e13c34f4e50` and is kept as the annotated tag `archive/swarm-conformance-swarm-s3-s5`. [measured: `git ls-remote` showed each tag peeling to the branch tip, then the two branches were deleted and nothing else.] To read one: `git fetch origin tag archive/clone-backend-reshare`.
7. **Tier B and pnpm design questions, [#189](https://github.com/dills122/tadpole/issues/189): "CONFIRM AS BUILT (O1, O3, O4, O7, O8 = the answers the code implements)"; pnpm Q1 to Q7 "MOOT"; hook budget stays 30 s.** The answers, each checked against `main` on 2026-12-08 [inferred: code read]:
   - **O1** default for the pilot: **off**; opt-in by the per-repository marker file `<git common dir>/tadpole/deps-share` ([`deps_hook.rs`](../crates/git-shim/src/deps_hook.rs)). This is the alpha answer; item 2 defers any setting.
   - **O3** who makes the seed: **only from the user's own install**; Tadpole does not run an install for the user.
   - **O4** reuse rule: **content hash at capture, shape hash on each reuse** (the content hash again after any doubt, as built in `crates/core/src/deps/`).
   - **O7** Yarn berry and pnpm 12: **left out** (a berry lockfile is detected and not handled; `deps/pm/yarn_classic.rs`).
   - **O8** seed location: **inside the repository's Git common directory**, `<git common dir>/tadpole/deps/`.
   - **Q1 to Q7** of [node-pnpm-engine.md](design/node-pnpm-engine.md#7-open-owner-questions): **moot**. NB1 ran and was NO-GO, and the pnpm engine items are on hold (the [Node dependencies entry](#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold)). Nothing is deleted from the note.
   - **Hook time budget:** stays **30 s** ([`BUDGET`](../crates/git-shim/src/deps_hook.rs)) until a measurement says otherwise. Gate 1c measured 17.8 s for one clone of a large tree [measured, noisy]. The budget is still PROPOSED in the code comment, not measured.
   - **Not covered by this answer:** O2 (answered 2026-12-08 in the Gate 1c entry), O5 (a Gate 1c approval) and O6 (the T2c schema change, deferred by item 2). Both design files carry a dated "decided" note and keep their original text.
8. **E7 real-snapshot test, [#210](https://github.com/dills122/tadpole/issues/210): "ACCEPT THE STAND-IN for alpha; run the privileged test after alpha."** The pinned-file stand-in in [e7.md](gates/evidence/e7.md) is accepted for the alpha. The privileged test `real_snapshot_holds_blocks_after_removal` (`TREEPOOL_E7_PRIVILEGED=1`, needs root on a disposable image) runs after the alpha. **Caveat the owner asked to keep:** the Space and Cleanup screens say "freed X", and on a Mac with local snapshots that number can differ from the space actually returned; the wording is to be fixed in UI-6. #210 stays open, label `later`.
9. **Brand, [#191](https://github.com/dills122/tadpole/issues/191).** Answers to the questions in [brand.md](brand.md#5-open-questions-for-the-owner-not-decided-here): **(1)** **Undercurrent confirmed as the app mark** (Pip stays the alternate). **(3)** **System font, no custom typeface.** **(7)** **ASCII-only terminal art**, no setting. **(8)** **The public repository and brand files are accepted**; the brand stays all rights reserved (item 4 of the licence entry). **(2)** and **(4)** were answered earlier (name availability R1b, 2026-12-07; asset licence, 2026-12-08) and are now marked answered in `brand.md`. **(5) Provenance:** the concept images are **AI-generated under the owner's direction.** Recorded as given. Because copyright in AI-generated images may be limited or unavailable, a **hand-made or commissioned final mark is advisable before a wider launch** (this is the repository's note, not legal advice; the owner has not asked for one now). **(6)** the native check of the `.icns` and the menu bar template stays an owner click-check item, now a line in [#175](https://github.com/dills122/tadpole/issues/175).
10. **Signing identity, [#297](https://github.com/dills122/tadpole/issues/297): "option A: sign with the existing individual membership; credit Shrimpworks in About, README and site; owner may move to an organization later (Team ID would change then)."** Release signing uses the owner's existing individual Apple Developer membership. The Shrimpworks credit goes in the About screen, the README and the site. No new membership or fee is needed now. The Team ID is part of the signing identity, so a later move to an organization changes it. The packaging step **6.1a no longer waits on an organization membership** ([#177](https://github.com/dills122/tadpole/issues/177)). #297 stays open for the About build; the exact name and URLs for the credit are still asked of the owner there.
11. **UI-8 wording, [#242](https://github.com/dills122/tadpole/issues/242) and [#229](https://github.com/dills122/tadpole/issues/229): "APPROVED as written in docs/design/app-ui.md 4.6.7 and 4.6.8."** The Attention and Launchers wording of [app-ui.md](design/app-ui.md) sections 4.6.7 and 4.6.8 is approved as written. The decision labels are removed from both issues; the build stays with UI-8.

**Recorded, not decided here (done work, relayed with the same brief):** the README "Why" section was rewritten in plain language ([#303](https://github.com/dills122/tadpole/pull/303), merged); the R1 rename to Tadpole is merged ([#302](https://github.com/dills122/tadpole/pull/302); see the R1 implemented entry above); the always-on service is installed on the owner's account as of 2026-12-08 (reported by the owner, [unverified] here: this repository cannot check the owner's machine); and the hooks decision D-H1 was already recorded in the entry "Owner decision D-H1" above, unchanged.

This entry changes no frozen contract and no measured number.

## 2026-12-08 Owner decision: alpha distribution is one signed and notarized app download

Decided 2026-12-08 by the owner; relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. For the alpha, distribution is **one thing: a signed and notarized app as a download (a GitHub Release asset, DMG or zip) on this repository.** Other offerings (`.pkg`, Homebrew, an install script) are expanded later, once there are real users; no design or issue is made for them now. Signing identity stays as decided in [option A](#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording) (item 10). **Not built.** The design that follows from it is the proposal below.

## 2026-12-08 Design proposal (not a decision): install and setup for the alpha

Proposed 2026-12-08 by worker session treepool-197 at the owner's request ("a real install, build and configuration setup all hashed out", relayed by the coordinating orchestrator in a brief kept outside Git; no source id), narrowed the same day to the distribution decision above. [`design/install-and-setup.md`](design/install-and-setup.md) describes the signed app that carries the CLI, daemon and shim, a first-run screen and a `tadpole setup` / `tadpole uninstall` pair driven by one install manifest, an upgrade order taken from the R1 cut-over, a tag-driven release workflow that signs only if the owner has added credentials (with the owner's by-hand steps and an unsigned fallback for testers), and a small build plan. **Nothing in it is decided** except the distribution choice (**superseded in part by the entry below: all eight questions are now answered**): the seven open owner questions are in its [section 11](design/install-and-setup.md#11-owner-decisions). The build plan is filed as issues [#335](https://github.com/dills122/tadpole/issues/335) to [#353](https://github.com/dills122/tadpole/issues/353) (label `release`; #344 and #346 closed as folded in). No code, frozen contract or measured number changes.

## 2026-12-08 Owner decisions on the install and setup design (section 11)

Decided 2026-12-08 (evening, explicit) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. The owner's answers to the eight questions of [`design/install-and-setup.md` section 11](design/install-and-setup.md#11-owner-decisions), as relayed:

1. **Approved** (DMG, programs carried in the app, first-run screen, `tadpole setup` as one engine; `.pkg`, cask and `install.sh` deferred).
2. **Approved** ("PATH line: yes, one reversible line, preview, default No, removal by exact line, zsh/bash/fish").
3. **Approved** (drag to Applications; programs copied to `~/.tadpole/bin`; the login agent follows the recorded app path, [#341](https://github.com/dills122/tadpole/issues/341)).
4. **Approved as written.** 5. **Approved** (manual updates only). 6. **Approved.** 8. **Approved** (tags `v0.1.0-alpha.N`, always a pre-release).
7. **Differs from the recommendation. The owner chose "SIGNED FROM DAY ONE":** the release workflow `release.yml` is **allowed** (an explicit exception to the swarm rule against CI changes), and **the first alpha is NOT published until the owner has added the signing secrets and the approval gate; no unsigned public pre-release.** "Unsigned builds stay for the owner's own testing only (artifacts, not a published release)."

**Supersedes** the recommendation of item 7 (and the unsigned-fallback wording) in the proposal entry above and in the first version of the design; the design is updated to match. The owner's step-by-step signing checklist is [`release/owner-signing-checklist.md`](release/owner-signing-checklist.md). **Not built.** The build order and what can start now are in the design's [section 10.4](design/install-and-setup.md#104-what-can-start-now-and-what-waits-for-the-owner). This entry changes no frozen contract and no measured number.

## 2026-12-08 Standards drafted (not decided): core tenets, Swift and macOS guide, review checklist

Drafted 2026-12-08 by worker session treepool-199 at the owner's request ("a good steering and guidance document for this repo on Swift macOS development ... and set a core tenet of standards for the project and apps"), relayed by the coordinating orchestrator in a brief kept outside Git; no source id assigned. [`standards/`](standards/README.md) holds sixteen proposed core tenets, a Swift and macOS guide for the `app/` package, a one-page PR review checklist and a Rust stub. **Nothing in it is decided**: each file is marked "DRAFT FOR OWNER APPROVAL", the owner edits and approves, and no tenet binds until they say so. Open for the owner: approve, edit or drop each tenet (tenet 10, no telemetry, has no recorded decision behind it yet), and whether the checklist becomes required reading in worker briefs. This entry changes no frozen contract and no measured number.

## 2026-12-09 Owner approves the core tenets and the review checklist

Decided 2026-12-09 (explicit) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. The owner's answers, as relayed, to the draft in [`standards/`](standards/README.md) (entry of 2026-12-08 above):

1. **"APPROVED all 16 core tenets as the project's guideposts."** [`standards/core-tenets.md`](standards/core-tenets.md) is now APPROVED.
2. **"CONFIRMED tenet 10 (no telemetry, no network calls without consent) as a rule."** This was the one tenet with no earlier recorded owner decision.
3. **"The review checklist docs/standards/review-checklist.md is REQUIRED reading in worker briefs and quoted in reviewer prompts."**

The Swift and macOS guide is approved as a reference; its open recommendations (toolchain pinning, sandboxing, `SMAppService` versus the plist route, a formatter config) stay open and need their own decision. `standards/rust-notes.md` stays a draft stub. The three gaps the guide listed became issues [#378](https://github.com/dills122/tadpole/issues/378) (raw error text in three models), [#379](https://github.com/dills122/tadpole/issues/379) (no `os.Logger`, no View-menu sidebar item) and [#380](https://github.com/dills122/tadpole/issues/380) (unchecked `Sendable` sites). This entry changes no code, no frozen contract and no measured number.

## 2026-12-08 As-built architecture documentation

2026-12-08, owner request relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git (no source id assigned): "a nice detailed tech design, architecture overview; go stage by stage and piece by piece". [`docs/architecture/`](architecture/README.md) now holds the as-built architecture of Tadpole (15 pieces with diagrams), written from the code on `main`; it supersedes the pre-build [tech design](design/tech-design.md) for anything built, and both that file and [how-it-works.md](how-it-works.md) carry a banner saying so. This entry records documentation only: it changes no decision, frozen contract or measured number, and where an older document disagrees with the code the new pieces say so.

## 2026-12-09 Design proposal (not a decision): trust and provenance for the first public alpha

Proposed 2026-12-09 by worker session treepool-205, on the owner's request "we need to ensure we can show and provide proof the app is safe/legit" (relayed by the coordinating orchestrator in a message kept outside Git; no source id assigned). [`design/trust-and-provenance.md`](design/trust-and-provenance.md) sets out the proof set (Apple signature and notarization, GitHub build attestations, checksums, an SBOM, a dependency policy, a no-network audit script, a `tadpole trust` report, a safety-evidence page) and a launch checklist; [`trust.md`](trust.md) is the user-facing draft. **Nothing is decided**: the owner's yes/no items are in [#387](https://github.com/dills122/tadpole/issues/387), the work is tracked in [#386](https://github.com/dills122/tadpole/issues/386). Findings recorded as measured on 2026-12-09: private vulnerability reporting, secret scanning and branch protection are off while `SECURITY.md` relies on the first. This entry changes no code, no frozen contract and no measured number.

## 2026-12-09 Owner request: sign on your own Mac; the GitHub route becomes optional

Requested 2026-12-09 by the owner (explicit); relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. The owner's reason, as relayed: signing through GitHub CI (an environment plus six secrets) is "too painful". The request: a sign-on-my-Mac path that needs only the Developer ID Application identity already in the login keychain and an App Store Connect API key stored once with `xcrun notarytool store-credentials` (profile `tadpole-notary`).

What changed: [`scripts/release-local.sh`](../scripts/release-local.sh) (one command; checks first, then builds, signs, notarizes, staples, checksums and checks; `--publish-draft` makes a draft pre-release only) and the docs, [Sign on your own Mac](release.md#sign-on-your-own-mac) and the matching section of the [owner signing checklist](release/owner-signing-checklist.md). The GitHub environment and six secrets stay documented and become **optional, later**; no workflow file was changed. **Supersedes** only the wording of the 2026-12-08 entry (install decision 7) that the first alpha waits for "the signing secrets and the approval gate": the first alpha still is not published unsigned, but the signing may now be done on the owner's Mac. Every other part of decision 7 stands (signed and notarized from day one, draft pre-release, the owner's click publishes). The real signed run has not happened and needs the owner's keychain and Apple credentials [unverified on a real Mac].

## 2026-12-09 Owner request: stable, fast CI; two verdicts, INFRA for a starved runner (proposals, not decisions)

Requested 2026-12-09 by the owner (explicit, "angry about wasted time and money"); relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. The request: CI must be stable, pull request runs fast, the required check on `main` must complete reliably, no flaky results, no queue jam; keep only what needs macOS on a macOS job; a starved macOS job is retried once and then reported as INFRA, not as a test failure; stale required checks are only proposed for removal, never changed by a worker.

What changed (worker session 233, one PR): `check` is the ubuntu verdict, a new job `mac` is the macOS verdict with an INFRA outcome, release verification also requires green macOS jobs, tighter timeouts. Measurements, the failure-cause table and the proposals that need the owner (macOS run on code PRs, a paid runner with cost figures, the exact ruleset change, the stale CodeQL workflow, the nightly that has not completed): [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md); the rules: [ci.md](ci.md#the-two-verdicts-2026-12-09). Open, owner decides: P1 to P4 in the measurements page. No repository setting was changed.

## 2026-12-09 Owner order: stop the flaky tests, remove tests that give no value

Ordered 2026-12-09 (explicit) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. The order, as relayed: "Stop doing tests on random strings that are flakey tests, remove any test that doesnt provide value." It applies to tests that scan binary strings, grep documentation or prose, pin the wording of text that is not an API contract, depend on build layout or host state, or assert wall-clock time, sleeps or free disk space. It does not apply to tests that protect removal, cleanup, journal, recovery, crash safety or clone isolation: those are made deterministic, never deleted. This overrides checklist line 3.3 ("no test deleted") for this one pass. Outcome and the list of deleted tests: [`test-prune.md`](test-prune.md). The old-name scan (`naming.rs`) is dropped, not rewritten; the R1 change request carries a "superseded" note.

## 2026-12-09 Owner orders: real-volume tests leave the normal tiers; the macOS tier reports, it does not block

Ordered 2026-12-09 (explicit, urgent) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. (1) `main` kept going red from tests that need the runner's real disk tooling (latest: `clone::probe::tests::hfs_image_is_unsupported_not_apfs`, `hdiutil create` refused on the shared runner). Every test that needs a real mounted volume or a host disk service moves to the opt-in nightly `measure` lane, or is deleted when the same behaviour is covered deterministically elsewhere; removal, cleanup, journal and recovery tests are kept, never deleted. Outcome: 66 tests found by a measured probe, 0 deleted, 66 in `measure`; the normal tiers make no `hdiutil` call: [test-prune.md, section 7](test-prune.md#7-tests-that-need-a-real-volume-2026-12-09), [ci.md, "The real-volume rule"](ci.md#the-real-volume-rule-2026-12-09-owner-order). (2) Final, "option B": pull request CI gets no new jobs; on `main` the macOS tier never decides a commit's verdict (`check`, the ubuntu job, does); on a real macOS failure a small ubuntu job opens the issue "macOS tier failing on main", or comments on the open one, and a human closes it (the nightly full run is behind it); a starved or cancelled macOS job stays silent INFRA; the release gate stays strict and unchanged: [ci.md, "The macOS report"](ci.md#the-macos-report-2026-12-09-owner-decision-option-b). Open, owner decides: the `rust`, `swift` and `mac` check runs still end red on a real macOS failure, because masking them would need a change to `scripts/ci-mac-gate.sh`; they are not the verdict and nothing but the release gate reads them.

## 2026-12-09 design decisions

Decided 2026-12-09 (explicit) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. This entry records, in one place, the owner's answers to the update design ([`design/updates.md`](design/updates.md), questions U1 to U14), the launcher setup design ([`design/launcher-setup.md`](design/launcher-setup.md), questions L1 to L8), the updater decision taken after the updater spike (session treepool-247, kept outside Git), and the CI and process rules restated that day. No code, workflow or release file is changed by this entry.

**A. The updater decision.** The owner, verbatim as relayed: "Go with Sparkle for the app bundle plus the existing Finish updating step. Skip the Homebrew tap. Draft the revised updates.md and record all the design decisions in docs/brief.md."

- **Sparkle 2 replaces the app bundle only.** The helpers stay copies under `~/.tadpole/bin`; launchd and the shim are **not** pointed into the bundle. The app then relaunches, sees its helpers are newer than `install.json`, and shows the existing **Finish Updating** banner, which runs `tadpole setup` (with `--keep-app`, [#435](https://github.com/dills122/tadpole/issues/435) and [PR #490](https://github.com/dills122/tadpole/pull/490), merged since). Plan, configuration, failure matrix, slices and the questions that remain: the revised [`design/updates.md`](design/updates.md).
- **The Homebrew tap is skipped.**
- **Tenet 10.** This decision is the owner's consent, under [tenet 10](standards/core-tenets.md#10-no-telemetry-and-no-network-calls-without-consent), for **one** opt-in network client in the app (Sparkle), off by default (`SUEnableAutomaticChecks` NO), with no automatic install in the alpha (`SUAutomaticallyUpdate` NO). It changes [install decision 5](design/install-and-setup.md#11-owner-decisions) ("manual updates only, the app makes no network call") only to that extent. It covers nothing else.
- **One new secret:** the EdDSA signing key lives in the owner's login keychain, made with Sparkle's `generate_keys`. No worker sees it. Not yet created; slice 1 needs the owner for that step.
- **Known gap and prerequisite:** an interrupted `tadpole setup` followed by a rerun deletes the only complete `previous/` backup ([#494](https://github.com/dills122/tadpole/issues/494)); the updates design makes its fix a prerequisite of slice 1 and promises no recovery for that window until then.
  - **Superseded 2026-12-09 (worker change, pending merge):** the gap is closed in code by the #494 fix: a rerun keeps the `previous/` copy of an upgrade that never passed its check, so `--rollback` still restores the complete old pair [measured on a fake service in tests; unverified on a real Mac]. See [install guide](install.md#8-update) and [design/updates.md](design/updates.md#8-failure-matrix).
- **Still open for the owner** (listed in the revised design, section 10): where the appcast is hosted, and key custody and whether releases stay on `release-local.sh` only. **Superseded the same day: both are answered, see [the entry on update feed hosting and key custody](#2026-12-09-owner-decision-appcast-hosting-and-key-custody).**
- **Superseded, marked and not deleted** ([`design/updates-own-updater.md`](design/updates-own-updater.md) keeps the old text and reasoning): the own-updater **slices 2 and 3** (journaled swap supervisor, state snapshot, self-quit and progress UI, `--from`, `--resume`, `--auto`, `--status`, `update.json`, `quiesce`); owner question **U4** (own updater, not Sparkle; it is the old plan's proposal row **U-10**) is reversed; owner questions **U2 and U3** (curl network code, GitHub Releases feed; the old plan's rows U-3 and U-1) are moot because Sparkle makes the request and reads an appcast; the **Homebrew tap and cask** option of the spike.

**B. The 14 update answers (U1 to U14): accepted as recommended, except where the Sparkle decision supersedes them.** U1 to U14 are the **numbered owner questions of section 13** of the old plan ([`updates-own-updater.md`](design/updates-own-updater.md#13-open-questions-for-the-owner)), not its "Proposal U-n" rows of section 1 (U-1 to U-10), which number differently (for example question 4 asks about row U-10; row U-4 is "verify before execute"). Status after the Sparkle decision:

| # | Answer | Status after the Sparkle decision |
|---|---|---|
| U1 | Opt-in, off by default; one request | **Kept** (Sparkle configured so, `design/updates.md` section 4). Sparkle, not `tadpole`, makes the request. |
| U2 | Network through `/usr/bin/curl` | **Superseded (moot):** Sparkle does the network. |
| U3 | GitHub Releases feed now, `update.json` later, no own signing key | **Superseded:** the feed is a Sparkle appcast; one new EdDSA key now exists by decision A. |
| U4 | Own updater, **not** Sparkle (old row U-10) | **Reversed** by decision A. |
| U5 | Alpha is the only channel; no automatic alpha to stable move | **Kept.** |
| U6 | A signing identity change means a manual download | **Kept.** |
| U7 | A rollback may lose the registry's last minute of records; migrations are expand-then-contract | **Kept** as a rule for the daemon's owner; the snapshot-based rollback that motivated it is superseded. |
| U8 | Keep the previous version until the next successful update; a note after 30 days | **Kept for the helpers** (`tadpole setup` keeps one previous version); the app is reinstalled from the kept previous DMG by hand. |
| U9 | No automatic install in the alpha | **Kept** (`SUAutomaticallyUpdate` NO, `SUAllowsAutomaticUpdates` NO). |
| U10 | No daemon `quiesce` or graceful-stop change request yet | **Superseded (moot):** there is no swap supervisor to need it. |
| U11 | Swap tested on the owner's Mac plus a second macOS user account | **Kept** for the one real Sparkle update and the Finish Updating step. |
| U12 | Doc wording; no "Skip this version" | **Kept** (Sparkle's own window decides its buttons; the About text is ours). |
| U13 | `update.json` release-script change not before slice 2 | **Superseded:** the release-script change is the appcast step of the new slice 1. |
| U14 | A quiet minute with no live progress is accepted | **Moot:** there is no supervised swap; Sparkle shows its own progress. |

**C. The 8 launcher answers (L1 to L8): all accepted as recommended.** (L1) the PATH line plus a relaunch is the primary route; `launchctl setenv`, a login item and any change inside another program's bundle are rejected; `tadpole launch` comes later only if apps ignore the login shell. (L2) no vendor settings files in the first release. (L3) add `claude_desktop`, `codex_cli`, `cursor`, `vscode` and `jetbrains`, plus an additive `app` field in the spool, with independent review and a check of the frozen files first. (L4) the guided test uses the real registry, is marked as a test and is released automatically. (L5) "Not seen in 7 days" is shown; programs that are not installed are hidden. (L6) the Orchestrator relaunch wording carries a warning. (L7) hand tests on the owner's Mac, one session of about 15 minutes. (L8) launch support for Orchestrator, Claude CLI and desktop, Codex CLI and desktop, OpenCode, Cursor and VS Code; Zed, Windsurf, Gemini and JetBrains are listed as "found, not supported yet". Nothing is built by this entry.

**D. CI and process rules, restated** (they build on the entries of 2026-12-09 on stable CI and on the macOS report; the numbers and mechanism are in [`ci.md`](ci.md)): **no new pull request CI jobs**; **the macOS tier on `main` is report-only** (it never decides a commit's verdict; `check`, the ubuntu job, does); **the release gate stays strict and unchanged**; **one pull request per task** (several commits inside it, never one PR per item); **a starved or cancelled runner is INFRA**: it never blocks a merge to `main` and never opens an issue, but it is not a pass either, so **INFRA never releases** (the release gate needs a real green macOS run, [`ci.md`](ci.md)).

## 2026-12-09 Owner decision: `worktrees.inspect` answers from the stored look; removal never does (#326) [SUPERSEDED, see the revert below]

Decided 2026-12-09 by the owner on issue #326 ("answer the read-only inspect from the stored look when recent and refresh in the background; destructive calls keep their own fresh look") and relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. This changes the earlier contract "`worktrees.inspect` always looks fresh" (superseded; the 305 ms p50 [measured, as reported on the issue] was the cost). What changed (worker PR for #326, #332 and #203): inspect shows the stored look, refreshed in the background when old, and makes a fresh look only when there is none or a removal call came after it; no removal or cleanup call reads a stored look (they re-read Git and the disk, as before), and each of them retires the stored looks for inspect, so the removal confirmation's own inspect is fresh. Not decided here: any schema change for #332 (a measured-state and a reason for a missing last-activity time); that is a proposal for the owner, see the PR. #203: the lock part was already done (#253); the 200,000-file cap is unchanged.

## 2026-12-09 Owner decision: revert the stored-look path of `worktrees.inspect` (#326)

Decided 2026-12-09 by the owner after a second-opinion review of PR #496, relayed by the coordinating orchestrator (session treepool-1); the reasons are on issue #326 (comment of 2026-12-09, written with this change; the review report is kept outside Git). **Supersedes** the entry above: `worktrees.inspect` always takes a fresh look again (`Look::Fresh`, as before PR #496). Reasons: (1) honesty: the reply mixed a stored look of any age with a live merge answer stamped `checked_at` now, and the schema has no field for the look's age (a frozen file), so a stale "clean, ready to remove" read as current (checklist 4.3); (2) no consumer: the only shipped caller of inspect is the removal confirmation, which needs a fresh look, so the saving reached nobody. The #326 wish (a faster detail pane) stays open as a wish, to be built with the detail pane and an age field if the owner approves one. The #203 above-cap test and the corrected `docs/alpha.md` gap 3 are kept, and so is the test that no removal call reads a stored look. No schema change.

## 2026-12-09 Launcher setup, slice 1 built (read-only); owner answers L3, L5 and L8 applied

Built 2026-12-09 by worker session treepool-249 on the owner's answers to [`design/launcher-setup.md`](design/launcher-setup.md) section 13, as relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. **L5:** the text of `tadpole status`, `tadpole coverage` and the app's launcher row says "not seen in 7 days" instead of `missed`/"Not seen yet" (the wire word and `--json` are unchanged), and the CLI text leaves out catalog programs that are not installed and not seen. **L3:** the daemon names `claude_desktop`, `codex_cli`, `cursor`, `vscode`, `jetbrains` (and `opencode`, from L8) and the shim records an additive, optional `app` name in the spool line ([shim-spool](gates/evidence/shim-spool.md)); no frozen file was touched (`launcher` is a free string in `api/schema.json`). **L8:** the supported set is Orchestrator, Claude Code and Claude desktop, Codex terminal and desktop, OpenCode, Cursor and VS Code; Zed, Windsurf, Gemini CLI and JetBrains are "found, not supported yet". New: `tadpole launchers list [--all]` and `tadpole launchers verify <name|all>`, read-only. **Not built (slice 2, needs the setup engine):** Set up and Undo, the guided test, the app's Launchers section (and hiding not-installed programs in the app), doctor lines. L1 (PATH line plus relaunch as the primary route) and L2 (no vendor settings file) are respected by building nothing that writes. This entry changes no frozen contract and no measured number.

## 2026-12-10 Force removal under the relaxed idle policy built (#540, owner answer Q35)

Built 2026-12-10 by worker session treepool-312 on the owner's answer Q35 ("yes", [batch 5](#2026-12-09-and-2026-12-10-owner-answers)); no new owner decision and no source id. Force removal now asks the relaxed idle policy in its review and recheck; the plain engine, bulk cleanup and every other rule are unchanged. The rehearsal on a real Mac found two more causes: the force review rewrote the worktree's index (fixed: `git diff-index`), and a worktree edited within the inactivity period is refused as "activity unknown" because the service records no activity time (#370). The second **needed an owner decision, not made here** (it loosens a deletion rule beyond what Q35 names) [**ANSWERED 2026-12-10: parked, see [the entry below](#2026-12-10-owner-decision-park-621-force-removal-of-a-recently-edited-worktree)**]; the proposal and the evidence are in [gates/gate-5.md](gates/gate-5.md#update-2026-12-10-run-7-with-the-relaxed-idle-policy-for-force-540). Force works on a worktree quiet for the inactivity period (S12-10b PASS, [measured]) and not yet on a recently edited one (S12-10 FAIL). The uninstall run stays NOT RUN (Q36, the clean-account QA, #351). Gate 5 is not declared passed here.

## 2026-12-10 Launcher setup, slice 2 built (Set up and Undo through the PATH line)

Built 2026-12-10 by worker session treepool-282 on the owner's answers L1 to L8 of [`design/launcher-setup.md`](design/launcher-setup.md) (entry of 2026-12-09 above), as relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. New: `tadpole launchers setup <name>` and `tadpole launchers undo <name|all>`, both with `--dry-run` and `--json`, and the app's Launchers section with Set Up…, Undo… and Check Again and a plain-words preview sheet. **L1:** the only mechanism is the PATH line plus a relaunch; nothing calls `launchctl setenv`, adds a login item, changes another app's bundle, or quits or restarts a program. **L2:** no vendor settings file is read or written. **L5:** not-installed programs are hidden in the app unless asked for. **L6:** the Orchestrator relaunch sentence carries the warning. The record is additive in `~/.tadpole/install.json` (a `launchers` map and `path_line.by_launchers`); undo removes only what was recorded. No frozen file was touched. This entry records a build, not a new owner decision; the wording on screen is [PROPOSED] for the owner's review, and nothing was tried on a real Mac with a desktop app [unverified on a real Mac].

## 2026-12-09 Owner decision: appcast hosting and key custody

Decided 2026-12-09 by the owner (answers 1 and 2 of the owner's question list, relayed by the coordinating orchestrator, session treepool-1, in a log kept outside Git [S114]). **Closes questions 1 and 2 of [`design/updates.md`](design/updates.md) section 10.**

- **Hosting (final):** a Cloudflare Pages site at `https://tadpole.shrimpworks.dev`; the appcast is `https://tadpole.shrimpworks.dev/appcast.xml`, and that exact URL is the app's `SUFeedURL`. It is not a github.com URL. DMGs stay GitHub release assets. The owner owns `shrimpworks.dev`; its DNS is on Cloudflare.
- **Source and release:** the site is the `site` branch of this repository, never `main` (so a site or appcast change starts no macOS CI run). Cloudflare is linked to the repository by the owner's own click (Cloudflare's Git integration); **there is no deploy token on the owner's Mac or in Git**. The release script pushes the appcast to `site` only.
- **Key custody (yes):** the Sparkle EdDSA private key lives only in the owner's login keychain, never in a GitHub secret. The release script comes with slice 1.
- **Supersedes** the hosting options A, B and C and the recommendation of A in `design/updates.md` section 5 (kept there, marked).
- **Still pending, not decided here:** the maker name for the site credit (a marked placeholder), and whether the Cloudflare setup is later built as code. **Superseded 2026-12-09 (second half): the Cloudflare setup is built as code with OpenTofu, state in a private R2 bucket; see [X1 and X2](#2026-12-09-and-2026-12-10-owner-answers).** The maker name is still pending.
- Vendor facts (Cloudflare Pages limits and Git integration, how Sparkle fetches an appcast) were read from the vendors' pages on 2026-12-09 [S113]; the ones not found there are labelled **[unverified]** in the design.
- **Built the same day (slice 1, one pull request; worker implementation, not a decision):** Sparkle 2.10.1 in the app, off by default, the opt-in switch and **Check now** in About (moved to Settings > Updates on 2026-12-11), the release script changes (`scripts/release-local.sh --publish-appcast` publishes the appcast in a separate step after the release is public, which is the implementation's choice, not the owner's), and `scripts/sparkle-keygen.sh` for the owner's one key. **Needs the owner once:** the key (`bash scripts/sparkle-keygen.sh --write`), the Cloudflare project, and one real update on a real Mac. **Tenet 10:** this is the consent already recorded in decision A of the entry "2026-12-09 design decisions" above for one opt-in network client; the audit now names it as its one exception and covers nothing else.

## 2026-12-09 Owner decision: archive the one-shot evidence harnesses and the raw run data by annotated tag [S114]

Decided 2026-12-09 by the owner on the refactor trackers #454 (items A1, A2 and the Gate 1 evidence harness), #450 (raw run data) and the open follow-up of [`test-prune.md`](test-prune.md) section 6; relayed by the coordinating orchestrator (session treepool-1). The owner answered yes to: archiving the five BO-7 harnesses `g1e_*.rs` and `g1c_space.rs`, retiring the Gate 1 evidence harness tests (`g1_space`, `g1b_space`, `g1d_space`, `latency`, `latency_cold`), and archiving the raw evidence and gate data. The method is an **annotated git tag plus a stub and rewritten links, never a silent delete**. It **supersedes** item 4 of the 2026-12-08 owner decisions ("Nothing is deleted: `vfs/`, ... stay as the record") only for these files: the measurements stay valid and nothing is marked superseded. The tags, all on `main` at `db6c7ea17a553dba57127983def826546292ad69` and pushed alone (no `v*` tag):

| Tag | Holds | Restore |
|---|---|---|
| `archive/conformance-g1e-g1c-harnesses-2026-12-09` | `g1c_space.rs`, `g1e_go.rs`, `g1e_python.rs`, `g1e_jvm.rs`, `g1e_swift.rs`, `g1e_cpp.rs` (10,378 lines, 101 tests of which 16 `#[ignore]` recorders) | `git checkout archive/conformance-g1e-g1c-harnesses-2026-12-09 -- crates/conformance/tests/<file>.rs` |
| `archive/conformance-g1-latency-harnesses-2026-12-09` | `g1_space.rs`, `g1b_space.rs`, `g1d_space.rs`, `latency.rs`, `latency_cold.rs` (8,248 lines, 75 tests of which 15 `#[ignore]` recorders), and their four `scripts/ci-tiers.txt` lines | `git checkout archive/conformance-g1-latency-harnesses-2026-12-09 -- crates/conformance/tests/<file>.rs`, then re-add the `target ... extended` line |
| `archive/docs-run-data-2026-12-09` | 543 raw data files (79,121 lines, 11.6 MB) under `docs/gates/data`, `docs/usability/data`, `docs/spikes/results`, `docs/spikes/node-deps/data` | `git checkout archive/docs-run-data-2026-12-09 -- <dir>`; each directory has a `README.md` and an `ARCHIVED.sha256` |

Kept on purpose: every Markdown summary and driver or summarizer script, `docs/gates/evidence/*.md`, `docs/gates/data/t1c/fixture`, the other evidence tests (`indexer`, `deps_seed`, `build`, `snapshots`, `swarm`, `metadata_scale`, `corpus_census`, `s2_idle_disk`, `mmap`), the removable-volume lock half of `collect.rs` (owner: defer), and `selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` (nightly tier). Outcome, test counts and the list of what was checked: [`test-prune.md`](test-prune.md) section 8.

## 2026-12-09 Owner decision: retire the dormant re-share lane, archive the ignored benchmarks and the npm tree verifier (#453, #179)

Decided 2026-12-09 by the owner and relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. The owner said **yes** to retiring the dormant re-share lane ([#453](https://github.com/dills122/tadpole/issues/453) items 8 to 10, [#179](https://github.com/dills122/tadpole/issues/179)) and ruled that retired code is **archived by an annotated git tag plus a short stub, never silently deleted**. This **supersedes in part** the 2026-12-06 decisions "Re-share ships off by default... dormant code" (item 1) and D8: re-share is no longer dormant code in the tree, it is gone from it. Whether to build re-share again is a new owner decision and a new design (E4, E5 and the closed-fd mapping case in the [tech design](design/tech-design.md) are unresolved and stay unresolved).

What was done (one worker PR, several commits): three annotated tags were made on the `origin/main` tip `db6c7ea17a553dba57127983def826546292ad69` before any file was deleted, and only those tags were pushed: `archive/reshare-lane-2026-12-09`, `archive/measurement-harness-2026-12-09`, `archive/npm-verify-tree-2026-12-09`. What each holds and how to restore it (`git checkout <tag> -- <paths>`): [archived/core-retirements-2026-12-09.md](archived/core-retirements-2026-12-09.md). Removed: the re-share engine and its tests, `CloneBackend::reshare_many` and its configuration, the re-share settling in recovery, the conformance `s2_idle_disk` and `mmap` suites, one ignored parity test, four ignored benchmark and recorder tests, and the npm `verify_tree` verifier with its 8 tests. Kept: the frozen trait methods (`CloneBackend::reshare` answers `Skipped { Unsupported }`), reading the `reshare` record kind, and a recovery that **reports** a leftover kept original and deletes nothing. The evidence documents and raw data under `docs/gates/` are unchanged apart from notes that the harness is archived. Item 10 note: the product npm check is `npm ls --all --offline` alone; the lockfile-against-tree check that the gate-1c corrected rule (NC-1) described was never wired into the product, and it is now archived rather than wired. Test counts before and after are in the pull request. [measured: counts from `cargo test -- --list` on the commit before and after.]

## 2026-12-09 and 2026-12-10 owner answers

Answered 2026-12-09 (batches 1 to 3) and 2026-12-10 by the owner on the 40 numbered questions and two extra decisions of the owner's question list, relayed by the coordinating orchestrator (session treepool-1) in a log and a question list kept outside Git [S117]. Batch 1 was "all rec except 12 GPG, 13 read first, 20 later": every answer below marked **yes** or **as recommended** was given that way, and the exceptions are marked. "Rec" is the orchestrator's recommendation printed with each question. Several answers were already acted on and recorded in their own entries; those are linked, not repeated. This entry records the answers; it changes no code, workflow or setting, and no frozen contract or measured number. Nothing here was checked on the owner's machine, and what the repository can show (read-only `gh api` calls and the files) is labelled with the date it was read.

### Answered

| # | Question | Answer | Status and where it is recorded |
|---|---|---|---|
| 1 | Appcast hosting | **Final: Cloudflare Pages** at `https://tadpole.shrimpworks.dev`; the appcast is `https://tadpole.shrimpworks.dev/appcast.xml`, **not** a github.com URL (the rec was a GitHub release asset; the owner chose Cloudflare Pages after discussion, confirmed in batch 2). DMGs may stay GitHub release files. The release script pushes the appcast to a `site` branch, never `main`. Cloudflare Pages free-tier limits are [unverified]. | Recorded in [the appcast entry](#2026-12-09-owner-decision-appcast-hosting-and-key-custody) and built in slice 1. |
| 2 | Sparkle signing key | **Yes.** The EdDSA key lives only in the owner's login keychain, never in a GitHub secret; the owner keeps an offline backup (a lost key means a manual download for every user); releases stay on `scripts/release-local.sh`. A script for the owner's one key was promised and now exists (`scripts/sparkle-keygen.sh`). | Same entry. The key itself is not made yet: `scripts/release-local.sh` refuses while `scripts/sparkle-public-key.txt` holds the placeholder [inferred: script read 2026-12-10]. |
| 3 | Retire the re-share lane (#453, #179) | **Yes**, archived by an annotated tag plus a stub, never a silent delete. | Done; [the retirement entry](#2026-12-09-owner-decision-retire-the-dormant-re-share-lane-archive-the-ignored-benchmarks-and-the-npm-tree-verifier-453-179), [archived/core-retirements-2026-12-09.md](archived/core-retirements-2026-12-09.md). |
| 4 | Archive the finished research harnesses (`g1e_*.rs`, `g1c_space.rs`; #454, #452) | **Yes**, by annotated tag. | Done; [the archive entry](#2026-12-09-owner-decision-archive-the-one-shot-evidence-harnesses-and-the-raw-run-data-by-annotated-tag-s114). |
| 5 | Archive the evidence and gate data (#450) | **Yes**, the same way. | Same entry. |
| 5b | The removable-volume lock half of `collect.rs` (no production caller, about 340 lines): delete or wire | **Defer.** Safety-adjacent, not worth touching yet. | Kept on purpose, as the archive entry says. |
| 6 | Retire the Gate 1 evidence harness tests (`g1*`, `latency*`) | **Retire, together with #4.** | Same archive entry; [test-prune.md](test-prune.md#8-gate-1-evidence-harnesses-archived-owner-decision-2026-12-09). |
| 7 | Keep `selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image` | **Keep, in the nightly tier** (it needs a real volume). | Kept, as the archive entry says; the nightly lane is described in [ci.md](ci.md#the-real-volume-rule-2026-12-09-owner-order). |
| 8 | Private vulnerability reporting (#387) | **Yes.** | The owner clicks. `gh api repos/dills122/tadpole/private-vulnerability-reporting` returned `enabled: true` on 2026-12-10 [measured]. |
| 9 | Secret scanning, push protection, Dependabot security alerts | **Yes.** | Read on 2026-12-10 [measured: `gh api repos/dills122/tadpole`]: secret scanning `enabled`, Dependabot security updates `enabled`, **push protection `disabled`**. Push protection is still for the owner to switch on. |
| 10 | Protect `main`: require a pull request and the `check` status | **Yes.** | Not applied yet: the one ruleset `main` has exactly the rules `deletion`, `non_fast_forward` and `required_signatures` on 2026-12-10 [measured: `gh api repos/dills122/tadpole/rulesets/28907076`]. The exact change is proposed in [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md); question 28 (keep required signatures) is answered in batch 5 below (applied, signatures kept). |
| 11 | Build provenance attestations (#391) and a CycloneDX SBOM | **Yes** (the owner had said yes earlier). | The SBOM is in the release workflow; the attestation is not ([release.md](release.md)). **Reopened by question 27**, answered in part in batch 5 below (KEEP attestations, how is open): attestations need an Actions build, and releases are built on the owner's Mac. |
| 12 | Sign release tags | **Yes, with GPG, not SSH.** **Owner exception to the rec**, which was SSH. | Not built: no script or workflow signs a tag today [inferred: files read 2026-12-10]. The earlier proposal in [trust-and-provenance.md](design/trust-and-provenance.md) said "a key the owner chooses"; the key is GPG. A worker that adds tag signing uses `git tag -s` with GPG, never an SSH signing key. |
| 14 | cargo-deny job (#396) | **Yes, nightly only, no new pull request job.** | Not built: `deny.toml` is in the tree and `.github/workflows` has no cargo-deny job on `8c36a180` [inferred: grep 2026-12-10]; #396 is open. The nightly is the place for it. |
| 15 | #371 low-space admission is not wired | **Warning only**: say so in the app wording and drop the "decline" mode for the first release. | #371 is open on 2026-12-10 [measured: `gh issue view`]. |
| 16 | #370 `last_activity` is never written | **Leave as is.** Cleanup uses the live check; the column is dropped later. | #370 is closed on 2026-12-10. |
| 17 | #208 local merge | **Remote only.** | #208 is closed on 2026-12-10. |
| 18 | #293 the clone path runs `post-index-change` twice | **Accept and document.** | Documented in [design/git-hooks.md](design/git-hooks.md#9-filed-separately) by the pull request that carries this entry. #293 is open on 2026-12-10. |
| 19 | #173 shim environment variable leak (+3 ms per call) | **Later.** | #173 is open. |
| 19b | #248 a reason on missed coverage (needs a change request to the frozen `api/schema.json` and core `types.rs`) | **No, for now.** The `tadpole launchers verify` command covers the need. | #248 is open; no frozen file changes. |
| 19c | #258 epoch backfill | **Close it** (it would only raise the cutoff and worsen the under-count). | #258 is closed on 2026-12-10. |
| 19d | The inspect cache (#326) reverted after a second review | **Agree, the cache stays reverted.** | Matches [the revert entry](#2026-12-09-owner-decision-revert-the-stored-look-path-of-worktreesinspect-326). |
| 21 | Live checks (about 15 minutes): `tadpole shim install` then a git call from Claude Code and `tadpole status` showing `claude_cli` managed; the app polish click-check list; the menu bar icon reset | **Yes**; the owner schedules it. | Not done by the repository; the list is [usability/app-polish-click-check.md](usability/app-polish-click-check.md). |
| 22 | Clean-account walkthrough on a second macOS user (#351) | **Yes, once before wider sharing.** | #351 is open on 2026-12-10. |
| 23 | Rollback folders | **As recommended:** keep `~/.tadpole/rollback-r1` a few more days and then delete it; keep the alpha backup until the next update works. | The owner's machine; [unverified] here. |
| 24 | Paid macOS runner | **Not now.** The macOS tier on `main` is report-only and releases sign on the owner's Mac. | Consistent with [ci.md](ci.md#the-macos-report-2026-12-09-owner-decision-option-b). |

### Extra decisions (not numbered questions)

- **X1 (2026-12-09, batch 2): build the Cloudflare setup with OpenTofu.** The Pages project, the custom domain `tadpole.shrimpworks.dev` and its DNS record are written as code instead of dashboard clicks; the owner said "I like OpenTofu" and gave no cost or benefit limit. **Conditions:** workers write the code only and never run `plan` or `apply` and never hold the Cloudflare token (**waived for one task by X3, 2026-12-10**; kept here as written); the owner runs them in their own shell with a scoped API token in an environment variable, never in Git; `tofu` is installed on the owner's Mac. One click authorizing the GitHub connection for the Pages git source is probably still needed [unverified]. This **answers the "still pending" item** "whether the Cloudflare setup is later built as code" in [the appcast entry](#2026-12-09-owner-decision-appcast-hosting-and-key-custody): yes. The code is in `infra/cloudflare/`, and its README said nothing in it had been applied (**superseded 2026-12-10**: X3 below applied it once; the README now records that run).
- **X2 (2026-12-09, batch 3): OpenTofu state goes in a private Cloudflare R2 bucket** (S3-compatible backend), not a local file. **Amends X1**, whose condition "state stays local and gitignored" is **superseded** (kept above, marked). The owner: "we usually put OpenTofu state in storage on Cloudflare buckets". **Conditions:** the bucket is private; the R2 access keys are secrets that live in the owner's shell only, never in Git and never with a worker. The bootstrap (the bucket has to exist before the backend can use it) and state locking on R2 are **[unverified]**; R2 free-tier limits are **[unverified]**. `infra/cloudflare/backend.tf` is the code for this.
- **X3 (2026-12-10, owner): one worker may run the Cloudflare OpenTofu steps once.** For this one task only, a worker ran `tofu init`, `plan` and `apply` from `infra/cloudflare/` against the owner's real Cloudflare account, using the owner's `.env` in a throwaway shell. This **waives for that task only** the X1 condition "workers never run `plan` or `apply` and never hold the Cloudflare token"; X1 stands for every other task and run. **Conditions:** apply only a saved plan that is exactly 3 to add, 0 to change, 0 to destroy; no import, no delete, no hand-made Cloudflare resource, no DNS edit by hand; no secret or account id in any file tracked by Git, report, PR or comment. **Result [measured]:** backend init on R2 and `use_lockfile = true` worked unchanged; the first apply failed with HTTP 401, error 8000011, until the owner re-checked the Cloudflare GitHub connection; the second apply created the 3 resources. Detail is in the [README](../infra/cloudflare/README.md#first-real-run-2026-12-10). The owner still deletes the API token and sets the Pages Preview branch to None by hand.
- **X4 (2026-12-10, owner): one empty commit to the `site` branch to start the first Pages deploy.** One signed, empty commit, normal push, no force, to `site` only (never `main`), from a throwaway clone, and no repository or Cloudflare setting changes. **Result [measured]:** the production deployment succeeded and `https://tadpole.shrimpworks.dev/` and `/appcast.xml` returned HTTP 200.

- **X5 (2026-12-10, owner): real releases go through GitHub Actions, not on the owner's Mac and not by hand.** `scripts/release-local.sh` becomes a **fallback and a dev tool**. **Final answers the same day, relayed by the orchestrator (session treepool-1) after the first version of this entry, which called (a) pending:** **(a)** the Sparkle EdDSA private key **may** be a GitHub secret (`SPARKLE_ED25519_PRIVATE_KEY`) in the protected environment `release`, and the owner keeps an offline backup; this **supersedes owner answer 2 of 2026-12-09** ("never a GitHub secret"; kept as written in its row and in [updates.md](design/updates.md)); **(b)** **no bridge release**: alpha.2 waits for this CI route, rehearsed; **(c)** the one-click owner approval on the environment `release` is **kept for every release** (required reviewer); **(d)** attestations are **option A** (`actions/attest` in a separate `attest` job, tag runs only), which resolves the "how is open" of question 27. **Also decided in the build, for the owner to overrule:** the release tag is made on GitHub's web page so the owner types no release command (a web-made tag is not GPG-signed, which sits against answer 12), the notes come from `docs/release-notes/<version>.md` at the tag, and the appcast reaches `site` by the contents API with a job-level `contents: write` token. The appcast does not change when the draft is made: a separate workflow, `appcast.yml`, commits it to `site` only after the owner publishes the release. Built by the worker session treepool-314 in [PR #619](https://github.com/dills122/tadpole/pull/619); see [release.md](release.md#release-in-ci-the-path). **Not run for real**: no tag run, no attestation, no appcast commit, no real key backup; the unsigned manual run on the branch passed ([release.md, section 6](release.md#6-what-is-and-is-not-verified)). Nothing secret was created or set by the worker.

### Batch 5 (2026-12-10): questions 26 to 32, 34 to 36, 37 to 39 and 41

The owner answered these on 2026-12-10, relayed by the coordinating orchestrator (session treepool-1) from the same log kept outside Git [S117]; the owner's literal words are not in this repository. Each answer is the owner's; the right-hand column is what the repository or a read-only `gh` call shows, labelled. Questions 25, 33 and 40 have no answer recorded here (see the end of this section). Earlier entries are not changed; where one is now overtaken it carries a marker pointing here.

| # | Question | Answer | Status and where it is recorded |
|---|---|---|---|
| 26 | Gate 5 removal end-to-end | **Yes, it is P0.** The **removal rehearsal record counts as Gate 5** evidence. | [gates/gate-5.md](gates/gate-5.md) is the record; see question 34 for the verdict. |
| 27 | Attestations (#391) versus an Actions build | The owner chose **KEEP attestations**, so **question 11 stays yes**. **How is open**: it waits for an owner decision on options. No plan is stated here. | **Open.** Releases are built on the owner's Mac ([question 2](#answered), [question 24](#answered)) and attestations need an Actions build; nothing in this entry chooses between them. |
| 28 | The `main` ruleset | **Repository settings applied:** private vulnerability reporting, secret scanning and push protection are on; the `main` ruleset requires a pull request and the `check` status, and **signatures are kept** (`required_signatures` stays). | Supersedes the "not applied yet" and "push protection `disabled`" notes in rows 9 and 10 above, which stay as written for the day they were read. Settings are the owner's; **not re-read by this entry** [unverified]. |
| 29 | Close #169 and #180 | **Yes, closed.** | Not re-read here [unverified]. |
| 30 | Tier B | **Parked.** | Nothing is built for it. |
| 31 | #332 and #364 | **Parked.** | Open and parked; no work. |
| 32 | Labels and milestones | **Yes**, and the milestone is **`alpha.2`**. | Labels and milestone are tracker settings, not files [unverified]. |
| 34 | Is Gate 5 passed? | **Passes CONDITIONALLY.** Two conditions: **fix #540** (force removal), and **run the uninstall in the clean-account QA ([#351](https://github.com/dills122/tadpole/issues/351))**. | Replaces "Gate 5 is not passed" in the Pending list above. The record [gates/gate-5.md](gates/gate-5.md) was written before this answer and still says it "does not pass the gate"; it is **not edited** here. The swarm's pause at Gate 5 ([charter](swarm-charter.md) section 1) ends only when both conditions are met [inferred from "conditionally"; the owner did not say so in these words]. |
| 35 | Force removal (#540) under the relaxed idle policy | **Yes**, force removal may use the relaxed idle policy. | #540 is the fix named in question 34. |
| 36 | The uninstall run | **Yes: run it with the clean-account QA, in one session.** | Joins [question 22](#answered) ([#351](https://github.com/dills122/tadpole/issues/351)). |
| 37 | Rust build output: a docs page only | **Yes, docs page only.** | [rust-build-output.md](rust-build-output.md) (no code, no setting changed). |
| 38 | Outside tools | **Name sccache** as the compiler cache to try; **Kache was seen but is not endorsed.** | Same page, "Compile caches". |
| 39 | Build settings | **Yes**, add a short build-settings tip to the page. Only measured or documented facts. | Same page, "Build settings tip" ([S118](sources.md)). |
| 41 | When to cut alpha.2 | **Cut alpha.2 soon. Do not wait for the updater test.** alpha.3 will test the in-app update. | [release/alpha2-checklist.md](release/alpha2-checklist.md) (sections 0 and 6.3). The tag-signing key (question 12) is recorded there too. |

**Not answered as of this entry:** question 25 (the grooming proposal), question 33 (the grooming verdicts) and question 40 (closing #226). No recommendation for them is adopted here. Question 27's method stays open until the owner decides among the options.

### Pending (no answer recorded yet)

- **13: the AI-assisted development disclosure wording** in [trust.md](trust.md) ("How it is built"). The owner will read it first. Recommended: yes after reading. Still open on [#387](https://github.com/dills122/tadpole/issues/387).
- **20: the About screen** ([#297](https://github.com/dills122/tadpole/issues/297)). Answered **later**: the maker name as it is to be shown is still to be supplied by the owner; the URLs follow from question 1 (`https://tadpole.shrimpworks.dev`). Decision 10 of the [2026-12-08 owner decisions](#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording) (credit Shrimpworks) stands.
- **25 to 40, no answer recorded as of 2026-12-10** [**SUPERSEDED 2026-12-10, batch 5: questions 26 to 32, 34 to 36 and 41 are answered in the next section, question 27 only in part; 25, 33, 37 to 40 are covered below; the text is kept as written**]. Questions 25 to 33 come from the backlog grooming report (grooming proposal; Gate 5 removal end-to-end; attestations versus an Actions build; the `main` ruleset; closing #169 and #180; Tier B; #332 and #364; labels and milestones; the grooming verdicts). Questions 34 to 36 are the Gate 5 record ([gates/gate-5.md](gates/gate-5.md), PR #545): whether Gate 5 is passed, force removal (#540) under the relaxed idle policy, and the uninstall run with #351. Questions 37 to 40 come from the Rust build-output sharing spike: a docs page only, naming external tools, the swarm build settings and closing #226. Each has an orchestrator recommendation in the list kept outside Git; **a recommendation is not an answer, and none of them is adopted by this entry.** Until the owner answers in writing, nothing depends on them, and in particular **Gate 5 is not passed** (the record says it "does not pass the gate"; the swarm pauses there, [charter](swarm-charter.md) section 1). [Superseded for Gate 5 by question 34 below: it passes conditionally.]

### Process rules set by the owner

These restate the owner's orders of 2026-12-09 and 2026-12-10 in one place; the first four also appear in section D of [the 2026-12-09 design decisions](#2026-12-09-design-decisions) and in [ci.md](ci.md).

1. **One pull request per task.** Several commits inside it, never one PR per item, test, crate or file group; split only for truly independent parts owned by different workers. Every merge to `main` starts a macOS run, so merges and pushes do not come in bursts. (Owner, 2026-12-09, after a burst of small PRs jammed review, merge and CI.)
2. **No new pull request CI jobs.** Pull request CI stays the cheap ubuntu checks.
3. **The macOS tier on `main` is report-only.** It never decides a commit's verdict (`check` does); a real macOS failure opens or updates one issue; the release gate stays strict.
4. **A starved or cancelled macOS runner is infrastructure (INFRA), not a test failure.** It never blocks a merge to `main` and never opens an issue, but it is not a pass, so INFRA never releases.
5. **Product before CI.** Work on stable CI is not a side quest: workers spend no effort on CI or flake work unless the task is about CI. A one-off flake on a test the pull request did not touch is reported and re-run, not patched around. (Builds on the MVP-only rule of 2026-12-07 above.)
6. **The OpenCode Go plan hit its usage limit (2026-12-09)** during the pilot, so it is not relied on for build work; the pilot's detail is kept outside Git. This records the outcome only and is not a ban on a later trial.
7. **Never Grok (owner rule, 2026-12-09, permanent).** No Grok model and no Grok harness for any purpose: implementation, review, pilot or fallback. If a tool or default would pick one, choose another model or stop and ask. The owner gave no reason; none is recorded.
8. **HIGH RISK pull requests get two independent reviews.** The native review, and a second review by the other model family on the same head; the worker fixes what the second finds before reporting done. Written into the [swarm charter](swarm-charter.md#4-merge-rule) (rule 7) by the pull request that carries this entry.

The worker concurrency limit in the charter is changed in the same pull request: **6 stays the ceiling, 4 to 5 is the practical number** ([charter, section 2](swarm-charter.md#2-concurrency)); the earlier "at most 6, five main slots plus one flex slot" is superseded there and kept as marked text.

## 2026-12-10 About screen: maker credit (issue #297)

Owner answer relayed 2026-12-10 by the coordinating orchestrator (session treepool-1), in a brief kept outside Git; no source id assigned. The maker is **Dylan Steele**, credited under **Shrimpworks** ("Made by Shrimpworks"). Built by worker session treepool-309: the About screen shows "Made by Dylan Steele at Shrimpworks" through one constant, `AboutLinks.creditForm`. **The owner confirmed that form on 2026-12-10** (relayed by the orchestrator, session treepool-1). **Final answer (owner, Q20, 2026-12-10):** the maker's site is `https://dsteele.dev` and the Shrimpworks page is `https://shwimp.studio`; both are set in `AboutLinkSet.current` (https only, nothing else), and About shows five links (**superseded 2026-12-11**: About shows two links; the other three are under Help and information in Settings, [below](#2026-12-11-about-cut-down-owner-request)). Superseded: the 2026-12-09 line "the maker name is still pending" (above). See [the usability note](usability/about-297/README.md). [unverified on a real Mac]

## 2026-12-10 Owner decision: PARK #621 (force removal of a recently edited worktree)

Owner decision 2026-12-10, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. **Park [#621](https://github.com/dills122/tadpole/issues/621) and document it for alpha.2.** The proposal in [gate 5, run 7](gates/gate-5.md#update-2026-12-10-run-7-with-the-relaxed-idle-policy-for-force-540) (force overrides "activity unknown" when the worktree's own file times were read and are recent) is **not adopted now**: no rule is loosened and no code changes. The other options named on the issue (record an activity time in the service, which reverses the #370 "leave as is" decision, or say so in the app) are not chosen either.

What ships: Force Remove refuses a worktree edited within the inactivity period (14 days by default), answers "unavailable" and deletes nothing. It works on a worktree quiet for that period [measured: S12-10b, run 7]. Documented in the [alpha.2 release notes](release-notes/0.1.0-alpha.2.md#known-issues), [alpha.md](alpha.md) (known gaps, item 7) and [trust.md](trust.md) (what removal does). The install guide describes no force removal, so it is unchanged. [gates/gate-5.md](gates/gate-5.md) keeps S12-10 as FAIL and calls it a known limitation. #621 is labelled `later`. This entry records a decision and its documentation, not a fix; #540 stays open for this one remaining case.

## 2026-12-11 Release route rehearsed with rc1 and rc2; rc2 installed, so alpha.2 is the first real update test [S120]

Facts of 2026-12-10 and 2026-12-11, relayed by the coordinating orchestrator (session treepool-1) from the owner's checks and read from GitHub Actions; evidence in [S120](sources.md). This entry records what happened and what it means for the alpha.2 plan; it makes no new rule.

- **The CI release route was rehearsed twice.** `v0.1.0-alpha.2-rc1` (run 48669283839) passed `verify`, `build`, `sign` and `attest` and **failed at `publish`** on the tag-name check; #626 fixed that. `v0.1.0-alpha.2-rc2` (run 48680184442, built from `ffe63429`) went **green on all jobs**: the DMG was signed with the Developer ID, notarized and stapled and Gatekeeper said `Notarized Developer ID`; attestation verified for the DMG, `SHA256SUMS` and the SBOM; the Sparkle EdDSA signature verified against the public key committed in the repository.
- **The appcast job refused the rehearsal tag, as designed.** When the owner published the rc2 draft, the `Appcast` run (48685043872) printed that a rehearsal never goes into the live appcast and exited with code 2 (a red run, the guard working). The live appcast was untouched: still the empty placeholder, `site` still at `5c76d0eb` [measured 2026-12-11].
- **The owner's live install was swapped to rc2 (build 464).** The build number (`CFBundleVersion`, which Sparkle compares) is the commit count: rc2 is build 464 on `ffe63429`. A real alpha.2 on that same commit would also be 464 and the in-app updater would offer nothing, so a real, docs-only commit lands on `main` first and the real tag is made after it. **The Sparkle update from rc2 to the real alpha.2 (a higher build) is the first real in-app update test.** This supersedes the 2026-12-10 plan (answer 41) that left the in-app update test to alpha.3; answer 41's "cut alpha.2 soon" stands. The test has **not** been run [unverified].
- **Still unverified:** the real appcast commit on publish (the contents-API commit to `site`, and the live feed matching the signed one), a clean-account walkthrough ([#351](https://github.com/dills122/tadpole/issues/351)), and the real in-app update itself.

The updated documents are the [alpha.2 release notes](release-notes/0.1.0-alpha.2.md), the [alpha.2 release-day checklist](release/alpha2-checklist.md) (sections 0, 3.0, 6.3 and 8) and the [release guide](release.md#a-rehearsal-tag--rcn-try-the-whole-route-publish-nothing).

## 2026-12-11 Owner decision: a no-Terminal Finish updating, design first

Decided 2026-12-11 (explicit) by the owner; relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. The owner finds the Terminal step of **Finish updating** a problem: today, after the app is updated, the person is told to paste `/Applications/Tadpole.app/Contents/Helpers/tadpole setup` into Terminal. On the owner's Mac that Terminal run stopped once on a service-stop race ([#627](https://github.com/dills122/tadpole/issues/627)), and Sparkle's relaunch hung because an open sheet made AppKit drop the quit ([#647](https://github.com/dills122/tadpole/issues/647)). **Decision: yes, a no-Terminal Finish updating, where the app runs the helper refresh itself after the person agrees, with progress and a plain result; design document first, no code yet.** The design is [`design/finish-updating.md`](design/finish-updating.md) (not built). It expands slice 2 of [`design/updates.md`](design/updates.md#10-build-plan-estimates-and-open-questions). It does not change the earlier rules: Sparkle stays opt-in and off by default, no automatic install in the alpha (U9), the PATH line is asked first, and nothing outside `~/.tadpole` is written without consent.

**The owner's answers to the design's six questions, the same day (2026-12-11, relayed by the coordinating orchestrator, session treepool-1, in a message kept outside Git; no source id assigned):** (1) consent **once per update**, one press of Finish Update; (2) the offer **opens by itself once per new build**, running nothing; (3) **no in-app undo** in the alpha, a Copy button for the `tadpole setup --rollback` line after a failed run; (4) the Terminal line stays behind a **"Do it in Terminal instead"** disclosure for one release; (5) **differs from the recommendation** (which was alpha.3): **alpha.3 is a fix-only release** and Finish updating stays the Terminal step in it, now reliable with the fixes of #646, #650 and #651; **the in-app finish ships in alpha.4**, because alpha.3's quit fix (#650) first helps when updating *from* alpha.3, so alpha.4 is the first update delivered by a fixed updater and the real end-to-end test; the gate is the update rehearsal harness (`scripts/rehearse-update.sh`, #652) passing against the new code plus a GUI run on the owner's real Mac; (6) **two sequential tasks**, one pull request each: the CLI flags first, then the app. Recorded in the design's [section 12](design/finish-updating.md#12-decisions-owner-2026-12-11). Nothing in [`trust.md`](trust.md) changes for alpha.3 because of this design.

## 2026-12-11 Owner decision: Setup Stop waiting after five minutes [S123]

Explicit owner instruction to worker treepool-367, 2026-12-11 ([S123](sources.md)); this answers the previously undecided [#662](https://github.com/dills122/tadpole/issues/662). **Yes:** after five minutes on Setup's working screen, offer **Stop waiting**, with a plain confirmation that ends the app-side wait and releases setup's quit hold. The setup program may still be finishing or may have stopped; leave it alone whenever the runner cannot prove interruption is safe. Nothing is undone by ending the wait. Finished steps stay recorded, reopening shows the retained run or result, and a second setup cannot start while that run remains active; the existing install-record lock also governs other setup processes. Continue later from the recorded steps, as in [install and setup](design/install-and-setup.md#5-tadpole-setup-the-first-run-screen-and-tadpole-uninstall). This is the current Setup sheet's escape path; the [in-app Finish updating design](design/finish-updating.md) remains a separate task. Its implementation is **HIGH RISK**, requires two independent reviews of the exact head, and stays draft with `needs-owner` until the owner has seen it on a real screen. Verification is headless; workers show no window and do not merge.

## 2026-12-11 Owner decision: import two Swift skills as text only

The owner authorized IMPORT-SWIFT-SKILLS in the worker task of 2026-12-11 (session treepool-363; message kept outside Git; [S122](sources.md)). Import SwiftUI Pro at `f2920b63995263f57b3e198674e89a602efba6d2` and Swift Concurrency at `3b1580d8398e0b5408b3bf0bada0e941a1cfc642` as audited Markdown plus MIT licenses, mirroring PR #620. No code runs on import; no tool/plugin/hook install. Both skills remain subordinate to the approved Swift guide, AGENTS.md and the charter. The spike and [issue #694](https://github.com/dills122/tadpole/issues/694) are background proposals; this decision approves the text import only. The UI verification ladder is referenced by that issue only. [The import record](../.codex/AI-CENTRAL.md#swift-text-skills-added-2026-12-11) holds exact provenance; [the differences note](standards/imported-swift-skills.md) keeps project rules explicit. No frozen contract, deployment target or language setting changes.

## 2026-12-11 Owner request: every main-window screen uses the full width (FIX-PAGE-WIDTH)

Owner request 2026-12-11, with four screenshots at a window about 1100 pt wide, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned. Overview, Space, Launchers and Settings stopped at a fixed width and were left-aligned, leaving an empty strip on the right, while the Worktrees table filled its pane. **Decision: full width.** Every screen's content uses the whole pane, with the same padding on the left and the right, and its edges line up with the table screens; prose wraps at that width. Built as one shared page container (`ScreenPage`); the 720 pt cap on the text screens and the 640 pt cap on the Settings form are removed. This supersedes the [inferred] "content column max 640" row of [design/app-ui.md 4.2](design/app-ui.md#42-exact-sizes-proposed), kept there as struck text. The change does not merge until the owner has looked at it on a real screen. [measured offscreen; unverified on a real screen]

## 2026-12-11 About cut down (owner request)

Owner request 2026-12-11, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git; no source id assigned: "our About screen is way too busy, cut it down a lot: Icon, build/version, name, then 1-2 links in the footer area, keep it simple." Built by worker session treepool-360 (implementation choices, not owner decisions, are marked as such):

- **About** shows the app icon, the name, "Version x (build)", the credit line "Made by Dylan Steele at Shrimpworks" as a small footer line (kept: the owner-confirmed credit of 2026-12-10 and decision 10 of 2026-12-08, "credit Shrimpworks in About"), exactly **two links** (Project page on GitHub, Website `https://tadpole.shrimpworks.dev`) and Close. No paragraph, no scroll area. **Finish Updating…** still appears there while an update waits (the handover of #670 is unchanged). Choosing the two links and keeping the credit line is the worker's choice, for the owner to look at.
- **Settings > Updates** (new section): the opt-in daily switch (off by default), **Check now** (or "Open the Releases page" in a copy that cannot update itself), the same disclosure text About carried (unchanged wording), the installed programs' version and Finish Updating. Sparkle wiring, the quit and relaunch guards are unchanged.
- **Settings > Help and information** (new section): the speed line ("about three times as long in a repository of many small files", the #554 honesty line), the license line (Apache License 2.0), Report a problem, Read the license and the two maker links of Q20 (2026-12-10).
- Supersedes "About shows five links" in the 2026-12-10 entry above. Held for the owner's eyes before merging; **the owner passed it on a real screen in the final1 check (SE1, AB1), 2026-12-11**, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no source id assigned. Since FIX-PAGE-WIDTH (#695) removed the Settings width cap, the two sections use the full page width.

## 2026-12-12 Owner decisions: Swift architecture round 2, nine answers [S124]

Decided 2026-12-12 (explicit) by the owner on the nine open questions of the Swift architecture health report (round 2; tracking issue [#730](https://github.com/dills122/tadpole/issues/730)); relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; evidence in [S124](sources.md). The report's ADR-1 to ADR-9 are proposals until a work package lands them; this entry records only the owner's answers. Question numbers are the report's.

- **Q1. Wire-compatibility rule (ADR-1): yes.** Additive within `tadpole/0`; tolerant decoding for advisory enums, strict for safety-bearing values; new fields optional for one release; one cross-version fixture pair per contract change. Built by work package WP1; the rule text is ADR-1 in [the Swift guide](standards/swift-macos-guide.md#25-architecture-decisions-adrs) (written by WP1, not here).
- **Q2. Skew banner wording during the update window: held.** The owner has not decided the wording. Nothing that changes what the person sees ships until they do.
- **Q3. One new UI-free `TadpoleCore` target: yes.** Shared words, formatting, clocks, quit and update policy, install layout and `BlockingWork` get one home (work package WP4). No other new target.
- **Q4. The in-app Git and disk scan in Space is a named, read-only exception: yes.** It stays in the app for now, recorded as an exception to "the app never reads Git or the registry itself" in the guide's [section 8](standards/swift-macos-guide.md#8-the-daemon-client) and in [architecture 10](architecture/10-app.md). It only reads (`git ls-files --others --ignored`, a directory walk), changes nothing, and runs when the person asks. **Moving it to the daemon is a post-MVP candidate** and gate work, not part of this decision. **Ended 2026-12-30 with the Space screen ([S147](sources.md)).**
- **Q5. Supported size: 5,000 worktrees per repository.** The app promises to work at that size. Recorded in the guide's [limits section](standards/swift-macos-guide.md#limits-the-app-promises). Beyond 5,000 is not promised; after the transport framing fix (WP5) 10,000 is expected to be comfortable, and a paging change to the frozen API is not planned below 20,000 rows. The 5,000 figure is the owner's choice of what to support, not a measurement.
- **Q6. Space scans when the window is hidden: keep running; stop on discard.** Hiding the window does not stop a Space scan the person started. Discarding the Space screen (switching repository, closing it) does (already so since swift-audit B1, #727). **Ended 2026-12-30 with the Space screen ([S147](sources.md)).**
- **Q7. Guardrails: yes.** (a) The Swift warnings ratchet and the lifetime test kit in `scripts/check.sh`, with no new CI job. (b) Automatic macOS runs for pull requests that touch `app/Sources/Client` and `app/Sources/App/Window`: **yes in principle**, but it needs a change to `.github/workflows/ci.yml`, which a worker does not make. The exact diff is written as a proposal in the work package's PR for the owner to apply. (The report recommended the Client path only; the Window path was added in the work-package brief.)
- **Q8. Scroll frame budgets: left out of CI for now.** No workflow is wired and `TADPOLE_SCROLL_BUDGETS` is not switched on anywhere. The budgets are a manual pre-release step in the [release guide](release.md#per-release); running them nightly is written down as a proposal there and is not decided.
- **Q9. One `.sheet(item:)` for all window sheets: held.** The About to Finish Updating handover animation may change, so it waits for the owner's eyes. Sheet presentation is not touched until they say so.

Nothing here changes a frozen contract, the deployment target, the language mode, a dependency or a workflow.

- **Q1 built (WP1, 2026-12-12, [S125](sources.md)):** [ADR-1 in the Swift guide](standards/swift-macos-guide.md#adr-1--wire-compatibility) is the written rule. No word on screen changed: an unreadable answer keeps the banner sentence the failed handshake had, an unrecognized attention item has no line and is not counted, and an unrecognized delegation reason is left out. The skew banner and "Unknown" row wording stay held (Q2).

## 2026-12-12 Owner decision: Rust build settings for worker sessions [S126]

Decided 2026-12-12 (explicit) by the owner, relayed to worker treepool-442 by the coordinating orchestrator (session treepool-1) in a task kept outside Git; evidence in [S126](sources.md), figures and setup in [rust-build-output.md](rust-build-output.md#measured-settings-for-worker-worktrees).

**Adopted (steps 1 and 2 of the ordered list in the step-3 report):**

1. **Build settings in the environment of every new worker session:** `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0`.
2. **sccache, local only:** `RUSTC_WRAPPER=/opt/homebrew/bin/sccache` (sccache 0.21.0, installed with `brew install sccache`), cache on local disk in `$HOME/.cache/tadpole-sccache` (mode 0700), the server on a Unix socket in that folder (never the default loopback TCP port), `SCCACHE_CACHE_SIZE=10G`, `SCCACHE_BASEDIRS=$HOME/.ao/data/worktrees` and `SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH`. No remote backend.

These were set in the Orchestrator **project configuration** (outside this repository), so they reach new sessions only. Nothing in the repository changes: no Cargo file, no `.cargo/config.toml`, no script, no workflow.

**Measured on the owner's Mac (three checkouts of one commit, [S126](sources.md)):** nothing set 5237 MiB, 100 s wall, 457 s CPU; the settings with sccache 1577 MiB, 55 s, 243 s; sccache hit rate 95.7% with `SCCACHE_BASEDIRS`, 78.7% without. Release builds are small (142 MiB; stripping saves 7 MiB). lld works but links 20 to 80% slower: **not adopted**. The seven real worker `target/` folders held 21.2 GiB, about 65% of it debug and incremental output.

**Explicitly NOT decided:**

- **Cleanup of old `target/` folders** (what to delete, who runs it, when). The page records it as an open decision, not a rule. Nothing has been deleted.
- **Any shared cache** beyond the local one on this Mac (a remote backend, or a cache shared between machines or users).
- **The edit-loop tradeoff for the owner's own copy.** The settings make an edit-and-rebuild 2 to 3 times slower and remove debugger symbols, so they are for fresh worker worktrees; whether the owner sets them in their own long-lived checkout is the owner's choice, and the page says not to.
- **nextest and cargo-expand** are written up as dev-only tools. A `check.sh` switch to nextest is a later, separate decision.
- Unchanged: no shared `CARGO_TARGET_DIR` across worktrees, no compiler wrapper in `.cargo/config.toml` or CI, no lld.

## 2026-12-13 Owner decision: worker build limit [S127]

The owner adopted the [worker build limit](rust-build-output.md#worker-build-limit) and [slot wrapper](../scripts/heavy.sh) for [#227](https://github.com/dills122/tadpole/issues/227) ([S127](sources.md)). On the 10-core Mac, allow at most two simultaneous heavy builds or tests across workers with at most two Cargo jobs each. Drop to one when busy. Defer other heavy work during heavy Swift suites, measurements or thermal pressure. The [2026-12-12 local sccache decision](#2026-12-12-owner-decision-rust-build-settings-for-worker-sessions-s126) stands. Keep a separate `target/` per worktree.

## 2026-12-13 Owner decisions on multi-shell setup [S128]

The owner answered all eight questions on [multi-shell setup](design/multi-shell-setup.md) on 2026-12-13 ([S128](sources.md), [#767](https://github.com/dills122/tadpole/issues/767)). These decisions guide future work. The existing single-file implementation remains in place.

1. **Amend install decision 2 of 2026-12-08 and clarify launcher L1 of 2026-12-09.** Setup and Launcher Setup may offer one reversible PATH line per explicitly selected zsh, bash or fish startup file. Show each path, target and exact line first. Default every new edit to No. A launcher may rely on several lines. Track ownership and dependencies per file. Remove only an exact owned line once no retained claim requires it. Discovery and updates grant no consent. The user controls relaunch. L2–L8 and the earlier trial boundaries stand.
2. **Suggestions.** Recommend the supported login shell, macOS zsh and supported shells with specific startup evidence. Start unchecked. Bash with only a shared `.profile` is optional.
3. **Targets.** Keep login profiles and fish `config.fish`. Exclude interactive-only files and fish `conf.d`.
4. **Links.** Safe in-home links require terminal confirmation. For managed, redirected or ambiguous targets give copy-only guidance.
5. **Bulk apply supersedes the proposal’s review-only bulk selectors.** `--shells detected` and `--shells all` produce a plan by default. Allow an explicit opt-in to apply the selected plan without per-file prompts. Plain `--yes` cannot authorize multi-file edits. Preserve existing unambiguous single-shell commands and the safeguards above.
6. **Migration.** Use versioned records, ship a compatible reader first and require review before removing a legacy line of uncertain origin.
7. **Doctor.** No warning merely for an unconfigured shell. Add a separate opt-in shell/environment mode covering per-shell Git order, line presence, mixed reach, competing Git, `path_helper` reordering and `ZDOTDIR` or XDG redirects.
8. **Passive by default.** Discovery stays passive. Verification may launch a shell only with an explicit probe flag and a warning.

The [proposed CLI names and mechanics](design/multi-shell-setup.md#proposed-interfaces) remain design choices. This entry changes no frozen contract.

## 2026-12-14 Owner decision: SECURITY.md reporting route [S129]

Decided 2026-12-14 by the owner, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no public URL. In [SECURITY.md](../SECURITY.md), GitHub private vulnerability reporting is the only reporting route: publish no email address, remove the owner contact placeholder and its OWNER comment, and state that the form is enabled (Security tab, **Report a vulnerability**, or https://github.com/dills122/tadpole/security/advisories/new). The page no longer offers the issue-based fallback or a private channel through an issue, and the trust page's section 6 matches it. This changes no product behavior or authorization elsewhere.

## 2026-12-14 Owner decisions: backlog grooming, 17 answers [S130]

Decided 2026-12-14 by the owner, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no public URL ([S130](sources.md)). The owner approved the read-only backlog grooming report of 2026-12-14 (worker session treepool-514, kept outside Git) in full and **accepted every one of its 17 decisions with the recommended answer**. Each line below states the question as the report asked it and then the answer the owner adopted. The grooming itself (which issues close, merge or change priority) is a backlog action recorded on the issues, not a product decision; it is listed here only as decision 1. The alpha.4 tracker is [#828](https://github.com/dills122/tadpole/issues/828).

1. **Apply the grooming** (17 closes, 8 merges, 5 re-prioritizations, stale-label fixes)? **Yes, all of it, including the one judgment close, [#357](https://github.com/dills122/tadpole/issues/357)** (a one-key Remove shortcut runs against the 2026-12-12 read-only direction). Applied on GitHub on 2026-12-14.
2. **Gate 5 ([#193](https://github.com/dills122/tadpole/issues/193)): is condition 1 met by #622, with #621 parked?** **Yes.** Gate 5 (passed conditionally, question 34 above) closes when the clean-account QA ([#351](https://github.com/dills122/tadpole/issues/351)) runs the uninstall. This supersedes the "condition 1" half of question 34's open state; condition 2 stays open.
3. **[#387](https://github.com/dills122/tadpole/issues/387) leftovers: tag signing versus web-made (unsigned) tags, and the AI-disclosure wording (Q13)?** **Accept unsigned tags made on GitHub's web page (attestation and notarization prove provenance), approve Q13 after reading, and close #387.** This supersedes answer 12 of 2026-12-10 ("sign release tags with GPG") for now; the X5 note that a web-made tag is not GPG-signed is resolved in favour of the web tag. The reading of Q13 is an owner step.
4. **[#648](https://github.com/dills122/tadpole/issues/648) carry-overs:** add a `v*` tag ruleset (create restricted, no update, no delete; measured missing 2026-12-14), turn off Cloudflare Web Analytics on the Pages project, post the alpha.1 known-issue note? **Yes to all three; the owner clicks, nothing for workers.** Carried in #828.
5. **[#631](https://github.com/dills122/tadpole/issues/631) off switch while the service is down?** **Option 1: an offline `tadpole pause` writes `paused` into the repository marker and records a pending pause. Not option 2** (a global environment or `shim off` switch).
6. **[#564](https://github.com/dills122/tadpole/issues/564): should recovery remove an empty, unlisted directory at a creation's final path?** **Yes, `rmdir` only** (it fails on anything inside), when Git does not list it and `register` was never `Done`.
7. **[#518](https://github.com/dills122/tadpole/issues/518) skipped items** (an unrecorded app login agent, the engine contract that a failed step is never recorded, partial copies inside `~/.tadpole`)? **Accept all three as they are, and close** (tenet 5).
8. **[#538](https://github.com/dills122/tadpole/issues/538) removal policy** (an ignored link pointing outside the worktree; regenerated output not looked inside)? **Keep both conservative and close. Item 1 (a wire field for held ignored paths) goes into the schema change request bundle (decision 12).**
9. **Perf lane ([#639](https://github.com/dills122/tadpole/issues/639), [#640](https://github.com/dills122/tadpole/issues/640), [#641](https://github.com/dills122/tadpole/issues/641), [#643](https://github.com/dills122/tadpole/issues/643), #196)?** **Defer until the page-by-page polish is done. Then #639, then #640, then #641, after #200 merges.**
10. **[#173](https://github.com/dills122/tadpole/issues/173) and [#174](https://github.com/dills122/tadpole/issues/174) acceptances** (the shim marker in child environments and its ~3.7 ms per call; rely on dogfood use for the passthrough gaps)? **Accept both and close.** Running Git's own test suite against the shim stays in #634.
11. **[#396](https://github.com/dills122/tadpole/issues/396) cargo-deny?** **A nightly job only, not per PR; advisories do not block.** This is the owner's approval for that one workflow change.
12. **Schema change request bundle for the next gate window** (with [#799](https://github.com/dills122/tadpole/issues/799) option 1): #538 item 1, [#332](https://github.com/dills122/tadpole/issues/332) with #364, #245, #168, #282? **Decide each at the gate window; only #538 item 1 and #332 go in now, the rest stay `later`.** No frozen file changes before the gate window opens.
13. **[#452](https://github.com/dills122/tadpole/issues/452) F4, the low-space admission engine** (~380 lines, never called)? **Archive it by tag and delete it, keeping the frozen schema setting.** That also settles the four remaining #811 items. This answers the open question left by the low-space decision of 2026-12-05 for the uncalled engine only; the setting and the space warning path are unchanged.
14. **Refactor owner items:** [#450](https://github.com/dills122/tadpole/issues/450) archives (`vfs/`, spike scripts, `scripts/census`, superseded design docs, the ci-test-profile table), #452 F2 and F3, [#453](https://github.com/dills122/tadpole/issues/453) items 8 to 10, [#454](https://github.com/dills122/tadpole/issues/454) C1 and C2? **Yes to the low-risk archive-by-tag items in #450 (about 28k lines; VFS stays parked). Defer engine and legacy-migration deletions (F2, C2) until the rollback window ends.** *(Partly ended 2026-12-30, [S147](sources.md): the move of the old per-user folder is deleted. The old state folder inside a repository and the shim's old guard name stay, because they decide how a worktree is created.)* Archive means an annotated tag, a stub and rewritten links, never a silent delete (unchanged from 2026-12-08).
15. **[#774](https://github.com/dills122/tadpole/issues/774) AGENTS.md branch wording?** **Yes: workers commit only on their own worker branch (`orchestrator/<session>/...` or legacy `ao/...`), never on main or another worker's branch.** Applied to AGENTS.md lines 7 and 9 in the same PR as this entry, keeping the [S58] and [S87] references. This amends the wording of the 2026-12-05 and 2026-12-06 authorizations, not their scope; older dated records that say "`ao/` branch" are kept as written and read with this meaning.
16. **#640 and #641 written-rule changes** ("we never write the index ourselves"; "no blanket directory clone from an agent-writable tree")? **Not now (see decision 9).** Both rules stand.
17. **Next-release tracker: create an "alpha.4" tracker for the held-draft landing and the #648 leftovers?** **Yes.** Created as #828.

**What this entry does not do.** No build work starts from these answers: #631 option 1, #564, #452 F4, the #450 archives and the #396 nightly job are ready tasks for later workers, each as its own PR. No frozen contract, setting or measured number changes here.

## 2026-12-14 Owner decision on the Git child environment [S131]

The owner approved both fixes from [#848](https://github.com/dills122/tadpole/issues/848) ([S131](sources.md)). The core Git runner must drop every caller-supplied indexed config key and value in the default inherited environment. In a scrubbed environment, opting into repository selection must never restore caller config injection.

**Implementation choice.** Apply the same limit to repository selection in inherited mode. [inferred] All calls to `honor_repo_env` at `6f9f1b78` are in tests. The [clone engine](../crates/core/src/clone/backend.rs) forwards parsed `-c` options explicitly after filtering.

## 2026-12-15 Owner decisions: a lighter Launchers page and Settings page [S132]

After using alpha.4-rc1 the owner said the Launchers and Settings pages carry too much text and data at once ("break it down in sections and have some hidden either by a show more or another way"). A design review (worker session treepool-554, mockups kept outside Git) proposed two layouts for each page with five questions. The owner chose the recommended answers ([S132](sources.md)):

1. **Launchers: one list (variant A).** Each program is listed once. Its row has its name, its state, what the service saw, one short line and at most one button. Every other sentence and button (Undo… included, which still opens the same dry-run confirm sheet) goes in an inline "Details" disclosure on the row. The old second list ("Programs", under the question heading) is merged into these rows. Programs that cannot be set up from the page (not installed, inside another app, not supported yet) are folded under "Other programs". This replaces the "Show programs that are not installed" checkbox and keeps owner answer L5 (hidden unless asked for).
2. **Settings: everyday controls first, the rest folded (variant B).** The everyday controls stay visible. The rarely changed sections fold behind lines that show their current value. Every section starts folded each time and nothing is remembered.
3. **Disclosure rule.** Anything with a button or a warning goes in an inline disclosure (keyboard, VoiceOver, selectable text). A "?" popover is used only for a page or section explanation that has no button.
4. **Undo… moves into the row's Details** on the Launchers page.
5. **Wording.** Short lines replace long ones on screen. The long text is kept word for word one click away, and no sentence is deleted. The question heading "Which programs make your worktrees, and does Tadpole see them?" is dropped. The owner-approved footnote ("Covered means…", [app-ui 4.6.8](design/app-ui.md)) and the Orchestrator relaunch warning (L6) stay on screen word for word.

**Safety rule kept.** Every safety warning stays on screen, or one click away with a marker on the folded line. Examples are the service being down, a read error, the relaunch warning, "assume it bypasses Tadpole" and a volume below its minimum.

**What this does not change.** No program, sheet, schema or setting changes. The Set Up, Undo and Review shells sheets are as they were. The decisions are built in two pull requests, one per page, each held for the owner's visual review in rc2. [unverified] on a real Mac until that review.

## 2026-12-15 Owner decision on indexed Git config in the shim [S133]

The owner approved a narrow allowlist and logging for [#874](https://github.com/dills122/tadpole/issues/874) ([S133](sources.md)). A supported add may proceed with validated URL-scoped credential and HTTP settings. Keep those settings intact for Git. Leave malformed or unapproved settings and repository redirects to plain Git. Record a reason for early handoffs without recording the settings or arguments.

This supersedes the shim's blanket refusal when `GIT_CONFIG_COUNT` was set. The [core runner decision](#2026-12-14-owner-decision-on-the-git-child-environment-s131) still applies. The specific names and count limit are [implementation choices](architecture/02-shim.md#indexed-settings-and-codex-desktop).

## 2026-12-15 Owner decision: shell lines after an alpha.3 upgrade (#871) [S134]

> **Superseded 2026-12-30 ([S147](sources.md)):** setup does not go back to 0.1.0-alpha.1, alpha.2 or alpha.3 any more. Items 2 and 3 are removed and item 4 no longer applies to alpha.1. Item 1 stands for every later kept version, which must read the records.

The owner chose option B of the read-only [#871](https://github.com/dills122/tadpole/issues/871) design options ([S134](sources.md)), and that their own hand-added zsh line is removed by hand before rc2 so that setup places it.

1. **Keep writing version-2 shell records** when every version kept in `~/.tadpole/previous` either reads them or keeps launcher entries it does not know (0.1.0-alpha.2 and alpha.3, #581 item 3). This narrows the 2026-12-13 rule "ship a compatible reader first" ([S128](#2026-12-13-owner-decisions-on-multi-shell-setup-s128), question 6): the kept version reads what the rollback hands it.
2. **`setup --rollback` converts.** Before any program is put back, it writes the version-1 layout. The single earlier line goes back into `path_line` with the launchers that rely on it alone. Every other line and dependency goes, unchanged, into one carrier entry. The older version keeps it and refuses `uninstall` and `launchers` until the user updates again. Undo is delayed, never lost, and the record is never shortened. The rollback prints the manual way out.
3. **Removal only on request.** `--remove-added-shell-lines` removes each exact line Tadpole wrote before converting. Lines Tadpole did not write stay.
4. **A kept 0.1.0-alpha.1** cannot keep the carrier. Writes stay refused until the user runs `setup --retire-rollback`, which moves the kept copy to `~/.tadpole/retired/` after consent (option C as a fallback).
5. **Adopting lines of uncertain origin** (#869 and the owner's zsh line) is a separate follow-up, not part of this decision.

This entry changes no frozen contract. The install record keeps layout numbers 1 and 2.

## 2026-12-16 Owner decision on launcher settings and declined adds [S135]

The owner authorized the [#890](https://github.com/dills122/tadpole/issues/890) follow-up to [#874](https://github.com/dills122/tadpole/issues/874) ([S135](sources.md)). Accept the additional settings Codex Desktop needs under a narrow rule, and leave other unapproved settings to plain Git. For a rejected key, record its name and the requested worktree path when known. Never record a config value. This supersedes the reason-only rule in S133 for rejected keys. The [scope and redaction rules](architecture/02-shim.md#indexed-settings-and-codex-desktop) are implementation choices.

## 2026-12-16 Owner decision on explicitly disabled Git hooks [S136]

The owner authorized managing otherwise eligible Codex Desktop adds with exactly `core.hooksPath=/dev/null` if the shim runs no Git hooks, matching plain Git. All other hooks paths keep their existing behavior ([S136](sources.md), [#891](https://github.com/dills122/tadpole/issues/891)). The [resolver checks](architecture/02-shim.md#explicitly-disabled-file-hooks) are implementation choices.

## 2026-12-17 Owner decisions: zero-touch update finish and the update footer (#909) [S137]

After updating from 0.1.0-alpha.4-rc3 to alpha.4, the owner had to finish the update in Terminal and called it "a terrible experience" (2026-12-16). Two read-only designs followed: the update finish (worker session treepool-578, `update-finish-design.md`) and the sidebar footer (worker session treepool-554, `update-footer-design.md`), both kept outside Git. On 2026-12-17 the owner **approved every recommendation of both** ([S137](sources.md)). Tracker: [#909](https://github.com/dills122/tadpole/issues/909), which lists all fifteen. The ones that change earlier decisions or the install path:

1. **Zero-touch finish.** Pressing Sparkle's Install, or dragging a new app in, counts as consent to refresh Tadpole's programs in `~/.tadpole`. The app finishes the update by itself after relaunch, and asks only when a decision is needed: a downgrade, a failed bundle check, programs changed outside Tadpole, a missing Git pin, a kept version that blocks, a chosen rollback, or repeated failures. A disclosure sentence in Settings > Updates and in first-run Set Up says so. **Supersedes decision 1 of 2026-12-11** (one press of Finish Update per update) ([2026-12-11 entry](#2026-12-11-owner-decision-a-no-terminal-finish-updating-design-first)).
2. **The offer page no longer opens by itself.** The footer and the popover show "Finishing update… n of m", then "Updated to {v}" until dismissed or the next launch. **Supersedes decision 2 of 2026-12-11.**
3. **No off switch** for the automatic finish in the alpha.
4. **"Go back to {old}"** is one click on the failure state and in Details, never automatic. A hold written by the rollback stops the next launch from updating again until the person chooses. **Supersedes decision 3 of 2026-12-11** (no in-app undo).
5. **The Terminal line stays one more release**, behind Details, now with `--keep-app`. It is the only route for ad hoc builds.
6. **Repinning Git from the app** is offered only when the pinned Git is missing, after the person picks one.
7. A change to the service's launch agent file (same label, Tadpole-owned) is covered by the install consent.
8. **The programs stay out of the app bundle** (copies in `~/.tadpole`, as decided 2026-12-09). Running them from the bundle was considered and not chosen.
9. to 14. The sidebar footer is the single home for updates (states S0 to S12), Check now moves there and to the app menu, a menu bar dot and a toolbar pill mark the states that need the person, and release notes use Sparkle's own window first. Details on #909.
15. **Gate:** the update rehearsal, plus the owner's real-Mac update from alpha.4 to alpha.5-rc1.

Unchanged: Sparkle stays opt-in and off by default, nothing runs as root, and no shell file or login item is changed by an update. The decisions of 2026-12-09 still apply: Sparkle for the bundle, programs copied to `~/.tadpole`, and U9 (no automatic choice of a version; the person chooses it). The command-line contract is [section 13 of the finish design](design/finish-updating.md#13-the-command-line-contract-for-the-automatic-finish-2026-12-17). The work is three pull requests: command line, footer, then the app's finish policy. This entry changes no frozen contract.

## 2026-12-17 Research archive [S138]

The owner approved archiving the closed research scripts and their tests, the E0 census workspace and historical documents by [annotated tag](archived/research-2026-12-17.md) under [#450](https://github.com/dills122/tadpole/issues/450). This narrows decision 14 of 2026-12-14 [S130]. Keep `vfs/` in the tree. The CORPUS-1 runner, parity and its bench helper, the lockfile reader and the measurements remain available.

## 2026-12-17 Adoption report retired [S139]

The owner approved retiring the daemon's adoption report (backlog v2 item 2.7r; refactor plan item C3, daemon audit D1) by annotated tag `archive/adoption-report-2026-12-17`, as was done for re-share on 2026-12-09. While re-share is off its only production output was one log line of counts, and no RPC returned it. Keep the registry's `pending_adoption` table and `resolve_pending_adoption`: collection uses them. Adoption of existing worktrees still waits on re-share (2026-12-06, decision 1). This closes the adopt half of [#854](https://github.com/dills122/tadpole/issues/854) and changes no frozen contract.

## 2026-12-23 Owner decisions: visible-only refresh and command-line freshness [S140]

The installed service used CPU in bursts about every five minutes with no Tadpole screen open: it walked every worktree it had shown again, on a timer. Two read-only designs followed (worker session treepool-625, kept outside Git), and on 2026-12-23 the owner **approved both recommendations**, relayed by the coordinating orchestrator ([S140](sources.md)).

1. **Only a screen a person can see keeps itself current.** Nothing is walked or scanned merely because time passed. A screen on view refreshes itself; a minimised, covered, hidden or closed one does not, and catches up when it is seen again.
2. **The command line gets a fresh answer within 1 s, else the cached one.** Where a fresh look takes longer than the one-second budget, the first answer may be old.
3. **Removal checks live.** A cached look is for display. Removing a worktree, force removal and cleanup each check it again at the time of the action.

### Implementation choices and assumptions (not owner decisions)

These carry out the decisions above and may change without a new one. None of the values is measured.

- **App** ([10 · The app](architecture/10-app.md)): a visible screen is read again about every 6 min, longer than the 5 min the service keeps disk space numbers. The repository list catches up when it returns and its answer is over 30 s old. Attention, Launchers, Settings and the status have no timed read. The menu bar badge still reads the status after a change, and the app still reads once at launch and on each connection. A window being opened is taken at its word until AppKit next reports on it.
- **Service** (worker session treepool-626): a look under 30 s old is served as it is. One between 30 s and 5 min old is served at once while a new one is made, and a change event follows if it differs. Only a look over 5 min old is waited for, within the 1 s budget, so decision 2's wait does not apply to younger ones. `worktrees.list`, `cleanup.candidates` and `worktrees.inspect` ask for a space scan once the numbers are 5 min old, or 30 min for a repository over the scan budget. `repos.list` skips the main checkout in its counts and starts no space scan. The main checkout is still looked at when its repository's worktrees are listed.
- **Not chosen:** invalidating cached looks from file system events. It needs a watcher for each tree and handling for dropped events and restarts, and it sees neither a process working in a tree nor time passing the idle threshold.
- **Status on 2026-12-23:** the app and service changes are on one branch, not yet merged. `scripts/check.sh swift` passed on the app changes, and `scripts/check.sh rust fast clone` on the service. A paired daemon run with a simulated client found no walk or space scan while nothing was asked for, and no lower CPU peaks when a list is read again ([CPU-S140](gates/evidence/cpu-s140.md)). AppKit's covered, minimised and hidden behaviour is unverified on a real Mac.

This replaces the five-minute timer refresh of [#929](https://github.com/dills122/tadpole/issues/929). It changes no frozen contract: the app and the command line use the same methods and events.

## 2026-12-24 Owner decision: accept the S140 foreground cost for alpha.6 [S141]

The three-round simulated run of the merged change ([#961](https://github.com/dills122/tadpole/pull/961)) found less CPU over the whole run and none for looks or space scans while nothing was on screen, but more on reopen and on a timed read: median CPU-seconds went from 6.7 to 12.4 and from 1.4 to 11.5, and the timed read's 5 s peak from 28% to 132% of one core. The owner **accepted that measured foreground trade-off for alpha.6**, relayed by the coordinating orchestrator ([S141](sources.md)). It does not set a standing performance rule. Research on progressive loading is for after alpha.6.

The S140 "Status on 2026-12-23" line above is superseded: the app and service changes merged on 2026-12-24.

## 2026-12-24 Owner decision: a limited disk read to keep Space scans [S142]

> **Ended 2026-12-30:** the Space screen and this read were removed ([S147](sources.md)).

Space keeps a finished scan while the person moves around one repository ([#974](https://github.com/dills122/tadpole/issues/974)). The service gives a checkout made again at the same path the same ids, and its events can be merged or lost, so the app has to ask the disk whether it is still the same checkout. The owner **approved a limited read-only exception** for this, beside the scan exception of [S124](sources.md), relayed by the coordinating orchestrator ([S142](sources.md)):

- **What is read:** `lstat` of the checkout folder and of its `.git`, off the main actor.
- **When:** only for Space scans the person asked for: at the start and end of a scan, and to check a retained result when Space is shown again or its list is refreshed while it is on screen.
- **What is kept:** the inode number and birth time, in memory only.
- **Not allowed:** reading contents, walking folders, logging, saving or sending these values, and any hidden read. A further new read needs its own decision.

## 2026-12-25 Owner decisions: expiring display checks, removal while uncertain, checkout reproduction [S144]

The owner approved three calls, relayed by the coordinating orchestrator ([S144](sources.md)) and recorded on [#992](https://github.com/dills122/tadpole/issues/992#issuecomment-8070813155):

- **A. Queued display-only checks may expire** after demand lapses. Other active clients, scans a person started and live removal checks are protected. A row that was not checked can never be selected. How long a check lasts is open until it is measured. Applies to [#1001](https://github.com/dills122/tadpole/issues/1001).
- **B. Removal is disabled while identity or eligibility is uncertain**: revoked, unanswered or disconnected. The one exception: after a failed refresh with the service still connected, a row that was live and has not been revoked since may open the single **Remove** review. That is a fresh dry run, checked again before anything is removed. A cached list grants nothing; force and bulk removal wait for a current list. Applies to [#999](https://github.com/dills122/tadpole/issues/999) and [#1003](https://github.com/dills122/tadpole/issues/1003).
- **C. The checkout failure is reproduced on its own, alongside alpha.8**, separate from [#998](https://github.com/dills122/tadpole/issues/998) and #999. Filed as [#1012](https://github.com/dills122/tadpole/issues/1012).

Only the Worktrees table part of B is implemented with this entry. There it is stricter than before: force removal could be opened after a failed refresh.

## 2026-12-25 Owner decisions: performance work paused, quality before more interface [S145]

Relayed by the coordinating orchestrator ([S145](sources.md)).

- **The performance work stops at [#1026](https://github.com/dills122/tadpole/pull/1026)** (`1856b328`). [#1001](https://github.com/dills122/tadpole/issues/1001) stays open and deferred, and [#1027](https://github.com/dills122/tadpole/pull/1027) was closed unmerged. Outstanding items are tracked on GitHub and are reprioritised on spikes or problems observed while using Tadpole locally. Recorded on [#992](https://github.com/dills122/tadpole/issues/992#issuecomment-8076288513) and [#1001](https://github.com/dills122/tadpole/issues/1001#issuecomment-8076278446).
- **[#1003](https://github.com/dills122/tadpole/issues/1003) may proceed from `main` without #1001.** Normal safety and UI regression checks stay. Acceptance 2 of [#1017](https://github.com/dills122/tadpole/issues/1017) (events on pause and resume) is open safety work, not part of the deferral. The retry that does not stop while the app is hidden stays an open risk on [#1005](https://github.com/dills122/tadpole/issues/1005); no waiver was given.
- **Less is more.** Quality comes before more interface: a control is fully working or it is left out, and incomplete or unverified interface is not exposed. State-machine and fuzz testing are to be used where they help.

The owner did not decide how those tests are built, which screens they cover first or how much they may cost. Those are proposals until recorded as decisions.

## 2026-12-25 Owner decision: an unrelated repository change keeps a Cleanup review [S146]

The owner approved building [#1044](https://github.com/dills122/tadpole/issues/1044), relayed by the coordinating orchestrator ([S146](sources.md)).

- **A repository change turns Confirm off at once and the list is read again.** Confirm returns only if that read ran alone and shows the same reviewed facts for every row under review. A row that differs or is missing makes the review stale for good.
- **Everything else still makes a review stale:** an event on a reviewed row, a settings change, a lost connection, a failed or overlapping read and a hidden window.
- **Confirm must not stay off without a visible reason.** While the list is held, the sheet says “Checking the list again before anything can be removed.” (Added the same day: the first build left the gap silent, and a busy repository can keep the list held.)
- **Kept as it was:** a timed read for unmeasured sizes that overlaps the re-read makes the review stale.

Given up: a change that happens and is undone between two reads no longer makes a review stale.

## 2026-12-30 Owner decisions: a smaller app and repository [S147]

The owner finds the app too big and its interface code rough. From a list of possible cuts the owner approved four, relayed by the coordinating session ([S147](sources.md)):

- **The Space screen goes**, with the ignored-folder scan and the build and package advice only it had, and the storage columns that were staged in Worktrees behind a switch ([#1002](https://github.com/dills122/tadpole/issues/1002)). `tadpole space`, the size in Worktrees and the estimate in Cleanup stay. This ends the in-app read exceptions of [S124](sources.md) (Q4, Q6) and [S142](sources.md).
- **The staged Settings layout in four groups goes** ([#1000](https://github.com/dills122/tadpole/issues/1000)). Today's page is the only one.
- **Three measurement suites, the savings demo and the one-off scripts leave the main branch.** They stay in Git history. `vfs/` stays.
- **Rolling back to alpha.1, alpha.2 or alpha.3 goes**, with the old "treepool" names. Uninstall and `doctor` still have to read what those versions left on a Mac, updates from alpha.4 and later still have to work, and markers in existing worktrees stay readable.

The owner made the last item precise the same day ([#1068](https://github.com/dills122/tadpole/pull/1068)):

- **`tadpole setup --rollback` refuses alpha.1, alpha.2 and alpha.3** before it stops or changes anything, and says how to go back: install that version again ([the steps](install.md#8-update)). All of the rollback goes, not only its special handling of the older PATH records and `--remove-added-shell-lines` ([S134](sources.md)).
- **A failed update from one of them gives the same steps** and never names `--rollback`. `doctor` and the app do not suggest going back to them either.
- **Updating from alpha.1, alpha.2 and alpha.3 keeps working**, and so does going back to alpha.4 and later. Uninstall and `doctor` read the records those versions left, origin `legacy` included.

Implementation choices, not owner decisions: the app offers the install guide in place of **Go back**; the steps say that uninstall deletes the service data saved before the update; and the old state folder in a repository, the shim's old guard name and the old lock reason stay, because they decide how worktrees are created and removed.

Not decided: the Launchers page with `tadpole launchers setup` and `undo`. Nothing else on the list was approved.

Kept by an earlier decision: the owner asked on 2026-12-08 to keep the Time Machine caveat in the app ([#210](https://github.com/dills122/tadpole/issues/210)). It was only on the Space screen, so the same sentence is now under Cleanup's estimates (an implementation choice, not a new decision).

## 2026-12-30 Owner decision: break up the largest files [S148]

The owner wants the code base to be easier to maintain and asked to break up its largest files ([S148](sources.md)): first look into what a good standard is, then split, a few files at a time where possible, and after that go over repeated code so that more of it is shared.

The owner then set where this round ends: the command line files, the service server files and the incomplete backup of an update ([#1084](https://github.com/dills122/tadpole/issues/1084)). The pass over repeated code comes later.

Implementation choices, not owner decisions: the standard is "Splitting a file" in the [Rust notes](standards/rust-notes.md); a split only moves code, and long functions, repeated code and the bugs found on the way are separate changes. The order, the list of repeated code and what stays apart on purpose are in [#1074](https://github.com/dills122/tadpole/issues/1074).

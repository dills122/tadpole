# Treepool MVP design

2026-12-05 · Design for owner approval · Source [S51–S56] · Planning only, no implementation authorized

## Intent

Developers run many coding agents in parallel, each in its own Git worktree. Every worktree is a full copy, so disk fills and people delete unfinished work to make room. Treepool is a macOS tray app that lets many full worktrees coexist while disk use follows the distinct data actually created. Agents keep using plain Git. Git still owns branches, index, staging, commits and merges.

The why, in the owner's terms: keep unfinished work in place, start the next task without thinking about space, and see what is using the disk. The product must be safe to trust with valuable work and easy to leave.

## Goals

- Opt a repository in once. New supported worktrees created by agents share storage automatically. Misses are visible.
- Existing worktrees are adopted automatically once safe. Busy ones show pending and retry without interrupting the agent [S42].
- Re-share identical data after restores and rewrites in idle worktrees on the clone backend, and report what could not be shared. Hot re-sharing needs the VFS and the promotion gate.
- A tray app that shows all opted-in repositories and worktrees, coverage, space, merge status and cleanup groups [S45, S48, S49].
- Reviewed normal removal and a separate single-item force removal [S44].
- Any worktree can return to ordinary files at any time. Disabling Treepool never strands work.

## Non-goals

- Linux, Windows or non-APFS volumes in the MVP [S53]. They plug in later behind the storage interface.
- A virtual filesystem as the default MVP backend unless it clears the promotion gate [S52, S55]. It is built on a parallel track and otherwise ships as an opt-in backend.
- Scheduling agents, choosing branches, reviewing code, a second Git client, task or session telemetry.
- Build-artifact reuse or skipping builds. Ignored and generated files stay private. Identical produced bytes may be shared later, only after the storage benchmark shows it matters.
- Isolation of refs, credentials or agent permissions. Worktrees are not a security boundary [S1].

## Anti-goals (a failure even if it technically works)

- Any silent difference from ordinary Git: bytes, modes, status, diff, index, hooks, exit codes.
- Lost or overwritten user edits, including from a re-share racing a writer.
- Deleting anything automatically. Escalating to force removal automatically or in bulk.
- Treating a missing path or offline volume as deletion.
- Claiming coverage that was not observed.

## Constraints

- macOS on APFS, single volume per repository and its store [S53]. Apple Git is the baseline. Same-volume restriction applies to clones [S2].
- Clones are decided at creation. Later restores allocate new blocks, so lifetime sharing needs a safe replacement step (see Re-sharing).
- Launch paths differ. Orchestrator (both agents) and Claude CLI reached a scoped `git` wrapper in tests. Codex desktop was conditional on worker PATH [S12–S16]. Coverage is reported, never assumed.
- Private planning workspace. Each implementation slice needs separate build authorization. No commit or publish without the owner. Superseded in part 2026-12-05 [S58]: Phase 0 is authorized, and workers commit on their own `ao/` branch and open a PR to main. The owner merges.

## Use cases

Four use cases and twelve scenarios judge every backend and phase: [use-cases.md](../../use-cases.md) [S56]. Phase gates cite scenario IDs.

## Approaches considered

| Approach | Trades off | Outcome |
|---|---|---|
| VFS-first, gated on a proof sprint | Airtight lifetime re-sharing. Mount install, crash risk, whole roadmap blocked on one proof | Rejected as the MVP path. Kept as Track V |
| Native APFS clones now, VFS on a parallel track behind one interface, with a promotion gate | Measured savings of 79.2% (large) and 18.6% (small) on creation. Hot re-sharing is not airtight on clones, so the VFS can be promoted if it passes | **Selected by owner [S52, S55]** |
| VFS only from the start | Removes the write race. Makes a user-space service a single point of failure for every agent, unmeasured speed and unproven install | Rejected for now. Reconsidered at the gate |
| Clones only, VFS never | Smallest scope. Gives up the airtight re-sharing requirement [S37] | Rejected. The interface keeps the door open |

## Architecture

One Rust workspace plus one Swift app. These are my calls, not owner decisions [S54].

| Component | Role | Notes |
|---|---|---|
| `core` (Rust lib) | `StorageBackend` trait, clone backend, Git inspection, domain types, classification | No I/O policy in the UI. Everything testable without a daemon |
| `daemon` (Rust) | Long-running service, SQLite registry with WAL, reconcile loop, FS event hints, JSON-RPC server on a Unix socket | The only writer of state. Events are hints, reconcile reads truth from Git and disk |
| `git-shim` (Rust bin) | Named `git`, placed earlier on opted-in launcher PATH. Dispatches only supported `worktree add` forms. Everything else passes unchanged to the pinned real Git | Must pass through before mutating on any uncertainty. No recursion |
| `cli` (Rust) | `treepool` command: enroll, status, adopt, export, remove, doctor | Same RPC client as the app. Primary tool for swarm testing |
| `app` (SwiftUI) | Menu bar item, windows, login item, notifications, packaging | Thin. No business rules. Talks only to the daemon API |
| `conformance` (Rust tests) | Replays the lifecycle against plain Git as the oracle for any backend | Shared by Track 1 and Track V |

### Storage backend interface (defined in Phase 0)

`probe(volume)`, `create_view(repo, worktree, target)`, `inspect(view) → coverage and shared/private bytes`, `reshare_candidates(view)`, `reshare(path, expectation) → outcome`, `estimate_reclaim(view)`, `release(view)` (return to ordinary files), `recover()`. Outcomes are explicit: shared, skipped with reason, failed. The clone backend implements all of it. A VFS backend must satisfy the same contract tests.

### Daemon API

Versioned JSON-RPC 2.0 over a user-owned Unix socket. Methods are grouped: repositories, worktrees, cleanup, settings, diagnostics. Server pushes change notifications. Specified in Phase 0 as a schema plus golden tests so the app, CLI and daemon can be built in parallel against a stub.

### Registry (SQLite)

Repository (identity from Git common dir, volume, enabled or paused), worktree (path, admin id, HEAD, backend, coverage state, last activity), pending adoption, journal (operation id, intent, completion), settings with per-repo overrides, counters. Git remains authoritative for registration and refs. The registry is rebuildable from Git plus disk. The journal records only intent and ids, never file contents or names beyond paths already in Git.

### Creation path

1. The shim parses argv. Unsupported or uncertain forms go straight to real Git.
2. Eligibility check before mutation: detached or new branch at an explicit commit, no hooks that cannot be preserved, no sparse or partial repository, no submodules, no transforming attributes on the clone set. Probe the volume.
3. Git registers with `--no-checkout`. Select a matching source checkout of the same repository and volume, treated as mutable. Clone verified files into private staging, check bytes and modes against the expected blobs, publish only into operation-owned paths. Git fills the remaining paths. Refresh the index with Git.
4. Return success only when checkout is ready. On interruption, stop children, keep user data, expose recovery. Never rerun `add` blindly. Planning detail: [planning.md](../../planning.md) creation sequence.

### Re-sharing on clones (idle worktrees only)

The target workload is a harness running about ten agents at once. Swapping live files is unsafe there, so the clone backend never modifies a worktree that has live activity [S55].

1. **Creation-time sharing has no writer race.** A new worktree has no writers. With ten agents starting at once the backend needs a per-repository lock, concurrency-safe source selection and no half-built worktree visible to Git or the agent. This is a first-class work item with a burst test.
2. **Eligibility is per worktree.** Re-share only when no process has its working directory or any open file inside the worktree (libproc), and nothing in it changed for a settle period. Active worktrees are never touched. Eligible worktrees are idle or finished ones, which are the ones that linger.
3. **Reversible swap.** For each candidate file with no transforms, hash it, compare with a base file, clone to a temp file in the same directory and verify. Exchange with `renamex_np` using `RENAME_SWAP`. Keep the original, re-check its size, mtime and ctime after a grace period, and swap back if anything changed. If both files changed, keep the newer one and report the conflict. Delete the original only after the check passes.
4. **Measured, not assumed.** An adversarial test starts writers inside the window and must show no lost write. If it cannot, re-sharing reduces to creation and explicit checkpoints, and the product says so.
5. **Hot re-sharing during active work** belongs to the VFS backend. The MVP states this limit in the app and release notes. It is a deliberate narrowing of [S37] pending the promotion gate below.

Report delay to sharing and bytes still duplicated separately.

### Adoption, recovery, leaving

- Adoption uses the same re-share check on an existing worktree: hold a writer, show Pending, retry on state change and on restart. Uncertain cases are left untouched.
- With clones every file is ordinary. Service death costs only management. `release` and `remove from app` therefore never move bytes. They deregister, drop pins and verify Git state is intact. Export is a no-op check on this backend and a real copy on Track V.
- Journal-driven restart recovery for creation, adoption and reclamation. No duplicate enrollment.

### Space and cleanup

- Space view counts shared data once, separates private growth, estimated reclaimable and measured reclaimed, and shows volume headroom. Allocation is measured from the filesystem, not summed file sizes.
- Low space: warn by default. Optional per-volume minimum declines new managed worktrees, running tasks continue, no silent fallback [S43].
- Cleanup groups Current, Needs review, Ready to remove per [first-release.md](../../first-release.md) [S48]. Inactivity default 30 days with per-repo override [S49]. Merge status by ancestry against a chosen target with freshness shown. Readiness never comes from age or unknown state. Recheck immediately before acting. Force removal is single-item with a naming confirmation.

## Track V (VFS, parallel, with a promotion gate)

Both tracks start together after Phase 0 [S55]. Track V begins as research on a disposable fixture and must not touch Track 1 files.

Order: mount mechanism choice (FSKit, macFUSE, NFS loopback) with permissions and install steps, then a 10-worktree measurement, private write layer with journal, offline export, re-share proof (cases 1D and 1E in [mvp-sprints.md](../../mvp-sprints.md)), conformance.

**Promotion gate.** The VFS becomes the primary backend, and hot re-sharing joins the MVP, only if all of these hold on the 10-worktree fixture:
1. An install path that a developer can complete without disabling system protections, or an explicit owner acceptance of its cost.
2. `git status`, a real build and an editor-style scan within agreed multiples of plain Git. Numbers chosen before the run.
3. Kill and restart the service during writes, renames and commits: no lost acknowledged edit, no empty-mount view, working offline export.
4. Full conformance: Git-visible results match plain Git at every lifecycle step, 20-cycle disk use returns toward baseline.

If any fails, clones ship as the MVP and the VFS stays an opt-in backend until it passes. The gate result goes in docs/brief.md. Nothing in Track 1 depends on the outcome, because every Track 1 piece sits behind the storage interface.

## Delivery shape for the swarm

Seven phases. Each work item will carry owned paths, dependencies, acceptance tests and a done check. Items from different tracks never share files. Full backlog goes in the plan.

| Phase | Outcome |
|---|---|
| 0 Foundations | Repo layout, toolchain, interface and API specs, stub daemon, conformance harness and fixtures, CI-style local check script |
| 1 Core | Clone backend, creation path under ten-agent burst, shim, parity vs plain Git, idle re-share with adversarial test |
| 2 Service | Daemon, registry, reconcile, CLI enroll and inventory, launcher coverage reporting |
| 3 App and adoption | SwiftUI shell, repository and worktree views, adoption, pause and resume, recovery and leave |
| 4 Space and guidance | Space accounting, limits, merge checks, cleanup groups |
| 5 Removal | Reviewed removal, force flow, external removal, collection |
| V (parallel) | VFS research, 10-worktree measurements, promotion gate decision at end of Phase 2 |
| 6 Release | Packaging, upgrade, uninstall, pilot on real agent workflows, support matrix and go/no-go |

## Decisions the plan will carry as provisional

Numeric disk and latency targets, minimum free-space defaults, and pilot repositories are chosen before the pilot, not now. Earlier benchmark hurdles stay exploratory [S19].

## Left to the builder

Crate internals, exact RPC method names beyond the groups above, SQLite schema detail, UI layout inside the agreed surfaces, the exact libproc and event-hint strategy, test fixture generation.

## Open risks

1. Re-share race on APFS. Mitigated by idle-only eligibility and the reversible swap, and measured by an adversarial test in Phase 1. Fallback is creation-time and checkpoint-only sharing, stated in the UI and release notes.
2. VFS blast radius: a failed mount hits every agent at once. The promotion gate tests kill and restart before any promotion.
3. Launcher coverage for the Codex desktop GUI is unproven [S16].
4. Interface mistakes in Phase 0 cost both tracks. Phase 0 gets review before parallel work starts.

# 08 · Space, cleanup and removal

**In plain words.** This is the part that tells you where your disk went, suggests which worktrees you are done with, and deletes them safely. Deleting is the dangerous bit, so it is done in three separate steps: first a preview that shows exactly what would be lost, then a confirmation, then a fresh re-check right before acting, and the actual removal is plain `git worktree remove` without force, so Git itself refuses if anything changed. Anything uncertain is "keep". Age alone never makes a worktree removable.

## Purpose

Account for disk honestly (shared, private, reclaimable, unmeasurable), classify worktrees into cleanup groups with evidence, and remove them only through a previewed, confirmed and rechecked path with separate, more demanding handling for force removal.

## Where the code lives

| Concern | Path |
|---|---|
| Extent inventory (physical sharing) | `crates/core/src/space/inventory.rs` (`Inventory`, `SelectionReport`, E24) |
| Bounded on-demand measurement | `crates/core/src/space/measure.rs` (`MeasureOptions`, `SpaceState::{Measured, NotMeasured}`) |
| Daemon space numbers, cache, wire encoding | `crates/daemon/src/space_report.rs` (`SpaceReporter`, `peek_after`, `state_of`, `CACHE_TTL`, `MAX_FILES`, `wire`) |
| Low-space policy | `crates/daemon/src/space_policy.rs` (`Policy`, `Mode`: the setting only) |
| Tier B space and counts | `crates/daemon/src/deps_report.rs` (piece 11) |
| Classification (pure) | `crates/core/src/classify/` (`merge.rs`, `activity.rs`, `groups.rs`, `observed.rs`) |
| Idle detector | `crates/core/src/clone/idle.rs` (`is_idle`, `IdlePolicy`, `Idle`, `Busy`, `UnknownReason`) |
| Removal engine | `crates/daemon/src/remove.rs` (`Remover`, `Preview`, `Confirmation`, `Outcome`, `Refused`, `Settings`) |
| Bulk cleanup | `crates/daemon/src/cleanup.rs` (`Cleaner`, `Offer`, `Offered`, `Estimate`, `SkipReason`) |
| Force removal | `crates/daemon/src/force.rs` (`ForceRemover`, `ForceReview`, `ForceConfirmation`, `Risk`, `Refused`) |
| RPC wiring, kept reviews | `crates/daemon/src/server/removal.rs` (the mapping to the wire) and `crates/daemon/src/server/removal/` (`state.rs`: `RemovalState`, `Kept`; one file for each method, such as `cleanup_remove.rs`) |
| Release a repository | `crates/daemon/src/leave.rs` (`leave`), called by `repos.remove` in `server/repos/membership.rs` |
| App screens | `app/Sources/Cleanup/`, `Remove/` (piece 10) |

## Space accounting

**Why an inventory.** The first implementation compared every view with every sibling (`inspect` in `clone/backend/view.rs`): about N × N × F path probes [modeled in the tech design: 4 billion at 200 views of 100,000 files]. E24 replaced it with one inventory per measurement epoch (`inventory.rs`):

1. **Scan.** Open each file of each owner once and map it to physical device ranges with `fcntl(F_LOG2PHYS_EXT)`. Files with identical extents (the clones of one file in N worktrees) become one *extent class*, so a clone farm costs N × F opens but only F classes.
2. **Sweep.** One sorted pass cuts the device into segments and labels each with who references it (a signature: owners, file count, whether something outside the scan holds it). Identical signatures are interned and their bytes added.
3. **Query.** `report(selected)` walks the signatures and returns numbers for any selection without touching the filesystem.

For a selection `S`: `private_bytes` (exactly one measured file, in `S`), `shared_within_bytes` (several files, all in `S`: freed only when the whole selection goes), `retained_by_other_owners_bytes` (a scanned owner outside `S` also holds it), `external_reference_bytes` (a file outside the scanned set shares it: stays on disk, never counted as reclaimed), `uncertain_bytes` (private as far as the scan can see, but the kernel signal that would have said otherwise is unavailable: neither private nor reclaimable). Files with no trustworthy extents (compressed, sparse, unreadable, changed while measured) are in an `unmeasurable` slot only: not shared, not private, not reclaimable.

**In the daemon** (`space_report.rs`):

- One measurement covers **all worktrees of one repository** in one scan (the main checkout must be scanned or every clone looks externally held); a list call for N worktrees scans once.
- **Never waited for by a screen.** `worktrees.list` and `worktrees.inspect` use `SpaceReporter::peek_after`: the last known numbers at once, however old; an expired or missing result starts one scan on a background thread, one at a time in the whole daemon, at background I/O priority, with no registry lock held. A scan that changes numbers is announced as `events.worktreeChanged` with `fields: ["space"]`. The scan first lets queued and running looks end (until 30 s after it was queued at the latest; [looks](07-reconcile-coverage-and-looks.md)). Removal estimates call `removal_estimate`, which waits at most `ESTIMATE_WAIT` for a scan a list already started.
- **Bounded:** at most `MAX_FILES` = 200,000 files per repository per scan (plus the Tier B allowance below, capped at `deps_report::DEP_FILES_CAP`), cache fresh for `CACHE_TTL` = 5 min [design choices, not measured]. Over the budget every worktree of that repository is "not measured" (all-zero on the wire), and the repository is not scanned again for `TOO_LARGE_RETRY` = 30 min [design choice, not measured] unless its set of worktrees changes; a changed set is measured again at once (#929). *Superseded 2026-12-17 (#929):* `CACHE_TTL` was 30 s, and an over-budget repository was rescanned on the next `peek` after every expiry with no back-off (issues #719 and #638), which reopened up to 200,000 files each time only to report "not measured" again. Contained: only below each worktree's root, symlinks neither followed nor entered, a nested worktree not counted in its parent.
- **Wire encoding of "not measured"** (no schema change): every byte field `0` (including `unmeasurable.allocated_upper_bound_bytes`) and `unmeasurable.files` `0`. Partly measured: real numbers plus `unmeasurable.files ≥ 1` and `allocated_upper_bound_bytes` where known. A truly empty worktree is also all-zero. One function (`wire`) owns this encoding; evidence `docs/gates/evidence/4.1.md`.
- **Tier B:** seed directories under `<common>/tadpole/deps/seeds` join the same scan as one more owner (so a cloned `node_modules` reads as shared) and the file budget grows by an allowance capped at `deps_report::DEP_FILES_CAP`.

**Low-space policy** (`space_policy.rs`, owner decision S43): `warn` by default, with an optional minimum free space per volume. The module parses the stored `app.low_space` setting; it is read only for the `low_space` attention item (pieces 01, 07). The admission engine that would have declined new managed worktrees below a minimum never had a call site in the create path; it was archived by tag (`archive/low-space-admission-2026-12-17`) and deleted on the owner's 2026-12-14 decision (brief item 13). The frozen schema setting and the `low_space` error kind stay.

## Classification: the cleanup groups

Pure functions over values (`classify/groups.rs`); the daemon gathers the evidence.

| Group | Meaning |
|---|---|
| `Current` | in use, active within the threshold, or protected (main checkout, locked) |
| `NeedsReview` | long idle but something is unconfirmed (merge not confirmed, local data, an untouched branch). Never in bulk removal |
| `ReadyToRemove` | every check passed |
| `Unknown` | an input could not be answered |

Rules (S12): **Unknown is never Ready.** **Age alone is never Ready**: Ready needs `Inactive` activity **and** a positive idle check **and** verified inclusion in the merge target **and** a proven-advanced branch **and** clean local data. Inclusion must come from a **fresh HEAD check** (a changed `HEAD` discards the old merge answer as `HeadMoved`). Inclusion is not completion (a branch never advanced past its creation, or with unproven history, is review, not ready). Activity resuming clears readiness. Main checkout and locked worktrees carry a `Protection` and are never selectable. Each result carries its `Reason` list (about 25 variants), shown by the app.

- **Merge** (`merge.rs`): `Included` / `NotConfirmed` / `Unknown`. A positive ancestry answer survives shallow history or a stale target (history only grows); a negative one is downgraded to `Unknown` when history is shallow or the target's freshness is unknown. Opt-in "gone-upstream" evidence for squash and rebase merges: the upstream is gone **and** merging would change nothing (`git merge-tree`) or every commit has a patch-id twin (`git cherry`). Any doubt keeps the old answer.
- **Activity** (`activity.rs`): the inactivity period is the repository override, else the app setting, else `DEFAULT_INACTIVITY_DAYS` = 14 (owner decision 2026-12-08, was 30). The idle detector saying "in use" beats any recorded time; "could not finish" is `Unknown`; no recorded time is `Unknown`; a recorded time in the future is `Unknown`.

### The idle detector

`clone/idle.rs::is_idle` answers one question about a directory using libproc (`proc_listpids`, `proc_pidinfo`, `proc_pidfdinfo`): is a process's working directory inside it, does a process have a file open inside it, or did anything inside change within the settle period (mtime or ctime newer than `now - settle`; reads do not count; a future timestamp counts as a change)? Answers: `No(Busy)`, `Yes` (only when every check ran to completion), `Unknown(reason)` (**never read as Yes**; a definite `No` wins over an incomplete scan). Matching is by path prefix, then by device and inode so another letter case or Unicode form is still found. Background looks of one worker share a captured process-table snapshot for at most 2 s (`IdleBatch`, #764), and one look walks the tree once for both policies (`IdleLook`); `worktrees.inspect` and removal make a live scan.

| Policy | Unreadable process means | Used by |
|---|---|---|
| `Strict` (default) | `Unknown` | everything unless stated |
| `IgnoreUnreadableOtherUid` | ignore a permission-refused process whose uids all differ from ours | available, not selected by the daemon |
| `IgnoreUnreadableOtherUidOrSystem` | also ignore a permission-refused same-user process whose executable lies under a fixed system allow-list (`/System` except `/System/Volumes`, `/usr` except `/usr/local`, `/sbin`, `/bin`, `/Library/Apple`) | force removal (review and recheck, owner decision Q35, 2026-12-10); bulk cleanup, **only for a worktree that already passed every other gate**; and the single-removal "clean and settled" exception |

On a stock Mac [measured, E18 and the owner's runs] about a quarter of processes are root-owned and refuse the query and some same-user system agents refuse descriptor queries, so `Strict` rarely says `Yes`; the relaxed policy exists so cleanup is usable (owner decisions of 2026-12-08). Known limits (stated in the module): a memory-mapped file whose descriptor is closed, a running executable inside the worktree, and a process that opens a file after the scan.

## Removal: preview, confirm, recheck, act

`Remover` removes **one** linked worktree through plain `git worktree remove` (no `--force`, no prune, never the branch).

1. `Remover::preview` reads Git and the disk, classifies the worktree and lists what removal would lose: local and ignored data, commits at risk. Read-only.
2. `Confirmation::from_preview` exists only for a preview that is removable (`ReadyToRemove` with no protection, or the clean-and-settled exception below). A refused preview cannot become a confirmation.
3. `Remover::remove` **re-gathers every input**, classifies again and only then acts: "labels describe the last check". The fresh result must still be selectable **and** equal to what the user saw (a fingerprint over HEAD, branch, ignored entries, path). If not, the outcome is `Withdrawn` and nothing happens.
4. Only a path that Git lists for the named repository can be removed (`Refused::NotRegistered`, `ListFailed`). The primary checkout is always protected. A missing directory is classified `Unknown` and refused: stale registration and offline volume are told apart by reconcile, not here.
5. Git is a second oracle: `git worktree remove` runs without `--force`, so Git refuses a worktree that changed after the recheck (an untracked file, a lock). That is `Outcome::Failed`; when Git started deleting and stopped part-way (the listing and the folder disagree, or Git said `failed to delete`) it is `Outcome::PartlyRemoved`. Neither is **ever retried with force**.
6. Afterward the engine checks the branch ref still resolves (`Removed::branch_intact`). The registry is not written; the next reconcile pass, hinted after every removal, observes it through Git.

**Clean-and-settled exception (single removal only).** A worktree that is clean (no staged, unstaged or untracked change, no conflict, submodule, ignored entry held back (below) or commit at risk; a detached HEAD always counts as at risk), not main, not locked and idle under the lenient policy is offered for single removal without the 14-day and merge checks (owner decision, blocker B1). Bulk cleanup never uses it.

**Force removal** (`force.rs`) is a separate, single-item path for a worktree normal removal refuses because it holds work. `review` is read-only and returns the exact path, listings of what will be lost and named `Risk`s. Every repository inside the worktree is named, at any depth: bare ones, ones over tracked files and a submodule's too (regenerated tool output that Git ignores is not searched). A linked worktree has its own copy of each submodule's repository (`<git dir>/modules`), so a commit made there can exist nowhere else ([#1057](https://github.com/dills122/tadpole/issues/1057)). The API carries it as `nested_repositories`, with `commits_at_risk: null` because those commits are not counted. A repository no folder is a checkout of (the branch dropped the submodule) is named by its own path under `modules`. The folder of a submodule that is not checked out is counted under `untracked_files` when it holds anything, because Git lists nothing in it. When the review cannot read all this, the preview's `blockers` is `unavailable`, never empty. Confirmation needs the user to type the worktree's full path exactly (`ForceReview::phrase`); `force_remove` re-reads everything, refuses on a hard block, withdraws if the worktree differs from what was shown, and only then runs `git worktree remove --force`. **Hard blocks never overridden:** the main checkout, a locked worktree (Git would need a second `--force`), anything in use or changed within the settle period, a missing or unreadable directory, and any check that could not run. Force overrides only the evidence that something is worth keeping (local data, unmerged or unproven history, recent activity), each shown first as a risk. **Force asks the relaxed idle question** (`IdlePolicy::IgnoreUnreadableOtherUidOrSystem`, the system-executable allow-list only), in the review and again in the recheck (owner decision Q35, 2026-12-10, issue #540): the strict policy is unknown on a stock Mac, which is a hard block, so force removed nothing there. A process that can be described with its working directory or an open file inside, a change inside the settle period, and an unreadable process outside the allow-list still block; normal removal and bulk cleanup stay strict (apart from the earlier clean-settled and bulk-cleanup exceptions). A dry run of `worktrees.remove` that normal removal cannot confirm also builds force's review, and when that finds no hard block the preview's `blockers` is empty and the risks are shown. Confirmation is bound to everything on disk, not only to what Git lists: a digest of the diff, the index, the content of untracked files, and the size, times and inode of every file in the worktree and in `<git dir>/modules`. So any write withdraws it, also one Git does not show (a version that is only staged, a file marked `assume-unchanged`, a commit in a submodule). A worktree with more than 2,000,000 files and folders is not read to the end, and force refuses it. An edit made to an `assume-unchanged` or `skip-worktree` file **before** the review is not shown, as `git status` does not show it. The branch is never touched; a detached HEAD's commit is reported so it can be saved with `git branch`.

**Bulk cleanup** (`cleanup.rs`): `Cleaner::offer` previews each candidate (only a selectable one is `ready`; the rest are `not_offered` with evidence); `select` can only pick offered entries; `estimate` sums what removing the selection frees; `run` removes one worktree at a time through `Remover`, with a fresh activity lookup, and an entry that no longer matches is withdrawn. One entry never stops the others. No force, no bulk force, no branch deletion.

### Dry run, kept review, real run (the RPC layer)

The schema has no review token, so the daemon keeps the review itself (`server/removal/state.rs`, `Kept`):

- A `dry_run` call stores, per worktree, the engine's confirmation of exactly what it showed (the fingerprint, the force review's file-content digest, the offered entry). A new dry run replaces the old entries.
- The real call uses **only** the kept confirmation. Nothing is confirmed during execution. With no kept review (never previewed, daemon restarted, already used) the call deletes nothing and answers `changed` (`worktrees.remove`) or `skipped` (force, cleanup) with what blocks the worktree if a read-only look finds something, else `changed`: the user previews again.
- A kept review is **used up when the call proceeds to execute**, not by every call:
  - `worktrees.remove`: the kept confirmation is taken by every real call that reaches the fresh look, before that look (issue #531 F5). If the fresh preview is not removable, or the look fails, the handler refuses with the reason and **the kept entry is gone**: a later call needs a new preview. Before 2026-12-10 a not-removable preview left the entry in place (superseded).
  - `worktrees.forceRemove`: the review is kept for the connection that asked for it, and dropped when that closes: one client cannot confirm what only another was shown. It is taken after the typed path matches it. A wrong typed path (`confirmation_mismatch`) leaves it in place. With no kept review the call runs a read-only `review` and returns its refusal reason if something blocks the worktree outright (`skipped` with the reason from `force_refusal`); `changed` is only the fallback.
  - `cleanup.remove`: each kept offered entry is taken as the call looks it up, before the engine rechecks it; an entry with none kept is skipped with what blocks it, else `changed`.
  - A paused repository, or one on an absent volume, returns before any kept review is touched, and so does a call whose wait for the service's own look of the worktree ran out (`busy`, issue #541).
  - Once consumed, the review is gone whatever the engine then decides (removed, refused, withdrawn, failed), so a withdrawn request cannot be retried on the old review.
- `dry_run` defaults to false on the wire; the app always sends it explicitly. A paused repository is not touched; a repository on an absent volume is not read.
- A worktree the engine will not remove is normally a `skipped` result with a reason (`busy`, `unavailable`, `protected`, `changed`), not an error. `worktrees.remove` alone does return errors: `protected` for the main checkout, a locked worktree or a paused repository, and `changed` for a worktree that differs from what was checked or is no longer known (`worktrees.forceRemove` answers only `confirmation_mismatch`, `invalid_params`, `skipped` or `failed`). Git refusing is a `failed` result with `git_refused`; Git stopping part-way, or an outcome that could not be read, is `failed` with `error`. A removal that could not be journaled first never reached Git: `skipped` with `error` (`NotJournaled`, issue #531 F8). `cleanup.remove` reports every item by the registry's path, so Git spelling the same place differently cannot drop a removed worktree from the reply (issue #531 F7).
- `measured_reclaimed_bytes` is the rise in the volume's free bytes across the removal (a reading of free space, so other activity moves it). Cleanup reports only the total; a volume that cannot be asked reads 0, meaning "not measured".

```mermaid
stateDiagram-v2
  [*] --> Reviewed: dry_run, review kept in memory
  Reviewed --> Reviewed: new dry_run replaces review
  Reviewed --> Reviewed: paused, offline, own look busy or wrong typed path, review kept
  Reviewed --> Rechecking: call proceeds, review consumed
  Reviewed --> [*]: daemon restarts, review lost
  Rechecking --> Refused: engine recheck says protected, busy or not ready
  Rechecking --> Withdrawn: worktree differs from what was shown
  Rechecking --> GitRemove: still ready and identical
  GitRemove --> Removed: git worktree remove, no force
  GitRemove --> Failed: Git refused, never retried with force
  Removed --> Reconciled: hint, next pass drops the row
  Refused --> [*]
  Withdrawn --> [*]
  Failed --> [*]
  Reconciled --> [*]
```

*The review is consumed on entry to `Rechecking`. Refusals before that point (paused repository, absent volume, the service's own look still running, a wrong typed force path) leave it in place. A `worktrees.remove` preview that is no longer removable is past that point: the review is used up (issue #531 F5).*

### Sequence: cleanup, then removal

```mermaid
sequenceDiagram
  autonumber
  participant App as App Cleanup screen
  participant Srv as Daemon handlers
  participant Eng as Remover and Cleaner
  participant Git as Real Git
  participant Disk as Disk and idle scan
  App->>Srv: cleanup.candidates (repo)
  Srv->>Eng: offer, using cached looks
  Srv-->>App: groups, reasons, combined estimate
  App->>Srv: cleanup.remove ids, dry_run true
  Srv->>Eng: preview each, keep offered entries
  Eng->>Git: status, rev-parse, merge checks
  Eng->>Disk: idle scan
  Srv-->>App: dry_run result, estimate
  Note over App: person reviews and confirms
  App->>Srv: cleanup.remove ids, dry_run false
  loop each selected worktree
    Srv->>Eng: run with kept entry, fresh activity
    Eng->>Git: re-gather all inputs, classify again
    alt unchanged and still ready
      Eng->>Git: worktree remove (no force)
      Git-->>Eng: removed or refused
    else differs or not ready
      Eng-->>Srv: skipped, reason changed or protected or busy
    end
  end
  Srv->>Srv: hint reconcile
  Srv-->>App: removed, skipped, failed, measured_reclaimed_bytes
```

## Releasing a repository (`repos.remove`)

`leave::leave` gives a repository back to plain Git and **never touches a worktree**: it sets the shim marker to `paused` first (the marker is never left `enabled`), then removes the repository's registry rows; with a purge it also removes `<common>/tadpole`, guarded as in the CLI (an unfinished operation, kept copies in `conflicts/` or `swap/`, or an open, unreadable or damaged removal journal block it). Everything that can refuse is checked before anything changes; a failure between steps leaves the shim on plain Git. It is refused (`busy`) while a creation is recorded as unfinished or a writer holds a worktree. The wire's `low_space` error on `repos.remove` is declared in the schema (a golden file exists) but nothing in the daemon raises `ErrorKind::LowSpace` (only the enum and its tables mention it) [verified by grep]; `leave` never needs space because it does not move bytes.

## Safety invariants for this piece

1. No deletion without a fresh classification that is selectable.
2. Dirty or unmerged work is never deleted by the normal path; Git refuses as the second oracle.
3. A preview binds the later call; stale or missing preview means nothing is deleted.
4. Unknown is never Ready; age alone is never Ready.
5. Ignored files are deleted by removal; they are listed in the preview. Git's status collapses an ignored directory to one entry, so `review_ignored` walks inside each one (links not followed, at most 50,000 entries per worktree and 32 levels). A removal is held back by a credential-looking name (`.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`), a `.git` or a bare repository (another repository or worktree), or anything the walk could not check (too large, unreadable, a link out of the worktree); the preview names each one and force can still remove it (audit A F1). A folder of tracked files that has become a repository of its own holds it back the same way, because `git status` says nothing about it. Regenerated tool output is not walked: `node_modules`, `target`, `.build`, and directories holding `CACHEDIR.TAG` or `pyvenv.cfg`. Whether other ignored data should block is an open owner policy question (stated in `remove.rs`).
6. The branch is never deleted.
7. **Removal is journaled before it acts** (issue #373, tenet 3). Normal and force removal each append an `Intent` line (`remove` or `force-remove`) to `<common>/tadpole/removals.log`, flushed with `F_FULLFSYNC` like the creation journal, before the destructive Git call; the directory that holds `<common>/tadpole` is flushed first, every time, because a new directory's name is not durable until its parent is. If the directory flush or the line fails, nothing is removed and the outcome is `NotJournaled` (issue #531 F8; `Failed` before 2026-12-10). Force makes its last file-content check **after** the `Intent` is on disk, so an edit made while the journal is flushed withdraws the removal and the line is closed `Undone` (issue #531 F6). After the call, Git's own worktree listing and the folder close the line: Git no longer lists it and its folder is gone is `Done`; Git still lists it, its folder is there and Git did not say `failed to delete` is `Undone`; a partial delete (listing and folder disagree, or Git said `failed to delete`) leaves the `Intent` open, and an unreadable listing or folder leaves it open as "unfinished". The file is separate from `journal.log` so creation recovery never sees a removal. There is still no undo or trash: the journal records that a removal was started and how it ended; it does not restore anything. Lines carry the operation id, step and state only, not the path: that format is unchanged, so every older reader still parses every line. The worktree's path (#423) goes in a side record, `<common>/tadpole/removals.paths` (`op_id TAB path`, with `%`, tab, newline and other control bytes written as `%XX`), appended before the `Intent` and best effort: it never blocks a removal, and a removal with no path line (an older log) is still reported, without a path. `tadpole doctor` (`removals` check) reads both files and lists every operation whose last line is an `Intent`; it never repairs, closes or deletes anything. A line it cannot parse is counted and reported as a warning, never read as "no unfinished removal" (issue #531 F9). A purge of `<common>/tadpole` (`leave` with purge, `tadpole release --purge`) is refused while a removal is open, the journal cannot be read, or it has a line that cannot be read, because the journal is the only record of a removal that stopped part-way (issue #531 F10). An open `Intent` can also be a removal still running at that moment. `crates/daemon/src/removal_journal.rs`, `crates/core/src/clone/removals.rs`. [verified: tests in `remove.rs`, `force.rs`, `removal_journal.rs`, `removals.rs`, `crates/cli/src/commands/unfinished_tests.rs`]

## Failure behaviour

| Situation | Result |
|---|---|
| Git cannot list or answers an error | `Refused::ListFailed` or `Failed`; nothing deleted |
| Volume offline or path missing | classified `Unknown`, refused or `skipped unavailable`; never pruned |
| Process starts using the worktree after the recheck | not caught by Git (an open file or cwd is not something Git checks): time-of-check to time-of-use window, stated as a known limit |
| Daemon restarts between preview and removal | review lost; `changed`; preview again |
| Space scan over budget or failing | "not measured" (all-zero), never a plain zero meaning "no bytes" |

## Not built yet

- Undoable removal; trash or archive of removed worktrees. (Removal is journaled since #373, but the journal is a record, not an undo.)
- Space-based admission at creation (policy exists, no call site).
- Streaming progress for long cleanups; per-item reclaimed bytes for cleanup.
- Bulk force removal (by design never).
- Review tokens in the wire contract (kept review is in memory).

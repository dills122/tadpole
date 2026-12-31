# 07 · Reconcile, coverage and looks

**In plain words.** Git is the boss and the disk is the witness. The daemon never trusts its own notes about worktrees: every 30 seconds, and again whenever the shim leaves a note, it asks Git "which worktrees exist?" and checks the disk, then updates its list. It then labels each worktree: *managed* (Tadpole built it and left proof), *missed* (it exists but never went through Tadpole), *unmanaged* (by choice, or too old to be Tadpole's), *pending* (being built or in use) or *unknown* (cannot tell, so no claim). Slow questions ("is this branch merged?", "how much disk is private?") are answered from the last known result right away and refreshed in the background, so the screen never freezes.

## Purpose

Keep the registry true (reconcile), say honestly how far Tadpole manages each worktree (coverage and launcher coverage), count why requests went to plain Git (delegations), keep slow per-worktree facts fresh without blocking readers (looks, stale-while-revalidate), and handle offline volumes without ever treating "cannot see" as "gone".

## Where the code lives

| Concern | Path |
|---|---|
| Reconcile loop and passes | `crates/daemon/src/reconcile.rs` (`Reconciler`, `PassReport`, `Hint`, `Origin`, `WorktreeObs`, `Reach`, `presence`, `vouches_for_missing`) |
| Live wiring, spool watcher, events from passes | `crates/daemon/src/server/live.rs` (`LiveConfig`, `start_live`, `diff_pass`, `announce`, `poll_spools`, `collect_removed`) |
| Coverage rules, launchers, delegation ledger | `crates/daemon/src/coverage.rs` (`apply_pass`, `LauncherBook`, `Launcher`, `Ledger`, `WINDOW_SECS`) |
| Spool reader | `crates/daemon/src/spool.rs` (`SpoolReader`, `Poll`, cursor, launcher mapping) |
| Install date | `crates/daemon/src/install_epoch.rs` (piece 05) |
| Collection of vanished worktrees; E13 lock | `crates/daemon/src/collect.rs` (`Collector`, `Verdict`, `Keep`, `Volume`, `VolumeKind`) |
| Looks cache and workers | `crates/daemon/src/server/removal/` (`look.rs`: `Glance`; `look_queue.rs`: `Looks`, `LookQueue`; `look_worker.rs`: `LookWorker`; `look_requests.rs`: `Look`; `state.rs`: `GLANCE_TTL`, `FIRST_LOOK_WAIT`, `FAILED_LOOK_RETRY`, and the lock order) |
| Attention list | `crates/daemon/src/server/repos/attention.rs` (`attention_items`, `Attention`, `refresh_attention`, `TROUBLE_AFTER`) |
| Classification of a worktree (pure) | `crates/core/src/classify/` (`merge.rs`, `activity.rs`, `groups.rs`, `observed.rs`) |

## Technology and patterns

- **Hints are not truth.** A `Hint::Repo(id)` (from the spool watcher, `repos.enroll`, `repos.resume`, `repos.pause`) only chooses which repositories the next pass looks at sooner. A hint naming nothing enrolled is dropped: reconcile never enrolls.
- **Observe without the lock.** `Reconciler::pass` reads rows under the registry lock, runs `git worktree list --porcelain` and checks the disk with the lock released, then commits under the lock. A `raced` plan is skipped and redone next pass.
- **Never delete on uncertainty.** Reconcile only runs read-only Git. It never prunes, removes, recreates or locks anything. A `locked` or `prunable` mark is recorded, never changed.
- **Evidence-only upgrades.** Reconcile never claims `Managed`; the coverage step does, and only on evidence (the `tadpole-managed` marker file the clone engine writes in the worktree's Git admin directory when creation finished).
- **Stale-while-revalidate.** Read paths return the last known value immediately; an old or missing value is refreshed on a background worker and announced as an event when it changes.
- **One worker per repository** for looks, with refreshes of shown looks taking turns across repositories; **one scan at a time** for space; both run with no registry lock held.
- **Memory-only counters.** The delegation ledger and launcher book live in memory; a restart rebuilds them: the first spool poll finds no cursor, reads `events.old.jsonl` and then `events.jsonl` from the start, and refills the 7-day window from whatever those files still hold (the current file is capped at 256 KiB and there is one rotated file, so a busy repository can lose older events). That can under-count and never over-claims. (The module comment at `coverage.rs:74` still says a restart starts empty, and at `coverage.rs:54` that delegation counts are empty until the shim records them; both are stale.)

## Reconcile in steps

1. A timer fires every `reconcile_every` (default 30 s, `--reconcile-secs`), or hints arrive (merged if several queue up while a pass runs). At daemon start every registered repository gets one hinted pass.
2. For each target repository: check **reach** of the repository's common directory (`Present`, `Gone`: path missing while its device is still mounted, `VolumeOffline`: what remains is another device).
3. If present, run `git worktree list --porcelain -z` through `tadpole_core::git`. Build a `WorktreeObs` per entry with `Origin`:
   - `Primary`: the main checkout;
   - `Shim { op }`: the admin directory holds the managed marker;
   - `Creating { op }`: an operation record exists under `<common>/tadpole/ops/` and no marker yet;
   - `FoundLater`: Git lists it and no evidence says Tadpole made it;
   - `Unknown`: Git no longer lists it.
4. For each worktree compute **presence** from the disk (`Reconciler::presence`): `Present` only if the directory exists and has a `.git` entry (the device is remembered); `Missing` if the path is gone **and** the nearest existing ancestor is on the expected device (the remembered device, else the repository's); on another device the answer is `VolumeOffline`, **except** when the path's own device was never remembered (after a restart) and its parent is live (`parent_is_live`: the root of a mounted volume, or a directory with entries), which is `Missing` (#289: a mounted volume that is not the repository's own); a remembered device that no longer matches stays `VolumeOffline`; a directory without `.git` where a worktree was (the empty mount point an unmount leaves, or another volume mounted there), an unreadable path or no ancestor is `Unknown`.
5. Commit `Registry::apply_facts`. A registration Git no longer lists is dropped from the registry **only** when the disk vouches the volume is there (`vouches_for_missing`: the device was seen this run, or, with no such memory, the parent is populated and on the repository's device, or `parent_is_live`); otherwise the row stays `Unknown`. A repository or worktree is counted as updated (`ApplyReport`) only when its path, volume, availability, HEAD or presence actually differs, so an unchanged pass announces nothing (#929: every row used to count, so every 30 s pass published `events.repoChanged` for every repository). After a restart the device memory is empty, so only a row whose parent is an empty directory that is not a mount root lingers `Unknown`: that may be the mount point an unmounted volume leaves behind, and it says nothing about the directory.
6. Live wiring (`start_live`'s `on_pass`): `apply_pass` (coverage) → `collect_removed` (resolve pending-adoption rows for vanished paths) → `refresh_adoption` → `diff_pass` (compare with the previous snapshot, per-worktree changed fields) → `announce` (`events.worktreeChanged`, `events.repoChanged`) → attention refresh (`events.attentionChanged`).
7. A pass that cannot run (registry unreadable) is counted; three in a row raise `daemon_trouble`.

A **moved repository** is flagged `Availability::Moved`, never duplicated: reconcile works only on registered repositories, matched by stored common directory. Re-enrolling at the new location is `Enroller::confirm_move` (not on the wire). A repository on an unmounted volume is `volume_offline`, never `moved`.

## Coverage classification

`coverage::apply_pass` turns each worktree's `Origin` into the registry's `Coverage`. Evidence beats everything; a `FoundLater` worktree's classification is **sticky** so pausing or resuming does not rewrite history, except that a dated legacy finding still withdraws an earlier `Missed` as `Unmanaged`.

| Origin seen by reconcile | Coverage | Why |
|---|---|---|
| `Shim` (marker present) | `Managed` | observed: created through the service |
| `Creating` (operation record, no marker) | `Pending(OperationInProgress)` | the shim began and has not finished |
| `Primary` | `Unmanaged` | the main checkout is never created by the shim |
| `FoundLater`, repository enabled | `Missed` | registered with Git, never seen going through the shim |
| `FoundLater`, repository paused | `Unmanaged` | the repository was not meant to be intercepted |
| `FoundLater`, created before the repository's cutoff | `Unmanaged` | not Tadpole's to manage: older than the later of the install date and the repository's enrollment date (`CreatedBeforeInstall` or `CreatedBeforeRepository`; owner spec 2026-12-08, #645) |
| `FoundLater`, marker missing or unreadable | unchanged | cannot say whether it should have been intercepted |
| `Unknown` | unchanged | no observation, no claim |

```mermaid
stateDiagram-v2
  [*] --> Unknown: new row, no evidence yet
  Unknown --> Missed: found later, repo enabled
  Unknown --> Unmanaged: found later and repo paused, or older than the repository cutoff, or primary
  Unknown --> Pending: operation record, no marker
  Pending --> Managed: marker appears, creation finished
  Unknown --> Managed: marker seen
  Missed --> Managed: marker appears
  Missed --> Unmanaged: created before the repository cutoff
  Unmanaged --> Managed: marker appears
  Managed --> [*]: worktree removed
  Missed --> [*]: worktree removed
```

Notes: a worktree whose directory is gone and was `Missed` is **reported** as `Unmanaged` (it cannot have been missed by Tadpole and is no attention item, `reported_coverage`), while the stored value is kept so a directory that returns is a miss again. The wire's `Pending` reasons are mapped from core's (piece 06). The wire has five coverage states (`managed`, `pending`, `missed`, `unmanaged`, `unknown`).

**Bypass versus delegation.** A found-later worktree in an enabled repository means either a launcher bypassed the shim or the shim saw the request and handed it to plain Git. A delegation leaves nothing on disk, so the two look alike. The shim therefore writes a spool line for each delegation, and the daemon counts them (below). The worktree itself still shows `Missed` because the registry never claims coverage it did not see.

### Launchers and delegations

- **`LauncherBook`:** ten known launchers (`orchestrator`, `claude_cli`, `codex_desktop`, `plain_terminal`, then `claude_desktop`, `codex_cli`, `opencode`, `cursor`, `vscode`, `jetbrains`; the last six added 2026-12-09, owner answers L3/L8), each `Missed` until a shim hit from it is observed in the window. The launcher is derived from the spool line: an explicit label, else the shim directory name (both matched against the wire names), else the parent executable (`claude` is `claude_cli`, `codex` is `codex_cli`, `ao` or `ao-...` is `orchestrator`), else the parent app bundle name (ChatGPT, Claude, Agent Orchestrator, Cursor, Visual Studio Code, OpenCode, the JetBrains IDEs), else `zsh`, `bash`, `fish`, `sh` or `dash` for `plain_terminal` (`spool.rs`).
- **`Ledger`:** counts of typed delegate reasons per repository over a trailing 7-day window (`WINDOW_SECS` = 604,800 s, half-open `(now - window, now]`; a future timestamp is clamped to now). The delegation rate is `delegated / (created + delegated)` over the same window. Requests refused before any work (a path that exists) are neither.

### Reading the spool

Rules in `spool.rs` (the format contract is [shim-spool](../gates/evidence/shim-spool.md)): every byte is untrusted; files are opened `O_NOFOLLOW | O_NONBLOCK` and must be regular; at most `MAX_READ` bytes per file per poll; whole lines only (a trailing fragment waits for the next poll); a bad line is skipped and counted, never aborts; the cursor is `(device, inode, offset)` per repository, and a different inode means rotation so the rest of the old file is read first; the last `SEEN_IDS` ids are remembered so a re-read is harmless. The daemon never writes or deletes a spool file.

## Looks and stale-while-revalidate

A **look** is the expensive per-worktree read: `Remover::preview` runs Git (`status` with untracked and ignored, `rev-parse`, merge assessment), the idle detector (a libproc scan of the worktree) and the inactivity assessment, and returns a `Classification` (`Current`, `NeedsReview`, `ReadyToRemove`, `Unknown`) plus the `merge` and activity fields. It can take seconds on a large worktree. (The owner's bug of 2026-12-08: the first `worktrees.list` after a cache expiry took 11 s against a 10 s client timeout.)

How it is served (`server/removal/look_requests.rs`, `look_queue.rs` and `look_worker.rs`):

1. `worktrees.list`, `repos.list` and `cleanup.candidates` use `Look::Cached`. A `Glance` younger than `GLANCE_TTL` = 30 s is served as it is. An older one younger than `STALE_LOOK` = 5 min [design choice, not measured] is served **at once** while a new one is made in the background. One older than that is queued together with the request's other stale rows, linked worktrees first, and waited for within the request's one budget; what is not done in time is shown as it was.
2. A row never looked at (with its recorded activity) is waited for the same way, within `FIRST_LOOK_WAIT` = 1 s in all; rows are then marked not looked at yet (`needs_review` counted conservatively, the main checkout protected). `repos.list` does not look at a main checkout at all: it is protected, so it is in neither count.
3. **Nothing is walked because time passed.** After a reconcile pass, while a client is subscribed to `repos` or `worktrees`, the live loop queues a look only for a shown worktree whose recorded activity moved since its look (the shim's spool moves it; no pass announces it) or whose last look failed longer ago than `FAILED_LOOK_RETRY` (`Looker::refresh_shown`). It starts no space scan. An uncommitted edit, a process leaving a worktree, build output or time passing the idle threshold is seen when a client next asks, so an open screen that wants it must ask (the app's timer, only while visible). This replaces the 5 min timer refresh of #929, which walked every shown tree again for a client that was hidden.
4. Each repository has one `LookQueue` and at most one worker thread (`LookWorker`), so only one worktree of a repository is walked at a time and a slow repository never holds up a look another is waiting for. One look per worktree path at a time (`queued`). A look nobody waits for is a background one: it takes a turn in one lane shared by all repositories and its walk rests as it goes (about a third of a core [design choice], `look_pace`). A look a request waits for goes first, takes no turn and does not rest (a stale one only until the request's deadline). A removal of the worktree or a `worktrees.inspect` ends the resting too. A worker shares one captured process-table snapshot (`IdleBatch`, #764) among its looks for at most 2 s; each look walks its tree once, even when it asks the strict and then the relaxed idle question (`IdleLook`); `worktrees.inspect` and removal make a live libproc scan. A worker look (`Depth::Glance`, `Remover::deferring_ignored_check`) runs `git status` without listing ignored files and skips the ignored walk unless the worktree is ready to remove, or would be after the relaxed idle check; such a candidate gets the full ignored check first, so ready counts match a full preview. A row that cannot be ready therefore does not name ignored data among its reasons (#929).
5. A failed look (Git does not list the path, as for an unmounted volume) is left alone for `FAILED_LOOK_RETRY` = 10 s, so a screen refreshing on every event does not start a failing Git call each time. It drops the last good `Glance`, so lists show the worktree as not looked at.
6. When a look changes what a client would see (`shown` compares the values without the look time, including a failed look that drops a good one), the worker publishes `events.worktreeChanged` with `fields: ["local_changes", "merge", "cleanup"]` and `events.repoChanged`; the client refetches.
7. `Glance`s are kept up to a day so a screen can show a stale label while the new one is made. A recorded-activity change makes a look stale.
8. At start `prewarm_looks` queues the first look of every linked worktree as background looks (paced, one at a time), so the first screen finds them done or under way; a list that asks for one moves it up.
9. **Removal and cleanup execution never use the cache.** `worktrees.remove` and `worktrees.forceRemove` run the engines' fresh preview or review, and `cleanup.remove` re-runs `Cleaner::offer` fresh for a dry run and for any unshown entry before the engine rechecks the worktree (piece 08). `cleanup.candidates` (the Cleanup screen's list) uses the same cached look as `worktrees.list`. `worktrees.inspect` uses `Look::Fresh`.

**Activity evidence.** The registry's `last_activity` column exists, but **nothing in the daemon writes it on `main`** (`grep` for `set_last_activity` finds no non-test caller) [verified]. The substitute is `classify::observed`: the newest of the worktree's `HEAD` reflog entry, the index mtime, the newest commit author time and the newest mtime in a bounded sample of tracked files, used only to push readiness away; the idle detector decides "busy" (a shared batch snapshot for background looks, a live scan for inspect and removal). Unknown is never read as inactive.

## Volumes and offline handling

- Each repository records its `volume_id` (device number). `repos.list` returns `volumes` from `statfs` of the nearest existing ancestor of the common directory: mount path, `online`, `apfs`, `free_bytes`. A volume that is not reachable is `online: false` with no free bytes; mount point is a best guess from `/Volumes/<name>`.
- **Offline is never deletion.** `BackendError::VolumeOffline`, `Presence::VolumeOffline`, `Availability::VolumeOffline` and `Support::Unknown` are all "do nothing" signals. `collect.rs` returns `Keep::VolumeOffline`, and `Keep::RegistrationLost` when Git's own prune already dropped a registration while the path is missing on a removable volume (E13 [measured, Apple Git 2.50.1]).
- **The E13 lock.** `Collector::guard` can lock a worktree on a removable or network volume so Git's `prune` cannot drop its registration while the volume is away; the lock reason starts with `LOCK_REASON`, only a lock with that prefix is ever unlocked by Tadpole, and a user's lock is never touched. The caller must say whether the volume is removable. `collect.rs` states the intent: with no volume-kind probe, an unsure caller passes `Removable`, which collects nothing for a missing path. The lock half (`guard`, `unlock_own`) has no caller outside tests. The only daemon caller of collection (`collect_removed` in `server/live.rs`) uses a path heuristic for the volume kind instead: `VolumeKind::Removable` when the repository's common directory starts with `/Volumes`, else `Internal`, so a repository outside `/Volumes` is treated as internal and its missing paths can be collected. Whether it is mounted comes from the repository's reach.
- **Attention** items (`events.attentionChanged`): `missed_coverage` per missed worktree (not for legacy worktrees or ones whose directory is gone), `daemon_trouble`, `low_space` (an online volume below the minimum the owner set; no minimum means never low), `volume_offline`, `repo_moved`. Unreadable free space is not reported.

## Scans

- **Space scans** (`space_report.rs`, piece 08): one background scan at a time in the whole daemon, per repository, bounded to `MAX_FILES` = 200,000 files (plus the Tier B seed allowance capped at `deps_report::DEP_FILES_CAP`), results cached `CACHE_TTL` = 5 min (30 s until #929, superseded); a repository over the budget is "not measured" (all-zero) for every worktree and is not scanned again for `TOO_LARGE_RETRY` = 30 min unless its set of worktrees changes (#929; both values design choices, not measured); a scan that changes numbers announces `events.worktreeChanged` with `fields: ["space"]`. A scan starts only when `worktrees.list`, `cleanup.candidates` or `worktrees.inspect` asks; no timer starts one, and `repos.list` and removals never do. A scan it starts first waits until no look is queued or running (500 ms of quiet; design choice), so the looks of a read go first and its own open directories do not make a worktree look in use. The wait ends at the latest 30 s after the scan is queued, time behind other scans included, and at once while a removal or cleanup waits for a number; looks never wait for a scan, so looks queued during one run beside it (S140).
- **Adoption scan**: retired on the owner's 2026-12-17 decision. It only logged a count line while re-share was off, and no RPC returned it. The code is kept by archive tag (`archive/adoption-report-2026-12-17`). The registry's `pending_adoption` table stays; collection uses it.

## Reconcile and coverage as a sequence

```mermaid
sequenceDiagram
  autonumber
  participant Shim as git shim
  participant Spool as spool file
  participant W as spool watcher
  participant Rec as reconcile thread
  participant Git as real Git
  participant Reg as Registry
  participant Hub as event hub
  participant App as App
  Shim->>Spool: append created line (and marker, journal)
  W->>Spool: poll every 1 s, whole lines only
  W->>Rec: Hint repo
  W->>W: update ledger and launcher book
  Rec->>Reg: read rows, lock released
  Rec->>Git: worktree list --porcelain
  Rec->>Rec: presence from disk, Origin from marker and ops
  Rec->>Reg: apply_facts, then apply_pass sets Managed
  Rec->>Hub: worktreeChanged coverage, attentionChanged
  Hub-->>App: events with ids only
  App->>Reg: refetch worktrees.list through the server
```

## Failure behaviour

| Situation | Behaviour |
|---|---|
| Git cannot run or answers an error | the repository's pass is a failed pass for that repository; rows stay; `Unknown` presence; no deletion |
| Registry locked or unreadable | pass reported failed, counted toward `daemon_trouble` |
| Spool file torn, rotated, replaced by a symlink | torn line waits, rotation read in order, symlink refused |
| Volume unmounted | presence and availability say so; nothing dropped or removed |
| Clock moved back | future timestamps clamped; a future "last activity" makes activity `Unknown`, never inactive |
| Daemon down while shim creates | spool and markers stay on disk; the first pass after start catches up, and the first spool poll rebuilds the ledger and launcher book from the files still on disk |

## Not built yet

- Re-share and therefore adoption. The detect-and-report scan was retired on 2026-12-17.
- A wire field for Tier B counts and the install dates.
- A real volume-kind probe for the E13 lock (the daemon uses the `/Volumes` path prefix as a stand-in).
- Writing the registry's recorded `last_activity`.
- Delegation counts that do not depend on the spool files: after a restart they are rebuilt only from what the rotated spool (256 KiB current plus one old file per repository) still holds.

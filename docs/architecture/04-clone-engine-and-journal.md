# 04 · Clone engine and journal

**In plain words.** This is the part that actually builds a new worktree. It asks Git to register an empty worktree, copies files from a sibling worktree as copy-on-write clones, moves them into place without ever replacing a file that is already there, lets Git fill in whatever is left, and writes a small "this one is managed" note. Before each step it writes the step in a notebook (the journal), so if the process dies, the next run can finish or undo the work without guessing. Nothing is ever deleted unless it can be proven to be ours and safe.

## Purpose

`CloneBackend` implements the frozen `StorageBackend` contract for the "clone" backend: create a registered, complete Git worktree whose files are APFS clones of an existing checkout of the same repository, and keep it recoverable at every instant. The journal and the operation records are the authority for crash recovery; the daemon's SQLite registry only mirrors them.

## Where the code lives

All in `crates/core/src/`:

| File | Role |
|---|---|
| `backend.rs` (frozen) | `StorageBackend` trait, `MockBackend`, the `backend_contract` suite every backend must pass, `JournalReader` |
| `types.rs` (frozen) | `CreateRequest`, `Target`, `CreateOutcome`, `DelegateReason`, `ViewHandle`, `ViewReport`, `Coverage`, `PendingReason`, `JournalEntry`, `JournalState`, `RecoveryReport`, `BackendError`, `ReshareOutcome`, `SkipReason` |
| `clone/backend.rs` | what the backend is: `CloneBackend`, `CreateOptions`, `CancelToken`, `RepoResolver`, and the calls that need no operation of their own (`recover_repo`, `settle_unfinished`). Its module comment maps the files below |
| `clone/backend/create.rs` | `create`: decides, takes the lock, writes the record, then drives the steps in order |
| `clone/backend/create/` | the steps, with their ordering rules: `register.rs`, `staging.rs` (`stage`, `publish`), `fill.rs`, `finish.rs` (`relocate`, `finish`). The refresh step is short and sits in `create.rs`. `operation.rs` is the running creation they share (`Cx`, one operation's context, and `Fail`). `undo.rs` is the way back (`undo_registration`, `take_back`, `abandon`) |
| `clone/backend/view.rs` | the frozen trait for worktrees that exist: `inspect`, `release`, `estimate_reclaim` |
| `clone/backend/guard.rs` | `index.lock` and Git's `locked` on an unfinished worktree, and `refresh_held`, the index refresh under them |
| `clone/backend/lock.rs`, `sources.rs`, `admin.rs`, `git_calls.rs`, `disk.rs` | `RepoLock`; `rank_sources`; a worktree's Git admin directory and the managed marker; running the pinned Git; small file-system questions |
| `clone/eligibility.rs` | `gather_facts`, `decide`, `RepoFacts`, `AddFlags`, `CloneEntry` (piece 03) |
| `clone/primitive.rs` | `clone_file`, `clone_file_walked`: verified single-file clone, descriptor-relative, no-follow; `clone_batch` (`primitive/verify.rs`): the same checks for many files, on at most two verification threads |
| `clone/publish.rs` | `Publication::{InPlace, Hidden}`, `Layout`, `rename_excl`, `link_exclusive`, `move_tree`, `Node`, refusal classification |
| `clone/journal.rs` | `FileJournal`, op records, failure causes, `classify`, `scan_op_records`, durability helpers |
| `clone/recovery.rs` | `recover_repo` (via `CloneBackend`), `Active`, `Recovered`, rules for dead owners |
| `clone/removals.rs` | read-only removal journal reader, `removals.paths` side record and purge blocker for worktree removal (piece 08) |
| `clone/probe.rs` | volume probe: APFS check plus a real `clonefile` test |
| `clone/post_checkout.rs` | `resolve` and `run` of the `post-checkout` hook for callers that take it over |
| `clone/idle.rs` | idle detector (strict; gates removal). The re-share engine that used it was retired 2026-12-09, see [archived](../archived/core-retirements-2026-12-09.md) |
| `git/` | typed wrappers over the pinned Git (`Git`, `launcher`, `worktree`, `status`, `attr`, `config`, `rev`, `tree`) |

Tests: `clone/backend/tests.rs`, `clone/recovery.rs` kill matrix, `crates/git-shim/tests/clone_create.rs`, and the conformance parity tests ([piece 13](13-testing-and-ci.md)).

## Technology and patterns

- **`fclonefileat` from an open descriptor** (`primitive.rs`). Every path component is opened with `openat(O_NOFOLLOW | O_DIRECTORY)` from the previous descriptor, so a component swapped for a symlink during the call is refused or never followed. The clone is made from the descriptor that was checked to be a regular file.
- **Verify the clone, not the source.** A clone is an immutable snapshot at clone time. Size, executable bit and the Git blob hash (SHA-1 of `blob <len>\0` plus bytes, to match the blob id Git already knows) are checked on the staged file; a mismatch unlinks it. A source that is being edited costs only sharing, never correctness.
- **Metadata parity (E23).** After cloning, the staged file is compared with a reference file created exactly as Git creates one (mode, uid, gid, BSD flags, xattr names, ACL). `clonefile` copies xattrs and there is no flag to stop it on macOS 26.6.2 [measured, `docs/gates/evidence/e23.md`], so a clone that differs is unlinked and `ModeMismatch` makes Git write that file.
- **Journal before act.** `Intent` is appended and flushed before a step runs; `Done` (or `Undone`) after. Append is under an exclusive `flock`; durable writes use `F_FULLFSYNC` because plain `fsync` on macOS does not reach stable storage. The removal path side record (`removals.paths`, piece 08) appends through the same helper (`journal::append_line`, #586 F6).
- **File journal, not SQLite, decides recovery.** Recovery must work with no daemon and in the shim process; a text append log has a simple torn-tail rule. The daemon mirrors entries into SQLite for display only.
- **Rename-based atomicity and never overwrite.** Staged directories move with one `renameatx_np(RENAME_EXCL)`, which fails if the name exists (`publish::rename_excl`); the index is built privately and published with an exclusive hard link (`link_exclusive`, fails with `AlreadyExists`); files Git writes use `checkout-index` without `-f` (`O_EXCL`); the final name in hidden publication is taken by `git worktree move`, which refuses an existing target. **An occupied destination is a visible preservation failure, not an overwrite.** (E20: plain Git has the same early-writer exposure [measured, `docs/gates/evidence/e20.md`]; Tadpole chose not to inherit it.)
- **Per-repository `flock`** on `<common>/tadpole/lock`, held for registration (`RepoLock`; it covers threads and processes and is released if the process dies), and briefly again for a hidden build's final `git worktree move` (`relocate`; recovery's hidden move takes it too). Cloning runs without it, so several creations proceed in parallel.
- **Git does everything Git owns.** Registration is `git worktree add --no-checkout --lock --reason initializing`; as soon as Git returns the operation takes `index.lock` (content `tadpole-op=<op id>`) and keeps it, with Git's `locked` (`initializing`), until `finish` (#629). The index is built by `git read-tree HEAD` into a private file and published with an exclusive hard link; the leftover files are written by `git checkout-index`; the index is refreshed by `git update-index -q --refresh` on a private copy that then replaces the index, because the operation holds `index.lock`. Tadpole never writes index contents. A soft reset after registration reproduces `ORIG_HEAD` and the first `HEAD` reflog line that plain Git's final `reset --hard` leaves.
- **Cancellation token.** `CreateOptions::cancel` (an `Arc<AtomicBool>`); every step checks it and the Git runner stops children (SIGTERM, then SIGKILL after a grace). Cancellation before registration returns `Busy`. After registration, a cancel that finds the new directory holding only Git's `.git` file takes the worktree back as plain Git does on Ctrl-C and returns `Busy`; otherwise it returns `NeedsRecovery`, with the worktree kept, locked `initializing` and guarded (#629).

## The creation flow

`CloneBackend::create(&CreateRequest, &CreateOptions)`:

1. **Pre-checks** (no mutation). Path absolute; branch name valid (`check_branch_name`); destination absent; `anchor_of` finds an existing worktree to read facts from (none: `Delegate(NoSource)`).
2. **Eligibility** (piece 03): `gather_facts`, then `decide`; `Delegate(reason)` returns without changes. The typed start point, if any, must still name the commit (`StartPointMoved`). The volume probe must say `Supported`.
3. **Register under the lock.** Acquire `RepoLock`; re-check path and branch (`PathExists`, `BranchInUse`; one of several racing requests wins); rank source checkouts (`rank_sources`: up to three worktrees on the same volume, not bare, not prunable, not the target of an unfinished operation; a worktree already at the target commit first); refuse a final name another unfinished operation is building toward.
4. **Write the operation record** `<common>/tadpole/ops/<op id>` (temp file, flush, rename, flush directory; it records the final path, the operation directory, kind, file list, the parent volume UUID and the target commit, #510/#629/#935), then journal `register Intent`, run `git worktree add --no-checkout --lock --reason initializing` (retried a few times only on transient Git lock errors and only if nothing was left behind), take the operation's own `index.lock` as soon as Git returns, verify the registered HEAD equals the target, soft reset, journal `register Done`, drop the lock. If the start point moved (registered HEAD is not the target): a request with a typed start point delegates; a request with no typed start point retries the registration once by commit id, which cannot move (#736). A moved registration is taken back with `undo_registration` (only when the directory holds nothing but Git's `.git` file; it also deletes the branch Git created if it still points where Git put it).
5. **Stage** (`stage`): create the private staging directory (`0700`, `<parent of worktree>/.tadpole-stage-<op id>`, same volume as the worktree), look up blob sizes with `git cat-file --batch-check`, and for every file in the clone set try the ranked sources in order with `clone_batch`: one thread clones in order, a file counts only after its own verification passed, and a name collision first settles every outstanding verification (#639). Case-only or Unicode-normalization collisions (two spellings resolving to one inode in staging) withhold the paths involved from publishing, and any other anomaly withholds the whole tree, so Git writes them in its own order.
6. **Publish** (`publish`): remove what must not be published from staging, then move what remains into the worktree with `renameatx_np(RENAME_EXCL)`. A directory that does not exist in the worktree moves whole in one call; an existing directory is entered and entries move one by one; an existing file is left for Git, which then refuses it.
7. **Fill** (`fill`): `git read-tree HEAD` into a private index file inside the worktree's admin directory, published with `link_exclusive` (an existing `index` is somebody's staged work: `Preserved`), then `git checkout-index -z --stdin` of every path not yet published. Refusals are classified: a collision inside this very run is re-written with `-f` for those names only (plain Git's own order); anything else is a preserved file and the creation fails visibly.
8. **Refresh**: `git update-index -q --refresh` on a private copy of the index that replaces it only on exit 0 or 1 (exit 1, "some file differs", is fine), because the operation holds `index.lock` (#629).
9. **Move** (hidden publication only): `git worktree move` from the operation directory to the final name, under the lock, after releasing Git's `locked` (`initializing`); an existing name, even an empty directory, fails the step.
10. **Finish** (`finish`): release the operation's `index.lock` (only if it still names this operation) and Git's `locked` (`initializing`), write the managed marker `tadpole-managed` (`backend=clone`, `op=<id>`) into the worktree's admin directory with a durable write, journal `finish Done`, remove the operation record (staging went after publishing). Only now is `CreateOutcome::Created` returned; once the marker is durable, a failure of the journal or record removal no longer fails the creation, because recovery closes what is left from the marker (#509, #511).

Journal steps for one creation: `register`, `stage`, `publish`, `fill`, `refresh`, [`move`], `finish`. `finish`, `release` and `verify` are the terminal steps.

**In place or hidden.** The default is `Publication::InPlace`: the worktree is registered and filled at its final path (it is visible, and "Pending" to cooperating readers, from registration on). `Publication::Hidden` builds in an operation-owned directory beside the final path and moves it into place last, so nothing exists under the final name until it is complete. Hidden publication is built and covered by the kill-point tests (`recovery.rs` runs the kill matrix for both modes) but **no production caller selects it**: `with_publication` is called only from tests (`grep` of `crates/` on `main`). The shim uses the default. The owner's E20 record calls it "opt-in" and "not adopted" ([brief](../brief.md#2026-12-06-e20-outcome-early-writer-overwrite-closed-hidden-path-not-adopted-s3-relabelled)). [verified by reading the call sites]

### Creating a worktree through the shim

```mermaid
sequenceDiagram
  autonumber
  participant Caller as Agent or terminal
  participant Shim as git shim
  participant Eng as CloneBackend (in shim process)
  participant Git as Real Git (pinned)
  participant Disk as Repo .git/tadpole and worktree
  Caller->>Shim: git worktree add -b feat ../feat
  Shim->>Shim: guard, read git-shim.conf, parse args
  alt no valid pin
    Shim->>Git: exec next real git (fail open)
  else not a supported form, or marker not enabled
    Shim->>Git: exec pinned git, same argv
  else supported and enabled
    Shim->>Git: rev-parse common dir, resolve commit, find post-checkout hook
    Shim->>Eng: settle_unfinished, then create(request, options)
    Eng->>Git: ls-tree, check-attr, config (eligibility)
    alt Delegate or refused before registering
      Eng-->>Shim: Delegate(reason) or error
      Shim->>Git: exec pinned git, same argv
    else eligible
      Eng->>Disk: flock lock, op record, journal register Intent
      Eng->>Git: worktree add --no-checkout --lock, soft reset
      Eng->>Disk: take index.lock guard, journal register Done, drop lock
      Eng->>Disk: stage clones (fclonefileat), journal stage
      Eng->>Disk: publish by RENAME_EXCL, journal publish
      Eng->>Git: read-tree to private index, checkout-index, update-index
      Eng->>Disk: journal fill, refresh, release index.lock and locked, write tadpole-managed, journal finish, remove record
      Eng-->>Shim: Created
      Shim->>Disk: append spool line (created)
      Shim->>Caller: Git's two lines on stderr and stdout
      Shim->>Git: run post-checkout hook (as git would), status becomes exit code
    end
  end
```

*A failure after registration is not in the diagram on purpose: the shim prints a `fatal:` line, exits 128 and leaves the journal for recovery; plain Git is never run over it. A cancel can instead take back a worktree that still holds only Git's `.git` file, as plain Git does on Ctrl-C (#629).*

## The journal

**On disk** (`<common>/tadpole/`): `journal.log`, one line per entry, `op_id TAB step TAB state`; `ops/<op id>`, one record per unfinished operation (final path, operation directory, kind `create` or `reshare`, file list, and when known the parent volume UUID and the registered commit; written by temp file, flush, rename, flush directory; a `.tmp-<op id>` file is not yet a record and recovery removes a dead writer's); `failures/<op id>`, a short human cause for `doctor` (diagnostic only, never read to decide); `lock`; `recovery.lock` (serializes recoveries); `swap/<op>/<i>` (re-share originals, never settled or deleted; see Recovery). The separate removal journal (`removals.log`, `removals.paths`) is not read by creation recovery; see [piece 08](08-space-cleanup-removal.md).

**Guarantees, stated separately** (`journal.rs` module docs):

- *Process crash* (kill, panic, `SIGKILL`): every acknowledged entry survives; a torn last line is ignored when read and removed by the next append; damage elsewhere is an error and an unparsable record is `Unknown`, never dropped.
- *Power loss or kernel panic*: entries, op records, the managed marker and their directory entries are `F_FULLFSYNC`ed. [unverified]: no test cuts power, and it is only as good as the drive honoring `F_FULLFSYNC`.
- *Full volume*: a failed append reports `NoSpace`, removes its own partial line when it can, otherwise leaves a torn tail the next append repairs.

**An operation is complete** only when its last entry is the `Done` of a terminal step. A step `Done` with no next `Intent` means the process died between steps: unfinished. An operation with an op record is unfinished by definition.

```mermaid
stateDiagram-v2
  [*] --> Recorded: op record written
  Recorded --> Registering: register Intent
  Registering --> Abandoned: nothing registered (or taken back)
  Abandoned --> [*]: register Undone, record removed
  Registering --> Registered: register Done
  Registered --> Building: stage, publish, fill, refresh Intent and Done
  Building --> Failed: error, cancel or kill
  Building --> Finishing: all steps Done
  Finishing --> Complete: locks released, marker written, finish Done, record removed
  Complete --> [*]
  Failed --> Recovering: recover_repo by a later process
  Recovering --> Complete: resumed and finished
  Recovering --> RolledBack: nothing proven on disk
  RolledBack --> [*]: scaffolding removed, steps Undone
  Recovering --> NeedsAttention: edit, HEAD moved, or unknown state found
  NeedsAttention --> Recovering: person resolves it
```

*View coverage while an operation is unfinished is `Pending(OperationInProgress)`; a finished one is `Managed` ([piece 07](07-reconcile-coverage-and-looks.md)).*

## Recovery

`CloneBackend::recover_repo(repo)` (acting) and `settle_unfinished(repo)` (one directory read when there is nothing to do, so it can run before every creation). The frozen trait method `recover(&dyn JournalReader)` only reports, because a journal alone names no repository. Called by the shim before each creation (`handler/attempt.rs`, `settle_unfinished`) and by the daemon at start (`crates/daemon/src/recovery.rs`, `at_startup`). The CLI has no recover command of its own; `tadpole doctor` only reports.

Rules (from `recovery.rs`):

1. **Only a dead owner's operation is touched.** The op id starts with the process id and a timestamp; a live process, an operation another thread of this process runs (`Active`), is left alone; a recycled pid (process started after the operation) is not the owner; an unreadable id is reported.
2. **Nothing is deleted without proof.** Deleted: scaffolding named after the dead operation (staging directory, private index file, empty hidden-build directories), the op record once settled, and a dead writer's `.tmp-<op id>` record (#586 F11). Never: an edit, staged change, half-written file, Git's registration, or a retired re-share's kept copy (a leftover re-share record is reported `BothCopies` and both copies stay; an empty or absent swap directory closes it).
3. **The journal is a claim the disk must back.** After settling, the steps are closed (`Done`, or `Undone` for a rollback) so a second run agrees. A journal failure is returned, never swallowed; every action is idempotent from the disk, so a retry finishes.

| What the disk shows | Action |
|---|---|
| nothing registered, nothing on disk, `register` never `Done` | rolled back: scaffolding and record removed, `register Undone` |
| a lone `register Intent` with no record and no marker (#512 F7) | closed as rolled back, journal only: `register Undone`; nothing deleted |
| registered, but tree gone and its parent exists on the volume whose UUID the record names | rolled back (someone removed it); Git's registration left for Git, never pruned here; the operation's own locks are released so `git worktree prune` can take it |
| same, but parent gone, on another volume, or the record names no volume UUID (an older build recorded a device number, which macOS renumbers and reuses, #935) | left pending: an offline volume is never a deletion cue |
| same, volume matches, but the final or hidden path cannot be looked at, or a tree has appeared | reported; nothing touched |
| a directory at our name that Git does not list | reported `Unregistered`, untouched |
| hidden build moved but links not repaired | `git worktree repair`, then resume |
| registered, tree present, `HEAD` not the commit it was registered at | reported `HeadMoved` (#629): a commit made in the unfinished worktree is never finished over; nothing touched |
| registered, tree present | resume: drop staging, build the index privately and publish by exclusive link (before `fill` was `Done`, an existing index must equal `HEAD`; otherwise it is somebody's staged work: reported), refresh, write missing files with `checkout-index` without `-f`, keep and report any file that differs, finish (after `fill` was `Done`, a difference is an edit made since and finishing does not look at it); a hidden build is moved to its final name, then the marker is written and the record removed in creation's order |
| stale `index.lock` | reported (`IndexLocked`), never removed; the one exception is the dead operation's own guard (`tadpole-op=<op id>`, #629), which the resume works under (refresh on a private copy) and releases, with Git's `locked` (`initializing`), once the tree is complete |

**Known tolerance: Git's own SIGTERM window in `worktree add` (issue #564).** Plain `git worktree add` creates the new directory before it records it for its own signal cleanup. A SIGTERM in that window makes Git remove its admin directory and leave the new directory **empty and not listed** [measured, Git 2.50.1: 5 of 600 runs under CPU load, 1 of 300 without; issue #564]. When the shim is stopped there, the creation stays safe and visible: the operation record stays, `unfinished_creations` lists it (cause `cancelled`), a retry gets `PathExists` and builds nothing over it, and recovery reports `Unregistered` and touches nothing (the table row above). It stays that way **until a person removes the empty directory**; then recovery rolls the creation back and a retry works. Recovery does **not** remove the empty directory itself: that would loosen the rule "a directory at our name that Git does not list is theirs" (review checklist 2.5), which needs a written owner decision, open on issue #564. Pinned by `a_signal_after_git_made_the_directory_but_before_it_listed_it_stays_visible` in `crates/git-shim/tests/signals.rs` (through `assert_unregistered_leftover`).

## Other operations on a view

- **`inspect`** reports `ViewReport { coverage, shared_bytes, private_bytes, unmeasurable }` for tracked regular files against the same path in the other worktrees; ignored and untracked files are not counted here (space accounting for those is [piece 08](08-space-cleanup-removal.md)). Files whose extents cannot be mapped, and files with a sibling copy at that path that exists but cannot be mapped (#586 F8), are in the `unmeasurable` slot only, never in another number.
- **`estimate_reclaim`**: private bytes, "bytes the volume would regain if this view were removed now", never a promise.
- **`release`**: clones are ordinary files, so nothing moves. It journals `release Intent`, verifies `HEAD` is readable, removes the managed marker, journals `release Done`. The worktree stays registered. On doubt nothing is released and the `Intent` is closed `Undone`; if marker removal partly succeeded (the current marker is gone and the other marker path cannot be removed as a file), no managed marker is provably present, so the `Intent` stays open and recovery keeps the partial release needing attention (#512 F7, #780).
- **Re-share (retired 2026-12-09).** The reversible swap engine (`reshare.rs`), `CloneBackend::reshare_many`, its tests and the re-share settling in recovery were removed; the code is kept at the annotated tag `archive/reshare-lane-2026-12-09` ([what it holds and how to restore it](../archived/core-retirements-2026-12-09.md)). It was merged dormant and off by default, and no shipped program called it. The frozen trait method `reshare` stays and answers `Skipped { Unsupported }`; `reshare_candidates` still lists tracked regular files. Recovery still reads a `reshare` record and, if a kept original is on disk, **reports** the file (`BothCopies`) and deletes nothing. The owner's decision of 2026-12-06 that adopting existing worktrees is unavailable while re-share is off still holds; see the note in piece 07 on the daemon's detect-and-report `adopt` module. *The description of the engine that stood here (swap protocol, holder scan, conflict copies) is in the tag, in the module comment of `reshare.rs`.*

## Key data structures

`CloneBackend`, `CreateOptions { add_flags, git_config, start_point, cancel, caller_runs_post_checkout }`, `Publication`, `Layout { op_dir, stage, worktree, holder }`, `Cx`, `Fail::{NoSpace, Cancelled, Preserved, StartMoved, Other}`, `Anchors { volume, commit }`, `FileJournal`, `OpRecord`, `OpScan`, `RecordState::{Known, Unknown}`, `Staged`, `Node`, `Recovered`, `Active`, and the frozen `JournalEntry { op_id, step, state }`, `JournalState::{Intent, Done, Undone}`.

## Failure behaviour (summary)

| Failure | Result |
|---|---|
| Volume not APFS, clone unsupported or unknown | `Delegate`, plain Git, nothing changed |
| Path or branch taken (race) | `PathExists` / `BranchInUse`; the shim passes through and Git reports it in its words |
| Out of space | `NoSpace`; whatever was started is journaled, view is `Pending`, nothing deleted by the operation |
| Early writer occupies a name (editor, another Git client) | `Preserved`; creation fails visibly, `NeedsRecovery`, early data untouched |
| Cancel, SIGINT, SIGTERM | stops Git children. If the new worktree still holds only Git's `.git` file, it is taken back as plain Git does on Ctrl-C and the result is `Busy` (the branch stays); otherwise worktree, staging and record are kept (guarded and locked `initializing`) and the result is `NeedsRecovery` (#629) |
| Process killed | journal and record stay; the next creation through the shim or daemon start settles it |
| Journal unwritable | `BackendError::Journal`, or `NoSpace` when the disk is full: an append failure during registration returns that error (a failed first `register Intent` removes the record; a later one leaves the registered worktree and record), while inside a later step or `finish` it becomes the recorded cause and `NeedsRecovery`. The best-effort closing writes after the marker is durable, and a rollback's `Undone` annotation, may fail without making the creation fail |

## Not built yet

- Production use of hidden publication (built, tested, unselected).
- Production use of re-share, and therefore adoption of existing worktrees.
- Per-file hard-link publication is gone; staged trees move with `RENAME_EXCL` (see `publish` in `clone/backend/create/staging.rs`), and only the index is published with a hard link. The earlier stale-comment finding on the module comment at the top of `clone/backend.rs` (step 4 "exclusive hard links") is superseded: that comment was corrected in #417 (`c0de922c`).
- Creation-time disk-space admission by the daemon (piece 01).
- Non-APFS or cross-volume sharing: always delegated.

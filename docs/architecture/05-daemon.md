# 05 · The daemon (`tadpoled`)

**In plain words.** The daemon is a small background program that remembers which repositories you enrolled and which worktrees they have, keeps that list true by re-reading Git, answers the menu-bar app and the command line over a private local socket, and does the careful work of cleanup and removal. It is the only thing that writes its database. It is not on the path of `git` itself: if it is stopped, the shim keeps working and the next start catches up.

## Purpose

Own the registry of repositories and worktrees, publish it over the `tadpole/0` API, run the live loops that keep it true (reconcile, spool reading, looks, space scans), and run the removal and cleanup engines. On start it settles anything a crash left half-done. It decides nothing about file sharing: that is the shim and the clone engine (pieces 02 to 04).

## Where the code lives

`crates/daemon/src/` (package `tadpole-daemon`, binaries `tadpoled` from `main.rs` and `tadpole-stub` from `stub.rs`):

| File or folder | Role |
|---|---|
| `main.rs` | argument parsing, start-up order, `prepare` (bind then open registry), `run` |
| `server.rs`, `server/` | JSON-RPC server: `Server`, `events.rs` (`Hub`), `dispatch.rs` (`HANDLERS`), `connection.rs`, `socket.rs` (`bind`, `ensure_private_dir`), `settings.rs`; `repos.rs` and `repos/` (repository, worktree, diagnostics handlers, attention), `removal.rs` and `removal/` (removal, cleanup, force handlers and the looks), `live.rs` (reconcile loop, spool watcher, hints) |
| `registry/` | `Registry` (SQLite): `mod.rs`, `schema.rs` (migrations), `facts.rs` (rebuild input) |
| `reconcile.rs` | `Reconciler`: keep Git-derived columns true |
| `coverage.rs` | coverage classification, `LauncherBook`, delegation `Ledger` |
| `spool.rs` | reader of the shim's per-repository spool |
| `enroll.rs`, `marker.rs`, `leave.rs` | enroll, pause, resume; the `enabled`/`paused` marker; release (`repos.remove`) |
| `recovery.rs`, `migrate.rs`, `install_epoch.rs` | restart recovery; R1 state migration; the install date |
| `space_report.rs`, `space_policy.rs`, `deps_report.rs` | space numbers, low-space policy, Tier B accounting |
| `remove.rs`, `cleanup.rs`, `force.rs`, `collect.rs` | removal engines, bulk cleanup, force removal, collection of vanished worktrees |
| `removal_journal.rs` | the removal journal: `Entry` writes an `Intent` to `<common>/tadpole/removals.log` (and the `removals.paths` side record) before a destructive Git call and closes it from Git's listing and the disk (piece 08) |

## Technology and patterns

- **Plain threads and blocking I/O.** No async runtime. `serve` accepts on a `UnixListener` and gives each connection two threads: a reader loop and a writer that drains the connection's bounded queue. Read-only calls run on short-lived threads (see below).
- **One registry connection behind a `Mutex`.** `Server.registry: Arc<Mutex<Registry>>`; a poisoned lock is recovered (`lock()` uses `PoisonError::into_inner`). The rule: **do not hold the registry lock while running Git or scanning disk.** Reconcile reads rows under the lock, observes without it, and commits under the lock again, skipping the plan if rows changed in between (`RepoOutcome::raced`). Not all code keeps the rule yet. `repos.enroll` and `repos.resume` run Git under the lock, and so does the collection after a pass, once for each worktree the pass dropped (`collect_removed` in `live.rs`). Some calls also read a few files, or ask whether a volume is there, under it.
- **Single writer.** Only the daemon writes `registry.db`. The CLI and the app are clients. The shim never touches the registry.
- **SQLite in WAL mode with full durability** (`schema::configure`: busy timeout 5 s, `journal_mode=WAL`, `synchronous=FULL`, `fullfsync`, `checkpoint_fullfsync`, `foreign_keys=ON`). `FULL` because a journal row announcing intent must not be lost if the step already ran.
- **Typed errors on the wire.** `ErrorKind` has 18 variants with fixed JSON-RPC codes, compared by a test with `x-errors` in `api/schema.json`.
- **Hints, not truth.** Events from the spool or from RPC calls only choose what to look at sooner. Git and the disk decide what is true.
- **Stale-while-revalidate for slow reads.** The app asks for lists, the daemon answers from the last known data at once and refreshes in the background (piece 07).
- **Dependency injection for tests.** `with_free_space`, `with_space`, `with_enroller`, `with_removal_env`, `with_queue` let tests fake free space, scans, Git and idle answers without touching the machine.

## Process model and threads

```mermaid
flowchart TB
  subgraph tadpoled["tadpoled process"]
    accept["accept loop<br/>main thread"]
    subgraph perconn["Per connection"]
      rd["reader thread<br/>one request line at a time"]
      wr["writer thread<br/>drains bounded queue 256"]
      rr["tadpole-read threads<br/>up to 8 side-by-side reads"]
    end
    rec["reconcile thread<br/>timer 30 s plus hints"]
    spool["spool watcher thread<br/>every 1 s"]
    looks["look workers<br/>one per repository, on demand"]
    scan["space scan thread<br/>one at a time in the daemon"]
    reg[("Registry<br/>Mutex of one SQLite connection")]
    hub["Hub<br/>subscriptions and events"]
  end
  accept --> rd
  rd --> rr
  rd --> wr
  rr --> wr
  rd -- "locks briefly" --> reg
  rec -- "locks briefly" --> reg
  rec -- "announces changes" --> hub
  spool -- "hints" --> rec
  looks -- "announces" --> hub
  scan -- "announces space" --> hub
  hub --> wr
```

- **Requests of one connection** are read in order. Six read-only methods (`repos.list`, `worktrees.list`, `worktrees.inspect`, `cleanup.candidates`, `settings.get`, `diagnostics.status`) are answered on their own thread, at most 8 at once per connection (`CONCURRENT_READS`, `MAX_CONCURRENT_READS`); a ninth runs in line. Replies carry the request id and may come in any order. Every other method is answered in the order asked. [added by the speed work; see piece 06]
- **Locks** (all in-process unless named): the registry mutex; the attention list's mutex, taken before the registry; the `Hub` mutex (subscriptions, sequence numbers); the look queues (`Looks`, one `LookQueue` per repository so one slow repository never holds up another); the space reporter allows one scan at a time in the whole daemon; the **per-repository `flock`** on `<common>/tadpole/lock` belongs to the clone engine in the shim and is not taken by the daemon's own loops.
- **The socket** is bound first. `server::bind` creates a missing directory private (`0700`) and refuses an existing one that is not owned by the user or that others can write to; others may be able to read it. It refuses to replace a live daemon's socket (`AddrInUse`) or any non-socket file (`AlreadyExists`), removes a stale socket whose connect is refused, and sets mode `0600`. A daemon started while another listens therefore stops before it touches the database. Two that start at the same moment over a stale socket are not kept apart: the check and the replacement are separate steps.

## Registry (SQLite)

`registry/schema.rs`: `PRAGMA user_version` holds the schema version (`LATEST` = 2). Each `Migration` has `up` and `down`; every step runs in its own `IMMEDIATE` transaction together with the version bump, re-reading the version inside so two openers cannot both run a step. A database from a newer build is refused with `RegistryError::SchemaTooNew`.

```mermaid
erDiagram
  repository ||--o{ worktree : has
  repository ||--o{ pending_adoption : has
  repository ||--o{ repo_setting : overrides
  repository {
    text repo_id PK
    blob common_dir UK
    blob primary_path
    text display_name
    integer volume_id
    text backend
    text management "enabled or paused"
    text availability "available moved volume_offline unknown"
    integer enrolled_at "v2, null means unknown"
  }
  worktree {
    text worktree_id PK
    text repo_id FK
    blob path
    text admin_id "unique with repo_id"
    text head_kind "branch or detached"
    text head_ref
    text head_commit
    text backend
    text coverage "managed pending missed unmanaged unknown"
    text coverage_reason "set exactly when pending"
    text presence "present missing volume_offline unknown"
    integer last_activity
  }
  pending_adoption {
    text repo_id FK
    blob path
    text reason
    text op_id
  }
  repo_setting {
    text repo_id FK
    text key
    text value
  }
  app_setting {
    text key PK
    text value
  }
  journal {
    integer seq PK
    text op_id
    text step
    text state "intent done undone"
  }
  counter {
    text name PK
    integer value
  }
```

- **v1** (initial): `repository`, `worktree`, `pending_adoption`, `journal`, `app_setting`, `repo_setting`, `counter`. All tables except `journal` are `STRICT`; `CHECK` constraints (for example `coverage = 'pending'` exactly when `coverage_reason` is set) guard the values. Paths are `BLOB`: the exact bytes Git shows, no normalization, so two Unicode forms of one name are two keys.
- **v2** (2026-12-08): `ALTER TABLE repository ADD COLUMN enrolled_at INTEGER`, for the install-date rule.
- **What is Git-derived and what is not.** Repository identity, worktree path, admin id, HEAD, presence are mirrors that `Registry::apply_facts` recreates from Git plus the disk. Management, backend, coverage, last activity, pending adoptions, settings, counters and the journal are registry-owned. After a rebuild they return to conservative defaults: repositories `Paused`, coverage `Unknown`.
- **Ids.** `derive_repo_id(common_dir)` and `derive_worktree_id(repo, admin_id)`; the wire shows them with the prefixes `repo_` and `wt_` (`id_with_prefix` validates).
- **The `journal` table is a mirror**, never the authority (piece 04). Its `CHECK` length limits (`op_id` ≤ 128, `step` ≤ 64) make it impossible to park file contents there by accident. **[inferred]** from `recovery.rs`: mirroring operation ids into it "is not done"; the table exists and `Registry` implements `JournalReader`, but the shim's operations are not copied in today.
- **The removal journal is a separate file, not this table.** Before a destructive Git call, `remove.rs` and `force.rs` write an `Intent` line (`remove` or `force-remove`) to `<common>/tadpole/removals.log` through `removal_journal::Entry`; the `<common>` directory and the log are flushed first, and if either fails nothing is removed. Git's own worktree listing and the disk close the line `Done` or `Undone`; a partial delete or an unreadable answer leaves the `Intent` open for `tadpole doctor`. The worktree path goes in a best-effort side record, `removals.paths`, written before the `Intent`. It is separate from `journal.log`, so creation recovery never mistakes a removal for a half-built worktree (issues #373, #528, #531 F8; piece 08).
- **Settings** are `app_setting` (key, JSON value) with per-repository overrides in `repo_setting`; `Registry::resolve_setting` gives the app value and the override. The install date is stored as `internal.installed_at`.
- **Nothing deletes data on disk, and no method prunes a worktree because a path is missing.**

## State directory

`~/Library/Application Support/Tadpole/` (`main.rs::default_dir`; the app and the CLI find the same folder, piece 09 and 10):

| File | Written by | What |
|---|---|---|
| `tadpole.sock` | daemon | the socket, mode `0600` |
| `registry.db`, `registry.db-wal`, `registry.db-shm` | daemon | the registry |
| `installed_at` | daemon | sidecar copy of the install date; restores it if the registry is rebuilt |
| `epochs.json` | daemon | read-only copy of install date and per-repository enrolled dates for the CLI (the wire has no field for them) |
| `tadpoled.log`, `tadpoled.pid` | CLI (`service start`) | log and pid of a daemon started by the CLI |
| `tray.lock` | the app | single-instance lock |

Command-line flags: `--socket`, `--db`, `--reconcile-secs`, `--spool-ms` (the last two exist so tests can go fast).

## Install epoch

Worktrees plain Git made before Tadpole existed on this Mac are not Tadpole's to manage, so they must not show as `missed` coverage or inflate the attention count. `install_epoch.rs`: the install date is recorded once at the first start ever and never changes (`ensure` is idempotent); if neither registry nor sidecar has a date but the registry file already existed, the date is the file's birth time capped at now; a worktree's creation time is the birth time of its admin directory `<common>/worktrees/<name>/`, falling back to the mtime of its `gitdir` file; a repository's cutoff is `max(install date, enrolled_at)`; **unknown on either side is never legacy**. A legacy worktree that is not managed or pending is classified `Unmanaged` (piece 07). [inferred, clock caveat in the module]: a clock that was far too late at first start can hide worktrees made just after the real install.

## Start-up, with migration and recovery

```mermaid
sequenceDiagram
  autonumber
  participant L as launchd or CLI
  participant D as tadpoled main
  participant FS as State dir and repos
  participant R as Registry SQLite
  participant B as CloneBackend
  participant S as Server and live loops
  L->>D: start tadpoled
  D->>D: parse flags, default dir under Application Support
  D->>FS: bind socket (0700 dir, stale socket replaced, 0600)
  D->>R: open, WAL pragmas, migrate_up to schema 2
  D->>R: install_epoch ensure (record install date once)
  D->>FS: migrate_registered: rename old-name state dir in each repo (R1)
  D->>B: recovery at_startup: recover_repo for each enabled repo
  B->>FS: settle unfinished creations from journal and disk
  D->>S: Server new, export epochs.json
  D->>FS: sync_markers: write enabled or paused for every repo
  D->>S: start_live: reconcile thread, hint every repo, spool watcher
  D->>S: prewarm_looks: queue first look of every worktree
  D->>S: serve: accept loop
```

Notes on the order, from `main.rs`: the socket is bound **before** the database is touched; per-repository state migration happens before recovery, so recovery reads the new names; recovery runs before the server accepts a request; markers are synced before the live loops start, so a rebuilt registry (repositories `Paused`) turns the shim off for them. A failure to write a marker is logged and counted, not fatal; a marker for a repository whose `.git` directory is gone is skipped silently.

## Inputs, outputs and neighbours

| Neighbour | Direction | What |
|---|---|---|
| Shim | shim → disk → daemon | spool lines (`<common>/tadpole/spool/`), `journal.log` and `ops/` as read by recovery |
| Daemon → shim | disk | `enabled` / `paused` marker (`marker.rs`: atomic write, never follows a symlinked `tadpole` directory) |
| Daemon → disk | disk | removal journal (`<common>/tadpole/removals.log` and `removals.paths`) written before a removal; `tadpole doctor` reads it (piece 08) |
| App and CLI | JSON-RPC over `tadpole.sock` | piece 06 |
| `tadpole-core` | in-process | Git wrappers, `CloneBackend::recover_repo`, classification, space inventory |
| Real Git | subprocess | read-only for observation; `git worktree remove` for removal only |
| launchd | starts and keeps the agent | piece 09 |

## Key types

`Server`, `Hub`, `Subscription`, `Conn`, `Reply`, `RpcError`, `ErrorKind`, `Registry`, `RegistryError`, `RepoRecord`, `WorktreeRecord`, `Management`, `Availability`, `Presence`, `GitView`, `ApplyReport`, `Reconciler`, `PassReport`, `Hint`, `Enroller`, `EnrollOutcome`, `Recovery`, `Summary`, `SpaceReporter`, `RemovalState`, `Remover`, `Cleaner`, `ForceRemover`, `Collector`, `Adopter`, `LauncherBook`, `Ledger`.

## Failure and recovery behaviour

- **Crash or kill:** nothing in memory matters. The next start re-reads Git and the disk (reconcile), settles creations (recovery), rewrites markers from the registry, and rebuilds caches lazily. Dry-run reviews kept for removal are in memory only and are lost: the user previews again (piece 08). A removal stopped part-way leaves its `Intent` open in `<common>/tadpole/removals.log`; start-up recovery does not touch removals, and `tadpole doctor` reports each open one (piece 08, #528).
- **Registry unavailable:** the methods that need it answer `registry_unavailable`; `diagnostics.status` says `registry.state`.
- **Reconcile failing repeatedly:** three failed passes in a row raise a `daemon_trouble` attention item (`Attention::in_trouble`); a later success clears it.
- **Slow client:** each connection has a bounded outbound queue (256). When full, events are dropped (their `seq` is consumed, so the client sees a gap) and the next delivery is preceded by `events.resync`.
- **Oversized request:** over 1 MiB is `invalid_request` and the connection is closed; invalid UTF-8 is `parse_error`.
- **Second daemon:** fails at bind with "another daemon is already listening" before opening the database.
- **Old-name state present next to new in a repository:** the daemon moves nothing (`migrate::RepoMove::NeedsAttention`), logs one line, raises a `daemon_trouble` attention item for that repository and starts as usual; the repository uses plain Git until someone sorts it out (piece 12).

## Not built yet

- The create path never asks the daemon for admission; the uncalled admission engine was archived by tag (`archive/low-space-admission-2026-12-17`) and deleted; see piece 01.
- `Enroller::confirm_move` and `allows_new_work` are not exposed over RPC (both are `#[cfg(test)]` until they are): a moved repository is flagged and surfaced as an attention item, but the owner cannot confirm the move from the app.
- Adoption of existing worktrees. The report-only scan (`adopt.rs`) was retired on 2026-12-17 (archive tag `archive/adoption-report-2026-12-17`); piece 07.
- Mirroring operation ids into the SQLite journal (see above).
- **Stale-comment findings, superseded.** The 2026-12-09 note here listed two comments that did not match the code: `main.rs` on `leave` and `registry`, and `recovery.rs` on the startup call. Both were fixed in #417, and #595 removed the remaining stale comment notes; `repos.remove` calls `leave::leave`, the registry is the server's store, and `main.rs` calls `recovery::at_startup`. [superseded]

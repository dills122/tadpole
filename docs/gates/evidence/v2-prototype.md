# V.2 durability prototype · restart-stable handles and an in-process kill and restart test

2026-12-06 · Track V, bounded prototype approved by the owner's decision rule of 2026-12-06 (all three V.1 targets met in both modes, zero correctness failures, complete telemetry) · code [`vfs/src/identity.rs`](../../../vfs/src/identity.rs), [`vfs/src/lib.rs`](../../../vfs/src/lib.rs), [`vfs/src/bin/tpvfs.rs`](../../../vfs/src/bin/tpvfs.rs) · tests [`vfs/tests/restart.rs`](../../../vfs/tests/restart.rs), [`sigkill.rs`](../../../vfs/tests/sigkill.rs), [`scale.rs`](../../../vfs/tests/scale.rs) · raw data [`docs/gates/data/v2-prototype/`](../data/v2-prototype/)

Labels follow the [charter](../../swarm-charter.md) section 7: [measured] is a committed run, [modeled] is arithmetic on stated inputs, [inferred] is reading code or reasoning, [unverified] was not run. **This is not a promotion, not a write path and not a Gate 2 input.** The V.1 targets result quoted in the brief (status 1.02× S and 1.18× C, scan 1.09× and 1.13×, build 1.08× and 1.01×, zero failures, server peak RSS about 21 MB, revision 15f13ad) is [worker-reported] from the brief; its raw data is in a different worktree and is not re-run here.

## What this says

1. **A restart-stable handle scheme is small and cheap on the server side.** About 680 lines in `identity.rs` (including its unit tests) plus a rewrite of the node table in `lib.rs`. Handles and logical file ids survive an abrupt kill and a restart on the same state directory, resolve cold with no warm state, and never returned another file's bytes in any test (6 restart tests, 1 `SIGKILL` test of the real `tpvfs` binary, 2 unit tests, all pass; 5 repeated runs, 0 failures; [raw logs](../data/v2-prototype/)).
2. **Recovery is bounded and short at the sizes tried.** Restart to first successful read with an old handle, in process: 0.9 to 6.1 ms over 5 runs (25 handles). Spawn of the real server after `SIGKILL` to first read: 7.0 to 22.6 ms over 5 runs. Journal replay of 43,674 ids: 20 to 36 ms; cold resolution 2.4 to 3.3 µs per handle (3 runs each) ([measured], host load average 23 to 31 throughout, so these are upper-noise figures). A first scale run that was not saved showed 26 µs per handle at 4,324 files (a cold page cache); that figure is [worker-reported] and is not in the data directory.
3. **No visible hot-path cost.** The HMAC check on every handle is 262 to 336 ns per issue plus verify [measured]. The V.1 in-process bench, base against this branch, 3 alternating runs each, is within run-to-run noise on all four networked workloads (table below). The one measured cost is the first walk of a new export: the journal write per new id makes a 43,240-file first walk 0.54 to 0.63 s against 0.13 to 0.17 s with ids in memory only (about 10 µs per new id); at 4,324 files it is 0.029 to 0.033 s against 0.018 to 0.022 s [measured].
4. **This covers the easy half of gate test 3.** It proves the server can come back with the same identities. It does not show what the macOS NFS client does when the server dies and returns under a **hard mount**, it has no writes to lose, and it does not test power loss. Those are the first two items in the blocker list. The owner's decision about the write path should wait for the first one (section "Is the V.2 write path worth starting?").

## The scheme

**Handle** (27 bytes, under the NFSv3 limit of 64): `version(1) || view-id(2) || logical-id(8) || tag(16)`. `tag` is the first 16 bytes of HMAC-SHA256 over `version || view-id || logical-id || stamp`, keyed by a 32-byte per-export key. `stamp` is the file's identity as recorded in the id table: inode, size, mtime, ctime (seconds and nanoseconds) and file type for a file; **inode and type only for a directory**, because a directory's size and times change when entries come or go and its listing is read live. The synthetic export root has a fixed stamp; the synthetic `.git` file's stamp is a hash of its content.

**Logical id** (the `fileid` the client sees, so Git's index inode field is stable): allocated once per (view-id, source inode) from a counter that starts at 0x100000 and continues after the highest id in the journal. Ids below that are reserved (1 is the export root, 0x10000 plus the view-id is a view's synthetic `.git`). A hard link shares its first path's id (as in V.1).

**View id** (persistent, 16 bits): a view keeps its id while its name and canonical source path are unchanged. A new or changed view gets the next id, so handles of a removed or re-pointed view are dead, not aliased.

**Where it lives.** One private state directory per export (`--state-dir`, mode 0700, owned by the server user, refused if it is not, and refused if it is inside any view's source or is a view's git dir). Files in it: `key` (32 random bytes, mode 0600, created once), `journal` (append-only log of view rows and id rows, each framed `length || body || sha256(body)[..4]`, mode 0600, exclusive `flock` held for the life of the process, so two servers cannot share it and the lock dies with the process, including on `SIGKILL`), and, for `tpvfs`, `export-name`. The journal starts with a header holding the key's fingerprint.

**Order of operations.** An id's journal row is written (one `write(2)`, no buffering) **before** the id is put in the in-memory table and before any reply that carries it can be built. So after any process death, every handle a client holds has a row, or the row was never visible.

**Cold resolution of a handle.** Parse (wrong length or version: `BADHANDLE`). Look the id up in the table loaded from the journal; the tag is checked against the **table's** stamp, so a forged handle, a handle from another key, or a handle whose row now describes a different file all fail (`STALE`). On the first use of an id in this process: `lstat` the recorded relative path (components must be plain names), require the same device as the view root and an **identical stamp**, else `STALE`. Only then is a node built. A directory handle therefore resolves as long as the inode is the same directory; its listing is read from the source at that moment, so it is never an empty stand-in.

**Reads.** Every READ `fstat`s the open descriptor and compares the stamp with the node's. A file replaced, deleted, truncated or edited in place under a running server fails with `STALE` instead of returning other bytes (cost: one `fstat` per read, within noise). Deleting or replacing a file changes its old inode's ctime, so even a cached descriptor is caught.

**Pinned-source contract, now enforced.** Rejected at export open, before any state is created: a root that is a symlink, not a directory, missing, unreadable, or on a filesystem other than APFS or HFS+ (tested with `/dev`, type `devfs`); duplicate or malformed view names; a state directory or git dir inside a source. The server opens source files read-only and writes nothing to a source; the tests compare a full snapshot of the source tree (path, inode, size, mode, mtime, ctime, link count, length) before and after kill, restart and all reads. An entry on another device than its view root is hidden from listings and lookups and counted (`crossdev_hidden`), because an inode number is only unique per device.

### Failure modes and what happens

| Situation | Result | Tested |
|---|---|---|
| Server killed and restarted, source untouched | Same handles, same file ids, same bytes, same root handle from MNT, same listings | [measured] in process and on the real binary |
| Source file deleted while the server is down | Old handle `STALE`; lookup of the name `NOENT`; listing omits it | [measured] |
| Source file replaced (rename over, new inode) | Old handle `STALE`, never the new bytes; lookup returns a new id and a new handle | [measured] |
| File edited in place, mtime restored, same size | ctime differs: old handle `STALE`; same inode keeps its logical id but the old handle is retired | [measured] |
| Directory tree deleted | Handles of every directory and file in it `STALE`; the rest keep working | [measured] |
| Source changed under a running server | Next READ `STALE`, `pinned_violations` counted; unchanged files keep reading | [measured] |
| Journal's last record torn (cut by 5 bytes) | Tail is truncated and reported; at most that one handle is lost (`STALE`); a fresh lookup re-issues it | [measured] |
| Journal deleted, key present | Key is rotated, every old handle `STALE`, nothing can alias a reused id | [measured] |
| Journal from a different key | Refused at open | [measured] (unit test) |
| Forged handle: any single flipped bit, swapped ids, wrong length, another export's key, never-issued id | Refused, never accepted | [measured] |
| Journal rolled back to an older copy | Reused ids carry the new file's inode; old handles fail the tag. Cannot return wrong bytes | [inferred] from the stamp binding; not run |
| `st_dev` renumbered (reboot) | Not part of identity; counted in `recovery.dev_changed_recs`. Identity then rests on inode and the four time and size fields | [unverified] (cannot reboot here) |
| Another volume mounted inside a source tree | Entries hidden and counted | [unverified] with a real second device (needs a mount); the predicate is a plain device compare |
| Power loss or kernel panic | The journal has **no fsync**. Rows written but not on disk are lost: handles issued just before are `STALE` or, after a torn tail, re-issued. Never wrong bytes (stamp binding), but the client sees errors | [inferred]; not run |
| Another process on the same state directory | Refused (`flock`) | [measured] |
| Source file renamed inside the source tree | The new name gets the same id (same inode); a handle whose recorded path no longer resolves is `STALE` until looked up again. The ctime change from the rename usually makes the old handle `STALE` anyway | [inferred] |

**Known limits of the scheme.** A key file readable by another local user lets that user forge handles (the directory is 0700; local-user isolation is a separate blocker). There is no journal compaction: it grows about 96 bytes per id plus 96 bytes per later stamp change (4.19 MB for 43,674 ids, [measured]). The same source inode in two views has two ids and two rows (F12, unchanged). The check-then-open race on a path is not closed (F11): the stamp comparison after open catches a swap, but an in-place edit between the `fstat` and the `pread` of one read is not detected.

## Tests

All in `vfs/`, no mount, no sudo, no installs, temp directories only, no process left behind (checked with `pgrep` after the runs). `cargo test --offline` in `vfs/`: 2 unit, 6 restart, 1 `SIGKILL`, 1 ignored (`scale`), plus the V.1 tests already on main (passthrough, descriptor limit and budget, protocol, stats signal); this prototype adds about 2 s to them. They are **not** in CI or `scripts/check.sh`: main runs them through `vfs/scripts/check-vfs.sh` by hand, and the charter lists a CI workflow change as an owner decision. After the rebase onto main (`bd79448`, V.1 corrected-run fixes) `cargo test --offline` and `cargo clippy --all-targets -D warnings` in `vfs/` pass; the numbers below were measured before the rebase and were not re-run.

| Test | What it proves |
|---|---|
| `kill_and_restart_keeps_handles_ids_and_bytes` | Two views of one source, walked over the wire (MNT, READDIR, LOOKUP, GETATTR, READ) and read in full. Server runtime dropped (no shutdown code runs; the old connection dies). Restart on the same state and port. Every old handle, used **before any lookup**, returns the same file id, size, mtime and bytes (checked against the source on disk, every file's content names its own path), listings are non-empty and identical, a fresh walk yields byte-identical handles, MNT returns the same root handles, recovery under 5 s, zero `STALE`, source snapshot unchanged |
| `deleted_and_replaced_sources_fail_stale_never_with_other_bytes` | Source mutated while the server is down: delete, replace by rename, same-size edit with mtime restored, delete a tree, add a file. Old handles are `STALE`, unchanged files and directories still resolve, new lookups see the current source |
| `source_changed_under_a_running_server_is_stale_not_new_bytes` | Delete, replace and edit with the server up and descriptors cached: all `STALE` on the next read |
| `damaged_state_fails_closed` | Torn journal tail; journal removed with the key present |
| `forged_swapped_and_foreign_handles_are_refused` | Bit flips in all 27 bytes, swapped ids, wrong lengths, foreign key, never-issued id |
| `unsupported_roots_and_unsafe_state_locations_are_rejected` | Symlink, file, missing, `devfs`, state or git dir inside a source (nothing created), duplicate names, state directory mode and owner, `flock` |
| `sigkill_of_the_real_server_and_restart_keeps_handles` | The real `tpvfs` binary, killed with `SIGKILL`, restarted with the same `--state-dir`, `--port` and export name; same checks |
| `scale` (ignored) | Journal, replay and cold-resolution cost at 4,324 and 43,240 files |

**Checked that the tests can fail.** Three mutations, each run against the whole restart suite, each caught by the test named: cold stamp check disabled (deleted and replaced test fails), per-read stamp check disabled (running-server test fails), HMAC verify always true (forgery test fails). Not saved in the repo.

### Numbers

Host: Apple M1 Max, macOS 26.6.2 (25G83), rustc 1.97.1, APFS temp directories, **load average 23 to 31 during every run** (other workers' builds) [measured], [`host.txt`](../data/v2-prototype/host.txt).

| Measure | Result | Data |
|---|---|---|
| Restart to first old-handle read, in process, 25 handles | 1.6, 3.0, 0.9, 6.1, 2.0 ms (5 runs; includes opening state and binding the same port, 0 bind retries) | [`restart-results.jsonl`](../data/v2-prototype/restart-results.jsonl) |
| Spawn of `tpvfs` after `SIGKILL` to first read | 22.6, 8.3, 7.2, 7.4, 7.0 ms | same |
| Journal replay | 4,369 ids: 1.3 to 9.8 ms; 43,674 ids: 19.7 to 35.6 ms (3 runs each) | [`scale.jsonl`](../data/v2-prototype/scale.jsonl) |
| Cold resolution per handle (one `lstat`) / warm | 2.4 to 3.3 µs / 0.22 to 0.53 µs | same |
| HMAC issue plus verify | 262 to 336 ns | same |
| First walk, ids in memory / with journal | 4,324 files: 0.018 to 0.022 s / 0.029 to 0.033 s; 43,240 files: 0.130 to 0.170 s / 0.54 to 0.63 s | same |
| Journal size | 419,067 B for 4,369 ids; 4,188,068 B for 43,674 ids | same |

V.1 in-process bench (`tpv1-bench`, layer 2, NFS over loopback without a mount), base `f00b735` against this branch, three alternating runs each, µs per op wall; the base column is the build of `f00b735` ([`hotpath-bench.txt`](../data/v2-prototype/hotpath-bench.txt)):

| Workload | base | this branch |
|---|---|---|
| 1 connection, stat walk | 30.3, 25.2, 23.1 | 29.0, 24.9, 27.7 |
| 1 connection, full read | 45.5, 34.0, 35.9 | 38.4, 33.2, 37.7 |
| 10 connections, stat walk | 122.7, 109.9, 125.7 | 124.8, 116.7, 126.4 |
| 10 connections, full read | 149.9, 127.7, 135.2 | 144.1, 124.2, 156.2 |

The spread inside either column is larger than any gap between them, on a loaded host. That supports "no cost large enough to see", not "zero cost". The bench holds pre-issued handles, so every op still pays the verify.

## What blocks promotion, ranked

Sizes are one engineer's days, [inferred] unless stated; none were built here. Ranked by how likely the item is to end the NFS route, not by size.

| # | Blocker | Evidence | Size |
|---|---|---|---|
| 1 | **Hard-mount behavior of the real macOS client across server death and return** (gate test 3, the client half; supervision across client death) | Not exercised. This prototype is server-side only. The V.0 study lists hard-mount hangs if the server dies ([vfs-mounts.md](../vfs-mounts.md)); `tpvfs` exits when its parent dies (`vfs/src/bin/tpvfs.rs`, `watch`) and has no supervisor | 2 to 3 days: owner-approved loopback mount, `kill -9` during `git status` and a build, restart on the same port, record what applications see, how long, whether the mount survives, ESTALE or hang; plus a launchd-owned server |
| 2 | **Local-user isolation** (F3, owner rule Q7) | `MNT` accepts the export name, `EXPORT` publishes it, AUTH_NULL is advertised (`vfs/vendor/nfsserve/src/mount_handlers.rs` 88 to 115, 158 to 172); credentials never reach the trait. This prototype's HMAC stops forged handles, not a local user who mounts or asks for a handle | 4 to 6 days: pass caller credentials to the trait, AUTH_UNIX uid check, protected discovery. The two-account test needs a second local account, which **a person must create** (no sudo here) |
| 3 | **A real write path** (V.2 proper): copy-up, journaled mutations, WRITE and COMMIT durability, export, crash consistency | `WRITE` always answers `FILE_SYNC` (`nfs_handlers.rs` 1197) and the server answers `ROFS`; COMMIT is listed in the dispatch table but I found no handler (grep, not run); `serverid` is the start-time generation, which does change on restart. The journal here has no fsync and no compaction | 3 to 5 weeks, including fsync policy and the id table surviving copy-up (the logical id was designed for it; copy-up is not built) |
| 4 | **Retry and duplicate-request semantics** | Retransmits are silently dropped, not answered (`rpcwire.rs` 40 to 44); the tracker key includes the client's ephemeral port, in-progress entries never expire, no bound (`transaction_tracker.rs`) | 3 to 4 days: bounded per-connection reply cache; the rest needs writes to matter |
| 5 | **READDIR cookies and hard-link paging** (F7, F8) | READDIR and READDIRPLUS call `readdir_simple` from the start and use the file id as cookie (`nfs_handlers.rs` 896, 1017; `readdir_simple` from the start at 999); [inferred] that a directory larger than the reply budget (`dircount / 16` entries) cannot be listed completely and the client would loop or repeat. Hard links share an id, so resume picks the first. **I did not test a large directory**; V.1's 4,324-file fixture did not hit it | 2 to 3 days: index cookies over a per-listing snapshot, test at 10,000 entries per directory |
| 6 | **fd-relative resolution** (F11) | Opens re-resolve a path (`open_fd`, `cold_node` in `lib.rs`), following intermediate symlinks. The stamp check after open catches a swap, not an edit inside one read | 3 to 4 days: `openat` chain with `O_NOFOLLOW`, a directory descriptor cache |
| 7 | **ACCESS execute** (F5) | ACCESS masks to READ and LOOKUP on a read-only export (`nfs_handlers.rs` 519 to 527). V.1's build arm passed, so the client does not rely on it for the build; scripts and `exec` from a view are untested | 0.5 day |
| 8 | Journal hygiene: compaction, fsync policy, retired views, per-view duplication (F12), dev renumbering after reboot | Section "Known limits" and the failure-mode table above | 2 days |
| 9 | Smaller: fragment size cap (`rpcwire.rs` 94 to 103), `pathconf` case flags (`nfs_handlers.rs` 605 to 612), `EMFILE` to `JUKEBOX`, dispatch-level RPC counters | Reviews, unchanged | 1 to 2 days together |

## Is the V.2 write path worth starting?

**Not yet, and not as a write path.** My view, [inferred]:

- The part of V.2 that this prototype was meant to de-risk, identity that survives a restart, turned out cheap, so it no longer argues against Track V. It also does not argue for starting writes, because it was the part least likely to fail.
- What is most likely to end the NFS route is item 1: whether the macOS client under a hard mount survives the server dying and coming back on the same port without a remount and without applications seeing `ESTALE`. A write path built before that is answered risks being built on a transport that fails gate test 3. Item 2 is the next most likely and needs a person for the two-account test.
- Track 1 carries the MVP whatever Track V does (clone backend primary, hot re-sharing is the only thing the VFS adds). Spending Track V days on the mounted restart experiment (2 to 3 days) is a better use than spending weeks on writes.

**The single result that would change my answer:** a mounted run of 10 views, `kill -9` of the server in the middle of `git status` and of a build, restart on the same port and state directory. If the client resumes within a bounded time with correct results and no remount, start V.2 (items 3 to 5 first). If applications see `ESTALE` or hang until a remount, NFS loopback fails gate test 3 as designed and Track V should park behind FSKit. This needs the existing V.1 mount approval (loopback mounts in disposable directories) and is not done here.

## What ran and what did not

Ran: everything in the tests table on the host above; the `scale` test at 4,324 and 43,240 files, 3 runs each; the V.1 bench on base and branch, 3 runs each; `cargo test --offline`, `cargo clippy --all-targets -D warnings` and `cargo fmt` in `vfs/`.

Did not run: any mount; the macOS NFS client; any write, rename or commit workload; a restart under concurrent client load (the in-process test restarts with one idle connection); a second device inside a source; reboot; power loss; two local accounts; the V.1 targets run again; a directory larger than the READDIR reply budget. Dependencies added to `vfs/Cargo.toml`: `hmac 0.13` and `sha2 0.11`, resolved offline from the local cargo registry cache (no download); `vfs/Cargo.lock` grew by the crates they pull in.

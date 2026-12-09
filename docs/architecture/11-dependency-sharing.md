# 11 · Dependency sharing (Tier B)

**In plain words.** Cloning tracked files saves a lot, but a project's installed dependencies (`node_modules`) are not tracked, so each new worktree used to install its own copy. Tier B lets Tadpole keep one verified snapshot of a project's `node_modules` (a "seed") and give each new worktree a copy-on-write clone of it, so it needs no install. It is **off by default**, opt-in per repository, only for npm and yarn classic, and refuses at the slightest doubt. It never runs an install, never changes what `git` prints, and a failed attempt leaves the worktree exactly as plain creation left it.

## Purpose

After the shim has created a worktree and printed Git's two lines, optionally clone a previously captured, verified `node_modules` seed into it (published atomically, checked with the package manager's own read-only offline check), or capture a seed from the clone source if none exists yet. All outcomes go to a private log; the caller sees nothing.

## Where the code lives

| Path | Role |
|---|---|
| `crates/git-shim/src/deps_hook.rs` | `after_create` (the only call site is in the shim handler's `Created::Yes` arm), `DepsShare` marker, `HookRunner`, `safe_path`, `BUDGET` |
| `crates/core/src/deps/mod.rs` | module map, `Refusal` |
| `crates/core/src/deps/pm/` | package-manager detection from the lockfile, `PmRunner` trait, cleaned environment, adapters `npm` and `yarn_classic` |
| `crates/core/src/deps/key.rs` | `DepsKey`: what must be equal for a seed to be used |
| `crates/core/src/deps/scripts.rs` | install-script policy (`ScriptsPolicy`, `scan_installed`, `scan_npm_lockfile`) |
| `crates/core/src/deps/workspace.rs` | workspace shape (sorted `package.json` paths) |
| `crates/core/src/deps/seed.rs` | `Engine`: `run`, capture, materialize, `sweep`, `evict`, `Outcome`, `Reason`, `Points` (kill points) |
| `crates/core/src/deps/stage.rs` | store directories, lock, stage directories, sweep |
| `crates/core/src/deps/clone.rs` | `FsOps`: `clonefile` of a directory, `renamex_np(RENAME_EXCL)`, volume question, behind a trait |
| `crates/core/src/deps/verify.rs`, `hash.rs` | seed marker, shape and content hashes, rollback |
| `crates/core/src/deps/events.rs` | refusal reasons and the append-only `events` log |
| `crates/core/src/deps/status.rs` | strictly read-only view of one repository's seed store |
| `crates/daemon/src/deps_report.rs` | space-scan plan for seeds and outcome counts (read only) |
| `crates/cli/src/deps.rs` | `tadpole deps status` |
| Design | [tier-b-dependency-sharing](../design/tier-b-dependency-sharing.md) (sections 4 to 6), [t2c change request](../change-requests/t2c-deps-share-setting.md) (draft), [node-pnpm-engine](../design/node-pnpm-engine.md) (parked) |

## Technology and patterns

- **`clonefile(2)` of a whole directory** (copy-on-write, same volume only) and **`renamex_np(RENAME_EXCL)`** to publish: atomic, and fails if the name exists, so a writer that created `node_modules` first is never overwritten.
- **Read-only evidence, never an install.** The only processes the engine starts are `node --version`, `<pm> --version` and one read-only check (`npm ls --all --offline`; `yarn check --integrity`), through a runner with a cleaned environment (`env_clear`, throwaway `HOME` and cache, offline, no token). `PATH` has every relative entry and every entry inside the repository removed, so a repository's `node_modules/.bin` can never become the `node` the hook runs ("nothing from the repository may execute").
- **A content-keyed seed.** `DepsKey` is computed from the **new worktree's own files** and must equal the seed's key: lockfile SHA-256, package manager and exact version, node version, platform and architecture, install-script policy, workspace shape, SHA-256 prefixes of `.npmrc`, `.yarnrc`, `.nvmrc`, `.node-version`. Its hash domain string keeps the pre-rename name on purpose (changing it would orphan every seed): that is one of the `legacy-name` tagged lines, pinned by a test (piece 12).
- **A seed is complete only when `marker.json` exists**, written last by atomic rename after the tree and its hashes. A kill at any point leaves a directory without a marker, which is not a seed and is swept later. A marker carries shape hash (names, sizes, kinds) and content hash (every byte, Merkle).
- **Differential verification.** The package manager's own offline check on the clone must give the same verdict that was recorded on the source at capture (the check can complain on a clean install). Completeness comes from read-only evidence, never from the check alone.
- **Scripts policy.** A tree where any package declares `install`, `preinstall` or `postinstall`, or ships `binding.gyp`, is **not seedable**, except `fsevents` and `esbuild` under `ScriptsPolicy::AllowFseventsEsbuild`. Tadpole never runs these scripts.
- **Fault-injection seams.** `FsOps` (full disk, a writer that wins a race, another volume), `IdleCheck`, `IgnoreCheck` and `Points` (an in-process "kill" at every step; a killed run does not clean up, as a dead process would not).
- **The hook cannot change what Git showed.** It prints nothing, returns `()`, catches panics with the message silenced, has a 30 s time budget (`BUDGET`, [PROPOSED] in the design, not set from a measurement) and a cancel flag shared with the shim's signal handling.

## On-disk layout

```text
<common>/tadpole/deps-share            opt-in marker: exactly "auto" (one trailing newline allowed)
<common>/tadpole/deps/
  seeds/<key>/{tree/, marker.json}     a seed; complete only when marker.json exists
  seeds/<key>.partial/                 a capture in progress or killed
  seeds/<key>.used                     empty file; its mtime is the last use
  stage/<op>/                          one operation's clones, scratch, removals; always removed
  lock                                 flock: exclusive for capture, sweep, eviction; shared while cloning out
  events                               append-only JSON lines: codes, counts, bytes, ms; no paths
```

Nothing is ever inside a worktree except the published `node_modules` directories themselves.

## Flow

1. The shim has created the worktree (`Created::Yes`) and printed Git's lines and run `post-checkout`. `after_create` reads `<common>/tadpole/deps-share`: only the exact content `auto` turns it on; anything else is `Off` (default). The repository must already be enabled (the hook is reached only on that path).
2. Build the clean `PATH`; list the repository's worktrees; the **clone source** is the first listed worktree that is not the new one (the main checkout in the usual layout).
3. `Engine::run(new_worktree, source)`: detect the package manager from the lockfile (refuse on two lockfiles, pnpm, bun, yarn berry, unknown); get node and package-manager versions; compute the key from the new worktree.
4. **Materialize** if `seeds/<key>/marker.json` exists: check the marker parses, the key matches, the shape hash equals a fresh shape of the seed's tree; every target path in the new worktree must be absent and Git-ignored (`git check-ignore`); `clonefile` each seed directory into `stage/<op>/`; check the cancel flag between directories; publish each with `RENAME_EXCL` (if a writer won the race for one, the directories already published stay, each complete and valid, the rest are discarded); run the offline check and compare the verdict; on a mismatch, roll back only the directories this run published and whose device, inode and ctime still match what was recorded (never delete what a writer touched).
5. **Capture** if no seed exists and the source has installed `node_modules` whose own key equals the new key: every target ignored, real, and a finished install (the package manager's end-of-install artefact exists, no unknown top-level dot entry); the idle detector says `Yes` with a settle of at least 5 s under `IgnoreUnreadableOtherUidOrSystem` (the design named `IgnoreUnreadableOtherUid`; FIX-3 widened it to also ignore refused system agents, because on a real Mac the narrower policy never answers `Yes`; the hashes are the later safety net); no absolute or escaping symlink, no outside hard link; scripts policy holds; shape hash identical before and after the clone (else a writer was active, discard). Clone into `seeds/<key>.partial/tree/`, hash, write marker, rename into place.
6. Append one event line (outcome code, counts, bytes, milliseconds). Return. The shim's exit status, stdout and stderr are unchanged.

```mermaid
flowchart TD
  start(["worktree created, Git lines printed"]) --> on{"deps-share is exactly auto?"}
  on -- "no" --> done0(["nothing, default"])
  on -- "yes" --> pm{"supported package manager,<br/>one lockfile, versions known?"}
  pm -- "no" --> refuse["log refusal reason, do nothing"]
  pm -- "yes" --> seed{"seed with this key<br/>and valid marker?"}
  seed -- "yes" --> targets{"targets absent<br/>and ignored?"}
  targets -- "no" --> refuse
  targets -- "yes" --> mat["clone to stage,<br/>publish with RENAME_EXCL"]
  mat --> check{"offline check verdict<br/>equals recorded?"}
  check -- "yes" --> ok(["materialized, logged"])
  check -- "no" --> rb["roll back only untouched<br/>published directories"]
  seed -- "no" --> cap{"source has installed tree<br/>with the same key, idle,<br/>no scripts, stable shape?"}
  cap -- "no" --> refuse
  cap -- "yes" --> capture["clone to partial,<br/>hash, marker last"]
  capture --> seeded(["seeded, logged"])
```

## Accounting

`deps_report::plan` hands the space scan the seeds directory as one more owner and an extra file budget (capped at `DEP_FILES_CAP`) so a cloned `node_modules` reads as shared instead of as held by something outside the scan. `status::status` (read-only: takes no lock, follows no symlink, writes nothing, reads the log tail only) feeds `tadpole deps status` (count, size, age, outcomes, the command that removes seeds). Byte figures in a marker are logical sizes; physical sharing comes from the daemon's extent measurement.

## Supported matrix

| Package manager | State |
|---|---|
| npm (lockfile v2 and v3) | in, opt-in |
| yarn classic | in, opt-in, conditional on the read-only `yarn check --integrity` |
| pnpm | out (already shares through its own store on one volume; a seed clone keeps stale `.bin` shims) |
| bun, yarn berry | out |
| trees with install scripts | out until measured |
| build output, other repositories | out |

## Failure behaviour

Every "do nothing" after opt-in is a typed code in the `events` log (`Reason::code()` in `deps/events.rs` and `Refusal::code()` in `deps/mod.rs`). Real examples: `no_pm`, `two_lockfiles`, `pm_unsupported`, `pm_missing_on_path`, `pm_version_unknown`, `node_unknown`, `workspace_unmappable`, `scripts_needed`, `no_seed`, `key_differs`, `no_node_modules`, `target_not_ignored`, `target_exists`, `end_artefact_missing`, `unknown_dot_entry`, `source_busy`, `source_changed_during_capture`, `unsafe_symlink`, `seed_incomplete`, `seed_shape_differs`, `seed_content_differs`, `volume_unsupported`, `cancelled`, `budget_exceeded`, `pm_check_failed`, `pm_check_modified_tree`, `disk_full`, `lock_busy`, `io_error`. The design's section 4.6 list is a proposal and differs: names such as `off`, `node_differs` and `lockfile_drift` do not exist in the code. A repository that has not opted in gets **no** log line at all: `after_create` returns before anything else when the marker is not exactly `auto`. A kill leaves `.partial` or stage directories that `Engine::sweep` removes (stale stage: owner process gone and older than an hour). A full disk, a writer that wins, a signal or the time budget stop the run at the next step. The log holds codes, counts and times and no path or repository text (a test pins that).

## Not built yet

- **No production caller of `Engine::sweep` and `Engine::evict`** (the only `Engine` user outside tests is the shim hook, which calls `run`). Stale partial seeds are removed only by a later capture or a sweep nobody triggers, and seeds are never evicted by the 14-day or at-most-2-seeds rules in the design. [verified by grep] The seed store can grow until a person removes it with the command `deps status` prints.
- **The on/off setting.** Turning Tier B on is a hand-created marker file; the app and daemon have no switch. The draft [T2c change request](../change-requests/t2c-deps-share-setting.md) (per-repository `deps_share` setting, a `deps` array in `diagnostics.status`) is not approved, and the wire has no field for seed counts.
- Seed capture by running an install (never; "Tadpole never runs an install").
- Sharing between repositories, pnpm, bun, yarn berry, Windows or Linux.
- Measured effect on the Gate 1 line 4: modeled in the design, [measured] only for the spike (npm 93.5 to 98.0% on seven repositories that passed the script policy, [gate 1c](../gates/gate-1c.md)).

# 12 · Install, migration and state layout

**In plain words.** Tadpole puts a few things on your Mac and nowhere else: a folder of programs in your home directory, a settings-and-database folder in Application Support, a small folder inside each repository you enroll, and (only if you ask) two launchd login agents. There is no installer yet: you build, copy and switch things on yourself, one command at a time, and each command says what it changed. When the product was renamed to Tadpole, the old-named folders were moved to the new names exactly once, by the daemon, and anything unclear meant "do nothing and use plain Git". This piece lists every place, and how to go back.

## Purpose

Say precisely what is on disk, who writes it, who may delete it, how the rename migration moved old state, and how to roll back. Everything outside these paths is untouched by Tadpole. Worktrees are always ordinary directories and are never moved or deleted by install, migration or rollback.

## Where the code lives

- Install and uninstall of pieces: `crates/cli/src/shim.rs`, `service.rs`, `launchd.rs`, `app_login.rs`; app bundle: `scripts/make-app-bundle.sh`; throwaway alpha setup: `scripts/alpha-up.sh`, `scripts/alpha-smoke.sh`.
- Migration: `crates/daemon/src/migrate.rs` (`migrate_repo`, `migrate_user_dir`, `migrate_if_default`, `migrate_registered`), the shim's refusal in `crates/git-shim/src/handler.rs` (`LEGACY_STATE_DIR`), `crates/core/src/clone/backend/admin.rs` and `recovery.rs` (reading both marker names and both temp names), `crates/cli/src/commands.rs` (`unmoved_service_dir_check`), `crates/cli/src/launchd.rs` (both owner marks).
- Specification and the owner's live cut-over record: [R1 change request](../change-requests/r1-rename-to-tadpole.md) sections 3, 7 and 8.

## What an install is today

There is no signed installer, no package and no script that does it all. By design the steps are explicit and separate:

1. **Build.** `cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim`. The shim is built under the name `git`.
2. **Programs.** Copy `tadpole` and `tadpoled` to `~/.tadpole/bin/`. The owner's own install does this by hand (R1 section 8, step 3, with a rollback copy kept).
3. **Shim.** `tadpole shim install --dir ~/.tadpole/shimbin --shim target/release/git` copies the shim as `git`, writes `git-shim.conf` with the pinned real Git, prints the `export PATH=...` line. It does not edit shell files. `--shim` is needed here because without it the CLI looks for `git` beside the running `tadpole` binary (`shim.rs::shim_source`), and step 2 copied only `tadpole` and `tadpoled` into `~/.tadpole/bin/`; the R1 cut-over passes `--shim` the same way.
4. **Service.** `tadpole service start` (a plain child process) or `tadpole service install` (a launchd agent that starts at login and restarts after a crash).
5. **App.** `scripts/make-app-bundle.sh` builds `~/.tadpole/Tadpole.app` (SwiftPM release build wrapped in a bundle: `Info.plist` with `LSUIElement` true, the icon, the resource bundle with the in-app images; **ad hoc** signed). `tadpole app install-login` opens it at login.
6. **Enroll.** `tadpole enroll` in a repository (or the app).

**This is not a release.** The ad hoc signed bundle runs on the Mac that built it. Developer ID signing and notarization are the owner's step (item 6.1b; on 2026-12-08 the owner chose to sign with the existing individual Apple Developer membership, [brief](../brief.md) item 10 of that day's decisions). `scripts/alpha-up.sh` does steps 1, 3 and 4 into a throwaway `/tmp` directory with a temporary socket for trying it out, and `--down` removes it.

## Everything on disk

```text
~/.tadpole/                                  programs and the app (owner-visible, deletable)
  bin/tadpole  bin/tadpoled                  built binaries copied here by hand
  shimbin/git  shimbin/git-shim.conf         the shim and its pin (real_git = /absolute/path)
  Tadpole.app                                ad hoc signed bundle (make-app-bundle.sh)
  rollback-r1/                               the owner's cut-over safety copy; not on any PATH

~/Library/Application Support/Tadpole/       per-user service state (mode 0700)
  tadpole.sock                               JSON-RPC socket, mode 0600
  registry.db  registry.db-wal  -shm         SQLite registry (schema version 2)
  installed_at                               sidecar of the install date (one line)
  epochs.json                                read-only dates copy for the CLI
  tadpoled.log  tadpoled.pid                 written by `tadpole service start`
  tray.lock                                  the app's single-instance lock

~/Library/Logs/Tadpole/                      launchd agent stdout and stderr

~/Library/LaunchAgents/                      only if you opted in
  io.github.dills122.tadpole.service.plist   keeps tadpoled running (RunAtLoad, KeepAlive on failure)
  io.github.dills122.tadpole.app.plist       opens Tadpole.app at login (RunAtLoad only)

<repo>/.git/                                 the Git common directory, "<common>"
  tadpole/                                   per-repository state (created by enroll)
    enabled                                  "enabled" or "paused"; the daemon writes, the shim reads
    lock                                     flock for registration (taken by the clone engine)
    journal.log                              append-only creation journal (authority for recovery)
    ops/<op id>                              one record per unfinished operation
    failures/<op id>                         why an operation stopped, in words (diagnostic)
    swap/<op>/<i>  conflicts/<op>/<i>-name   re-share originals and kept copies (re-share is dormant)
    spool/events.jsonl  events.old.jsonl     shim notes for the daemon (rotated at 256 KiB)
    deps-share                               Tier B opt-in marker, the word "auto"
    deps/{seeds,stage,lock,events}           Tier B store (piece 11)
  worktrees/<name>/tadpole-managed           "this worktree was made by Tadpole" (backend=clone, op=<id>)
  worktrees/<name>/index.tadpole-<op>        private index while a creation runs (removed after)

<parent of a new worktree>/.tadpole-stage-<op>   staging for one creation (removed after)
.tadpole-probe-*  .tadpole-ref-*             short-lived probe and reference files, removed at once
```

Ownership rules: the **daemon** is the only writer of `registry.db`, `installed_at`, `epochs.json` and `enabled`; the **shim and the clone engine** write the journal, op records, failures, spool, lock, `tadpole-managed` and staging; the **CLI** writes the shim directory, plists, pid and log; the **app** writes `tray.lock` and nothing else. Tadpole never writes the Git index, `.git/config`, hooks or anything in a worktree except the files a creation builds and the published `node_modules` directories of Tier B. State inside `<common>/tadpole/` is removed only by `tadpole release --purge` (which refuses while kept copies or unfinished operations exist) or by hand.

## The rename migration (R1)

The product was renamed on 2026-12-06 and the internals followed in one PR (R1). Every old-named state location below was moved by the daemon or is read in both spellings for a transition. One rule: **state moves once, atomically, by the daemon; anything unclear means plain Git.** The shim never migrates.

Old to new (each line is a name that existed before the rename):

- per-user folder `Application Support/Treepool` to `Application Support/Tadpole` <!-- legacy-name: the pre-rename folder -->
- socket `treepool.sock` to `tadpole.sock` <!-- legacy-name: the pre-rename socket file -->
- per-repository `<common>/treepool/` to `<common>/tadpole/` (one `rename(2)`, same parent, so journal, `ops/`, `swap/`, `spool/` and `deps/` move together and nothing inside is rewritten) <!-- legacy-name: the pre-rename state folder -->
- per-worktree marker `treepool-managed` to `tadpole-managed`; every reader accepts both, existing files are never rewritten, removal and recovery delete whichever exists (`LEGACY_MARKER` in `clone/backend/admin.rs`) <!-- legacy-name: the pre-rename marker file -->
- temp names with the old prefix to `.tadpole-stage-<op>`, `index.tadpole-<op>`; recovery recognises both for operations in a migrated journal <!-- legacy-name: the pre-rename temp prefixes -->
- environment variables `TADPOLE_SOCKET`, `TADPOLE_GIT_SHIM_ACTIVE`, `TADPOLE_GIT_SHIM_CONFIG`, `TADPOLE_GIT_SHIM_EXPLAIN`, `TADPOLE_LAUNCHER`: the old spellings are not honoured, **except** the shim's recursion guard variable, which the shim sets and honours in both spellings for one release so an old and a new shim on one `PATH` cannot loop (`guard.rs`)
- wire version `tadpole/0` (the old version string is refused as `unsupported_version`, on purpose)
- launchd agent comment mark: new plists carry the new mark; `read_ours` still accepts the old one so an old plist can be uninstalled
- **kept on purpose:** the dependency seed key's hash domain string, because changing it would orphan every seed; pinned by `crates/core/tests/legacy_names.rs` <!-- legacy-name: hash domain, changing it invalidates every seed -->

### Daemon start with migration (the order that matters)

See also the start-up sequence in [piece 05](05-daemon.md#start-up-with-migration-and-recovery).

1. **User directory** (`migrate_user_dir`, only when the socket and database sit directly in the default directory, `migrate_if_default`): a socket in the old directory that still accepts a connection means an old daemon is alive, so refuse and change nothing. If the new directory exists but is "empty" (none of `registry.db`, `installed_at`, `epochs.json`, `tadpole.sock`, which happens when `tadpole service start` or the app made it first), rename it aside to `Tadpole.pre-migrate`, rename the old directory to the new name, move the few files the CLI and the app made (log, pid, lock) back in, remove the aside directory if empty, delete the stale old socket file. A crash between the two renames leaves the old directory intact; the next start repeats from the second rename. Four invariants: state moves atomically; the directories are never both populated; a daemon never opens a new empty registry while a non-empty old one exists; no data is lost.
2. **Both exist** (both populated) or either is a symlink or not a directory: touch nothing; the daemon logs one line and does not start; `tadpole doctor` reads only the two folders and reports the same without the daemon (check `state`).
3. **Per repository** (`migrate_registered`, before recovery): if `<common>/tadpole` is absent and the old directory is a real directory, rename it; if both exist or either is a symlink, report the repository as needing attention (surfaced as a `daemon_trouble` attention item because the wire has no kind for it) and touch nothing.
4. **Shim** meanwhile: it reads only `<common>/tadpole/enabled`, and treats a repository with an old-named state entry of **any kind** as not enabled (plain Git), so an upgraded shim in front of an un-migrated repository passes through and never creates against half-moved state.
5. Recovery then runs on the new paths.

```mermaid
flowchart TD
  s(["tadpoled starts"]) --> alive{"old socket still<br/>accepts a connection?"}
  alive -- "yes" --> r1["refuse to start, change nothing"]
  alive -- "no" --> both{"old and new user dirs<br/>both populated?"}
  both -- "yes" --> r2["refuse, log one line,<br/>doctor explains"]
  both -- "no" --> mv["rename old to new<br/>aside-and-swap if new is empty"]
  mv --> reg["open registry in place"]
  reg --> each["for each registered repo"]
  each --> repo{"old state dir real<br/>and new absent?"}
  repo -- "yes" --> rn["rename once, atomically"]
  repo -- "both exist or symlink" --> att["report needs attention,<br/>touch nothing"]
  repo -- "nothing old" --> skip["nothing to do"]
  rn --> rec["restart recovery on new paths"]
  att --> rec
  skip --> rec
```

### Rollback

Not supported in place: after migration an old build sees no state at its old names and passes through to plain Git. Reverting means renaming the directories back by hand, only where the old name is free (a move onto an existing directory would nest it), restoring the old binaries, shim and bundle from the rollback copy the cut-over made first, and reinstalling the old agents with the old CLI. The exact commands, the checks and the both-exist case are in the R1 change request, section 8 ("Rollback"). The rollback folder is kept until the owner removes it. Worktrees created in the meantime are ordinary directories and are untouched either way.

## Failure behaviour

| Situation | Result |
|---|---|
| Daemon cannot move a state directory | logs and, for a repository, flags it; the shim gives that repository plain Git |
| `shim install` over a file that is not ours, or through a symlink | refuses before writing |
| `service install` with a plist Tadpole did not write | left alone, explained |
| Application Support directory not private (wrong owner or writable by others) | daemon refuses to bind (`ensure_private_dir`) |
| `release --purge` with unfinished operations or kept copies | refuses before changing anything |
| Deleting `~/Library/Application Support/Tadpole` | a fresh install: a new install date starts (the stop message says so) |

## Not built yet

- A signed, notarized package or installer, and an uninstall that removes every item above in one command.
- Automatic update; an update must keep the whole service directory (or at least `installed_at`) so the install date survives.
- A first-run wizard that does steps 2 to 6 for you.
- In-place rollback of the rename migration.

# 09 · Command line, service and shim install

**In plain words.** `tadpole` is the command you type. It never decides anything about your repositories itself: every command asks the daemon and prints the answer in plain words (or as JSON with `--json`). It also sets up the things around the daemon: it starts and stops the service, can make it start at login, copies the `git` shim into a folder you choose, and has a `doctor` command that says what is wrong and exactly what to type to fix it. Everything that changes your machine is opt-in, reversible and says what it did; nothing edits your `PATH`, your shell profile or your Git configuration.

## Purpose

Be the scriptable front end of the daemon (`tadpole/0` client) and the installer and checker for the pieces that live outside it: the service process and its launchd agent, the login item for the app, the shim directory, and the repository state directory.

## Where the code lives

`crates/cli/src/` (package `tadpole-cli`, binary `tadpole`; depends only on `tadpole-core` and `serde_json`, no daemon code):

| File | Role |
|---|---|
| `main.rs` | entry: parse, find the socket (`--socket`, else `TADPOLE_SOCKET`, else the default), dispatch, exit code |
| `args.rs` | hand-written parser (no dependency): `Command`, `Invocation`, `parse` |
| `args/usage.rs`, `help.rs` | the help texts: `USAGE`, `setup`, `uninstall`, `service` and `app` in the first, the other commands in the second (`launchers`, `deps` and `shim` have only the general text) |
| `args/suggest.rs` | "did you mean" for an unknown command |
| `client.rs` | blocking `tadpole/0` client: one connection per call, 30 s reply timeout, 5 s write timeout, skips notifications and other ids |
| `commands.rs` | the daemon-facing commands: what they share (`Output`, `Check`) and a map of the files below in its documentation |
| `commands/find.rs` | which repository or worktree a person means |
| `commands/manage.rs`, `show.rs` | enroll, pause, resume and the settings; status, inventory, space and coverage |
| `commands/release.rs` | `release`, and the guarded delete of `--purge` |
| `commands/cleanup.rs`, `remove.rs` | removing worktrees, many or one, each after a dry run |
| `commands/doctor.rs`, `repo_checks.rs`, `shim_decline.rs` | `doctor`, its checks in each repository, and why the shim last passed a creation to Git |
| `render.rs` | plain-language text for results |
| `error.rs` | the exit codes, and `CliError` with its code and human text |
| `service.rs` | `service start`, `stop`, `status`, `install` and `uninstall`, with a map of the files below |
| `service/paths.rs`, `probe.rs` | the files of one service; what runs there, and clearing what a dead service left |
| `service/start_stop.rs`, `login_agent.rs`, `status.rs` | start and stop; install and uninstall the launchd agent; the status text |
| `launchd.rs` | plist text, `AgentEnv`, the `Host` seam that runs `launchctl`, `SERVICE_LABEL`, `APP_LABEL` |
| `app_login.rs` | `app install-login|uninstall-login` |
| `shim.rs` | `shim install` and the doctor's shim checks |
| `restart.rs` | doctor's "After a restart" section |
| `install_epoch.rs` | reads `epochs.json` for the words "managed since" and "older than install" |
| `deps.rs` | `deps status`: read-only report of Tier B seeds |
| `setup/` | `setup`: checks this Mac, puts the programs in place, upgrades them and goes back ([design](../design/install-and-setup.md)) |
| `uninstall.rs` | `uninstall`: undoes what `setup` recorded in `install.json` |
| `launchers/` | `launchers list`, `verify`, `setup` and `undo`: which `git` the coding-agent programs run |
| `trust.rs` | `trust`: read-only facts about this copy of Tadpole |

Tests: `crates/cli/tests/` (`commands.rs`, `ux1.rs`, `restart.rs`, `not_running.rs`, `usage.rs`, `legacy_names.rs`, helper `support/mod.rs` which serves the golden files).

## Technology and patterns

- **No framework, no CLI library.** A fixed small grammar parsed by hand. Rationale: auditable, no dependency, same philosophy as the other crates.
- **Thin client.** The CLI never opens the registry. Facts come from `diagnostics.status`, `repos.list`, `worktrees.list`, `repos.enroll/pause/resume/remove`, and, for `tadpole remove`, `worktrees.remove` (`dry_run` true, then false). What it reads itself: Git's answer to which repository a path belongs to (`commands/find.rs`), and for `doctor` the shim, Git's list of worktrees and Tadpole's files in each repository (`shim.rs`, `commands/repo_checks.rs`); `deps status` reads local files only.
- **Seams for the machine.** `AgentEnv` carries home, uid, platform and a `Host` trait that runs `launchctl`; tests give it a temporary home and a fake host so no test touches the real `LaunchAgents` folder or launchd domain. Only `main.rs` builds the real one.
- **Refuse before changing.** `shim install` and `service install` check every refusal (symlink target, a file that is not ours, missing real Git, running as root, not macOS) before writing anything.
- **Atomic file writes.** Temp file in the same directory, set mode, `rename`.
- **Owner mark in plists.** Each plist carries a comment mark naming the command that wrote it; `read_ours` refuses to touch a plist without it ("exists but Tadpole did not write it, so it was left alone"). A plist with only the pre-rename mark counts as someone else's (piece 12).
- **Plain words, exit codes as an API.** Every error carries human text and one of: 0 done; 1 unexpected failure; 2 wrong command line; 3 the service is not running (a normal state); 4 the service refused and said why; 5 `doctor` found something.

## Command map

| Command | What it does | Talks to |
|---|---|---|
| `enroll [<path>]` | put the repository containing the path (default: here) under Tadpole; says if already enrolled or if the volume cannot clone | daemon `repos.enroll` |
| `pause [<repo>]`, `resume [<repo>]` | marker to `paused` / reconcile then `enabled`; Git is unchanged | `repos.pause`, `repos.resume` |
| `release [<repo>] [--purge] [--yes]` | take a repository out of Tadpole; deletes nothing. `--purge` also removes `<common>/tadpole/`, asks first, refuses while kept copies in `conflicts/` or `swap/` or unfinished operations exist, and also works after a plain `release` when the daemon no longer knows the repository | `repos.remove`, plus a guarded local delete of the state directory |
| `status` | service, volumes, coverage counts, attention | `diagnostics.status` |
| `inventory [<repo>]` | repositories and their worktrees | `repos.list`, `worktrees.list` |
| `space [<repo>]` | what each worktree uses on disk and what removing it could free (an estimate); reads only | `repos.list`, `worktrees.list` |
| `remove <path\|id> [--yes]` | remove one worktree's folder: a dry run first, then the person types the folder name (`--yes` skips the question in a script). Never forced: a worktree with changes, a commit at risk, a nested repository or in use is refused. The branch stays; the main checkout cannot be removed | `worktrees.remove` with `dry_run` true, then false |
| `coverage` | which launchers and worktrees Tadpole saw, and what it handed to Git | `diagnostics.status`, `worktrees.list` |
| `deps status [<path>]` | Tier B seeds: count, size, age, outcomes, the removal command; local and read-only, works without the service | files only |
| `doctor [--shim-dir <dir>]` | checks and "After a restart" steps | daemon plus local files |
| `shim install --dir <dir> [--shim <path>]` | copy the shim into the directory as `git`, pin the real Git, print the one `export PATH=...` line | local files |
| `service start|stop|status|install|uninstall [--dir <dir>] [--daemon <path>]` | run `tadpoled` as a background child, or through its launchd agent once installed | local processes, `launchctl` |
| `app install-login`, `app uninstall-login` | open `~/.tadpole/Tadpole.app` at every login | launchd agent file |
| global: `--json`, `--socket <path>`, `-h`, `-V` | | |

Not in this table: `cleanup`, `settings`, `setup`, `uninstall`, `launchers` and `trust`. `tadpole --help` lists every command.

`<repo>` is a repository id, its name or a path inside it (default: here). **There is no CLI command for force removal**: it is app-only today (the daemon method exists; piece 06). `space` and `remove` were added later (PRs #376 and #383); the owner's 2026-12-08 decision had deferred them, and they now exist on `main`. [verified from `USAGE`]

## Finding the daemon

Socket path precedence: `--socket`, then `$TADPOLE_SOCKET` (only the new variable; the old one is deliberately ignored, no silent fallback), then `~/Library/Application Support/Tadpole/tadpole.sock`. A missing or refused socket is the normal "service not running" state: exit 3 with the exact command to start it. A different protocol version is explained in words ("different protocol versions") and nothing is changed.

## Service

- **Default (manual) mode.** `service start` runs `tadpoled` as an ordinary background child process: no launchd, no login item, never started on its own. It writes `tadpoled.pid` and `tadpoled.log` in the service directory (`--dir`, default `~/Library/Application Support/Tadpole`) and prints the `export TADPOLE_SOCKET=...` line when a non-default directory is used. `service stop` stops it. `service status` says whether it runs, how (launchd agent or manual process) and since when; exit 3 if not.
- **Opt-in launchd mode.** `service install` writes `~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist` (refuses as root and off macOS; safe to repeat; rewrites an own plist whose command line changed by booting the old job out and bootstrapping the new one) and starts it. The plist: `RunAtLoad` true; `KeepAlive` as a dict with `SuccessfulExit` false (restart after a crash or kill, not after a clean exit); `ThrottleInterval` 10; stdout and stderr to `~/Library/Logs/Tadpole/`; `PATH` limited to `/usr/bin:/bin:/usr/sbin:/sbin`; `ProgramArguments` the daemon path with `--socket` and `--db`. After install, `start` and `stop` go through the agent (`kickstart`, `bootout`) and say so. `service uninstall` unloads the agent and deletes the file it wrote; it leaves state, logs and the shim.
- **App login item.** `app install-login` writes `io.github.dills122.tadpole.app.plist`: `/usr/bin/open -a ~/.tadpole/Tadpole.app`, `RunAtLoad` only (no `KeepAlive`, so quitting the app stays quit). Nothing is loaded now; macOS loads it at the next login. The app's Settings toggle (piece 10) shells out to this same command, so there is one implementation.

## Shim install

`tadpole shim install --dir <dir>`:

1. Refuse if `<dir>/git` is a symlink, or exists and is not a Tadpole shim (no `git-shim.conf` beside it and different bytes from the source).
2. Find the real Git: the first executable `git` on `PATH` outside `<dir>` (`find_git`), and refuse if it is the shim itself, a byte-copy of it, or sits next to a `git-shim.conf` (`shim_likeness`): that would make the shim run itself.
3. Copy the shim (default: the `git` next to the `tadpole` binary; `--shim` names another) into `<dir>/git` mode 0755 by temp file and rename; write `<dir>/git-shim.conf` with `real_git = <absolute path>`, mode 0644.
4. Print the one line `export PATH='<dir>':"$PATH"` for **this terminal only**, say whether the directory is already first on `PATH`, and how to remove it (`rm -r <dir>`). Nothing else is changed. A new terminal has no shim.

The shim's own `fail_open` search and recursion guard (piece 02) are the second line of defence if this pin later goes stale.

## Doctor

`tadpole doctor` runs without the service (it then fails the `service` check, exit 3 or 5, and still runs the local checks). Checks (names as printed): `service`, `protocol`, `registry`, `volumes`, `repositories`, `attention`, `markers` (each repository's marker matches the service's state; a missing or wrong marker means the shim passes creates to plain Git), `unfinished` (half-made worktrees from an interrupted creation, with the cause when recorded), plus the shim checks (`shim.rs::doctor_checks`: `shim installed`, whether it is first on `PATH`, and `real git`: the config has an absolute `real_git` that is an executable file and is not the shim, a copy of it or another shim). Each line is `ok`, `look` or `FAIL`; the last line is "Everything checks out." or "Something needs a look". `--json` gives `{ ok, checks[], after_restart }`.

The **"After a restart"** section (`restart.rs`) lists, in the order to fix them, what a restart leaves undone, each as a sentence plus the exact command: start the service (`tadpole service start`), put the shim directory first on `PATH` (`export PATH=...`), open the app (`open <bundle>`), and finish an unfinished creation (`tadpole service stop && tadpole service start`, because the daemon settles it on start). Two more steps check the agent files themselves: `service_agent` (the installed launchd agent points somewhere other than the installed `tadpoled`, so it will not start the installed service at login; fix: `tadpole service install`) and `app_agent` (the login item does not open the installed bundle; fix: `tadpole app install-login`). Steps are listed in this order: service agent, service, shim, app, login item, unfinished creation. `doctor` exits 5 when any step is outstanding even if every check passed. (The doc comment above `steps` in `restart.rs` still lists only service, shim, tray app and unfinished creations; it is stale.) It reads only; it never edits shell config, starts anything or calls `launchctl`: the launchd agents are found by their files.

## Sequence: first-time setup by hand

```mermaid
sequenceDiagram
  autonumber
  actor P as Person
  participant CLI as tadpole
  participant FS as Files
  participant L as launchd
  participant D as tadpoled
  P->>CLI: tadpole shim install --dir ~/.tadpole/shimbin --shim target/release/git
  CLI->>FS: write git and git-shim.conf (real_git pinned)
  CLI-->>P: export PATH line, nothing else changed
  P->>CLI: tadpole service install
  CLI->>FS: write LaunchAgents plist (own mark)
  CLI->>L: bootstrap gui/uid agent
  L->>D: start tadpoled with --socket --db
  D->>D: migrate, recover, serve (piece 05)
  P->>CLI: tadpole enroll
  CLI->>D: repos.enroll (JSON-RPC)
  D->>FS: write enabled marker, registry row
  D-->>CLI: repo, already_enrolled false
  CLI-->>P: enrolled, shim now creates clones here
  P->>CLI: tadpole doctor
  CLI->>D: diagnostics.status
  CLI->>FS: check shim dir, config, agents
  CLI-->>P: ok / look / FAIL lines and the commands to fix
```

## Failure behaviour

- Service down: exit 3, with the command to start it; `status` and `doctor` still say something useful.
- Protocol mismatch: refused with words, nothing changed (tested against a stub that answers as the old daemon, `crates/cli/tests/legacy_names.rs`).
- Reply slower than 30 s: exit 1 with a timeout message.
- `service install` while a non-own plist exists: left alone with an explanation.
- `release --purge` with unfinished work or kept copies: refused before anything changes.

## Not built yet

- No CLI for force removal.
- `uninstall` takes back what `setup` recorded, and with `--purge` also the service's data and log folders. The app stays, and a shim directory made with `shim install` is removed by hand (that command prints how).
- No signed or notarized installer; `scripts/make-app-bundle.sh` makes an ad hoc signed bundle for the building Mac only (piece 12).
- No Linux or Windows support for the service commands (launchd only).

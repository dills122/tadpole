# Tadpole alpha: tester guide

2026-12-06, updated 2026-12-07 (UX-1) · for the owner · item ALPHA-E2E of the [alpha lane](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) · evidence and the full gap list: [alpha-e2e evidence](gates/evidence/alpha-e2e.md)

Product name is **Tadpole** (adopted 2026-12-06, availability unchecked). The programs keep the `treepool` name until the rename PR, so you type `treepool`, `treepoold` and `treepool-demo`.

Number labels follow the [swarm charter](swarm-charter.md): [measured] a test or run on this host, [modeled] derived from measured data, [inferred] reasoned, [unverified] not checked.

## What this is, in one paragraph

Tadpole makes `git worktree add` cheaper on disk. In a repository you have **enrolled**, a small `git` program (the *shim*) put first on `PATH` creates the worktree by cloning files from an existing checkout on the same APFS volume instead of copying them. The result is the same worktree plain Git would make (same files, bytes, modes, index, `git status`, branch and output), but the data blocks are shared until a file is edited. Anything the shim is unsure about is handed to the real Git unchanged. A background service (`treepoold`) keeps the list of enrolled repositories and the on/off switch; the `treepool` command talks to it.

## What works today

| Thing | State | Evidence |
|---|---|---|
| Create worktrees through the shim with `git worktree add -b <name> <path> <commit>` and `git worktree add --detach <path> <commit>` in an enrolled repository | works; output and exit status equal plain Git's | [measured] by `crates/git-shim/tests/clone_create.rs` and `crates/conformance/tests/alpha_e2e.rs` |
| The worktree equals plain Git's | files, bytes, modes, symlinks, index, status, branch, HEAD all equal (the conformance oracle), at every step of scenarios S1 and S2 | [measured] same tests |
| `treepool enroll`, `pause`, `resume`, `release`, `status`, `inventory`, `doctor` | work against the real service | [measured] `alpha_e2e.rs`, `scripts/alpha-smoke.sh` |
| Pause sends the next create to plain Git; resume turns Tadpole back on; release deregisters and deletes nothing | works | [measured] same |
| With the service not running, `git` keeps working and the CLI says so (exit code 3) | works | [measured] same |
| Savings demo on a disposable copy: `treepool-demo` | works | [measured] [demo](demo.md) |
| `treepool shim install --dir <dir>` copies the shim into a directory you choose, pins the real Git (found on PATH without that directory; refuses if it would be the shim) and prints the one `export PATH=...` line | works; never changes PATH, a profile or Git config | [measured] `crates/cli/tests/ux1.rs`, `scripts/alpha-smoke.sh` |
| `treepool service start` / `stop` run `treepoold` as a background child process in one directory you can see (socket, registry, log, pid file) | works; no launchd, no login item | [measured] same |
| `treepool doctor` checks the shim (installed, first on PATH, real Git valid and not the shim), the repository markers against the registry, and the service, with a plain-language fix for each | works | [measured] same |
| `treepool coverage` shows the service's coverage counts, launchers and what was handed to plain Git | works as a reader; see gap 3 for what the service reports today | [measured] same |
| `treepool release --purge` (asks first; `--yes` skips the question) removes `<git dir>/treepool/` after releasing | works; never deletes worktrees or the repository | [measured] same |
| `scripts/alpha-up.sh`: build, install the shim in a throwaway directory, start the service, print what to export | works | [measured] one run against debug binaries |

## Known gaps: what does not work, or is not in the alpha

Read this before you decide a result is a bug. The [evidence file](gates/evidence/alpha-e2e.md#gaps) has the same list in more detail, with the file each gap lives in (its numbering differs).

1. **Only two command shapes are taken over.** `git worktree add -b <name> <path> <commit>` and `git worktree add --detach <path> <commit>`. The commit must be written out (`HEAD` is fine). The plain `git worktree add -b feature ../wt` and `git worktree add ../wt` pass to real Git and get no sharing, silently. Tools that pass `--no-checkout` or `--force` also pass through. Type `HEAD` yourself for the alpha.
2. **`treepool inventory` does not show worktrees the shim made until the repository is re-checked.** Run `treepool pause` then `treepool resume` in that repository and they appear. The service does not watch.
3. **Everything shows `coverage unknown`**, the launcher list in `treepool coverage` is empty, and the space columns show `not measured`. The CLI never prints an unmeasured size as `0 B` (the service's convention, owner decision in the D3c approval: shared, private and reclaimable all 0 with no unmeasurable files means *not measured*; real numbers with unmeasurable files mean *partly measured*, shown as the numbers plus "N files could not be measured") [measured]. The service cannot yet tell you how much space Tadpole saved. Use `treepool-demo` for that (below). When the service starts reporting measured sizes, the `shared`, `private` and `unmeasurable` columns fill in without a CLI change.
4. **Small-file creation is slower than plain Git** [measured]. One run of the demo on a generated fixture of 400 small files took a median of 15.5 s per shared worktree against 785 ms for plain Git, but the host load was 195, so the ratio is unreliable ([demo](demo.md#sample-run)). The earlier burst test was about 5× to 6× slower at 2,000 files [modeled] ([e24](gates/evidence/e24.md)); the committed spike data says 0.43× to 0.86× for a direct clone ([e1](gates/evidence/e1.md)). Nothing on a quiet machine has reconciled these yet [unverified]. The saving is **disk, not creation time**.
5. **Re-share is off.** A shared file that has been edited and then reverted does not become shared again. Idle disk therefore does not return toward baseline ([s2-idle-disk](gates/evidence/s2-idle-disk.md)).
6. **No menu-bar app in this flow.** The SwiftUI package in `app/` is not part of the alpha path and has not been checked against the real service [unverified]. There is no installer, no login item and no launch at startup: you start the service yourself.
7. **No cleanup or removal commands for worktrees.** Remove worktrees with plain `git worktree remove`. Shared storage comes back as the sharing worktrees go. (`release --purge` removes only Tadpole's own state in a repository.)
8. **The shim cannot tell you why it passed through.** If a create did not use Tadpole, the way to check is the journal (below).

## Build

You need Rust (the repository pins the toolchain) and macOS on APFS. From the repository root:

```sh
cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim -p treepool-demo
ls target/release/treepool target/release/treepoold target/release/git target/release/treepool-demo
```

`target/release/git` is the shim. It is built under the name `git` on purpose and **must not be installed anywhere permanent in the alpha**.

## The quick way: one command

```sh
scripts/alpha-up.sh
```

It builds the release binaries, makes one throwaway directory under `/tmp`, installs the shim there with `treepool shim install`, starts the service there with `treepool service start`, and prints exactly what to `export` in your terminal and what to try. It enrolls nothing, creates no worktrees and changes nothing outside that directory. `scripts/alpha-up.sh --down <dir>` (the line it prints) stops the service and deletes the directory. Steps 1 to 3 below are the same thing done by hand.

## Step 0: the one-command check, in a disposable directory

This builds nothing when you give it the binaries, makes its own throwaway repository, and removes everything afterwards. It never touches your PATH, your home or your Git config.

```sh
scripts/alpha-smoke.sh --bin-dir target/release
```

Without `--bin-dir` it first runs `cargo build --release` (and says so). It prints each step as PASS, FAIL or GAP and exits 0 only if nothing failed. GAP lines are the known gaps above and are not failures.

## Step 1: try it on a throwaway copy of a repository first

Never start on a repository you care about. Copy one (plain `cp -R` is fine; the copy is just a directory):

```sh
export TADPOLE_BIN="$PWD/target/release"      # this shell only
TRY="$(mktemp -d /tmp/tadpole-try.XXXXXX)"      # short path: Unix sockets have a length limit
cp -R /path/to/some/repo "$TRY/repo"
```

Start the service with its files **inside the throwaway directory** (so nothing is created in your home):

```sh
"$TADPOLE_BIN/treepool" service start --dir "$TRY/svc"
export TREEPOOL_SOCKET="$TRY/svc/treepool.sock"  # this shell only
```

`service start` runs `treepoold` as an ordinary background process (it is not a launchd job and not a login item), waits until it answers, and prints every path it uses: the socket, the registry, the log and the pid file, all inside `--dir`. Without `--dir` it uses a `tadpole` directory under your temporary directory, never your home. `treepool service stop --dir "$TRY/svc"` ends it. (Starting `treepoold` with no arguments would use `~/Library/Application Support/Treepool/` instead, so avoid that for the first try.)

Install the shim in the same directory. This copies the shim as `git`, writes `git-shim.conf` with the real Git found on your PATH (without that directory), refuses if that Git would be the shim itself, and prints the one line to run:

```sh
"$TADPOLE_BIN/treepool" shim install --dir "$TRY/shimbin"
```

Enroll, then put the shim first on PATH **for this terminal session only** (the `export` line `shim install` printed):

```sh
"$TADPOLE_BIN/treepool" enroll "$TRY/repo"
export PATH="$TRY/shimbin:$PATH"                  # this shell only; never put this in a profile
type git                                          # should print $TRY/shimbin/git
"$TADPOLE_BIN/treepool" doctor                    # shim, PATH order, real Git, markers, service
```

## Step 2: create worktrees and check they went through Tadpole

```sh
cd "$TRY/repo"
git worktree add -b try-1 ../try-1 HEAD
git worktree add --detach ../try-2 HEAD
```

Git prints its usual two lines. To see whether Tadpole made it, look at the journal; each finished creation adds one line ending in `finish	done`:

```sh
grep -c "$(printf 'finish\tdone')" .git/treepool/journal.log
```

If the count did not go up, the request went to plain Git (a command shape from gap 1, a paused repository, or something the backend declined).

Compare with plain Git if you like: make the same worktree in a second copy of the repository without enrolling it, then `diff -r -x .git` the two worktrees. The test suite does exactly this and finds no difference [measured].

## Step 3: see the savings and the state

```sh
"$TADPOLE_BIN/treepool" status
"$TADPOLE_BIN/treepool" inventory
"$TADPOLE_BIN/treepool" doctor
"$TADPOLE_BIN/treepool" coverage
```

`status` shows the service, the volume (APFS, free space) and anything needing attention. `inventory` lists repositories and worktrees with shared, private and unmeasurable space (see gaps 2 and 3 for what it cannot show yet); `coverage` says which launchers and worktrees Tadpole saw and what it handed to plain Git; `doctor` checks the setup and says how to fix what it finds. **For actual savings use the demo**, which measures free space on isolated disk images and checks the result equals plain Git:

```sh
"$TADPOLE_BIN/treepool-demo" "$TRY/repo" --worktrees 5
```

It only reads the repository, works in its own temp directories and removes everything it made (`--keep` leaves it for you to look at). Its timing rows are only meaningful on a quiet machine: it prints the host load and says when the numbers are unreliable. See [demo](demo.md).

## Pause, resume, release

```sh
"$TADPOLE_BIN/treepool" pause          # next worktree add goes to plain Git; existing worktrees untouched
"$TADPOLE_BIN/treepool" resume         # Tadpole creates again (also refreshes inventory)
"$TADPOLE_BIN/treepool" release        # Tadpole lets go of the repository; deletes nothing
```

Each takes a repository path, name or id, and defaults to the repository you are standing in. Plain `release` leaves the marker file saying `paused`, and leaves `.git/treepool/` (journal, lock) in place. They are harmless. To remove them too:

```sh
"$TADPOLE_BIN/treepool" release --purge        # asks first; add --yes to skip the question
```

`--purge` releases the repository, then removes `<git dir>/treepool/`. It never deletes worktrees or the repository, refuses (before releasing anything) a state directory that is a symbolic link, holds an unfinished creation record, or holds kept copies of your files (`conflicts/`, `swap/`: the other version of a file a reshare could not settle, possibly the only copy), and does nothing if the service refuses the release.

## Turn it all off

- **Per repository:** `treepool pause` (reversible) or `treepool release`.
- **This terminal:** close the shell, or `export PATH="${PATH#"$TRY/shimbin:"}"`. Nothing was ever written to a profile, so a new terminal has no shim.
- **The service:** `treepool service stop --dir "$TRY/svc"` (it only stops a `treepoold` it started, found by its pid file). With the service stopped, the shim still creates through clones in repositories whose marker says `enabled` (it does not need the service). To be certain nothing is active, pause or release first, then stop the service.
- **Everything:** stop the service, then `rm -rf "$TRY"`. This removes the throwaway repository, its worktrees, the socket, the registry and the shim copy. (`scripts/alpha-up.sh --down` does both for a directory it made.)

## Using it on a real repository (after the throwaway run)

Same steps, with the real path in place of `$TRY/repo`, **in one terminal at a time**. Keep the shim on PATH only in the shell where you export it. Start with a repository where `git status` is clean. Do not run it on a repository on a volume that is not APFS: the backend declines there and Git runs as before, but that is not what you want to test.

Never put `$TRY/shimbin` or `target/release` on your permanent PATH, and do not install or register anything for the alpha: there is no installer or launch-at-login, by design.

## What to report

- The exact command you typed, the repository's rough size (files, GiB) and whether it is on APFS.
- Whether the journal count went up (Tadpole made it) or not.
- Anything where a worktree made through the shim differs from plain Git (a file, a mode, `git status`, an error message). This is the most important report; the whole design depends on it.
- Anything the CLI said that you could not act on.
- `treepool status`, `treepool coverage` and `treepool doctor` output (it contains your repository paths: remove them if the repository is private).
- Timing, with the load average at the time (`uptime`). A number taken while the machine is loaded is noise.

Do not send repository contents, file names or private paths.

# Dogfood prep 1: staging the Tadpole shim for the owner's real repository

2026-12-08 · owner-approved prep, worker `treepool-133` · built from `origin/main` at `83306ac` · raw output: [`data/dogfood-prep/`](data/dogfood-prep/) · earlier checks: [passthrough check 1](passthrough-1.md) (PASS, see P4 and F2), [usability pass 1](pass-1.md), [alpha guide](../alpha.md)

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** run on this host, output kept in `data/dogfood-prep/`; **[inferred]** reasoned, not run; **[unverified]** not checked. No product code was changed.

## Verdict

- **Owner decision (2026-12-08, relayed by the orchestrator): F3, F4, F5 and D1 are ACCEPTABLE.** Step 4 was then run.
- **Step 3 (disposable twin comparison): FAIL as the order first defined it ("any difference stops the run"); differences owner-accepted.** All seven worktrees the shim created in the form runs (f1 to f7) differ from their plain-Git twin in the repository's administrative files; the one form the shim passed through to Git (f9) is identical. Three of the differences are already documented (passthrough F3, F4, F5). **One is new** (D1, below). Nothing else differed: status, HEAD, branch config, `worktree list --porcelain`, file bytes, modes, `ls-files -s`, `fsck`, and stdout, stderr and exit status of every command were equal, with `extensions.worktreeConfig=true` set [measured].
- **Step 4 (service + enrollment of the real repository): done. It stopped once under its own rule (the repository was paused), then the repository was resumed after the owner side agreed the one difference is noise.** The service runs at the default location and `/Users/dsteele/repos/treepool` is enrolled, marker `enabled`. `git status` is byte-equal before and after; `git worktree list --porcelain` and `git config --local -l` differ in **one branch name only, renamed by Orchestrator itself 3 seconds before the enrollment** (below). The registry sees 10 worktrees (main `unmanaged`, 9 `missed`, 0 managed) [measured].
- **Steps 1 and 2 are done.** The shim, `treepool` and `treepoold` are installed under `/Users/dsteele/.tadpole/`. The shim pins `/usr/bin/git` (Apple Git 2.50.1), which is **not** the shim [measured].
- **Next for the owner:** nothing is pending in Tadpole, and the repository is `enabled`: once the shim is on a `PATH`, eligible `git worktree add` calls take the clone path. The rename was agreed as noise and `treepool resume` has been run (see step 4). The fish line can go in when the owner chooses; nothing is on any `PATH` or shell config yet.

## Step 1: release build [measured]

```
cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim
    Finished `release` profile [optimized] target(s) in 23.45s
```

Source: `origin/main` at `83306ac` (the worktree was clean and equal to it). Full log: [`step1-build.log`](data/dogfood-prep/step1-build.log). sha256: `treepool` `f01e5629…e2af`, `treepoold` `5dd3dad9…bc85`, shim `3add34c9…56c7` ([`step2-pins.txt`](data/dogfood-prep/step2-pins.txt)).

## Step 2: install [measured]

Run from a shell whose `PATH` had **no** shim directory (`type -a git` there: `git is /usr/bin/git`, the only `git`; `/opt/homebrew/bin` is on that `PATH` but has no `git`).

```
$ treepool shim install --dir /Users/dsteele/.tadpole/shimbin
Installed the Tadpole git shim in /Users/dsteele/.tadpole/shimbin.
  shim:      /Users/dsteele/.tadpole/shimbin/git
  config:    /Users/dsteele/.tadpole/shimbin/git-shim.conf  (real_git = /usr/bin/git)
This directory is not on PATH yet.
…
Tadpole changed nothing else: not your PATH, your shell profile or your Git configuration.
```

- **Pinned Git: `/usr/bin/git`, `git version 2.50.1 (Apple Git-155)`. It is not the shim** (the shim is `/Users/dsteele/.tadpole/shimbin/git`, a different file; `git-shim.conf` is two lines, a comment and `real_git = /usr/bin/git`).
- **Caveat on the pin.** The pin is the first Git on the `PATH` of the shell that ran the install. **This was an Orchestrator worker shell, not the owner's fish shell.** If the owner's fish `PATH` puts another Git first (Homebrew's, for example) the owner's real pin would differ; check with `type -a git` in fish and `cat /Users/dsteele/.tadpole/shimbin/git-shim.conf`. To re-pin from fish, run `treepool shim install --dir /Users/dsteele/.tadpole/shimbin` again from a fish shell whose `PATH` has no shim directory [inferred: the installer re-reads `PATH` each run].
- `treepool` and `treepoold` copied to `/Users/dsteele/.tadpole/bin/` (hashes in `step2-pins.txt`). Nothing was added to any `PATH`, shell config, profile or Git config. The whole of `/Users/dsteele/.tadpole/` is: `bin/treepool`, `bin/treepoold`, `shimbin/git`, `shimbin/git-shim.conf`.

## Step 3: shim against a plain-Git twin, on a disposable copy of the live repository

**Result: of the 8 form steps, 1 is fully identical (f9, handed to plain Git) and 7 differ only in the items below; the no-explain run is byte-identical in output. FAIL under the order's rule.** [measured] Harness: [`data/dogfood-prep/harness.sh`](data/dogfood-prep/harness.sh) (run log [`step3-run.log`](data/dogfood-prep/step3-run.log), per-step data in [`data/dogfood-prep/step3/`](data/dogfood-prep/step3/)).

### Setup

- Two twins, `A` (plain Git, `PATH` without the shim) and `B` (shim first on `PATH`, enrolled). Each is `git clone --local` of `/Users/dsteele/repos/treepool` (read only; objects hard-linked, never written), on the same APFS volume as the live repository (`/dev/disk3s5`, `/System/Volumes/Data`), under `/tmp/dfp/w`, deleted afterwards.
- Like the real repository: `git config extensions.worktreeConfig true`, an `origin` remote (a local bare clone, so nothing can reach GitHub or the live repository) with its remote-tracking refs, and linked worktrees made with plain Git before enrolling. **Fewer than the real repository: 3 linked plus the main checkout in each twin, against 8 plus main in the real one.** The bare clone carried few branches, so only one branch worktree and two detached ones were made. Both twins were equal before the shim ran.
- Isolated service directory (`--dir /tmp/dfp/w/svc`, `TREEPOOL_SOCKET`), throwaway `HOME` holding a read-only copy of the owner's `~/.gitconfig` (it sets `core.autocrlf=input`, a signing key and `gh` credential helpers; none of it changed any result), `GIT_CONFIG_NOSYSTEM=1`. The service was stopped afterwards (`Stopped the Tadpole service`); no `treepoold` remained.
- Only `B` was enrolled (`Enrolled repo … enabled, available, 4 worktrees`). Each form ran in `A` then `B` from the main checkout, with `TREEPOOL_GIT_SHIM_EXPLAIN=1` in `B` (the one explain line is removed before comparing, and kept in `*.B.explain`).

### What was compared per form

stdout, stderr and exit status; in the new worktree `status --porcelain=v2 -b`, `HEAD`, `symbolic-ref`, `config --worktree`, a hash of `ls-files -s` (the index contents), clean/dirty, `worktree list --porcelain`, the `HEAD` reflog and the new branch's reflog, the files in the worktree's admin directory, a hash of every tracked file's bytes, the mode histogram. The `branch.*` config of the main repository, `extensions.*` and a hash of all refs. At the end: `fsck --full` and the main repository's status, worktree list and admin directory. Index file bytes were not compared (they hold timestamps, passthrough N1); the index contents were.

### Results

| Step | Command | Shim said (`EXPLAIN`) | Equal output | Equal state |
|---|---|---|---|---|
| f1 | `git worktree add -b ao/s1/root <abs> refs/remotes/origin/main` (Orchestrator's form) | created through the clone backend (explicit_commit) | yes | F3, F4, F5 |
| f2 | `git worktree add -b ao/s2/root <abs> origin/main` | created through the clone backend (explicit_commit) | yes | F3, F4, F5 |
| f3 | `git worktree add -b f3 <abs>` | created through the clone backend (implicit_head) | yes | F3, F4, F5, **D1** |
| f4 | `git worktree add <abs>` | created through the clone backend (auto_branch) | yes | F3, F4, F5, **D1** |
| f5 | `git worktree add --detach <abs>` | created through the clone backend (implicit_head) | yes | F4, F5 |
| f6 | `git worktree add --detach <abs> origin/main` | created through the clone backend (explicit_commit) | yes | F4, F5 |
| f7 | `git worktree add -b f7 <abs> HEAD` | created through the clone backend (explicit_commit) | yes | F3, F4, F5 |
| f9 | `git worktree add <abs> <existing-branch>` | passed through to git (unsupported_form) | yes | **identical** |
| no-explain | `git worktree add -b noexp <abs> refs/remotes/origin/main`, no `EXPLAIN` | (silent) | **stdout, stderr and exit status byte-identical** | not compared |

(Step ids follow the data files; there is no f8.) The spool in the enrolled twin has one `created` event per clone-path create (8: f1 to f7 and the no-explain one), none for f9 ([`spool.B.jsonl`](data/dogfood-prep/step3/spool.B.jsonl)). The inventory after the run lists the 8 shim-made worktrees as `managed` and the 3 plain-Git ones plus f9 as `missed`, the main checkout as `unmanaged` ([`inventory.B.txt`](data/dogfood-prep/step3/inventory.B.txt)). Final state of the main repository in both twins: **identical** (`final.state.diff` is empty): status, worktree list, branch config, ref hash, `fsck --full`, admin directory (apart from `treepool/`, which was excluded from that listing).

### The differences

| ID | What differs | Known? | Effect |
|---|---|---|---|
| F3 | The new worktree's `HEAD` reflog lacks plain Git's first line `reset: moving to HEAD` (5 forms with a branch or an implicit start) | yes, [passthrough F3](passthrough-1.md), [alpha gap 1](../alpha.md) | None in any command's output; visible only to `git reflog` of that worktree. |
| F4 | `.git/worktrees/<name>/ORIG_HEAD` missing (all 7 clone-path forms) | yes, passthrough F4 | `git reset --hard ORIG_HEAD` straight after creating a worktree behaves differently. |
| F5 | Extra file `.git/worktrees/<name>/treepool-managed` (all 7) | yes, passthrough F5 | Tadpole's own file next to Git's; `worktree list/remove/prune/repair` and `fsck --full` ran equal with it. |
| **D1** | **The new branch's reflog says `branch: Created from <full commit id>` where plain Git says `branch: Created from HEAD`**, for the two forms that start from the implicit `HEAD` with a new branch (f3 `-b f3 <abs>`, f4 `<abs>`). The other branch forms (`origin/main`, `refs/remotes/origin/main`, `HEAD`) matched. | **new, not in passthrough-1** (it compared the `HEAD` reflog, not the branch reflog) | Cosmetic: text of one reflog line, no behavioural effect found. Seen with `git reflog show <branch>`. The cause is in how the clone path creates the branch for the implicit-HEAD forms [inferred, code not read]. |

`extensions.worktreeConfig=true` caused **no difference**: `config --worktree --list` of every new worktree, the repository's `extensions.*` and `core.repositoryformatversion` lines were equal in `A` and `B` [measured].

The explain line says **"created through the clone backend"** (with `explicit_commit`, `implicit_head` or `auto_branch`) for all seven creates (and the eighth, the no-explain create, has a `created` event in the spool), and `passed through to git (unsupported_form)` for an existing-branch add, as the alpha guide says [measured].

### Not covered by this step

Same list as [passthrough check 1](passthrough-1.md#not-covered), plus: the twin had 3 linked worktrees, not the real repository's 8; no worktree was removed, locked or moved; no hooks (the real repository has no hooks other than `.sample` files and no `.gitattributes`, `.gitmodules` or `core.hooksPath`, so the clone path is what it would take [measured: `ls .git/hooks`, `ls .gitattributes .gitmodules`]); no run with Agent Orchestrator itself; the copy was made from the live repository's tracked files at `abaab30`, so its untracked `tadpole-brand-assets.zip` was not part of the test.

## Step 4: service and enrollment on the real repository [measured]

Data: [`data/dogfood-prep/step4/`](data/dogfood-prep/step4/). All commands ran as `/Users/dsteele/.tadpole/bin/treepool …` (absolute path; no `PATH` change), with no shim on any `PATH`.

**BEFORE** (taken at 10:12, before the service was started): `git worktree list --porcelain` has 10 entries (the 9 counted earlier plus `treepool-134`, which Orchestrator added meanwhile); `git status`: on `main`, behind `origin/main`, one untracked file `tadpole-brand-assets.zip` ([`status.before`](data/dogfood-prep/step4/status.before)); `.git/treepool/` and `~/Library/Application Support/Treepool/` absent.

```
$ treepool service start
Started the Tadpole service (process 77036) as a background process.
  directory: /Users/dsteele/Library/Application Support/Treepool   (default location)
$ treepool enroll /Users/dsteele/repos/treepool
Enrolled treepool. Worktrees created from now on use Tadpole.
treepool (repo_c9b8…): enabled, available, 10 worktrees (0 managed, 0 pending, 0 missed, 0 unmanaged, 10 unknown)
```

- `treepool doctor` ([`doctor.txt`](data/dogfood-prep/step4/doctor.txt)): service, protocol, registry, volumes, repositories, markers all `[ok]`. Two `[look]` lines, both expected: 9 `missed coverage` worktrees (the linked ones), and `shim installed: no Tadpole shim is on this terminal's PATH` (by design here).
- `treepool status` ([`status-cmd.txt`](data/dogfood-prep/step4/status-cmd.txt)), a few seconds later: `Worktrees: 10 (managed 0, pending 0, missed 9, unmanaged 1, unknown 0)`. `inventory`: `main` is `unmanaged`, the 9 linked ones `missed`, none `managed` ([`inventory.txt`](data/dogfood-prep/step4/inventory.txt)). This matches the twin (main `unmanaged`, plain-Git linked worktrees `unknown` at enroll then `missed`). The earlier expectation of 8 linked is now 9: Orchestrator added one (`treepool-134`) after my first count.
- The only thing written in the repository: `.git/treepool/enabled` (7 bytes, `enabled`) and, after `pause`, `paused` (historical), then `enabled` again after `resume` (current). The `.git` directory listing gained only `treepool/` ([`gitdir.before`](data/dogfood-prep/step4/gitdir.before), [`gitdir.after`](data/dogfood-prep/step4/gitdir.after)).

**AFTER, compared byte for byte with BEFORE:**

| Check | Result |
|---|---|
| `git status` | **byte-equal** |
| `git worktree list --porcelain` | one line differs: `branch refs/heads/ao/treepool-134/root` became `branch refs/heads/ao/treepool-issues/root` (the worktree `treepool-134`). With that name substituted in BEFORE the files are byte-equal. |
| `git config --local -l` | two lines differ: `branch.ao/treepool-134/root.remote` and `.merge` became `branch.ao/treepool-issues/root.*`. With that substitution, byte-equal. |
| `.git` listing | gains `treepool/` only |
| any `PATH`, `~/.config/fish`, `~/.zshrc`, `~/.zprofile`, `~/.bashrc`, `~/.bash_profile`, `~/.profile`, `~/.gitconfig` | no `tadpole` anywhere (`PATH` of the worker shell and of a fresh `fish -c`) |

**The one difference was not caused by Tadpole** [measured, from the branch's reflog and file times]: the branch `ao/treepool-issues/root` was created at 10:12:25 (`branch: Created from refs/remotes/origin/main`, the Orchestrator form), **renamed from `ao/treepool-134/root` at 10:12:32** (`Branch: renamed …`), the service started at 10:12:31, and the enrollment marker was written at 10:12:35. Enrollment came after the rename, and the shim is on no `PATH`, so Tadpole did not act on that worktree before it changed. Still, the order says "if anything differs, stop, run `treepool pause` and report", so I did: `treepool pause` → `Paused treepool. New worktrees there use plain Git until you run `treepool resume treepool`. Existing worktrees are untouched.` ([`pause.txt`](data/dogfood-prep/step4/pause.txt)). After the pause, `git status` is still byte-equal.

**Resumed (orchestrator, 2026-12-08):** the owner side agreed the branch rename is noise, so `treepool resume` was run in the repository (`Resumed treepool. New worktrees there use Tadpole again.`, [`resume.txt`](data/dogfood-prep/step4/resume.txt)); marker `enabled`, `treepool status` shows 10 worktrees (9 missed, 1 unmanaged, 0 managed); `git status` byte-equal to BEFORE, `worktree list --porcelain` and `config --local -l` equal modulo the same rename (and this worktree's own `HEAD` after my commits). The shim is on no `PATH`, so resuming changes nothing for any process yet.

**State now:** service running (process 77036), repository enrolled and **enabled**. To go back: the undo section below.

## Step 5: the fish line, and every undo

**Not applied, and not to be applied by this prep.** Nothing under `~/.config/fish` was touched; the owner puts the line in.

### Put the shim first (owner's fish config, `~/.config/fish/config.fish`)

```fish
fish_add_path --global --move --prepend /Users/dsteele/.tadpole/shimbin # tadpole-shim
```

Tested with a throwaway `XDG_CONFIG_HOME` and `HOME` on fish 4.1.2 [measured]: with the line, `type -a git` gives `/Users/dsteele/.tadpole/shimbin/git` then `/usr/bin/git`; without it, only `/usr/bin/git`. The directory appears once in `$PATH`, also in a fish started from that fish and in a `bash` child, so it does not pile up on nested shells. It only changes the `PATH` of fish shells started after the file is edited; shells already running keep theirs. The marker `# tadpole-shim` is what the undo below searches for. `--global` keeps it out of fish's saved universal variables, so removing the line removes the effect.

### Undo the fish line

Edit the file back (macOS `sed`, deletes only the marked line):

```fish
sed -i '' '/# tadpole-shim$/d' ~/.config/fish/config.fish
```

Then open a new terminal (shells that already have the shim keep it). To drop it in the shell you are in without closing it:

```fish
set -e fish_user_paths[(contains -i /Users/dsteele/.tadpole/shimbin $fish_user_paths)]
```

Anything started from the old shell (Agent Orchestrator, editors) keeps the old `PATH` until it is restarted. Take the line out before removing the directory: a broken directory (config missing) makes every `git` fail with exit 127 ([passthrough P4](passthrough-1.md)); a missing directory is skipped by `PATH` search, so plain Git is found [inferred].

### Undo enrollment (step 4 has run; the repository is enrolled and `enabled` now)

Because the repository is `enabled`, nothing stands between the shim and the clone path once the fish line is in. To make the shim hand every create to plain Git again, run `treepool pause` first.

```sh
treepool pause                       # inside the repository; next create goes to plain Git, nothing deleted
treepool release --purge --yes       # inside the repository; removes only /Users/dsteele/repos/treepool/.git/treepool/
```

(`release --purge --yes` is the one-step form; a plain `release` followed by `--purge` fails, [pass 1 m1](pass-1.md).) Worktrees and the repository are never deleted by either.

### Stop the service

```sh
treepool service stop      # for the default location (the one `treepool service start` with no --dir uses)
pgrep -fl treepoold        # prints nothing when it is gone
```

The service is a plain background process, not a login item or a launchd job; it also ends at a restart of the Mac. Stopping it leaves its files in `~/Library/Application Support/Treepool/`; `rm -r` that directory to remove them. With the service stopped and a repository still `enabled`, the shim still takes the clone path (alpha guide); pause or release first if you want plain Git only.

### Remove everything this prep installed

```sh
rm -r /Users/dsteele/.tadpole
```

Do this only after the fish line is gone and the service is stopped.

## When it is safe for the owner to restart Agent Orchestrator

Restart Orchestrator only when **all** of these hold. They are conditions, not a decision; the order says not to restart anything, so none of this was done.

1. **The owner has accepted D1 and F3 to F5** (done, 2026-12-08), step 4 has run (done) and the repository has been **resumed** (done, marker `enabled`), so creates through the shim take the clone path once the shim is on a `PATH`. The earlier paused phase was historical.
2. **No `git worktree add` is in flight** and no worker is mid-commit, mid-push or in the middle of a long Git operation. An interrupted clone-path create makes plain Git's retry fine in the tests (F6) but prints a different message. Let every running worker report, or pause them.
3. **The fish line is in and the restart is from a fish terminal**, then check there first: `type -a git` shows the shim first and `cat /Users/dsteele/.tadpole/shimbin/git-shim.conf` shows the Git you want. Orchestrator launched from the Dock or Finder, or any launcher that does not take the login shell's `PATH`, will not see the shim ([pass 1 M1](pass-1.md), [passthrough, not covered](passthrough-1.md#not-covered)); then `treepool coverage` shows `orchestrator  missed`. This is the one unproven link: whether Orchestrator's own `git` calls inherit that `PATH` [unverified].
4. **The service is running** (`treepool status`). The shim itself does not need it, but the registry and `inventory` do.
5. **The undo is at hand**, in a terminal that is not Orchestrator's: the `sed` line above, `treepool pause`, and `rm -r /Users/dsteele/.tadpole/shimbin` as the last resort. A missing or unreadable `git-shim.conf` makes every `git` in that shell exit 127 ([passthrough P4](passthrough-1.md)); the build staged at the time (`83306ac`) did not fail open, so do not move or edit `~/.tadpole/shimbin` while shells use it. **Superseded: see [Re-stage 2026-12-08](#re-stage-2026-12-08-1128-est-shim-rebuilt-from-cdea7d0-fail-open-shim-3-157).**
6. **Expect in Orchestrator's worktrees:** the Orchestrator argv (`-b <ao branch> <abs path> refs/remotes/origin/main`) is taken over by the clone path (f1), so those worktrees will look like f1 above: no `ORIG_HEAD`, no first `HEAD` reflog line, one extra `treepool-managed` file. `git worktree add` costs more than before ([passthrough F1](passthrough-1.md): the clone path was 5 to 8 times slower on small repositories); every other `git` call about +3 ms.

## What was left behind and what was not touched

- Left, by design: `/Users/dsteele/.tadpole/` (4 files, see step 2); the running service and its files in `~/Library/Application Support/Treepool/`; `/Users/dsteele/repos/treepool/.git/treepool/` (enrollment marker, `enabled`; it was `paused` for a short time during step 4, then resumed). Nothing else: the twins and the isolated service of step 3 were deleted and stopped.
- Not touched [measured]: `/Users/dsteele/repos/treepool` apart from `.git/treepool/` (same status, same worktree list and config except Orchestrator's own branch rename); the owner's `~/.gitconfig` (read only, copied for step 3); `~/.config/fish`; any `PATH`; launchd; Git config of any scope; no Orchestrator restart.

## Re-stage 2026-12-08 (11:28 EST): shim rebuilt from `cdea7d0` (fail-open, SHIM-3 [#157](https://github.com/dills122/treepool/pull/157))

Owner-approved, worker `treepool-136`. **This supersedes the shim hash `3add34c9…56c7` (`83306ac`, fails closed) and the line in the restart conditions above that says the build "does not yet fail open".** The older sections stay as the record of that run. No `PATH`, shell config, profile or Git config was touched, Agent Orchestrator was not restarted and nothing new was enrolled. Evidence is **[measured]**, run on this host from `origin/main` at `cdea7d0`.

| Item | Result |
|---|---|
| Build | `cargo build --release -p treepool-cli -p treepool-daemon -p treepool-git-shim`, finished in 23.46s |
| Install | `treepool shim install --dir /Users/dsteele/.tadpole/shimbin` from a shell with no shim directory (`type -a git`: `/usr/bin/git` only). `git-shim.conf`: `real_git = /usr/bin/git` (Apple Git 2.50.1), which is **not** the shim (`cmp` differs) |
| New shim sha256 | `7e209def…b71f` (`/Users/dsteele/.tadpole/shimbin/git`, equals the built `target/release/git`) |
| `treepool` / `treepoold` | unchanged by SHIM-3: sha256 `f01e5629…e2af` / `5dd3dad9…bc85`, byte-identical to the 83306ac build; copied again by temp file and rename |
| Service | `treepool service stop` (process 77036), then `treepool service start` with the new `treepoold` at the default location (process 50292). `treepool doctor`: service, protocol, registry, volumes, repositories, markers all `[ok]`; the two `[look]` lines are the 7 missed linked worktrees and "no shim on this terminal's PATH" (by design) |
| Live repo | still enrolled, marker `enabled`. `git status`, `git worktree list --porcelain` and `git config --local -l` are **byte-equal** before and after (no Orchestrator branch rename happened this time) |

**Fail-open proof**, on a throwaway copy of the shim directory only (`/tmp/dfp2/shimcopy`, first on `PATH`, deleted afterwards), in a throwaway repo. For each state, `git --version`, `git status` and `git worktree list` gave stdout, stderr and exit status **equal to plain `/usr/bin/git`**: exit 0, no extra output. States: config intact; `git-shim.conf` deleted; `real_git` pointing at a missing file; `real_git` pointing at the shim itself; `real_git` pointing at a symlink to the shim; config unreadable (mode 000). That is 18 of 18 equal. The old build (`83306ac`) worked with an intact config; in four of the other five states (config deleted, config unreadable, `real_git` at a missing file, `real_git` at the shim itself) every `git` exited 127 ([passthrough P4](passthrough-1.md) [measured]). The symlink state was not run on the old build.

**Pass-through smoke** (plain-Git twin A, shim twin B, tiny repo with an `origin`, `extensions.worktreeConfig=true`, B enrolled in an isolated service directory that was stopped afterwards): `git worktree add -b x <abs> refs/remotes/origin/main` printed `treepool-shim: created through the clone backend (explicit_commit)` in B. stdout, stderr and exit status equal A; status, HEAD, branch config, worktree config, `ls-files -s`, file bytes, `worktree list --porcelain` and `fsck --full` equal. The admin directory differs only by the already-known F4 (`ORIG_HEAD` missing) and F5 (`treepool-managed` extra). `treepool doctor --shim-dir` on the new shim: shim installed, shim first on PATH, real git `/usr/bin/git`, not the shim.

**Not covered:** the owner's fish `PATH` (the pin was taken from a worker shell, same caveat as step 2); a run through Agent Orchestrator itself; a clone-path create in the live repository (none was made).

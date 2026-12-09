# Tadpole savings demo

2026-12-06 · backlog item DEMO ([alpha lane](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md)) · crate [`crates/demo`](../crates/demo) · binary `tadpole-demo` <!-- legacy-name: the link target is a historical file whose name is kept -->

The owner asked to see the product work. `tadpole-demo` makes a disposable copy of a repository, creates worktrees two ways, and prints what each way cost in time and disk. Product name per the 2026-12-06 decision is **Tadpole**; the binary is `tadpole-demo` (see [brief](brief.md)).

## Run it

```sh
cargo run -p tadpole-demo --release -- <path-to-a-git-repository> --worktrees 5
```

Options:

| Option | Meaning |
|---|---|
| `<source-repo>` | Any non-bare Git repository you can read. Only read, never written. |
| `--worktrees N` | Worktrees per comparison. Default 5, at most 25. |
| `--keep` | Leave the worktrees for inspection. Prints the exact commands that remove them. Without it, everything is removed. |
| `--json` | Print the result as JSON instead of the table. |
| `--allow-dirty` | Copy `HEAD` even when tracked files have uncommitted changes. Without it the demo refuses, so a copy never surprises you. |
| `--no-image` | Do not make disk images; measure physical extents instead (see "How disk is measured"). |

Exit codes: 0 success with parity; 1 refusal, failure or a parity failure; 2 bad command line; 130 stopped by a signal (it cleans up first).

To try it with no repository of your own, build a throwaway one (about 3 MiB of small files):

```sh
D=$(mktemp -d) && cd "$D" && git init -q -b main repo && cd repo
git config user.email demo@example.invalid && git config user.name demo
mkdir src && for i in $(seq 1 400); do head -c 6000 /dev/urandom | base64 > src/f$i.txt; done
git add -A && git commit -qm init && cd - >/dev/null
cargo run -p tadpole-demo --release -- "$D/repo" --worktrees 3
```

## What it does

1. **Checks the source, read-only.** Refuses a path that is not a repository, a bare or shallow repository, a partial clone (sizing or copying it could make Git download missing objects into your repository; every Git child also runs with `GIT_NO_LAZY_FETCH=1`), a repository with no commit, one with an operation in progress (merge, rebase, cherry-pick, revert, bisect, an index lock) and uncommitted changes to tracked files (unless `--allow-dirty`). Git runs with no optional locks, so the source index is not refreshed.
2. **Checks space.** The checkout is sized from `HEAD`'s tree (every blob at its uncompressed size, rounded up to 4 KiB blocks, at least the size of the tracked files now present), because the copy is made from `HEAD`: a sparse checkout or a deleted file must not shrink the estimate. The demo refuses when the temp volume has less free space than twice the repository (object store plus checkout), or less than the plan needs: one full copy plus N full checkouts for one arm. Either arm can need that, because a request the clone backend declines is made by plain Git. With `--keep` both arms stay, so the plan reserves two. The message gives both numbers. The guard applies with and without disk images.
3. **Plain arm.** A fresh isolated APFS disk image (`hdiutil`, no privileges, the same mechanism as the conformance suite), `git clone --no-hardlinks` of the source into it, then N times `git worktree add -b`. Branch names are `demo-1`..`demo-N`, or `demo-run1-1`.. when the copy already has a local branch (or a branch directory) that would collide; both arms use the same names.
4. **Tadpole arm.** A second fresh image, the same copy, then N creations through `CloneBackend` (through the conformance crate's `CloneArm`). If the backend declines a request (a submodule, a transforming attribute, a volume that cannot clone) it creates nothing and plain Git makes that worktree, as the launcher would. The table says how many worktrees shared storage actually made and why the rest were declined, so a fallback can never pass for sharing.
5. **Parity.** The conformance oracle snapshots every worktree of both arms. For each pair it compares commit, branch, index, staged and unstaged diffs, `git status` and every file's bytes and mode. Disk allocation is the one field excluded: it is what the demo exists to change. Any difference is printed and the exit status is 1. If shared storage used more disk than plain Git the savings are negative and the table says "MORE disk"; the JSON `savings_bytes` and `savings_percent` are signed and `disk_difference` is `less`, `more` or `equal`.
6. **Cleans up.** Images are detached and deleted and scratch directories removed on every path: success, error, panic, and SIGINT, SIGTERM or SIGHUP (the run stops at the next step and cleans up). SIGKILL cannot be caught; a killed run can leave an image mounted, and `hdiutil info` shows it.

It installs nothing, edits no `PATH`, does not write Git configuration (every Git child runs with an empty environment, a scratch `HOME`, no global or system config and `core.fsmonitor=false`) and leaves no process running.

## How disk is measured

- **Default: free space of an isolated image.** Each arm lives on its own sparse APFS image. After the repository copy (and a flush) the demo reads free space; after the N worktrees it reads it again. The difference is the physical disk the worktrees and their Git bookkeeping cost. Nothing else writes to that image, so it is exact. This is the existing `IsolatedVolume` of the conformance crate.
- **Fallback: physical extents.** When no image can be made (or with `--no-image`) the demo sums the physical extents (`F_LOG2PHYS_EXT`, the 0.8 measure) the new worktrees added to the copy. This counts data blocks only, leaves out files it cannot map (reported as a count, so the figure is a lower bound) and is not free space. The table says which measure it used.
- **"What `du` adds up"** is each file's allocated size summed per worktree. Shared blocks are counted again for every file that references them, which is why `du` cannot show this saving.
- **Logical size** is the sum of file sizes of one worktree, outside `.git`.

## Sample run

[measured], one pass of the command above on a generated fixture (400 files of about 8 KiB each, random content, the script above), on a development machine whose 1-minute load average was **195**, so the timing rows say nothing about speed. The disk rows are free-space deltas of isolated images and are not sensitive to load. Debug build.

```text
Tadpole savings demo
Disposable copy only. Your repository was read, never changed.

Repository   400 tracked files, 3.1 MiB checked out, 3.3 MiB in .git
Worktrees    3 per comparison
Host load    195.1 (1-minute average)  HIGH: timings below are unreliable

                                         plain Git           Tadpole
                                         ---------           -------
Created by shared storage                      n/a            3 of 3
Creation time, median per worktree          785 ms           15.50 s
Creation time, total                        2.39 s           45.83 s
Logical size, per worktree                 3.1 MiB           3.1 MiB
What `du` adds up, per worktree            3.1 MiB           3.1 MiB
Disk used by all 3 worktrees              10.1 MiB         940.0 KiB
Disk used, per worktree                    3.4 MiB         313.3 KiB

Savings      90.9%  (9.2 MiB less disk for 3 worktrees)
             Disk figures are the exact free-space change of an isolated APFS disk image, one per arm, after the repository copy and before the worktrees.

Parity       PASS. All 3 worktrees match plain Git: same commit and branch, same index, empty git status, 400 files byte-equal with the same modes.
```

What this shows: three shared worktrees cost 940 KiB against 10.1 MiB for plain worktrees, and are identical to plain Git's. What it does not show: how fast creation is on a quiet machine. The run's own caveats say so; the committed timing evidence is [e1](gates/evidence/e1.md): on an unloaded machine, creation through the clone backend measured 5.1 to 5.7 times plain Git at 2,000 files of 2 KiB and 1.25 times at 20 large files. That is the known weakness of the small-file path, and the demo prints it every time rather than hide it.

## Caveats the demo prints

1. Every number is [measured] on this run, once, on this host. It is a demonstration, not a benchmark.
2. Creation with shared storage is currently slower than plain Git for repositories of many small files. The saving is disk, not creation time.
3. The saving covers files that stay identical to the main checkout. Edits, builds and new files take their own space, and shared space comes back only when the sharing worktrees are removed.
4. Only the last commit is copied. Ignored and untracked files, hooks and your Git configuration are not, so a real project with build output or installed dependencies will differ.
5. With the extents fallback, metadata is not counted and unmapped files make the figure a lower bound.

## `--keep`

`--keep` leaves both arms where they are and prints, per arm, the path and the command that removes it. For an image arm that is `hdiutil detach '<dir>/mnt' && rm -rf '<dir>'`; for the extents fallback `rm -rf '<dir>'`. A kept image stays mounted (and macOS keeps a helper process for it) until you run the command. Without `--keep` nothing is left.

## Tests

[`crates/demo/tests/demo.rs`](../crates/demo/tests/demo.rs) runs on a generated fixture only, never on a real repository: an image run (clone arm used on all N, parity, strictly less disk, source listing unchanged, no leftovers), the extents fallback, a submodule fixture (every worktree declined and reported, still correct), `--keep` and its printed cleanup commands, a stop request, and each refusal (not a repository, uncommitted changes, operation in progress, no commits). Image tests skip loudly when `hdiutil` cannot make an image, unless `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`. <!-- legacy-name: the link target is a historical file whose name is kept -->

## Open questions

- The demo uses `CloneArm` from the conformance crate as its one adapter to the backend. When D3c changes the typed create outcome, only `create_clone` in `crates/demo/src/arm.rs` and `CloneArm` itself need to follow.
- Whether the alpha build should ship this binary or fold it into the CLI (`tadpole demo`) is the owner's call; nothing here depends on it.

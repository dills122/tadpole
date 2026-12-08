# P0: a creation failed at the register step while the start point moved (2026-12-08)

Status: fixed in this change. Evidence labels: [measured], [inferred], [unverified].

## What happened

Orchestrator ran `git worktree add -b ao/treepool-159/root <path> refs/remotes/origin/main` through the shim (enrolled and enabled repository, service running). It failed with exit 128 and `Tadpole started creating the worktree … but it could not be completed (operation cfa6-18ef60addf1c93f0-0)`. The message gave no cause. It was the first failure in about 13 shim creations and did not repeat on retry.

Evidence kept before anything was touched (copied to a scratch directory, live repository read-only):

- The spool had one `failed` event, `no_space` false. The journal had `cfa6-… register intent` and nothing after it. The admin directory `.git/worktrees/treepool-159` and the worktree directory (only the `.git` pointer file) existed; the planned file list was in `ops/cfa6-…` (58 KB). [measured]
- The branch `ao/treepool-159/root` was created at `f88a9d8`. The repository's `refs/remotes/origin/main` reflog says a `git fetch` moved it from `dccaff1` to `f88a9d8` at epoch 1796761076, the same second as the spool's `failed` event (`at` 1796761076). [measured]

## Cause

[inferred, from the evidence above and reproduced below] The creation read `refs/remotes/origin/main` (`dccaff1`) while checking eligibility and planned its clone set for that commit. `git worktree add` then resolved the same name again, after the fetch moved it, and registered the worktree at `f88a9d8`. The check that follows registration (`registered HEAD is not the target`) failed, and the creation was left unfinished as `NeedsRecovery`. The process died (it exited with 128) leaving the journal at `register intent`.

Reproduced [measured], in a disposable enrolled repository on the same APFS volume, shim built from `origin/main` (7872f58), 8 concurrent `worktree add -b bN-i <path> refs/remotes/origin/main` per round, the debug build of the shim:

| other processes in the repository | creations | Tadpole 128 failures (before) | Tadpole 128 failures (after) |
|---|---|---|---|
| a loop moving `refs/remotes/origin/main` between two commits every 4 ms | 120 | 19 | 0 |
| a loop that pushes a new commit to the remote and runs `git fetch` | 120 | 119 | 0 |
| `gc --auto`, `maintenance run`, `pack-refs --all` | 96 | 0 | 0 |
| plain `git worktree add` into the same repository | 96 | 0 | 0 |
| `packed-refs.lock` held 20 ms, branch-ref locks held 30 ms then released for 100 ms | 96 | 0 | 0 |
| branch-ref locks on the new names held about 99% of the time (adversarial) | 96 | 2 | 7 (each with its cause; see below) |

Operation records left behind: 171 and 946 before (mover, fetch), 0 after. A fetch is not needed in the real case to be slow: any change of the start point between the two reads is enough.

In the adversarial lock row the registration retries (about 0.9 s in total) are exhausted because the lock is almost never free. Both builds then leave a recorded, unfinished creation. After one more creation in the repository the fixed build had 0 operation records, a clean `git fsck`, every listed worktree present and clean. The baseline build had 2 records and 2 worktrees still dirty at the same point, because it never settles on its own. (An earlier run of this scenario showed `badRefContent` in `fsck`; that was the test script deleting a lock file Git had taken, not Tadpole. The script was fixed to remove only its own files.)

Plain Git has its own race that this does not touch [measured]: with the same 8 concurrent creations and no other process, plain Git fails 72 of 120 times with `could not lock config file .git/config` while setting up tracking. Tadpole's registration is serialized, so the clone path itself did not hit it. Creations that Tadpole hands to plain Git (the delegation below) can.

## Fix

- A start point that moved during registration is now a lost race, not a fault: the registration is taken back and the request goes to plain Git (`Delegate(StartPointMoved)`, the same outcome as when the start point moved before registration). What is taken back is only what that registration made: the worktree directory, only if it holds nothing but Git's `.git` file (`git worktree remove --force`), and the branch it created, only if the branch still points where Git put it. Anything else found is left as found and the creation stays recorded as unfinished.
- Git's own transient refusals at registration (`cannot lock ref`, `Unable to create '….lock'`) are retried 3 times (60, 200 and 600 ms), only when the failed attempt left no directory, registration or branch. [measured] `git worktree add` leaves nothing behind when the branch ref is locked (exit 255), and a held `packed-refs.lock` does not stop it.
- The failure message and the spool's `failed` event now carry the cause: the Git command that failed, its exit status and the first lines it printed (at most 4 lines and 500 bytes, on one line). The backend keeps it in `<common>/treepool/failures/<op id>` (diagnostic only, never read to decide anything) and removes it when recovery settles the operation. `BackendError` is frozen, so the cause travels beside it: `CloneBackend::failure_cause(repo, op)`.
- Recovery on its own: the shim now settles unfinished creations (`CloneBackend::settle_unfinished`) before each creation in that repository, one directory read when there is nothing to settle. The service already does the same at start. `treepool doctor` has an `unfinished` line that names each half-made worktree, its cause and the command to have it settled now.

## What recovery does with the live state

The state left on 2026-12-08 (registered, empty worktree, `register intent` only) is the case `a_creation_killed_after_git_registered_but_before_register_was_done_is_finished` (kill with SIGKILL right after Git registered, in place and hidden, with and without a branch). Recovery finishes the creation: the worktree is completed from its own `HEAD`, becomes managed and clean, and `git worktree list` and `git fsck` agree. It removes nothing but Tadpole's own scaffolding and record. [measured] in that test; the live worktree 159 was not touched.

## Not covered

- The live repository's worktree 159 was not recovered or removed by this work. Recovery will finish it the next time the shim creates a worktree in that repository, or when the service restarts.
- Power loss, a full volume at this step and a Git other than Apple Git 2.50.1 were not exercised.

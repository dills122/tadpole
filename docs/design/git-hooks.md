> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

# Git hooks: letting repositories that have them share storage

2026-12-08 · worker W7-hooks, session treepool-187 · **Status: approved by the owner 2026-12-08 (D-H1 = yes); built 2026-12-08 in the shim lane (resolution `crates/core/src/clone/post_checkout.rs`, run by the shim handler; tests in `crates/git-shim/tests/clone_create.rs`, traces `hook`, `hookfail`, `hooks-path` flipped to the clone path)** (see [Owner decision](#7-owner-decision)). The text below was written as a proposal and is kept as written · request: the owner's "we need to look into how we can support repos with git hooks, they are way too common to not support" (relayed by the coordinating orchestrator, 2026-12-08) · issue [#183](https://github.com/dills122/tadpole/issues/183)

Labels follow the [charter](../swarm-charter.md) section 7: **[measured]** (a run in a disposable directory, described in section 8), **[inferred]** (read from code or docs, or a layout built by hand), **[unverified]**, **[PROPOSED]**. No product code was written or built. No source ids are added.

## 1. Result

- **Today only an enabled `post-checkout` hook sends a repository to plain Git.** Any other hook (pre-commit, post-merge, husky v8 with only a pre-commit file, `pre-commit install` with its default type) already clones [measured, rows B, D, G1]. Issue #183's title says "hooks"; the precise cause is `post-checkout` (section 2).
- **That one hook is common** because husky v9, lefthook, the pre-commit framework (when asked for the type), and git-lfs all install a `post-checkout` file, and husky v9 installs an executable one **in every repository, even when the user wrote no such hook** (the stub finds nothing and exits 0) [measured row E, layout [inferred]].
- **Recommended rule [PROPOSED], one of three considered:** keep the clone path for these repositories, and after the worktree is complete have the shim run the same `post-checkout` file Git would have run, in the new worktree, with Git's arguments and environment. A repository where we cannot tell which file Git would run still goes to plain Git before anything is created. A hook that fails keeps the worktree, as Git does, and the shim exits with the hook's status (section 5).
- **Owner decision needed (a safety call, section 7):** may Tadpole itself start a repository's `post-checkout` hook? Today it never starts user hook code; Git always does.

## 2. Why the gate refuses today

| Fact | Where | Label |
|---|---|---|
| The eligibility decision delegates when an enabled `post-checkout` exists: `if repo.enabled_hooks.iter().any(\|h\| h == POST_CHECKOUT)` | `crates/core/src/clone/eligibility.rs:248-250` | [inferred] code |
| It also delegates when the hooks directory cannot be read (`HooksUnresolved`) | `eligibility.rs:251-253` | [inferred] code |
| The module header states the reason: the clone flow registers with `--no-checkout`, and Git skips the hook then | `eligibility.rs:20-24` | [inferred] code |
| The registration command is `git worktree add --no-checkout` | `crates/core/src/clone/backend.rs:1189-1192` | [inferred] code |
| "Enabled" means an executable regular file (after symlinks), not `*.sample`, in the directory Git would use; a relative `core.hooksPath` is read from the top of **every** registered worktree because the request does not say which one Git was invoked in | `eligibility.rs:426-531` | [inferred] code, E26 [measured] in [e26.md](../gates/evidence/e26.md) |
| The only production caller of `CloneBackend::create` is the shim handler, in the caller's own process | `crates/git-shim/src/handler.rs:1-10, 442-447` | [inferred] code |
| `--no-checkout` registration skips `post-checkout`: confirmed again | row `--no-checkout` in section 3 | [measured] |
| In the owner's enrolled repositories every `worktree add` with a `post-checkout` hook was handed back (13 of 13) | [passthrough-1.md](../usability/passthrough-1.md) finding F2 | [measured] earlier |

## 3. What plain `git worktree add` does, per hook setup [measured]

Apple Git 2.50.1 on macOS, disposable repositories, global and system Git config off, `/usr/bin/git` called by path (the `git` on this machine's `PATH` is the shim). "Today" is the gate's answer by the code above.

| Row | Setup (how built) | Executable hooks Git would find | Plain add ran `post-checkout` | `--no-checkout` ran it | Today |
|---|---|---|---|---|---|
| A | plain scripts in `.git/hooks`: post-checkout, post-merge, pre-commit | all three | **yes**, 3 args, cwd = new worktree | no | Delegate |
| B | plain script, pre-commit only | pre-commit | no | no | **Clone** |
| C | `core.hooksPath=githooks`, tracked dir with post-checkout, pre-commit | both | **yes** | no | Delegate |
| D | husky v8 layout (`core.hooksPath=.husky`, only `.husky/pre-commit`) | pre-commit | no | no | **Clone** |
| D2 | same plus a user `.husky/post-checkout` | both | **yes** | no | Delegate |
| E | husky v9 layout (`core.hooksPath=.husky/_`, ignored generated stubs for six hook names, user script only `.husky/pre-commit`); layout built by hand from E0/E26 | six stubs incl. post-checkout | stub ran, **user script absent, nothing happened** | no | **Delegate, though inert** |
| E2 | E plus `.husky/post-checkout` user script | same | **yes**, user script ran with 3 args | no | Delegate |
| F | lefthook-style stub in `.git/hooks` that runs a `lefthook` binary (a fake logging binary; the real tool is not installed, layout [inferred]) | post-checkout, pre-commit | yes, the binary got `run post-checkout <null> <commit> 1` | no | Delegate |
| G1 | real `pre-commit` 4.5.1, default `pre-commit install` | pre-commit only | no | no | **Clone** |
| G2 | real `pre-commit install -t pre-commit -t post-checkout`, local `language: system` hook on the post-checkout stage | both | yes, the framework ran the hook with `PRE_COMMIT_FROM_REF=0000…` and `PRE_COMMIT_TO_REF=<commit>` | no | Delegate |
| LFS | not rebuilt: `git-lfs` is not installed. [e0.md](../gates/evidence/e0.md) section 2 measured a hand-written LFS hook (plain Git ran it) and the `filter=lfs` attribute, which delegates by itself under `TransformingAttributes` (`eligibility.rs:240-244`) | | | | Delegate (attribute first) |

What the setups share:

- **Arguments [measured, rows A, C, E2, F]:** `<null object id> <new HEAD commit> 1`, exactly three, the null id being 40 zeros in SHA-1 repositories (64 in SHA-256, [inferred]).
- **Working directory and environment [measured, probe I]:** the hook's cwd is the new worktree. `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE` are **unset**. Git adds `GIT_EXEC_PATH`, an empty `GIT_PREFIX`, and puts its exec directory first on `PATH`. [2026-12-10, [#630](https://github.com/dills122/tadpole/issues/630): `GIT_PREFIX` is empty only for an add given at the top of the worktree; from a subdirectory, directly or through `-C`, it is that directory's prefix with a trailing slash, what `git rev-parse --show-prefix` prints there [measured].] Everything else is the caller's environment. (The shim already adds `TREEPOOL_GIT_SHIM_ACTIVE=1` to every process Git starts, [passthrough-1.md](../usability/passthrough-1.md) P1.)
- **Output [measured, probe H]:** the hook's standard output goes to the command's **standard error**; standard output carries only `HEAD is now at …`.
- **Where hooks live [measured, probe 1]:** with `core.hooksPath` unset the directory is the **common** one, `<common>/hooks`, the same for every linked worktree (`git rev-parse --git-path hooks` from a linked worktree prints it; the worktree's own admin directory has no `hooks`). So rows A, B, F, G and LFS hooks are one shared set. With a relative `core.hooksPath` (C, D, E) the hooks are ordinary files **of a working tree**, and plain Git reads them from the worktree it was **invoked in**, not the new one (E26 [measured]). So husky v9's ignored `.husky/_` runs for an add made in the main checkout and not for an add made from a linked worktree that lacks it.
- **`git rev-parse --git-path hooks` resolves it the way `worktree add` does [measured]:** from a subdirectory it printed `../../.husky/_` (relative, from the top), with `-c core.hooksPath=/x/y` it printed `/x/y`, with `~/hk` it expanded the home directory, and with an empty `core.hooksPath` it printed `./` (the engine already treats the empty value as unresolved, `eligibility.rs:450`).
- **`git hook run post-checkout` from the new worktree is not a substitute [measured, probe L]:** for husky v9 it ran nothing, because `.husky/_` is ignored and absent in the new worktree. For a tracked directory (C) it ran the hook correctly. So the file has to be resolved from the invoking directory and run by us.

## 4. What our clone path skips or changes [measured, probe 1]

An emulation of the backend's Git steps (`worktree add --no-checkout`, `reset --soft`, `read-tree HEAD`, `checkout-index -f -a`, `update-index --refresh`, `worktree move`; it is not the product) in a repository where **every** hook name logs its call:

| Hook | Plain `worktree add --detach` | Clone-path steps |
|---|---|---|
| `post-checkout` | 1 call, as above | **0 calls** |
| `reference-transaction` | fires (several calls) | fires (several calls, some with the hidden directory as cwd and a `-hidden` admin name) |
| `post-index-change` | 1 call, args `1 0`, cwd = worktree | **2 calls**, args `1 0` then `0 1`, cwd = the hidden directory |
| `pre-commit`, `post-merge`, `post-commit`, `pre-push`, `commit-msg`, others | 0 | 0 |
| anything for `git worktree move` | n/a | 0 |

So `post-checkout` is the only commonly used hook whose behaviour we change. `post-index-change` and `reference-transaction` are rarely used and differ in call count and directory; that is filed separately (section 9), and the `post-index-change` difference is accepted and documented there (owner, 2026-12-09). The hidden directory name is the emulation's, not the product's layout, so the exact paths are [inferred] for the product.

Also [measured, probe H]: a failing hook (exit 7) in plain Git: `git worktree add -b` **exits 7**, the directory exists with the tracked files, the worktree is registered, the branch exists, `HEAD` is right, `git status` is clean. Git does not roll anything back.

## 5. Candidate rules

| | Rule | What it covers | Main risk |
|---|---|---|---|
| (a) | Allow hook repositories; after the worktree is complete, **run the same `post-checkout` file ourselves** with Git's arguments and environment | every setup in section 3, inert or not | we start user code; wrong file or environment = a hook silently skipped or run differently |
| (b) | Allow only when hooks are absent or **inert** (recognise husky v9 / lefthook stubs that do nothing) | only the inert subset (E, maybe F) | a wrong "inert" verdict silently skips a real hook; stub formats change with tool versions; LFS, real husky/lefthook hooks, pre-commit with the type stay delegated |
| (c) | Allow when there is no `post-checkout`, pass the rest through | what already clones (B, D, G1) | none new; this **is** today's rule, so it adds nothing |

**Recommendation: (a), with a pre-flight that falls back to plain Git.** It is the only one that gives plain-Git behaviour by construction for the whole population, including the inert husky v9 stub, and it needs no stub recognition. (b) trades the owner's "plain Git is the oracle" for a heuristic whose failure is invisible. (c) changes nothing.

### The rule, in full [PROPOSED]

1. **Before anything is created** (so nothing to undo): in the invoking directory, resolve the hooks directory with Git itself (`git rev-parse --git-path hooks`, honouring the `-c core.hooksPath` the shim already carries). If `<dir>/post-checkout` is an executable regular file after symlinks, remember its path; if it is absent, there is no hook. If the directory cannot be resolved or read, the repository is **bare**, the value is empty, or anything else is odd: **Delegate** as today. This replaces the "scan every registered worktree" over-approximation (`eligibility.rs:477-505`) with the exact file, which also stops over-delegating when only another worktree holds the hook.
2. **Create as today**: register, stage, publish, fill, refresh, move into place, `finish` (marker written, operation record removed). The hook never runs on an unfinished worktree.
3. **Then, in the shim process** (the caller's own environment, terminal and signals), run the remembered file: cwd = the final worktree path, arguments `<null id> <commit> 1`, the caller's environment plus `GIT_EXEC_PATH`, `GIT_PREFIX` (the invoking directory's `git rev-parse --show-prefix`, empty at the top; was always empty before #630), Git's exec directory first on `PATH`, and with `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE` removed; hook stdout to stderr; hook stderr inherited. Print `HEAD is now at …` first, as Git does. `--no-checkout` stays a delegation.
4. **Exit with the hook's exit status.** A hook killed by a signal is reported the way Git reports it (test against plain Git).
5. **Rollback rule: a failed hook does not roll anything back.** The worktree, the branch, the files and the managed marker stay, as in plain Git [measured]. Reason: by then the view is complete and valid; a hook may have done partial real work (an install, a generated file), and deleting it is worse and different from Git. If our own steps fail **before** `finish` the existing rules are unchanged (`NeedsRecovery`, nothing deleted by the operation) and the hook is **not** run, as Git would not run it either.
6. **Opt-in, default off.** The backend's `CreateOptions` default (used by every other caller, `backend.rs:883`, the recovery paths) keeps delegating on a `post-checkout`; only the shim handler, which can run a hook in the caller's process, turns it on. The daemon never runs a hook.

**Amended 2026-12-22 ([#905](https://github.com/dills122/tadpole/issues/905)).** Rule 1's invoking directory is not the only place our Git calls run. A checkout is *hidden-hook* when it has a `hook.*` setting, a different `core.hooksPath` or `core.fsmonitor` value than the caller, or (relative `core.hooksPath`) an executable `reference-transaction` or `post-index-change` file the caller's hooks directory lacks. (a) Registration runs in the main checkout: if that differs from the caller and is hidden-hook, the add goes to plain Git before anything is settled or created. (b) Settling an unfinished creation runs in its worktree without the command's `-c` options: if that Git would run a hook or file-system monitor there which the caller's would not, the shim leaves all unfinished operations for later and creates as usual, so one stuck record does not stop sharing. Under `-c core.hooksPath=/dev/null` neither read happens: that path keeps its bounded, no-follow `config.worktree` checks, which do not open included files, and delegates. Tests: `crates/git-shim/tests/hidden_hooks.rs`.

### Failure modes

| Failure | Effect | Mitigation |
|---|---|---|
| We pick a different file than Git would (relative path, subdirectory, linked-worktree invoker, `-c` override, `~`) | a hook skipped or the wrong one run | resolve with `git rev-parse --git-path hooks` from the invoking cwd [measured to match]; the eight relative variants of E26 become tests; any doubt delegates before mutation |
| Environment differs (PATH, `GIT_*`) | hook behaves differently, e.g. husky cannot find `node` | copy the measured differences exactly; env-diff test against plain Git; the only allowed difference is `TREEPOOL_GIT_SHIM_ACTIVE` (already true in passthrough) |
| Hook is slow or interactive | the add waits, as with Git | none needed; parity. Signal forwarding as for the existing `signals` parity cases |
| Hook fails | exit status = hook's; worktree kept | rule 5 |
| Process dies while the hook runs | complete, managed worktree left, the hook may be half done | same as Git; recovery has nothing to do because `finish` ran first [inferred, test below] |
| Hook edits files in place | files came from clones, so edits do not touch the source checkout | [inferred]; covered by a test that edits a cloned file and checks the source |
| Hook calls `git` through `PATH` | treated as a nested call, not taken over | the existing guard variable [passthrough-1.md](../usability/passthrough-1.md) P1 |
| `post-index-change` / `reference-transaction` observers see our sequence, not Git's | different call counts and cwd | rare; filed, not part of this rule |
| Hook behaviour we cannot reproduce on an unusual setup (SHA-256 id length, a hook that reads standard input) | difference | tests below; if one fails, delegate that case |

## 6. Test-first list

Plain Git is the oracle; each test compares the clone path with a plain-Git twin. The existing traces `crates/conformance/traces/parity/hook.toml` and `hookfail.toml` currently expect `delegate`; they become the first two tests by flipping to "clone path used, same observable result".

1. `hook.toml`: clone path decides Created; the hook log (`$PWD`, `$1`, `$2`, `$3`) equals the twin's; `git status` equal.
2. `hookfail.toml`: hook exits 9; shim exits 9; worktree exists and is registered, the branch exists, `status` clean, managed marker present, no operation record.
3. Output bytes: hook stdout appears on stderr only; stdout is `HEAD is now at …` only; both equal the twin's.
4. Environment: the hook's sorted environment equals the twin's except `TREEPOOL_GIT_SHIM_ACTIVE`.
5. Resolution matrix, hook ran iff plain Git ran it, same file: relative `core.hooksPath` (E26's eight variants), husky v9 inert stub (E) and with a user script (E2), husky v8 (D, D2), absolute path, `~/`, `-c core.hooksPath=…`, run from a subdirectory, run from a linked worktree with and without the hooks directory.
6. Still delegated **before mutation**, nothing created: bare repository, empty `core.hooksPath`, unreadable hooks directory, `--no-checkout`, `--force`.
7. Ordering: at hook start the worktree is complete (index clean, marker present); killing the shim during a sleeping hook leaves nothing for recovery to do (`recover_repo` reports no unfinished operation).
8. Signals: SIGINT and SIGTERM during a sleeping hook match the twin's exit and effect (extend the `signals` cases).
9. The pre-commit framework fixture (G2) runs the same hook with the same `PRE_COMMIT_FROM_REF` and `PRE_COMMIT_TO_REF`.
10. Sharing outcome for the headline case: husky v9 layout (E) now takes the clone path and shares storage.
11. A hook that edits a tracked file in place leaves the source checkout byte-identical.
12. Hook reading standard input, and a SHA-256 repository (zero-id length): run once against the twin; delegate that case if equal behaviour is not reached.
13. Default `CreateOptions` still delegates on an enabled `post-checkout` (recovery and `create_view` callers unchanged).

Real husky, lefthook and git-lfs binaries are **not installed** and no network installs are allowed here, so the tool layouts above are hand-built [inferred] and one real-tool smoke run each stays a manual step before release [unverified].

## 7. Owner decision

**Decided 2026-12-08 by the owner (D-H1 = yes), relayed by the coordinating orchestrator (session treepool-1); recorded in [brief.md](../brief.md).** Quote: "Yes, the shim may run a repo's post-checkout hook itself, queue it behind R1." The rule in section 5 is approved as recommended, including D-H2 (a failed hook keeps the worktree). The build is queued **behind the R1 rename** ([change request](../change-requests/r1-rename-to-tadpole.md)); no code has been written. The question and the alternative below are kept for the record.

- **D-H1 (needed):** may Tadpole start a repository's `post-checkout` hook itself, in the shim process, after creating the worktree (rule steps 1 to 6)? Recommended: **yes**. It is the same file, arguments and environment Git uses, run in the caller's own process; the alternative is that hook repositories get no sharing.
- **D-H2 (part of D-H1):** a failing hook keeps the worktree and returns the hook's status, as Git does (recommended), instead of removing what was built.
- **If the answer is no:** keep today's rule (c) and list "an enabled `post-checkout` hook" among the reasons for plain Git in `docs/alpha.md`, which is already the first half of #183's acceptance.

## 8. How this was measured

Throw-away repositories under `mktemp -d` directories (scripts and fixtures in separate directories, removed by their literal paths afterwards), `HOME` pointed into the fixture, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, author and committer set, `/usr/bin/git` by path. Four probe scripts: (1) a repository whose every hook name logs its name, arguments, cwd and `GIT_*` variables, run through plain `worktree add --detach`, `-b`, `--no-checkout` and the six-step clone emulation; (2) rows A to F; (3) the real `pre-commit` install (rows G1, G2), a failing post-checkout hook (exit 7), the hook environment against the caller's; (4) `git hook run` from a new worktree, and `rev-parse --git-path hooks` from a subdirectory, a linked worktree, `-c core.hooksPath` absolute, `~` and empty. One run each, nothing timed. The scripts are not kept in the repository (they are scratch material under the charter); section 3 and 4 list what each produced.

Not covered: Linux; real husky, lefthook and git-lfs binaries; a product run of the shim (not built here); hooks reading standard input; SHA-256 repositories; worktrees created by anything other than the shim (none exists in production today, section 2).

## 9. Filed separately

- [#293](https://github.com/dills122/tadpole/issues/293): the clone path calls `post-index-change` twice and with the hidden directory as cwd, and `reference-transaction` observers see the hidden path; low priority, no known tool depends on it. **Accepted, documented (owner, 2026-12-09, answer 18 "accept and document"; [brief](../brief.md#2026-12-09-and-2026-12-10-owner-answers)):** the clone path runs `post-index-change` twice (arguments `1 0`, then `0 1`) with the hidden directory as its working directory, where plain Git runs it once in the new worktree; this is a known difference, not a bug to fix before the first release. The row in section 4 is the measurement [measured, probe 1]; the exact paths are [inferred] for the product. Who is affected: only a tool that installs a `post-index-change` hook and counts or orders its calls; no known tool does.
- [#294](https://github.com/dills122/tadpole/issues/294): the eligibility scan reads a relative `core.hooksPath` in every registered worktree and over-delegates when only another worktree holds the hook; rule step 1 removes this once the invoking directory is passed in.

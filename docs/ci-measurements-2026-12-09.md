# CI stability: measurements and proposals (2026-12-09)

2026-12-09 · worker session 233 (stabilize-ci), on the owner's strict request relayed by the orchestrator ("CI must be stable, PR runs fast, main CI must work, no flaky results, no queue jam"). The request is recorded in [brief.md](brief.md). What changed in the workflow is in [ci.md](ci.md#the-two-verdicts-2026-12-09); this page holds the evidence and the proposals that need the owner.

**Labels.** [measured] = read from `gh run list` / `gh api .../jobs` / job logs of this repository on 2026-12-09. [modeled] = arithmetic on measured numbers. [unverified] = not checked. Window: the last 80 `CI` runs on `main` (run numbers 664 to 885, 03:37 to 18:23 UTC, about 15 hours) and the last 60 pull request runs. Raw JSON and logs were kept in a scratch directory, not in Git.

## 1. Pull request runs: already fast

[measured] 57 completed PR runs: wall time (created to updated) median **41 s**, p90 50 s, minimum 21 s; one outlier of 5424 s (a run that was held, not a slow job). A PR runs `changes`, `fmt` and `check` on ubuntu only; the macOS jobs are skipped unless the PR has the label `run-mac`. The target "well under 5 minutes, ubuntu only" is already met, so this change touches nothing here.

What a PR does **not** do is run any Rust test. Every Rust crate uses macOS-only calls (`libc::renameatx_np`, `RENAME_SWAP`, `F_FULLFSYNC` in `crates/core/src/clone/`, `journal.rs`), so the workspace does not compile on Linux [inferred from `grep`; a Linux build was not tried, nothing was installed]. "Move every test that does not need macOS to ubuntu" therefore has no tests to move today: porting the clone engine to build on Linux is a code change, not a CI change, and is listed under proposals (P3).

## 2. Main pushes: what went wrong

[measured] 80 `CI` runs on `main`, by outcome of the final attempt:

| Outcome | Runs | Notes |
| --- | --- | --- |
| success, docs-only (no macOS job) | 17 | wall 19 to 30 s, median 23 s |
| success, full macOS | 14 | wall median **1448 s (24 min)**, p90 1957 s, max 2225 s |
| failure | 40 | see the cause table |
| cancelled (replaced by a newer push) | 8 | run wall 105 to 225 s; the macOS jobs were cancelled after 8 to 100 s with zero steps; correct behaviour of the 2026-12-09 coalescing |
| still running when read | 2 | |

Where the 24 minutes go [measured, 53 `rust` jobs that started]: waiting for a runner (job created to started, this includes waiting in the coalescing group behind the previous push) median **604 s**, p90 1188 s, max 1558 s; running 756 s warm, median 1095 s, max 1189 s over 17 successful runs. `swift`: wait median 469 s, p90 1140 s; run median 251 s, max 313 s over 49 successful runs. So more than 40% of a main run is waiting, and the longest wait is the previous main job in the same group.

Inside one warm `rust` job (run 48241687844, job 148090119333, one successful run read in full) [measured]: setup 13 s; clippy, build and tier-table check 26 s; tier `fast` 4 min 8 s; tier `clone` 5 min 0 s; tier `extended` 2 min 48 s; total 12 min 36 s.

### Failure causes (the 36 failed `rust` jobs and 5 failed `swift` jobs, all attempts)

| Cause | Jobs | Real or infra | Status |
| --- | --- | --- | --- |
| `naming` guard (`no_tracked_file_carries_the_old_name...`, `the_old_name_strings_inside_the_binaries...`) | 26 `rust` | **Real**: docs text that tripped the rule, and a build-layout dependence in the test | Fixed in #456; a PR never ran it, so each bad merge reached `main` first |
| `error[E0599]` in `sha1`/`sha2` use (core did not compile) | 1 `rust`, 2 `swift` (RealDaemon builds the daemon) | **Real**: a merge that did not compile | [inferred] fixed on `main` by a later merge |
| `bind_replaces_a_stale_socket...` (2), `a_real_attached_image_is_ejected...` (2), `reconcile` tests (3), `with_no_holder_the_freed_claim_is_confirmed`, `the_sampler_sees_a_cpu_burner...` | 9 `rust` | **Environment flakes** (runner disk, hdiutil, CPU speed) | Addressed by #460, #461, #464, #467; see [ci-flake-audit.md](ci-flake-audit.md). [unverified] that no new one appears: needs 20 straight green pushes |
| `RefreshCoalescerTests` (burst count 4 or 5, limit 3) | 3 `swift` | **Timing flake** (a test of a burst against a window) | Not fixed here: test source, left to the TEST-PRUNE worker |
| macOS job cancelled with zero steps after 902 to 1640 s | 12 `rust`, 11 `swift` cancelled jobs, of which 8 runs were superseded pushes (15 to 100 s) and 4 runs (841, 858, 864, 873) waited 15 to 27 min and were never given a runner | **Infra** (pool starvation) | Retried once by `ci-retry.yml`; run 841 needed 3 attempts |

[measured] So of 41 failed jobs, 29 were real code or rule problems that a macOS run **before the merge** would have caught (26 `naming`, 1 compile error and its 2 `swift` follow-ons), 12 were environment or timing flakes already addressed, and the infra problem shows as cancellations and 15 to 27 minute waits, not as red tests. The single largest lever on "main is red" is therefore not a faster macOS tier, it is running the macOS fast tier **before** merge on a code PR (proposal P1).

## 3. What this change does

All in one PR (see [ci.md](ci.md#the-two-verdicts-2026-12-09)):

1. `check` is now the **ubuntu verdict** only: `changes` + `fmt`. It no longer waits for a macOS runner, so it is final about 20 to 40 s after the push on every event. [measured before: on a full main run it waited a median 24 min.]
2. A new job `mac` is the **macOS verdict**. A superseded commit is still cancelled, never red. A job that never got a runner is red on attempt 1 (so `ci-retry.yml` retries it once) and **INFRA** on attempt 2 or later: the job exits 0 with a warning and a run summary that says the macOS tests did not run. A job cancelled after a step started (a timeout) is a real result and stays red.
3. `release.yml` no longer takes `check` alone as proof: it also requires the newest `rust` and `swift` check runs of the tagged commit to be `success` or `skipped` and the newest `mac` check run to be `success` (`scripts/ci-mac-gate.sh`), so an INFRA or superseded commit cannot be released.
4. Bounded waits: `rust` `timeout-minutes` 45 to 30 (slowest cold successful run 1189 s), `swift` 30 to 15 (slowest 313 s). GitHub itself gives up on an unassigned macOS job after about 15 min (902 s measured, four times); that bound is not configurable from the workflow.
5. Tried and removed: a cargo cache restore in `swift` (dispatch run 48377004522: cache hit, `swift` 4 min 17 s against a 4 min 11 s median, plus about 21 s of extra steps). Live check of the rest on that run: `check` was green 43 s after the start while `rust` and `swift` ran for 6 min, and `mac` went red (not `check`) when `rust` failed on the old-name guard line that #470 fixes.
6. Not changed, on purpose: the `extended` tier stays on a push to `main`. It is 2 min 48 s of 12 min 36 s and includes `prune`, `swarm` and `demo`, which exercise removal and recovery behaviour; moving them to nightly would weaken the main gate for a 22% saving. `measure` is already nightly-only.

Tests: `scripts/test-ci-changes.sh` (189 ok lines: the `mac` matrix, 9 INFRA cases with a stub `gh`, 10 ubuntu-verdict cases), `scripts/test-ci-retry.sh` (retry decision with `mac`, 11 release-gate cases), `scripts/test-ci-flake-report.sh`. They run in the `changes` job.

### Incident: the tip of `main` lost its macOS jobs to an older commit (run 885, 58242bd, 18:21 UTC)

[measured] Run 885 (the tip) had its `rust` and `swift` cancelled 77 s after the push, zero steps, no runner, with no newer push. The job annotation says: "Canceling since a higher priority waiting request for ci-mac-rust-main exists". The cause is the job-level concurrency group added on 2026-12-09, which keeps the newest **arrival**, not the newest commit: run 878 (an older commit, c78288f) had a `changes` job that took 2 min 46 s (18:20:19 to 18:23:05), so its `rust`/`swift` reached the group at 18:23:06, after the tip's at 18:21:49, and cancelled the tip's pending jobs. Runs 879, 880, 881 and 883 were replaced the normal way (by a newer arrival). Run 885's `check` then failed ("starved"), because no newer run existed to count as the superseder, and the run ended `cancelled`, not `failure`, so `ci-retry.yml` (which looked only at `failure`) never retried. Result: **no verdict on the tip**.

Fixes in this PR:
1. `changes` runs `scripts/ci-newer-slot.sh`: if a newer push's `rust`/`swift` job is already in the group, this (older) run does not ask for the slot; its job is skipped and `mac` reports it superseded (cancels its own run, never green). So an older run can no longer take the slot from the tip.
2. `ci-retry.yml` also looks at runs that ended `cancelled`; `scripts/ci-retry-decision.sh` still retries only when the non-success jobs are macOS jobs cancelled before a step plus a failed `mac`. [measured] `gh run rerun --failed` works on such a run: run 885 was re-run that way (attempt 2) at the time of writing.
3. The release gate also requires the newest `mac` check run to be `success`, because a superseded commit has `rust`/`swift` skipped.

Residual risk [unverified]: if the newer run's `rust` job does not exist yet when an older run's `changes` finishes (the older arrives first), the older one asks for the slot and the newer one then correctly replaces it; the evidence is only missing in that order, which is harmless.

## 4. Required checks: what exists

[measured 2026-12-09] `gh api repos/dills122/tadpole/rulesets` shows one ruleset, `main`, active, no bypass actors, with exactly three rules: `deletion`, `non_fast_forward`, `required_signatures`. There is **no** `required_status_checks` rule and no classic branch protection (404). So no stale required check (no "Analyze", no `rust`, no `swift`) can block a merge today; the merge gate is the orchestrator's merge rule, not GitHub's.

Stale pieces that are not required checks but still run or show:

| Item | State [measured] | Proposal |
| --- | --- | --- |
| Workflow `CodeQL` (`dynamic/github-code-scanning/codeql`, id 447012213) | state `active`, last runs 2026-12-09 15:22 to 15:53 UTC on PRs #447, #455, #456, three cancelled and one failed; Code scanning default setup reports `not-configured` | Owner setting change: disable the workflow, `gh workflow disable 447012213`, or Settings, Code security, Code scanning, set Default setup off. Nothing in the repository defines it |
| `CI retry` and `CI flake report` | each fires on every completed `CI` run on `main` and is skipped by its `if` in most cases (they show as `skipped` check runs on every commit) | Not changed: GitHub has no trigger filter on the conclusion. Cosmetic only |
| Scheduled nightly | [measured] one `schedule` run exists, 2026-12-08 18:25 UTC, cancelled; no run at 06:17 UTC on 2026-12-09 | Open question for the owner: GitHub can drop scheduled runs on a quiet repository; the nightly (`measure` tier) has not completed once. Start it by hand once (`gh workflow run ci.yml --ref main`) to prove it |

### Exact ruleset change to propose (the owner makes it; this worker changed no setting)

If the owner wants GitHub, not only the orchestrator, to refuse a red PR, add to the ruleset `main` a rule (Settings, Rules, Rulesets, `main`, "Require status checks to pass"):

```json
{
  "type": "required_status_checks",
  "parameters": {
    "strict_required_status_checks_policy": false,
    "required_status_checks": [
      { "context": "check", "integration_id": 15368 }
    ]
  }
}
```

`15368` is the GitHub Actions app id [unverified: from memory, confirm in the UI, which fills it in]. Require **only `check`** (the ubuntu verdict, final in under a minute). Do **not** require `mac`, `rust` or `swift`: a starved macOS pool would then block every merge, the situation of 2026-12-08. Keep "Require branches to be up to date" off (`strict_required_status_checks_policy: false`), or each merge forces every other PR to rebase and re-run.

## 5. Proposals that need the owner

**P1. Run the macOS fast tier before merge on code PRs (recommended).** 26 of the 41 failed jobs were deterministic rule or compile failures that only ran after the merge. The label `run-mac` already does this by hand. Proposal: the orchestrator adds `run-mac` to every PR that changes `crates/` or `app/` before merging, and merges when `check` is green and `mac` is green **or INFRA** (a starved pool never blocks, as the owner asked). Cost [modeled]: a PR `rust` job runs `fast` (about 5 min warm, plus clippy) or `fast` + `clone` (about 10 min); at 6 workers and, say, 20 PR pushes a day that is 100 to 200 free macOS minutes a day and more load on the same starved pool, so it can delay `main`'s own job. Not made automatic by this change because it moves load onto the scarce pool; the owner decides.

**P2. Paid or larger macOS runner for `main` only, if P1 plus this change do not make `mac` reliable.** [unverified, from GitHub's pricing pages and a 2023 announcement; the figures disagree between versions of the page, so read the live page before deciding] larger macOS runners cost roughly **$0.08 to $0.16 per minute** and are available only to organizations on a Team or Enterprise Cloud plan, not to a personal account. [modeled] One main `rust` + `swift` run is about 16 min of runner time (12.6 + 4.2). At 20 code pushes a day (the coalescing means fewer runs) that is 320 minutes a day, about **$26 to $51 a day, $800 to $1500 a month**, plus the Team seat price and moving the repository into an organization. A larger runner is a different pool with its own capacity, so it would remove the starvation, not the 12 minutes of tests. Current standard `macos-latest` minutes are free on a public repository [unverified]. AGENTS.md and [ci.md](ci.md#the-flow-2026-12-08) say paid runners, third-party actions and a self-hosted runner are not allowed; this is a proposal for the owner to lift that for `main` only, not a change. Recommendation: do not spend until one full week of `mac` results under this change shows INFRA outcomes still above, say, 1 in 10 runs.

**P3. Linux build of the platform-independent crates.** Needs the clone engine's macOS calls behind a `cfg` seam; that is a code and design change (frozen-file questions), not a CI change. Only after it would "run the rust fast tier on ubuntu" mean anything. Filed as an issue rather than done here.

**P4. Release verification runs the heavy tiers.** Release verify now requires green macOS jobs on the tagged commit (item 3 above). Running `extended` and `measure` again at release time needs a macOS build job in `release.yml` that I could not exercise without publishing; left as a proposal.

## 6. Before and after

| | Before [measured] | After [expected, [unverified] until runs on `main`] |
| --- | --- | --- |
| PR run, wall | median 41 s, p90 50 s | unchanged |
| `check` on a code push to `main` | final when the slowest macOS job ends: median 24 min, up to 37 min, red when a runner starved | final in about 25 to 40 s: ubuntu only |
| macOS verdict on `main` | folded into `check` | `mac`: green, red, or INFRA with a message; a retry once for a starved job |
| Starved macOS job | `check` red for ever after one retry | attempt 2: INFRA, run summary says the tests did not run; release refuses the commit |
| Release gate | `check` | `check` + newest `rust`/`swift` check runs green |
| `rust` / `swift` timeout | 45 / 30 min | 30 / 15 min |
| Main macOS run time | 12.6 min warm (3 tiers) | unchanged (no tier moved, no cache change) |

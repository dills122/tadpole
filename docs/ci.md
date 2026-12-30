# CI pipeline

One workflow, `.github/workflows/ci.yml`, runs on every pull request to `main`, every push to `main`, a nightly schedule and a manual start; two small companion workflows run after it on `main`: `.github/workflows/ci-retry.yml` retries a starved macOS job once, and `.github/workflows/ci-flake-report.yml` records a job that failed and then passed on a re-run (#459, "Flake report"). `scripts/check.sh` is the single source of truth for what is checked; CI calls its subcommands.

**2026-12-09 (owner strict request: stable CI, fast PRs, main must work, no queue jam):** `check` is now the **ubuntu verdict** only and a new job `mac` carries the macOS verdict, including an INFRA outcome for a starved runner; see "The two verdicts" next. Evidence and proposals that need the owner (a macOS run on code PRs, a paid runner, the exact ruleset change): [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md). Where an older section below says `check` waits for or aggregates the macOS jobs, "The two verdicts" wins.

**2026-12-09 (owner decision, option B):** the macOS tier only reports; see "The macOS report".

**Current flow (owner-approved 2026-12-06 "apply it", re-confirmed 2026-12-08 "yes, fix the CI flow with a one-hour cap"):** a pull request runs only cheap ubuntu jobs and no macOS job is required on it; the macOS jobs run on `main`, nightly, on a manual start and on a PR that carries the label `run-mac`. **2026-12-09 (owner request, "get PR runs back to LIGHT"):** the macOS jobs are coalesced on a push to `main`, see "Coalescing the macOS jobs on a push to main" below. See "The flow" next. Everything below that describes macOS jobs on every PR is the earlier design, kept for the measurements, and is superseded where it disagrees with "The flow".

## The two verdicts (2026-12-09)

**Why.** [measured, [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md)] On `main` the old `check` waited for both macOS jobs: its commit status was final after a median 24 min (p90 33 min, max 37) and was red whenever a runner starved, though nothing was wrong with the code. A pull request run already takes a median 41 s.

| Job | Runner | Needs | Green means | Final after |
| --- | --- | --- | --- | --- |
| `check` | ubuntu | `changes`, `fmt` | `changes` succeeded and `fmt` is `success` when the `code` flag is true, `skipped` when it is false. **Nothing about macOS.** This is the status to require in a ruleset. | about 25 to 40 s |
| `mac` | ubuntu | `changes`, `rust`, `swift` | each macOS gate is `success` when required (flag true and `mac` true) and `skipped` when not; or the commit was superseded (cancelled, below); or INFRA (below) | when the macOS jobs end |

`rust` and `swift` are unchanged except for their timeouts (30 and 15 min, from the measured runs; `swift` is 25 min since 2026-12-26, [#1053](https://github.com/dills122/tadpole/issues/1053)). The `mac` job only reads their results; a starved or slow macOS runner cannot hold `check` back.

**What `mac` reports for a macOS job.**

| Result of the job | `mac` | Why |
| --- | --- | --- |
| `success`, or `skipped` when not required | green | |
| `failure` | red | a test result |
| `cancelled` after a step started (its timeout, a hand cancel) | red, never retried | a real result |
| `cancelled` with zero steps, a newer push to `main` took the job's slot in its concurrency group (positive evidence from the runs API) | cancels its own run, red if the cancel fails | superseded: the commit shows cancelled, `ci-retry.yml` ignores it |
| `cancelled` with zero steps, attempt 1 | red | starved: `ci-retry.yml` re-runs the cancelled jobs once |
| `cancelled` with zero steps, attempt 2 or later | **green with a warning `INFRA` and a run summary "macOS tier: INFRA (not run)"** | the runner pool gave no runner twice. Not a test failure and not a pass: the tests did **not** run |
| jobs API unreadable, any other doubt | red | fail closed |

**INFRA never releases.** `release.yml`'s `verify` job requires `check` green **and** the newest `rust` and `swift` check runs of the tagged commit to be `success` or `skipped` **and** the newest `mac` check run to be `success` (`scripts/ci-mac-gate.sh`). `scripts/release-local.sh --publish-draft` applies the same gate (it fetches the check runs first and refuses when GitHub cannot be asked). An INFRA commit has `rust`/`swift` `cancelled`; a superseded one has `mac` `cancelled`; so the release stops with "start CI again on it". The merge rule below uses `check`; whether a PR also waits for `mac` is the orchestrator's rule (proposal P1 in the measurements page).

**An older run cannot take the tip's slot (2026-12-09, run 885).** The job-level group keeps the newest *arrival*. An older run whose `changes` job was slow used to reach the group after the tip and cancel the tip's pending macOS jobs; the tip had no verdict and its run ended `cancelled`, which `ci-retry.yml` ignored. Now `changes` runs `scripts/ci-newer-slot.sh` for `rust` and `swift` on a push to `main`: if a newer push's job of that name already exists (not skipped), the outputs `stale_rust` / `stale_swift` are true, that gate is skipped, and `mac` treats it as superseded (the table row above). `ci-retry.yml` now also looks at a run that ended `cancelled`. Details and the measured incident: [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md#incident-the-tip-of-main-lost-its-macos-jobs-to-an-older-commit-run-885-58242bd-1821-utc).

**Bounded waits.** `timeout-minutes` counts run time only, so it bounds a hang (`rust` 30, `swift` 25) but not the wait for a runner. GitHub cancels a macOS job that gets no runner after about 15 min (902 s, measured four times); that is the bound on the wait and it cannot be shortened from the workflow. A job pending in the push coalescing group waits at most for the one job running in front of it. Worst case is therefore about 30 + 15 min before `mac` is final; `check` never waits.

`scripts/test-ci-changes.sh` runs the real `Ubuntu verdict` and `Aggregate results` steps against matrices of results (a stub `gh` for the API calls); `scripts/test-ci-retry.sh` runs the retry decision and the release gate. Keep the step names and the `run: |` form.

## The macOS report (2026-12-09, owner decision, option B)

Owner decision, 2026-12-09, final: PR CI gets **no new jobs**. On `main` the macOS tier never decides a commit's verdict, and a real macOS failure is still seen.

- **What blocks:** only `check` (the ubuntu job: `changes` and `fmt`). A pull request runs `changes`, `fmt` and `check`; `rust`, `swift`, `mac` and `mac-report` are skipped on it unless it carries the `run-mac` label (then `rust`, `swift` and `mac` run as before; `mac-report` still never runs on a pull request).
- **What only reports:** the macOS tier (`rust`, `swift`) on a push to `main`, the nightly (06:17 UTC, every tier, so a break is found within a day) and a manual run. When `rust` or `swift` ends `failure` (it got a runner, started and failed), the ubuntu job `mac-report` opens the issue "macOS tier failing on main" (label `macos-tier-failing`) with the run link and which job failed, or adds one comment with the same when that issue is open. The failing test names are in the failed job's log.
- **What stays silent:** a starved, cancelled, superseded or skipped macOS job is INFRA (handled by `ci-retry.yml` and the `mac` job above), never an issue.
- **Closing:** a human closes the issue. Nothing closes it by itself, and a rare duplicate issue is accepted. `mac-report` is about 15 lines of `gh` in `ci.yml`, with no script, no concurrency group and no tier tracking, on purpose.
- **The release gate is unchanged and strict:** `scripts/ci-mac-gate.sh` and `release.yml` still need the newest `rust` and `swift` check runs of the tagged commit to be `success` or `skipped` and the newest `mac` check run to be `success`. No job uses `continue-on-error` (`scripts/test-ci-changes.sh` asserts it), so those three check runs still end red on a real macOS failure: they are not the verdict, only the release gate reads them. Hiding them would need a gate change, an owner decision. `ci-retry.yml` and the coalescing are unchanged.

## The flow (2026-12-08)

(2026-12-09: the `check` column below is the earlier single-aggregate design. Today `check` is the ubuntu part and `mac` is the macOS part, "The two verdicts".)

**Why.** [measured] GitHub's free macOS runner pool starves. On 2026-12-08 five approved PRs (#157, #222, #232, #251, #253) waited 15 to 50+ minutes with their macOS `rust` and `swift` jobs cancelled with zero steps, and the owner merged three by hand. Paid runners, third-party actions and a self-hosted runner are not allowed, so no PR can depend on a macOS job.

`changes` sets an output `mac`: `true` on every event except a pull request, and on a pull request only when it carries the label `run-mac`. The `rust` and `swift` jobs run only when their classifier flag is true **and** `mac` is true.

| Event | `changes` | `fmt` | `rust` / `swift` | `check` is green when |
| --- | --- | --- | --- | --- |
| Pull request, plain, docs-only | runs | skipped | skipped | `changes` succeeded and `fmt` skipped |
| Pull request, plain, code | runs | runs | **skipped** (`mac=false`) | `changes` and `fmt` succeeded and both macOS jobs skipped |
| Pull request with label `run-mac`, code | runs | runs | run if their flag is true (PR tiers: `fast`, plus `clone` on the clone path) | every required job succeeded; a flagged macOS job that failed, was cancelled or was skipped fails it |
| Push to `main` | runs | runs on code | run if their flag is true (a code push always sets both; a docs-only push sets neither); every tier. **Coalesced (2026-12-09): at most one `rust` and one `swift` running and one of each waiting; a newer push replaces the waiting one** | the same strict rule, except a commit whose macOS job was replaced by a newer push ends `cancelled`, "superseded by `<sha>`" (never green) |
| Nightly (`schedule`) | runs | runs | both run (the classifier fails closed on an unknown event); every tier | the same strict rule |
| Manual (`workflow_dispatch`, any ref) | runs | runs | both run; every tier | the same strict rule |

`check` is therefore strict on every event and has one rule: `changes` must succeed; each of `fmt`, `rust`, `swift` must be `success` when it is required and `skipped` when it is not; anything else (a failed, cancelled or missing job, a job that ran when it should not, a flag or `mac` that is not exactly `true` or `false`) fails it. `fmt` is required when the `code` flag is true. A macOS job is required when its flag is true and `mac` is true. `scripts/test-ci-changes.sh` runs the real step against a matrix of both cases.

### Coalescing the macOS jobs on a push to main (2026-12-09)

**Measured cause.** [measured 2026-12-09 from the last 150 workflow runs, `gh run list`] Pull request runs were already light: 61 runs, the `changes`, `fmt` and `check` jobs on ubuntu, under 1 minute each. The log-jam was the push to `main`: 35 `CI` push runs, each with the `rust` and `swift` jobs on macOS (26 ended `failure`, averaging 16 min, 9 `success`, averaging 10 min; none was cancelled). A push run had a concurrency group of its own (the run id, see below), so the swarm's many merges in a row each started a full macOS run and the runs queued behind each other on the scarce free macOS pool. They also starved other macOS work: the release signing job was dropped after 15 min ("not acquired by Runner of type hosted ... macOS arm64 capacity constraints"). `CI retry` ran 38 times in the same window (26 executed its job, 12 skipped), because it fires once for every completed `CI` run on `main`.

**Change.** Job-level `concurrency` on `rust` and on `swift` only, with `cancel-in-progress: false`:

| Event | `rust` group | `swift` group |
| --- | --- | --- |
| Push to `main` | `ci-mac-rust-main` | `ci-mac-swift-main` |
| Everything else (nightly, manual, PR with `run-mac`) | `ci-mac-rust-<run id>` | `ci-mac-swift-<run id>` |

- For a push to `main`, at most one `rust` job runs and at most one waits; the same for `swift`. A newer push **replaces** the waiting job (it is cancelled while pending, before it ever gets a runner) instead of queuing behind it, and waits for the running one to finish. The running job is never cancelled: the commit under test finishes. The two jobs have different groups on purpose: in one shared group `rust` and `swift` of the same run would replace each other.
- The cheap ubuntu jobs (`changes`, `fmt`, `check`) have no such group: they still run for every commit.
- Any other event gets a group of its own (the run id), so it is never coalesced: the nightly always runs every tier, a manual run always runs, and a PR with `run-mac` behaves as before (its superseded runs are still cancelled by the workflow-level group).
- A pull request run is **exactly as light as before**: `changes` sets `mac=false`, so `rust` and `swift` are skipped by their `if`, and a skipped job starts nothing. The jobs a plain PR run starts are `changes` (ubuntu), `fmt` (ubuntu, code changes only) and `check` (ubuntu); `scripts/test-ci-changes.sh` checks the job list of `ci.yml` (including `mac-report`, which never runs on a pull request) and that `rust` and `swift` still require `mac == 'true'`. The `run-mac` label behaves as before.

**Trade-off.** Not every intermediate `main` commit gets its own macOS run. When pushes arrive faster than a macOS run finishes (about 10 to 16 min), the commits between the running one and the newest are skipped by macOS: the running commit finishes, then the **latest** push always runs (it is the one waiting). The nightly still runs every tier on the tip of `main`. A regression that lands in a skipped commit is therefore found at the latest by the run of the newest commit that contains it, and a bisect over skipped commits needs the on-demand run below. [inferred] from the measured queue: with a 16 min run, a 1-hour burst of 12 merges needs about 4 macOS runs instead of 12.

**`check` for a superseded commit.** The commit's `check` is **not green and not red: it ends `cancelled`**, with the notice "superseded by `<newer sha>`" (one run of `CI` per commit, so the newer sha is the run that took the slot). It is never `success`, so a superseded commit cannot satisfy the release rule: `release.yml` verify requires a `success` check run named `check` from `github-actions` on the exact tagged commit, and `check` is `success` only when every required gate, the macOS jobs included, really passed. To release a superseded commit, first run the full suite on it (below). How it works, in the `Aggregate results` step of the `mac` job:

1. The strict rule is unchanged. A macOS job that did not end `success` still fails the step.
2. Only when the sole problem is a macOS job that is `cancelled`, the event is a push and the ref is `refs/heads/main`, the step asks the GitHub API for the newer `CI` push runs on `main` (the five newest, higher run number than this one) and their jobs. It treats the job as superseded only on **positive evidence**: a newer run whose job of the same name is not `skipped` (waiting, running or finished). A newer docs-only push skips its macOS jobs, so it never counts: those cancellations stay what they were, starvation or a manual cancel.
3. On positive evidence it calls `gh run cancel` for its own run and waits; the run ends `cancelled`. If the cancel does not land within 90 s, the step exits 1. If the API fails, there is no newer run, or anything else is wrong, the step exits 1 as before. **No path of the superseded branch exits 0.**
4. The `mac` job has `permissions: contents: read, actions: write` (needed for that one call; the job checks out nothing and runs no repository code). `CI retry` also has `actions: write`.

`scripts/test-ci-changes.sh` covers this branch with a stub `gh` (15 scenarios: replaced `rust`, replaced `swift`, both, a newer run that skipped one gate, a newer docs-only run, a failed job, an all-green run, no newer run, unreadable jobs, an API error, and the nightly, manual, `run-mac` and non-`main` cases), plus the stale-slot (`scripts/ci-newer-slot.sh`) and INFRA scenarios, and it checks the job list and groups of `ci.yml`.

**A full macOS run for a specific commit, on demand.** `gh workflow run ci.yml --ref <branch-or-tag>` (or "Run workflow" on the Actions page) runs every gate and every tier on that ref and reports a `check` on its commit. To test an intermediate commit of `main`, push a branch or tag at it and dispatch on that ref. Do not use "Re-run" on a superseded run: a re-run keeps the `push` event, enters the `main` group again and can replace the newer waiting run.

**Not verified without pushing to `main`.** The concurrency group semantics follow GitHub's documentation ("when a job is queued and another job of the group is in progress, the queued job is pending and any previously pending job of the group is cancelled"; [inferred] from the documentation, not re-fetched when this was written). [unverified] on this repository until the first burst of pushes after merge: (a) that a job skipped by its `if` does not take the group and so cannot replace a waiting job (a docs-only push after a code push); (b) that a pending job replaced by the group shows `cancelled` in the jobs API and the `needs` result of `check` is `cancelled`; (c) that `gh run cancel` from inside the `check` job ends that job `cancelled`; (d) that a push's jobs are listed by the jobs API while the newer run's `rust` waits. If (b) or (c) fail, the worst case is a red `check` on a superseded commit, which is today's behaviour, and `CI retry` may then re-queue it once; the first post-merge burst is the test.

### The `run-mac` label

Add the label `run-mac` to a PR that is risky for the macOS paths (clone path, volume handling, the app, `Cargo` changes). The label starts a new run of the PR that includes the macOS jobs (the workflow listens for the `labeled` event; any label added to a PR starts a run, which cancels the superseded one, so add labels sparingly while macOS jobs are running). The label exists in the repository (checked 2026-12-14: `gh label list -R dills122/tadpole --search run-mac`); the workflow does not create it, so on another repository or if it is deleted a PR without it simply runs the cheap jobs and nothing breaks. Create it once in the GitHub UI (or with `gh label create run-mac`) where it is missing. A PR with the label also gets the macOS jobs again on every later push.

### Run the macOS suite on a PR, by hand

- Add the label `run-mac` (the PR then also runs `rust`, `swift` and the `mac` verdict for this and later pushes), or
- start a manual run on the branch: `gh workflow run ci.yml --ref <branch>` (or "Run workflow" on the Actions page). This runs every gate and every test tier (more than a labelled PR gets), including the `extended` and `measure` tiers, and reports `check` and `mac` on the branch's commit; they are evidence next to the PR's own `check`, not a replacement for it.

### Merge rule

A PR merges when (a) its review is approved on the exact head, (b) `check` is green (the ubuntu verdict; add `run-mac` and read `mac` too when the change touches `crates/` or `app/`, see the measurements page), and (c) the author's PR body states the local evidence (`scripts/check.sh fast`, and any suite the change needs, with what it printed). The macOS suite then runs on `main` after the merge. **That `main` run must be green, or the author fixes forward the same day** (a failing `main` run is a bug in the merge, not noise). The orchestrator or owner adds `run-mac` before merging when a change is risky enough that it should not wait for `main`.

### Runner starvation retry (`ci-retry.yml`)

Only on `main` (pushes, nightly and manual runs on `main`; never on a pull request run). When a `CI` run ends in failure or `cancelled` on its first attempt, `.github/workflows/ci-retry.yml` reads the run's jobs and decides with `scripts/ci-retry-decision.sh`:

- it re-runs the failed jobs **once** (`gh run rerun --failed`, falling back to a full `gh run rerun` when a cancelled run refuses the failed-jobs form) only if every job that did not succeed is a `rust` or `swift` job that was cancelled **before it started a single step** (no step has a start time: the pool never gave it a runner), plus `mac` failing because of that (a red `check` is never part of it: that is a real result);
- a job that started and failed, or started and was then cancelled (for example by its timeout), is a real result: it is **never** retried and `check` stays red;
- any other non-successful job (`changes`, `fmt`) also stops the retry;
- the retry fires only for attempt 1, so there is at most one retry; a second starvation is reported by `mac` as INFRA ("The two verdicts"), not as a test failure.
- a macOS job that a newer push replaced in its concurrency group (2026-12-09) looks the same in the jobs API (cancelled, no step), but the `mac` job of that run cancels the run, so the run's conclusion is `cancelled`, not `failure`. `ci-retry.yml` now looks at cancelled runs too (2026-12-09, run 885), but a superseded run's `mac` is `cancelled`, which is neither a starved `rust`/`swift` job nor a `mac` `failure`, so `scripts/ci-retry-decision.sh` answers `no`: **superseded cancellations are never retried** (a retry would queue the old commit again and evict the newer waiting one). `scripts/test-ci-retry.sh` has the cases of that shape (rust or swift replaced and `mac` cancelled, answer `no`). (Superseded 2026-12-09: this bullet said the workflow's `if` skips a cancelled run; it now includes `cancelled`, and the decision script rejects it.)
- `CI retry` runs once for every completed `CI` run on `main` (38 runs in the last 150 workflow runs, [measured 2026-12-09]); 12 of them are skipped by the `if` at once, cost no runner and only appear in the list. GitHub offers no trigger filter on the conclusion, so the number of runs cannot be reduced without dropping the workflow; the number that execute its job falls with the coalescing (a superseded commit used to end red and be retried).

The workflow needs `actions: write` (the `mac` job in `ci.yml` has it too, for the one `gh run cancel` of a superseded commit), uses only the GitHub CLI already on the runner and no third-party action, and checks out the default branch, never the head of the run it judges. `scripts/test-ci-retry.sh` (cases on synthetic jobs-API output, plus the release gate) runs in the `changes` job. [unverified] against a real starved run: the first starved run on `main` after this lands is the test; the decision log is in the `retry starved macOS jobs` job.

### Flake report (`ci-flake-report.yml`, #459)

**Why.** A job that fails and then passes on a re-run ends green, so the failure was invisible: 27 of the last 40 `main` runs were red from environment-dependent tests and a re-run (or the automatic retry above) hid each one's cause.

**What.** When a `CI` run on `main` (push, nightly or manual) ends `success` on attempt 2 or later, `.github/workflows/ci-flake-report.yml` reads every earlier attempt, takes each job that was `failure` there and `success` in the final attempt (the aggregate `check` and `mac` jobs are left out: they fail only because another job did; a `cancelled` or `skipped` job is left out: that is starvation, not a flake), reads that job's failed log with `gh run view --attempt <k> --log-failed --job <id>`, and extracts the failing test names (`test <name> ... FAILED` for Rust, `Test Case '-[<Class> <test>]' failed` for Swift; a job whose log names no test is listed by job name with "no test named"). One row per job (job, tests, run id, failed attempt, commit) goes to the run's summary and to a comment on one standing issue, "CI flake log" (label `ci-flake-log`, created by the workflow when none is open). So the list of flaky tests, with run ids, is in one place.

**Limits.** It records; it does not fail anything and it does not retry. A flake that never gets a re-run (the run stays red, or a newer push replaces it) is not seen here: that is a red `main`, which is already visible. The workflow needs `issues: write` and `actions: read`, uses only the GitHub CLI on the runner and no third-party action, and checks out the default branch. `scripts/test-ci-flake-report.sh` (12 cases on synthetic jobs-API output and logs) runs in the `changes` job. [unverified] against a real re-run: the first `main` run that passes on attempt 2 after this lands is the test; the log-name parsing was checked on the Rust log lines of runs 48242543152 and 48242279760 only.

### Timeouts and concurrency

`rust` has `timeout-minutes: 30` (2026-12-09; was 45; the slowest successful run took 1189 s, median 1095 s) and `swift` 25 (2026-12-26, [#1053](https://github.com/dills122/tadpole/issues/1053); was 15 since 2026-12-09, when the slowest took 313 s, and 30 before that; passing runs on 2026-12-25 and 26 took 10.7 to 14.2 min). `timeout-minutes` limits time on a runner; whether GitHub also counts the queue wait against it is [unverified] (the measured cancellations at 15 to 25 min with zero steps look like the pool giving up, not like this limit), so both are sized to cover up to about 25 min of queue plus the run, and starvation is handled by the retry above. Pull request runs share one concurrency group per PR ref and cancel superseded runs. Every other run (push to `main`, nightly, manual) has a workflow-level group of its own (the run id), so the run as a whole is never cancelled and the cheap jobs run for every commit; one shared workflow-level group would cancel the queued older runs of `main` (GitHub keeps only the newest pending run per group). Since 2026-12-09 only the macOS jobs are coalesced, with job-level groups ("Coalescing the macOS jobs on a push to main").

### Not in the PR gate, on purpose

`clippy` and the build are not run on Linux: the workspace tests and the volume code need macOS and APFS, and whether the whole workspace even compiles on Linux is [unverified]. Adding a Linux compile check is a follow-up that needs a measured Linux build, not a guess.

The owner approved the split into the jobs below on 2026-12-06 (the only workflow change covered by that approval). On 2026-12-07 the orchestrator narrowed it to two macOS jobs after a finer split measured worse under runner contention (see the measurements below). Also on 2026-12-07 the owner approved path gating for the two macOS jobs (CI-3): the `swift` job runs only when Swift-relevant paths change and the `rust` job only when Rust-relevant paths change, see "Which gates a change needs" below. Moving the heavy disk-image suites off pull requests was a separate owner decision. The owner made it on 2026-12-07 (CI-5), in the owner's words "Yes that is what I'd prefer, so lets do that", after the orchestrator proposed tiering the CI: a pull request gets a fast gate, and the slow suites run on pushes to `main` and nightly. See "Test tiers" below. CI-5 supersedes CI-4 (PR #108, a main-push policy): pushes to `main` now skip docs-only changes and run every tier on any code change.

## Local entry point

| Command | Runs |
| --- | --- |
| `scripts/check.sh` or `scripts/check.sh all` | `fmt`, then `rust` with every test tier, then `swift`. The full check, unchanged for developers. |
| `scripts/check.sh fast` | The gate a pull request gets: `fmt`, clippy, a build of every target, the **fast** test tier, then `swift`. |
| `scripts/check.sh slow` | Only the slow test tiers (`clone` and `extended`). No `fmt`, clippy or `swift`. |
| `scripts/check.sh fmt` | `cargo fmt --check` |
| `scripts/check.sh rust [tier...]` | Clippy (when `fast` is selected), a build of every target, the tier-table check, then the named tiers (`fast`, `clone`, `extended`, `measure`; `slow` is `clone` plus `extended`; `all` is every tier, `measure` included; no argument is `all`). |
| `scripts/check.sh swift` | `swift build` in `app/` with the **warnings ratchet** (it touches the sources first so every warning prints, and fails if the number of warning sites in `app/Sources` is above `SWIFT_WARNING_BASELINE` in `scripts/lib-swift-warnings.sh`; swift-arch WP6, owner decision Q7, no new job: the `swift` job runs this script), then `swift test` |
| `scripts/check.sh tiers` | Builds every test target and checks that every test is in exactly one tier and that every library and binary is in the table (a missing one fails). |
| `scripts/check.sh pick-tiers <base> <head>` | Prints `fast` or `fast clone`: the tiers a pull request needs (CI uses this). |
| `scripts/check.sh scroll` | Manual pre-release scroll budgets on macOS (`swift test` at release with the budgets on, filtered to `ScrollCost`); outside `all` and `fast`. |

Plain `cargo test --workspace` is unchanged and still runs every test: nothing is `#[ignore]`d to make a tier, so a developer who never uses the script loses nothing.

## Jobs

The existing `changes` job runs [the worker build wrapper self-test](../scripts/test-heavy.sh) through `scripts/test-ci-tiers.sh`. It uses disposable locks and small commands to check contention, exit codes and signal cleanup without running a build.

| Job | Runner | Does | Runs when |
| --- | --- | --- | --- |
| `changes` | ubuntu | Runs `scripts/test-ci-changes.sh`, `scripts/test-ci-tiers.sh`, `scripts/test-ci-retry.sh` and `scripts/test-ci-flake-report.sh`, sets the `mac` output (see "The flow"), classifies the diff with `scripts/ci-changes.sh` into three flags (`code`, `rust`, `swift`), picks the test tiers with `scripts/check.sh pick-tiers`, and on a push to `main` asks `scripts/ci-newer-slot.sh` whether a newer push holds the macOS slot (outputs `stale_rust` / `stale_swift`). | always |
| `fmt` | ubuntu | `scripts/check.sh fmt` with the toolchain pinned in `rust-toolchain.toml`. | `code` flag (anything but a docs-only change) |
| `rust` | macOS | Only when `mac` is true. `scripts/check.sh rust <tiers>` (clippy, build, tier-table check, then the picked test tiers, one shared target directory) with `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` and `Swatinem/rust-cache` (restore on PRs, save on `main`). | `rust` flag, `mac` true, and `stale_rust` not true |
| `swift` | macOS | Only when `mac` is true. `scripts/check.sh swift`, after a SwiftPM package cache (Sparkle's binary artifact and checkout, keyed on `app/Package.resolved`; every run restores, only main saves) and a `swift package resolve` retried up to 3 times so one GitHub 502 does not fail the run (#589); a build or test failure is never retried; no cargo cache (a restore was tried and gained nothing, see the comment in `ci.yml`). | `swift` flag, `mac` true, and `stale_swift` not true |
| `check` | ubuntu | The ubuntu verdict: needs `changes` and `fmt` only, never a macOS job ("The two verdicts"). | always |
| `mac` | ubuntu | The macOS verdict: aggregates `rust` and `swift`, handles superseded and INFRA. | always |
| `mac-report` | ubuntu | On a `rust` or `swift` `failure`, opens or updates the issue "macOS tier failing on main" (label `macos-tier-failing`) with the run link. | `rust` or `swift` failed, on `main`, not a pull request |

The jobs run in parallel, so wall-clock is the slowest job (`rust`) instead of the sum. Only two macOS jobs are used on purpose: macOS runners are scarce and shared by every open PR, and each extra macOS job repeats checkout, toolchain install and a dependency build, so a finer split used more macOS minutes and waited longer (measured below). What this layout buys: docs-only changes use no macOS minutes at all, a change that touches only one side uses only that side's macOS job, `cargo fmt` runs on cheap Linux, and a Swift failure shows up on its own without waiting for the Rust tests. It does not make a code PR faster than the old single job by itself; its wall time is about the `cargo test` time, which was about 13.5 min of the old 14 min `rust` job.

The `rust` job uses `shared-key: check` for `Swatinem/rust-cache`, the key the old single job used, so main's existing cache is reused.

## Test tiers (CI-5, 2026-12-07)

**Owner approval (2026-12-07):** after the orchestrator proposed option 1, the owner answered "Yes that is what I'd prefer, so lets do that": tier the CI so a pull request gets a fast gate, and the slow suites run on pushes to `main` and nightly. That approves edits to `.github/workflows/ci.yml`, `scripts/check.sh` and this file, and only test-attribute or feature-gate changes in test code. This item changed no test code at all: tests are moved between tiers by a table (`scripts/ci-tiers.txt`), not by attributes. No test was deleted or weakened, and every moved test still runs on pushes to `main` and nightly.

### The tiers

| Tier | What is in it | Runs on |
| --- | --- | --- |
| `fast` | Every test that needs no disk image and runs in seconds (the CLI, the daemon, the shim's own unit tests, the core unit tests of Git, classification, idle, eligibility, primitive, probe and space, the fixture and oracle helpers), plus the cheap tests of the clone-path suites (a clone-path test that ran under 1 s alone stays here: that is the image-based smoke of each correctness area, 825 tests in all). | every pull request, push to `main`, nightly |
| `clone` | The clone-path correctness suites: `parity`, `hooks_path`, `alpha_e2e`, the git-shim suites (`clone_create`, `shim`, `signals`, `conformance`), and in the library tests the slow image and kill-at-every-step tests of `clone::backend` and `clone::recovery` and the runner and swarm self-tests of the conformance crate (157 tests). | a pull request that touches the clone path (next section), every push to `main`, nightly |
| `extended` | Measurement harnesses and evidence-only suites: `build`, `prune`, `corpus_census` and the `swarm` suite (126 tests when measured, with `metadata_scale`, `indexer` and the demo's end-to-end tests, [archived](archived/harnesses-and-demo-2026-12-30.md) on 2026-12-30; 48 fewer since 2026-12-09, when the Gate 1 evidence harnesses `g1_space`, `g1b_space`, `latency` and `latency_cold` were archived, see [test-prune.md](test-prune.md) section 8). | push to `main` and nightly only, **never on a pull request** |
| `measure` | (2026-12-09, #459; widened the same day, see "The real-volume rule") Every test that needs a real mounted volume or another host disk service (`hdiutil`, `diskutil`, `mount`, `launchctl`), plus the tests whose result depends on what the runner's disk does. 66 tests when measured on 2026-12-09; `scripts/ci-tiers.txt` had 61 `override measure` lines then (46 since 2026-12-30) after the 2026-12-09 retirements and archival. Listed by name in [test-prune.md](test-prune.md#7-tests-that-need-a-real-volume-2026-12-09), section 7. | nightly and manual runs only: **never a pull request, never a push to `main`** |

### The measure lane (2026-12-09, #459)

**Why.** `with_no_holder_the_freed_claim_is_confirmed` failed on `main` once in the 26 red `main` runs of 2026-12-09 (run 48237823348): free space rose 7,340,032 B (7 MiB) more than the 96 MiB prediction, `Diverged { shortfall: -7340032 }`, and the next run was green [measured from the log]. It passed 4 of 4 runs here, one at a time [measured], so the cause of the extra 7 MiB is **not found** (an APFS metadata or checkpoint reservation freed in the window is [inferred], not shown). The `verdict` rule (a delta more than 2 MiB from the prediction diverges, both ways) is the thing the test proves, so the tolerance was not widened.

**What.** A fourth tier, `measure`, in `scripts/ci-tiers.txt` and `scripts/check.sh`. It runs on the nightly and on a manual run (`tiers=all`), and not on a pull request or a push to `main` (a push runs `fast clone extended`). `scripts/check.sh rust measure` runs it by hand, `scripts/check.sh all` includes it, and plain `cargo test --workspace` still runs every test, so nothing was deleted, skipped or loosened. A failure in this lane is a red nightly, not a red `main`: the evidence is still gathered every night, and a flake that passes on a re-run is recorded by the flake report ("Flake report" below).

**What is not in it (superseded 2026-12-09 by "The real-volume rule" below, for the tests that need a real volume).** A removal, cleanup, journal or recovery test that does **not** need a real volume stays in its tier. The other free-space tests (`parity`, `g1*`, the `core` backend tests) already compute a signed cost with bounds that tolerate a rise (docs/gates/evidence/flakes.md, rows 2 and 3) and were not moved. The flake audit of #459 (`docs/ci-flake-audit.md`) lists each test and what was done.

### The real-volume rule (2026-12-09, owner order)

**Why.** [measured] `main` at `c7e75cd` failed in `rust` on `clone::probe::tests::hfs_image_is_unsupported_not_apfs`: `hdiutil create` of an HFS+ image was refused on the shared macOS runner. The test prune of the same day ([test-prune.md](test-prune.md)) had classified tests by name and missed the tests that call `hdiutil` directly instead of through `IsolatedVolume`.

**Rule.** A test that creates or mounts a disk image, or otherwise needs a host service that a shared runner may refuse (`hdiutil`, `diskutil`, `mount`, `umount`, `diskimages`, `launchctl`), runs in the `measure` tier, which is nightly and manual only. The normal tiers (`fast`, `clone`, `extended`: what a pull request and a push to `main` run) use none of these tools. A failure of such a test is a red nightly, not a red `main` and not a red pull request. Nothing was weakened: the tests are the same, they run every night, and plain `cargo test --workspace` still runs them. The removal, cleanup, journal and recovery tests that need a real volume were **kept**, in this tier, not deleted.

**How it was found, and how it is checked.** [measured] `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1 cargo test --workspace` with a stand-in `hdiutil`, `diskutil`, `mount`, `umount` and `launchctl` first on `PATH` that log the call and exit 1: 66 tests failed, in 11 test binaries, and no other test called any of the five tools. After the move the same run of `scripts/check.sh rust fast clone extended` passes with the stand-ins in place and the log of calls is empty (counts in [test-prune.md](test-prune.md#7-tests-that-need-a-real-volume-2026-12-09)). A new test that needs a real volume belongs in `scripts/ci-tiers.txt` as `override measure <name>`; the same two-line check finds one that was forgotten. The real `/bin/launchctl` is called only by `cli/src/launchd.rs` `RealHost`; the one test that uses it, `real_launchd_round_trip`, is `#[ignore]`d (hand-run, in no tier), and every other launchd test uses a fake `Host`. A stand-in on `PATH` cannot see an absolute path, so that part is checked by `grep` (test-prune.md, section 7).

The hand-run `#[ignore]`d measurements (29 tests such as `record_g1_line3`) stay ignored in every tier, as before.

### The path rule

`scripts/check.sh pick-tiers <base> <head>` prints `fast clone` when the pull request changes a path under `crates/core/src/clone/`, `crates/core/src/git/`, `crates/git-shim/` or `crates/conformance/` (the owner's rule). Changes under `crates/core/src/deps/` also select `fast clone` so the shim’s `deps_hook` worktree tests run when only dependency code changes. Other inputs that select both tiers include `crates/core/src/backend.rs` and `types.rs` (the frozen contract the suites exercise), `docs/spikes/parity.py` (still in the rule, the safe direction, although the parity check that compiled it in was deleted on 2026-12-09), and the tiering itself (`scripts/check.sh`, `scripts/ci-tiers.txt`, `scripts/test-ci-tiers.sh`, `.github/`, `rust-toolchain.toml`, `Cargo.toml`, `Cargo.lock`). Other paths select `fast` alone. It fails closed: no base, no diff or a failed `git` command gives `fast clone`. It never prints `extended`. `scripts/test-ci-tiers.sh` checks it on a throwaway repository (30 path cases and 4 bad-argument cases; the same script also checks the tier-table gate, `scroll` and the warnings ratchet) and the `changes` job runs that before trusting it.

### Pushes to `main` and the nightly

A push to `main` is classified on its own diff (`github.event.before` to the new tip, through the same classifier a pull request uses): a docs-only push runs no gate, and `check` still reports green; any other push runs every gate (`fmt`, `rust`, `swift`) and every test tier. The nightly (`schedule`, 06:17 UTC, which is 01:17 in Toronto in winter and 02:17 in summer) always runs every gate and every tier on `main`. A missing base (a first push, a force-push whose old tip is gone) is a doubt, so it runs everything. CI-4 (PR #108) is superseded by this and nothing here depends on it.

### Mechanism

`scripts/ci-tiers.txt` lists every test target with its default tier, plus an exact-name `override` line for each test that runs in another tier. `scripts/check.sh rust <tiers>` runs, per target, the default-tier tests minus the overrides (`cargo test -p <pkg> <target> -- --exact --skip <name>...`) and the overrides moved into the tier (`-- --exact <name>...`). Why not `#[ignore = "slow tier: ..."]` with `cargo test -- --ignored`: the workspace already has 29 hand-run `#[ignore]`d measurements (one needs about an hour and 12 GiB), and `--ignored` would run them in the slow tier; and a cargo feature would hide tests from a plain `cargo test`. With a table, plain `cargo test --workspace` runs every test exactly as before, and no test file changes.

Safety nets, all run in every `rust` job by `scripts/check.sh tiers` (about 2 s with the binaries built: it lists tests by running the built test binaries, not through `cargo test`): the table is well formed; a `tests/*.rs` target missing from the table only warns; every override names a test that exists (a rename that left a stale name fails the job instead of silently moving a test to the fast tier); no override repeats its target's default tier. Because a target runs its default tier minus its overrides and each override runs in exactly one tier, every test is in exactly one tier. The three tier runs passed 809, 157 and 118 tests on the first version of this change; tests added to `main` meanwhile (`corpus_census`, 8 in the extended tier, and 16 daemon tests in the fast tier) make it 825, 157 and 126: 1,108 in all, which is every non-ignored test in the workspace (the profile below lists 1,137 tests, 1,108 that run and 29 `#[ignore]`d). A test that is added and not listed runs in the fast tier, the safe direction. A new `tests/*.rs` file that is not in the table also runs in the fast tier and produces a `::warning::` annotation until someone places it; it does not fail the job, so it cannot block another worker's pull request.

2026-12-08 (#206): `scripts/check.sh tiers` now also fails (not warns) for any library or binary that cargo builds and the table does not list, and the shim (`bin:git`) is listed; only a missing `tests/*.rs` target still warns, because that one runs in the fast tier by default and a binary does not. `scripts/test-ci-tiers.sh` checks this with a made-up table and target list (no cargo).

The fast gate also builds every target (`cargo test --workspace --no-run`, so the slow suites still have to compile and link on every pull request), runs clippy with `-D warnings` on all targets, and runs `cargo test --doc` (no doctests today; this keeps a future one from being skipped).

### Per-test profile

> **Removed 2026-12-30.** The conformance `indexer`, `metadata_scale` and `snapshots` suites and the demo no longer exist on `main` ([what and how to restore](archived/harnesses-and-demo-2026-12-30.md)). The numbers below are a dated measurement and are unchanged.

> **Removed 2026-12-09.** The re-share tests (`clone::reshare::tests::*`, the re-share recovery tests), the conformance `s2_idle_disk` and `mmap` suites, the ignored benchmarks and the npm `verify_tree` tests in the archived profile no longer exist; the code is kept at annotated tags ([what and how to restore](archived/core-retirements-2026-12-09.md)). The numbers are a dated measurement and are unchanged.

Measured on 2026-12-07, one test per process, one at a time, `nice -n 10`, `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` as in CI, on the worker's Apple Silicon Mac at commit `54ae7fe` ([measured]). Seconds are wall time of that process (start-up and image setup included), so they sum to more than a parallel run. The machine was shared with other swarm workers, so absolute seconds carry noise, but test-to-test ratios held across repeat runs. Two signal tests failed in the profile harness only because a background process starts with SIGINT ignored; they passed through `cargo test` (0.9 s and 1.8 s) and those timings are used.

The [archived profile](ci-test-profile.md) lists all 1,137 tests with timings, requirements, coverage and tiers. Per test binary:

| Test binary | Tests | Serial s | CI s (brief) | Tiers: tests, serial s |
| --- | ---: | ---: | ---: | --- |
| `cli bin:tadpole` | 30 | 0 |  | fast 30 / 0 |
| `cli test:commands` | 24 | 0 |  | fast 24 / 0 |
| `cli test:not_running` | 5 | 0 |  | fast 5 / 0 |
| `cli test:usage` | 3 | 0 |  | fast 3 / 0 |
| `cli test:ux1` | 31 | 1 |  | fast 31 / 1 |
| `conformance lib:tadpole_conformance` | 82 (+1 ignored) | 172 | 63 | fast 67 / 54, clone 15 / 119 |
| `conformance test:alpha_e2e` | 4 | 14 | 10 | fast 1 / 1, clone 3 / 13 |
| `conformance test:build` | 9 (+2 ignored) | 70 |  | extended 9 / 70 |
| `conformance test:hooks_path` | 3 | 9 |  | fast 1 / 0, clone 2 / 9 |
| `conformance test:indexer` | 11 (+3 ignored) | 15 |  | extended 11 / 15 |
| `conformance test:metadata_scale` | 9 (+2 ignored) | 48 | 26 | extended 9 / 48 |
| `conformance test:parity` | 32 (+1 ignored) | 186 | 65 | fast 3 / 1, clone 29 / 185 |
| `conformance test:prune` | 17 | 8 |  | extended 17 / 8 |
| `conformance test:s2_idle_disk` | 4 (+1 ignored) | 103 | 82 | extended 4 / 103 |
| `conformance test:swarm` | 6 (+2 ignored) | 93 | 26 | extended 6 / 93 |
| `core lib:tadpole_core` | 414 (+4 ignored) | 456 | 217 | fast 343 / 120, clone 71 / 336 |
| `daemon bin:tadpole-stub` | 19 | 0 |  | fast 19 / 0 |
| `daemon bin:tadpoled` | 174 | 43 | 22 | fast 174 / 43 |
| `demo lib:tadpole_demo` | 21 | 0 |  | fast 21 / 0 |
| `demo test:demo` | 14 | 33 | 37 | extended 14 / 33 |
| `git-shim lib:tadpole_git_shim` | 53 | 0 |  | fast 53 / 1 |
| `git-shim test:clone_create` | 37 | 209 | 107 | fast 10 / 8, clone 27 / 201 |
| `git-shim test:conformance` | 3 | 28 |  | clone 3 / 28 |
| `git-shim test:shim` | 25 | 17 | 25 | fast 21 / 11, clone 4 / 5 |
| `git-shim test:signals` | 6 | 22 |  | fast 3 / 2, clone 3 / 20 |

The per-binary seconds of the brief (CI log, parallel) and the local serial seconds differ by the parallelism of `cargo test`, as expected, with one exception that did not reproduce: the brief lists `g1_space.rs` at 32 s, but its 9 non-ignored tests are pure arithmetic and take 0.00 s here (the two `record_g1_line*` tests that do real work are `#[ignore]`d and not run by CI). Treat that line as a mislabelled row of the CI log. (`g1_space.rs` and its rows were removed from the table on 2026-12-09; the file is archived, see [test-prune.md](test-prune.md) section 8.)

The 47 tests that take 8 s or more alone:

| Test | Binary | Serial s | Needs | Tier |
| --- | --- | ---: | --- | --- |
| `clone::reshare::tests::adversarial_writers_never_lose_a_write` | `core lib:tadpole_core` | 70.5 | real Git + disk image | clone |
| `lenient_experiment_reports_its_outcomes_and_keeps_every_file_intact` | `conformance test:s2_idle_disk` | 36.7 | disk image (measurement) | extended |
| `sigterm_at_every_git_call_leaves_recoverable_state` | `git-shim test:clone_create` | 36.0 | real Git + clones (some images) | clone |
| `idle_gate_override_is_labelled_and_keeps_every_file_intact` | `conformance test:s2_idle_disk` | 35.0 | disk image (measurement) | extended |
| `off_arm_measures_the_work_and_nothing_returns_by_itself` | `conformance test:s2_idle_disk` | 31.1 | disk image (measurement) | extended |
| `sigkill_at_every_git_call_leaves_recoverable_state` | `git-shim test:clone_create` | 27.8 | real Git + clones (some images) | clone |
| `the_clone_arm_records_every_rung_shares_extents_and_costs_less` | `conformance test:metadata_scale` | 24.5 | disk image, many files (measurement) | extended |
| `s4_conflicting_edits_stay_private_and_commits_equal_plain_git` | `conformance test:swarm` | 22.5 | real Git + disk image, parallel | extended |
| `s3_timing_run_has_the_observer_off` | `conformance test:swarm` | 22.4 | real Git + disk image, parallel | extended |
| `s5_parallel_writers_lose_no_write_and_leak_nothing` | `conformance test:swarm` | 21.7 | real Git + disk image, parallel | extended |
| `s6_ten_worktrees_with_a_shared_cache_that_copies` | `conformance test:build` | 21.6 | disk image, build workload | extended |
| `s6_ten_worktrees_with_a_shared_cache_that_clones` | `conformance test:build` | 20.8 | disk image, build workload | extended |
| `s6_ten_worktrees_without_a_cache` | `conformance test:build` | 19.6 | disk image, build workload | extended |
| `runner::tests::subject_git_option_routes_only_the_subject_arm_through_the_program` | `conformance lib:tadpole_conformance` | 18.7 | real Git (whole scenarios) | clone |
| `s1_manual_flow_equals_plain_git_on_the_clone_arm` | `conformance test:parity` | 17.5 | real Git + disk image (clone arm) | clone |
| `s1_through_the_shim_with_the_clone_path_active_equals_the_oracle` | `git-shim test:clone_create` | 17.5 | real Git + clones (some images) | clone |
| `swarm::tests::s5_catches_a_backend_whose_worktrees_share_files_by_name` | `conformance lib:tadpole_conformance` | 17.2 | real Git, some disk image | clone |
| `s1_through_the_shim_equals_plain_git` | `git-shim test:conformance` | 16.5 | real Git + clones | clone |
| `runner::tests::git_progress_meter_timing_cannot_make_the_arms_differ` | `conformance lib:tadpole_conformance` | 16.2 | real Git (whole scenarios) | clone |
| `clone::recovery::tests::a_reshare_batch_killed_at_each_step_recovers_twice_with_no_byte_lost` | `core lib:tadpole_core` | 16.2 | real Git (kill at every step) | clone |
| `runner::tests::plain_git_passes_s1_against_itself` | `conformance lib:tadpole_conformance` | 16.1 | real Git (whole scenarios) | clone |
| `lifecycle` | `conformance test:parity` | 15.4 | real Git + disk image (clone arm) | clone |
| `clone::backend::tests::a_process_killed_at_any_step_of_a_hidden_creation_leaves_a_recoverable_state` | `core lib:tadpole_core` | 14.7 | real Git + disk image | clone |
| `clone::recovery::tests::a_creation_killed_at_every_step_recovers_hidden` | `core lib:tadpole_core` | 13.7 | real Git (kill at every step) | clone |
| `creation_cost_on_an_isolated_volume_clone_arm_against_plain_git` | `conformance test:parity` | 13.6 | real Git + disk image (clone arm) | clone |
| `sigterm_at_every_git_call_leaves_no_child_and_a_recoverable_state` | `git-shim test:signals` | 13.1 | real Git, signals | clone |
| `s3_burst_at_ten_worktrees_is_correct_and_reports_winners_and_rejected_apart` | `conformance test:swarm` | 12.4 | real Git + disk image, parallel | extended |
| `a_small_run_finds_both_burst_windows` | `conformance test:indexer` | 12.1 | disk image (measurement) | extended |
| `parallel` | `conformance test:parity` | 11.9 | real Git + disk image (clone arm) | clone |
| `forms_without_a_commit_are_created_by_clones_and_equal_plain_git` | `git-shim test:clone_create` | 11.8 | real Git + clones (some images) | clone |
| `the_oracle_arm_records_every_rung_and_shares_nothing` | `conformance test:metadata_scale` | 11.6 | disk image, many files (measurement) | extended |
| `arm_records_state_the_setup_and_the_load` | `conformance test:metadata_scale` | 11.5 | disk image, many files (measurement) | extended |
| `no_checkout` | `conformance test:parity` | 11.2 | real Git + disk image (clone arm) | clone |
| `clone::recovery::tests::a_creation_killed_at_every_step_recovers_in_place` | `core lib:tadpole_core` | 11.2 | real Git (kill at every step) | clone |
| `explain_prints_one_line_and_changes_nothing_else` | `git-shim test:clone_create` | 11.1 | real Git + clones (some images) | clone |
| `supported_forms_in_an_enabled_repository_are_created_by_clones_and_equal_plain_git` | `git-shim test:clone_create` | 11.0 | real Git + clones (some images) | clone |
| `commit_less_requests_plain_git_refuses_or_decides_itself_get_plain_gits_answer` | `git-shim test:clone_create` | 10.4 | real Git + clones (some images) | clone |
| `s2_through_the_shim_with_the_clone_path_active_equals_the_oracle` | `git-shim test:clone_create` | 10.3 | real Git + clones (some images) | clone |
| `swarm::tests::s3_catches_a_backend_that_shows_a_half_built_worktree` | `conformance lib:tadpole_conformance` | 10.2 | real Git, some disk image | clone |
| `rival_requests_give_one_winner_and_clear_errors_for_the_rest` | `conformance test:swarm` | 10.2 | real Git + disk image, parallel | extended |
| `s2_restore_and_rewrite_equals_plain_git_on_the_clone_arm` | `conformance test:parity` | 10.1 | real Git + disk image (clone arm) | clone |
| `s2_through_the_shim_equals_plain_git` | `git-shim test:conformance` | 9.9 | real Git + clones | clone |
| `clone::backend::tests::a_really_full_volume_fails_the_append_cleanly` | `core lib:tadpole_core` | 9.9 | real Git + disk image | clone |
| `runner::tests::plain_git_passes_s2_against_itself` | `conformance lib:tadpole_conformance` | 9.8 | real Git (whole scenarios) | clone |
| `only_the_enabled_marker_turns_the_clone_path_on` | `git-shim test:clone_create` | 9.8 | real Git + clones (some images) | clone |
| `other` | `conformance test:parity` | 9.7 | real Git + disk image (clone arm) | clone |
| `clone::backend::tests::a_burst_of_distinct_requests_all_succeed_and_equal_plain_git` | `core lib:tadpole_core` | 8.9 | real Git + disk image | clone |

### Measured effect

Local, one run of each tier on this change (a shared machine with a load average of 10 to 16 from other workers, so slower than an idle runner):

| Tier | Tests | Wall time here |
| --- | ---: | --- |
| `fast`, including clippy and the build (the 809 tests before #113 added 16 daemon tests) | 809 | 1 min 28 s |
| `clone` | 157 | 5 min 44 s |
| `extended` (the 118 tests before `corpus_census` was added) | 118 | 3 min 20 s |

Real CI, GitHub `macos-latest`, run 47905968580 on this PR (commit `1c22186`; this PR changes the tiering itself, so the path rule picked `fast clone`, which is why that run shows both tiers; times are from the step headers in the job log, runner queue time excluded):

| Step | Time | Notes |
| --- | ---: | --- |
| checkout, toolchain, cache restore | 19 s | |
| clippy, all targets | 10 s | |
| `cargo test --workspace --no-run` (build every target) | 25 s | |
| tier-table check | 1 s | |
| **fast tier tests** (825) | **2 min 49 s** | |
| **Fast gate: clippy through fast tests** | **3 min 25 s** | against the 12.7 min baseline for the whole old `rust` job |
| `clone` tier (157 tests) | 6 min 48 s | only on a PR that touches the clone path; every main push and nightly |
| whole `rust` job, `fast clone` | 10 min 39 s | 20 min timeout kept |

An earlier run of this PR (47895889896, commit `684487b`, 809 fast tests) measured the fast tests at 2 min 27 s, the fast gate at 3 min 45 s, the clone tier at 7 min 17 s and the whole job at 11 min 40 s; its tier-table check took 33 s because it listed tests through `cargo test`, which is why the check now lists them from the built binaries.

The old single `rust` job took about 12.7 min (8.2 to 15.8) on every PR. A PR that does not touch the clone path now needs the setup and the fast gate, about 3 min 45 s of job time, under the 5 min target. A PR that touches the clone path runs both tiers and takes 10 min 39 s, about 2 min less than before, and without the 126 `extended` tests. Both are job times, not wall times: the `rust` job waited 15 min for a macOS runner in run 47905968580 (9 min 40 s in the earlier run), and `swift` waited the full 20 min `timeout-minutes` in both runs and was cancelled, which turned `check` red until the job was re-run. That is the runner-pool contention recorded in the sections below, not an effect of the tiers, and it is why a PR can show red on `check` with nothing wrong in the code.

The `extended` tier was not measured on CI (it runs on a push to `main` and nightly, and this is a pull request); its local time is above.

## The `check` status

(Superseded 2026-12-09: `check` no longer includes `rust` and `swift`; read "The two verdicts" for `check` and `mac`. Updated 2026-12-08: the strict rule below now also depends on the `mac` output; "The flow" has the current statement and table. Where this section says a flag that is true needs its gate to succeed, read "a flag that is true and a macOS run that is on".) `check` is the stable status name for merge tooling. It always reports a result, and it is strict in both directions: `changes` must have succeeded, and each gate must be `success` when its flag is true and `skipped` when its flag is false (`fmt` follows `code`, `rust` follows `rust`, `swift` follows `swift`). A failed, cancelled or missing gate, a gate that ran although its flag was false, a gate that was skipped although its flag was true, or a flag that is not exactly `true` or `false` makes it red. Trigger-level `paths-ignore` is deliberately not used, because it would leave docs-only PRs with no `check` status at all. (2026-12-09: a commit whose macOS job was replaced by a newer push to `main` ends `cancelled`, "superseded by `<sha>`", never `success`; see "Coalescing the macOS jobs on a push to main".) `scripts/test-ci-changes.sh` extracts the real `Aggregate results` step from `ci.yml` and runs it against a matrix of results (38 base cases, plus the superseded, stale-slot and INFRA cases with a stub `gh`), so editing the step cannot silently loosen it; keep the step name and its `run: |` form.

## Which gates a change needs

`scripts/ci-changes.sh <base> <head> <event>` prints `code=`, `rust=` and `swift=` lines (true or false). The `changes` job appends them to `$GITHUB_OUTPUT`; if the script fails or prints anything else, the job writes all three as true.

**Fail closed.** All three are true when: the event is not `pull_request` (a missing or unknown event, such as the nightly schedule, is a doubt; **a push to `main` is classified on its own diff since CI-5**, see "Pushes to `main` and the nightly"), an argument is missing, the diff or the search fails, no path changed, or any changed path is not in the table below (an unknown top-level directory, `.gitignore`, a new crate, `vfs/`, a docs data file nobody is seen to read). A docs-only change is all false.

Owner rule (2026-12-07): `swift` runs only when `app/`, `api/` or the daemon (`crates/daemon/`) changes; `rust` runs only when `crates/`, `scripts/` or workflow paths change. The table is that rule after checking, in the source, what each job really reads. Rows marked **beyond the owner's list** add a gate the list alone would miss.

| Changed path | `rust` | `swift` | Why |
| --- | --- | --- | --- |
| `app/**` | | yes | The Swift package and its tests. Nothing in Rust reads `app/`. |
| `crates/daemon/**` | yes | yes | Owner's rule. The Rust workspace tests it; the Swift real-daemon tests build and run it. |
| `crates/core/**` | yes | yes | **Beyond the owner's list**: `crates/daemon/Cargo.toml` has `tadpole-core` as a path dependency, so `cargo build -p tadpole-daemon` (what the Swift real-daemon test runs) compiles core. |
| `crates/{cli,conformance,git-shim}/**` | yes | | Rust only. None of them is a build dependency of the daemon (`conformance` is only a dev-dependency of `core`, `daemon` and `git-shim`, and `cargo build` does not build dev-dependencies). |
| `api/**` | yes | yes | Owner's rule for swift. **Beyond the owner's list** for rust: the Rust tests read `api/golden` (`crates/cli/tests/support/mod.rs`, `crates/daemon/src/stub.rs`, `crates/daemon/src/server/tests.rs`) and `api/schema.json` (`crates/daemon/src/coverage/tests.rs` through `include_str!`, `stub.rs`, `server/repos_tests.rs`). The Swift tests read the same files (`GoldenDecodingTests`, `TestDaemon`, `RepoActionsTests` and others). |
| `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | yes | yes | **Beyond the owner's list** for swift: they pin the workspace, the dependency versions and the compiler that the Swift real-daemon test builds the daemon with. |
| `scripts/check.sh` | yes | yes | **Beyond the owner's list** for swift: it is the entry point of both jobs (`check.sh swift` runs `swift build` and `swift test`). |
| `.github/**` (the workflow) | yes | yes | **Beyond the owner's list** for swift: a workflow edit can change either job, so it is judged by the whole pipeline. |
| other `scripts/**` | yes | | Owner's rule. Nothing the jobs run reads them (`alpha-smoke.sh`, `census/` and the classifier are not called by `check.sh`), so this is conservative. |
| Markdown, `LICENSE`, `NOTICE` (root), `docs/brand/**`, `docs/images/**`, `docs/**/*.png`, `docs/**/*.svg` | | | No gate, unless code reads the file (next section). Added 2026-12-08: the extensionless `LICENSE` and `NOTICE`, and images under `docs/` outside the two asset directories, used to count as code (issue #190 and the PR #249 note). |
| a docs file that code reads | by reader | by reader | **Beyond the owner's list.** See below. |
| anything else (every other `docs/` file, `vfs/`, new top-level paths) | yes | yes | Unrecognised, so fail closed. |

**Superseded 2026-12-07.** This paragraph said the real-daemon Swift test (`RealDaemon`, PR #97) was not on `main` yet and suggested narrowing the `swift` rows until it merged. PR #97 merged on 2026-12-07 (`gh pr view 97`: merged at 15:50 UTC), so `RealDaemon` is on `main` and the rows above stand as written.

`scripts/test-ci-changes.sh` also keeps the table honest on the real tree: it reads `crates/daemon/Cargo.toml`, follows its `[dependencies]` and `[build-dependencies]` path crates transitively, and requires that a change in each of those crates produces `swift=true`. If the daemon gains a dependency on another crate, the `changes` job fails until `ci-changes.sh` puts that crate in the Swift rule.

## What counts as docs-only

Docs-only is strict. A change is docs-only only if every changed path is

- a Markdown file (`*.md` anywhere, so `CONTRIBUTING.md`, `SECURITY.md` and `CODE_OF_CONDUCT.md` too), or
- the licence files `LICENSE` and `NOTICE` at the repository root (exact names; `LICENSE-MIT`, `LICENSES.txt` or a `LICENSE` in a subdirectory are unknown and count as code), or
- an asset under `docs/brand/*` or `docs/images/*`, or a `*.png` or `*.svg` file anywhere under `docs/` (lower-case extensions; `.PNG`, `.svgz` and images outside `docs/` are code),

and none of those files is read by code. **Everything else is code**, including every other file under `docs/` (spike scripts, evidence data, probes) and everything under `.github/` and `scripts/`. Renames and deletions count both the old and the new path. On any doubt (no diff, a failed git command, no known base commit) the change is treated as code and the full checks run.

The base is the first parent of the PR merge commit for pull requests, and the previous tip (`github.event.before`) for pushes to `main` (a push still runs every gate, whatever the diff).

### Files that code reads

A file that a build or test reads must not be able to skip the gates, even if it is Markdown or sits in an asset directory. The gates it needs are those of whoever reads it: a reader in `crates/core` or `crates/daemon` gives `rust` and `swift`, a reader in another `crates/` directory gives `rust`, a reader in `app/` gives `swift`, a reader anywhere else (a script, the workflow) gives both. `scripts/ci-changes.sh` derives this list from the source at the head commit, so it needs no maintenance: it searches the non-`docs/`, non-Markdown files for a string literal that is

- a bare path to a `docs/` file, such as `"../../../docs/spikes/parity.py"` (also when `include_str!(` and the literal are on different lines),
- a relative path to a Markdown file, such as `"../../README.md"`, or
- the `docs/` directory itself, such as `join("docs")`; then every file under `docs/` counts as read.

Today that finds no file. It used to find exactly one, `docs/spikes/parity.py`, which `crates/conformance/tests/parity.rs` compiled in with `include_str!` to check its case list; that check was deleted on 2026-12-09 ([test-prune.md](test-prune.md)), so editing that script is now an unread docs file and is unrecognised, which needs both gates (the safe direction). The audit that produced this (2026-12-07) covered `include_str!`, `include_bytes!` and `include!`, `env!("CARGO_MANIFEST_DIR")` joins, `#filePath`-relative paths in the Swift tests, the app's `Resources` (in-tree copies of the brand PNGs, not links into `docs/`), tracked symlinks (none), and shell scripts and workflows (none parse `docs/`). The other files the tests read (`api/golden`, `api/schema.json`, `crates/conformance/traces/`) are outside `docs/`, so they are code anyway and have their own rows above.

To keep this current: write a compiled-in docs path as a plain string literal so the search can see it, or move the file out of `docs/`. A path assembled at run time from pieces (for example `format!("{}/parity.py", dir)`) is invisible to the search; avoid it for `docs/` files. The search skips `docs/`, Markdown files, and the classifier and its test (they describe these literals and would match themselves); do not put a quoted path to a `docs/` file in any other script or comment unless code really reads it, because that makes the file count as read. `scripts/test-ci-changes.sh` checks the classifier on throwaway repositories, using a stand-in reader for `docs/spikes/parity.py` (the real `parity.rs` stopped reading it on 2026-12-09), and on a copy of the real working tree. Cases: an app-only change (swift only); `crates/daemon` and `crates/core` (both); a rust-only crate; `api/` (both); `scripts/check.sh` (both); another script (rust); a workflow edit (both); `Cargo.lock`, `Cargo.toml`, `rust-toolchain.toml` (both); an unknown top-level directory, file or crate, `.gitignore`, `vfs/` (all both); docs read by a rust-only crate, by core, by the app and by a script; parity.py edited, deleted and renamed; a docs data file; Markdown only; a brand or image asset only; mixed changes; the `join("docs")` case; a push to `main` with a docs-only diff (both); a missing or unknown event, no diff, bad arguments, an unknown revision, git unavailable, not a repository (all both); and the `check` aggregate matrix. On the real tree a docs-only change (for example only `docs/ci.md`, or only `README.md`) must classify as none; that last check is what catches the classifier matching files of its own. The `changes` job runs it before classifying, and you can run it locally.

## Modeled saving of the gating (CI-3, 2026-12-07)

[modeled from history] The last 40 merged PRs (#56 to #96) were classified by `git diff` of each merge commit against its first parent, with the old rule (docs-only skips everything, any code runs both macOS jobs) and the new one. Per-job times are the measured means of all 44 successful post-#77 runs: `rust` 12.7 min (n=22, 8.2 to 15.8), `swift` 1.4 min (n=23, 0.75 to 2.1), from the `started_at` and `completed_at` of each job. One run per PR on its final diff (reruns and cancelled runs not counted).

| | `rust` runs | `swift` runs | macOS jobs | macOS job-minutes |
| --- | --- | --- | --- | --- |
| No gating (before #77), 40 PRs | 40 | 40 | 80 | 564 |
| Current rule (docs-only skips), 40 PRs | 36 | 36 | 72 | 508 |
| New rule, PR runs | 33 | 31 | 64 | 462 |

The 40 PRs sort into: 4 docs-only (no macOS job), 5 rust only, 3 swift only, 28 both. Against the current rule the PR runs save 8 of 72 macOS jobs (11%) and 45 of 508 job-minutes (9%): three swift-only PRs skip `rust` (38 min) and five PRs skip the 1.4 min `swift` job. Against no gating the saving is 20% of jobs and 18% of minutes. The saving is small because `swift` is cheap and 28 of 40 PRs touch `crates/core`, `crates/daemon`, `api/`, a Cargo file or the workflow, so they need both jobs.

**The push rule costs more than the PR rule saves.** (Superseded on 2026-12-07 by CI-5: a docs-only push to `main` now skips every gate, see "Pushes to `main` and the nightly". The numbers below are kept as measured.) The owner's rule runs every gate on every push to `main`. The current rule skips docs-only pushes, so the 4 docs-only merges in the sample would each add one full run (+56 min). Adding one push run per merged PR, current rule against new rule is 1,015 against 1,026 job-minutes: about 1% more, not less. Against no gating at all it is 9% less (1,128 against 1,026). If the push rule were changed to gate on the same classification, the combined saving would be about 9%.

Sensitivity, not implemented: most "both" results outside the code paths come from `docs/` data files (evidence data, spike scripts) and `vfs/`, which the strict rule treats as unrecognised. If unread `docs/` files and `vfs/` carried no gate, 6 more PRs would skip macOS entirely, and the PR-run saving against the current rule would be 40% of jobs and 28% of minutes (142 of 508). That needs the owner's call, because a docs file can be read through a path built at run time, which the search cannot see.

**Decided 2026-12-08 (owner, [brief](brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#190](https://github.com/dills122/tadpole/issues/190)): keep the strict rule.** `docs/` data files and `vfs/` stay unrecognised and fail closed. The sensitivity above is not implemented and is not planned.

**Superseded 2026-12-07:** this note said "once PR #97 lands, the `swift` job also builds the daemon with cargo, so it will be longer than 1.4 min and the `swift` gate will be worth more". PR #97 merged on 2026-12-07 (15:50 UTC, `gh pr view 97`); the `swift` job runs the real-daemon Swift test and builds the daemon through cargo, and the 1.4 min mean above is kept as the measurement from before that.

## Concurrency and limits

Superseded PR runs are cancelled; runs on `main` (pushes, the nightly and manual runs) are never cancelled as a whole, but since 2026-12-09 a waiting macOS job of a push is replaced by a newer push (details in "Timeouts and concurrency" and "Coalescing the macOS jobs on a push to main"). Permissions at workflow level are `contents: read`; `changes` adds `actions: read` (for `scripts/ci-newer-slot.sh`), `mac` adds `actions: write` (for the one `gh run cancel` of a superseded commit), and `mac-report` adds `issues: write`. `ci-retry.yml` has `actions: write` and `ci-flake-report.yml` has `actions: read` and `issues: write`. Actions are pinned by commit SHA. Timeouts: `changes`, `check`, `mac` and `mac-report` 5 min, `fmt` 10 min, `rust` 30 min and `swift` 25 min (superseded: `rust` was 20 then 45 min and `swift` 20 then 30 min; they became 30 and 15 on 2026-12-09, "The two verdicts"; `swift` became 25 on 2026-12-26, #1053).

## Measured timings, sharded layout (PR #77, run 47757433532, 2026-12-07 UTC; tried and superseded)

Baseline before any change (measured by the orchestrator): one macOS job running `scripts/check.sh`, about 12.7 min of a 13 to 14 min run, plus 0 to 11 min queue wait. Caches were cold for every job in this run (new cache keys, saved only on `main`).

| Job | Runner | Job time | Waited for a runner |
| --- | --- | --- | --- |
| `changes` | ubuntu | 6 s | 3 s |
| `fmt` | ubuntu | 12 s | 2 s |
| `swift` | macOS | 1 min 18 s | 1 min 46 s |
| `clippy` | macOS | 58 s | 13 min 22 s |
| `test (conformance-2)` | macOS | 2 min 1 s | 2 s |
| `test (conformance-1)` | macOS | 2 min 49 s | 3 min 7 s |
| `test (rest)` | macOS | 4 min 49 s | 4 min 6 s |
| `test (core)` | macOS | 5 min 11 s | 8 min 8 s |
| `check` | ubuntu | 2 s | 3 s |
| Total wall time | | 14 min 35 s | |

Longest single job: 5 min 11 s. Total macOS job time: about 17.1 min, against about 12.7 min for the single job, because each job repeats checkout, toolchain install and a cold dependency build. No tests were lost: the four shards ran 31 test binaries with 854 passed and 21 ignored, against 30 binaries, 828 passed and 21 ignored for the old single job (the difference is the new `alpha_e2e` binary and tests added on `main` since).

What this showed: the jobs were short, but wall time was set by waiting for macOS runners, not by running. In this run never more than two macOS jobs ran at once, and some jobs waited 8 to 13 min for a runner (other runs and PRs share the same pool). On an idle pool the wall time would be close to the longest job plus setup (about 6 to 7 min); on this run it was 14 min 35 s, about the same as before. One run is one sample. If runner contention stays like this, fewer, larger macOS jobs (for example two balanced test jobs) would wait less and use fewer macOS minutes.

## Measured timings, two-macOS-job layout (PR #77, runs 47746520214 and 47748963532; the layout in use)

Baseline before the split (measured by the orchestrator): one macOS job running `scripts/check.sh`, about 12.7 min of a 13 to 14 min run, plus 0 to 11 min queue wait.

| Job | Run 1: cold cache | Run 2: warm cache (`shared-key: check`) |
| --- | --- | --- |
| `changes` (ubuntu) | 4 s | 4 s |
| `fmt` (ubuntu) | 15 s | 14 s |
| `swift` (macOS) | 1 min 23 s | 1 min 40 s |
| `rust` (macOS) | 15 min 11 s | 14 min 4 s |
| `check` (ubuntu) | 2 s | 2 s |
| Total wall time, including macOS queue wait | 19 min 31 s | 16 min 27 s |

Inside the warm `rust` job: clippy took about 10 s and `cargo test --workspace` about 13.5 min. The test binaries run one after another, and the largest are `tadpole-core` unit tests (207 s) and several conformance and integration binaries (30 to 130 s each). The split moves `swift` (about 1.5 min) off the critical path, but the critical path is now `cargo test`, so wall time is not much below the old single job. Cutting it further needs the test run itself to be sharded or shortened; the first `rust` run after a merge to `main` also has to save the cache under the new key.

Docs-only changes skip `fmt`, `rust` and `swift` and still report `check` green.

## The old-name pre-check (2026-12-09)

> **Removed 2026-12-09 (owner order, [test-prune.md](test-prune.md)).** The naming test (`naming.rs`, in `crates/conformance/tests/`), the old-name ubuntu script (`check-old-name.sh`, in `scripts/`), its test script and their two workflow steps were deleted: nothing in CI scans prose or tracked files for words any more. The measurement below is kept as the record of why they were added.

**Why.** [measured, [ci-measurements-2026-12-09.md](ci-measurements-2026-12-09.md) on the stabilize-ci branch] 25 of the last 80 `main` runs were red from one rule: the naming test (`naming.rs`, in `crates/conformance/tests/`) refuses the old product name in any tracked file outside its allow-list. The test needs a macOS runner, and a docs-only change runs no macOS job, so a docs line carrying the name reached `main` green (#466, run 882, 23 s) and the next push that touched code failed. [measured] on `origin/main` after #466 the test fails on exactly one line, `docs/ci-flake-audit.md:3` (fixed in #470).

# Dependency updates: what Dependabot does here and how we review it

**Status: written 2026-12-09 for the owner-approved `.github/dependabot.yml`.** The owner turned on Dependabot security updates in the repository settings and approved adding the config file as a one-file exception to the "no CI changes" rule (issue [#396](https://github.com/dills122/tadpole/issues/396)). What the file does when it runs on GitHub is [unverified] until the first Monday run; this page describes what the file asks for.

Why this matters: Tadpole can delete a worktree folder, and its promise is "no network, no telemetry" ([tenet 10](standards/core-tenets.md)). A new library is new code we did not write, so every dependency change gets a person's review, however small.

## 1. What Dependabot opens, and when

Two kinds of pull request (PR):

| Kind | Needs the config file? | When | What it is |
|---|---|---|---|
| **Security update** | No (a repository setting) | When GitHub publishes an advisory for a version we use | One PR that moves that one dependency to a fixed version. |
| **Version update** | Yes: [`.github/dependabot.yml`](../.github/dependabot.yml) | Weekly, Monday 06:00 Toronto time | Routine "a newer version exists" PRs. |

Version updates cover the two places that ship:

| Where | Ecosystem | Why it is listed |
|---|---|---|
| `/` | Cargo | The root workspace (`crates/*`): the shipped programs. |
| `/` (Dependabot reads `.github/workflows`) | GitHub Actions | The three workflow files. |

Shape of the PRs:

- **Minor and patch updates are grouped**: one PR per place per week.
- **A major update gets its own PR**, so a breaking change is never hidden in a bundle. A version-0 crate that moves to the next 0.x (for example 0.10 to 0.11) counts as breaking too: on the first run these came as separate PRs, not in the group [measured: PRs #444 to #446].
- **The cap: at most 3 open version-update PRs in total.** See "The cap" below.
- Labels: `dependencies` plus `rust` or `github_actions`. These are Dependabot's own default labels (it creates them); [unverified] until the first run.
- Commit titles start with `build(deps)` (Cargo) or `ci(deps)` (Actions).
- **Actions stay pinned by full commit SHA.** Dependabot changes the SHA and the `# vX.Y.Z` comment together. After a merge, `scripts/check-actions-pinned.sh` still passes; if a PR shows a tag instead of a SHA, that is a finding, not a merge.

### The cap

Dependabot has no repository-wide limit, only one `open-pull-requests-limit` per block. The 3-PR ceiling (owner request, 2026-12-09, after the first run opened 7 PRs at once and queued the runners) is built from the blocks:

| Block | Open PRs allowed | What fits |
|---|---|---|
| Cargo `/` | 2 | One grouped minor/patch PR plus one other (a major or a 0.x break) |
| GitHub Actions | 1 | One PR |
| **Total** | **3** | |

- When the limit is reached Dependabot opens nothing new for that block until you merge or close one.
- **Security updates are separate.** They have their own limit (GitHub's default is 10 [unverified here]) and are not counted in the 3. A security PR may therefore be a fourth open Dependabot PR.
- **To raise a limit, edit one number**: `open-pull-requests-limit` in that block of [`.github/dependabot.yml`](../.github/dependabot.yml). That is a normal PR, and it needs the owner's word because it raises how many CI runs Dependabot can queue.
- The cap was kept small by removing blocks, not only by lowering numbers: see the next list.

Not covered, on purpose (updated by hand):

- **`/vfs` and `/scripts/census`.** Separate Cargo workspaces that are not part of the product (the parked VFS experiment and the census tool). They were covered by the first version of the file and caused 4 of the first 7 PRs [measured: #440 to #443, closed]. Bump them by hand when you need to.
- **`app/` (Swift).** It has no third-party packages, and [`scripts/audit-no-network.sh`](../scripts/audit-no-network.sh) rule 5 fails if one appears. Add a `swift` block to the config in the same PR that first approves a package. I could not check offline that Dependabot's Swift support is harmless on a package with no dependencies, so it is left out until it has something to do [unverified].
- **`vfs/vendor/nfsserve`.** A patched copy kept by hand ([`vfs/DIAGNOSIS.md`](../vfs/DIAGNOSIS.md)). `vfs/Cargo.toml` asks for `nfsserve =0.11.0` from crates.io and redirects it to the copy with `[patch.crates-io]`, so a bump of that requirement would make the patch stop applying and silently lose the fix. That is one more reason `/vfs` is not covered: when you bump `/vfs` by hand, leave `nfsserve` alone.
- **`docs/gates/data/t1c/fixture`.** A measurement fixture; updating it would change old evidence.

## 2. Dependency PRs are never auto-merged

**Rule: no dependency PR is merged by a bot, by "auto-merge", or on a green check alone.** That includes security updates and patch bumps. A person (the owner, or the orchestrator under the [charter merge rule](swarm-charter.md)) reads the PR and decides. Do not turn on GitHub auto-merge for Dependabot PRs and do not add a workflow that approves them.

## 3. How to review a dependency PR

Work through this list and put the results in the PR comments. Anything you did not run, say so.

1. **Read the diff.** Only `Cargo.toml`/`Cargo.lock` (or a workflow file) should change. A Cargo PR that touches source code is not a Dependabot PR any more: stop and ask.
2. **Read the changelog.** The PR body links release notes. Look for: a removed or renamed API, a new default feature, a new build script or `unsafe`, a change of owner, a change of licence.
3. **List the new transitive crates.** In `Cargo.lock`, every added `[[package]]` block is a new dependency we now ship or build. Name each one in the review. An unexpected one (especially anything that does networking, spawns processes or has a `build.rs`) is a reason to refuse.
4. **Licence fits Apache-2.0.** Run `scripts/check-deps.sh` if `cargo-deny` is installed (`cargo install --locked cargo-deny`; the script never installs it). It checks licences, bans and sources against [`deny.toml`](../deny.toml), offline. Exit code 2 means cargo-deny is missing and **nothing was checked**; do not read that as a pass. For a hand bump in `vfs` or `scripts/census`, pass the directory: `scripts/check-deps.sh vfs`.
5. **The no-network audit still passes**: `scripts/audit-no-network.sh`. It fails if a network crate enters the tree of the shipped programs (tenet 10).
6. **Build and tests are green.** The PR's `check` is the cheap Linux tier only (see section 5). For a Cargo change to the root workspace, run `scripts/check.sh fast` locally, or add the `run-mac` label so the macOS jobs run on this PR before merging (see [ci.md](ci.md)).
7. **For an Actions PR**: the new SHA belongs to the tag in the comment (open the action's release page and compare), and `scripts/check-actions-pinned.sh` prints no finding. First-party actions only, per the release workflow's rule.
8. **For a security update**: say in the review which advisory it fixes and whether the shipped programs reach the vulnerable code. Reaching it is [inferred] from reading, not [measured] unless a test shows it.
9. **A major bump gets a real look**, and usually its own follow-up: the PR may not build until code changes. Do not edit the Dependabot branch; open a normal PR that does the migration, or close the bot PR with a note.

Merge only when all of the above are answered. Record the decision on the PR; a decision to refuse a dependency gets an ignore rule (section 4).

## 4. Ignoring a dependency or a version

Add an `ignore` list to the block in `.github/dependabot.yml` and say why in a comment. Changing that file is a normal PR (the "no CI changes" rule has an exception for this one file only).

```yaml
    ignore:
      # We stay on 1.x until the migration issue is done (link the issue here).
      - dependency-name: "example-crate"
        update-types: ["version-update:semver-major"]
      # Skip one bad release only.
      - dependency-name: "other-crate"
        versions: ["2.3.1"]
```

Closing a Dependabot PR with the comment `@dependabot ignore this major version` (or `this minor version` / `this dependency`) does the same without editing the file; Dependabot remembers it on its side. Prefer the file when the reason should be visible to the next person.

An ignore rule does not hide a security advisory: security updates are separate and still open a PR [inferred from GitHub's documentation; unverified here].

## 5. How this fits the compute rule

macOS runners are scarce ([tenet 16](standards/core-tenets.md), [ci.md](ci.md)). A PR runs only the cheap Linux jobs; the macOS jobs run on `main`, nightly, on a manual start, or on a PR that carries the `run-mac` label. Dependabot does not add `run-mac`, so **a Dependabot PR runs only the cheap Linux jobs.** Green there is not proof the Cargo change builds on macOS. Before merging a Cargo update to the root workspace, either add `run-mac` (the PR then runs the macOS jobs on this and every later push) or merge and watch the `main` run, fixing forward the same day as for any PR. Dependabot's own pushes and rebases never add the label.

At most 3 open version-update PRs in total, weekly, grouped: that is on purpose a slow trickle so review and CI stay cheap.

## 6. What to do about a security alert

1. **Open the alert** (repository Security tab, Dependabot alerts) and read the advisory: which crate, which versions are affected, which fixed.
2. **Is the crate in what we ship?** `cargo tree -e normal --offline -i <crate>` from the repository root shows what pulls it in. A crate used only in `vfs/`, `scripts/census` or a dev-dependency does not ship, but still deserves the update (by hand: those folders are not covered by version updates; a security alert still names them).
3. **If Dependabot opened a security PR**, review it with section 3 and merge it by hand. Security PRs are the one kind to review promptly, not skip.
4. **If it did not** (no fix exists yet, or the update does not fit the version range), do not suppress the alert. Open an issue with the advisory link, the affected path, and the plan (wait, pin, or replace the crate). Do not use an `ignore` rule to make an alert quiet.
5. **If the vulnerable code is reachable from the shipped programs,** tell the owner the same day. Whether to cut a fixed release is the owner's decision.
6. The advisory check in `scripts/check-deps.sh --advisories` is a report, not a gate; it needs the network once to fetch the advisory database, so run it by choice, never from a test.

## 7. What is not here (needs the owner)

A `cargo-deny` job in CI (the second half of issue #396) is **not** part of this change. Adding or editing a workflow file needs the owner's word under the [charter](swarm-charter.md). Until then, the policy check is the local script in step 4 of section 3.

Related: [trust and provenance design](design/trust-and-provenance.md) (section 4.3, Pinning), [trust.md](trust.md), [ci.md](ci.md).

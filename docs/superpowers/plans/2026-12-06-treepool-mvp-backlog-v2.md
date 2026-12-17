# Treepool MVP Backlog v2

2026-12-06 · supersedes [backlog v1](2026-12-05-treepool-mvp-backlog.md) · for the autonomous implementation swarm

> **For agentic workers:** read [AGENTS.md](../../../AGENTS.md) and the [swarm charter](../../swarm-charter.md) first. The charter holds the rules; this file holds the work. One item per worker. Write the failing test first. Commit only on your own `ao/` branch and open one PR to main. Never merge: the orchestrator merges under the charter's merge rule.

**What changed from v1.** v1 stays as written and is marked superseded at its top. Item ids carry over. v2 adds the items that the four design reviews and the owner's decisions of 2026-12-06 created, fixes the Gate 1 numbers, reworks the remaining phases around re-share being **off**, and adds a wave plan. Where v1 and v2 disagree, v2 wins. Sources: [tech design](../../design/tech-design.md) (revision 3, updated 2026-12-06), [MVP design](../specs/2026-12-05-treepool-mvp-design.md), [use cases](../../use-cases.md), [Gate 0](../../gates/gate-0.md), [brief](../../brief.md) entry "2026-12-06 swarm preparation decisions" [S87].

## Carried unchanged from v1

These sections of [v1](2026-12-05-treepool-mvp-backlog.md) apply as written: **Global Constraints**, **Review Focus** (items 1 to 5), **Repository layout**, **Contracts frozen at Gate 0** and **Parallel lanes**. Two additions:

- **Review Focus, added in v2.** 6. An early writer or a staged change landing in a worktree between registration and publication must never be overwritten [E20]. 7. A journal entry must survive a crash or full disk, and a torn tail must never block replay or hide a half-built worktree [E21, 1.11]. 8. A killed shim must not orphan a Git child or leave a path that looks finished [E22]. 9. Mode, group, ACL and extended attributes of a created file must equal what plain Git writes [E23]. 10. Every number used at a gate comes from raw data in the repository, from fresh paired images, with the arm order alternated [E1, 1.8r, G1].
- **Path exemption.** Adding one `pub mod x;` line to a parent `mod.rs`, `lib.rs` or `main.rs`, and adding a dependency to the item's own crate `Cargo.toml`, does not count as sharing a path. Two items in one wave may both do so; the second rebases. Nothing else is exempt. `Cargo.lock` follows v1 worker rule 7.
- **Evidence paths.** Results go in `docs/gates/evidence/<id>.md`. Raw data goes in `docs/gates/data/<id>/`. Aggregates only; no private repository content or paths (charter, data rules).

## Owner decisions of 2026-12-06 (summary)

Recorded in the [brief](../../brief.md) [S87] and the tech design's [Decided 2026-12-06](../../design/tech-design.md#decisions). Numbered as the owner listed them.

1. PR 39 (1.10, re-share engine) is merged dormant. Re-share is **off by default**; strict idle policy stays the default; Unknown never means Yes. Adoption that depends on re-share is unavailable until E4 and E5 resolve.
2. D8: Gate 1 is creation-only numbers with re-share off; S2's idle-disk return is reported separately.
3. D9: before Gate 1 fix E21, E22 and E20.
4. D1: prototype the hidden creation path plus `git worktree move`; adopt it or relabel S3 (rule in E20).
5. D4: test `CLONE_NOXATTR`; one policy for creation and re-share (E23).
6. D3: typed Delegate outcome and an "unmeasurable" slot, a frozen-trait change at Gate 1, before any space number is published.
7. D5: Network Volumes privacy approval granted; the owner performs it in System Settings; V.1 resumes after the owner confirms.
8. D6: editor-scan multiple 1.5× with an absolute floor of 250 ms (decided 2026-12-06 [S88]). Q4 and Q5 stay open and block only Phase 6 signing and notarization.
9. D7: Tier A in the MVP app; a Tier B spike after Gate 1, conditional on writer safety; no Tier C. **Superseded 2026-12-07 (Tier B part only):** Tier B for npm and yarn classic is an MVP item, built (not spiked), opt-in and off for the alpha; see [Tier B items](#tier-b-dependency-sharing-items-added-2026-12-07). The text above stays as the record.
10. D10: lock the worktree's `index.lock` only for the index-refresh step; decide whole-batch locking after E19 and E4.
11. Gate 1 numbers: see [Gate 1](#3-gate-1-fixed-pass-lines).
12. The owner confirms the final census list. The owner also confirmed (decided 2026-12-06 [S88]) that the listed repositories may be cloned into disposable temp directories: copies only, nothing from the list enters Git.

**Update 2026-12-08 (owner, [brief](../../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#192](https://github.com/dills122/tadpole/issues/192)): the VFS track (V.1 to V.6) and Gate 2 are parked, not scheduled.** No Track V item is queued, there is no Gate 2 pause, and no Gate 2 record will be written unless the owner restarts the track. Everything below about Track V, V.1 to V.6 and Gate 2 is kept as the 2026-12-06 record and reads as history, not as a plan. Gate 1 and Gate 5 pauses are unchanged.

**Swarm scope (owner, 2026-12-06).** The swarm may implement the remaining phases, **pausing and reporting to the owner at Gate 1, Gate 2 (VFS promotion decision) and Gate 5**. At most 6 concurrent workers. No heartbeat: the orchestrator is woken by worker reports. **Done** = Gate 5 passed plus a pilot-ready build (packaging and notarization wait on Q4; the pilot 6.3 needs the owner's machine and agents and is a human-involved step).

---

## 1. Status of every v1 item

"Merged" gives the PR on main (`ebb65d0`). "Open" means no merged PR. Notes mark partial work.

> **Update 2026-12-06 (later, main at `37c270e`).** This table is the status as first written. Rows whose status changed carry a **Now** note; earlier cells stay and are superseded where a **Now** note says so. The status of every v2 item (E-items, 1.8r, V.1 and the tracked FLAKES item) is in [Status update 2026-12-06 (later)](#status-later) below the table.
>
> **Update 2026-12-08 (main at `d872ea9`).** The latest status is the [status update 2026-12-08](#status-2026-12-08), which covers PRs #55 to #152. Where its tables and this one differ, the later table wins; the cells here stay as written.

| v1 item | Status | Notes |
|---|---|---|
| 0.1 Workspace scaffold | Merged #2 | CI workflow #6, Swift tests in check #7, APFS volume required in CI #20 |
| 0.2 Domain types and trait | Merged #3 | `ContractOptions` pre-freeze #11. Frozen at Gate 0 |
| 0.3 RPC schema, golden, stub | Merged #5 | `settings.get` repo id #12, `not_implemented` kind #31, `settings.set` transaction #32 |
| 0.4 Fixture generator | Merged #4 | |
| 0.5 Oracle harness | Merged #8 | Flake fixes #33, #36 |
| 0.6 Scenario runner, S1, S2 | Merged #9 | |
| 0.7 Gate 0 review | Done 2026-12-05 | Record merged #14 |
| 0.8 Physical extent measurement | Merged #13 | #20, #36 |
| 1.1 Volume probe | Merged #15 | |
| 1.2 Verified clone primitive | Merged #23 | Xattr gap: E23. **Now:** E23 merged #47 (mismatching files are left to Git) |
| 1.3 Git inspector | Merged #19 | |
| 1.4 Eligibility engine | Merged #25 | |
| 1.5 Clone backend `create_view` | Merged #34 | Early-writer exposure: E20. Journal: E21. **Now:** E21 merged #45, E20 merged #54 |
| 1.6 `git-shim` | Merged #29 | Passthrough with a dispatch seam; create dispatch not wired. Signals: E22. **Now:** E22 merged #44; create dispatch still not wired into the shipped shim binary |
| 1.7 Parity suite on the clone arm | Merged #38 | 14 of 15 parity cases. Two cases `#[ignore]`d: xattr (→ E23) and S2 idle-disk return (→ 1.7b). **Now:** the xattr case is un-ignored, 15 of 15 (E23, #47); the S2 idle-disk case stays ignored (→ 1.7b, open) |
| 1.8 Burst, conflicting edits, parallel writers | **Open** (superseded: **Now** reworked as 1.8r, merged #49) | WIP harness on `origin/ao/swarm-conformance/swarm-s3-s5` (commit `f51f4d5`), no PR, numbers unreviewed. → 1.8r |
| 1.9 Idle detector | Merged #27 | Policy and typed Unknown reason #37 |
| 1.10 Reversible re-share | Merged #39 | **Dormant, off by default** (decision 1). Follow-ups E18, E19, E25, E23b |
| 1.11 Creation journal and recovery | **Open** | File journal exists in `backend.rs`; replay not done. Hardened by E21 first. **Now:** E21 (#45) and E20 (#54) are merged, so its dependencies are met; not started or no PR. It also owns recovery of a preserved or hidden E20 build |
| 1.12 Build-heavy scenario (S6) | **Open** | |
| Gate 1 | **Open** | Fixed pass lines below. Record: G1 |
| 2.1 Registry and journal store | Merged #17 | |
| 2.2 Daemon skeleton and RPC server | Merged #26 | 3 of 15 methods real; the rest answer `not_implemented` and are wired by the items that own them |
| 2.3 Enrollment, pause, resume | Merged #35 | |
| 2.4 Reconcile loop | **Open** | |
| 2.5 CLI | **Open** | Stub `main.rs` only |
| 2.6 Launcher coverage reporting | **Open** | |
| 2.7 Adoption engine | **Open** | Reworked as 2.7r |
| 2.8 Restart recovery | **Open** | |
| 2.9 Release and remove-from-app | **Open** | |
| Gate 2 | **Parked, not scheduled** (owner 2026-12-08; was Open) | |
| 3.1 App skeleton and client | Merged #18 | |
| 3.2 All repositories view | Merged #24 | Wiring #28 |
| 3.3 Repository and worktree view | Merged #30 | |
| 3.4 Enroll, coverage, pause, resume, remove dialogs | **Open** | |
| 3.5 Settings and attention | **Open** | |
| 4.1 Space accounting | **Open** | Needs E24 and D3 |
| 4.2 Low-space policy | **Open** | |
| 4.3 Merge target and ancestry | **Open** | |
| 4.4 Activity and inactivity | **Open** | |
| 4.5 Cleanup classification | **Open** | |
| 4.6 Space and cleanup screens | **Open** | |
| 5.1 to 5.5 Removal | **Open** | |
| Gate 5 | **Open** | |
| 6.1 to 6.5 Release | **Open** | 6.1 split in v2 |
| V.0 Mount mechanism study | Merged #16 | Sources and owner answers #21 [S86] |
| V.1 Read-only passthrough, 10-worktree measurement | **Parked, not scheduled** (owner 2026-12-08; was Open) | Targets merged #22. Passthrough server and harness on `origin/ao/nfs-loopback-v1/passthrough`, no PR. Blocked until the owner confirms D5. **Now:** server and harness merged #42; first run aborted and invalid, results write-up merged #43; diagnosis (descriptor limit, tracker patch, `--diagnose`) merged #46; the owner approved a corrected plan 2026-12-06 [S89]; the fixes PR and the owner's corrected run are **queued**, no corrected number exists. See [VFS status](../../design/tech-design.md#vfs-status) |
| V.2 to V.6 | **Parked, not scheduled** (owner 2026-12-08; was Open) | |

<a id="status-later"></a>

### Status update 2026-12-06 (later, main at `37c270e`)

Checked against `gh pr list --state merged` (PRs 1 to 54, none open). "Merged" gives the PR. "Queued" means the owner or orchestrator has decided it should run and no PR exists. "Not started" means no PR exists and nothing in the record says it is in flight; a running worker is not visible from the repository, so the orchestrator's own board wins where it differs. This is a status record, not a re-plan: the wave plan in section 7 is unchanged.

**Merged since the first status table**

| Item | PR | Note |
|---|---|---|
| Prep for the swarm (backlog v2, charter, tech design) | #40 | |
| Charter: self-mend exception [S88] | #41 | |
| V.1 passthrough server and Terminal measurement script | #42 | |
| V.1 results write-up, aborted partial run | #43 | Invalid measurement; see [vfs-v1.md](../../gates/vfs-v1.md) |
| E22 Shim signals and process groups | #44 | Open change request: `backend.rs` `run_git` still kills only the direct child |
| E21 File-journal durability and torn tails | #45 | Power loss [unverified] |
| V.1 diagnosis: descriptor limit, tracker patch, `--diagnose` | #46 | |
| E23 Xattr and metadata parity | #47 | No `CLONE_NOXATTR` on macOS 26.6.2 [measured]; mismatches left for Git; 15 of 15 |
| E0 Census | #48 | [e0.md](../../gates/evidence/e0.md) |
| 1.8r S3, S4, S5 at 10 worktrees | #49 | S4 and S5 5 of 5; S3 Pending until complete; clone arm about 6× plain Git in the burst [measured]; E1 profiling pending |
| E26 Relative `core.hooksPath` | #50 | New item found by E0 F1; census follow-up #52 |
| E13 Git prune on an offline volume | #51 | Lock recommendation [PROPOSED] |
| E0 follow-up: census tests follow E26, evidence addendum | #52 | 15 of 18 Eligible, an upper bound [inferred] |
| E24 Device-scoped extent inventory | #53 | Prerequisite of 4.1 |
| E20 No overwrite of an early writer; D1 prototype | #54 | Hidden path not adopted; S3 relabelled |
| 1.10 Reversible re-share (earlier PR, listed for completeness) | #39 | Dormant, off by default |

**v2 items**

| Item | Status |
|---|---|
| E21, E22, E20 (pre-Gate-1 fixes, D9) | **Merged** #45, #44, #54. D9 is complete |
| E23 | **Merged** #47 |
| E26 | **Merged** #50 (and #52) |
| E13 | **Merged** #51 |
| E0 | **Merged** #48, #52 |
| 1.8r | **Merged** #49 |
| E24 | **Merged** #53 |
| E1 Creation-speed reconciliation | Not started. Dependency 1.8r merged. Both existing measurements say the clone arm is about 6× plain Git (1.8r burst; E20 width 1); the cause is not profiled |
| E15 Indexer load during a burst | **Queued.** Dependency 1.8r merged |
| E6-lite Metadata slope | **Queued.** Dependency 0.8 merged |
| E17 Cold versus warm cache | Not started. Needs E1 |
| E16a Convergent-update decay | Not started |
| 1.7b S2 idle-disk return | Not started |
| 1.11 Creation journal and recovery | Not started. Dependencies E21, E20 and 1.10 merged |
| 1.12 Build-heavy scenario (S6) | Not started. Dependencies 1.5 and 1.8r merged |
| D3c, G1 | Not started. D3c needs all pre-Gate-1 code items merged and the owner's written approval of the exact types **Now (2026-12-06): D3c owner-approved 2026-12-06** ([change request](../../gates/evidence/d3c-change-request.md), [S92]); the approval condition is met and the superseded wording above stays as written. D3c still waits for every W1 to W3 code item to be merged or stopped. G1 not started. |
| E7, E14, E18, E19, E25, E4, E5, E8, E12, E16b | Not started (re-share lane and overflow items, unchanged) |
| FLAKES (new, below) | **Queued** |
| V.1 corrected-run fixes (new, below) | **Queued**; then the owner's run |
| Phases 2 to 6 other than those listed in section 1 | Unchanged from section 1 |

**Wave plan status (section 7 stays as written).** W1: E21, E22, E23, E0 and 1.8r merged; the flex slot ran E13 (merged) and V.1 items (merged #42 and #46); E26 is an addition found by E0, not in the wave table. W2: E20 and E24 merged; **E1, E15 and E6-lite are not merged**, so the W2 rule "E20, E1, E0 must be merged before the next wave" is **not yet met** (E1 outstanding). W3 and later: not started.

<a id="status-2026-12-08"></a>

### Status update 2026-12-08 (main at `d872ea9`)

Written 2026-12-08, when the owner paused for the night. Checked against `gh pr list --state merged` on `origin/main` at `d872ea9` (PR #152). It covers the PRs **after the previous status update** (main at `37c270e`, PR #54), so #55 to #152. **Nothing above is rewritten**: earlier tables and **Now** notes stay as written and are superseded only where a row below says so. This is a status record, not a re-plan; the wave plan in section 7 is unchanged. Decisions behind it: [brief](../../brief.md) entries of 2026-12-07 and 2026-12-08, sources [S94 to S104](../../sources.md). "Open" means no merged PR. Four PR numbers in the range are not merged and are closed: #87, #103, #108, #136 (#136 appears superseded by #137, same title). One PR is open: **#153** (re-run of the T1c capture rows with the real idle scan, FIX-3).

**Merged PRs since the last status update (#55 to #152)**

| Area | PRs (merged) | What |
|---|---|---|
| Planning, brand and docs | #55, #57, #66, #74, #75, #80, #105, #106, #109, #111, #112, #132, #134, #137, #141, #79 | planning docs refresh; D3c approval record; Tadpole name decision; README rewrites; brand kit; node dependency spike; UX-2 alpha guide; R1b availability and answer; PLAN-1 (Gate 1 answers, Tier B scoped); R1 change request (now approved); pnpm engine note and rev 2; usability pass 1; alpha end-to-end flow and tester guide |
| Contract and clone backend | #72, #58, #73, #88 | D3c typed `Delegate` outcome and `Unmeasurable` slot (**D3c merged**); 1.11 crash recovery; 1.6b the shim creates worktrees through the clone backend; E1b directory-move publish |
| Gate 1 evidence | #59, #60, #61, #65, #70, #85, #90, #91, #93, #94, #95, #96, #102, #107, #115, #116, #135 | 1.12 S6; 1.7b; E1; E6-lite harness (#65) and data (#90); E17 harness (#70) and data (#91); E15; E1b evidence; test fixes #94 and #96; **G1 record (#95)**; CORPUS-1; G1b line 4; E7; E18 mapping regression (#116) and its deterministic forward check (#135) |
| Gate 1c, 1d and Node, Rust research | #119, #138, #139, #146, #147 | G1c T0 (NO-GO), NC0/NC1 re-run (GO), NB1 (NO-GO as registered), SPIKE-RUST, G1d non-Node line 4 |
| Track V | #62, #63, #64 | V.1 corrected-run fixes; V.1 corrected-run results (all three targets met, with caveats); V.2 durability prototype |
| Flakes and CI | #71, #86, #89, #114, #118, #120, #77, #104, #117 | FLAKES and follow-ups, red-main fixes, scratch-directory refusal, injected clock; CI parallel jobs (#77), path gating (CI-3, #104), tiered gate (CI-5, #117) |
| Daemon and core | #56, #69, #83, #98, #101, #110, #113, #81, #82, #121, #123, #124, #125, #126, #127, #128 | 2.4 reconcile; 2.2b RPC wiring; 2.6 coverage; 4.1 SPACE-1; DAEMON-1; 4.5 groups; 2.7r detect-and-report; 4.4; 4.3; 4.2 admission policy; 5.1 removal; 2.8 restart recovery; 5.2 bulk cleanup; 2.9 release; 5.4 collection; 5.3 force removal |
| Wiring and fixes | #131, #133, #140, #142, #144, #145, #152 | **WIRE-1**; **APP-WIRE-2**; **SHIM-2** (form 1); **FIX-1**; **FIX-2** (B1, #144); **PERF-1**; **FIX-3** |
| Shim and CLI | #100, #68, #99, #67, #76, #92 | SHIM-1; 2.5 CLI; UX-1; demo (#67), its review fixes (#76) and a stale-image-directory test fix (#92) |
| App | #84, #78, #97, #122, #129, #130 | 3.4 dialogs; ALPHA-APP; APP-2; 4.6 space and cleanup screens; 5.5 removal screens; 3.5 settings and attention |
| Tier B (dependency sharing) | #143, #148, #149, #150, #151 | **T1a** key and adapters; **T1b** seed store and rollback; **T1c** conformance; **T2a** shim hook; **T2b** accounting and `treepool deps status` |

**v1 items whose status changed since the first table** (the first table and its **Now** notes are kept; read this table as the latest)

| v1 item | Status at `d872ea9` | Notes |
|---|---|---|
| 1.6 `git-shim` | Create dispatch **wired** (1.6b #73, SHIM-1 #100) | Supersedes "create dispatch not wired". SHIM-2 form 1 #140 |
| 1.7b S2 idle-disk return | **Merged** #60 | |
| 1.11 Creation journal and recovery | **Merged** #58 | |
| 1.12 Build-heavy scenario (S6) | **Merged** #59 | G1b is #107 |
| Gate 1 | **Run, does not pass as written** (record #95, G1b #107) | Line 2 MISS, line 4 MISS; the owner accepted proceeding with both recorded ([brief](../../brief.md#2026-12-07-gate-1-owner-answers-and-tier-b-scoped-as-an-mvp-item), [S94]). Supersedes "Open". No pass line changed |
| 2.4, 2.5, 2.6, 2.7r, 2.8, 2.9 | **Merged** #56, #68 (and #99), #83, #113, #124, #126 | 2.2b RPC wiring #69; DAEMON-1 #101 |
| Gate 2 (VFS promotion) | **Parked, not scheduled** (owner 2026-12-08; was Open, owner's) | V.1 corrected run #63, V.2 prototype #64 are the inputs; no Gate 2 record |
| 3.4, 3.5 | **Merged** #84, #130 | APP-2 #97, ALPHA-APP #78 |
| 4.1 to 4.6 | **Merged** #98, #121, #82, #81, #110, #122 | 4.1 is SPACE-1 |
| 5.1 to 5.5 | **Merged** #123, #125, #128, #127, #129 | 5.2 bulk, 5.3 force, 5.4 collection. Wired into the daemon by WIRE-1 #131 and into the menu bar by APP-WIRE-2 #133 |
| Gate 5 | **Open**, owner's | The Phase 5 items are merged; there is no Gate 5 record in the repository |
| 6.1a, 6.2 to 6.5 | **Not started** (no PR) | 6.1a waits for R1 and Gate 5 |
| 6.1b Signing and notarization | Still human-only; **no longer blocked on the owner's answers** | Supersedes "blocked on Q4 and Q5": the owner has an Apple Developer account and the app is open source ([brief](../../brief.md#2026-12-08-license-copyright-holder-apple-developer-account-and-open-source), [S98]). The owner performs signing; no secret goes in the repository |
| V.1 | **Corrected run done, merged** #62, #63 | Supersedes "queued" |
| V.2 | Prototype **merged** #64 | V.3 to V.6: no merged PR |

**v2 items whose status changed since the 2026-12-06 (later) update**

| Item | Status | Notes |
|---|---|---|
| E1 | **Merged** #61 (E1b #88, evidence #93) | The W2 rule "E20, E1, E0 merged" is now met |
| E15, E6-lite, E17 | **Merged** #85; #65 and #90; #70 and #91 | |
| D3c | **Merged** #72 | Owner-approved 2026-12-06 [S92] |
| G1 | **Run** #95 | See Gate 1 above |
| E7, E18 | **Merged** #115; #116 and #135 | Re-share stays dormant |
| FLAKES | **Merged** #71, #86, #89, #114, #118, #120 | Supersedes "Queued". One flake-fix item is an open owner question, see below |
| V.1 corrected-run fixes | **Merged** #62 | Supersedes "Queued" |
| E1c, E1d, E16a, E14, E19, E25, E4, E5, E8, E12, E16b | **Not started** (no PR) | E1c and E1d are post-pilot and not blocking, unchanged |
| R1 rename to Tadpole | **Not started.** Change request **approved as written** (2026-12-07, items A to J, prefix `io.github.dills122.tadpole`) | Slot confirmed: alone, **after the usability pass and before 6.1a**. The usability pass is done (#141). The request file still says DRAFT until R1 updates it. [Brief](../../brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed), [S97] |
| R1b | **Answered** 2026-12-07 | Already recorded above; [S95] |

**New items since the 2026-12-06 (later) update, and Tier B**

| Item | PR | Status | Note |
|---|---|---|---|
| WIRE-1 | #131 | **Merged** | Daemon wires removal, cleanup, recovery and collection |
| APP-WIRE-2 | #133 | **Merged** | Space, Cleanup, Remove and Force remove reachable from the menu bar; Settings and attention entry |
| SHIM-2 | #140 | **Merged, form 1 only** | `worktree add -b <new> <path> <remote-tracking ref>`. **Form 2** (`add <path> <existing-branch>`) **skipped by the owner**: it needs the frozen `Target::ExistingBranch` ([S103]) |
| FIX-1 | #142 | **Merged** | Usability pass 1: M2, M4, m1, m3, m4, m5 |
| FIX-2 | #144 | **Merged** | B1: remove clean, settled worktrees (option B) |
| FIX-3 | #152 | **Merged** | Real-Mac idle: ignore refused system agents |
| PERF-1 | #145 | **Merged** | Skip Apple's Git launcher for the Git Tadpole spawns; [perf-1.md](../../gates/evidence/perf-1.md) |
| M3 CLI `remove`, cleanup, space, settings | none | **Deferred** by the owner | App-only for the MVP ([S103]) |
| T0 | #119, #138 | **Done, two records** | 2026-12-07 NO-GO ([gate-1c.md](../../gates/gate-1c.md)) **kept as written**; the 2026-12-08 re-run with NC-G1 and NC-G2 is a **GO** on the registered numbers, line 4 still not evaluable (2 census repositories qualify) |
| T1a | #143 | **Merged** | |
| T1b | #148 | **Merged** | |
| T1c | #149 | **Merged**; follow-up **#153 open** | #153 re-runs the capture rows that used a test-only idle fallback, now with the real scan |
| T2a | #150 | **Merged** | |
| T2b | #151 | **Merged** | |
| T2c Schema: settings and reporting | none | **Open, gated.** Not started | Frozen files. Needs the owner's **written approval of CR-DEPS-1 and CR-DEPS-2** at a gate window. Not given |
| T3 Acceptance, line 4 re-run | none | **Open, gated** | Held with T2c on the owner's approval. Section 11 lists T3's dependencies as T0, T1b, T1c and T2a, not T2c; the hold on the approval is the current rule, not a v2 dependency. Line 4 is "not evaluable" while fewer than 3 census repositories qualify |
| pnpm engine (NB1 and later) | #139 | **On hold.** NB1 **NO-GO as registered** | Owner chose the seed clone as the Node path [S102]. Option D (own package manager) **struck** [S100]. `tadpole node setup` (opt-in) idea kept, not scheduled |
| SPIKE-RUST | #146 | **Done** | M1, M2, M3 NO-GO as pre-registered; M1b exploratory candidate, one run. No product item. Follow-up is an open owner question |
| G1d | #147 | **Done** | 1 of 5 non-Node repositories at 50% |
| License, NOTICE, brand note | none | **Decided, not written** | Apache-2.0, brand all-rights-reserved, holder "Tadpole contributors"; files land with 6.1a [S98] |
| Dogfood trial | none | **Approved, not started** | One reversible login-shell `PATH` line, only after the shim pass-through comparison is PASS; the owner restarts Agent Orchestrator [S103] |

**Superseded text, kept where it stands.** "Create dispatch not wired" (1.6 row); "Open" for Gate 1 and for 1.7b, 1.11, 1.12, 2.4 to 2.9, 3.4, 3.5, 4.1 to 4.6 and 5.1 to 5.5 in the first table; "Queued" for FLAKES and the V.1 fixes; "6.1b blocked on Q4 and Q5"; section 11's T0 line "its pre-registered go rule decides" (the rule was applied twice, see T0 above); the Tier B order "T0 first and alone" (done). The 2026-12-07 NO-GO verdict of Gate 1c stays on record.

**Open owner questions (not decisions).** Full text in the [brief](../../brief.md#2026-12-08-open-owner-questions-at-the-end-of-the-2026-12-08-session).

1. **T2c schema change:** approve or change CR-DEPS-1 and CR-DEPS-2. Blocks T2c and T3.
2. **The flake-fix item:** waiting for an owner decision. The exact question is on the orchestrator's board, not in this repository.
3. **Rust build output against Gate 1 line 4, and the M1b follow-up:** whether a Rust build output enters the line 4 claim, and whether to run the pre-registered M1b follow-up ([rust-target.md](../../gates/evidence/rust-target.md#recommendation)).
4. **Two old unmerged branches:** `ao/clone-backend/reshare` and `ao/swarm-conformance/swarm-s3-s5`. Keep or delete.

---

## 2. New and reworked items

Item format as in v1, plus **Done check** (what a reviewer or the orchestrator verifies before merge). Every item's common done check is: `scripts/check.sh` exits 0, the PR diff stays inside **Owns** (plus the path exemption), no frozen file is touched, and the native review approved the exact head. Item-specific checks are listed in addition. "Evidence" means a file under `docs/gates/evidence/` with raw data committed under `docs/gates/data/`.

### Pre-Gate-1 fixes (decision 3, D9)

#### E21 File-journal durability and torn-tail tolerance
- **Owns:** `crates/core/src/clone/journal.rs` (new), `crates/core/src/clone/backend.rs`, `crates/core/src/clone/backend/tests.rs`. Moves `FileJournal` and the op-record code out of `backend.rs` into `journal.rs`; no behaviour change besides the fixes.
- **Produces:** per the 2026-12-06 state of the code, the journal now fsyncs each entry (PR 39, [worker-reported]); verify that on the creation steps and fix what remains. A torn final line is ignored and repaired on the next append; damage in the middle is still rejected. An op record that fails to parse is surfaced as Unknown, never dropped. A step Done with no next Intent is reported as an unfinished operation, never as completed. The op record lists the files of the operation. The file journal is the authority for shim operations; SQLite mirrors it by operation id (answers U10). Process-crash and power-loss guarantees are stated separately.
- **Test:** kill between steps and inside steps; a torn tail; a full volume on append; two restarts; an unparsable op record; a registered, empty worktree with `register Done` and no `stage Intent`. **Pins review focus 7, 2.**
- **Depends on:** none (1.5 and PR 39 are merged).
- **Done check:** a test per case above exists and passes; `recover` on the repaired journal never reports an unfinished creation as complete.

#### E22 Shim signal handling and process groups
- **Owns:** `crates/git-shim/`, `crates/core/src/git/command.rs`.
- **Produces:** SIGINT and SIGTERM in the shim set the existing cancel token; Git children run in their own process group and are killed with it; a retry after a kill sees a Pending, recoverable state, never a finished-looking path. Behaviour for passthrough (exec) is unchanged.
- **Test:** kill the shim at every journal step and retry; a timed-out harness kill does not orphan `git checkout-index`; exit status and output of passthrough still equal real Git. **Pins review focus 8.**
- **Depends on:** none.
- **Done check:** the kill-at-each-step test passes with no leftover child process (checked by process listing in the test).

#### E20 Creation publication that cannot overwrite an early writer, with the D1 prototype
- **Owns:** `crates/core/src/clone/backend.rs`, `crates/core/src/clone/backend/tests.rs`, `crates/core/src/clone/publish.rs` (new), `crates/conformance/traces/parity/early-writer.toml` (new).
- **Produces:** an occupied destination is a preservation failure, never silently handed to `checkout-index -f`. Prototype of D1's hidden creation path: build in an operation-owned directory, register and fill there, then `git worktree move` into place, publishing without replacing anything. Exercise an editor save and a separately staged change between registration and fill; keep the case-only and Unicode collision fixtures against Git passing. Also test whether plain Git has the same exposure (a labelled [measured] result either way).
- **Decision rule (owner, decision 4).** Adopt the hidden path if, across interruption (kill at every step, then retry), Git registration and the caller's final path stay correct and no worktree is visible under the final name until complete, **and** creation latency at 2,000 files holds the Gate 1 line (≤ max(1.5 × Git median, Git median + 250 ms)). Otherwise do not adopt it: keep the in-place path with the preservation failure, and relabel S3 as "no worse than plain Git, flagged Pending until complete". The worker reports the measured result; the orchestrator applies the rule and records the outcome in the evidence file. A latency miss measured on the prototype is a result, not a reason to loosen the rule.
- **Test:** early editor save and early staged change survive; occupied destination fails visibly; kill-at-each-step leaves a recoverable state; collision fixtures pass; parity suite unchanged. **Pins review focus 6, 2, 1.**
- **Depends on:** E21 (shares `backend.rs`).
- **Done check:** evidence `docs/gates/evidence/e20.md` states the rule's outcome with numbers and raw data; both early-writer tests pass; the S3 wording is updated to match the outcome in the same PR (`docs/use-cases.md` is not edited here; the orchestrator opens a docs change).
- **Outcome (merged #54; recorded 2026-12-06).** Rule applied as written. Interruption half **met** (14 of 14 kill points). Latency half **not met** [measured]: 3,193 ms at 2,000 files against the 736 ms line for a Git median of 486 ms (in place 3,158 ms; pre-E20 code 3,299 ms; 6 fresh images, shared host). **Hidden path not adopted**: default `Publication::InPlace`, prototype kept as opt-in. S3 relabelled in [use-cases.md](../../use-cases.md#s3-relabelled-2026-12-06-e20-decision-rule) and recorded in the [brief](../../brief.md#2026-12-06-e20-outcome-early-writer-overwrite-closed-hidden-path-not-adopted-s3-relabelled). Plain Git has the same early-writer exposure [measured, 3 of 3]. Superseded: "the orchestrator opens a docs change" (this is it).

### Cheap checks and parity

#### E23 Xattr and metadata parity (`CLONE_NOXATTR`)
- **Owns:** `crates/core/src/clone/primitive.rs`, `crates/conformance/traces/parity/xattr.toml`, `crates/conformance/tests/parity.rs`.
- **Produces:** test of `clonefile` with `CLONE_NOXATTR` (flag behaviour is [unverified] until tested): no source xattrs, no data blocks allocated. Compare full mode, gid, inherited ACL and xattrs against plain Git under the same umask. If parity holds, the primitive uses the flag. Otherwise any file whose metadata cannot be matched is left for Git to fill. Blob verification on mutable sources stays. The ignored xattr parity test is un-ignored and passes (15 of 15).
- **Test:** the parity suite at 15 of 15; a read-only peer file; a file with a group or ACL difference. **Pins review focus 9.**
- **Depends on:** none.
- **Done check:** evidence `e23.md` records the policy chosen and the measurements; `parity` shows no ignored xattr case.
- **E23b (re-share half, same policy).** Owns `crates/core/src/clone/reshare.rs`; applies the same policy to the copy that re-share makes. Depends on E23 and E18; runs in the re-share lane (Section 6).

#### E26 Relative `core.hooksPath` resolved from the invoking worktree (new, found by E0)
- **Owns:** `crates/core/src/clone/eligibility.rs` (and its tests), `crates/conformance/traces/parity/hooks-path.toml`. Added for its evidence and runner: `docs/gates/evidence/e26.md`, `docs/gates/data/e26/`, `crates/conformance/tests/hooks_path.rs` (new, so `tests/parity.rs` stays with E23).
- **Problem:** E0 finding F1. The engine read a relative `core.hooksPath` from the new worktree's tracked files; Git reads it from the top of the worktree it is invoked in (husky v9: a generated, ignored `.husky/_`). The engine said Eligible while plain Git ran `post-checkout`, which the `--no-checkout` registration skips: a silent difference from plain Git.
- **Produces:** Git's resolution measured on Apple Git 2.50.1 (evidence `e26.md`); the engine reads a relative path on disk, in the invoking worktree and every other registered worktree (the request cannot name its invoker; over-delegating, never skipping); `..` is followed; a dangling link is not a hook; no worktree to read is unknown. **Done 2026-12-06 (worker PR).**
- **Open follow-ups (not in this item's paths):** [archived `census/tests/census.rs`](https://github.com/dills122/tadpole/blob/f414ac1ca1399147b863aea31dc963a4bfc77a1c/scripts/census/tests/census.rs) pins the old answer (two assertions flip); `clone/backend.rs` passes the main worktree as `repo_dir`, which the all-worktrees read covers, but a request that carries the invoking directory needs a frozen-type change.

#### E13 Git prune on an offline volume
- **Owns:** `crates/conformance/tests/prune.rs` (new), `docs/gates/evidence/e13.md`.
- **Produces:** a test on a disposable repo with the common directory still mounted and a worktree path missing (an unmounted external volume): does `git worktree prune` or `gc` remove the registration, after what expiry (default `gc.worktreePruneExpire` is [unverified] until tested), and does `git worktree lock` prevent it? Preserve any user-set lock. Distinguish pruning protection from write exclusion. Recommend whether Treepool should lock worktrees on removable volumes.
- **Test:** the cases above, against Apple Git 2.50.1.
- **Depends on:** none.
- **Done check:** evidence states the observed behaviour and the recommendation; no repository state outside the disposable directory is touched.

#### E0 Census
- **Owns:** [`scripts/census/` (archived 2026-12-17)](../../../scripts/census/README.md), `docs/gates/evidence/e0.md`, [E0 data in `archive/docs-run-data-2026-12-09:docs/gates/data/e0/`](../../gates/data/README.md).
- **Produces:** for each repository on the owner's census candidate list (kept outside Git; the owner confirms the final list, decision 12; the owner confirmed on 2026-12-06 [S88] that these repositories may be cloned into disposable temp directories, copies only, with no names, paths or contents in a commit, PR or log): tracked files, tracked bytes T, ignored bytes G, existing worktree count, and the Delegate rate and reason from the real eligibility engine. Tests the claims that Git LFS (a `post-checkout` hook plus a filter) and husky v9 force a whole-request Delegate [unverified]. Needs one synthetic LFS case (no LFS install). If coverage is low, evaluates cloning the rest and letting Git write only the transforming paths (a proposal only). Also reads, read-only, how much byte-identical duplication existing multi-worktree repos already carry (informs E8, E12, E16).
- **Data rules:** originals are never modified or built in. Anything that creates worktrees, installs or builds works on a disposable `git clone` into a fresh temp directory, on an isolated APFS image where possible, deleted afterwards. No `.env`, credentials or untracked private files are copied. **Aggregates only** (bytes, counts, timings). The evidence file and data use class labels ("npm, mid-size") and repo numbers (R1, R2, …), **never repository names or paths**. The mapping from numbers to names stays in the owner's outside-Git list.
- **Test:** the scripts run on a synthetic fixture and on one disposable copy; output contains no path outside the temp directory.
- **Depends on:** the owner's list (available); decision 12 for the final set.
- **Done check:** evidence has per-class aggregates for at least 5 repos including one npm, one Rust, one submodule case and the synthetic LFS case; a grep of the diff for the names on the outside-Git list returns nothing (the orchestrator runs this against its own copy of the list).

### Measurements

#### 1.8r Burst, conflicting edits and parallel writers (rework of 1.8)
- **Owns:** `crates/conformance/src/swarm.rs` (new), `crates/conformance/traces/swarm/`, `crates/conformance/tests/swarm.rs` (new). Starts from the WIP branch `origin/ao/swarm-conformance/swarm-s3-s5`.
- **Produces:** S3, S4 and S5 on the clone arm at 10 worktrees, reviewed. The harness reports **winners and rejected requests separately** (winner median and p95, rejected-request latency, last-agent-ready, CPU, peak bytes), never one pooled latency; it times agent-visible readiness (time to first clean `git status`), not backend calls; it records whether plain Git ran 10-wide; observer-on correctness runs are separate from observer-off timing runs (cadence 0 disables the observer). Fresh paired images, arm order alternated, at least 5 pairs, warm and cold, raw values committed. The unreviewed "17.8 s versus 2.9 s" figure is not cited anywhere.
- **Test:** v1 1.8 tests (ten requests in one second at two revisions while main moves; ten agents on overlapping files; editor, build and formatter writing at once including mmap and atomic saves). A rival-request test shows one winner and clear errors for the rest. `backend_contract` with `ContractOptions::real_backend()`. **Scenarios:** S3, S4, S5. **Pins review focus 3, 10.**
- **Acceptance (S3).** S3's "no half-built tree" wording is evaluated after E20's decision rule; until then S3 results are reported as "Pending until complete" cases.
- **Depends on:** 1.5, 1.6, 0.8 (merged).
- **Done check:** evidence `1.8r.md` with raw data; winners and rejected requests in separate columns; PR description lists every number with its label ([measured] and the setup).

#### E1 Creation-speed reconciliation
- **Owns:** `crates/conformance/tests/latency.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`) (new), `docs/gates/evidence/e1.md`, `docs/gates/data/e1/`.
- **Produces:** reconciles the two sources (committed spike: 0.43 to 0.86× Git for direct clone; one unreviewed run: about 6× slower) using the 1.8r harness: both arms, 2,000 and 20,000 files, concurrency stated, plain Git run at the same width, cache state stated, raw `latency_ms` committed. Then a phase profile (clone, hash, link, checkout-index, refresh). If "trust a matching source stat" is tried, it carries Git's own rule (accept only if the stat equals the index entry and is not racy-clean; otherwise hash) and a dirty-source test.
- **Test:** the harness reproduces itself within the stated spread on repeat; the report states which figure holds and why.
- **Depends on:** 1.8r.
- **Done check:** evidence names the cause of the disagreement with raw data; no unsupported number remains in docs. E1's data informs Gate 1; the Gate 1 numbers themselves come from G1.

#### E17 Cold versus warm cache
- **Owns:** `crates/conformance/tests/latency_cold.rs` (archived in tag `archive/conformance-g1-latency-harnesses-2026-12-09`) (new), `docs/gates/evidence/e17.md`, `docs/gates/data/e17/`.
- **Produces:** paired runs with purged cache for both arms on the E1 harness. If purging needs privilege, the worker stops and reports exactly what is needed (hard stop: no sudo, no system settings). Otherwise a fresh image per pair gives the cold arm, and the method is described.
- **Depends on:** E1. **Done check:** warm and cold columns for both arms with raw data.

#### E15 Indexer load during a burst
- **Owns:** `crates/conformance/tests/indexer.rs` (new), `docs/gates/evidence/e15.md`, `docs/gates/data/e15/`.
- **Produces:** CPU of Spotlight (`mds`), FSEvents consumers and similar during the 10-wide burst, with and without a `.metadata_never_index` marker; whether agents slow down.
- **Depends on:** 1.8r. **Done check:** evidence with sampled CPU series and the setup.

#### E6-lite Metadata slope at 1, 10 and 25 worktrees of a 100,000-file repo
- **Owns:** `crates/conformance/tests/metadata_scale.rs` (new), `docs/gates/evidence/e6-lite.md`, `docs/gates/data/e6-lite/`.
- **Produces:** per-file metadata and Git-index slopes by free-space delta per rung on an isolated image, both arms. (The 50 and 200 rungs stay in 6.4 and E6.)
- **Depends on:** 0.8 (merged). **Done check:** per-rung table with raw deltas and the noise-floor rule applied.

#### E16a Convergent-update decay, no re-share arm
- **Owns:** `crates/conformance/tests/convergent.rs` (new), `docs/gates/evidence/e16.md`, `docs/gates/data/e16/` (archived in tag `archive/docs-run-data-2026-12-09`).
- **Produces:** 10 worktrees; `main` advances 20 commits; all rebase; physical growth measured **without** re-share; D(t) modeled separately from edits; states whether N is concurrent or cumulative. **E16b** (with re-share) runs after E4 passes.
- **Depends on:** 0.8. **Done check:** growth curve with raw data.

#### 1.7b S2 idle-disk return, reported separately
- **Owns:** `crates/conformance/tests/s2_idle_disk.rs` (new), `docs/gates/evidence/s2-idle-disk.md`.
- **Produces:** the S2 return-to-baseline measurement at 10 worktrees (with 0.8), re-share **off**: the expected result is that disk does not return, reported as such. A second, clearly labelled experiment turns re-share on with the lenient test policy and reports the result as an experiment, not a product claim. The `#[ignore]`d assertion in `parity.rs` stays ignored with its reason updated by whoever next owns that file.
- **Depends on:** 0.8, 1.10 (merged). **Done check:** both results with raw data; no pass line is implied.

### Scenarios and recovery

#### 1.11 Creation journal and recovery
- **Owns:** `crates/core/src/clone/recovery.rs` (new), `crates/core/src/clone/backend.rs`.
- **Produces:** `recover` on `CloneBackend` from the file journal: classify each interrupted creation (finish, leave Pending, or report), no duplicate registration, no lost edit; re-share batches recover as "each file either untouched or both copies on disk".
- **Test (S8):** kill at each step of creation (and of a re-share batch), restart twice. **Scenarios:** S8. **Pins review focus 2, 4, 7.**
- **Depends on:** E21, E20 (shares `backend.rs`; creation flow changes with E20), 1.10 (merged).
- **Done check:** restart-twice test passes at every step; recovery never deletes without proof.

#### 1.12 Build-heavy scenario on the clone arm
- **Owns:** `crates/conformance/traces/build/`, `crates/conformance/tests/build.rs` (new). As v1 1.12.
- **Acceptance:** build output correct against the oracle in every worktree at 10; no stale artifact after edit and rebuild; generated files private; physical disk recorded as a range with the setup (shared compiler cache). The S6 fixture has no external dependencies, so the result says nothing about npm economics. **Scenarios:** S6.
- **Depends on:** 1.5, 1.8r. **Done check:** evidence `1.12.md`.

#### D3c Contract change: typed Delegate outcome and an "unmeasurable" slot
- **Status (2026-12-06): owner-approved 2026-12-06.** The owner approved the exact types in writing, as written and with no changes ([S92], [brief entry](../../brief.md#2026-12-06-d3c-change-request-approved-as-written)). The approved text is [`docs/gates/evidence/d3c-change-request.md`](../../gates/evidence/d3c-change-request.md); its section 3 is the text the D3c PR must match, and the PR links it. The next bullet's "Owner approval ... comes before D3c starts" and "does not spawn D3c until the owner approves" are **superseded as conditions**: they are met. They stay below as the original text. Approved decisions: outcome value (`Result<CreateOutcome, BackendError>`), one `VolumeUnsupported`, zero-length files excluded from the slot, delegations on the wire now in `diagnostics.status`, not-measured versus measured-zero left as documented, no wire version bump, `ReclaimEstimate` carries the slot. D3c is **not started**: W4 still needs no code item in flight.
- **Owns (frozen files, via the owner-approved change request at Gate 1):** `crates/core/src/backend.rs`, `crates/core/src/types.rs`, `api/schema.json`, `api/golden/*`, plus the compile fixes in consumers (`crates/core/src/clone/`, `crates/conformance/`, `crates/daemon/`, `app/Sources/Client/Models.swift` and its decoding tests).
- **Produces:** a typed outcome for Delegate (reason, not an error string) and an `Unmeasurable` slot in the space report so that unmappable files are never counted as zero or charged to private. Both in one change. **Owner approval of the exact types, in writing, comes before D3c starts.** Decision 6 fixes only that the change happens at Gate 1, together, before any space number is published; it does not name the types. The orchestrator drafts the change request (the exact Delegate outcome type, the `Unmeasurable` slot and the schema and golden changes), sends it to the owner, and does not spawn D3c until the owner approves it. That approval makes W4 an approved gate window for this one change (charter, merge rule 4).
- **Test:** `backend_contract` extended; golden files and Swift decoding tests updated; the Delegate rate in coverage reports comes from the typed reason.
- **Depends on:** all pre-Gate-1 code items merged (E20, E21, E22, E23, 1.11). Runs **alone** among code items (wave 4).
- **Done check:** the owner-approved change request is linked in the PR; `check.sh` green on Rust and Swift.

#### G1 Gate 1 run and record
- **Owns:** `docs/gates/gate-1.md`, `docs/gates/data/g1/`.
- **Produces:** the Gate 1 run by the method below against the fixed pass lines, on a frozen commit, plus the record. The record states every number with its label and the raw data path, and which lines passed or missed. A miss is a result.
- **Depends on:** E0, E1, E15, E17, E20, E21, E22, E23, E6-lite, 1.7b, 1.8r, 1.11, 1.12, D3c.
- **Done check:** `gate-1.md` lists each line with pass or miss and raw data; the orchestrator reports to the owner and **pauses** (charter).

#### R1 Rename to Tadpole after Gate 1 and the availability check
- **Superseded 2026-12-07 (slot and dependencies only).** The owner decided on 2026-12-07 ([brief](../../brief.md#2026-12-07-gate-1-owner-answers-and-tier-b-scoped-as-an-mvp-item), item 8): **R1 no longer blocks W6; W6 starts now.** R1 runs **alone, just before packaging (6.1a)**, after the owner has seen the R1b result, and R1b runs now as a research item. The "Runs" and "Depends on" bullets below ("right after G1 ... before W6", "All W1 to W5 code items merged or stopped") describe the earlier slot and are kept as written. Everything else about R1 (the change request, the migration tests, what it owns) is unchanged. New slot: [R1 reorder](#r1-reorder-2026-12-07).
- **R1b answered 2026-12-07.** The owner kept the name Tadpole and **accepted the risk in writing** ([brief](../../brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk)). This **satisfies R1's precondition** (the "cannot start before the owner has answered R1b or accepted the risk" line below). **R1 stays slotted alone, just before packaging (6.1a),** and **still needs its own owner-approved change request** for the frozen files. Nothing else about R1 changes.
- **Status (2026-12-06): queued, not started.** The owner adopted the product name **Tadpole** on 2026-12-06 ([brief entry](../../brief.md#2026-12-06-product-name-tadpole-adopted-and-vocabulary-scope), [naming.md](../../naming.md)). Internal identifiers stay `treepool` until this one PR. Nothing mechanical is renamed before it, so no other item changes a name.
- **Id note:** "R1" is this rename item's id (fixed by the owner's brief). Two older uses of the token are unrelated: the "(R1)" label inside E25, and "R1, R2, …" as census repository numbers in E0.
- **Runs:** right after G1 is recorded and the owner approves Gate 1, **before W6**. It runs **alone** among code items (like D3c), because it touches every crate. It cannot start before the owner has answered R1b or accepted the risk in writing.
- **Needs:** an **owner-approved change request** for the frozen files, drafted by the orchestrator in the D3c style (exact old and new strings, the file list, the migration, the approval checklist), approved in writing before the worker starts. Frozen files touched: `crates/core/src/backend.rs` and `types.rs` (names only, if any), `api/schema.json`, `api/golden/*` and the protocol string.
- **Owns (in one PR):** crate names and the workspace manifest; the binary names (`treepool` to the new name, `treepool-demo` likewise, with the old name **not** left on any PATH by the worker); the protocol string `treepool/0`; the on-disk paths `<git common dir>/treepool/` (journal, `enabled` marker, registry files) and the shim's environment names (recursion guard and similar); the app bundle and Swift module names; user-facing strings, `README.md` and the docs that name the product. Historical documents, evidence files and recorded data keep the old name and say so in a one-line note; **measurements are not rewritten**.
- **Migration, tested:** an installation written under the old paths must keep working after the rename. The new code reads the old `treepool/` directory (journal, marker, registry) and either moves it atomically or reads it in place and writes new records under the new name, as the change request decides. Test first: a fixture repository with an old-format journal containing an unfinished creation, an `enabled` marker and a `paused` marker, run through recovery and the shim handler after the rename; old name state is neither lost nor treated as foreign. A daemon and shim that disagree on the name must fail safe (passthrough), never create. The protocol string change needs the owner's statement on compatibility (the owner said on 2026-12-06 that no external client of `treepool/0` exists [S92]; the repository does not check this).
- **Brand strings (added 2026-12-06):** R1 also carries the user-facing brand strings, as listed under [BRAND-R1](#brand-and-identity-items-added-2026-12-06). The brand assets under `docs/brand/` are already named Tadpole and are not renamed.
- **Does not:** change behaviour, rename modules to the Pond, Silt, Hatchery, Ripple or Skimmer vocabulary (doc names only), publish anything, register the name anywhere, or touch git config or PATH.
- **Test:** `scripts/check.sh` green on Rust and Swift; golden and decoding tests regenerated from the schema rather than edited by hand; a grep test that no old identifier remains outside an allowlist of historical files; the migration fixtures above.
- **Depends on:** G1 recorded and the owner's Gate 1 approval, the R1b answer, and the approved change request. All W1 to W5 code items merged or stopped.
- **Done check:** the change request is linked in the PR; the migration tests pass; the allowlist of remaining old names is in the PR description.

#### R1b Name availability check (owner task, not a worker item)
- **Superseded 2026-12-07 (who runs it):** the owner decided that R1b **runs now as a research item, by a separate worker** ([R1 reorder](#r1-reorder-2026-12-07)); the earlier "owner task, no worker starts it" below is kept as written. The prohibition on publishing or registering anything to test availability stands.
- **Answered 2026-12-07:** the worker's report is [naming-availability.md](../../naming-availability.md) (PR #109). The owner reviewed it, **keeps the name Tadpole, and accepts the remaining risk in writing**: outcome (b) below, "accepts the risk in writing". The official trademark registers were **not** checked and the owner may still commission a search ([brief](../../brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk)). The "needed by" line is met for R1 and for 6.1a; publishing or registering anything stays under its own item.
- **Owner:** the owner. No worker starts it, and no worker publishes or registers anything to test availability.
- **Check:** crates.io (crate names for any published crate), Homebrew (formula or tap name), GitHub (organisation and repository), domain names and package registries the owner cares about, and a trademark search in the owner's jurisdictions and classes. Record the result in `docs/brief.md` with the date and the source of each check. Availability is **unchecked** today.
- **Outcomes:** (a) clear: R1 proceeds; (b) conflict: the owner picks another name or accepts the risk in writing, and R1 uses that name; the vocabulary decision is unaffected.
- **Needed by:** before R1 starts, and before any release or packaging item (6.1a) puts a name on an artifact.

### Brand and identity items (added 2026-12-06)

The owner supplied a Tadpole brand kit (two mark families, Undercurrent and Pip). Summary, palette, rules, the committed files and the open owner questions: [docs/brand.md](../../brand.md). **Undercurrent is the provisional primary**, because the kit README names it the official mark; the owner has not confirmed it in the repository record (open question 1). These items add no behaviour and touch no frozen file. None needs the owner's approval, except that anything that makes a mark public waits for R1b.

| Id | Item | State | Owns | Depends on |
|---|---|---|---|---|
| **BRAND-APP** | App icon and menu bar wiring. The menu bar template image and the in-app mark are wired (plain PNGs in `app/Sources/App/Resources/`, loaded by `BrandImages.swift`, with an SF Symbol fallback). The AppIcon cannot appear on an unbundled SwiftPM executable; it is carried in `docs/brand/macos/` for 6.1a. | **Done in the brand PR**; what remains is in [docs/brand.md](../../brand.md#what-remains-not-done-here) | `app/Sources/App/BrandImages.swift`, `app/Sources/App/Resources/`, `docs/brand/` | none |
| **BRAND-CLI** | CLI banner on the welcome and help screens only, with `NO_COLOR`, non-terminal and narrow-terminal handling, as written in [docs/brand/cli-banner.md](../../brand/cli-banner.md). The CLI worker adds it **after PR #68 (2.5) merges**. Not done in the brand PR, because #68 owns `crates/cli/`. | **Compact ASCII banner on `--help` done 2026-12-10 (#197); large art, welcome screen and a no-banner flag not done** | a new banner module and the help-screen call site in `crates/cli/` (confirm the exact paths against the merged #68; one worker, no other item in `crates/cli/` at the same time) | 2.5 merged |
| **BRAND-README** | README header logo: 96 px Undercurrent, light and dark safe, snippet in [docs/brand.md](../../brand.md#readme-header). | **Done in the brand PR** (PR #74 has merged) | `README.md` (header only) | none |
| **BRAND-PKG** | Icon for the `.app` and the dmg, part of **6.1a**: copy `docs/brand/macos/Tadpole.icns` into the bundle's `Contents/Resources/`, set `CFBundleIconFile` to `Tadpole`, use the same file as the dmg volume icon, and check the menu bar PNG still loads from the bundled resource bundle. One icon route only (the `.icns` or the catalog, not both). The owner or a human checks the Dock icon on a real machine; the worker cannot. | **Folded into 6.1a** | `packaging/` | 6.1a; R1b before a named artifact exists |
| **BRAND-R1** | The rename PR **R1 carries the brand strings**: the app's title and menu strings ("Treepool", "Quit Treepool", the service banner), the CLI banner's surrounding text and `--help` header, the bundle display name and `Tadpole.icns` reference, and the headings in `docs/brand.md`. The brand assets themselves are not renamed (they are already Tadpole). A grep test lists any remaining "Treepool" in user-facing strings. | **Folded into R1** | as R1 | R1's own dependencies |
| **BRAND-DOCS-SITE** | Docs site favicon: **not applicable**. There is no docs site and no site scope. The kit's `web/` files (favicons, touch icon, 192 and 512 px PNGs) are not committed; they stay in the kit zip. Revisit only if a site is planned, and only after R1b. | n/a | none | a site decision |
| **BRAND-OWNER** | The owner's questions in [docs/brand.md, Open questions](../../brand.md#5-open-questions-for-the-owner-not-decided-here): confirm Undercurrent, trademark and name availability (with R1b), fonts and licences, asset licence, provenance of the concept images, a native look at the icons, light or dark terminal art, and when marks may go public. | **Open, owner task** | none | none |

### Tracked items added 2026-12-06 (later)

<a id="flakes"></a>

#### FLAKES Load-sensitive tests (tracked item, queued)
- **Why this exists.** The charter's suspected-flake rule: rerun once; if it passes, record it as a tracked item and do not loop. These tests failed under host load (other workers building and timing on the same machine) and passed alone. A red main for one of them is **not** a self-mend case until it fails twice (charter section 6, "Suspected flake"). A flake in a correctness, safety, parity, S1 to S12 or lost-write test is still "always stop and ask" if it fails again.
- **Owns:** nothing until claimed. The test files involved are `crates/conformance/src/swarm.rs` (its `tests` module) and `crates/conformance/tests/parity.rs`. Both are inside `crates/conformance/`, which E1, E15, E6-lite, E17 and G1 also use, so the orchestrator checks the owned paths of every running worker before spawning (charter section 3, rule 3) and the item does not run in W4 or W5 (frozen-path rule in section 7).
- **Observed (3 tests, listed by name):**

| # | Test | What was seen | Label and source |
|---|---|---|---|
| 1 | `swarm::tests::s5_catches_a_backend_whose_worktrees_share_files_by_name` (`crates/conformance/src/swarm.rs`, line 3322 at `37c270e`) | `git worktree add` exited 128 in a 10-wide burst | [worker-reported] by the orchestrator; no log is committed, so the exact message and the rate are not known. Possibly the same family as the 1.8r plain-Git failure: plain Git failed one unopposed request (exit 128, text not captured) in 3 of 15 runs at 2,000 files, cause unknown ([1.8r.md](../../gates/evidence/1.8r.md), [measured]). That link is [inferred] |
| 2 | `creation_cost_on_an_isolated_volume_clone_arm_against_plain_git` (`crates/conformance/tests/parity.rs`, the free-space reading) | Panics with `attempt to subtract with overflow`: free space rose between two readings, so an unsigned subtraction underflows. Reported at `parity.rs:400` in the E21 PR (one failure; then 3 of 3 passes alone and a second green full `check.sh`) and at `parity.rs:493` in the E23 baseline at load average about 20 to 28; the test is at line 472 on `37c270e` | [measured] in [`baseline-flake-raw.txt`](../../gates/data/README.md) for the E23 occurrence, which also shows it failing **without** the E23 change; [worker-reported] for the E21 occurrence |
| 3 | The `creation_cost` isolated-volume test, as named in the orchestrator's list | Listed separately from item 2 in the request. In the repository `parity.rs` holds only one free-space test and `creation_cost_on_an_isolated_volume_…` is it, so items 2 and 3 are very likely the same test seen at two line numbers [inferred]. If the orchestrator means another test, add it here | [inferred] |

- **Earlier flake fixes, for context (merged):** #33 (pin `GIT_PROGRESS_DELAY` so load cannot change compared stderr) and #36 (oracle volume delta test).
- **Produces:** for each test, a cause from a log (not a guess), a deterministic fix that does not weaken the assertion (for example read both free-space values and subtract signed, or settle and repeat the reading with the noise-floor rule already used in the oracle), and a repeat run under load with the raw output committed. Never weaken a test; if a test cannot be made reliable without weakening it, stop and report (charter section 6, rule 3).
- **Test:** the test stays red-green: a regression test that forces the unfavourable reading (free space rising between two reads) proves the fix.
- **Depends on:** none. **Done check:** each listed test passes 10 of 10 runs under a stated background load, with the raw output committed; no assertion was loosened.

#### V1c V.1 corrected-run fixes, then the owner's run (queued)
- **Owner approval:** 2026-12-06 [S89]; plan and decision rule in the [brief](../../brief.md#2026-12-06-v1-corrected-run-plan-and-decision-rule). Targets are unchanged.
- **Owns:** `vfs/` (harness, `vfs/vendor/nfsserve`, `vfs/src/`, `vfs/DIAGNOSIS.md`), `docs/gates/vfs-v1.md`, and one line in `scripts/check.sh` **only if** the `vfs/` unit tests add under about 30 seconds on CI (otherwise CI is left alone and the PR says so). Everything stays outside `crates/core/src/clone/`, which Track V never touches.
- **Part 1 (one PR, test first):** harness validity, tracker, descriptors and docs honesty, as listed in the brief. **Part 2:** the corrected full run, a script the owner runs in Terminal.app, with a second PR for the results after the owner says they are in. A miss is a result; no number is changed.
- **Depends on:** the owner's Network Volumes approval (done: the first run mounted). **Done check:** `--diagnose` passes; the run ends with a recorded verdict under the owner's rule (bounded V.2 durability prototype, or park behind FSKit).
- **Not part of this item:** V.2 (writes), the remaining blockers (local-user isolation, restart-stable handles, retry semantics, READDIR cookies) beyond what the plan names, and any promotion decision (Gate 2).

---

## 3. Gate 1: fixed pass lines

Fixed by the owner on 2026-12-06 [S87], before any run. They are not changed after numbers exist. A miss is a result.

| # | Line | Fixed value |
|---|---|---|
| 1 | Scope | Creation-only numbers with re-share off (D8). S2's idle-disk return reported separately, not a pass line. S1 to S6 and S8 correctness stays required on the creation path (v1 Gate 1, narrowed by D8). |
| 2 | Creation latency | Median time to first clean `git status`, at 2,000 and at 20,000 files: **≤ max(1.5 × plain Git median, plain Git median + 250 ms)**. Also report whether the brief's 1.2× is met. |
| 3 | One added worktree | Incremental cost **≤ 2 MiB** on the tracked-only 160 MiB fixture. |
| 4 | Real repos | **At least 50% less incremental physical space than plain Git on each of at least 3 real repos from the census**, after the S6 workload. The list is the owner's census candidate list (kept outside Git); the owner confirms the final list. Results per repo number, no names. |
| 5 | Coverage | Delegate and Unmanaged rates reported per repo and per delegate reason. **No pass line.** |
| 6 | Peak, retained, byte-hours | Recorded, with failed and delegated runs visible. No pass line. |

**Method (all lines):** fresh paired images; arm order alternated; at least 5 pairs; warm and cold both reported; raw values committed; observer-on correctness separate from observer-off timing. Space numbers use the extent measurement of item 0.8 and the free-space delta on an isolated image, with the noise-floor rule (a measured reclaim is claimed only above the floor; the floor is 64 MiB, decided 2026-12-06 [S88]; below it the record shows the estimate and says the reclaim cannot be confirmed). Earlier text, superseded: "64 MiB is [PROPOSED] and the owner has not set it".

**Not fixed (do not treat as pass lines):** the proposed burst line (winner p95, rejected latency, last-agent-ready), "peak on clone ≤ peak on plain Git", and "plain Git's payload ≥ 90%". They are reported where the harness measures them, with no pass or fail.

**Before the run:** E20, E21, E22 (decision 3). **Contract change:** D3c, before any space number is published. **Code freeze during the run:** while G1 measures, nothing merges that touches `crates/core/src/clone/`, `crates/core/src/git/`, `crates/git-shim/` or `crates/conformance/` (charter).

## 4. Gate 2 and Gate 5 (retained from v1)

### Gate 2 · VFS promotion decision (retained)

> **Parked, not scheduled (owner, 2026-12-08).** The text below is the 2026-12-06 plan, kept. Nothing in it is scheduled; the pause rule applies only if the owner restarts Track V.
Track V results are compared with the clone arm on S3, S4, S5, S8 and S12 at 10 worktrees. The decision, in `docs/gates/gate-2.md`: clone stays primary or VFS becomes primary. The rest of the backlog then adjusts only the items marked **[backend-dependent]** (4.1, 5.4, 6.4). The four promotion tests of the MVP design apply, with the editor-scan multiple 1.5× plus an absolute floor (decision 8; the floor is 250 ms, decided 2026-12-06 [S88], recorded in the [brief](../../brief.md) entry "owner approvals" and not in the V.1 targets file; earlier text, superseded: "the floor value is set in the V.1 targets file before the V.1 run"). **Pause rule:** when V.6 and 2.9 are merged, the orchestrator writes the comparison and **pauses for the owner's decision**. Until then backend-dependent items proceed on the clone arm and are adjusted afterwards.

### Gate 5 (retained)
S9, S10, S11 and S12 pass on the clone arm (or the promoted backend), recorded in `docs/gates/gate-5.md` (item G5). **Clarifications from decision 1:** the adoption half of S9 ("adopt busy existing worktrees later") is not available while re-share is off; for Gate 5, S9 means pause, remove-from-app, leave and uninstall paths plus "uncertain cases stay untouched", and the record states that adoption is deferred. **Pause rule:** when G5 is recorded the orchestrator reports to the owner and **pauses**; Phase 6 starts only after the owner replies.

---

## 5. Revised remaining phases

Items keep their v1 ids, owned paths, dependencies and tests except where stated.

### Phase 2 · Service (revised)

- **2.4 Reconcile loop** (v1 as written). Owns `crates/daemon/src/reconcile.rs`. Test S10. Adds: the reconcile pass records, per worktree, whether it was created through the shim (journal evidence) or found later. Depends on 2.3 (merged).
- **2.5 CLI** (v1 as written). Owns `crates/cli/`. Depends on 2.2 (merged). Adds `treepool coverage` output from 2.6 when merged.
- **2.6 Launcher coverage reporting** (v1 as written; **coverage reporting**). Owns `crates/daemon/src/coverage.rs`. `Missed` until observed. Coverage rates (Delegate and Unmanaged by reason) are served from the typed Delegate outcome (D3c) once merged; until then it reports Missed only. Test S10. Depends on 2.4, 1.6; D3c for the typed reasons.
- **2.7r Adoption (reworked; decision 1).** Owns `crates/daemon/src/adopt.rs`. **Adoption of existing worktrees is unavailable while re-share is off.** What ships instead: **detect** existing worktrees of an enrolled repository, **report them as Missed** (with the reason, for example `ReshareOff`), and **retry quietly**: re-detect on state change and restart, and update the record. It never calls `reshare`, never touches a worktree, and never moves bytes. If re-share is later switched on by an owner decision (after E4 and E5), a follow-up item re-adds the quiet adoption path of v1 item 2.7. Test (S9, reduced): an existing worktree is shown Missed; a held writer changes nothing; staged, unstaged, ignored and untracked content is identical before and after; restart repeats the same answer. Depends on 2.4, 2.6.
- **2.8 Restart recovery** (v1). Owns `crates/daemon/src/recovery.rs`. Replays creation (and re-share batches if any exist). Test S8. Depends on 1.11, 2.7r.
- **2.9 Release and remove-from-app** (v1). Owns `crates/daemon/src/leave.rs`. Test S9 (leave half). Depends on 2.7r.

### Phase 3 · App shell
- **3.4** (v1; shows coverage honestly, including "Missed because re-share is off"). **3.5** (v1). Unchanged otherwise. Depend on 3.3 and 2.3 (merged); 3.4 reads coverage from the stub until 2.6 lands.

### Phase 4 · Space and guidance (revised)
- **E24 Device-scoped extent inventory** (prerequisite of 4.1). Owns `crates/core/src/space/inventory.rs` (new) and `docs/gates/evidence/e24.md`. One inventory per measurement epoch per device; reclaim computed for the *selected set* (blocks shared only by the selected owners are counted as freed together); unmapped coverage and external-reference uncertainty (a renamed clone, a copy outside the cohort) are exposed, not hidden; **accounting must not be quadratic in views**: the test measures scan time and memory at 10, 50 and 200 views of a synthetic 100,000-file tree and asserts growth is no worse than linear in views × files. Depends on 0.8. Done check: the benchmark table with raw data; a synthetic renamed-clone case is reported as uncertain.
- **4.1 Space accounting [backend-dependent]** (v1) consumes E24 and D3c (an `Unmeasurable` file is its own count). Shows three labelled numbers (apparent size, physical estimate with timestamp and unmeasured count, volume free) and applies the noise-floor rule for measured reclaim (64 MiB; a measured reclaim is claimed only above it; decided 2026-12-06 [S88]). Test S11. Depends on E24, D3c, 2.1.
- **E7 Snapshots and purgeable space.** Owns `crates/conformance/tests/snapshots.rs` (new), `docs/gates/evidence/e7.md`. Free-space delta runs with local snapshots and purgeable space on, to see where "freed X" diverges; keeps the noise-floor rule. Depends on 0.8.
- **4.2** Low-space policy (v1; warn by default; optional per-volume minimum; admission counts a whole checkout as a worst case for a delegated or missed file). Depends on 4.1, 1.6.
- **4.3, 4.4, 4.5** (v1). Merge target and ancestry; activity (30 days default); classification. 4.5 never yields Ready from age alone or from unknown state.
- **4.6** Space and cleanup screens (v1; Tier A: ignored bytes per worktree by directory, package manager and import method detection, logical size shown separately from incremental physical bytes; the screen says what is estimated).

### Phase 5 · Removal (v1, with notes)
- 5.1, 5.2, 5.3, 5.4 **[backend-dependent]**, 5.5 as in v1. 5.4 includes E13's finding: if Git prunes the registration of a missing path, the collection step must not treat that as Treepool deletion, and removable-volume worktrees follow E13's recommendation (lock or not).

### Phase 6 · Release (revised)
- **6.1a Packaging and service lifecycle, unsigned.** Owns `packaging/` (new). A pilot-ready install: bundle, launchd agent, login item, shim install instructions, all **unsigned and not notarized**. Test on a clean user account on the owner's machine is human-involved; the worker produces and verifies the build locally. Depends on Phases 3 to 5 and the owner's reply at Gate 5. **Brand addition (2026-12-06, BRAND-PKG):** the `.app` and dmg carry the Tadpole icon from `docs/brand/macos/Tadpole.icns`; see [Brand and identity items](#brand-and-identity-items-added-2026-12-06).
- **6.1b Signing and notarization.** Human-only: blocked on Q4 (Apple Developer account) and Q5 (sold or bundled). No worker starts it.
- **6.2 Upgrade and uninstall** (v1). Depends on 6.1a, 2.9.
- **6.3 Launcher and workload pilot** (v1). Human-involved: needs the owner's machine and agents. The worker prepares the **pilot kit**: a runbook, collection scripts and a results template (`docs/gates/pilot/`, aggregates only). The pilot itself is not part of "done".
- **6.4 Scale ladder [backend-dependent]** and **6.5 Support matrix and go/no-go** (v1). Outside "done"; they need the pilot.

### Track V (revised)
- **V.1 Read-only passthrough and 10-worktree measurement.** Owns `vfs/` (the passthrough server, the harness) and `docs/gates/vfs-v1.md`. **Resumes only after the owner confirms the Network Volumes privacy approval (D5).** Sandbox-off for the V.1 mount commands stays limited as already approved (loopback NFS mounts in disposable directories only, per the [spike rules](../../spikes/README.md)); any other mount tooling or install still needs separate explicit approval. Targets are in [vfs-v1-targets.md](../../gates/vfs-v1-targets.md) (`git status` 1.5×, build 1.3×, editor-style scan 1.5× **plus an absolute floor** [D6]). Floor value: **decided 2026-12-06 [S88], 250 ms**, pass if scan median ≤ max(1.5 × plain Git, plain Git + 250 ms). It is recorded in the [brief](../../brief.md) entry "owner approvals" and the worker does not pick it. That targets file does not state a floor and is not edited by this change. Starts from the branch `origin/ao/nfs-loopback-v1/passthrough`.
- **V.2** `vfs/write/`, **V.3** `vfs/export/`, **V.4** `vfs/reshare/`, **V.5** `vfs/backend/`, **V.6** the promotion run (writes `docs/gates/gate-2.md` inputs). Dependencies as v1. Each sub-path is owned by one item so V.3 and V.4 can run together. Track V never touches `crates/core/src/clone/`.

### Re-share lane (optional for "done"; items stay dormant until the owner enables)
- **E18 Mapping regression, verified.** Owns `crates/core/src/clone/reshare.rs`, `crates/core/src/clone/reshare/tests.rs`, `crates/conformance/tests/mmap.rs` (new). Deterministic test: map writable, close the fd, write the marker only after the operation returns, assert the bytes survive at the named path after the writer exits, for forward swap and rollback, with and without `msync`, against plain Git. An `mmap` style joins the stress test. States which processes libproc cannot describe on a stock Mac and what the strict default does about them. Depends on 1.10 (merged).
- **E19 Index refresh after a batch.** Same owned paths as E18 (so after it). Re-share, then `reset --hard`, then compare extents, with and without the refresh; time the next `git status` after a 10,000-file batch; file-watcher rebuilds. Verifies PR 39's refresh [worker-reported].
- **E25 `index.lock` policy, with the explicit switch (R1).** Owns `crates/core/src/clone/reshare.rs`, `crates/core/src/clone/backend.rs`. Per decision 10: lock the worktree's `index.lock` only for the index-refresh step and skip any worktree whose `index.lock` exists; whole-batch locking is decided after E19 and E4 with evidence on how often agents hit it. **Also adds the explicit re-share switch**: a setting that defaults to off and makes `reshare` return a typed `Skipped` when off, so "off by default" is a visible state and not an accident of the strict idle policy. (R1 is an addition by this backlog to make decision 1 testable; the owner may fold or drop it.)
- **E23b** (see E23).
- **E4 Zero-loss trials.** Owns `crates/core/src/clone/reshare/trials.rs` (new). At least 10,000 trials with randomized grace and CPU load plus the deterministic mapping test; publish the count with the verdict (200 trials bound the loss rate only to about 1.5%; 150 to about 2%). Depends on E18, E19, E25.
- **E5 Other idle blind spots.** A running binary inside the worktree, fd passing, another user's process, a process opening a file after the scan. Lenient policy only for other users' processes. Depends on E18.
- **E8, E16b, E12** after E4. E12 (Tier B spike) only if writer safety holds and a private-duplicate-volume measurement says it pays (decision 9). No Tier C. **Superseded 2026-12-07 for npm and yarn classic:** the seed-clone Tier B in [the Tier B items](#tier-b-dependency-sharing-items-added-2026-12-07) is an MVP item that does not wait for E4 (its writer safety is its own, section 5 of the design). E12 itself, the after-the-fact dedupe, is unchanged and still waits for E4.
- Enabling re-share or adoption by default is an owner decision, not a swarm decision.

### Other evidence items
- **E9** (every launcher reaches the shim): per-launcher PATH setup and Missed detection in 2.6; the live Codex desktop GUI check is human-involved.
- **E10** (cost of unsupported repos): read from E0 and 2.6 coverage.
- **E14** Backup, sync and indexer tools treat each clone as a full copy? Owns `docs/gates/evidence/e14.md`, `scripts/e14/` (new). Time Machine, iCloud, Dropbox, Spotlight and IDE indexers, `.metadata_never_index` guidance, `cp -R` and rsync de-share. Disposable data only; no installs; anything needing an install is a hard stop.
- **E6** (50 and 200 rungs) is inside 6.4.

---

## 6. Dependency graph

```mermaid
flowchart TD
  subgraph pre[Pre-Gate-1]
    E21 --> E20
    E22
    E23
    E0
    E13
    W18[1.8r] --> E1
    W18 --> E15
    E1 --> E17
    E6L[E6-lite]
    E16a
    E20 --> R11[1.11]
    W18 --> R12[1.12]
    S2b[1.7b]
  end
  R11 --> D3c
  R12 --> D3c
  E20 --> D3c
  E22 --> D3c
  E23 --> D3c
  D3c --> G1
  E0 --> G1
  E1 --> G1
  E17 --> G1
  E15 --> G1
  E6L --> G1
  S2b --> G1
  G1 --> P1{{Gate 1 pause}}
  P1 --> E24b[4.1]
  E24[E24] --> E24b
  D3c --> E24b
  P1 --> R45[4.5]
  R43[4.3] --> R45
  R44[4.4] --> R45
  R45 --> R51[5.1]
  R24[2.4] --> R26[2.6] --> R27[2.7r] --> R29[2.9]
  R27 --> R28[2.8]
  R11 --> R28
  E24b --> R42[4.2]
  R45 --> R46[4.6]
  R51 --> R52[5.2]
  R51 --> R53[5.3]
  R51 --> R54[5.4]
  R46 --> R55[5.5]
  R52 --> R55
  R53 --> R55
  R29 --> G2{{Gate 2 pause}}
  V1[V.1 after D5] --> V2[V.2] --> V3[V.3]
  V2 --> V4[V.4]
  V3 --> V5[V.5]
  V4 --> V5
  V5 --> V6[V.6]
  V6 --> G2
  R55 --> G5{{Gate 5 pause}}
  R54 --> G5
  R42 --> G5
  R28 --> G5
  R29 --> G5
  G5 --> R61[6.1a] --> R62[6.2]
  R62 --> Done([pilot-ready build])
```

Re-share lane (optional for done): `E18 → E19 → E25 → E23b → E4 → {E8, E16b, E12}`, all in `reshare.rs` and `backend.rs`, so strictly one at a time.

## 7. Wave plan

**Rules.** At most **6 concurrent workers**: 5 main slots and 1 **flex slot** per wave. The flex slot runs the next Track V item when one is runnable (V.1 only after the owner confirms D5), otherwise the next item from the **overflow queue** in order: E13, 2.5, 3.5, E16a, E7, E14. An item already scheduled in a wave leaves the queue when it starts. In a wave, no two items share an owned path (the path exemption in "Carried unchanged" aside). The orchestrator starts a wave when the "must be merged first" list of the previous wave is merged, or starts an item early when its own dependencies are merged and its paths are free and the cap allows. Merge requires the charter's merge rule. "Pause" rows follow the charter.

| Wave | Main items (owned paths) | Flex slot | Must be merged before the next wave |
|---|---|---|---|
| **W1** | **E21** (`clone/journal.rs`, `clone/backend.rs`, `backend/tests.rs`) · **E22** (`crates/git-shim/`, `core/src/git/command.rs`) · **E23** (`clone/primitive.rs`, `traces/parity/xattr.toml`, `tests/parity.rs`) · **E0** (`scripts/census/`, `evidence/e0.md`, `data/e0/`) · **1.8r** (`conformance/src/swarm.rs`, `traces/swarm/`, `tests/swarm.rs`) | V.1 (`vfs/`, `docs/gates/vfs-v1.md`) if D5 confirmed, else E13 (`tests/prune.rs`, `evidence/e13.md`) | E21, E22, E23, 1.8r (E0 and the flex item may continue) |
| **W2** | **E20** (`clone/backend.rs`, `backend/tests.rs`, `clone/publish.rs`, `traces/parity/early-writer.toml`) · **E1** (`tests/latency.rs`, `evidence/e1.md`) · **E15** (`tests/indexer.rs`, `evidence/e15.md`) · **E6-lite** (`tests/metadata_scale.rs`, `evidence/e6-lite.md`) · **E24** (`core/src/space/inventory.rs`, `evidence/e24.md`) | next V item, else 2.5 (`crates/cli/`) | E20, E1, E0 (E15, E6-lite, E24 may continue) |
| **W3** | **1.11** (`clone/recovery.rs`, `clone/backend.rs`) · **1.12** (`traces/build/`, `tests/build.rs`) · **E17** (`tests/latency_cold.rs`, `evidence/e17.md`) · **1.7b** (`tests/s2_idle_disk.rs`, `evidence/s2-idle-disk.md`) · **2.4** (`daemon/src/reconcile.rs`) | next V item, else 3.5 (`app/Sources/Settings/`) | 1.11, 1.12, E17, E15, E6-lite, 1.7b, 2.4, E24 and any other code item still in flight (flex-slot items included) |
| **W4** (contract wave) | **D3c** alone among code items (frozen files and consumers: see its Owns). **W4 starts only when (a) no code item is in flight (every W1 to W3 item and every flex or overflow code item is merged or stopped) and (b) the owner has approved D3c's exact types in writing.** Docs-and-script-only items (E14) may run beside it | a V item that does not depend on the trait (not V.5), else E14 (`docs/gates/evidence/e14.md`, `scripts/e14/`). Not E16a or E7: D3c edits `crates/conformance/` consumers | D3c |
| **W5** (Gate 1 window; code freeze on measured paths) | **G1** (`docs/gates/gate-1.md`, `data/g1/`) · **2.6** (`daemon/src/coverage.rs`) · **4.3** (`core/src/classify/merge.rs`) · **4.4** (`core/src/classify/activity.rs`) · **3.4** (`app/Sources/Enroll/`) | a V item (`vfs/` only), else 3.5 (`app/Sources/Settings/`) | G1 recorded. **PAUSE: report Gate 1 to the owner and wait.** |
| **W6** (after the owner approves Gate 1; **2026-12-07: the owner accepted proceeding with Gate 1's line 2 and line 4 recorded as misses, so W6 starts now and no longer waits for R1**) | **4.1** (`core/src/space/`, excluding `inventory.rs`) · **4.5** (`core/src/classify/groups.rs`) · **2.7r** (`daemon/src/adopt.rs`) · **E7** (`tests/snapshots.rs`, `evidence/e7.md`) · **E18** (`clone/reshare.rs`, `reshare/tests.rs`, `tests/mmap.rs`) | a V item, else E14 | 4.1, 4.5, 2.7r |
| **W7** | **4.2** (`daemon/src/space_policy.rs`) · **4.6** (`app/Sources/Space/`, `app/Sources/Cleanup/`) · **5.1** (`daemon/src/remove.rs`) · **2.8** (`daemon/src/recovery.rs`) · **E19** (`clone/reshare.rs`, `reshare/tests.rs`) | a V item | 5.1, 2.8, 4.6 |
| **W8** | **5.2** (`daemon/src/cleanup.rs`) · **5.3** (`daemon/src/force.rs`) · **5.4** (`daemon/src/collect.rs`) · **2.9** (`daemon/src/leave.rs`) · **E25** (`clone/reshare.rs`, `clone/backend.rs`) | a V item | 5.2, 5.3, 5.4, 2.9. If V.6 is merged: **Gate 2 comparison and PAUSE** |
| **W9** | **5.5** (`app/Sources/Remove/`) · **E23b** (`clone/reshare.rs`) · **E4** (`clone/reshare/trials.rs`; optional, after E23b if the path is shared) | a V item | 5.5 |
| **W10** | **G5** (`docs/gates/gate-5.md`, `data/g5/`) | none | G5 recorded. **PAUSE: report Gate 5 and wait for the owner.** |
| **W11** (after the owner replies) | **6.1a** (`packaging/`) · **6.3 pilot kit** (`docs/gates/pilot/`) | | 6.1a |
| **W12** | **6.2** (`daemon/src/upgrade.rs`, `packaging/uninstall/`) | | 6.2. **Done:** Gate 5 passed and a pilot-ready build exists. Report. |

**Status note 2026-12-06 (later).** The table above is the plan as written and is unchanged. Progress against it: see [Status update](#status-later). Queued additions that are not in the table: FLAKES (conformance test files; not in W4 or W5) and V1c (`vfs/`, the flex slot's V item).

**R1 (rename) slot, added 2026-12-06. Superseded 2026-12-07: R1 now runs alone just before 6.1a and does not block W6, see [R1 reorder](#r1-reorder-2026-12-07).** The earlier text, kept: R1 runs between W5 and W6: after the Gate 1 pause ends with the owner's approval, and alone among code items. W6 starts when R1 is merged. R1 is not in the table above; the table is otherwise unchanged. See [R1](#r1-rename-to-tadpole-after-gate-1-and-the-availability-check).

Notes. W1 holds `clone/backend.rs` in E21 only; E20 waits for it (W2); 1.11 waits for E20 (W3); E25 and E23b follow E18 and E19 on `reshare.rs` (W6 to W9). **V items:** V.1 and later share only `vfs/` sub-paths named per item, run one at a time except V.3 with V.4, and V.6 needs Gate 1 and 2.9. W4 allows only items that do not touch the trait or its consumers. Overflow items not yet started when their slot closes move to the next wave's flex slot. **Frozen-path rule for flex slots:** in W4 and W5 (D3c and the G1 window) a flex item may not touch `crates/core/src/clone/`, `crates/core/src/git/`, `crates/git-shim/`, `crates/conformance/` or any frozen file. Tests under `crates/conformance/tests/` (E16a, E7, E15, E17 and similar) therefore wait until after G1; if no eligible item exists the flex slot stays idle.

## 8. Worker rules (updated)

The rules live in the [swarm charter](../../swarm-charter.md). v2 differences from the v1 rules, which are superseded where they conflict (the v1 text is kept in v1):

1. Take the item the orchestrator assigns; one item per worker; work only inside **Owns**.
2. Write the failing test first. Run it. Implement. Run `scripts/check.sh`.
3. A needed change outside Owns, and any change to a frozen file, is a **change request**, not an edit. Frozen contracts change only at a gate, with the owner's approval.
4. Report measurements with ranges, labels and the setup. Raw data is committed for any number used at a gate. Never paste file contents into logs. Never invent a number. Never weaken a test.
5. Commit only on your own `ao/` branch and open one PR to main. **Never merge.** The orchestrator merges under the charter's merge rule (this supersedes v1 rule 5, "the owner merges", per the owner's 2026-12-06 authorization).
6. If an acceptance test cannot pass, stop and report (a hard stop in the charter). Do not weaken the test.
7. `Cargo.lock` and the root `Cargo.toml` follow v1 rule 7. Each worktree builds in its own target directory.
8. Anything outside the repository, any install, signing, publishing, system setting or global Git config is a hard stop.

## 9. Self-review

### Scenarios S1 to S12
| Scenario | Item(s) |
|---|---|
| S1 Manual flow | 1.7 (merged #38), re-checked in G1 |
| S2 Restore and rewrite | Git-visible equality 1.7 (merged); idle-disk return 1.7b (reported separately) |
| S3 Burst creation | 1.8r, E20 (decision rule decides the wording; **decided 2026-12-06: relabelled "no worse than plain Git, flagged Pending until complete"**) |
| S4 Conflicting edits | 1.8r |
| S5 Parallel writers | 1.8r |
| S6 Build-heavy | 1.12; rerun on real repositories in 6.3 and used in Gate 1 line 4 |
| S7 Long accumulation | 6.4 (outside "done"), E16a, E8 |
| S8 Service failure | 1.11, E21, E22, 2.8 |
| S9 Adopt and leave | 2.7r (detect, Missed, retry), 2.9; the adoption half deferred by decision 1 |
| S10 Inventory truth | 2.4, 2.6, 5.4, E13 |
| S11 Space truth | E24, 4.1, E7, D3c |
| S12 Cleanup safety | 4.3, 4.4, 4.5, 5.1 to 5.3 |

### E-items and U-items
| Id | Item | Id | Item |
|---|---|---|---|
| E0 | E0 | E14 | E14 |
| E1 | E1 | E15 | E15 |
| E2 | E20 (decision rule) | E16 | E16a, E16b |
| E3 | E23 | E17 | E17 |
| E4 | E4 | E18 | E18 |
| E5 | E5 | E19 | E19 |
| E6 | 6.4 | E20 | E20 |
| E6-lite | E6-lite | E21 | E21 |
| E7 | E7 | E22 | E22 |
| E8 | E8 (after E4) | E23 | E23, E23b |
| E9 | 2.6 plus human GUI check | E24 | E24 |
| E10 | E0, 2.6 | E25 | E25 |
| E12 | E12 (after Gate 1 and E4) | U4 | Track V, Gate 2 |
| E13 | E13 | U10 | E21 |

### Owner decisions of 2026-12-06
| Decision | Item(s) |
|---|---|
| 1 Re-share dormant | 2.7r, E25 (R1 switch), E18, E19, E4, E5 |
| 2 D8 | Gate 1 section, 1.7b, G1 |
| 3 D9 | E21, E22, E20 |
| 4 D1 | E20 (decision rule) |
| 5 D4 | E23, E23b |
| 6 D3 | D3c (wave 4), used by 2.6 and 4.1 |
| 7 D5 | V.1 (blocked until confirmed) |
| 8 D6 | V.1 floor (250 ms, decided 2026-12-06 [S88]); Q4 and Q5 block 6.1b only |
| 9 D7 | 4.6 (Tier A), E12 (Tier B spike after Gate 1), no Tier C. **Superseded 2026-12-07 (Tier B):** T0, T1a, T1b, T1c, T2a, T2b, T2c, T3 ([below](#tier-b-dependency-sharing-items-added-2026-12-07)) |
| 10 D10 | E25, whole-batch locking decided after E19 and E4 |
| 11 Gate 1 numbers | Section 3, G1 |
| 12 Census list | E0 (final set confirmed by the owner) |

### Checks
- Every v1 item has a status in Section 1; every new item has Owns, Produces, Depends on, a test or acceptance and a Done check.
- Every wave lists items with disjoint owned paths; the largest wave is 5 main items plus 1 flex slot = 6.
- Review Focus 6 to 10 are pinned by E20, E21, E22, E23 and the Gate 1 method.
- Added 2026-12-06 (later): E26 (found by E0), FLAKES and V1c are tracked items with status in [Status update](#status-later); they are not in the E-item table above.
- Superseded 2026-12-06 [S88] (earlier text: D2, the V.1 floor and the noise floor flagged as undecided): decided 2026-12-06: D2 shim in-process with D9 as prerequisite; V.1 floor 250 ms; noise floor 64 MiB. Still open: the final census list.

---

## 11. Addendum 2026-12-07: owner answers, R1 reorder, speed levers, Tier B

Added by the PLAN-1 worker. Nothing above this heading is rewritten; superseded text is marked where it stands. Authority: the owner's answers of 2026-12-07, recorded in the [brief](../../brief.md#2026-12-07-gate-1-owner-answers-and-tier-b-scoped-as-an-mvp-item) and [gate-1.md](../../gates/gate-1.md#owner-answers-2026-12-07). **Gate 1 as written does not pass** (line 2 and line 4 are misses); the owner accepted proceeding with both recorded. No pass line, measured number or frozen contract changes.

### R1 reorder (2026-12-07)

<a id="r1-reorder-2026-12-07"></a>

- **Before (superseded, kept above):** R1 runs right after G1 and the owner's approval, **before W6**, alone among code items.
- **Now:** **W6 starts now.** R1 (rename to Tadpole) is **re-slotted to run alone just before packaging (6.1a)**, after the owner has seen the **R1b** result. R1 still needs its owner-approved change request for the frozen files and still runs alone, because it touches every crate; only its place in the order changes.
- **R1b (name availability)** *(answered 2026-12-07: the owner kept the name and accepted the risk in writing, see [R1b](#r1b-name-availability-check-owner-task-not-a-worker-item))* runs **now** as a research item, by a separate worker. It is no longer an owner-only task. The constraint above stands: no worker publishes or registers anything to test availability, and results are recorded in `docs/brief.md` with the date and the source of each check. R1b's result is needed **before R1 and before 6.1a puts a name on an artifact**.
- **Consequence for other items:** every item that was told to keep the name `treepool` until R1 keeps doing so. Items that land between W6 and R1 will be renamed by R1 (the grep test in R1 lists any remaining old identifier). The orchestrator confirms that no W6 item's owned path is one R1 must not collide with at the time R1 is spawned.

### E1c and E1d: creation-speed levers (added 2026-12-07)

<a id="e1c-and-e1d-creation-speed-levers-added-2026-12-07"></a>

Owner decision 3 of 2026-12-07: speed work after the line 2 miss is **scoped, post-pilot and not blocking**. Both items are **recorded, not started, and have no owned paths until claimed**; the orchestrator fills them in from the code at that time and checks them against every running worker (charter section 3). Evidence base: [E1b](../../gates/evidence/e1b.md) (the 2,000-file gap is fixed cost, about 16 Git processes and about 20 journal syncs; the 20,000-file gap is per file: a verified read of every cloned file, then Git's refresh reads it again) and the [Gate 1 record](../../gates/gate-1.md).

| Id | Item | State | Why it is hard | Pass line |
|---|---|---|---|---|
| **E1c** | A **long-lived Git helper process** for creation (for example a persistent `git cat-file --batch` and a reused `update-index` or `read-tree` session), so a creation starts far fewer Git processes | **Queued, not started, post-pilot, not blocking** | Must not change Git-visible results (S1 to S6), must survive a killed helper and a killed shim (E22), and must not hold the repository lock longer | None new. **Line 2 stays as fixed** (at most max(1.5 x plain Git median, plain Git median + 250 ms) at 2,000 and at 20,000 files, small files, width 1); a re-run is a new Gate 1 line 2 record, with the old one kept |
| **E1d** | A **sound form of stat trust**: skip the verified read and Git's refresh of cloned files when their stat data can be trusted, **only if** proven against the CRLF and normalization failure that removed the earlier form | **Queued, not started, post-pilot, not blocking** | The earlier form failed on files whose bytes Git rewrites on checkout (line endings, normalization); any trust must be proven on a fixture that makes those cases visible, and Unknown must never read as trusted | As E1c |

Neither item blocks W6, the pilot, or any gate. They are not part of the "done" definition of the charter.

### Tier B: dependency sharing items (added 2026-12-07)

<a id="tier-b-dependency-sharing-items-added-2026-12-07"></a>

- **Authority and design.** The owner's decision of 2026-12-07: Tier B (dependency sharing) is an MVP item, **for npm and yarn classic only**. It supersedes the Tier B part of D7 ("a spike after Gate 1"). The full design, with the invisibility contract as acceptance criteria, the mechanism, writer safety, the schema question, the supported matrix and the risks, is [docs/design/tier-b-dependency-sharing.md](../../design/tier-b-dependency-sharing.md). The evidence is the [node dependency sharing spike](../../gates/evidence/node-deps-spike.md). **This section is the item list; the design is the specification. Where they differ, the design wins and this section is corrected.**
- **Default state:** off for the alpha, opt-in per repository by a marker file `<git common dir>/treepool/deps-share` (content `auto`), read by the shim like `enabled`. The pilot default is the owner's decision (O1 in the design).
- **Frozen files:** T0, T1a, T1b, T1c, T2a, T2b touch none. **T2c** touches `api/schema.json` and `api/golden/*` and is **not started until the owner approves CR-DEPS-1 and CR-DEPS-2** (drafted in the design, section 6.2, not applied) at a gate window. A PR that touches a frozen file without that approval is not mergeable (charter section 4, rule 4).
- **Order:** T0 first and alone (measurement, no production code); its pre-registered go rule decides whether T1a to T3 proceed. Gate placement is the orchestrator's call; none of these items needs the swarm to pause, and none touches `crates/core/src/clone/` or `crates/conformance/src/`.
- **Review focus pinned by every code item (T1a to T2b):** the invisibility contract C1 to C5 (design section 3), plus review focus 6 (an early writer is never overwritten), 8 (a killed shim leaves no orphan and no finished-looking path) and 10 (every number used at a gate comes from raw data).

| Item | Owns | Depends on | Tests | Done check | Must not touch | Size |
|---|---|---|---|---|---|---|
| **T0** Same-volume and seed-clone measurement (Gate 1c, part 1; no production code) | `crates/conformance/tests/g1c_space.rs` (archived in tag `archive/conformance-g1e-g1c-harnesses-2026-12-09`) (new), `docs/gates/gate-1c.md` (new, T0 section), `docs/gates/data/g1c/t0/` (new) | PR #107 (merged); owner answer O5 | harness unit tests (reduction maths, path scrubbing, map parsing, noise floor); data-safety grep | `gate-1c.md` T0 section with the three results, setup, labels and raw data, and the go or no-go against the pre-registered rule | `g1_space.rs`, `g1b_space.rs`, `build.rs`, production crates, frozen files | M |
| **T1a** Dependency key, PM detection, adapters | `crates/core/src/deps/{mod,key}.rs`, `deps/pm/{mod,npm,yarn_classic}.rs`, `deps/tests/key.rs` (new); `pub mod deps;` in `crates/core/src/lib.rs` (exempt) | T0 go | key table test (C3a); detection fixtures; stub runner | `cargo test -p treepool-core deps::` and `scripts/check.sh rust` green | `crates/core/src/clone/`, `backend.rs`, `types.rs`, `api/`, `crates/git-shim/` | M |
| **T1b** Seed store, capture, materialize, verify, rollback, events | `crates/core/src/deps/{seed,clone,verify,stage,events,hash}.rs`, `deps/tests/{seed,faults,writer}.rs` (new) | T1a | the fault table as tests (C5a, C5b), flipped bit with and without the content hash, concurrent writer, kill at every step, C2a and C2b with a stub PM | every row of C5a and C5b has a named passing test; `scripts/check.sh rust` green | T1a's files, `clone/` (idle.rs is used, not edited), frozen files | L |
| **T1c** Conformance: invisibility and real-PM checks on disposable APFS images | `crates/conformance/tests/deps_seed.rs` (new), `docs/gates/evidence/t1c.md` (new), `docs/gates/data/t1c/` (new) | T1b | C1, C2, C4 rows; real-PM rows `#[ignore]`d and run once, recorded | default tests green in CI; ignored run recorded with raw output | `crates/conformance/src/`, other conformance tests | M |
| **T2a** Shim hook and opt-in marker | `crates/git-shim/src/deps_hook.rs`, `crates/git-shim/tests/deps_hook.rs` (new); **only the one call site** in `crates/git-shim/src/handler.rs`; `mod deps_hook;` in `lib.rs` (exempt) | T1b | C5c (stdout, stderr, exit status byte-equal with the hook on and off), marker reader table, the hook never runs for non-Created outcomes, signal during the hook, C4b | `scripts/check.sh rust` green; existing shim tests unchanged | rest of `handler.rs`, `dispatch.rs`, `parse.rs`, `spool.rs`, `clone/`, frozen files | M |
| **T2b** Daemon accounting and a local status view | `crates/daemon/src/space_report.rs` (additions only), `crates/daemon/src/deps_report.rs` (new), `crates/core/src/deps/status.rs` (new), one new file under `crates/cli/src/` (path confirmed against the merged CLI at spawn; one worker in `crates/cli/` at a time) | T1b | seed counted as an owner (shared and private bytes classified correctly), a 150,000-file budget test, status snapshot | `scripts/check.sh rust` green; `worktrees.list` wire shape unchanged | `api/`, `crates/core/src/space/`, the shim | M |
| **T2c** Schema: settings and reporting (**gated**) | frozen `api/schema.json`, `api/golden/*`; `crates/daemon/src/{server.rs,server/repos.rs,registry/,stub.rs}`; `app/Sources/Client/Models.swift` and Swift tests; CLI settings code | the owner's written approval of CR-DEPS-1 and CR-DEPS-2; T2a, T2b | goldens regenerated from the schema; Swift decoding tests; settings round trip writes and removes the marker | change request linked in the PR; `scripts/check.sh` green on Rust and Swift | everything else | L |
| **T3** Acceptance: line 4 re-run as Gate 1c | `docs/gates/gate-1c.md` (T3 section appended), `docs/gates/data/g1c/t3/` (archived in tag `archive/docs-run-data-2026-12-09`) (new), `crates/conformance/tests/g1c_space.rs` (archived in tag `archive/conformance-g1e-g1c-harnesses-2026-12-09`) (T0's file, extended after T0 merges) | T0, T1b, T1c, T2a | harness unit tests; the T1c and T2a suites on the frozen commit | `gate-1c.md` lists each repository against the criteria below with raw data paths; the orchestrator reports to the owner | everything outside its owned paths; no production code | M |

**T3 success criteria, fixed now.** Line 4 is unchanged: at least 50% less incremental physical space than plain Git on each of at least 3 census repositories above the 64 MiB floor, after the S6 workload. T3 reports (a) the G1b pnpm repositories with a same-volume store, (b) the npm and yarn classic repositories with Tier B on and off, and (c) the union, which is what the line is judged on. **Success** = (c) at least 50% on at least 3 repositories above the floor **and** the invisibility tests green. Anything else is an honest MISS. If fewer than 3 repositories above the floor can be run, line 4 is "not evaluable on this census" and the owner is told the census must grow.

**Paths to check against running workers before each spawn:** `crates/core/src/deps/` (T1a, T1b, T2b's `status.rs` share it, so one worker at a time there); `crates/conformance/tests/g1c_space.rs` (archived in tag `archive/conformance-g1e-g1c-harnesses-2026-12-09`) (T0 then T3); `crates/git-shim/src/handler.rs` (T2a's call site; any other item in the shim waits); `crates/daemon/src/space_report.rs` and `crates/cli/src/` (shared with other daemon and CLI items).

# Source register

Accessed 2026-12-05. Publication dates for the live references below are unverified. Tool descriptions are maintainer claims. No performance claims were adopted.

[S0] Owner’s idea in this private chat, 2026-12-05. No public URL.

[S1] [Git worktree manual](https://git-scm.com/docs/git-worktree)

[S2] [Apple clonefile manual](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/clonefile.2)

[S3] [git-cow README](https://github.com/gabrielkoerich/git-cow)

[S4] [git-worktree-apfs README](https://github.com/dannolan/git-worktree-apfs)

[S5] [Linux kernel OverlayFS documentation](https://docs.kernel.org/filesystems/overlayfs.html)

[S6] [Git attributes manual](https://git-scm.com/docs/gitattributes)

[S7] [git-cow-worktree README](https://github.com/josharian/git-cow-worktree)

[S8] Owner clarification in this chat, 2026-12-05. Agents usually create worktrees. The desired interface is unchanged Git CLI syntax.

[S9] [Git hook timing](https://git-scm.com/docs/githooks#_post_checkout)

[S10] [Git configuration manual, alias rules](https://git-scm.com/docs/git-config)

[S11] [Upstream Git v2.50.1 worktree implementation](https://raw.githubusercontent.com/git/git/v2.50.1/builtin/worktree.c). Versioned upstream source, not an audit of Apple's build.

[S12] [Codex desktop worktrees](https://developers.openai.com/codex/app/worktrees). Documents detached checkout, not executable precedence.

[S13] [Agent Orchestrator workspace](https://docs.orchestrator.inc/plugins/workspaces/worktree/) and source at the installed build commit b9504148a7f8, built 2026-12-02. [Adapter](https://github.com/OrchestratorInc/agent-orchestrator/blob/b9504148a7f8/backend/internal/adapters/workspace/gitworktree/workspace.go), [arguments](https://github.com/OrchestratorInc/agent-orchestrator/blob/b9504148a7f8/backend/internal/adapters/workspace/gitworktree/commands.go), [process launch](https://github.com/OrchestratorInc/agent-orchestrator/blob/b9504148a7f8/backend/internal/process/command.go).

[S14] [Claude Code WorktreeCreate](https://code.claude.com/docs/en/hooks#worktreecreate).

[S15] [Local inspection and probe](launcher-check.md), 2026-12-05. Owner selected Codex, Agent Orchestrator and Claude in this chat. No public URL for installed bundles or observations.

[S16] [Local forwarding experiment](launcher-check.md), 2026-12-05. Sanitized observations retained in the follow-up section. No public URL.

## Feasibility study · accessed 2026-12-05

[S17] [git-cow-worktree pinned source](https://github.com/josharian/git-cow-worktree/tree/0f6852cebe494a29dd5fe28eb5077bdb8fda912c). Commit date 2026-08-17. MIT. README, index and clone implementation, local build.

[S18] [git-cow pinned source](https://github.com/gabrielkoerich/git-cow/tree/123b4359d06eaafbf0e4ef004bcade895e93f5a0). Commit date 2026-12-05. MIT. README, src/main.rs option dispatch and local build.

[S19] [Local study and reproduction instructions](spikes/README.md). Observed 2026-12-05. The harness and raw records were private at the time. See the [archived scripts](archived/research-2026-12-17.md) and [raw records](spikes/results/README.md). [Cohort tables](spikes/results/tables.md).

Live manuals below, publication dates unverified. Platform documentation establishes primitives, not cross-platform test results.

[S20] [Linux FICLONE](https://man7.org/linux/man-pages/man2/FICLONE.2const.html)

[S21] [Linux FIDEDUPERANGE](https://man7.org/linux/man-pages/man2/FIDEDUPERANGE.2const.html)

[S22] [Microsoft ReFS block cloning](https://learn.microsoft.com/en-us/windows-server/storage/refs/block-cloning)

[S23] [Git read-tree](https://git-scm.com/docs/git-read-tree)

[S24] [Git update-index](https://git-scm.com/docs/git-update-index)

[S25] [Git check-attr](https://git-scm.com/docs/git-check-attr)

[S26] [Git sparse-checkout](https://git-scm.com/docs/git-sparse-checkout)

[S27] [pnpm packageImportMethod](https://pnpm.io/settings)

[S28] [Apple fcntl.h, also inspected in local Command Line Tools SDK](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/fcntl.h)

[S29] [Git checkout-index](https://git-scm.com/docs/git-checkout-index)

## Architecture exploration · accessed 2026-12-05

[S30] Owner clarification, private chat, 2026-12-05. Explore the virtual filesystem and managed central checkout/store as full product architectures. No public URL.

Live documentation below. Publication dates unverified. Project descriptions are maintainer claims. No new tool or mount was tested.

[S31] [Cloudflare ArtifactFS, supported operations and limitations](https://github.com/cloudflare/artifact-fs)

[S32] [Orktree, live lower directory warning](https://github.com/patricklbell/orktree)

[S33] [macFUSE backends and limitations](https://github.com/macfuse/macfuse/wiki/FUSE-Backends)

[S34] [simgit, platform strategies](https://github.com/abendrothj/simgit)

[S35] [Git cat-file](https://git-scm.com/docs/git-cat-file)

[S36] [Git update-ref](https://git-scm.com/docs/git-update-ref)

[S37] Owner, private chat, 2026-12-05. Re-share automatically once safe. Explore virtual filesystem backed by central store. No public URL.

[S38] [Git restore manual](https://git-scm.com/docs/git-restore). Live reference accessed 2026-12-05. Publication date unverified.

[S39] [Git switch manual](https://git-scm.com/docs/git-switch). Live reference accessed 2026-12-05. Publication date unverified.

[S40] Owner, private chat, 2026-12-05. Move to an overview and discussion of the app, process and plan. No public URL.

[S41] Owner, private chat, 2026-12-05. Enable once per repository, manage supported worktrees automatically, flag misses and open the planning swarm with the developer journey. No public URL.

[S42] Owner, private chat, 2026-12-05. Existing worktrees join automatically once safe. Busy worktrees show pending and retry without interrupting the agent. No public URL.

[S43] Owner assent in private chat, 2026-12-05. Understood as accepting the recommended warnings by default and optional per-volume minimum for new managed worktrees. No numeric threshold selected.

[S44] Owner, private chat, 2026-12-05. Accepted reviewed in-app worktree removal and wants to track all opted-in repositories. Dashboard layout and activity detail remain proposals. No public URL.

[S45] Owner, private chat, 2026-12-05. Initial release is a background tray app with basic UI, repository controls, worktree inventory, merge status, optional counts, normal and forced removal, cleanup and settings. No public URL.

[S46] [Git merge-base manual](https://git-scm.com/docs/git-merge-base). Live manual accessed 2026-12-05. Publication date unverified.

[S47] [Git merge manual](https://git-scm.com/docs/git-merge). Squash behavior. Live manual accessed 2026-12-05. Publication date unverified.

[S48] Owner, private chat, 2026-12-05. Separate older worktrees with probable integration or apparent disuse into Needs review. Distinguish new worktrees and those with confirmed removal readiness. No idle threshold chosen. No public URL.

[S49] Owner, private chat, 2026-12-05. Accepted the proposed 30-day inactivity default with an adjustable setting. App-wide inheritance is a proposed UI detail. No public URL.

[S50] Owner, private chat, 2026-12-05. Asked about readiness and sprint planning for the initial MVP. Sprint sequence and platform assumptions are proposals. No public URL.

[S51] Owner, private chat, 2026-12-05. Asked to work through the app design, settle the plan and produce MVP sprints and work items for a swarm of workers. No public URL.

[S52] Owner, private chat, 2026-12-05. Ship the MVP on native APFS clones. Build the virtual filesystem on a parallel track behind the same storage interface, as an opt-in backend after it passes conformance. No public URL.

[S53] Owner, private chat, 2026-12-05. The MVP is macOS-only on APFS. No public URL.

[S54] Claude proposal in private chat, 2026-12-05, not an owner decision: Rust workspace for core, daemon, shim and CLI, a native SwiftUI menu bar app, contract-first API and storage interface. Awaiting owner approval of the design document. No public URL.

[S55] Owner, private chat, 2026-12-05. Run both tracks. Clones ship first, the VFS is built in parallel and may become the primary backend if it passes a promotion gate. The main use is a harness with about ten agents on separate worktrees. No public URL.

[S56] Owner, private chat, 2026-12-05. Main use cases are normal Git worktree flows with pnpm-like disk savings, agent swarms and app-building agent flows producing many worktrees over time, several agents on the same repo and files, and an app that is the source of truth for reclaiming disk. No public URL.

[S57] Owner, private chat, 2026-12-05. Approved the MVP design with both tracks and asked for the full backlog of sprints and work items. No public URL.

[S58] Owner, private chat, 2026-12-05. Kickoff decisions: code lives in this repository, workers commit on `ao/` branches and open PRs to main with the owner merging, Phase 0 build authorized and later phases authorized at each gate, backlog patched (S6 item, board change, worker rules), and Track V item V.0 is research only with any mount tooling install needing separate explicit approval. No public URL.

[S59] Owner, private chat, 2026-12-05, relayed to the worker by the coordinating orchestrator. Approved all nine Gate 0 review questions as recommended (six on the trait and types, three on the RPC) and decided how shared bytes are measured (backlog item 0.8). The `merge_target` `app_default` of `null` is an orchestrator call listed for owner awareness. Frozen commit and a local `scripts/check.sh` run are recorded in [gate-0.md](gates/gate-0.md). No public URL.

## Mount mechanism study (V.0) · accessed 2026-12-05

Entries S60 to S85 back [vfs-mounts.md](gates/vfs-mounts.md). S86 records the owner's answers to its questions. Forum posts by developers are user claims, not Apple statements, unless the entry says the reply came from Apple. Performance figures in them are one-off anecdotes and vendor claims. They are recorded as claims and were not adopted.

[S60] [macFUSE 5.1.0 release notes](https://macfuse.github.io/2025/10/30/macfuse-5.1.0.html). Posted 2025-10-30.

[S61] [macFUSE home page](https://macfuse.github.io). Version list and the 5.5.0 requirement line.

[S62] [macFUSE wiki, FUSE Backends](https://github.com/macfuse/macfuse/wiki/FUSE-Backends). Page shows edited 2026-10-19.

[S63] [macFUSE wiki, Getting Started](https://github.com/macfuse/macfuse/wiki/Getting-Started). Page shows edited 2026-02-17.

[S64] [macFUSE wiki, Open Source Status](https://github.com/macfuse/macfuse/wiki/Open-Source-Status). Page shows edited 2025-07-10.

[S65] [macFUSE wiki, Mount Options](https://github.com/macfuse/macfuse/wiki/Mount-Options). Page shows edited 2024-12-03 and is written for the kernel backend.

[S66] [macFUSE LICENSE.txt](https://raw.githubusercontent.com/macfuse/macfuse/release/macfuse/LICENSE.txt). Condition 4 restricts binary redistribution bundled with commercial software. Not legal advice.

[S67] [macFUSE wiki, Troubleshooting](https://github.com/macfuse/macfuse/wiki/Troubleshooting). Page shows edited 2026-11-09 and mentions a 5.6.0 release that was not matched to a release post.

[S68] [macFUSE 5.5.0 release notes](https://macfuse.github.io/2026/10/17/macfuse-5.5.0.html). Posted 2026-10-17.

[S69] [macFUSE wiki, FUSE Features](https://github.com/macfuse/macfuse/wiki/FUSE-Features). Page shows edited 2025-03-08, so it predates 5.5.0 and is stale on locking.

[S70] [Apple Developer Forums, mounting FSKit with FSPathURLResource on macOS 26](https://developer.apple.com/forums/thread/799283). September 2025. Includes replies from Apple Developer Technical Support and a developer's CPU comparison of FSKit and macFUSE.

[S71] [Apple Developer Forums, FUSE compat surface plans](https://developer.apple.com/forums/thread/831338). June to October 2026. A developer's list of missing operations with Apple replies.

[S72] [Apple Developer Forums, FSKit and CI automation for filesystem development](https://developer.apple.com/forums/thread/838060). July 2026. Unanswered developer question.

[S73] [Apple Developer Forums, failure to mount an FSKit volume sometimes](https://developer.apple.com/forums/thread/804432). October 2025 to July 2026. Developer reports with Apple replies.

[S74] [Apple FSKit documentation overview](https://developer.apple.com/documentation/fskit). The fetched page returned only its title, so it is used only through a search-result summary.

[S75] [Apple Developer Forums, FSKit entitlements, sandboxed mounting and unmounting for Mac App Store distribution](https://developer.apple.com/forums/thread/860680). Search-result summary only. The thread was not read.

[S76] [Apple Developer Forums, FSKit volume mount fails with Permission denied](https://developer.apple.com/forums/thread/798328). The fetch returned HTTP 429, so the thread was not read. Only its title and a search-result summary were seen.

[S77] Local read-only checks on the owner's machine, 2026-12-05: `sw_vers`, `uname -m`, `csrutil status`, `systemextensionsctl list`, `pkgutil --pkgs`, `man mount_nfs`, `man nfs.conf`, `/etc/nfs.conf`, directory listings of `/Library/Filesystems` and `/Library/Extensions`, the FSKit headers in the Xcode 26.6 SDK, and the Info.plist and entitlements of Apple's `com.apple.fskit.exfat.appex`. Nothing was installed or mounted. No public URL.

[S78] [rclone serve nfs documentation](https://rclone.org/commands/rclone_serve_nfs/). Marked experimental, added in v1.65.

[S79] [rclone forum, Mounting on macOS using NFS is now on master](https://forum.rclone.org/t/mounting-on-macos-using-nfs-is-now-on-master/42194). October 2023.

[S80] [nfsserve README](https://github.com/huggingface/nfsserve). Rust NFSv3 server, BSD-3-Clause. The repository was fetched under the huggingface organization and the README calls it incomplete.

[S81] [hf-mount README](https://github.com/huggingface/hf-mount). Apache-2.0. Maintainer claims.

[S82] [OSNews, userspace FUSE for macOS](https://www.osnews.com/story/135263/userspace-fuse-for-macos/). Search-result summary only. The page was not read. Commenter opinion.

[S83] [FUSE-T project page](https://github.com/macos-fuse-t/fuse-t), as described by a search-result summary on NFSv4 support for xattrs and locks. Maintainer claim. Same page as S84, which was read in full.

[S84] [FUSE-T README](https://github.com/macos-fuse-t/fuse-t). Maintainer claims. License and latest release date could not be read.

[S85] [FUSE-T wiki home](https://github.com/macos-fuse-t/fuse-t/wiki). Page shows edited 2026-04-02. The FUSE T wiki subpage failed to load.

[S86] Owner, private chat, 2026-12-05, relayed to the worker by the coordinating orchestrator. Answers to the eleven V.0 questions in [vfs-mounts.md](gates/vfs-mounts.md): nine decided or deferred, two (the Apple Developer account and distribution route, and sale or bundling for the macFUSE license) still open. The relayed answers also accept the study's mount order. The editor-style scan multiple is an orchestrator proposal awaiting owner confirmation. No public URL.

[S87] Owner, private chat, 2026-12-06, relayed to the worker by the coordinating orchestrator. Twelve decisions that prepare the implementation swarm: PR 39 (re-share, item 1.10) merged as dormant code with re-share off by default; Gate 1 as creation-only numbers (D8); fixes before Gate 1 (D9); the hidden-path prototype and its decision rule (D1); the `CLONE_NOXATTR` test (D4); the contract change at Gate 1 (D3); the Network Volumes approval for V.1 (D5); the editor-scan multiple with a floor and the open Q4 and Q5 (D6); Tier A, a conditional Tier B spike and no Tier C (D7); index-lock scope (D10); the fixed Gate 1 numbers; and the census list to be confirmed. Also the swarm scope: pauses at Gates 1, 2 and 5, at most 6 workers, no heartbeat, and the definition of done. The re-share stress-run figures in the brief entry are worker-reported. The four design reviews and the census candidate list are artifacts kept outside Git; the reviewers' findings are summarized in [the tech design](design/tech-design.md#reviewlog). No public URL.

[S88] Owner, private chat, 2026-12-06, relayed to the worker by the coordinating orchestrator, in two messages. First, one decision: if CI on main is failing and the cause looks small and easy to fix, the orchestrator fixes it without asking; if it is odd and its cause is not understood, the orchestrator stops and asks. The conditions and procedure were drafted from it in the [swarm charter](swarm-charter.md#6-hard-stops) and are not the owner's wording. Second, later the same day, four approvals relayed by orchestrator session treepool-1: D2 (the shim creates worktrees in-process, with the D9 fixes as prerequisites); the V.1 editor-scan absolute floor of 250 ms; the reclaim noise floor of 64 MiB; and permission to clone the census list into disposable temp directories. No public URL.

[S89] Owner, private chat, 2026-12-06, relayed to the worker by the coordinating orchestrator (session treepool-1) as the "V.1 corrected run: owner-approved plan", a brief kept outside Git (orchestrator artifact `v1-corrected-run-brief.md`). Approved the corrected V.1 plan: a fixes PR (harness, tracker, descriptors, docs honesty, CI only if under about 30 s), then a corrected full run by the owner in Terminal, with run controls and a decision rule fixed before the run. The plan and rule are recorded in [brief.md](brief.md#2026-12-06-v1-corrected-run-plan-and-decision-rule). The brief says the two final reviews [S90] agree. No public URL.

[S90] Two independent final reviews of Track V after the V.1 diagnosis, 2026-12-06, written by two reviewer sessions that did not read each other's files (a Claude Opus reviewer and a Codex reviewer), kept outside Git (orchestrator artifacts `treepool-39/final.md` and `treepool-41/final.md`). Reviewed `origin/main` at `5af3b17` (which contains PR 46) and the diagnose run [S91]. Reviewer claims and predictions, not owner decisions; their conclusions are summarized in [the tech design](design/tech-design.md#vfs-status) and [vfs-v1.md](gates/vfs-v1.md). Predictions in them are predictions, not measurements. No public URL.

[S91] V.1 `--diagnose` run, 2026-12-06 (directory `vfs-diag-20261206-163432`, orchestrator artifact outside Git): one NFS view, two `git status` calls, Git trace2 and `nfsstat -c` before and after. Its raw files are **not in the repository**, so numbers taken from it are [measured] by that run but cannot be re-checked from Git; the committed [first run data](../vfs/results/v1-20261206-124851.jsonl) and [vfs/DIAGNOSIS.md](../vfs/DIAGNOSIS.md) are the repository's record. No public URL.

[S92] Owner, written approval, 2026-12-06, relayed to the worker by the coordinating orchestrator. The owner's reply to the [D3c change request](gates/evidence/d3c-change-request.md) (checklist in its section 11), quoted in full: "I approve the D3c change request d3c-change-request.md as written, with these changes: none. Decisions: A types as written; B wire as written; 1 trait shape = outcome value (create_view returns Result<CreateOutcome, BackendError>); 2 one VolumeUnsupported; 3 zero-length files excluded from the slot; 4 delegations on the wire now in diagnostics.status; 5 leave not-measured versus measured-zero as documented (4.1 gates on coverage == Managed); 6 no wire version bump, no external client of treepool/0 exists; 7 ReclaimEstimate carries the unmeasurable slot. Date: 2026-12-06." No public URL.

[S93] Owner, written approval, 2026-12-07, relayed to the worker by the coordinating orchestrator (session treepool-1). Gate 1 decision 5, option (a): run the S6 build workload on disposable copies of the census repositories, with install scripts off and each lockfile checked first; the pass line is not changed. The brief, kept outside Git (orchestrator artifact `g1b-line4-brief.md`), states what the approval covers and what it does not. Recorded in [brief.md](brief.md#2026-12-07-gate-1-decision-5-option-a-run-the-s6-build-workload-on-disposable-copies); result in [gates/gate-1b.md](gates/gate-1b.md). No public URL.

[S94] Owner, written answers, 2026-12-07, relayed to the PLAN-1 worker by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. "As recommended" for every open Gate 1 decision, and Tier B (dependency sharing for npm and yarn classic) scoped as an MVP item. Recorded in [brief.md](brief.md#2026-12-07-gate-1-owner-answers-and-tier-b-scoped-as-an-mvp-item) and [gates/gate-1.md](gates/gate-1.md#owner-answers-2026-12-07). The brief entry was written before this id existed and says none was assigned. No public URL.

[S95] Owner, written answer, 2026-12-07, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git, after the owner read the R1b availability report ([naming-availability.md](naming-availability.md), PR #109). Keeps the name Tadpole and accepts the remaining risk in writing; the same-name Mac app judged a non-issue. Recorded in [brief.md](brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk). The brief entry was written before this id existed and says none was assigned. No public URL.

[S96] Owner, written answer, 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. Answers O2 ("allow fsevents and esbuild scripts for the seed-clone re-run"), makes the npm check read only, and authorizes one re-run of the Tier B seed-clone measurement. The quoted words are as the brief entry gives them. Recorded in [brief.md](brief.md#2026-12-08-gate-1c-re-registered-o2-answered-allow-fsevents-and-esbuild-scripts-npm-check-made-read-only-t0-re-run-once); result in [gates/gate-1c.md](gates/gate-1c.md#2026-12-08-re-run-nc-g1-and-nc-g2-o2-answered). The brief entry was written before this id existed and says none was assigned. No public URL.

[S97] Owner, written approval, 2026-12-07 and 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git. Approves the R1 change request [r1-rename-to-tadpole.md](change-requests/r1-rename-to-tadpole.md) (PR #132) as written, items A to J as recommended; chooses the reverse-DNS and bundle prefix `io.github.dills122.tadpole`; keeps the name Tadpole; and slots R1 alone after the usability pass and before packaging 6.1a. The relay gives the content, not the owner's literal reply, so no quotation is recorded. Recorded in [brief.md](brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed). No public URL.

[S98] Owner, written answers, 2026-12-07 and 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git. Code license Apache-2.0; brand assets under `docs/brand` stay all-rights-reserved; copyright holder "Tadpole contributors" (confirmed 2026-12-08); an Apple Developer account exists; the app is open source; the owner performs signing and no certificate or secret goes into the repository or a prompt. Answers Q4 and Q5 of [swarm-charter.md](swarm-charter.md#10-what-is-human-only). Recorded in [brief.md](brief.md#2026-12-08-license-copyright-holder-apple-developer-account-and-open-source). No public URL.

[S99] Owner rules, 2026-12-07, relayed to the workers by the coordinating orchestrator (session treepool-1) in the "W7 common brief", a brief kept outside Git (orchestrator artifact `w7-common-brief.md`). The MVP-only rule, the "compute is not free" rule, and the cheap-checks-on-pull-requests CI shape. The brief's wording is the orchestrator's, not the owner's. Recorded in [brief.md](brief.md#2026-12-07-mvp-only-rule-compute-is-not-free-and-the-cheap-checks-ci-shape); CI behavior in [ci.md](ci.md). No public URL.

[S100] Owner, written direction, 2026-12-07 and 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git. Tadpole builds no package manager or content store of its own (option D of [design/node-pnpm-engine.md](design/node-pnpm-engine.md) struck); the pnpm-under-the-hood idea is kept for measurement; early versions would be an explicit opt-in `tadpole node setup`, never an automatic change to a repository; the bar is "installs, builds, runs, tests pass". Recorded in [brief.md](brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold). No public URL.

[S101] Owner, written authorizations, 2026-12-07 and 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git, for five runs: G1d (non-Node line 4, same terms as [S93]), the NC-1 seed-clone re-run ([S96]), NB1 (pnpm engine go/no-go, public repositories only), SPIKE-RUST (Cargo `target/` sharing, this repository as subject, no product code) and usability pass 1 (test and report only). Each run's scope limits are in the run's own report and are summarized in [brief.md](brief.md#2026-12-08-authorizations-for-the-evidence-runs-and-their-scope-limits). The SPIKE-RUST and NB1 reports named this authorization before it had an id. No public URL.

[S102] Owner, written decision, 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git, after NB1 ([gates/evidence/np1.md](gates/evidence/np1.md), NO-GO as registered) and the NC-1 re-run (GO). The seed clone (Tier B, items T1a to T3) is the chosen Node dependency path, npm and yarn classic only; the pnpm engine is on hold; the schema and settings item T2c needs the owner's written approval of the change request at a gate window. Recorded in [brief.md](brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold). No public URL.

[S103] Owner, written decisions, 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in briefs kept outside Git, after [usability/pass-1.md](usability/pass-1.md): B1 removal option B (lenient for clean, settled worktrees, with explicit confirmation); the real-Mac idle fix FIX-3; CLI removal (M3) deferred; SHIM-2 form 2 (`worktree add <path> <existing-branch>`) skipped because it needs a frozen type; and the dogfood plan (one reversible login-shell `PATH` line, only after the pass-through comparison is PASS, the owner restarts Agent Orchestrator). Recorded in [brief.md](brief.md#2026-12-08-usability-pass-1-decisions-b1-fix-3-cli-remove-shim-2-dogfood-plan). No public URL.

[S104] Owner, report, 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git: the owner deleted 104 merged remote branches on the GitHub repository. The count is as relayed; this repository cannot check it. Recorded in [brief.md](brief.md#2026-12-08-remote-branch-cleanup-done-by-the-owner). No public URL.

[S105] [sccache configuration](https://docs.rs/crate/sccache/0.15.0/source/docs/Configuration.md). Documents `SCCACHE_BASEDIRS` and the working-directory hashing option. Used by [gates/evidence/rust-target.md](gates/evidence/rust-target.md) (M4) through a search-result snippet only; the page was not opened. Documented claim, not run.

[S106] [Rust users forum, share build cache with sccache across git worktrees](https://users.rust-lang.org/t/share-build-cache-with-sccache-across-git-worktrees/143761). Used by the M4 section of [gates/evidence/rust-target.md](gates/evidence/rust-target.md) through a search-result snippet only; the thread was not opened. The reported hit counts are a poster's claim and were not checked.

[S107] [Cargo pull request 15104, `build.build-dir`](https://github.com/rust-lang/cargo/pull/15104). Used by the M4 section of [gates/evidence/rust-target.md](gates/evidence/rust-target.md) through a search-result snippet only; the page was not opened.

[S108] [Rust blog, build dir layout v2: call for testing](https://blog.rust-lang.org/2026/03/13/call-for-testing-build-dir-layout-v2), 2026-03-13. Used by the M4 section of [gates/evidence/rust-target.md](gates/evidence/rust-target.md) for the statement that the build-dir layout is internal and its default may change, through a search-result snippet only; the page was not opened.

[S109] [Cargo reference, build cache](https://doc.rust-lang.org/beta/cargo/reference/build-cache.html). Used by the M4 section of [gates/evidence/rust-target.md](gates/evidence/rust-target.md) for Cargo's `build-dir` setting, through a search-result snippet only; the page was not opened. Beta-channel documentation.

[S110] Owner, written approval, 2026-12-08, relayed by the coordinating orchestrator (session treepool-1) in the UI-0 brief kept outside Git. Approves all ten open questions of section 6 of [design/app-ui.md](design/app-ui.md) "as recommended" (the owner's words as the brief gives them). The relay is one blanket phrase, not ten separate answers, and the owner's literal reply is not in this repository. Question 10 had no written recommendation, so what "as recommended" covers for it is not recorded. Recorded in [brief.md](brief.md#2026-12-08-app-ui-design-approved-all-ten-section-6-answers-as-recommended). No public URL.

[S111] Owner, written decisions, 2026-12-08 (evening), relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git: cleanup default 14 days (#166), T2c deferred (#168), Rust build output outside Gate 1 line 4 (#170), VFS and Gate 2 parked (#192), CI gating kept strict (#190), the two old branches archived as tags (#176), Tier B and pnpm design questions confirmed or moot (#189), E7 stand-in accepted (#210), brand answers (#191), signing option A (#297) and the UI-8 wording approved (#242, #229). The owner's literal replies are not in this repository; the quotes in the brief entry are as relayed. Recorded in [brief.md](brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording). No public URL.

[S112] Owner, answers 1 and 2 of the owner's question list, 2026-12-09, relayed by the coordinating orchestrator (session treepool-1) in a log kept outside Git: appcast on a Cloudflare Pages site at https://tadpole.shrimpworks.dev/appcast.xml (final; DMGs stay GitHub release assets; `site` branch, no deploy token), and the EdDSA key only in the owner's login keychain. Recorded in the [brief](brief.md#2026-12-09-owner-decision-appcast-hosting-and-key-custody) and [design/updates.md](design/updates.md#5-the-appcast).

[S113] Vendor pages read on 2026-12-09 for the hosting facts: Cloudflare Pages ([limits](https://developers.cloudflare.com/pages/platform/limits/), [branch build controls](https://developers.cloudflare.com/pages/configuration/branch-build-controls/), [GitHub integration](https://developers.cloudflare.com/pages/configuration/git-integration/github-integration/), [build configuration](https://developers.cloudflare.com/pages/configuration/build-configuration/), [custom domains](https://developers.cloudflare.com/pages/configuration/custom-domains/), [serving pages](https://developers.cloudflare.com/pages/configuration/serving-pages/), [headers](https://developers.cloudflare.com/pages/configuration/headers/)) and Sparkle ([App Transport Security](https://sparkle-project.org/documentation/app-transport-security/), [customization](https://sparkle-project.org/documentation/customization/), [system profiling](https://sparkle-project.org/documentation/system-profiling/), [sandboxing](https://sparkle-project.org/documentation/sandboxing/), and the 2.x source file `SPUUserAgent+Private.m`). Used by [design/updates.md section 5](design/updates.md#5-the-appcast). Facts the pages do not state are marked [unverified] there.

[S114] Owner, written decision, 2026-12-09, relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git: archive the BO-7 harnesses `g1e_*.rs` and `g1c_space.rs`, retire the Gate 1 evidence harness tests (`g1*`, `latency*`) and archive the raw evidence and gate data, each by an annotated git tag with a stub and rewritten links, never a silent delete (trackers #454 A1 and A2, #450). The owner's literal reply is not in this repository. Recorded in [brief.md](brief.md#2026-12-09-owner-decision-archive-the-one-shot-evidence-harnesses-and-the-raw-run-data-by-annotated-tag-s114); the files are in the three `archive/*-2026-12-09` tags named there.

[S115] Sparkle documentation and source, read 2026-12-09: [documentation](https://sparkle-project.org/documentation/), [customization](https://sparkle-project.org/documentation/customization/), [publishing](https://sparkle-project.org/documentation/publishing/), [security and reliability](https://sparkle-project.org/documentation/security-and-reliability/), [sandboxing (removing XPC services, signing order)](https://sparkle-project.org/documentation/sandboxing/); Sparkle 2.10.1 (released 2026-10-25 per the GitHub releases API) `Package.swift`, `SUAppcastDriver.m`, `SPUDownloadDriver.m`, `SPUUpdater.m`, `SPUUserAgent+Private.m`, `Downloader/SPUDownloader.m` from `raw.githubusercontent.com/sparkle-project/Sparkle/2.10.1/`; the tools `generate_keys`, `generate_appcast` and `sign_update` were run only with `--help` from the SwiftPM artifact. Used by [design/updates.md, sections 4 to 6](design/updates.md#4-sparkle-configuration-opt-in-off-by-default) and [5.2](design/updates.md#52-sparkles-own-request-read-from-its-source-2101-2026-12-09-s115). Also read for the privacy wording: the Cloudflare Pages Functions pricing and deploy-anything pages. Not read: any real captured request (the headers Apple's networking adds), redirect behaviour beyond the absence of a handler.

[S116] Sparkle 2.10.1, read 2026-12-09 for the update-safety fixes (#546 to #549): the public headers `SPUUserDriver.h` (the replies to `showReadyToInstallAndRelaunch:` and `showUpdateFoundWithAppcastItem:state:reply:`: Dismiss keeps an installing update and it "will also still be installed after the application is terminated"; Skip "cancels the current update that has begun installing ... this update version is not skipped in the future") and `SPUUpdaterDelegate.h`, the `CHANGELOG` (feed signing added in 2.9.0, "signing and verifying appcast feeds", #2822, #2828), all from the pinned SwiftPM artifact (`Sparkle-for-Swift-Package-Manager.zip` of 2.10.1, already in the local SwiftPM cache); `sign_update --help` and `generate_appcast --help` from the same artifact (run with `--help` only: a feed is signed in place by `sign_update <appcast.xml>` and checked by `sign_update --verify <appcast.xml>` with no signature argument); and the [customization](https://sparkle-project.org/documentation/customization/) page (`SURequireSignedFeed` "available since Sparkle 2.9", needs `SUVerifyUpdateBeforeExtraction`; `SURequireFeedBundleIdentifier` and `SUAllowsKeyRotationBeforeExtraction` are 2.11 beta) and the [publishing](https://sparkle-project.org/documentation/publishing/) page ("run sign_update on the appcast file to update and sign it"). Second-opinion review of PR #539 (orchestrator audit artifact `review-539-sparkle.md`, outside Git) for `SPUUpdaterSettings.m` (`SUSendProfileInfo` decides the profile). Used by [design/updates.md](design/updates.md) sections 4, 6, 8 and 10.

[S117] Owner answers 1 to 24 and the extra decisions X1 and X2, 2026-12-09 (batches 1 to 3) and 2026-12-10, relayed by the coordinating orchestrator (session treepool-1) from a question list and an answer log kept outside Git; the owner's literal replies are not in this repository. Questions 13, 20 and 25 to 40 had no final answer recorded when this was written (**superseded for 26 to 32, 34 to 39 and the new question 41 by the batch 5 answers of 2026-12-10**, same relay; see the [brief](brief.md#batch-5-2026-12-10-questions-26-to-32-34-to-36-37-to-39-and-41)). Recorded in [brief.md](brief.md#2026-12-09-and-2026-12-10-owner-answers). The read-only settings facts in that entry (private vulnerability reporting, secret scanning, push protection, Dependabot security updates, the `main` ruleset rules, issue states) are `gh` reads of 2026-12-10, not owner statements.

[S118] Rust build-output sharing spike, worker treepool-279, 2026-12-09, requested by the coordinating orchestrator (session treepool-1): a check of an unverified third-party write-up against the earlier Rust measurements, with new runs on one M1 Max Mac (one run each; load average 57 to 104, so only CPU seconds are claimed). Third-party pages read on that day: the Kache README and worktrees doc, the cargo-pool and Mitts READMEs, sccache's docs/Rust.md, the `reflink-copy` and `clonetree` READMEs, and rust-lang/cargo issues #16804, #5931, #4282, #16147 and #15010; the claims about those projects are as the report states them, with its own labels. Not run: Kache (its setup is a hard stop), a release profile, test targets, `--remap-path-prefix`, a second repository. Recorded as [gates/evidence/rust-build-sharing-spike.md](gates/evidence/rust-build-sharing-spike.md) and used by [rust-build-output.md](rust-build-output.md). Its recommendations (questions 37 to 40) are not owner decisions. No public URL.

[S119] Cargo documentation, read 2026-12-10 (fetched with curl, page text read): [Environment Variables](https://doc.rust-lang.org/cargo/reference/environment-variables.html) (`CARGO_INCREMENTAL`: set to 0 it forces incremental compilation off; `CARGO_PROFILE_<name>_DEBUG`: what kind of debug info to include, see `profile.<name>.debug`) and [Profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) (the `incremental` value can be overridden globally with `CARGO_INCREMENTAL`). Used by [rust-build-output.md](rust-build-output.md) for the build-settings tip. No measurement.

[S120] Release rehearsal evidence, 2026-12-10 and 2026-12-11, GitHub Actions on `dills122/tadpole` with the owner's Apple secrets and update key; read with `gh run list`, `gh run view` and `gh release view` on 2026-12-11 by worker treepool-323, plus the owner's checks of the rc2 draft relayed by the coordinating orchestrator (session treepool-1) in a brief kept outside Git. Release run 48669283839 (`v0.1.0-alpha.2-rc1`): `verify`, `build`, `sign` and `attest` green, `publish` failed on the tag-name check (fixed by #626). Release run 48680184442 (`v0.1.0-alpha.2-rc2`, `ffe63429`): all five jobs green; the rc2 draft carries `SHA256SUMS`, `Tadpole-0.1.0-alpha.2-rc2.dmg` and `tadpole-0.1.0-alpha.2-rc2.sbom.cdx.json`. Appcast run 48685043872 (`release: published` for rc2): failed with exit code 2 and `appcast-ci: nothing was committed. 'v0.1.0-alpha.2-rc2' is a rehearsal tag ... a rehearsal never goes into the live appcast.` Also read: the `release` environment's secret names (names only), `git ls-remote origin site` (`5c76d0eb`), the live `https://tadpole.shrimpworks.dev/` (HTTP 200) and its placeholder `appcast.xml`, and `git rev-list --count origin/main` (464 on `ffe63429`). The owner's statements that rc2 was signed with a Developer ID, notarized, stapled, Gatekeeper `Notarized Developer ID`, that attestation verified for the DMG, `SHA256SUMS` and the SBOM, that the Sparkle EdDSA signature verified against the committed public key, and that the owner's live install is now rc2 (build 464) are [owner statement]s, not re-run here. Used by [release.md](release.md), [release/alpha2-checklist.md](release/alpha2-checklist.md) and the [brief](brief.md#2026-12-11-release-route-rehearsed-with-rc1-and-rc2-rc2-installed-so-alpha2-is-the-first-real-update-test-s120). No public URL beyond the runs above.

[S121] Install and Relaunch hang, worker treepool-332, 2026-12-10, after the owner's first real in-app update (rc2 build 464 to alpha.2 build 466) needed a force quit. Read: Sparkle 2.10.1 source from the SwiftPM cache (`InstallerProgressAppController.m` `-sendTerminationSignal` sends a quit Apple Event with `-[NSRunningApplication terminate]` to running copies matched by bundle identifier and path; `SPUInstallerDriver.m` asks `shouldPostponeRelaunchForUpdate` once; `SPUUIBasedUpdateDriver.m` passes `retryTerminatingApplication`; `SPUStandardUserDriver.m` closes its status window when the app is not terminated). Measured on a scratch, ad hoc signed copy of the app with another bundle identifier, a relocated home (`CFFIXED_USER_HOME`), a socket path that does not exist, its own EdDSA key and a signed appcast served from 127.0.0.1, answers given by a scratch-only hook instead of clicks, every decision logged to a file: with no window, and with the main window open but no sheet, Sparkle's quit reached `applicationShouldTerminate`, was answered `terminateNow` (update `installing`, nothing busy) and the new build relaunched within 0.3 s; with the About sheet open (it is always open after Check now) the quit never reached the delegate, the app stayed up with its main thread idle (`sample`), Sparkle's installer waited, and a SIGKILL let the installer replace the bundle and start the new build, which is the owner's report. With the About sheet open, `NSApplication.terminate(nil)` (the popover's Quit) returned without asking the delegate as well. A plain AppKit program (no SwiftUI) showed the same: `terminate` with a sheet attached does not ask the delegate, without one it does. A windowless program confirmed that a quit Apple Event handler installed in `applicationWillFinishLaunching` replaces AppKit's, that its -128 reply reaches the sender, and that its `terminate` reaches `applicationShouldTerminate`. The GUI runs were stopped on 2026-12-10 at the coordinator's request because their windows showed on the owner's screen; nothing after that put a window on the screen. Not seen: the fixed app updating on a real Mac, the alert's position, and what `osascript` reports for the new handler (sending to another process needs an Automation permission prompt).

[S122] Swift text-skill import, 2026-12-11, worker treepool-363. Owner authorization: the IMPORT-SWIFT-SKILLS task supplied directly to this worker (kept outside Git); text only, subordinate to existing standards. Evidence read: [issue #694](https://github.com/dills122/tadpole/issues/694), the spike report kept in the orchestrator's artifacts, PR #620's merged commit `3c58bae60757109d47234c9e1051437783f6b070`, and exact upstream GitHub API trees/raw text for [Paul Hudson's SwiftUI Pro at f2920b63995263f57b3e198674e89a602efba6d2](https://github.com/twostraws/SwiftUI-Agent-Skill/tree/f2920b63995263f57b3e198674e89a602efba6d2) and [Antoine van der Lee's Swift Concurrency at 3b1580d8398e0b5408b3bf0bada0e941a1cfc642](https://github.com/AvdLee/Swift-Concurrency-Agent-Skill/tree/3b1580d8398e0b5408b3bf0bada0e941a1cfc642). Every imported source file was read end to end as untrusted data; nothing downloaded was run. Exact source/imported SHA-256, MIT notices, exclusions and adaptations: [SwiftUI provenance](../.agents/skills/swiftui-pro/PROVENANCE.md), [concurrency provenance](../.agents/skills/swift-concurrency/PROVENANCE.md). Manifest platform/mode claims are [inferred] from the unchanged Package.swift, not a toolchain run. This is import evidence, not a UI or concurrency behavior measurement.

[S123] Owner, explicit implementation instruction, 2026-12-11, assigned to worker treepool-367: approve #662's **Stop waiting** action after five minutes, confirm in plain words, release the app-side wait and setup's quit hold, preserve recorded steps, leave a helper alone when interruption safety is unknown, and prevent a second setup while the first is active. No public URL for the owner's instruction; the earlier problem and undecided alternatives are in [#662](https://github.com/dills122/tadpole/issues/662). Recorded in [the brief](brief.md#2026-12-11-owner-decision-setup-stop-waiting-after-five-minutes-s123). The owner's real-screen hold and two exact-head independent reviews apply.

[S124] Owner, explicit answers to the nine open questions of the Swift architecture health report (round 2), 2026-12-12, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no public URL. The report (Opus 5.5 synthesis of 18 independent reviews by three models over six areas, with the synthesizer's 15 spot checks; kept outside Git in the orchestrator's artifacts) and the tracking issue [#730](https://github.com/dills122/tadpole/issues/730) are the evidence behind the questions, and its measurements carry its own labels. Answers: Q1 yes, Q2 held, Q3 yes, Q4 yes, Q5 5,000 worktrees per repository, Q6 keep Space scans running while the window is hidden and stop them on discard, Q7 yes, Q8 left out of CI for now, Q9 held. Recorded in [the brief](brief.md#2026-12-12-owner-decisions-swift-architecture-round-2-nine-answers-s124). Used by the [Swift guide](standards/swift-macos-guide.md) and [architecture 10](architecture/10-app.md). The warning counts in the guide's section 20 are measured by work package WP6 on 2026-12-12 with Apple Swift 6.3.3 (a clean build: 9 warning sites in `app/Sources`, 5 after the `UILongList` fix).

[S125] Worker treepool-417 (WP1), 2026-12-12: evidence for ADR-1 (owner decision Q1, [S124](sources.md)). [measured] the report's probe re-run by this worker on `app/Sources/Client/Models.swift` of main at `7c60c2b1` over a Unix socket to the in-process test daemon on 2026-12-12 (`WireCompatibilityTests`): an unknown attention kind, an unknown registry state, an unknown delegation reason and a missing `delegations` field each ended in `daemonDown(.handshakeFailed)` and the reconnect loop, and a resync or attention notification with an unknown value was dropped without a trace. The report and its 18 raw reviews are kept outside Git. No public URL for the owner's answers.

[S126] Rust build settings for worker worktrees, 2026-12-11 and 2026-12-12; owner decision of 2026-12-12 relayed by the coordinating orchestrator (session treepool-1) in a task kept outside Git, no public URL. Evidence, all worker reports kept outside Git: (1) the Rust tooling spike, worker treepool-375, 2026-12-11, sections 2.4 (cargo-nextest: 187 s and 189 s against 227 s on the 1923-test fast tier), 2.6 and 2.7 (sccache, cargo-expand) and the sccache and build-output addendum A1 to A9 (target size by setting: 1741 MiB default, 527 MiB with incremental off and debug 0; edit loop 6.2 s to 12.5 s on a core edit and 1.3 s to 3.8 s on a leaf edit; sccache security: default `127.0.0.1:4226` with no authentication, `SCCACHE_SERVER_UDS`, no signature on cache entries; CI cache size) at commit `122b2008`; (2) the step-3 measurements, worker treepool-440, 2026-12-12, on `7d8f792b` (rustc 1.97.1, macOS 26.6.2, 10 cores, load average 12 to 37, one run each): three checkouts 5237 MiB, 100 s, 457 s against 1577 MiB, 55 s, 243 s with sccache and `SCCACHE_BASEDIRS` (95.7% hits, 78.7% without), release `target/` 142 MiB (strip saves 7 MiB), `ld64.lld` and `rust-lld` 20 to 80% slower to link than Apple `ld`, and seven worker `target/` folders at 21.2 GiB. [read] sccache's own docs/Rust.md on incremental crates and `SCCACHE_BASEDIRS`, as quoted in the spike. The environment values and the sccache 0.21.0 install (`brew install sccache`) are the orchestrator's project configuration as stated in the task; the project configuration itself is not in Git and was not read by this worker. Cited by [rust-build-output.md](rust-build-output.md#measured-settings-for-worker-worktrees) and the [brief](brief.md#2026-12-12-owner-decision-rust-build-settings-for-worker-sessions-s126).

[S127] Worker build limit and script, owner approval 2026-12-13, relayed in the task for worker treepool-459 (task and reports kept outside Git). [#227](https://github.com/dills122/tadpole/issues/227) recorded load 97–143 with six workers building on 2026-12-08. [measured] Separate comparison by treepool-448 at `3dcab549` on the same 10-core M1 Max, pinned Rust 1.97.1, warm sccache, two `-j2` test builds. Serial took 47.19 s wall and 122.04 s CPU with one-minute load 10.29. Concurrent took 28.84 s wall and 128.46 s CPU with load 10.54 (39% less wall time, 5.3% more CPU time). Cache hits 180/188, thermal state nominal. [reported] On 2026-12-13 a two-slot lock limited three workers to two heavy runs at a time, with no further fan incidents reported. See the [decision](brief.md#2026-12-13-owner-decision-worker-build-limit-s127) and [worker guidance](rust-build-output.md#worker-build-limit).

[S128] Owner, 2026-12-13, answers to the eight questions in the local multi-shell design report, relayed by the coordinating orchestrator in the step-one brief kept outside Git. The owner accepted Q1–4, Q6 and Q8 and changed Q5 (explicit bulk apply) and Q7 (separate shell diagnostics). See the [decision record](brief.md#2026-12-13-owner-decisions-on-multi-shell-setup-s128) and [#767](https://github.com/dills122/tadpole/issues/767). [#766](https://github.com/dills122/tadpole/issues/766) supplies the earlier mixed-process measurements. The creating shell’s flags and historical PATH are unknown.

[S129] Owner, explicit instruction, 2026-12-14, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git: make GitHub private vulnerability reporting the only security reporting route in SECURITY.md; publish no email address; remove the owner contact placeholder and its OWNER comment; state that the form is enabled and link https://github.com/dills122/tadpole/security/advisories/new. Recorded in [brief.md](brief.md#2026-12-14-owner-decision-securitymd-reporting-route-s129). No public URL.

[S130] Owner, explicit approval, 2026-12-14, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; no public URL: apply the read-only backlog grooming report of 2026-12-14 in full and accept all 17 of its decisions with the recommended answers. The report (worker session treepool-514, `backlog-groom-2026-12-14.md`, kept outside Git) classified all 95 open issues on `origin/main` at `b8341959`. [measured] in that report with read-only `gh api` calls on 2026-12-14: private vulnerability reporting `enabled: true`; secret scanning, push protection and Dependabot security updates `enabled`; one repository ruleset (`main`) and no `v*` tag ruleset; releases `v0.1.0-alpha.1` to `alpha.3` published. Recorded in [the brief](brief.md#2026-12-14-owner-decisions-backlog-grooming-17-answers-s130) and used by [AGENTS.md](../AGENTS.md) (branch wording, decision 15).

[S131] Owner approval, 2026-12-14, relayed in the task brief kept outside Git. [worker-reported] The [OC-67 child environment probes](https://github.com/dills122/tadpole/issues/848#issuecomment-7718477494) for [PR #862](https://github.com/dills122/tadpole/pull/862) found indexed config entries without their count in inherited mode and caller config variables in scrubbed mode with repository selection enabled. The indexed entries alone had no effect in the Git 2.50.1 probe. See [the decision](brief.md#2026-12-14-owner-decision-on-the-git-child-environment-s131).

[S132] Owner decisions, 2026-12-15, relayed by the coordinating orchestrator (session treepool-1) in a task brief kept outside Git; no public URL: the owner chose the recommended answer to each of the five questions of the Launchers and Settings design review (worker session treepool-554, `launchers-settings-mockups.html`, kept outside Git), namely variant A for Launchers, variant B for Settings, the inline-disclosure rule, Undo… in the row's Details, and the short-line wording with the long text one click away. The review's renders of main `183ad1c6` were drawn offscreen from fixture data. [measured] in that review: the Launchers page was 959 pt tall in a 1100 pt window (889 pt pane) and Settings 1101 pt. Recorded in [the brief](brief.md#2026-12-15-owner-decisions-a-lighter-launchers-page-and-settings-page-s132).

[S133] Owner approval of “narrow allowlist + log”, 2026-12-15, relayed in the task brief kept outside Git. [#874](https://github.com/dills122/tadpole/issues/874) and the private Codex Desktop diagnosis of the same date report ten indexed pairs in a shell snapshot. The original three adds had no surviving explain lines. Their exact cause is unknown. See the [decision](brief.md#2026-12-15-owner-decision-on-indexed-git-config-in-the-shim-s133).

[S134] Owner decision, 2026-12-15, relayed by the coordinating orchestrator (session treepool-1) in a task brief kept outside Git; no public URL: implement option B of the read-only #871 design options (worker session treepool-558, `871-design-options.md`, kept outside Git), with option C as the fallback for a kept 0.1.0-alpha.1, and the owner removes their hand-added zsh line before rc2. [measured] by that worker on 2026-12-15 with copies of the installed binaries in a disposable HOME: 0.1.0-alpha.3 and alpha.2 refuse `uninstall --dry-run` and `launchers undo all --dry-run` for a record with the carrier entry and leave it unchanged; 0.1.0-alpha.1 ignores the entry and would uninstall using only `path_line`. Recorded in [the brief](brief.md#2026-12-15-owner-decision-shell-lines-after-an-alpha3-upgrade-871-s134). S132 belongs to #872; S134 leaves S133 for open PR #877, which also claimed S132.

[S135] Owner authorization, 2026-12-16, relayed by the coordinating orchestrator in a message kept outside Git. [worker-reported] Three rc2 declines had the same reason. The desktop app builds two groups of five indexed settings, including two HTTP names outside the rc2 allowlist ([#890](https://github.com/dills122/tadpole/issues/890)). The old records do not establish the exact environment of any one add. See the [decision](brief.md#2026-12-16-owner-decision-on-launcher-settings-and-declined-adds-s135).

[S136] Owner scope relayed by the coordinating orchestrator on 2026-12-16 in a message kept outside Git. [worker-reported] Static inspection of Desktop 26.1212.32238 confirmed the [earlier launcher observation](launcher-check.md). In the bundled worker the normal detached add calls the Git helper that prefixes `-c core.hooksPath=/dev/null` on macOS. [measured] The disposable [shim replay](../crates/git-shim/tests/clone_create.rs) with executable hooks and the [parity case](../crates/conformance/traces/parity/disabled.toml) compare this path with plain Git. A live GUI add with the fix remains unverified. See the [decision](brief.md#2026-12-16-owner-decision-on-explicitly-disabled-git-hooks-s136).

[S137] Owner decisions, 2026-12-17, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git; listed on [#909](https://github.com/dills122/tadpole/issues/909). The owner approved every recommendation of the read-only update-finish design (worker session treepool-578, `update-finish-design.md`, questions Q1 to Q10) and the update-footer design (worker session treepool-554, `update-footer-design.md`, F1 to F7), both kept outside Git. The trigger was the owner's report of 2026-12-16 after the rc3 to alpha.4 update. See the [decision](brief.md#2026-12-17-owner-decisions-zero-touch-update-finish-and-the-update-footer-909-s137).

[S138] Owner decision, 2026-12-17, in the approved refactor plan kept outside Git. The [research archive](archived/research-2026-12-17.md) covers the closed spikes, E0 and historical documents under [#450](https://github.com/dills122/tadpole/issues/450). See the [decision](brief.md#2026-12-17-research-archive-s138).

[S139] Owner decision, 2026-12-17, in the approved refactor plan kept outside Git (item C3: retire the adoption report by archive tag and keep the registry pending-adoption table). The daemon refactor-prep audit (worker session treepool-582, kept outside Git) lists the code as item D1. See the [decision](brief.md#2026-12-17-adoption-report-retired-s139).

[S140] Owner decisions, 2026-12-23, relayed by the coordinating orchestrator (session treepool-1) in messages kept outside Git, on the two read-only designs of worker session treepool-625, also kept outside Git. [measured] An 11-minute passive sample of the installed service on 2026-12-23 saw two bursts of worktree looks about 5 min 40 s apart, 18.5 CPU-seconds in 660 s, over 3 repositories and about 27 worktrees; that the five-minute timer refresh started them is inferred from the code and timing, not traced. The service details in the decision are the daemon worker's (session treepool-626) and are read from [removal.rs](../crates/daemon/src/server/removal.rs) on its unmerged branch, not measured. See the [decision](brief.md#2026-12-23-owner-decisions-visible-only-refresh-and-command-line-freshness-s140).

[S141] Owner decision, 2026-12-24, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git. [measured, simulated client, disposable fixtures] The figures are from the three rounds reported in the description of [#961](https://github.com/dills122/tadpole/pull/961); round 1 and the method are in [CPU-S140](gates/evidence/cpu-s140.md). No installed build was measured. See the [decision](brief.md#2026-12-24-owner-decision-accept-the-s140-foreground-cost-for-alpha6-s141).

[S142] Owner decision, 2026-12-24, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git. [inferred, from the code] The need: repository and worktree ids are hashes of the Git common directory path and of the admin id (`derive_repo_id` and `derive_worktree_id` in `crates/daemon/src/registry/mod.rs`), so a checkout made again at the same path gets the same ids, and `api/schema.json` has no field that tells the two apart. See the [decision](brief.md#2026-12-24-owner-decision-a-limited-disk-read-to-keep-space-scans-s142).

[S144] Owner decisions A, B and C, 2026-12-25, relayed by the coordinating orchestrator (session treepool-1) in a message kept outside Git, and recorded on [#992](https://github.com/dills122/tadpole/issues/992#issuecomment-8070813155). See the [decisions](brief.md#2026-12-25-owner-decisions-expiring-display-checks-removal-while-uncertain-checkout-reproduction-s144).

[S145] Owner decisions, 2026-12-25, relayed by the coordinating orchestrator (session treepool-1) in messages kept outside Git, and recorded on [#992](https://github.com/dills122/tadpole/issues/992#issuecomment-8076288513) and [#1001](https://github.com/dills122/tadpole/issues/1001#issuecomment-8076278446). The #1001 comment holds the deferred work, the local symptoms that would reopen it and the six-arm figures [measured, synthetic]. See the [decisions](brief.md#2026-12-25-owner-decisions-performance-work-paused-quality-before-more-interface-s145).

[S146] Owner decision, 2026-12-25, relayed by the coordinating orchestrator (session treepool-673) in messages kept outside Git: build the fix proposed on [#1044](https://github.com/dills122/tadpole/issues/1044), keeping the overlap case as it is.

[S147] Owner decisions, 2026-12-30, relayed by the coordinating session in a message kept outside Git, on a list of possible cuts that is also kept outside Git. The reasons given: the interface code is rough for the most part, and a rollback to such old alphas is not worth keeping. A second message the same day, also kept outside Git, made the rollback decision precise. See the [decisions](brief.md#2026-12-30-owner-decisions-a-smaller-app-and-repository-s147).

[S148] Owner decision, 2026-12-30, given to the coordinating session in messages kept outside Git: break up the largest files, look into good standards first, work on a few at a time, then reuse more code. A later message the same day set the end of this round. See the [decision](brief.md#2026-12-30-owner-decision-break-up-the-largest-files-s148).

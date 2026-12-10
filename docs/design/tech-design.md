> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

> **Superseded in part by the as-built architecture (2026-12-08).** This is the pre-build sketch (revision 3, 2026-12-06). It uses the names and the item status of that day, several of which are stale: crate and program names, "unmerged" and "not wired" statements, PROPOSED items that were later decided or built. For anything that exists on `main`, read [docs/architecture/](../architecture/README.md); the code wins over this file. Mapping, with the original text below kept unchanged:
>
> - *The parts and what each one does*, *Which processes exist*: superseded by [01](../architecture/01-system-overview.md), [02](../architecture/02-shim.md), [05](../architecture/05-daemon.md), [09](../architecture/09-cli-and-service.md) and [10](../architecture/10-app.md).
> - *Storage plan*, *Process flows 1 (creating)*: superseded by [04](../architecture/04-clone-engine-and-journal.md) and [12](../architecture/12-install-migration-and-state-layout.md). The in-place and hidden publication discussion is settled there (hidden publication is built, not adopted).
> - *Process flows 2 (re-share)* and *Re-share status*: the engine is built and dormant, see [04](../architecture/04-clone-engine-and-journal.md); "unmerged" and "failing" statements are superseded.
> - *Process flows 3 and 4 (coverage, keeping the picture true)*: superseded by [07](../architecture/07-reconcile-coverage-and-looks.md).
> - *Process flows 5 (cleanup and removal)*: superseded by [08](../architecture/08-space-cleanup-removal.md).
> - *Scaling*, *Gate 1 pass lines*, *Decided 2026-12-06*, *VFS status*, *Appendix: Review log*: records and models, not descriptions of the build; they are not superseded as records, but their "where the build stands" lines are (see [15](../architecture/15-decisions-and-patterns.md) and the [brief](../brief.md) for later decisions).
> - *Where the build stands*: superseded by the architecture pieces' own "Not built yet" sections.


# Treepool tech design sketch

2026-12-06 · revision 3, updated 2026-12-06 after the owner's decisions. Written from the code merged on main at `abaab30` (updated against `ebb65d0`, which includes PR 39), two branches that were unmerged at the time named where used, the MVP design spec, the Gate 0 record and the measurements so far. Revised after four independent reviews (see the [Review log](#reviewlog)). A sketch for the owner, not a decision record. Every number carries a label: [measured] a committed or PR-recorded run; [reviewer-measured] a reviewer's own run, not an acceptance trial; [modeled] arithmetic on stated inputs; [inferred] reasoned from code or general knowledge; [unverified] nobody has checked it; [worker-reported] a number a worker reported in a PR or message, not independently re-run; [PROPOSED] a suggestion for the owner, not a decision.

> **Repo copy, 2026-12-06.** This is the revision-3 design committed to the repository. Sections that changed after the owner's decisions of 2026-12-06 [S87] carry an **Update 2026-12-06** note. Earlier wording that no longer holds is kept and marked *superseded*, not deleted. The four reviewer reports were artifacts outside Git; their key findings are in the [Review log](#reviewlog). Owner decisions are in [Decided 2026-12-06](#decisions) and in [brief.md](../brief.md). The work plan is [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) and the rules for the swarm are in the [swarm charter](../swarm-charter.md).

> **Update 2026-12-06, later (main at `37c270e`).** Since revision 3 was written these items merged and their evidence is in `docs/gates/evidence/`: E0 and its E26 follow-up, E13, E20, E21, E22, E23, E24, E26 and 1.8r, and the V.1 passthrough server, results write-up and diagnosis (PRs 42, 43, 46). The rows and sections below carry an **Update 2026-12-06 (later)** note where the result changes what was written; the earlier text stays. One-line results: **E20** early-writer overwrite closed, plain Git has the same exposure [measured, 3 of 3], the hidden-path prototype met the interruption half (14 of 14 kill points) but missed the latency half, so it is **not adopted** and S3 is relabelled; **E13** worktree prune and `gc` behaviour measured, lock recommended (PROPOSED); **E23** no `CLONE_NOXATTR` exists on macOS 26.6.2, mismatching files are left for Git; **E26** a relative `core.hooksPath` resolves from the invoking worktree; **E24** a one-pass extent inventory replaces the pairwise probe pattern; **1.8r** the clone arm is about 5 to 6 times plain Git in the 10-wide burst. Track V: see [VFS status](#vfs-status).

## Contents

- At a glance
- The parts and what each one does
- Which processes exist
- Storage plan
- Process flows
- Scaling to N worktrees per repo
- Gate 1: pass lines (fixed by the owner 2026-12-06)
- What still needs more information or experiments
- Decided 2026-12-06 (owner decisions)
- VFS status (Track V)
- Where the build stands
- Appendix: Review log

> Status in six lines (details in the sections named).
>
> - **Creation-time sharing** is built and matches plain Git in 14 of 15 parity cases ([measured] PR 38). Two creation-safety exposures are open: an early writer can be overwritten, and the journal and shim are not crash-safe ([Flows](#flows), D9).
> - **Re-share is merged but dormant.** PR 39 (1.10) is on main. It ships OFF by default; the strict idle policy stays the default, Unknown never means Yes, and on a stock Mac it returns `Skipped(IdleUnknown)`, so nothing is shared. Adoption of existing worktrees depends on re-share and is unavailable until E4 and E5 resolve (decision 1). *Superseded:* the earlier line that re-share was unmerged and failing on the WIP commit; that evidence is kept in [Re-share status](#race).
> - **Creation speed is unresolved.** One unreviewed run says 6× slower than Git; the committed spike data says 0.43 to 0.86× for direct clone. E1 reconciles them ([Cost by dimension](#scale)).
> - **The scaling model was corrected** to compare whole families and use actual private allocation D, not a fixed E ([Scaling](#scale)). It is modeled from assumed inputs.
> - **Gate 1 numbers are fixed** (owner, 2026-12-06): creation-only, re-share off, S2's idle-disk return reported separately ([Gate 1](#gate1)). *Superseded:* "no numeric pass lines yet".
> - **Owner decisions were made on 2026-12-06** for D1, D3 to D10 and the Gate 1 numbers; D2 (in-process shim), the V.1 editor-scan floor (250 ms) and the noise floor (64 MiB) were decided later the same day, decided 2026-12-06 [S88], and the owner confirmed the census list may be cloned into disposable temp directories, decided 2026-12-06 [S88]. The final census list is still not recorded here. ([Decided 2026-12-06](#decisions)). The reviewers' positions are kept as the record.

## At a glance

> **Treepool does not keep its own copy of your code.** Every worktree stays a normal folder of normal files that plain Git manages. What Treepool adds is that, when a worktree is created, each file is an **APFS clone** of the same file in a sibling worktree: a separate file that physically shares disk blocks until someone changes it. Disk growth then follows what is actually different, not how many worktrees exist.

- **Git stays the source of truth** for branches, index, staging, commits, merges and which worktrees exist. Treepool never writes the index and never replaces Git.
- **Plain Git is the test oracle.** Every behavior is compared with what Git alone would produce, step by step.
- **Delegate on any doubt.** If a request is unusual or the repo has something we cannot reproduce exactly, plain Git does the whole job and we report that sharing was missed.
- **Never delete automatically**, never force-remove in bulk, and never read a missing path or offline volume as deletion.
- **Everything is rebuildable or recoverable.** If the service dies, worktrees are still ordinary files. Leaving Treepool moves no bytes.

Scope for the MVP: macOS on APFS, one volume per repo and its worktrees. The virtual-filesystem backend (Track V) is a parallel experiment that could replace clones if it clears a promotion gate; everything below sits behind one `StorageBackend` interface so that swap stays possible.

## The parts and what each one does

**Figure `d1`: Treepool components and how they connect** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>Agents and launchers</b><br/>Orchestrator (Codex, Claude Code),<br/>Claude CLI, Codex desktop,<br/>a developer terminal"]
  n2["<b>git-shim (binary named git)</b><br/>parses worktree add, passes all<br/>else to real Git unchanged<br/>creates through the clone backend (1.6b, SHIM-1; 2026-12-08)<br/>fails open if its pin is lost (SHIM-3)<br/>[BUILT]"]
  n3["<b>Real Git (pinned path)</b><br/>owns registration, refs, index,<br/>objects, merges, hooks"]
  n10["<b>APFS volume (a repo and all its worktrees share one)</b><br/>clonefile, F_LOG2PHYS_EXT (measure), renamex_np RENAME_SWAP"]
  n16["<b>Conformance harness</b><br/>fixtures, plain-Git oracle, scenario runner,<br/>physical-extent measure, parity traces<br/>[BUILT]"]
  n17["<b>treepool CLI</b><br/>enroll, status, inventory, doctor<br/>stub today; same RPC client as the app<br/>[PLANNED]"]
  n18["<b>SwiftUI menu bar app</b><br/>repos and worktrees views built<br/>space, cleanup, removal screens planned<br/>thin: no business rules<br/>[BUILT (PARTIAL)]"]
  subgraph g1["core crate (Rust library): storage and Git logic"]
    n4["<b>CloneBackend</b><br/>create, inspect, release<br/>reshare (1.10) merged, off by default, retired 2026-12-09<br/>recover (1.11) merged (#58)<br/>[BUILT (PARTIAL)]"]
    n5["<b>Eligibility engine</b><br/>clone it, or hand it to plain Git?<br/>every doubt becomes a typed Delegate<br/>[BUILT]"]
    n6["<b>Verified clone primitive</b><br/>fd-relative, no-follow, hash vs blob<br/>[BUILT]"]
    n7["<b>Volume probe</b><br/>APFS? does clonefile work? same volume?<br/>[BUILT]"]
    n8["<b>Git inspector</b><br/>typed wrappers over git subprocesses<br/>[BUILT]"]
    n9["<b>Idle detector</b><br/>libproc: who holds files here?<br/>[BUILT]"]
  end
  subgraph g2["daemon (Rust, one per user)"]
    n11["<b>JSON-RPC server (Unix socket)</b><br/>3 of 15 methods real, rest not_implemented<br/>[BUILT]"]
    n12["<b>Registry (SQLite, WAL)</b><br/>repos, worktrees, journal, settings<br/>[BUILT]"]
    n13["<b>Enrollment, pause, resume</b><br/>one enrollment per repo, moves flagged<br/>[BUILT]"]
    n14["<b>Reconcile, adoption, recovery</b><br/>items 2.4, 2.7, 2.8<br/>[PLANNED]"]
    n15["<b>Space, cleanup groups, removal</b><br/>[PLANNED]"]
  end
  n1 -->|"worktree add"| n2
  n2 -->|"passthrough"| n3
  n2 -->|"create in-process"| g1
  g1 -->|"register, fill, refresh via Git"| n3
  n2 -.->|"notify"| g2
  g2 -.->|"trait"| g1
  g1 -->|"clone, swap, measure"| n10
  n18 -->|"JSON-RPC + pushed events"| g2
  n17 --> n15
  class n2,n4,n5,n6,n7,n8,n9,n11,n12,n13,n16 built
  class n18 wip
  class n14,n15,n17 plan
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

Other text drawn in the figure:

- CLI and app use the same RPC

*Caption:* Components. Solid arrows are calls, dashed arrows are looser (traits, best-effort notices). Colors: green built, amber partial, grey dashed planned.

> **Note 2026-12-08 (docs triage, main at `607f9db`; fixes [#188](https://github.com/dills122/tadpole/issues/188)).** Two node labels in the diagram above were updated, because the earlier text was overtaken by merged work: the shim now creates worktrees through the clone backend (1.6b [#73](https://github.com/dills122/tadpole/pull/73), SHIM-1 [#100](https://github.com/dills122/tadpole/pull/100); the earlier label said "dispatch seam exists, not wired yet"), and recovery of creations (1.11 [#58](https://github.com/dills122/tadpole/pull/58)) is merged (the earlier label said "recover (1.11) still open"). The table rows below and the nodes for the CLI, the app and the daemon keep their 2026-12-06 text and are **not** all current: the CLI is no longer a stub, the app has more than two views, recovery, reconcile, space, cleanup and removal are in the daemon (see [Where the build stands](#where-the-build-stands) and the [README](../../README.md)). The current shim behaviour is in [alpha.md](../alpha.md).

| Area | What it covers | State | Where |
| --- | --- | --- | --- |
| **git-shim** | A binary named `git` placed early on an agent launcher's PATH. Recognizes only `worktree add` in two shapes (detached at a commit, new branch at a commit). Everything else is exec'd to the real Git with argv, cwd, stdio and env untouched. Recursion guard. Today its dispatch seam defaults to passthrough, so it changes nothing yet. | [built, unwired] | `crates/git-shim` (1.6) |
| **Eligibility engine** | A pure function: given the request and facts about the repo, either `Eligible{clone set}` or `Delegate{typed reason}`. Refuses sparse or partial repos, submodules, any filter or CRLF output, enabled `post-checkout` hooks, and flags it cannot reproduce. | [built] | `core/clone/eligibility.rs` (1.4) |
| **Volume probe** | Is this APFS, does `clonefile` actually work here, are two paths on the same volume. Unreadable or unmounted gives Unknown or Offline, never a verdict that something is gone. | [built] | `core/clone/probe.rs` (1.1) |
| **Verified clone primitive** | Clones one file with descriptor-relative, no-follow calls into private staging, then checks size, mode and the Git blob hash of the clone. Handles case-only and Unicode-normalization collisions. | [built] | `core/clone/primitive.rs` (1.2) |
| **Git inspector** | Typed wrappers over git subprocesses (worktree list, rev-parse, check-attr, config, status, ancestry, read-tree) with a pinned Git path and a scrubbed environment. | [built] | `core/git/` (1.3) |
| **CloneBackend** | Implements the storage trait: `create_view` (flow below), `inspect` (shared vs private bytes), `release`, `reshare_candidates`, `estimate_reclaim`. Per-repo lock, journal, recoverable failure state. | [create built; reshare merged, dormant; recover open] | `core/clone/backend.rs` (1.5) |
| **Idle detector** | Says Yes, No(reason) or Unknown for a worktree using libproc: no process cwd or open file inside, nothing changed during the settle period. Unknown is never read as Yes. | [built] | `core/clone/idle.rs` (1.9) |
| **Re-share (reversible swap)** | Re-establishes sharing for files Git or a build rewrote, only in idle worktrees, with a swap that can be undone. **Merged 2026-12-06 (PR 39) as dormant code; off by default. Retired 2026-12-09: the code was removed and is kept at the annotated tag `archive/reshare-lane-2026-12-09` ([archived](../archived/core-retirements-2026-12-09.md)); the rest of this row is the history.** The strict idle policy is the default and on a stock Mac returns `Skipped(IdleUnknown)`, so it shares nothing until the owner enables it. Safety is not established for processes libproc cannot describe. *Superseded wording:* "Not ready. Code sits on two unmerged branches." The reviewer experiments on the WIP commit are kept in [Re-share status](#race). | [merged, dormant] | `core/clone/reshare.rs` (1.10, PR 39) |
| **Registry + journal store** | One SQLite file (WAL): repositories, worktrees (coverage, presence, HEAD), pending adoptions, journal, settings with per-repo overrides, counters. Git is authoritative; deleting the file and rebuilding restores Git's facts, with repos Paused and coverage Unknown. | [built] | `daemon/registry` (2.1) |
| **Daemon RPC server** | JSON-RPC 2.0 on a user-owned Unix socket, `treepool/0`, version carried per request. 3 of 15 methods are real; the others answer a typed `not_implemented`. Pushes change events. | [partial] | `daemon/server` (2.2) |
| **Enrollment** | Turn a repository on once; a linked checkout resolves to its repository so it is enrolled only once; a moved repo is flagged, not duplicated. Pause stops new enrollment and adoption only; resume reconciles. | [built, RPC wiring open] | `daemon/enroll` (2.3) |
| **Reconcile, adoption, recovery** | Keep the registry equal to Git plus disk; bring existing worktrees under management when safe; replay the journal after a crash. | [planned] | 2.4, 2.7, 2.8 |
| **Space, cleanup, removal** | Honest space numbers, merge-status and inactivity classification, reviewed removal and a separate force path. | [planned] | 4.x, 5.x |
| **Menu bar app** | SwiftUI shell, daemon client with reconnect, repositories view, worktrees view. Talks only to the daemon, holds no rules of its own. | [partial] | `app/` (3.x) |
| **Conformance harness** | Deterministic fixtures (small files, large assets, build-heavy, multi-revision, transforming attributes, submodule); an oracle that snapshots bytes, modes, index, diffs, status and physical allocation; a scenario runner; an independent physical-sharing measure on isolated APFS images. | [built] | `crates/conformance` (0.4 to 0.8, 1.7) |
| **Track V (VFS)** | A user-space filesystem exposed as an NFS loopback mount, as a possible replacement backend. Research and a first measurement are done or in flight; promotion needs a four-part gate. | [experiment, paused] | `vfs/`, docs/gates |

> **Update 2026-12-06 (later):** "experiment, paused" is superseded. The first V.1 run was aborted and invalid, the diagnosis found and fixed its causes, and the owner approved a corrected run [S89]. See [VFS status](#vfs-status). Earlier text stays.

## Which processes exist

| Process | Life | Job |
| --- | --- | --- |
| `git` (shim) | one short-lived process per Git call an agent makes | Decide: not ours, pass through. Ours and eligible: create the worktree itself, in-process, using the core library. Tell the daemon afterwards, best effort. |
| `treepoold` (daemon) | long-lived user agent started at login | Registry, reconcile, adoption and re-share scheduling, space and cleanup, RPC for the app and CLI. Not required for a creation to succeed. |
| Menu bar app | login item | Display and user actions through RPC. Closing the window leaves management running. |
| Real Git | child of the shim, daemon or backend | Everything Git owns, run at a pinned path with a scrubbed environment. |

> **Decided 2026-12-06 [S88] (D2): in-process, with the D9 fixes (E20 to E22) as prerequisites.** Earlier text, kept: this was proposed and undecided after the first decisions of that day. The shim runs the clone creation *in-process* rather than asking the daemon. Reason: if the daemon is stopped, crashed or being upgraded, agents still get working worktrees, and the per-repo `flock` already coordinates the shim and daemon. The cost is that the shim links the core library and the daemon only learns about a creation by notice or by the next reconcile. **Consequence the reviewers added:** an in-process shim also owns what a daemon would otherwise cover, namely signal handling, process-group cleanup and journal durability (D9, E21, E22), and the file journal must be able to drive recovery without the daemon.

## Storage plan

### The mechanism: one file, three worktrees, five moments

APFS clones are copy-on-write below file level. A clone costs metadata only. Writing to a clone allocates new blocks for the touched pages only. On the tested Apple-silicon host the unit was a 16 KiB virtual-memory page, not a 4 KiB volume block: PR 13's description reports a 32-byte edit growing distinct allocation by 16 KiB, and `physical.rs` asserts page-rounded growth in two tests (lines 685 and 708). [measured] on that host only; no raw output is committed (both Claude reviewers saw only the code comment, so they marked it unverified), and other hardware is [unverified]. The diagram follows one file.

**Figure `d4` (text description)**

Five panels, left to right. Each shows files W1, W2, W3 (one file in three worktrees) pointing at physical blocks.

1. **Create** (clone from a peer). Pointers: W1 f → B0; W2 f → B0; W3 f → B0. Blocks: B0 (shared). 1 physical copy. Three files, one set of blocks. **disk: 1x**
2. **W2 edits the file** (copy-on-write). Pointers: W1 f → B0; W2 f → B1; W3 f → B0. Blocks: B0 (shared), B1 (private). 2 copies: B0 + B1. Only the changed pages are new (16 KiB on the tested host). **disk: 1x + edit**
3. **git checkout -- file** (same bytes, new blocks). Pointers: W1 f → B0; W2 f → B2; W3 f → B0. Blocks: B0 (shared), B2 (duplicate). 3 copies: B0, B1 gone, B2 duplicates B0's bytes. Git rewrote the file. **disk: 1x + a duplicate**
4. **Idle re-share** (off by default, see status). Pointers: W1 f → B0; W2 f → B0; W3 f → B0. Blocks: B0 (shared), B2 (freed). Back to 1 copy, if re-share is enabled and its checks pass. Merged but dormant today (PR 39, update 2026-12-06). **disk: 1x**
5. **W2 removed** (git worktree remove). Pointers: W1 f → B0; W2 f removed; W3 f → B0. Blocks: B0 (shared). 1 copy. Only W2's private blocks were freed; B0 stays for W1, W3. **disk: 1x**

*Caption:* Physical blocks behind one file in three worktrees. Stage 3 is the leak: Git rewrote the file with identical bytes, so the filesystem cannot know they are equal. Stage 4, re-share, is the only repair; it is merged but dormant and off by default (see Re-share status, update 2026-12-06).

**No parent and child.** A clone of a clone shares blocks transitively and APFS reference-counts them. Removing the worktree we cloned from never affects the others. So there is no central store to garbage-collect and no ordering between worktrees.

### What lives where

```text
volume /Volumes/Dev  (APFS, one per repo family)
 ├─ repo/                                           primary checkout (a worktree like any other)
 │   └─ .git/                                       Git's common dir: objects, refs, config
 │       ├─ worktrees/<admin>/                      per-worktree Git admin: HEAD, index, managed marker
 │       └─ treepool/                               OUR per-repo state
 │           ├─ lock                                flock, serialises registration only
 │           ├─ journal.log                         op, step, state (Intent, then Done); no fsync today
 │           └─ ops/<op>                            op record: worktree and staging paths during a creation
 ├─ worktrees/wt-a/  wt-b/ ...                      ordinary files; each file a clone of a peer's
 ├─ worktrees/.treepool-stage-<op>/                 private staging, a SIBLING of the new worktree, creation only
 │   └─ .treepool-swap-<op>-<n>  (re-share)         unmerged: kept original, inside a worktree, visible to Git
 └─ ~/Library/Application Support/Treepool/
     └─ registry.sqlite (+ WAL)                     daemon-owned, rebuildable, settings live here
```

| State | Authority | If lost |
| --- | --- | --- |
| Branches, HEAD, index, staging, history, which worktrees exist | Git | n/a. This is the truth. |
| File bytes, physical block sharing | The filesystem (APFS) | n/a. We only observe it. |
| Which repos are enrolled, paused or enabled, coverage, last activity, settings, counters | Registry (SQLite) | Rebuild from Git plus disk: repos come back Paused, coverage Unknown, nothing journaled. Settings need a backup or are re-entered. **The rebuild also needs the set of repository roots supplied from outside**: Git cannot say which unrelated repositories this user enrolled ([Codex A](#reviewlog), citing `registry/facts.rs`); how roots are recovered is unspecified. |
| In-flight creation and re-share steps | Journal and op records | Without them an interrupted operation is still visible (Pending, an unfinished worktree) but cannot be auto-completed. Never deleted blindly. Durability of these files is the open item below. |
| What the UI shows | Nobody. It is derived. | Re-fetched over RPC. |

**Two journals exist today:** a file in each repo's Git dir (written by the backend, 1.5) and a table in SQLite (2.1). Who owns replay, and how they reconcile, is open question U10. **The reviewers' evidence on the file journal** ([Claude A](#reviewlog) and [Codex A](#reviewlog); I confirmed the first point by grep on main): there is no `fsync`, `sync_all` or `F_FULLFSYNC` anywhere in `crates/core/src` or `crates/git-shim/src`, while the SQLite side uses `synchronous=FULL`; one malformed line makes `entries()` reject the whole file, and a partial line from `ENOSPC` would glue onto the next append; op records that fail to parse are silently dropped, so a half-built worktree can stop looking busy; and a process exit between `register Done` and `stage Intent` leaves a registered, empty worktree that inspection calls Pending while `recover()` may call completed. These are [inferred] from code reading, not reproduced. **Update 2026-12-06:** PR 39's last commit (`d73a469`) says the file journal now fsyncs each entry, takes a lock so appenders take turns, repairs a torn tail and rejects damage in the middle, and writes the op record atomically listing every file of a re-share batch [worker-reported]. A grep on `ebb65d0` finds `sync_all` in `crates/core/src/clone/backend.rs` and still no fsync or signal handling in `crates/git-shim/src` [inferred from code reading]. The first point above ("no fsync anywhere") is therefore *superseded* for the file journal; E21 must re-verify it on the creation steps, the half-written-step cases and the shim, and E22 (signals) is untouched. Proposed: make the file journal the authority for shim operations, fsync it and the op record, ignore a torn tail, and let SQLite mirror it by operation id (E21 answers U10 first).

### Where the bytes for a new worktree come from

- Source = any existing worktree of the same repo on the same volume. Ranking: HEAD at the target commit first, then others. Unfinished worktrees (an op record exists) are never chosen.
- Sources are treated as **mutable**. Every cloned file is hashed against the Git blob it must equal. A dirty source file only costs sharing for that file; it can never leak an edit into a new worktree.
- Untracked and ignored files (`node_modules`, `target/`, build output) are **never imported**. They stay private to each worktree. This is the biggest limit on savings; see the scaling section.

### How sharing decays and how it comes back

| What happens in a worktree | Effect on sharing | Our response |
| --- | --- | --- |
| Create (via shim) | Everything shared at birth | Done at creation. **A writer can already exist:** the worktree path is registered and the lock is dropped before the fill, so an editor or a Git command can touch it while we fill. See the exposure under flow 1 and E20. |
| Agent edits a file | That file's changed pages become private. Correct and expected. | None. |
| `git checkout`, `stash`, `rebase`, restore, atomic-rename saves | Git rewrites files with *identical bytes in new blocks*. Sharing silently lost. Git skips files whose stat data is clean, so this applies to files that actually change or are restored ([Claude B](#reviewlog)); the convergent case, many worktrees rebasing onto the same new `main`, is probably the biggest leak and is unmodeled (E16). | Re-share is the only repair; it is merged but dormant and off by default (re-share status below). Until then this decay is simply reported. |
| Build or install writes files | Private generated data. Not shared, by design. | None. Whole-file reuse across builds is a non-goal. |
| Process holds a file open or writes right now | No safe way to swap under a live writer | Leave it. Report bytes still duplicated and how long since they were last safe. Hot re-sharing needs the VFS track. |
| Copy outside the volume: `cp -R`, Time Machine to an external disk, rsync, an IDE copy | Silently de-shares (inferred; not tested, see E14) | Report; no response. |
| Worktree removed | Only its private blocks are freed | Report an estimate. Report a measured reclaim only above the noise floor (next section). |

### How we measure disk honestly

`st_blocks` counts a shared block once per file, so it cannot see sharing. Three layers instead:

1. **Physical extent sets** (`fcntl F_LOG2PHYS_EXT`): the byte ranges a file really occupies. Shared = referenced by two or more files, private = exactly one, distinct = the union. Files whose extents cannot be mapped (compressed, sparse) are reported *Unmeasurable*, never counted as zero.
2. **Free-space delta on an isolated APFS disk image**: the ground truth. [measured] PR 13, on a 256 MiB isolated image: one 32 MiB file, three clones and a 1 MiB edit (four files) gave volume-used equal to distinct bytes (34,603,008 B, overhead 0) in 12 of 12 runs. That is equality **on that fixture only**. The test itself asserts a bound, `used >= distinct` and `overhead <= 64 KiB + 512 B per file`, not equality (`physical.rs`, test `free_space_delta_agrees_with_distinct_bytes_for_clones`). With many files the overhead is nonzero: PR 13 records about 300 to 420 B per file for 2,000 small files, 12,000 files from directory clones and 200 clones of one 8 MiB file (comment in the source: 300 to 430 B), stable to within 20 KiB over 3 runs each, never negative. Not tested at 100,000 files or gigabyte scale, and the image has no snapshots or purgeable space (E7). Earlier wording ("matched exactly in 12 of 12 runs") was too broad, and the two reviewers who disagreed about it were each half right.
3. `st_blocks`: kept only as a labelled upper bound ("allocated, unshared").

The oracle's measurement code is deliberately separate from the production code that will report space in the app, so the product cannot be checked against itself. Production's own accounting is a different code path and has two limits the reviewers found ([Codex B](#reviewlog)): it compares each tracked path with the same relative path in each sibling, so a renamed clone or a copy outside the cohort can keep blocks the estimate assumed would be freed; and an unmappable target is charged to private. Its cost also grows quadratically (E24).

**What the app should show**

- **Three labelled numbers, always:** *apparent size* (what `du` and Finder show), *physical estimate* (cohort-distinct allocation, with a timestamp and a count of unmeasured files) and *volume free*. Never one number that blends them.
- **A noise floor for "freed X".** A live volume moves on its own: PR 36 recorded free-space changes from −54.9 to +34.4 MiB in 0.4-second windows with no Treepool activity (149 windows; 11 beyond ±16 MiB), and the spike's cleanup deltas ran from −15.8 to +12.7 MiB. [measured] So the app claims a measured reclaim only above a floor, and below it shows the estimate and says it cannot be confirmed. The floor of 64 MiB comes from [Claude B](#reviewlog) and was [PROPOSED]; it sits just above the worst 0.4-second window PR 36 recorded (−54.9 MiB). Longer windows, which a removal would need, are unmeasured and likely noisier, so the owner should set the number. **Decided 2026-12-06 [S88]: the owner set 64 MiB; a measured reclaim is claimed only above it.** The caveat about longer windows stands.
- **A near-full warning.** A copy-on-write edit needs new blocks even though `du` says nothing changes, so an in-place write near a full volume can fail with ENOSPC. Admission (below) only covers creation. [inferred] from how copy-on-write works; not tested on a full volume.

### Failure and recovery in one paragraph

Every creation step is journaled Intent then Done. On a failure or cancel after registration, running Git children are killed and the worktree, staging and op record are **kept**; the view reports Pending and the call returns NeedsRecovery (NoSpace on a full disk, detected by a failed `F_PREALLOCATE` because Apple Git reports no errno, [unverified] claim carried over). A retry returns PathExists and never re-runs `add`. A crash of the whole process leaves the same trail. Automated replay is item 1.11 / 2.8. **Two gaps the reviewers found:** the shim has no signal handler, so an agent harness that kills a timed-out command orphans the running `git checkout-index` child with no journal Done (E22); and the journal files are not fsynced and a torn tail blocks replay (E21). Because every file is ordinary, dying costs management, not tracked data, *for the creation path*. That sentence does not hold for re-share, whose failure modes can lose a write (below).

<a id="flows"></a>

## Process flows

### 1. Creating a worktree

**Figure `d2`: Worktree creation flow with delegate and failure exits** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>1  Agent runs: git worktree add ‹path› [-b name] ‹commit›</b>"]
  n2{"<b>Supported form?</b><br/>detached or -b, explicit commit"}
  n3{"<b>Eligible?</b><br/>facts via Git inspector"}
  n4["<b>Plain Git runs unchanged</b><br/>exit code and output are Git's<br/>Delegate reasons are typed:<br/>sparse or partial repo, submodule,<br/>filter or CRLF, post-checkout hook,<br/>--force, -B, --orphan, no clone source"]
  n5["<b>3  Probe volume, pick a source checkout</b><br/>same repo and volume, HEAD at target commit first<br/>no source or no clone support: delegate<br/>[BUILT]"]
  n6["<b>4  Lock the repo, register</b><br/>flock ‹common›/treepool/lock, op record written first<br/>git worktree add --no-checkout; re-check branch<br/>and path (BranchInUse, PathExists). Lock dropped:<br/>the visible path is live while the fill runs<br/>[BUILT]"]
  n7["<b>5  Stage: verified clone of every file</b><br/>fclonefileat into private staging, hash vs blob<br/>a dirty or changed source only costs sharing<br/>[BUILT]"]
  n8["<b>6  Publish into the worktree</b><br/>exclusive hard links; an occupied name is skipped<br/>and left for step 7. Case/Unicode clashes: Git<br/>[EXPOSED]"]
  n9["<b>7  Git fills the rest, refreshes index</b><br/>read-tree HEAD, checkout-index -f (force),<br/>update-index --refresh. We never write the index<br/>[EXPOSED]"]
  n10["<b>8  Finish, then return success</b><br/>managed marker in the git admin dir<br/>delete staging and the op record<br/>[BUILT]"]
  n11["<b>Failure or cancel after step 4</b><br/>kill running git children<br/>KEEP worktree, staging, op record<br/>journal: Intent without Done<br/>return NeedsRecovery<br/>  (NoSpace if the disk is full)<br/>coverage shows Pending<br/>  (OperationInProgress)<br/>a retry gets PathExists:<br/>  never re-run add blindly<br/>nothing is deleted automatically<br/>recovery proper is item 1.11<br/>OPEN: shim has no signal handler,<br/>  a killed shim orphans its git child (E22)<br/>OPEN: no fsync; a torn journal line<br/>  blocks all replay (E21)<br/>[PARTIAL]"]
  n12["<b>Journal (file-backed today)</b><br/>‹common›/treepool/journal.log<br/>one line: op, step, state<br/>steps: register stage publish<br/>fill refresh finish<br/>each step is Intent, then Done<br/>SQLite mirror comes with 2.1/1.11<br/>[PARTIAL]"]
  n13["<b>Exposure: early writer</b><br/>between steps 4 and 7 the path is live.<br/>A file saved at a skipped name is<br/>overwritten by checkout-index -f; a<br/>staged index can be reset by read-tree.<br/>From code reading; plain Git on the<br/>same race: unverified. See E20.<br/>[OPEN]"]
  n1 --> n2
  n2 -->|"yes"| n3
  n3 -->|"yes"| n5
  n2 -->|"no"| n4
  n3 -->|"no"| n4
  n5 --> n4
  n5 --> n6
  n6 --> n7
  n7 --> n8
  n8 --> n9
  n9 --> n10
  n6 -.-> n11
  n7 -.-> n11
  n8 -.-> n11
  n9 -.-> n11
  n8 -.-> n12
  n9 -.-> n13
  class n5,n6,n7,n10 built
  class n8,n9,n11,n12 wip
  class n13 exp
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

*Caption:* Creation. Left: the failure path. Right: delegation to plain Git, the journal and the open exposure. Steps 4 to 8 are built and tested (31 tests in 1.5, parity with plain Git in 1.7); steps 6 and 7 are marked EXPOSED because of the early-writer case below.

**Visibility.** Between registration (step 4) and finish (step 8), Git already lists the worktree and its tree is partly filled. Plain `git worktree add` does the same. Our view reports Pending with no unflagged sightings, but strict S3 ("no half-built worktree visible") fails as written. See E2 and D1.

> **Update 2026-12-06 (later), E20.** Decided by the owner's rule (D1): the hidden path is **not adopted** (it met the interruption half and missed the latency half, see E20 below); S3 is relabelled "no worse than plain Git, flagged Pending until complete" in [use-cases.md](../use-cases.md#s3-relabelled-2026-12-06-e20-decision-rule). The 1.8r runs saw worktrees visible before complete in every observed run (5 of 5 in each setup) and `inspect` flagged every one `Pending` [measured]. The paragraph above stays as written.

**Early-writer exposure** ([Codex A](#reviewlog); I read the code and agree, [inferred] not reproduced). The lock is dropped at step 4, so from then on the path is live. In step 6 an exclusive hard link fails with `AlreadyExists` if something already created that name, and `backend.rs` deliberately treats that as "left for Git to write". Step 7 then runs `read-tree HEAD` and `checkout-index -f` on every unpublished path. `-f` overwrites. So a file an editor saved at that path in that window can be replaced, and an index a Git client staged in that window can be reset by `read-tree`. A Pending badge does not stop a terminal client. Whether plain Git has the same exposure during its own fill is [unverified]: I did not test it, so this is not claimed as a regression against Git. Proposed fix: treat an occupied destination as a preservation failure and publish from an operation-owned directory without replacing anything (E20, D1, D9).

> **Update 2026-12-06 (later), E20 [measured].** Reproduced for plain Git and fixed in our path. In three trials plain Git overwrote an early editor save, reset an early staged index and overwrote a save made during fill, so "[unverified]" above is now answered: **plain Git has the same exposure**, and the regression question does not arise. In our path `checkout-index` now runs without `-f` (so Git creates files with `O_EXCL`), the index is built privately and linked exclusively, and an occupied name stops creation with `NeedsRecovery` and `Pending`, the early writer's bytes untouched. Limits that remain: collision groups (case-only and Unicode aliases) keep the pre-scan-then-`-f` order; `BackendError` is frozen so the caller cannot be told the occupied names; recovery of a preserved or hidden build is item 1.11. Evidence: [e20.md](../gates/evidence/e20.md).

### 2. Re-sharing a file (the reversible swap)

**Figure `d5`: Re-share of one file: steps, checks and the unsolved mmap case** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>1  Candidate file</b><br/>worktree idle and settled<br/>no transform (filter, eol)<br/>regular file, same volume<br/>[MERGED, OFF]"]
  n2["<b>2  Hash and match</b><br/>hash the current bytes<br/>find a base file with the<br/>identical bytes<br/>[MERGED, OFF]"]
  n3["<b>3  Clone to temp, verify</b><br/>temp file in the SAME<br/>directory, clone of the base,<br/>bytes and mode verified<br/>[MERGED, OFF]"]
  n4["<b>4  Swap</b><br/>renamex_np RENAME_SWAP<br/>ORIGINAL kept in &lt;common&gt;/treepool/swap/&lt;op&gt;/,<br/>outside the worktree (PR 39, worker-reported;<br/>earlier: a .treepool-swap-* file Git could see)<br/>[MERGED, OFF]"]
  n5["<b>5  Grace period</b><br/>wait; the first file of a batch<br/>waits through the whole batch<br/>[MERGED, OFF]"]
  n6["<b>6  Holder scan (libproc)</b><br/>open fds keyed by (dev, inode)<br/>unreadable process = holding<br/>swap branch adds writable<br/>mappings (vm-region scan,<br/>PROC_PIDREGIONPATHINFO),<br/>PR 39: works only for<br/>processes libproc can describe<br/>[MERGED, OFF]"]
  n7{"<b>Held, or original</b><br/>changed since the swap?<br/>size, mtime, inode"}
  n8["<b>Undo: swap back</b><br/>writer's data returns to the path<br/>both copies changed: the newer stays,<br/>the other is renamed aside as<br/>‹name›.treepool-conflict-*; report Conflict<br/>(the original is NOT left untouched; on the<br/>WIP commit the ctime compare made this<br/>the outcome for every file)<br/>[MERGED, OFF]"]
  n9["<b>7  Unlink the kept original</b><br/>report Shared{bytes}<br/>space returns to the volume<br/>[MERGED, OFF]"]
  n10["<b>8  Refresh the index</b><br/>git update-index --refresh<br/>after the batch (skip if index.lock)<br/>added in PR 39 (worker-reported); effect on<br/>reset --hard unverified (E19)<br/>[MERGED, UNVERIFIED]"]
  n11["<b>UNSOLVED: closed-fd shared mmap</b><br/>a writable MAP_SHARED mapping outlives its fd:<br/>dirty pages do not move size, mtime or ctime<br/>until flush, and no fd shows in the scan<br/>so the swap, both checks and the unlink pass,<br/>the write lands on the unlinked inode, and<br/>the outcome reads Shared. Lost write:<br/>reviewer experiment on WIP e58ec57 (3 of 4)<br/>PR 39 adds the region scan and a regression test<br/>(worker-reported); still blind to processes<br/>the kernel will not describe (E18)<br/>[PARTIAL FIX]"]
  n12["<b>Not attempted, by detection</b><br/>files with a live writer, an open<br/>fd, recent writes, other users'<br/>processes. Nothing in the code<br/>excludes mmap-with-closed-fd files.<br/>No hot re-share on clones:<br/>that needs the VFS track (U4)"]
  n13["<b>Any step can end as Skipped{reason} (typed) or Failed{error}</b><br/>NotIdle, IdleUnknown, NoMatchingBase, ContentMismatch, Transformed, NotRegularFile, CrossVolume, AlreadyShared, ChangedSinceObserved,<br/>ChangedDuringSwap, InsufficientSpace, Unsupported. Conflict keeps both copies on disk; only a closed-fd mapping writer can lose data."]
  n1 --> n2
  n2 --> n3
  n3 --> n4
  n4 --> n5
  n5 --> n6
  n6 --> n7
  n7 -->|"yes"| n8
  n7 -->|"no"| n9
  n9 --> n10
  n9 -.-> n11
  class n1,n2,n3,n4,n5,n6,n8,n9 wip
  class n10,n11,n12 exp
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

*Caption:* Re-share, per file, idle worktrees only. Merged on 2026-12-06 as dormant code and off by default. Boxes show the steps, the holder scan and the index refresh; the red box is the closed-fd mapping case, partly addressed by the region scan and still unproven for processes the kernel will not describe. *Superseded caption text:* "Not ready... Code is on two unmerged branches; trial numbers from the worker are pending." The diagram labels in the merged state are from PR 39's commit messages and description [worker-reported], not re-run.

<a id="race"></a>

### Re-share status: what the evidence says

> **Update 2026-12-06 (owner decision 1; supersedes the framing below where it conflicts).** PR 39 (1.10, the reversible re-share engine) is **merged as dormant code**. Re-share ships **off by default**. The strict idle policy stays the default and an `Unknown` answer never means `Yes`. **Adoption of existing worktrees depends on re-share and is therefore not available until E4 and E5 resolve.** PR 39's last commit (`d73a469`) answers several reviewer findings on paper: recovery copies moved out of the worktree to `<common>/treepool/swap/<op>/` and `conflicts/<op>/` (a cross-directory swap on one APFS volume, which this document had marked [unverified], is reported to work), a holder scan before anything is cloned, an index refresh after a batch, a rehash against the blob id just before the unlink, the group id copied, and a durable file journal [worker-reported, from the commit message]. **The 1.10 worker's final-protocol stress run, 150 trials, [worker-reported], not independently re-run:** attempted 150, acknowledged 150, lost 0, shared 41, swap-backs 37, kept-copy 72, conflicts 0, NotIdle 5; the closed-descriptor mapping regression passes. The mapping detection is reliable only for processes libproc can describe; same-user system agents that hold files in protected cache directories are not describable, so the strict default returns `Skipped(IdleUnknown)` on a stock Mac and re-share is effectively off. Zero losses in 150 trials bounds the loss rate only below about 2% at 95% confidence ([modeled], rule of three: 3/150). Nothing here says the swap is safe for mappings in undescribable processes; E18, E19, E25 and E4 stay open.

> **Earlier statement (revision 3 as first written; the first sentence is superseded on the points above).** **Re-share is not ready. It ships off by default** unless (a) the closed-fd `mmap` case gets reliable detection (a per-process virtual-memory-region scan, `proc_pidinfo(PROC_PIDREGIONPATHINFO)`, [unverified] on macOS 26) or (b) an exclusive-access contract is enforceable for the worktree. More trials of append, hold-then-write and atomic save cannot establish safety for mappings ([Codex A](#reviewlog), [Codex B](#reviewlog)).

"The swap race" is three different races with three bodies of evidence. Everything on a then-unmerged branch was **unreviewed**; PR 39 has since merged, but its numbers are [worker-reported] until re-run.

| Race | Evidence so far | Status |
| --- | --- | --- |
| **1. Creation-time sharing with ten agents.** Many `git worktree add` calls at once. Registration is serialised by the per-repo lock; cloning runs in parallel. | [measured] Tested in 1.5 (merged, PR 34): 8 racing threads asking for one branch name gave exactly one winner and 7 `BranchInUse`; a 6-thread same-path test also gave one winner. The 1.8 burst at ten worktrees is **unreviewed** and its S3 case includes 4 rival requests among 14 requests. The early-writer exposure above is a separate gap. | [tested; burst unreviewed] |
| **2. Parallel writers in one worktree.** An editor with atomic-rename saves, a formatter rewriting in place, an `mmap` writer, a build and a held file handle, all at once. No swap is involved; the question is that copy-on-write never loses a write or leaks an edit to a sibling. | S5 passed on the clone arm and equalled plain Git, on the unmerged 1.8 branch. **Unreviewed**; not re-run by me or by the reviewers. | [passed; unreviewed] |
| **3. Re-share swapping while a writer is active.** The reversible swap meets a process that starts writing inside the grace window. | See the Re-share status blocks above and below. Merged 2026-12-06 as dormant code, off by default. | [merged, dormant] |

**Reviewer experiments on an unreviewed WIP commit (`e58ec57`), not acceptance trials.** [reviewer-measured] All of these are from [Claude A](#reviewlog), run in a `/tmp` export on macOS 26 / Darwin 25.6, Apple Silicon. Nobody else has reproduced them.

| Experiment | Result |
| --- | --- |
| Unmodified WIP, `cargo test -p treepool-core --lib clone::reshare` | 13 of 23 non-stress tests fail. The 200-trial stress test ends with 200 of 200 `Failed{Conflict}` and 0 `Shared`. |
| Why (two independent causes, from code and a C probe) | (a) The holder scan is never complete: the owner lookup fails with EPERM for root processes (276 of 1,465 here, including pid 1) and a per-fd EPERM on user-owned Apple agents marks the scan incomplete, so every file counts as held and is swapped back. (b) `renamex_np(RENAME_SWAP)` bumps ctime on both files, once, and `swap_back` compares ctime to the pre-swap snapshot, so every undo path reads as "changed" and ends as a kept-aside conflict copy. |
| With two local patches (unknown-owner root pids treated as other-user; per-fd EPERM tolerated) | 22 of 24 tests pass (the 2 failures are cause b). 300 stress trials: 192 shared, 108 `Skipped{ChangedDuringSwap}`, 0 lost, 300 acknowledged writes. Covers only append, hold-then-write and atomic-rename save. |
| Closed-fd `MAP_SHARED` writer, marker written through the mapping just after the swap (with the EPERM patch) | Four configurations, one run each. 5 ms and 100 ms with no `msync`: reported `Shared`, write lost (2 of 2). 100 ms with `msync`: `Shared`, lost. 5 ms with `msync`: `Conflict`, write kept. So 3 of 4 lost the write and 3 of 4 reported `Shared`. Dirty mapped pages do not move mtime or ctime until flush, and the writer ends up on the unlinked inode. |

*Caption:* The review file lists these as four single configurations. The task brief for this revision summarised them as "4 of 4 without msync, 3 of 4 with"; I could not find that in the review text, so the table above follows the review.

> **Worker's own post-fix trial numbers** ([worker-reported]; *superseded* the "pending" line below, which is kept)
>
> | Run | Trials | Attempted | Acknowledged | Lost | Shared | Swap-backs | Kept-copy | Conflicts | NotIdle |
> | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
> | Final protocol, stress run reported at merge | 150 | 150 | 150 | 0 | 41 | 37 | 72 | 0 | 5 |
>
> The mmap regression passes. The PR description's own table also lists a 60-trial default run in `check.sh` (0 lost) and an earlier 1,000-trial run that predates the mapping scan and mapping writers; that run is not evidence about mappings. Detection is reliable only for processes libproc can describe. Not re-run by this document's author.

> **Earlier line, superseded: worker's own post-fix trial numbers: pending** [pending]
> Branch `origin/ao/clone-backend/reshare-swap` (four commits above main, the last `9b2d9c9`). From reading its source (not running it): it adds a writable-mapping check to the holder scan through `PROC_PIDREGIONPATHINFO`, compares identity, size and mtime but not ctime after a swap, and has a closed-fd mapping test (`a_store_through_a_writable_mapping_with_a_closed_descriptor_is_not_lost`) and a default of 60 stress trials. That addresses reviewer findings 1 and 2(b) on paper. It has no index refresh. Whether it passes on macOS 26, and the trial counts and verdict, are [pending]. Nothing in this document claims the swap is safe.

**Known problems that stand even if the mapping case is solved** (each from a reviewer reading the WIP code; [inferred]):

> **Status 2026-12-06 [worker-reported, from PR 39's `d73a469`; not re-run].** Addressed on paper: recovery copies kept inside the worktree, the missing index refresh, the baseline taken after the swap (rehash before unlink), file-journal durability. Still open: the batch-wide grace window, the `index.lock` policy (E25, decision 10), attribute parity for xattrs, mode, gid and ACL (E23), and the trial count (10,000 proposed). E18 and E19 are now follow-ups that verify these claims rather than build them.

- **The kept original and conflict copies sit inside the worktree** (`.treepool-swap-<op>-<n>`, `*.treepool-conflict-*`), visible to Git, for a whole batch: all files are swapped, then one grace sleep. An agent running `git add -A` or `clean -fd` in that window stages or deletes them, and a change to the retained original can be the only copy of an edit ([Claude A](#reviewlog), [Codex A](#reviewlog)). Proposed: keep recovery copies in an operation-owned directory outside Git's view (cross-directory `RENAME_SWAP` on one APFS volume is [unverified]; probe first).
- **No index refresh after a batch.** A swap changes inode and ctime, so index stat data goes stale; `update-index --refresh` exists only in the create path (confirmed by grep on both branches). `docs/study.md` records that refreshing the index is what kept clones alive through `reset --hard`; I did not re-run that. Test: re-share, then `reset --hard`, then check extents (E19). Also unmeasured: next-`git status` cost after a 10,000-file batch, and file-watcher rebuilds triggered by the swap.
- **The holder scan is the main protection and the doc did not say so.** The swap's size/mtime/ctime recheck is a net for fd-based writers only. The scan is broken on a stock macOS 26 as measured above; the design text now says so.
- **Git writers are not serialised with the swap.** Holding the worktree's `index.lock` for a batch would make Git-driven writers fail fast, at the price of a spurious agent error. Owner call (E25, D10).
- **Baseline taken after the swap** (`orig` is snapped after `renamex_np`): a write plus an mtime restore in that window can be absorbed. Cheap fix: re-hash the original against the blob oid just before unlink (independent of timestamps for non-mmap writers).
- **Trial counts.** Zero losses in 200 trials only bounds the loss rate below about 1.5% at 95% confidence ([modeled], rule of three: 3/200); 10,000 would bound it below about 0.03%. Neither says anything about mappings. A number of trials for acceptance is [PROPOSED] at 10,000 with randomised grace and CPU load, plus a deterministic mapping test.

**Fallback if re-share stays off (this is now the shipping state, decision 1):** creation-time sharing only. S2's idle-disk return (the physical return-to-baseline assertion, currently marked `#[ignore]` in the parity suite) then cannot pass and is reported separately (D8).

### 3. Coverage: what the app means by managed

**Figure `d6`: Coverage states of a worktree** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>Enroll a repository</b><br/>existing worktrees are found"]
  n2["<b>git worktree add via the shim</b><br/>creation is running"]
  n3["<b>Missed</b><br/>exists in an enrolled repo<br/>but never went through Treepool"]
  n4["<b>Pending (reason shown)</b><br/>WriterActive, Settling,<br/>IdleUnknown, OperationInProgress<br/>retried on state change, restart"]
  n5["<b>Managed</b><br/>ordinary files, shared blocks<br/>nothing stranded if we stop"]
  n6["<b>Unmanaged</b><br/>not eligible (Delegate) or<br/>not enrolled; plain Git"]
  n7["<b>Unknown</b><br/>volume offline or not inspectable<br/>never read as deleted"]
  n1 -->|"not shared yet"| n3
  n2 -->|"creation running"| n4
  n3 -->|"adoption tries"| n4
  n4 -->|"idle and verified"| n5
  n3 -->|"ineligible"| n6
  n5 -->|"volume goes away"| n7
  n7 -->|"back: re-probe"| n4
  class n3,n4,n5 built
  class n7 exp
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

Other text drawn in the figure:

- Coverage is reported, never assumed:
- nothing is Managed until observed.

*Caption:* Coverage state per worktree. Adoption of an existing worktree is the same re-share check applied to a tree that already exists, so it cannot ship before re-share is safe (see Re-share status); busy ones wait as Pending and retry without interrupting the agent. **Update 2026-12-06:** with re-share off (decision 1), adoption of existing worktrees is unavailable. What ships instead: detect existing worktrees, report them as Missed, and retry quietly so they show Pending or Managed only if re-share is later enabled.

### 4. Keeping the picture true

**Figure `d10`: Reconcile loop and who is authoritative** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>File-system events</b><br/>hints only<br/>[PLANNED]"]
  n2["<b>Shim notices</b><br/>a creation happened<br/>[PLANNED]"]
  n3["<b>Timers and restart</b><br/>periodic truth check<br/>[PLANNED]"]
  n4["<b>App requests (RPC)</b><br/>enroll, pause, remove<br/>[PLANNED]"]
  n5["<b>Reconcile loop (2.4)</b><br/>events are hints, never truth<br/>per enrolled repo:<br/>  git worktree list --porcelain<br/>  stat paths, probe the volume<br/>  idle check, space measure<br/>a missing path is Missing,<br/>  never pruned or deleted<br/>an offline volume is Unknown<br/>journal replay at startup (2.8)<br/>[PLANNED]"]
  n6["<b>Registry (SQLite)</b><br/>mirrors Git's facts, adds<br/>coverage, activity, settings<br/>rebuildable: delete it and<br/>repos return Paused, Unknown<br/>[BUILT]"]
  n7["<b>Classify and notify</b><br/>cleanup groups, counts,<br/>attention indicator<br/>[PLANNED]"]
  n8["<b>App</b><br/>reads via RPC<br/>gets pushed events<br/>holds no state of<br/>its own"]
  n1 --> n5
  n2 --> n5
  n3 --> n5
  n4 --> n5
  n5 --> n6
  n5 --> n7
  n6 --> n8
  n7 --> n8
  class n6 built
  class n8 wip
  class n1,n2,n3,n4,n5,n7 plan
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

Other text drawn in the figure:

- Authority order: Git first (registration, refs, index, objects), then the filesystem, then the registry (advisory, rebuildable). The app owns nothing.

*Caption:* Reconcile. Events are hints. Truth is read from Git and the disk each time. Planned, except the registry.

### 5. Cleanup and removal

**Figure `d8`: Cleanup classification and removal** (Mermaid source, built from the same code as the SVG)

```mermaid
flowchart TD
  n1["<b>Inputs: observed, not assumed</b><br/>merge status vs a chosen target<br/>  (ancestry, freshness shown)<br/>last observed activity (30 d)<br/>local, ignored, untracked data<br/>commits at risk, submodules<br/>protections: main, locked, busy<br/>[PLANNED]"]
  n2["<b>Classify</b><br/>Current<br/>Needs review<br/>Ready to remove<br/>age alone is never Ready<br/>unknown is never Ready<br/>[PLANNED]"]
  n3["<b>You review and select</b><br/>only Ready items selectable<br/>combined estimate shown<br/>(an estimate, not a promise)<br/>bulk allowed for normal<br/>removal only<br/>[PLANNED]"]
  n4["<b>Recheck just before acting</b><br/>refuse main, locked, busy,<br/>changing, unreachable<br/>withdraw anything that<br/>changed since the list<br/>never prune broadly<br/>[PLANNED]"]
  n5["<b>git worktree remove</b><br/>normal path, branch left intact<br/>per-item result:<br/>removed, skipped, failed<br/>[PLANNED]"]
  n6["<b>Force removal</b><br/>one item at a time<br/>separate confirmation naming<br/>path and what may be lost<br/>never automatic, never bulk<br/>[PLANNED]"]
  n7["<b>Space comes back</b><br/>only PRIVATE blocks free up;<br/>shared blocks stay while any<br/>worktree uses them. Estimate;<br/>measured only above a noise floor<br/>[PLANNED]"]
  n1 --> n2
  n2 --> n3
  n3 --> n4
  n4 -->|"ordinary"| n5
  n3 -->|"separate flow"| n6
  n5 -->|"frees private blocks"| n7
  class n1,n2,n3,n4,n5,n6,n7 plan
  classDef built fill:#e8f5ec,stroke:#1a7f37
  classDef wip fill:#fff4d6,stroke:#9a6700
  classDef plan fill:#f1f2f4,stroke:#6b7280,stroke-dasharray:5 3
  classDef exp fill:#fdeaea,stroke:#c0262d,stroke-dasharray:3 3
```

*Caption:* Cleanup. Three independent facts (managed, merged into target, ready) so no single one authorizes deletion. Planned (4.x, 5.x).

<a id="scale"></a>

## Scaling to N worktrees per repo

There is **no cap in the design**. No central structure grows with N: sharing is a property of the files, not of a registry. What grows is per-worktree cost. Everything in this section is [modeled] from **assumed** inputs unless a line says otherwise; the model was rebuilt in this revision after the reviewers found it compared unlike things ([Claude B](#reviewlog) finding 3, [Codex B](#reviewlog) finding 2).

> **Model (modeled, inputs are assumptions).** Both arms start from the same family: one primary checkout plus common Git data C. Then N worktrees are added.
> **Plain Git:** family(N) = C + (1 + N) × (T + G + M)
> **Treepool:** family(N) = C + (T + G + M) + N × (D + G + M)
> **Per added worktree:** Git adds T + G + M, Treepool adds D + G + M, so the per-add saving is 1 − (D + G + M) / (T + G + M) = 75.6% for the chart inputs, independent of N. The whole-family percentage approaches that from below as N grows because the primary and C are paid once in both arms.
> **T** tracked bytes per checkout. **D** the *actual private tracked allocation* of an added worktree after clone misses, copy-on-write and rewrites. It starts near 0 at creation and grows; it is not a fixed edit size, and when D approaches T an added worktree saves nothing. **G** generated or ignored bytes per worktree (private in both arms). **M** per-worktree metadata, inodes and directory entries and Git's own per-worktree index, charged to *both* arms; whether a clone costs more metadata than a plain checkout is [unverified], so the model treats them as equal. **C** common Git data, same in both arms.
> **N** is worktrees alive *at the same time* above the primary (concurrent), not worktrees ever created (cumulative). Disk depends on concurrent N. Cumulative N matters for churn, creation time and for how far D(t) of long-lived worktrees has drifted.
> **Chart inputs, all assumptions (MiB):** T = 160 (the large fixture, [measured] as a fixture size), G = 40 (not the spike's 32), D = 8 (the old fixed E carried over; E16 measures real D), M = 1 (assumption), C = 160 ([inferred]: the fixture's payload is incompressible, so its object database is about one checkout; real repos differ and E0 measures them).

**Figure `chart` (text description)**

Line chart, MODELED (arithmetic on assumed inputs, not a measurement). x axis: worktrees added at the same time above one primary checkout, 0 to 200. y axis: whole-family disk in GiB (primary, common Git data and the added worktrees), 0 to 45.

Assumed inputs (MiB): T = 160 tracked per checkout (the large fixture), D = 8 private tracked allocation per added worktree (carried over from the previous revision's E; actual D is what E16 measures), G = 40 generated or ignored per worktree, M = 1 per-worktree metadata including Git's index (same in both arms), C = 160 common Git data (same in both arms; inferred from an incompressible fixture).

- Plain Git (orange line): family(N) = (C + (1 + N) x (T + G + M)) / 1024 GiB.
- Treepool (blue line): family(N) = (C + (T + G + M) + N x (D + G + M)) / 1024 GiB.
- Marked points at N = 1, 10, 50, 200; right-edge labels read 'Plain Git 39.6 GiB', 'Treepool 9.9 GiB' and 'family saves 75% at 200'.
- Hover tooltip (HTML only) shows both values at any N; the same numbers are in the table below.

| Added worktrees | Plain Git (GiB) | Treepool (GiB) | Family saved |
|---:|---:|---:|---:|
| 1 | 0.55 | 0.40 | 27% |
| 10 | 2.32 | 0.83 | 64% |
| 50 | 10.17 | 2.75 | 73% |
| 100 | 19.98 | 5.14 | 74% |
| 200 | 39.61 | 9.92 | 75% |

*Caption:* Hover for values. Orange is plain Git, blue is Treepool; both lines are labelled at the right edge so color is never the only cue. Modeled whole-family disk. Sharing is bounded by the tracked fraction: the generated data in G is private in both lines.

*Table view of the chart:*

| Worktrees added | Plain Git family (GiB) | Treepool family (GiB) | Family saved |
| ---: | ---: | ---: | ---: |
| 1 | 0.55 | 0.40 | 27% |
| 10 | 2.32 | 0.83 | 64% |
| 50 | 10.17 | 2.75 | 73% |
| 100 | 19.98 | 5.14 | 74% |
| 200 | 39.61 | 9.92 | 75% |

**Sensitivity, 50 added worktrees** ([modeled], other inputs as in the chart). First, how much of each worktree is generated data G:

| Generated per worktree G (MiB) | Plain Git family (GiB) | Treepool family (GiB) | Family saved | Per added worktree |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 8.2 | 0.8 | 91% | 94% |
| 40 | 10.2 | 2.7 | 73% | 76% |
| 160 | 16.1 | 8.7 | 46% | 47% |
| 500 | 33.1 | 25.7 | 22% | 23% |

Second, how much tracked data has become private, D (G = 40). D = 160 equals T, which is what a worktree looks like after every tracked file has been rewritten into private blocks:

| Private tracked D (MiB) | Plain Git family (GiB) | Treepool family (GiB) | Family saved | Per added worktree |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 10.2 | 2.4 | 77% | 80% |
| 8 | 10.2 | 2.7 | 73% | 76% |
| 40 | 10.2 | 4.3 | 58% | 60% |
| 80 | 10.2 | 6.3 | 38% | 40% |
| 160 | 10.2 | 10.2 | 0% | 0% |

*Caption:* A repo whose build output or dependency tree is several times the tracked size gets little benefit from tracked-file sharing alone, and so does a repo whose D has drifted toward T. At D = T the model gives zero saving; if clone-specific metadata costs more than a plain checkout's, it would go slightly negative (unmeasured).

### The earlier anchors, restated with their real inputs

The previous revision quoted "79.2%" and "18.6%" as anchors for the chart. They are [measured] figures from `docs/spikes/results/tables.md` (detached, 5 added worktrees, median of 3 trials), but they **are not comparable to the chart**: the table's own header says mapped file data "excludes shared original blocks and filesystem metadata", they use E and G from the spike (G = 32 MiB, not the chart's 40), and they exclude the primary checkout and common Git data. The Git arm there stayed at 800.16 MiB (5 × 160 MiB) through the clean, in-place and atomic stages; the clone arm went 0.12, 0.20, then 40.12 MiB across those three stages.

| Shape | T | D | G | Git, 5 added (MiB) | Clone, 5 added (MiB) | Saved, as published | Saved incl. the primary checkout | Where the inputs come from |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| large (20 x 8 MiB) | 160.0 | 8.00 | 32 | 960.16 | 200.12 | 79.2% | 67.9% | inputs from spikes/README.md and bench.py; D = the one 8 MiB file per worktree that is atomically rewritten |
| small (2,000 x 2 KiB, 4 KiB allocated) | 7.8 | 0.39 | 32 | 199.90 | 162.75 | 18.6% | 17.9% | T from 2,000 x 4 KiB (README); D = 100 files x 4 KiB, inferred from the 5% rewrite rule |

*Caption:* "Saved incl. the primary" adds one T to both arms ([modeled] from the published cells, no common Git data). With the large shape's own inputs the model above reproduces the published numbers (5 × (T + G) = 960 and 5 × (D + G) = 200 MiB). The anchors measure creation plus a synthetic edit pattern; they say nothing about convergent rebases or real dependency trees.

**Other measured anchors for the tracked side** ([measured], PRs 34 and 38, isolated image, 3 runs, identical each time): one new worktree of a 160 MiB checkout cost plain Git 167,833,600 B free space and the clone arm 57,344 B; an 8 MiB payload cost 49,152 B. The extent oracle reported 0 extra bytes beyond the main checkout. This is one added worktree on a quiet image, not ten, and says nothing about drift.

### Dependency-heavy repos

Sharing tracked files does not help much when ignored bytes dominate: in the sensitivity table the saving falls as G grows, and `node_modules` is usually the largest part of G. Three tiers, cheapest first. All three are proposals; none is built. Tier A fits today's scope. Tiers B and C reverse the current non-goal “ignored files stay private” and need an owner decision (D7).

| Tier | What | Cost | Risk |
| --- | --- | --- | --- |
| **A. Measure and guide** | The app shows ignored bytes per worktree, by directory, detects the package manager and import method, and shows *logical* directory size separately from *incremental physical* bytes. Tips: pnpm hard-links from one store and its macOS default import mode tries clone first, and Bun defaults to `clonefile` with a copying fallback. *Those pnpm and Bun facts are general knowledge, [unverified] here (two reviewers link vendor docs; I did not fetch them).* Because pnpm already shares files from a store, Tier A may be worth more than B for JavaScript repos ([Claude B](#reviewlog)). The first real-Go measurement saved only 4.3% after builds, excluding the compiler cache ([Codex B](#reviewlog) citing `docs/study.md`; not re-checked). | Small | None |
| **B. Byte-identical dedupe after the fact** | Extend the idle re-share path to ignored files, so identical files across worktrees are merged by a hash-verified swap after an install. *Limits:* it reclaims disk after the install but saves neither install time nor peak disk (say so in the app); `target/` builds are rarely byte-identical, so it mostly helps `node_modules`; hashing 100,000+ small files needs a cache. **It inherits every re-share problem above**, and 1.10 skips multiply-linked files, which pnpm's store produces. Before any build: measure physically private *and* byte-identical candidates after two independent installs of one pinned project, with store cost, install peak, retained bytes and scan time, and stop if the recoverable bytes are negligible. | Moderate, mostly reuse of the re-share engine | Low once writers are safe. No build is skipped, so no stale artifacts. |
| **C. Seed by cloning at creation** | Clone `node_modules` from a sibling worktree when the lockfile hash matches. | Larger | The stale-binary problem the early feasibility study flagged (`docs/study.md`; the stale-binary test is source [S19]), absolute paths baked into installed packages (inferred), and a lockfile hash that does not guarantee identical install scripts, native toolchains or local configuration ([Codex B](#reviewlog)). |

**Recommendation (adopted by the owner 2026-12-06 as D7: A in the MVP, a B spike after Gate 1 conditional on writer safety, no C):** do A in the MVP app. Run B as a timeboxed spike after Gate 1 (E12), only if writer safety is resolved and a private-duplicate-volume measurement says it pays. Decline C for the MVP. B and C change the current non-goal and need the owner (D7). Two repo facts soften that: the MVP spec already says identical produced bytes “may be shared later, only after the storage benchmark shows it matters”, and `docs/architecture.md` notes that the stale-binary test rejects blind cache inheritance, not storage-level deduplication of independently generated data.

### Does it plateau as repos and worktrees grow?

**Absolute savings keep growing; the percentage levels off.** All of this is [modeled] from the formulas above, not measured.

- Absolute savings per added worktree are T − D (the tracked bytes still shared), so they keep growing with every extra worktree of that repo while D stays below T. There is no cap in the model.
- The per-add saving is 1 − (D + G + M) / (T + G + M), about 76% for the chart inputs, and does not depend on N. The *whole-family* saving approaches it from below: 27% at 1 added worktree, 64% at 10, 75% at 200, because the primary checkout and C are paid in both arms. The previous revision's plateau formula, 1 − (E + G + m) / (T + E + G), charged the clone arm's metadata only and used a fixed E; it is superseded.
- **D is not constant.** Write it D(t) = D at creation (near 0) + the worktree's own edits + decay from rewrites that give back the same bytes in new blocks. The convergent case is the one to model: N worktrees each rebase or merge onto the same new `main`, so each writes the identical changed files into private blocks, which grows with N × main's churn and is byte-identical across worktrees ([Claude B](#reviewlog) finding 4). That is exactly what re-share would repair, so re-share's value, and the stakes of its safety work, depend on it. Unmeasured; E16.
- There is no cross-repo sharing: a clone source is always a worktree of the same repo on the same volume. Savings add up per repo, the first checkout of each repo costs full price, and a one-worktree repo saves nothing (modeled: nothing, M is in both arms).

**What actually bends the curve** (each is a reason real savings land below the plateau):

- **Drift** (D(t) above). `git checkout`, `rebase` and `stash` rewrite files into new blocks; re-share, if it ships, repairs only idle worktrees. The decay rate is unmeasured (E8, E16).
- **Metadata for huge repos** ([modeled]). About 300 to 420 B per file per worktree ([measured], PR 13, for clone-heavy fixtures) is 30 to 42 MB per worktree at 100,000 files and 6 to 8.4 GB at 200 worktrees. It hits plain Git's inode costs too, so it shrinks the percentage saving rather than creating a Treepool-only cost; whether clones cost more than plain files is unmeasured (E6, E6-lite).
- **Different revisions** share only the files that are unchanged between them.
- **Files rewritten whole** (SQLite databases, LFS-smudged files, inferred) lose the copy-on-write saving, because every page becomes private.
- **Cheap creation encourages more worktrees**, each with its own generated data, so peak-build disk risk grows and the admission limits matter more.
- **Coverage.** Eligibility delegates the *whole request* to plain Git on any one of: sparse or partial repo, submodule, any transforming path, any enabled `post-checkout` hook (`eligibility.rs` lines 200 to 224, [Claude B](#reviewlog) finding 5). Git LFS installs such a hook and a filter, and husky v9 populates every hook name ([unverified], general knowledge). If so, LFS and JavaScript repos, the two tiers where savings matter, may get zero savings and show as Unmanaged. E0 tests this; if coverage is low, the fix to consider is cloning the rest and letting Git write only the transforming paths.

**Pitfalls that are not about dependencies:**

- **Size displays.** `du` and Finder show the full size for every worktree; only a free-space delta is true, and the app has to explain that (three numbers, noise floor, above).
- **Copies and backups.** `cp -R`, rsync, IDE copies and Time Machine to another disk de-share silently, and local snapshots can hold blocks after a removal (E14).
- **Git pruning** of a worktree whose path is missing is not bound by our rules (E13).
- **Daemon load across many repos** needs per-repo budgets and backoff, and the space accounting is quadratic today (E24).
- **Same-volume rule.** A worktree on another volume gets no clone and is shown as Unmanaged.

### Cost by dimension

| Dimension | How it grows | What we know | Plan or risk |
| --- | --- | --- | --- |
| **Disk** | T once + per-worktree private edits, generated data and metadata | [measured] Sharing at creation is near total for tracked files (PRs 34, 38; spike tables). Generated and ignored data dominates on real projects; the share of real repos that get cloned at all is unknown (E0). | Report generated bytes separately in the app. Revisit sharing of identical produced bytes only if the scale ladder shows it matters. |
| **Creation time** | Linear in files per worktree (clone, hash, link, checkout-index, refresh). Worktrees run in parallel; only registration is serialised. | **Unresolved; two sources disagree.** The committed spike data ([measured], `docs/spikes/results/tables.md`, 5 sequential adds, warm cache) gives time-to-first-clean-status relative to plain Git of 0.43 to 0.86× for direct clone and 0.68 to 1.17× for the native variant. Separately, **one unreviewed, non-comparable run** on the 1.8 branch (14 requests at 2,000 files, median 17.8 s through the clone backend against 2.9 s for plain Git, about 6×) has no committed source: neither reviewer found it in `origin/main` or the 1.8 branch (I grepped both for "17.8" and found nothing, so its origin is [unverified]). It is not comparable because that harness pools every request including the failed rival requests (4 rivals in 14), times backend calls rather than agent-visible readiness, runs Git first, and does not say whether plain Git ran 14-wide or whether the cache was cold ([Codex B](#reviewlog), [Claude B](#reviewlog)). Likely cost, [inferred] from `primitive.rs`: every cloned file is hashed against its Git blob, so creation reads every byte, which is O(bytes), not metadata-only. | E1: reconcile the two with raw data (commit the `latency_ms` output with files, concurrency and cache state for both arms), then profile phases. If "trust a matching source stat" is tried, it needs a stated safety rule, such as Git's own: accept only if the stat equals the index entry and is not racy-clean, otherwise hash; test with a dirty source. |
| **Metadata** | Directory entries and inodes: N × F in both arms, plus Git's own index per worktree, which we cannot share. | About 300 to 420 B per file ([measured], PR 13). At 100,000 files and 200 worktrees that is roughly 6 to 8 GB ([modeled]). | E6-lite first (1, 10, 25 worktrees at 100,000 files on an isolated image), then the full ladder. |
| **Space accounting cost** | Each view is compared with every sibling: order N² × F path probes. At 200 views of 100,000 files that is about four billion probes ([modeled], [Codex B](#reviewlog)). | Cheap per call, not free, and quadratic. The registry also holds a row per worktree. | One device-scoped extent inventory per measurement epoch, reclaim computed for the selected set, unmapped coverage and external-reference uncertainty exposed (E24, 4.1, E7). |
| **Reconcile cost** | N × (git worktree list + stat + idle check) | Per-repo, linear. The idle scanner also walks trees and processes. | Event hints plus a slow periodic truth check; touch only what changed. |
| **Git itself** | One admin dir per worktree, shared object database | Hundreds of worktrees are unusual; behavior of `worktree list`, `gc` and file monitors at that size is unmeasured. | Include in the 200 rung of the ladder. |
| **Burst concurrency** | Ten agents at once | Registration is serialised by a per-repo lock; cloning is not. No branch-name or path race produced a corrupt result in the 1.5 tests. Indexer load (Spotlight, `mds`, FSEvents) during a burst is unmeasured (E15). | The Gate 1 burst lines below. |
| **Admission** | Free space on the volume | Creation peak is metadata only for files that clone, but a missed or delegated file is written in full by Git, up to a whole checkout; "metadata only" understates disk-full risk in a burst ([Codex B](#reviewlog)). Two repos creating at once against one free-space reserve is untested. | Optional per-volume minimum free space declines new managed worktrees; warn by default; no silent fallback. Test dirty or divergent sources and two concurrent repos. |

> **Update 2026-12-06 (later), creation time and space accounting.** *Creation time, 1.8r [measured]* ([evidence](../gates/evidence/1.8r.md)): in a 14-request burst (10 distinct branches plus 4 rivals, plain Git ran as wide as the clone arm) at 2,000 files on a release build, 5 pairs, warm, the clone arm's winner-ready median was 13,327 ms against 2,651 ms for plain Git (5.0×, [modeled]), last agent ready 16,406 ms against 2,669 ms (6.1×), CPU 6.7×, and free space used about 14 MiB against about 90 MiB (0.16×). Winners and rejected requests are reported apart; the rejected requests were also slow (about 2 s against 0.12 s). E20's width-1 creation runs agree in shape: 3,158 ms in place against 486 ms for plain Git, about 6.5× (6 fresh images, [measured]). So the "about 6×" figure above now has committed, reviewed data behind it; the committed spike's 0.43 to 0.86× is not reproduced by this harness and **E1 still has to name the cause** (the clone arm's cost is not profiled; phase profiling is pending). The unreviewed "17.8 s against 2.9 s" figure is not cited anywhere. *Space accounting, E24 [measured]* ([evidence](../gates/evidence/e24.md)): the device-scoped inventory opens each file once and answers any selection without touching the filesystem (2 to 12 µs). At 10 and 25 views of 10,000 files the scan took a median 5.3 s and 20.8 s on a noisy host, against 39 s and 303 s for the old pairwise probe pattern run once on the same trees; opens equal owners × files exactly (a counter test, not a clock). Memory growth was 7.7 and 11.2 MiB in the first rep. No run at 50 or 200 views or 100,000 files was done; the 200-view figures remain [modeled]. A partly edited outside copy of blocks that scanned files already share is undetectable and carries a caveat. *Both [measured] numbers come from a shared, loaded host; read the evidence files for the load columns.*

<a id="gate1"></a>

## Gate 1: pass lines (fixed by the owner 2026-12-06)

The owner fixed these numbers on 2026-12-06 [S87], **before any run** (decisions 2, 3 and 11). Numbers are not changed after a run exists; a miss is a result. The written Gate 1 in [backlog v1](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md) ("Scenarios S1 to S6 and S8 pass") is narrowed by D8: creation-only numbers with re-share off, and the owner accepts that narrower gate. Nothing has been run against these lines yet.

| # | Line | Fixed value (owner, 2026-12-06) |
| --- | --- | --- |
| 1 | **Scope** | Creation-only numbers with re-share off (D8). S2's idle-disk return is reported separately and is not a pass line. The correctness scenarios of the written gate (S1 to S6, S8) stay required on the creation path. |
| 2 | **Creation latency**, median time to first clean `git status`, at 2,000 and at 20,000 files | Pass if clone median ≤ max(1.5 × plain Git median, plain Git median + 250 ms). Also report whether the brief's 1.2× is met. |
| 3 | **Incremental cost of one added worktree**, tracked-only 160 MiB fixture | ≤ 2 MiB. |
| 4 | **Physical saving on real repos** | At least 50% less incremental physical space than plain Git on **each** of at least 3 real repos from the census, after the S6 workload. The census list is the owner's candidate list, kept outside Git; the owner confirms the final list (decision 12). |
| 5 | **Coverage** | Delegate and Unmanaged rates reported, per repo and per delegate reason. **No pass line.** |
| 6 | **Peak, retained and byte-hours** | Recorded, with failed and delegated runs visible. No pass line. |
| 7 | **Method** | Fresh paired images, arm order alternated, at least 5 pairs, warm and cold reported, raw values committed. Observer-on correctness runs are separate from observer-off timing runs. |

**Proposed in revision 3 and not fixed by the owner.** The ten-worktree burst line (winner median and p95, rejected-request latency, last-agent-ready, with a pass rule) and "peak on the clone arm ≤ peak on plain Git" were proposals only. The owner did not fix a pass line for them, so Gate 1 has none. The 1.8 rework reports winners and rejected requests separately and records peak, as the method requires (backlog v2, item 1.8r). "Plain Git's payload ≥ 90%" was a validity check proposed with line 3 and is likewise not a pass line.

**Fixes before the run (decision 3, D9):** file-journal durability and torn-tail tolerance (E21), shim signal handling and process groups (E22), and creation publication that cannot overwrite an early writer (E20, including the D1 prototype). **Contract change at Gate 1 (decision 6, D3):** the typed Delegate outcome and an "unmeasurable" slot are a frozen-trait change made at Gate 1, together, before any space number is published. **Decoupling:** the latency and disk measurements (E0, E1, E17, E15, E6-lite) do not need the S3 visibility decision (D1) and can run first.

### Original proposal in revision 3 (kept for the record; superseded where the table above differs)

The backlog's Gate 1 reads "Scenarios S1 to S6 and S8 pass" and "record the 10-worktree numbers" (backlog lines 208 to 224). The numbers are recorded, not tested, and the spec defers numeric disk and latency targets to before the pilot (spec line 143), which comes after the app, daemon and cleanup are built. The repo's own rule is that targets are fixed before a run, never after (backlog line 21). [Claude B](#reviewlog) concluded that as written Gate 1 cannot falsify the value proposition: the two facts that decide whether the product is worth shipping, creation latency and savings on real repos, are measured last. The lines below are a proposal to close that. **Every number is [PROPOSED]. None is an owner decision.** Nothing here has been run. *(Superseded 2026-12-06 where the fixed table above differs.)*

| # | Line | Proposed value | Rationale and source |
| --- | --- | --- | --- |
| 1 | **Correctness** | S1 to S6 and S8 pass on the *creation path*, including S8 restart twice, S2 at ten worktrees, S6 edit-and-rebuild with a shared compiler cache, and a dirty or divergent source. Re-share is reported separately and is off by default. | The written gate requires S1 to S6 and S8; the narrowing to the creation path is D8. [Codex B](#reviewlog) asked for S8 restart-twice, S6 and S2-at-ten evidence; S6's Rust fixture has no external dependencies, so it tests build isolation, not npm economics. |
| 2 | **Creation latency**, median time to first clean `git status`, at 2,000 and at 20,000 files | Pass if clone median ≤ max(k × Git median, Git median + F), with k = 1.5 and F = 250 ms. Report whether 1.2× was met. | A ratio alone is distorted by a tiny baseline, so F is an absolute floor. F is a placeholder: the committed spike's Git medians were about 390 to 590 ms, so 250 ms is about half of one. See the two candidate values below. |
| 3 | **Physical saving per added worktree**, tracked-only fixture (160 MiB large fixture) | Incremental cost of one added worktree ≤ 2 MiB, and plain Git's ≥ 90% of the payload (so the experiment is valid). | These are the targets fixed before PR 38's run (in its test doc comments). That run measured 57,344 B for clones against 167,833,600 B for Git, [measured], so this line is expected to pass; it guards against regression, not against the real question. |
| 4 | **Physical saving on real repos**, at least 3 chosen from the E0 census, after the S6 workload (builds included) | At least 50% less incremental physical space than plain Git on each, with the result per repo and a note where generated data dominates. | 50% is the brief's provisional target (`docs/brief.md` line 52, exploratory, no owner approval implied). Evidence it can fail: the spike's small shape saved 18.6% once 32 MiB of generated output was added ([measured], tables above), and a dependency-heavy repo would be lower. The owner may prefer a per-class line. |
| 5 | **Coverage**, Delegate rate and Unmanaged rate | Reported per repo and per delegate reason. No pass line until E0 has data. | Eligibility delegates the whole request on any one trigger ([Claude B](#reviewlog)). A low rate would change the product, so it needs reporting, but a threshold chosen blind would be arbitrary. |
| 6 | **Peak, retained and byte-hours** | Record peak bytes through create, work, restore and cleanup, retained bytes after cleanup, and byte-hours, with failed and delegated runs visible. Peak on the clone arm ≤ peak on the plain-Git arm. Reclaim claims only above the noise floor. | [Codex B](#reviewlog). Disk-full risk in a burst is not "metadata only" when a file misses and Git writes it in full. |
| 7 | **Ten-worktree burst** | Report winner median and tail (p95), rejected-request latency, last-agent-ready, CPU and peak bytes. Pass: last-agent-ready by the same ratio-and-floor rule as line 2; rejected-request latency ≤ the winners' median. | The 1.8 harness pools every attempt, including 4 rivals among 14 requests, and times backend calls ([Codex B](#reviewlog)); winners and rejected requests need separate reporting. |
| 8 | **Method** | Fresh paired disk images per pair, arm order alternated, at least 5 pairs, warm and cold cache both reported (E17), all raw values committed. Observer-on correctness runs separate from observer-off timing runs. | [Codex B](#reviewlog). The S3 trace sets the 1.8 observer to 1 ms polling (`s03.toml`); a cadence of 0 turns it off for latency runs (`swarm.rs` line 1014). Spike trials ran with a warm cache and some probes overlapped (spikes README), which is why its small timing differences are called inconclusive. |
| 9 | **S2 idle-disk return** | Reported separately, not a pass line while re-share is off. | The parity suite's physical return-to-baseline assertion is marked `#[ignore]` pending 1.10 (PR 38). D8. |

**Latency: the two candidate values, side by side.**

|  | Brief (provisional) | Reviewers ([Claude B](#reviewlog)); D6 sets the same multiple for the VFS track |
| --- | --- | --- |
| Ratio | Median time to first usable status within 20% of Git, so 1.2× | 1.5× |
| Status | Marked provisional and exploratory; mvp-sprints.md line 70 says no user approval of those numbers is implied | A proposal; D6 is waiting for the owner to confirm 1.5× for the VFS editor-scan test |
| Absolute floor | None stated | Requested by [Claude B](#reviewlog) (D6) |

**Recommendation ([PROPOSED]; adopted by the owner as line 2 above, with F = 250 ms).** Use 1.5× with a floor as the fail line for Gate 1 and report whether the brief's 1.2× is met. Reason: this is the first measurement of the real backend, hashing makes creation variable ([inferred]), the brief's number was explicitly exploratory, and a stricter line can be adopted at the pilot with real data. If E1 confirms an ~6× slowdown, both values fail and the choice does not matter; if the committed spike's 0.43 to 0.86× holds, both pass.

**Pre-Gate-1 fixes** (D9, all [PROPOSED] as prerequisites): make the file journal durable and tear-tolerant (E21); handle SIGINT and SIGTERM in the shim and run Git children in their own process group (E22); and make creation publication unable to overwrite an early writer (E20). [Claude A](#reviewlog) calls the first two cheap and says they affect crash behaviour at burst scale; [Codex A](#reviewlog) holds that the early-writer overwrite is a blocker for Gate 1 approval. **Decoupling:** the latency and disk measurements (E0, E1, E17, E15, E6-lite) do not need the S3 visibility decision (D1) and can run first. The previous revision serialised them behind it.

## What still needs more information or experiments

Ordered cheapest first, with what each one needs. Cost labels are rough estimates by the author of this document, not measurements. New ids continue after E14. The latency and disk measurements (E0, E1, E17, E15, E6-lite) are decoupled from the S3 visibility decision. E4 must finish before E8 is interpreted.

> **Update 2026-12-06.** Each E-item now maps to a backlog v2 item (see the self-review in [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md)). E18 and E19 are follow-ups on merged PR 39 code. E4 and E5 gate only the question of enabling re-share and adoption; they are not Gate 1 prerequisites (decisions 1 and 2). E3 is answered by E23 (decision 5). E2 is answered by E20 and the D1 decision rule (decision 4). E25 is decided in part (decision 10).

| ID | Question | Why it matters | How we find out | Cost (est.) · needs |
| --- | --- | --- | --- | --- |
| E13 | Does Git prune the registration of a worktree whose path is missing (for example an unmounted external volume)? | Git's `gc` can prune it after its expiry (`gc.worktreePruneExpire`, default 3 months, [unverified]; *superseded 2026-12-06: verified [measured], see [Results 2026-12-06](#results-later)*) unless the worktree is locked. Our rule “a missing path is never deletion” does not bind Git. | Test on a disposable repo with the common directory still mounted; preserve any user-set locks; distinguish pruning protection from write exclusion; then decide whether to `git worktree lock` worktrees on removable volumes. (Apple Git 2.50.1 man pages describe pruning and the lock; the default is for the test to confirm. Raised by [Codex A](#reviewlog).) | Minutes · none |
| E23 | Does `clonefile` with `CLONE_NOXATTR` give clones without source xattrs and without allocating data blocks? And does the clone path match Git's checkout metadata: mode, gid, ACL, xattrs under the same umask? | Clones carry the *source's* xattrs, a known parity gap (PR 38, `#[ignore] xattr`); creation checks only that some execute bit is set, not the full mode ([Codex A](#reviewlog)); re-share copies the original's xattrs and compares only uid, nlink and flags. Feeds D4. | Test the flag (the primitive passes only `CLONE_NOOWNERCOPY` today; flag behaviour is from general knowledge, [unverified]; *superseded 2026-12-06: the flag does not exist on macOS 26.6.2 [measured], see [Results 2026-12-06](#results-later)*); compare full mode, gid, inherited ACL and xattrs with plain Git; fall back to letting Git fill any file whose metadata cannot be matched. Applies to creation and re-share alike. Keep blob verification on mutable sources. | Hours · none |
| E3 | Clones carry extended attributes that plain Git does not write. Strip them? | A silent difference from Git is an anti-goal. | Policy question; the answer comes from E23 (D4). | None · E23 |
| E1 | Why do two sources disagree on creation speed (committed spike 0.43 to 0.86× Git for direct clone; one unreviewed run about 6× slower), and how far can creation be cut? | The value proposition is disk, but a slower `worktree add` is felt by every agent start, and Gate 1 line 2 depends on it. | First reconcile with raw data: commit the 1.8 harness's `latency_ms` output with file count, concurrency and cache state for both arms, and say whether plain Git also ran 14-wide. Then phase-profile; test a stat-trust rule (accept a source file only if its stat equals its index entry and is not racy-clean); parallel clone; index reuse. | Hours · 1.8 branch harness |
| E18 | Does a closed-fd `MAP_SHARED` writer lose data under swap and under rollback, and does a vm-region scan (`PROC_PIDREGIONPATHINFO`) detect it reliably on macOS 26? | The one thing the protocol exists to prevent. Three reviewers called it a blocker for re-share. | Deterministic regression: map writable, close the fd, write the marker only after the operation returns, assert the bytes survive at the named path after the writer exits, for forward swap and rollback, with and without `msync`, against plain Git. Add an `mmap` style to the stress test. Unreadable process counts as holding. Run on the `reshare-swap` branch. | Hours · reshare-swap branch |
| E19 | Does re-share leave the worktree's index stale, and does the clone sharing survive a later `reset --hard`? | A swap changes inode and ctime; no refresh exists after a batch ([Claude A](#reviewlog)); `docs/study.md` says refreshing was what kept clones alive. | Re-share, then `reset --hard`, then compare extents; then add `update-index --refresh` (skip if `index.lock`) and repeat. Also time the next `git status` after a 10,000-file batch. | Hours · reshare-swap branch |
| E22 | What happens when a harness kills a timed-out shim: are Git children orphaned, and what does a retry see? | No signal handling exists in the shim (grep). Agent harnesses time out and kill commands. | Handle SIGINT and SIGTERM by setting the existing `CancelToken`; run children in their own process group; test kill at every journal step, then retry. | Hours · none |
| E21 | Is the file journal durable and tear-tolerant? (Also answers U10 now.) | No fsync anywhere; one torn line blocks replay; unparsable op records are dropped; swap steps are journaled per batch not per file; the op record lists no files ([Claude A](#reviewlog), [Codex A](#reviewlog)). | fsync the journal and op record; ignore a torn tail; journal each swapped path with both identities before mutating; make this file the authority for shim operations with SQLite mirroring by op id. Test death between steps as well as inside them, a torn tail, a full volume and two restarts; state process-crash and power-loss guarantees separately. | Hours to a day · none |
| E0 | What are T, G, file count and the Delegate rate on real repos? | Everything in the model depends on inputs that are currently synthetic, and eligibility is all-or-nothing (E10). | Census of at least 5 real repos including one npm, one Rust and one Git LFS repo. Test the claim that LFS (post-checkout hook plus filter) and husky v9 (every hook name populated) force a whole-request Delegate; both are general knowledge, [unverified]. If coverage is low, evaluate cloning the rest and letting Git write only the transforming paths. | Hours · none |
| E17 | How different is creation latency with a cold versus a warm file cache? | The spike ran warm; first use on a real machine is often cold. | Paired runs with purged cache for both arms (same harness as E1). | Hours · E1 harness |
| E15 | How much CPU do Spotlight, `mds` and FSEvents consumers use during a 10-wide burst, and does that slow agents? | Cheap creation creates many files at once; indexer load is unmeasured. | Sample process CPU during the Gate 1 burst, with and without a `.metadata_never_index` marker. | Hours · 1.8 burst |
| E6-lite | What are the per-file metadata and Git-index slopes at 1, 10 and 25 worktrees of a 100,000-file repo? | Gives the metadata term before spending on the 50 and 200 rungs (about 2.5 million clones, minutes, per [Claude B](#reviewlog)). | Isolated image, free-space delta per rung; both arms. | Hours · isolated image |
| E20 | Can creation publish without ever overwriting an early writer, while keeping Git registration and the caller's final path intact across interruption? | The early-writer exposure in flow 1; also decides D1. | Prototype D1's hidden path: build in an operation-owned directory, then `git worktree move` it into place, publishing without replacing anything. Treat an unexpected occupied destination as a preservation failure. Exercise an editor save and a separately staged change between registration and fill; keep the case and Unicode collision fixtures against Git passing. Also test whether plain Git has the same exposure ([unverified]; *superseded 2026-12-06: it does, [measured] 3 of 3, see [Results 2026-12-06](#results-later)*). | A day · decision D1 |
| E2 | What does "no half-built worktree" mean? Plain Git is also visible mid-fill. | Decides whether S3 is a bug or a mis-specified test. | D1, informed by E20. | Decision · E20 |
| E16 | How fast does convergent update decay sharing? And what does D(t) look like? | The dominant decay mode in a swarm is unmodeled: N worktrees rebase onto the same new `main` and each writes identical changed bytes into private blocks ([Claude B](#reviewlog)). | 10 worktrees, `main` advances 20 commits, all rebase; measure physical growth *without* re-share now and *with* it once E4 passes. Model D(t) separately from edits. State whether N is concurrent or cumulative. | A day · E4 for the second arm |
| E24 | Does space accounting scale? | Each view is compared with every sibling: at 200 views of 100,000 files, about 4 billion path probes ([modeled]). | One device-scoped extent inventory per measurement epoch, reclaim for the selected set, unmapped coverage and external-reference uncertainty exposed; benchmark scan time, memory and foreground slowdown with several repos on one volume. | A day · none |
| E25 | Should re-share hold the worktree's `index.lock` for a batch? | It would make Git writers (checkout, reset, stash) fail fast instead of racing; the cost is a spurious agent error. | Owner call (D10), informed by how often agents hit the lock in E19 and E4. | Decision · E19 |
| E4 | Does the reversible swap lose zero writes against adversarial writers? | The core promise of re-share. If not, sharing is creation-time only. | After E18, E19 and E25: at least 10,000 trials ([PROPOSED]) with randomised grace and CPU load plus the deterministic mapping test; publish the count with the verdict. A count of 200 bounds the loss rate only to about 1.5%. | A day · E18, E19, E25 |
| E5 | Other idle blind spots: a running binary inside the worktree, fd passing, another user's process, a process that opens a file after the scan. | False Yes means swapping under a writer. | The holder scan is the main protection; the size/mtime recheck is a net for fd-based writers only. Test each case; lenient policy only for other users' processes. | Hours · E18 |
| E8 | How fast does sharing decay in a real agent swarm (checkouts, rebases, builds)? | Decides how much re-share is worth versus creation-time sharing only. | A cheap repeated restore trace now; then the pilot on real workflows (6.3), recording duplicated bytes and time since last safe write. | Hours, then a pilot · E4, E16 |
| E10 | Cost of unsupported repos: submodules, filters, sparse, partial clones, cross-volume worktrees. | They get no savings and show as Unmanaged or Missed. | Coverage counts from E0, then from the pilot. | With E0 |
| E9 | Does every launcher actually reach the shim? Codex desktop through the live GUI is unproven. | Coverage must be observed, not assumed. | Per-launcher PATH setup and the Missed detection (2.6); a live GUI check. Sample reach before projecting savings across customers. | Hours · 2.6 |
| E7 | Do APFS snapshots, purgeable space, Time Machine or Spotlight distort the "reclaimed" number? | "You freed 4 GB" must be true. The 12 of 12 agreement was on an image with none of these. | Free-space delta runs with snapshots on; document where it diverges; keep the noise-floor rule meanwhile. | Hours · isolated image |
| E14 | Do backup, sync and indexer tools (Time Machine, iCloud, Dropbox, Spotlight, IDE indexers) treat each clone as a full copy? (Merges the old E11.) | Backup size, upload and index CPU would scale with N even though blocks are shared; local snapshots can hold blocks after a worktree is removed; copies outside the volume de-share silently. [inferred], not measured. | One backup and indexer study on a clone family; `.metadata_never_index` guidance; include `cp -R` and rsync. | A day · none |
| E12 | Ignored-directory dedupe: can the idle re-share path merge byte-identical ignored files after an install, with no build skipped? | Tracked-file sharing does not help dependency-heavy repos. It reverses the non-goal “ignored files stay private” (D7). | Only after writer safety (E4); measure the opportunity first on one pinned npm and one pnpm project with independent installs: physically private and byte-identical bytes, store cost, install peak, retained bytes, scan time. Stop if negligible. | A day · E4, Gate 1 |
| E6 | Metadata, inode and index cost at 50 and 200 worktrees on a large repo. | May cap the useful N, or change what "free" disk means. | Scale ladder (6.4) with the isolated-volume measure, after E6-lite. | Days · E6-lite, Gate 5 |
| U4 | Does the VFS track clear its four-part gate (install without lowering protections, speed within 1.5× / 1.3× of Git, kill-and-restart safety, full conformance)? | Only the VFS can re-share files under live writers. | V.1 is paused on a macOS Network Volumes privacy approval (D5); then V.2 to V.6. | Weeks · D5 |
| U10 | Two journals (file in the Git dir, SQLite table): which one drives recovery? | Recovery must not double-apply or miss an operation. | Proposed answer now: the file journal for shim operations, SQLite mirrors it (E21). | With E21 |

<a id="results-later"></a>

### Results 2026-12-06 (later): what merged and what it showed

Added after the table above; the table text is unchanged except for the marked *superseded* notes. Labels follow the [charter](../swarm-charter.md): [measured] is a committed or PR-recorded run with raw data, [inferred] is reasoning. Evidence files are in `docs/gates/evidence/`; E21 and E22 have PR descriptions and tests, not evidence files, so their entries are PR-recorded.

| ID | Item (PR) | Result |
| --- | --- | --- |
| E13 | Git prune on an offline volume (PR 51) · [e13.md](../gates/evidence/e13.md) | **Verified, Apple Git 2.50.1 only [measured].** `git worktree prune` removes a worktree whose path is missing **at once**. `git gc` removes it only after `gc.worktreePruneExpire` (built-in 3 months, unset by default), counted from the **mtime of the worktree's own `index` file**, not from when the volume went away; so a worktree idle for 3 months before its volume is unmounted is prunable at the first `gc`. `git worktree lock` stops `prune` and `gc` (also `gc --auto` once it runs) and works when the path is already missing. A pruned registration loses its staged index and a detached HEAD, and `git worktree repair` cannot bring it back; branch refs survive. **The lock is not write exclusion:** edits, commits and deleting the directory are allowed; it only guards the registration against prune, remove, move and re-add. **Recommendation [PROPOSED]:** lock worktrees on removable and network volumes, with a `treepool:` reason prefix so Treepool unlocks only its own locks; never overwrite a user lock (a second `lock` fails, so a blind attempt is safe); read lock state from `git worktree list --porcelain`. Not tested: a real SMB or NFS volume ([inferred] from the missing-path cases), other Git versions. The row's earlier "[unverified]" expiry is superseded. |
| E20 | Early-writer overwrite and the D1 prototype (PR 54) · [e20.md](../gates/evidence/e20.md) | **Overwrite closed** (occupied destination is a preservation failure). **Plain Git has the same exposure [measured, 3 of 3].** **Hidden-path prototype:** interruption half met (14 of 14 kill points), latency half **not met** (3,193 ms against the 736 ms Gate 1 line, plain Git 486 ms; in place 3,158 ms; 6 fresh images, loaded host). **Not adopted** under the owner's rule; `Publication::InPlace` stays the default and the prototype is opt-in; S3 relabelled. E2 is answered by this. |
| E21 | File-journal durability and torn tails (PR 45) | **Done, PR-recorded.** Entries flushed with `F_FULLFSYNC` (and directory entries); non-UTF-8 lines are damage; a full volume gives `NoSpace` and truncates its own partial line; an unparsable op record is `Unknown`, never dropped, and keeps a half-built worktree looking busy; `recover` calls a creation complete only on a terminal `Done`, so `register Done` with no `stage Intent` is `needs_attention`; the op record lists the files; the file journal is the authority and SQLite mirrors it by op id (U10 answered; the mirror itself is not built). Tests kill a child with SIGKILL at each of 6 steps, inside and between. **Power loss is [unverified]**: no test cuts power. One free-space underflow in a full-workspace run is on the [FLAKES](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#flakes) list. |
| E22 | Shim signals and process groups (PR 44) | **Done, PR-recorded.** SIGINT and SIGTERM set the cancel token; Git children lead their own process group and get SIGTERM then SIGKILL after 2 s (the group is killed even if the leader exited). Tests: SIGTERM at each of the 22 Git calls of a creation, SIGINT at `checkout-index`, SIGTERM at each of the 6 journal steps, no child alive afterwards, Pending and `PathExists` on retry; passthrough status and output equal real Git. A negative control fails as it should. ~~**Open change request:** `backend.rs` `run_git` still kills only the direct child, so a grandchild under `checkout-index` can outlive a cancel until it delegates to `Git::run` with the cancel option.~~ **Closed 2026-12-09 (issue #561):** `clone/backend.rs` `run_git` now uses the same process group, SIGTERM and 2 s grace as `Git::run`. Its SIGKILL had also stopped `git worktree add` from removing its own half-made worktree, and a grandchild holding the output pipes could keep a cancelled call waiting. The create path is not yet wired into the shipped shim binary. |
| E23 / E3 | Xattr and metadata parity (PR 47) · [e23.md](../gates/evidence/e23.md) | **No `CLONE_NOXATTR` on macOS 26.6.2 [measured]:** no flag bit that `clonefile` accepts strips xattrs (probe of bits 0x00 to 0x80; a canary test runs on every `cargo test`). Other macOS versions [unverified]. **Policy:** compare each staged clone with a Git-style reference file (same directory, `open` flags, live umask); on a mismatch of mode bits, owner, group, BSD flags, xattr names or ACL, remove the clone and return `ModeMismatch`, and Git writes that file. Group and inherited ACL already match with `CLONE_NOOWNERCOPY`; the gaps were mode bits and xattrs. Parity suite **15 of 15** with the xattr case un-ignored. The `xattr` sharing bound changed from `Added::Nothing` to `Added::OneFile` because one file is now left to Git; the comparison itself is unchanged. One policy covers creation and re-share. |
| E26 | Relative `core.hooksPath` (PR 50) · [e26.md](../gates/evidence/e26.md) | **[measured]** Git reads a relative `core.hooksPath` from the **top of the worktree it is invoked in** (not the new worktree); `..` is followed; a file is a hook only if executable after symlinks. The engine now reads the directory on disk in `repo_dir` and every registered worktree and delegates if a `post-checkout` hook would run (over-delegating by design, never skipping). **Husky v9 now delegates** (`Delegate:PostCheckoutHook`); the earlier E0 result that it was Eligible was a defect, not a coverage fact. Unestablished: resolution when invoked inside a bare repository or a `.git` directory (the engine delegates). |
| E0 | Census (PRs 48 and 52) · [e0.md](../gates/evidence/e0.md) | 18 repositories as R1 to R18, aggregates only. The first count was 17 of 18 Eligible; after E26 (R12 and R13 hold an executable `post-checkout` in the generated husky directory) it is **15 of 18 Eligible, an upper bound [inferred]**: the real repositories were not re-run with the corrected engine. LFS forces a whole-request Delegate [measured, synthetic]; no census repository has a transforming attribute. Existing multi-worktree repositories carry 78% to 98% byte-identical tracked data (upper bounds on sharing, [modeled]). |
| E24 | Device-scoped extent inventory (PR 53) · [e24.md](../gates/evidence/e24.md) | Agrees with the independent oracle and a per-block brute force for all 31 selections of a five-owner fixture; predicted reclaim 2,359,296 B against a free-space delta of 2,363,392 B on an isolated image (one run); scan 5.3 s and 20.8 s at 10 and 25 views of 10,000 files against 39 s and 303 s for the pairwise pattern (7× and 15×); unmeasurable files are listed and never counted as zero or private. See the update under *Cost by dimension*. |
| 1.8r / E1 | S3, S4, S5 at 10 worktrees (PR 49) · [1.8r.md](../gates/evidence/1.8r.md) | S4 and S5 **pass 5 of 5** [measured]; rival requests give one winner and typed errors (clone arm 20 of 20 rounds; plain Git had no winner on the same-path race in 18 of 20 rounds); S3 is a "Pending until complete" case; the clone arm is about **6× plain Git** at 2,000 files in the 10-wide burst (winners 5.0×, last agent 6.1×, warm) and disk use about 0.16×. **Plain Git failed one unopposed request in 3 of 15 runs** at 2,000 files, cause unknown (see FLAKES). E1's reconciliation and phase profile are pending. |
| U4 | VFS gate | See [VFS status](#vfs-status). |

<a id="decisions"></a>

## Decided 2026-12-06

The owner decided the items below on 2026-12-06 [S87]; they are also recorded in [brief.md](../brief.md). Each row follows the reviewers' positions, which stay below as the record. Only the owner changes a decision. Evidence labels in earlier sections are unchanged by these decisions.

| # | ID | Owner decision (2026-12-06) | Follow-on items (backlog v2) |
| --- | --- | --- | --- |
| 1 | PR 39 / re-share | PR 39 (1.10 re-share engine) is merged as dormant code. Re-share ships **OFF by default**. The strict idle policy stays the default and Unknown never means Yes. Adoption of existing worktrees that depends on re-share is not available until E4 and E5 resolve. | E4, E5, E18, E19, E25; adoption reworked (item 2.7r) |
| 2 | **D8** | Gate 1 is creation-only numbers with re-share off. S2's idle-disk return is reported separately. The owner accepts this narrower gate. | Gate 1; S2 idle-disk item |
| 3 | **D9** | Before Gate 1, fix three things: file-journal durability and torn-tail tolerance (E21), shim signal handling and process groups (E22), creation publication that cannot overwrite an early writer (E20). | E20, E21, E22 |
| 4 | **D1** (E2) | Prototype the hidden creation path plus `git worktree move`. Adopt it if registration and the final path stay safe across interruption and latency holds. Otherwise relabel S3 as "no worse than plain Git, flagged Pending until complete". | E20 (decision rule inside) |
| 5 | **D4** (E3, E23) | Test `CLONE_NOXATTR`. If parity holds for xattrs, mode, gid and ACL, use it; otherwise Git fills those files. One policy for creation and re-share. | E23 |
| 6 | **D3** | The typed Delegate outcome and an "unmeasurable" slot are a frozen-trait change made at Gate 1, together, before any space number is published. | D3 contract change item |
| 7 | **D5** | The owner grants the Network Volumes privacy approval for V.1. The owner performs this in System Settings; V.1 resumes after the owner confirms. Sandbox-off for V.1 mount commands stays limited as already approved. | V.1 (blocked until the owner confirms) |
| 8 | **D6** | Editor-scan multiple 1.5× with an absolute floor (the floor's value was not yet set when this row was written; **decided 2026-12-06 [S88]: 250 ms**, pass if scan median ≤ max(1.5 × plain Git, plain Git + 250 ms). Q4 (Apple Developer account) and Q5 (sold or bundled) stay open and block only Phase 6 signing and notarization. | V.1; Phase 6 |
| 9 | **D7** (E12) | Tier A in the MVP app. A Tier B spike after Gate 1, conditional on writer safety. No Tier C. | App space screens; E12 (after Gate 1) |
| 10 | **D10** (E25) | Lock the worktree's `index.lock` only for the index-refresh step. Decide whole-batch locking after E19 and E4. | E25 |
| 11 | Gate 1 numbers | Fixed before the run; see [Gate 1](#gate1). | Gate 1 |
| 12 | Census list | The owner will confirm the final census list. The candidates are kept outside Git. **Decided 2026-12-06 [S88]:** the owner confirmed the list may be cloned into disposable temp directories (copies only). | E0 |

**Not decided in the first set of 2026-12-06 decisions (superseded, kept as the record):** D2 (the shim creates in-process or through the daemon) was not in the owner's list. In-process stayed the working assumption and E20 to E22 are its prerequisites either way. The final census list (decision 12) and the V.1 editor-scan floor value were open.

**Decided later on 2026-12-06 [S88], superseding the paragraph above for D2, the floor and the noise floor:** D2, the shim creates worktrees in-process, not through the daemon, with the D9 fixes as prerequisites. V.1 editor-scan absolute floor 250 ms. Reclaim noise floor 64 MiB. The owner also confirmed the census list may be cloned into disposable temp directories (copies only). The final census list (decision 12) is not recorded here.

### Reviewers' positions and the recommendations at the time (kept as the record; superseded by the decisions above)

Each decision shows what the four reviewers said, where they disagree, and the recommendation of this document. These were recommendations for the owner when this was written; the owner's decisions are above. Reviewer short names: [Claude A](#reviewlog) (storage safety, Claude), [Claude B](#reviewlog) (scaling, Claude), [Codex A](#reviewlog) (storage safety, Codex), [Codex B](#reviewlog) (scaling, Codex). A blank means that reviewer did not address it.

| ID | Question and reviewers' answers | Recommendation |
| --- | --- | --- |
| **D1** (E2, E20) | **S3 criterion.** Hidden path then `git worktree move`, or relabel S3? [Claude A](#reviewlog): prefer the hidden path, because a crash then leaves nothing under the visible name. [Claude B](#reviewlog): relabel S3 as "no worse than plain Git, flagged Pending until complete"; plain Git is also visible mid-fill, and the hidden path adds a rename and admin-path risk for no agent benefit. [Codex A](#reviewlog): treat an occupied destination as a preservation failure; build in an operation-owned directory and publish without replacing; the prototype must preserve Git registration and the final path across interruption. [Codex B](#reviewlog): keep final-path publication atomic for external consumers; prototype hidden creation plus Git move; Pending is visible only to cooperating readers. | **Disagreement:** three of four lean to the hidden path, one to relabelling. **Prototype the hidden path first (E20)**; fall back to [Claude B](#reviewlog)'s relabelling only if the prototype fails on registration, hooks or crash recovery. The prototype also answers the early-writer exposure. |
| **D2** | **Shim creates in-process or via the daemon.** [Claude B](#reviewlog): in-process; keep it daemon-optional and budget shim start-up latency. [Codex B](#reviewlog): in-process with explicit enrollment, pause and per-volume admission state; pass through on unknown enrollment and honour explicit limits. [Claude A](#reviewlog): implies in-process but requires signal handling and durable journals first. | In-process, with D9 as prerequisite and per-volume admission state as [Codex B](#reviewlog) describes. **Decided 2026-12-06 [S88].** |
| **D3** | **Typed Delegate outcome and an "unmeasurable" slot in the frozen trait: now or after Gate 1?** [Claude B](#reviewlog): at Gate 1; it is a frozen-trait change request. [Codex B](#reviewlog): request them through the frozen-contract process before publishing space numbers. | At Gate 1, together, and before any space number is published. The two answers are compatible. |
| **D4** (E3, E23) | **Extended attributes on clones.** [Claude B](#reviewlog): pass `CLONE_NOXATTR` to `clonefile` instead of stripping; verify no xattrs and no data blocks. [Codex B](#reviewlog): let Git fill xattr-bearing files until stripping shows parity. [Codex A](#reviewlog): compare full mode, group, inherited ACL and xattrs against plain Git; let Git materialize any file whose metadata cannot be matched. [Claude A](#reviewlog): decide once and apply to creation and re-share. | **Test the flag first (E23)**; if parity holds for xattrs, mode, gid and ACL, use it; otherwise Git fills those files. One policy for both paths. The flag's behaviour is [unverified]. |
| **D5** | **Grant the Network Volumes privacy approval so V.1 can measure, or park Track V.** [Claude B](#reviewlog): grant; it is measurement-only and reversible, and Track V does not block Track 1. [Codex B](#reviewlog): permit it if the owner wants the parallel comparison. | Grant. (The label "D5" in the previous revision's decay table meant re-share; that collision is removed.) |
| **D6** | **Editor-scan multiple for the VFS gate (provisional 1.5×); Apple Developer account and bundling (Q4, Q5).** [Claude B](#reviewlog): confirm 1.5× and add an absolute floor so a tiny Git baseline cannot make the ratio meaningless. [Codex B](#reviewlog): confirm 1.5× before V.1; defer signing and bundling to the distribution decision. | Confirm 1.5× with an absolute floor (value was [PROPOSED]; **decided 2026-12-06 [S88]: 250 ms**). Defer Q4 and Q5. |
| **D7** (E12) | **Allow ignored-file dedupe (tiers B and C).** [Claude B](#reviewlog): A now, a B spike after Gate 1, C only if B pays; tell users B does not reduce peak disk or install time. [Codex B](#reviewlog): approve measured Tier A; condition B on a private duplicate volume and writer safety; decline C. | A now. A B spike after Gate 1, conditional on writer safety (E4). Decline C for the MVP. Say in the app that B does not cut peak disk or install time. |
| **D8** (new) | **Gate 1 scope.** [Claude A](#reviewlog): proceed on the creation path only; report creation-time sharing and decay separately; re-share off by default. [Claude B](#reviewlog): Gate 1 as written cannot falsify the value; add numeric lines. [Codex A](#reviewlog): collect creation-only numbers on disposable fixtures with exclusive access to each destination; hold Gate 1 approval; any narrower gate needs an explicit owner decision. [Codex B](#reviewlog): run the ten-worktree creation experiment, keep Gate 1 open; a creation-only exception needs an explicit owner decision. | Gate 1 = creation-only numbers with re-share off by default; S2's idle-disk return reported separately; **the owner explicitly accepts the narrower gate**, since the written gate requires S1 to S6 and S8 (backlog lines 208 to 224). Numeric pass lines as proposed above. |
| **D9** (new) | **Fix before Gate 1.** [Claude A](#reviewlog): journal durability and shim signal handling, and decide D1. [Codex A](#reviewlog): durable terminal records and per-file identity pairs; stop an early writer's file being overwritten; demonstrate S8 restart recovery. [Codex B](#reviewlog): S8 restart twice. | Three fixes before the run: file-journal durability (E21), shim signal handling and process groups (E22), creation publication that cannot overwrite an early writer (E20). |
| **D10** (new, E25) | **Should a re-share batch hold the worktree's `index.lock`?** [Claude A](#reviewlog): raised it as an owner call; Git writers would fail fast rather than race, at the cost of a spurious agent error. The other reviewers did not address it. | No evidence yet. Lean ([inferred]): take the lock only for the index-refresh step and skip any worktree whose `index.lock` exists; decide on whole-batch locking after E19 and E4 show how often it would bite. |

<a id="vfs-status"></a>

## VFS status (Track V), 2026-12-06 (later)

> **Parked, not scheduled (owner, 2026-12-08, [brief](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#192](https://github.com/dills122/tadpole/issues/192)).** Track V and Gate 2 have no scheduled work. The status below is the 2026-12-06 record.

Added 2026-12-06; earlier mentions of Track V in this document ("experiment, paused", U4) are superseded by this section and stay as written. Sources: the committed [V.1 results](../gates/vfs-v1.md) and [vfs/DIAGNOSIS.md](../../vfs/DIAGNOSIS.md); the diagnose run [S91] (raw files outside Git, so [measured] by that run but not re-checkable from the repository); two independent final reviews [S90]; the owner's approval of the corrected plan [S89], recorded in the [brief](../brief.md#2026-12-06-v1-corrected-run-plan-and-decision-rule). Reviewer figures are labelled as theirs.

### Where V.1 stands

| Step | Result |
| --- | --- |
| V.1 first run (PR 42 server, PR 43 write-up) | **Aborted by the owner and not a valid measurement** [measured, committed]. Only `git status` ran: 121.3 s median (S) and 118.9 s (C) against 0.253 s and 0.072 s for plain Git, ratios 479.6× and 1,651.5×, with **210 failures, all "status not clean"**: every file in every NFS view was reported modified in all 21 passes. Build and editor scan never ran. Nothing shows whether NFS loopback can meet the targets. |
| Diagnosis (PR 46) | **Two defects in our stack, both measured in-process:** (1) the server cached open files and hit the default descriptor limit of 256, so reads failed with an I/O error (a low-limit test failed 335 of 400 reads before the fix and 0 after; the first run's failure point, the 237th file of view 0, matches); (2) `nfsserve` 0.11.0's transaction tracker swept the last 60 s of transactions on every request under one lock, 241 to 253 µs CPU per operation with ten connections against 43 to 60 µs patched. The soft limit is now raised and the tracker patched in a vendored copy. |
| `--diagnose` run | One view, no concurrency, two `git status` calls [measured, [S91]]: **0.89 s, then 0.04 s**, both rc 0, no output, no stderr, no timeout. The server's descriptor limit went **256 to 10,240**; file-open failures 0; the only error was 29 NOENT lookups. Git's trace2 shows about 0.753 s refreshing 4,324 entries and writing the index in the first call. The first pass is slow because the index came from `read-tree` (no stat data) and Git rehashes every file; the second is fast because the stat data was reused. `nfsstat -c` deltas over both calls: 13,172 requests (Access +4,371, Read +4,315, Lookup +4,421, ReaddirPlus +46, Readlink +10, Getattr +4). Single-view warm status is about 1.6× plain Git (40 ms against about 25 ms per view from a different run, rounded to 10 ms, n = 1) [reviewer-inferred]: borderline against 1.5×, neither a pass nor a defensible miss. |
| Not yet measured | Ten views, concurrency (mode C), scan, build, mount time, cold-client and cache-expiry costs. **No corrected-run number exists.** |

### What the two final reviews concluded

Both reviews (a Claude Opus reviewer and a Codex reviewer, each without the other's files) reached the same direction [S90]:

- **Keep NFS loopback provisionally.** The 480 to 1,650× of the first run was implementation, not an intrinsic limit; implementation defects dominate (both reviewers). FSKit stays the fallback.
- **Own the `nfsserve` fork** rather than waiting on upstream: the vendor tree is where the protocol-layer fixes belong. Vendoring is acceptable only as a maintained fork (upstream provenance, a diff check, a security owner, an upstream issue).
- **Defer V.2 (writes)** until a corrected V.1 run and a restart-identity spike are in. Do not bolt writes onto permanent attribute and listing caches.
- **Investment:** one worker for about 2 engineer days (the corrected run with the harness, tracker and descriptor fixes first, plus a restart-identity spike); Track 1 keeps about 80 to 90% of engineering.
- **Confidence (reviewer opinion, not measurement):** one reviewer put 70% on warm status within 2×, 35% on all three targets as written and 30% on clearing the whole promotion gate, and would switch to FSKit if warm status in S mode is above 2.5× or restart-stable handles prove impossible with the macOS client. The other put moderate confidence on a small maintained fork supporting the next read-only experiment and low confidence on all fixed thresholds passing.
- **The single result that would change the plan:** warm `git status` in C mode on the corrected run. At or below 1.5× with zero failures: raise investment. Above 2.5×: park Track V behind FSKit.

**Remaining blockers the reviews name** (all open, none touched by the diagnosis):

| Blocker | What is wrong |
| --- | --- |
| Local-user isolation | The export name is a shared secret published through the EXPORT call and embedded in handles; AUTH_NULL is accepted; ACCESS grants READ. Loopback binding and a private ready file are not enough. Needs a client-compatible authentication boundary and a two-account raw-RPC rejection test. Required before private data, and by the owner's local-user rule (Q7). |
| Restart-stable handles | Handles embed a random secret and the endpoint is a random port; the server dies with its parent. Needs persistent logical file ids and handles that resolve cold. This is the likely failure of gate test 3 (kill and restart). |
| Retry semantics | The tracker still silently drops duplicate requests (in-progress and completed) instead of replaying cached replies; in-progress entries never expire; memory is unbounded. A lost reply stays unanswered and, after expiry, a mutating request may run twice. Needs a bounded duplicate-request cache and tests for a dropped response, reconnect and xid reuse before any write. |
| READDIR cookies | READDIR discards its cookie; READDIRPLUS cookies equal file ids, so hard links resume at the first occurrence; small reply budgets subtract unchecked. Latent for V.1, wrong for large directories. |

Also listed by the reviews: ACCESS masks EXECUTE and PATHCONF reports case-sensitive; `st_dev` is ignored; unbounded request allocations; path re-resolution follows symlinks; per-view duplication of nodes and descriptors; the fd fix is correct for the observed failure but maps EMFILE to a generic I/O error, closes evicted files under a lock and keys per (view, file). The diagnosis write-ups overclaimed in places (a READDIRPLUS floor of 49 to 123 ms contradicted by Git's own trace2, which shows `read_directory` at 27 ms; "20,777 operations" is a stale snapshot of internal calls, the real RPC count being 13,172; `TimedOut 1120` is a since-boot counter, not attributed). Those corrections are part 1 of the approved plan.

### The approved corrected run

Owner-approved 2026-12-06 [S89]: fixes first (harness validity, tracker, descriptors, honest docs, CI only if cheap), then a corrected full run by the owner in Terminal with hard deadlines, futility stops and informational arms. **Targets unchanged. Decision rule, fixed before the run:** all three targets met in both modes with zero correctness failures and complete telemetry means a bounded V.2 durability prototype (a handle scheme plus an in-process kill and restart test), not promotion; anything else parks Track V behind FSKit. Full plan in the [brief](../brief.md#2026-12-06-v1-corrected-run-plan-and-decision-rule). Predictions (not measurements): warm status 1.3 to 2.0× (S) and 1.5 to 3× (C), scan 1.3 to 8× (the likeliest miss), build 1.0 to 1.5×. The macOS client sent one ACCESS per first open and almost no GETATTR in the diagnose run, which is why a warm scan may cost few RPCs; that is a reviewer inference, not yet tested.

## Where the build stands

**Update 2026-12-08 (docs triage, main at `607f9db`).** Merged since the updates below, in the order they matter to this document: the shim creates through the clone backend (1.6b #73, SHIM-1 #100, SHIM-2 #140 for `-b <new> <path> <remote-tracking ref>`) and fails open when its pin is lost (SHIM-3 #157); crash recovery of creations (1.11 #58); daemon reconcile, spool reader and managed coverage (DAEMON-1 #101); measured space (SPACE-1 #98); removal, cleanup, recovery and collection wired (WIRE-1 #131); Gate 1 run (#95) and its line 4 follow-ups ([G1b](../gates/gate-1b.md), [G1c](../gates/gate-1c.md), [G1d](../gates/gate-1d.md), [G1e](../gates/gate-1e.md)). Gate 1 as written does not pass: line 2 and line 4 are misses, accepted by the owner for the pilot ([gate-1.md](../gates/gate-1.md)). Where the earlier updates below say the shim is unwired, recovery is open, or Gate 1 is not run, this paragraph supersedes them; the older text is kept. The current user-facing state is [alpha.md](../alpha.md).

**Update 2026-12-06 (later, main at `37c270e`).** Merged since the update below: E0 and E26 (PRs 48, 50, 52), 1.8r (PR 49), E21 (PR 45), E22 (PR 44), E23 (PR 47), E13 (PR 51), E24 (PR 53), E20 (PR 54), the V.1 passthrough server (PR 42), its results write-up (PR 43) and the diagnosis (PR 46). The "still unmerged: the 1.8 harness and the V.1 server branch" sentence below is superseded: both are merged. **Pre-Gate-1 fixes D9 (E20, E21, E22) are all merged.** Still open before Gate 1: E1, E15, E17, E6-lite, 1.7b, 1.11, 1.12, D3c and G1. Results are in [Results 2026-12-06 (later)](#results-later); VFS in [VFS status](#vfs-status). Open items and their order: [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#1-status-of-every-v1-item).

**Update 2026-12-06 (main at `ebb65d0`).** Main now also has the reversible re-share engine, **merged as dormant code and off by default** (PR 39, 1.10). The final-protocol stress run the worker reported was 150 trials: attempted 150, acknowledged 150, lost 0, shared 41, swap-backs 37, kept-copy 72, conflicts 0, NotIdle 5; the mmap regression passes, reliably only for processes libproc can describe; the strict default returns `Skipped(IdleUnknown)` on a stock Mac ([worker-reported], not independently re-run). Still unmerged: the 1.8 swarm harness (`origin/ao/swarm-conformance/swarm-s3-s5`, WIP commit `f51f4d5`) and the V.1 passthrough server branch. 1.11 (recovery) and 1.12 (the S6 build scenario) are open. The next steps are in [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md).

**Next, in this order (decided 2026-12-06 where it matches the decisions above):** the cheap checks and the three pre-Gate-1 fixes (E13, E23, E1, E22, E21, E20 prototype), the census (E0) and the latency and disk measurements that do not wait for S3 (E17, E15, E6-lite); then recovery (1.11), the S6 build scenario (1.12), the 1.8 rework, the D3 contract change and Gate 1 against the fixed pass lines. Daemon reconcile, coverage reporting, space accounting, cleanup and removal follow once Gate 1 confirms the storage story. Adoption of existing worktrees is unavailable while re-share is off; detect, report Missed and retry quietly ship instead.

**Earlier text (revision 3 as first written; the re-share paragraph is superseded by the update above):**

> **On main:** foundation, the clone backend's create path (PR 34), registry, RPC skeleton, enrollment (PR 35), shim seam, idle detector and policy (PR 37), app shell with two views, and the test harness including the parity suite (PR 38): the clone arm equals plain Git at every step for S1, S2 and 14 of 15 parity cases ([measured]), with the xattr case ignored as a known gap and S2's idle-disk return ignored until re-share. The physical measure and isolated-volume tooling (PRs 13 and 36) are merged.
>
> **Not ready: reversible re-share (1.10).** Two unmerged branches. The first (`origin/ao/clone-backend/reshare`, WIP commit `e58ec57`) failed 13 of 23 non-stress tests and shared nothing in a reviewer's stress run on macOS 26 ([reviewer-measured]). The second (`origin/ao/clone-backend/reshare-swap`) adds a mapping-aware holder scan and fixes the ctime compare on paper; the worker's trial numbers are [pending]. Whether re-share ships is conditional on the mmap case and on D8.
>
> **Unmerged and unreviewed:** the 1.8 swarm harness with S3, S4 and S5 traces (`origin/ao/swarm-conformance/swarm-s3-s5`, WIP commit `f51f4d5`). Its numbers, including the creation-latency figure, are not reviewed.

*Caption:* Scale numbers above come from fixtures and a single machine (macOS 26.6.2, Apple Silicon, per the PR 13 record). The creation-speed figure is from an unmerged branch and has not been independently reviewed. Reviewer experiments are labelled as such and were not repeated by this revision's author. Anything this revision did not check against the repo or a PR is marked [unverified] where it appears.

<a id="reviewlog"></a>

## Appendix: Review log

Four independent reviews of the previous revision (revision 2) were read in full. Two reviewers (Claude, Codex) each took two lenses: A, storage correctness and safety; B, scaling, measurement honesty and product feasibility. The four review files were reviewer artifacts kept outside Git and are **not committed**; their key findings are kept in this log and in the sections that cite them. Where this document cites a reviewer by name, it means the entry below.

**[Claude A](#reviewlog), Claude, lens A.** Verdict: sound for creation-time sharing; Gate 1 can proceed on the create path only; the re-share path is not ready for any real-number gate. Ran the unmerged 1.10 WIP branch in a `/tmp` export. Top findings: a closed-fd `mmap` writer loses data and `Shared` is reported (blocker); the WIP branch cannot succeed on a stock macOS 26 because the holder scan is never complete and `swap_back` compares ctime (blocker for Gate 1 if it includes re-share); the kept original sits inside the worktree, visible to Git, for a whole batch; no index refresh after re-share; the file journal is not durable or tear-tolerant; the shim has no signal handling; attribute fidelity differs between creation and re-share.

**[Claude B](#reviewlog), Claude, lens B.** Verdict: sound enough to build toward Gate 1, not sound enough to treat Gate 1 as the go or no-go it is described as. Read the 1.10 and 1.8 code, did not run tests. Top findings: Gate 1 has no numeric pass lines and so cannot falsify the value proposition; the 6× creation figure has no committed source and contradicts the spike data; the "exactly" and 79.2% anchors are overstated and not comparable to the chart; the convergent-update decay mode is unmodeled; eligibility is all-or-nothing and LFS and JavaScript coverage may be near zero; "measured reclaim" is not obtainable on a live volume without a noise floor.

**[Codex A](#reviewlog), Codex, lens A.** Verdict: collect creation-only numbers on disposable APFS fixtures with exclusive access to each destination, hold Gate 1 approval, and leave automatic re-share disabled. Source reading only, no trials run. Top findings: a writable shared mapping survives the last check (blocker); an early writer's file or staged index can be overwritten during creation because an occupied name falls through to `checkout-index -f` (blocker); the retained original is ordinary worktree data; a completed step can masquerade as a completed operation and the journal has no durability barrier; a correct blob hash does not establish checkout metadata parity; rebuilding the registry needs externally supplied repository roots; E13 should test Git's pruning with the common directory mounted.

**[Codex B](#reviewlog), Codex, lens B.** Verdict: proceed with the ten-worktree creation experiment; Gate 1 remains open. No new trials run. Top findings: the model's denominators differ between arms and need D (actual private allocation), the primary checkout and common data; space accounting is quadratic in views; creation-time numbers pool failed rival requests and time backend calls, so they are not successful-agent startup times; dependency tiers need logical versus physical sizes and a private-duplicate measurement before Tier B; PR 13's 12 of 12 result used four files with zero overhead.

**Where the reviewers agree** (attributions are exact; no single point was raised by all four unless it says so).

- **The closed-fd mapping is a blind spot.** All four name it. [Claude A](#reviewlog), [Codex A](#reviewlog) and [Codex B](#reviewlog) call it a blocker for re-share; [Claude B](#reviewlog) lists it among stated blind spots and asks for the case as a tested expected failure.
- **Creation-time sharing is the sound part:** [Claude A](#reviewlog), [Codex A](#reviewlog), [Codex B](#reviewlog) and, in its verdict, [Claude B](#reviewlog).
- **The 17.8 s versus 2.9 s figure is unsupported:** [Claude B](#reviewlog) and [Codex B](#reviewlog) say so at length; [Claude A](#reviewlog) lists it as unverified.
- **The "12 of 12, exactly" wording is unsupported as written:** [Claude B](#reviewlog) and [Codex B](#reviewlog) (who read the evidence differently, below); [Claude A](#reviewlog) could not find the figure.
- **Gate 1 needs a recorded scope decision and numeric targets:** [Claude B](#reviewlog), [Codex A](#reviewlog) and [Codex B](#reviewlog); [Claude A](#reviewlog) accepts a creation-only Gate 1 with the fixes below.
- **The journal and shim crash behaviour should be fixed before the burst:** [Claude A](#reviewlog) and [Codex A](#reviewlog); [Codex B](#reviewlog) asks for S8 restart-twice evidence.
- **The kept original sits in the worktree where Git can see it:** [Claude A](#reviewlog) and [Codex A](#reviewlog); [Claude B](#reviewlog) raises conflict copies as untracked junk and swap-dirtied stat data. The missing index refresh is [Claude A](#reviewlog)'s finding, with [Claude B](#reviewlog)'s related status-cost concern.

**Unresolved disagreements.**

- **D1.** Hidden path (three reviewers lean to it, differing on why) versus relabelling S3 ([Claude B](#reviewlog)). Settled only by the E20 prototype.
- **Is Gate 1 meaningful with creation only?** [Claude A](#reviewlog) says proceed on the create path; [Codex A](#reviewlog) and [Codex B](#reviewlog) say collect the numbers but hold approval; [Claude B](#reviewlog) says the gate cannot falsify anything without numeric lines. The owner decides (D8).
- **The 12 of 12 reading.** [Claude B](#reviewlog) read it as a bound with no record; [Codex B](#reviewlog) read it as four files with zero overhead. Both are partly right (PR 13: equality on a four-file fixture, a bound in the test, a per-file overhead on many-file fixtures).
- **16 KiB.** Both Claude reviewers called it only a code comment; PR 13's description reports the measurement and two tests assert page-rounded growth. It stays host-specific and unrecorded.
- **D3 timing** and **whether C is declined or "only if B pays"**: compatible in practice; recommendation given.

**What changed in this revision, in response.** Wrong or overstated claims fixed: the 12 of 12 wording, the 6× figure (demoted), the 79.2% and 18.6% anchors (restated with real inputs), "no writer exists yet", "Skipped or Failed leaves the original untouched", "Nothing is lost", the d5 "not attempted" node, the 16 KiB claim (labelled), the staging directory name, the D5 label collision, "−0%" versus "−0.5%" (the chart now has no such rounding row; percentages under 1% print one decimal), the holder scan's role and its macOS 26 failure, and the missing index refresh. Re-share status rewritten with the reviewer experiments and a clearly marked pending line. New: Gate 1 proposed pass lines; experiments E0, E6-lite, E15 to E25 and a cheapest-first order; a corrected scaling model, noise-floor rule and three-number display; decisions D1 to D7 with the reviewers' answers side by side and new D8 to D10; revised build status and nav.

**Adopted as labelled proposals rather than decisions:** [Claude B](#reviewlog)'s 64 MiB noise floor, 1.5× latency multiple and 10,000-trial count, and the ten-worktree numeric lines. **Not adopted, or adopted only in part.**

- [Claude A](#reviewlog)'s proposal to swap against a temp under `<common>/treepool/swap/` is listed as a proposed fix, not a design: cross-directory `RENAME_SWAP` on one APFS volume is unverified and needs a probe first.
- [Claude B](#reviewlog)'s "Gate 1 fails if either line misses" is presented as a proposal with its numbers [PROPOSED], because the repo's rule is that the owner fixes numeric targets before a run, and the brief's own targets are marked exploratory.
- [Claude B](#reviewlog)'s suggestion to clone the rest and let Git write transforming paths is kept as a conditional follow-up to E0, not a change now.
- [Claude B](#reviewlog)'s D1 answer (relabel S3) is shown but not recommended first; three reviewers pointed to the hidden path.
- Re-share claims that rest on the reviewers' experiments were not repeated. Specifically, the lost-write counts, the 13 of 23 failures and the 300-trial run are quoted from [Claude A](#reviewlog) and labelled as such.
- Where the task brief's summary differed from a review file (the mapping experiment counts), the review file was followed and the difference stated.

### Reviewer artifacts (not committed)

The four reviews were written as `review.md` files in per-review artifact directories of the orchestrating app, outside this repository. They are not in Git and have no stable link. Each reviewer's verdict and top findings are in the entries above, and the positions on each owner decision are in [Decided 2026-12-06](#decisions). The reviewers ran against `origin/main` at `abaab30`, the 1.10 WIP commit `e58ec57` and the 1.8 WIP commit `f51f4d5`.

### Update 2026-12-06: what the owner decided and what changed

The owner's decisions of 2026-12-06 [S87] are in [Decided 2026-12-06](#decisions). In short: re-share is merged dormant and off by default; Gate 1 is creation-only with the numbers fixed; three fixes come first; the D1 prototype has a decision rule; the D3 contract change happens at Gate 1; V.1 resumes after the owner confirms the Network Volumes approval. Reviewer proposals the owner did not adopt as pass lines (the burst line and "peak clone ≤ peak Git") remain proposals.

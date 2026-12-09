# 03 · Eligibility

**In plain words.** Before Tadpole builds anything it asks one question: "can this worktree be made from file clones and still end up exactly as plain Git would have made it?" If the repository has anything Tadpole cannot reproduce (submodules, files rewritten on checkout, sparse checkout, some hooks), the answer is no, nothing is touched, and plain Git does the whole job. The answer is a typed reason, not free text, so the app and tests can count why sharing was missed.

## Purpose

Decide, as a pure function, whether a creation request may use the clone flow, and gather the facts to decide with. Every doubt is a `Delegate`. A delegation changes nothing: no worktree, no branch, no journal entry, no staging.

## Where the code lives

- `crates/core/src/clone/eligibility.rs`: `decide`, `gather_facts`, `RepoFacts`, `AddFlags`, `CloneEntry`, `FileMode`, `ConfigTransform`, `DelegateReason` (payload-carrying, with `kind()` to the frozen payload-free enum), `Decision`.
- `crates/core/src/types.rs`: the frozen payload-free `DelegateReason` (17 variants) that crosses the storage contract and the wire; `CreateOutcome::Delegate(reason)` is `#[must_use]`.
- `crates/core/src/clone/probe.rs`: the volume probe (`probe`, `probe_same_volume`), the other half of "can we clone here".
- `crates/core/src/git/` (`attr.rs`, `config.rs`, `tree.rs`, `worktree.rs`, `rev.rs`, `command.rs`): the typed Git wrappers that read the facts.
- `crates/core/src/clone/post_checkout.rs`: lets the caller take over the `post-checkout` hook so it need not delegate.

## Technology and patterns

- **Pure decision, separate fact gathering.** `decide(req, &RepoFacts)` has no I/O and is unit-tested with hand-built facts. `gather_facts` is the only function that reads the repository, through the Git inspector. This split lets the conformance suite and the census tool run the same decision over many real repositories without creating anything.
- **First matching reason wins, in declaration order**, so the reason reported is stable.
- **Facts come from Git, not from guesses.** The tree is `git ls-tree` of the target commit; attributes come from `git check-attr` against that commit's tree (`AttrSource::Tree`), so uncommitted `.gitattributes` edits do not fool it; config is Git's effective config.
- **Typed, payload-free wire reasons.** The core `DelegateReason` of the eligibility module keeps counts (how many submodules) for the census; `.kind()` maps to the frozen enum that is counted by the daemon and shown in the app as a coverage reason.
- **Over-delegate, never under-delegate.** Where a fact is unknowable (hooks directory unreadable, partial-clone marker), the answer is "delegate".

## The decision, in order

`decide` returns the first of these that applies; otherwise `Decision::Eligible { clone_set }`.

| # | Check | Reason |
|---|---|---|
| 1 | request's commit differs from the facts' commit | `StaleFacts` |
| 2 | `--force` | `ForceFlag` |
| 3 | `-B` | `ResetBranchFlag` |
| 4 | `--orphan` | `OrphanFlag` |
| 5 | `--no-checkout` | `NoCheckoutFlag` |
| 6 | `core.sparseCheckout` is true | `SparseCheckout` |
| 7 | partial clone: `extensions.partialclone`, `remote.*.partialclonefilter`, `remote.*.promisor`, or a `.promisor` pack file | `PartialClone` |
| 8 | any gitlink (submodule) in the tree | `Submodules { count }` |
| 9 | any file whose checkout writes different bytes than the blob (see below) | `TransformingAttributes { paths }` |
| 10 | `core.autocrlf=true`, `core.eol=crlf`, or `core.filemode=false` | `TransformingConfig(kind)` |
| 11 | an enabled `post-checkout` hook, unless the caller runs it | `PostCheckoutHook` |
| 12 | hooks directory unreadable or unresolvable, unless the caller runs `post-checkout` | `HooksUnresolved` |

In the clone path (`CloneBackend::create`) these further delegations come from the engine itself: `FactsUnavailable` (facts could not be read), `StartPointMoved` (the typed start point no longer names the resolved commit), `NoSource` (no other checkout of this repository to clone from), `VolumeUnsupported` (not APFS, or `clonefile` unsupported), `VolumeUnknown` (could not classify).

### What counts as "transformed on checkout"

`PathAttrs::transforms` is true for a file with a `filter` driver, `ident`, a `working-tree-encoding`, or an `eol` other than `lf` unless `-text` marks it binary. `text`, `text=auto` and `eol=lf` are **not** transforms (they only normalize on the way in), which keeps the very common `* text=auto` eligible. `core.filemode=false` is refused because Git would then ignore the executable bit that a clone keeps.

### The clone set

Regular files only, mode `100644` or `100755`, sorted by path, each with the blob id the clone must match (`CloneEntry { path, mode, blob }`). Symlinks are left for Git to write. Everything not in the clone set is written by Git's own `checkout-index` later (piece 04).

### Hooks

`enabled_hooks` reads, from disk, the hooks directory Git would use: the shared `<common>/hooks` when `core.hooksPath` is unset; the absolute or `~/` path; or, for a **relative** `core.hooksPath`, the path under the top of the worktree Git is invoked in. That relative case is [measured] (`docs/gates/evidence/e26.md`, Apple Git 2.50.1): Git resolves it from the invoking worktree, not the new one. Because a request does not say which worktree it was invoked from, every registered worktree directory that exists is read and a hook found in any counts. This can over-delegate (a hook that exists only in another worktree) and never skips a hook Git would run. A hook is "enabled" if it is an executable regular file, not `*.sample`; a dangling link is not.

Why this matters: the clone flow registers with `git worktree add --no-checkout`, and Git skips `post-checkout` then. By default such a repository is therefore handed to plain Git. The shim opts in to **run the hook itself** (`CreateOptions::caller_runs_post_checkout`, `RepoFacts::post_checkout_by_caller`): it first asks `post_checkout::resolve` which file Git would run (`HookLookup::{Absent, Found, Unknown}`), delegates on `Unknown`, and after a successful creation calls `post_checkout::run`. Design: [git-hooks](../design/git-hooks.md).

## Inputs, outputs and neighbours

| Who | Role |
|---|---|
| Caller: `CloneBackend::create` (piece 04) | passes `CreateRequest` and `CreateOptions` (add flags, start point, `-c` config, cancel token, `caller_runs_post_checkout`) |
| Caller: the shim handler (piece 02) | adds its own earlier declines (marker, bare, tracking wording) before this runs |
| Caller: `crates/conformance` census tests | run `gather_facts` and `decide` over disposable clones of real repositories to count delegation reasons |
| Calls | `Git::ls_tree`, `check_attr`, `effective_config`, `repo_paths`, `worktree_list` (read-only, `--no-optional-locks`, scrubbed environment) |
| Returns | `Decision::Eligible { clone_set }` or `Decision::Delegate { reason }` |

## Key data structures

`RepoFacts` (commit, add flags, files, submodules, transforming paths, config transforms, sparse, partial, enabled hooks, `hooks_unresolved`, `post_checkout_by_caller`), `AddFlags { force, reset_branch, orphan, no_checkout }`, `CloneEntry`, `ConfigTransform::{AutoCrlf, EolCrlf, FileModeIgnored}`, `Decision`, and the frozen `types::DelegateReason` and `types::CreateOutcome`.

## The decision as a flow

```mermaid
flowchart TD
  req["CreateRequest and AddFlags"] --> facts["gather_facts<br/>ls-tree, check-attr,<br/>config, hooks"]
  facts -- "Git error" --> d0["Delegate FactsUnavailable"]
  facts --> flags{"force, -B, orphan,<br/>no-checkout?"}
  flags -- "yes" --> d1["Delegate flag reason"]
  flags -- "no" --> shape{"sparse, partial clone,<br/>submodules?"}
  shape -- "yes" --> d2["Delegate repository shape"]
  shape -- "no" --> xform{"files or config<br/>transform checkout?"}
  xform -- "yes" --> d3["Delegate Transforming..."]
  xform -- "no" --> hook{"post-checkout hook<br/>and caller does not run it,<br/>or hooks unknown?"}
  hook -- "yes" --> d4["Delegate hook reason"]
  hook -- "no" --> vol{"Volume APFS and<br/>clonefile works?<br/>a source checkout exists?"}
  vol -- "no" --> d5["Delegate Volume or NoSource"]
  vol -- "yes" --> ok["Eligible: clone_set"]
```

## Failure behaviour

- Any Git error while gathering facts is `Delegate(FactsUnavailable)`.
- The volume probe distinguishes `Unsupported`, `Unknown` (could not run the test: read-only volume, no space, permissions) and `Err(VolumeOffline)` (path missing or unmounted). The first two delegate. `VolumeOffline` is returned as an error that the shim treats as "nothing changed" and passes through; it is never read as "the worktree is gone" and never causes a prune or removal.
- The facts could be stale by the time the lock is taken; the engine re-checks branch and path under the lock (piece 04), and `StartPointMoved` covers a moved ref.

## Not built yet

- Sparse checkout, partial clone, submodules, filters and CRLF conversion are not supported by the clone flow and are not planned for the first release; they are delegated, and the census (`crates/conformance/tests/corpus_census.rs`) measures how often that happens on real repositories.
- Case-only and Unicode-normalization collisions inside a tree are not delegated here; they are handled during staging (piece 04).

## Evidence

[E26 hooks path](../gates/evidence/e26.md), [E23 metadata parity](../gates/evidence/e23.md), [corpus census](../gates/evidence/corpus.md).

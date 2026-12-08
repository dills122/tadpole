# R1 change request: rename treepool to Tadpole

**Status: DRAFT for owner approval, 2026-12-07. Nothing here is applied. This PR changes no code, no schema and no golden file.**

Backlog v2 item R1 ([R1](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-rename-to-tadpole-after-gate-1-and-the-availability-check), [R1 reorder](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-reorder-2026-12-07), BRAND-R1). Charter [section 4, rule 4](../swarm-charter.md): frozen files change only through a change request the owner approves in writing; the D3c request ([d3c-change-request.md](../gates/evidence/d3c-change-request.md), approved as written, [brief](../brief.md#2026-12-06-d3c-change-request-approved-as-written)) is the model. The owner decided the full rename on 2026-12-07 (product, app, CLI, crates, binaries, protocol, on-disk state, bundle); R1 runs **alone, just before packaging 6.1a**. The name risk is already accepted in writing ([naming.md](../naming.md#1-the-decision), [brief](../brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk)). This request does not reopen it.

Labels: [measured] = a grep or file read on commit `238ed7e` (this worktree, 2026-12-07), [inferred] = reasoned from that code, [unverified] = not checked, [PROPOSED] = my recommendation, not a decision.

## 0. Owner approves (one page)

Reply "approve", or list the numbers to change. Every default below is [PROPOSED].

- [ ] **A. Frozen files.** Approve section 1: `api/schema.json` (7 places) and 20 files in `api/golden/`, regenerated from the schema, not hand-edited. `crates/core/src/backend.rs` and `types.rs` need **no** change (0 case-insensitive matches for "treepool" [measured]).
- [ ] **B. Wire string.** Envelope key `"treepool"` becomes `"tadpole"`, value `"treepool/0"` becomes `"tadpole/0"`. **Version number stays 0**, no bump. Confirm no external client of `treepool/0` exists (same statement as D3c [S92](../sources.md); this repo cannot check it). A client that still sends the old key gets the existing unsupported-version error and nothing is mutated.
- [ ] **C. CLI binary name.** `tadpole` (recommended). Alternative: `tp`. Also: `tadpoled` (daemon), `tadpole-stub`, `tadpole-demo`. The git shim stays `git`.
- [ ] **D. Crate prefix.** `tadpole-` (`tadpole-core`, `-daemon`, `-cli`, `-git-shim`, `-conformance`, `-demo`). Alternative: `tp-`. All stay `publish = false`; this request publishes nothing.
- [ ] **E. Per-repository state dir.** `<git common dir>/tadpole/` (recommended); same file names inside (`enabled`, `journal.log`, `ops/`, `swap/`, `spool/`).
- [ ] **F. Per-user dir.** `~/Library/Application Support/Tadpole/` with `tadpole.sock` and `registry.db` (recommended).
- [ ] **G. Migration.** Move atomically, daemon-only, shim never migrates (section 3). Alternative (not recommended): read the old paths in place for ever.
- [ ] **H. Env names.** `TREEPOOL_*` runtime variables become `TADPOLE_*`; the recursion guard honours **both** names for one release (section 1.6). Harness-only variables stay (section 4), so **no CI workflow edit is needed**.
- [ ] **I. Reverse-DNS prefix.** Launch agent label and bundle id use a prefix **you** choose. Placeholder: `dev.tadpole.*` (mirrors today's `dev.treepool.daemon.plist`). The domain `tadpole.dev` is registered to a third party ([naming-availability.md](../naming-availability.md), RDAP, registered 2020-05-31 [measured by that worker]); a bundle id does not require owning a domain, but pick one you control. Write it in your reply: `Prefix: ________`.
- [ ] **J. Old names and PATH.** R1 leaves no old-name binary, symlink or alias on any PATH.

Approval text to quote in the approval PR and `docs/brief.md`: "I approve the R1 change request `r1-rename-to-tadpole.md` as written, with these changes: <none | list>. Decisions: A..J as recommended | <list>. Reverse-DNS prefix: <value>. Date: <date>."

## 1. Exact changes (old text to new text)

### 1.1 Frozen files
| File | Old | New |
|---|---|---|
| `api/schema.json:3` | title `Treepool daemon API` | `Tadpole daemon API` |
| `:4` description | `Every request carries "treepool": "treepool/0".` | `Every request carries "tadpole": "tadpole/0".` (rest of the sentence unchanged) |
| `:5` | `"x-version": "treepool/0"` | `"x-version": "tadpole/0"` |
| `:878`, `:887` | `"const": "treepool/0"` | `"const": "tadpole/0"` |
| `:886`, `:906` | property and `required` entry `treepool` | `tadpole` |
| `:2168` description | `because treepool/0 has no app-wide merge target` | `because tadpole/0 has no app-wide merge target` |
| `api/golden/*` (20 of 66 files [measured]) | 18 request or error bodies with `"treepool": "treepool/0"`; `diagnostics.status.response.json` (`api_version` and `socket_path` `.../Application Support/Treepool/treepool.sock`); `rpc.error.unsupported_version.json` (`treepool/0` supported, `treepool/9` requested) | `"tadpole": "tadpole/0"`; `tadpole/0`; `.../Application Support/Tadpole/tadpole.sock`; `tadpole/0` supported, `tadpole/9` requested |

The 20 golden files: `cleanup.candidates.request`, `cleanup.remove.request`, `diagnostics.status.request`, `diagnostics.status.response`, `events.subscribe.request`, `repos.enroll.request`, `repos.list.request`, `repos.pause.request`, `repos.remove.request`, `repos.resume.request`, `rpc.error.unsupported_version`, `settings.get.request`, `settings.get.request.repo_inherits`, `settings.get.request.repo_not_found`, `settings.get.request.repo_override`, `settings.set.request`, `worktrees.forceRemove.request`, `worktrees.inspect.request`, `worktrees.list.request`, `worktrees.remove.request` (all `.json`). Method names, error kinds, fields and types are **unchanged**. Every golden and decoding test (Rust server tests, Swift `TreepoolAPITests`) is regenerated or re-pointed from the schema, then must pass unchanged in meaning.

### 1.2 Protocol constants (not frozen files, same PR)
`API_VERSION` in `crates/daemon/src/server.rs:51` and `crates/daemon/src/stub.rs:17`, the envelope key in `stub.rs` and the Swift client (`app/Sources/Client/RPC.swift`, `Models.swift`), all to `tadpole/0` and `"tadpole"`.

### 1.3 Binaries and crates
| Old | New | Where |
|---|---|---|
| bin `treepool` (crate `treepool-cli`) | `tadpole` (`tadpole-cli`) | `crates/cli/Cargo.toml` |
| bin `treepoold`, bin `treepool-stub` (`treepool-daemon`) | `tadpoled`, `tadpole-stub` (`tadpole-daemon`) | `crates/daemon/Cargo.toml` |
| bin `git` (`treepool-git-shim`) | **`git`** unchanged (`tadpole-git-shim`) | `crates/git-shim/Cargo.toml` |
| `treepool-core`, `treepool-conformance` | `tadpole-core`, `tadpole-conformance` | `crates/core`, `crates/conformance` |
| `treepool-demo`, lib `treepool_demo` | `tadpole-demo`, `tadpole_demo` | `crates/demo` |
| Rust paths `treepool_core::`, `treepool_git_shim::` and the like | `tadpole_*::` | all crates |
| CI tier file `scripts/ci-tiers.txt` (30 lines name packages and bins [measured]), `scripts/alpha-*.sh`, `scripts/corpus-*.sh` | new names | `scripts/` |

Why the shim stays `git`: it is placed first on `PATH` deliberately ([git-shim README](../../crates/git-shim/README.md)) so that `git worktree add` finds it. [inferred] Under another name nothing would invoke it. Only the crate name changes.

### 1.4 On-disk names
| Old | New | Source |
|---|---|---|
| `<common>/treepool/` (`enabled`, `journal.log`, `ops/`, `swap/`, `spool/`) | `<common>/tadpole/` | `core/src/clone/journal.rs:66`, `daemon/src/marker.rs:29`, `daemon/src/spool.rs:56`, `git-shim/src/handler.rs:107`, `git-shim/src/spool.rs:106`, `core/src/clone/recovery.rs`, `daemon/src/reconcile.rs:814` |
| marker file content `enabled` / `paused` | unchanged | bytes are not a name |
| `~/Library/Application Support/Treepool/` | `.../Tadpole/` | `daemon/src/main.rs:44`, `cli/src/main.rs:31`, `cli/src/args.rs:41`, `app/Sources/Client/LaunchAgent.swift` |
| `treepool.sock` | `tadpole.sock` | same files, `cli/src/service.rs:41` |
| `registry.db` | unchanged (holds no product name [measured: no match in `registry/`]) | |
| service files `treepoold.log`, `treepoold.pid`; default dir `<temp>/tadpole` | `tadpoled.log`, `tadpoled.pid`; dir already `tadpole` | `cli/src/service.rs` |
| temp names `.treepool-stage-<op>` (next to the worktree), `index.treepool-<op>` (Git admin dir), `.treepool-probe-*`, `.treepool-ref-*` | `.tadpole-stage-<op>`, `index.tadpole-<op>`, `.tadpole-probe-*`, `.tadpole-ref-*` | `clone/publish.rs:79`, `backend.rs:1461`, `recovery.rs:542,695`, `probe.rs:138`, `primitive.rs:698` |

### 1.5 App and bundle
| Old | New |
|---|---|
| SwiftPM package `Treepool`; targets and products `TreepoolClient`, `TreepoolRepos`, `TreepoolWorktrees`, `TreepoolEnroll`, `TreepoolSpace`, `TreepoolCleanup`, `TreepoolRemove`, `TreepoolApp`, `TreepoolMenuBar`; test targets `Treepool*Tests` and their directories | `Tadpole` prefix, same suffixes |
| Menu strings: title "Treepool", "Quit Treepool", the service banner, the CLI banner and `--help` header | "Tadpole", "Quit Tadpole", Tadpole wording (BRAND-R1) |
| Launch agent plist `dev.treepool.daemon.plist` (`ServiceManagementRegistrar.swift:16`) | `<prefix>.daemon.plist`, label `<prefix>.daemon` |
| Bundle display name, bundle id, `CFBundleIconFile` | no bundle exists today (no `packaging/`, no `Info.plist` [measured]). R1 states the names; 6.1a creates the bundle: display name `Tadpole`, id `<prefix>.Tadpole` [PROPOSED], icon `Tadpole` per BRAND-PKG |

### 1.6 Environment variables
Renamed (runtime): `TREEPOOL_SOCKET`, `TREEPOOL_GIT_SHIM_ACTIVE` (recursion guard), `TREEPOOL_GIT_SHIM_CONFIG`, `TREEPOOL_GIT_SHIM_EXPLAIN`, `TREEPOOL_LAUNCHER`, `TREEPOOL_STUB_SOCKET`, to `TADPOLE_*`. Rules: no silent fallback for `SOCKET`, `CONFIG`, `EXPLAIN`, `LAUNCHER` (a wrong value gives the existing "not running" or unset behaviour, never a mutation). **The guard is the exception:** the shim sets and honours both `TADPOLE_GIT_SHIM_ACTIVE` and `TREEPOOL_GIT_SHIM_ACTIVE` for one release, so an old shim and a new shim on the same PATH cannot recurse (depth counter, [guard.rs](../../crates/git-shim/src/guard.rs)). [inferred]

## 2. What R1 is not allowed to change
Behaviour, method names, error kinds, wire fields other than the envelope key and version string, module names (the Pond, Silt, Hatchery, Ripple and Skimmer vocabulary stays doc-only, [naming.md](../naming.md#2-vocabulary-what-it-means-here)), git config, PATH, any registry, any published artifact, any measurement.

## 3. Migration of existing installs [PROPOSED]

Rule: **state moves once, atomically, by the daemon; anything unclear means plain Git.**

1. **Per repository.** At daemon start, before restart recovery (item 2.8), for each registered repository: if `<common>/tadpole` is absent and `<common>/treepool` is a real directory (not a symlink), `rename(2)` it to `tadpole`. Same parent, same filesystem, so atomic. Journal, `ops/`, `swap/`, `spool/` and the marker move together; nothing is rewritten. Recovery then runs on the new path.
2. **Both exist, or either is a symlink or not a directory:** touch nothing, report the repository as needing attention in `diagnostics.status` and `tadpole doctor`. No guess.
3. **Shim never migrates.** It reads only `<common>/tadpole/enabled`, and it **also treats the repository as not enabled (plain Git) if a legacy `<common>/treepool` still exists**. So an upgraded shim in front of an un-migrated repository passes through; it never creates against half-moved state. One extra `lstat` on the existing hot path.
4. **Name disagreement fails safe.** New shim, old daemon: the daemon is stopped for the upgrade; if it is not, the new envelope key is rejected and the shim passes through. Old shim, migrated repository: it finds no `treepool/enabled`, so `Off`, plain Git. A new client talking to an old daemon (or the reverse) gets the unsupported-version error. None of these paths creates or removes a worktree. [inferred from `read_marker`, `stub.rs:184` and the guard]
5. **Temp leftovers.** Recovery recognises **both** `.treepool-stage-<op>` / `index.treepool-<op>` and the new names for any op in a migrated journal, and cleans both; new operations write new names only.
6. **Per-user dir.** At daemon start, if `Tadpole/` is absent and `Treepool/` exists: if `treepool.sock` still accepts a connection (an old daemon is alive), refuse to start with a one-line error and change nothing; else rename the directory, delete the stale socket file, open `registry.db` in place.
7. **Rollback.** Not supported in place: after migration an old build sees no state and passes through to plain Git. Reverting means renaming the directories back by hand (documented in the R1 PR). Worktrees already created are ordinary directories and are untouched either way.
8. **Launch agent.** A login item registered under the old label is the user's to remove; R1 does not edit login items or launchd (system settings are a hard stop, [AGENTS.md](../../AGENTS.md)). No bundle was ever shipped, so no registered user exists today. [inferred]

### Tests R1 writes first (red before the rename)
All on disposable fixture repositories, no network, no launchd:
1. **Old-format fixture migrates.** Journal with one unfinished creation, an `enabled` marker, a `paused` marker repository, and a `.treepool-stage-<op>`: after daemon start, state is under `tadpole/`, `treepool/` is gone, recovery finishes or rolls back exactly as before the rename, nothing lost.
2. **Both dirs present** leaves both untouched and reports attention; the shim passes through.
3. **Shim with a legacy dir present** passes through; with only `tadpole/enabled` it creates (existing clone-create test, renamed).
4. **Old marker, new shim and new marker, old-name probe** both end in plain-Git passthrough, never a create.
5. **Wire.** Request with `"treepool": "treepool/0"` gets `unsupported_version` and mutates nothing; request with `"tadpole": "tadpole/0"` works; goldens decode in Rust and Swift.
6. **Guard.** Either guard variable set means nested; depth limit still stops a chain.
7. **Per-user dir.** Old daemon alive: refuse. Old daemon absent: moves, registry rows intact.
8. **Grep test** (the BRAND-R1 test): no `treepool` or `Treepool` outside the allowlist in section 4.

## 4. Not renamed (the allowlist)
- Git history, PR titles, and every historical document, evidence file, gate report and recorded datum: they keep the old name with a one-line note; **measurements are never rewritten**. This request, `docs/brief.md` entries and `docs/sources.md` quotes of the old strings are on the list.
- The repository name and directory (`treepool`, `dills122/treepool`): renaming a GitHub repository is the owner's action, outside this PR. [PROPOSED: decide separately.]
- `docs/brand/` assets (already Tadpole); `vfs/` (parked Track V crate `tpvfs`, not in the MVP; its `treepool` mentions stay [measured: 19 files]).
- Harness-only variables used by tests, scripts and evidence procedures: `TREEPOOL_E*_OUT`, `G1*`, `S2_OUT`, `S6_*`, `CORPUS_*`, `RECORD_SNAPSHOTS`, `SWARM_OUT`, `BUILD_OUT`, `E7_PRIVILEGED`, and `TREEPOOL_REQUIRE_ISOLATED_VOLUME` (set in `.github/workflows/ci.yml:147`; keeping it avoids a CI workflow edit, which the charter treats as a stop). Historical evidence docs cite them by name.
- The vocabulary names (Pond, Silt, Hatchery, Ripple, Skimmer, Clutch) and the marker file contents.
- JSON-RPC method names, error kinds, `registry.db`, the `git` shim binary name, `git-shim.conf`.

## 5. Risks and open points
- **`tadpole` on PATH.** A Homebrew cask `tadpole` would sit next to an existing same-name Mac app ([naming-availability.md](../naming-availability.md)); already accepted as a name risk. A formula or tap is a later item.
- **Frozen-file edit is large but mechanical.** 21 files, one string family; a reviewer can check it with one grep. The generated goldens must match the schema exactly.
- **Reverse-DNS prefix** (checklist I) is the one value this document cannot propose from evidence. 6.1a is blocked on it, R1 is not.
- **Anything merged between W6 and R1** gets renamed by R1; the orchestrator re-checks owned paths when R1 is spawned (backlog [R1 reorder](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1-reorder-2026-12-07)).
- **In-flight old shim during upgrade** can fail a journal append mid-rename; the creation aborts, leaves a `.treepool-stage-<op>` and recovery handles it (migration 5). The upgrade procedure says: stop the service first. [inferred]
- **Not checked:** that no outside client of `treepool/0` exists, any trademark register, and whether a daemon is running on the owner's machines. [unverified]

## 6. How it lands
Owner approves this file. A short docs PR records the approval (brief entry, source id, backlog line), as for D3c (#57). R1 then runs alone as one PR on its own `ao/` branch with this file linked, the migration tests first, `scripts/check.sh` green on Rust and Swift, and the allowlist in the PR description. The orchestrator merges only under the charter's merge rule.

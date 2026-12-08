# T2c change request: the Tier B on/off setting and its status report

**Status: DRAFT for owner approval, 2026-12-08. Nothing here is applied. This PR changes no code, no schema and no golden file.**

Backlog v2 item [T2c](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#tier-b-dependency-sharing-items-added-2026-12-07), issue #168 (decision), issue #167 (no wire field for seed counts). It turns the two drafts **CR-DEPS-1** and **CR-DEPS-2** in [tier-b-dependency-sharing.md, section 6.2](../design/tier-b-dependency-sharing.md#62-the-opt-in-and-whether-the-frozen-schema-must-change) into exact text, **and changes CR-DEPS-2** (section 1.2 says how and why). Charter [section 4, rule 4](../swarm-charter.md): frozen files change only through a change request the owner approves in writing. Models: the [D3c request](../gates/evidence/d3c-change-request.md) (approved as written, [S92](../sources.md)) and the [R1 request](r1-rename-to-tadpole.md) (approved as written 2026-12-07/08, [brief](../brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed)). The owner chose the seed clone (Tier B) as the Node dependency path on 2026-12-08 ([brief](../brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold), item 5). This request does not reopen that.

Labels: **[measured]** = a file read or grep on `main` at `cae9525` (this worktree, 2026-12-08), nothing was run; **[inferred]** = reasoned from that code; **[PROPOSED]** = my recommendation, not a decision; **[unverified]** = not checked. No number below is a timing or a disk measurement.

## 0. Owner approves (one page)

**What you get.** Today the only way to turn the seed clone on for a repository is to create a small file by hand inside `.git` (`<git common dir>/treepool/deps-share`, containing the word `auto`) and to run `treepool deps status` to see what happened. After this change you turn it on and off **per repository, from the CLI (and later the app)**, one setting, default **off**; the daemon writes that file for you and keeps it correct. The app and the CLI can also read, from the daemon, how many seeds a repository holds, how many bytes they are, and how many attempts were seeded, cloned, refused (and why), so the app can answer "why did my second worktree not get dependencies?" without a terminal.

**What it costs.** One **frozen-schema change**: `api/schema.json` (6 existing definitions touched, 5 added), 6 golden files edited, 0 added, the Swift client models, the daemon's settings code, and a new CLI command. No new method, no new error kind, no protocol version bump, no registry (SQL) migration, no change to the shim or to Tier B itself. When the setting is `off` nothing in Tier B runs, exactly as today. Effort **M** (section 6).

**What you can do instead (section 2).** Keep the marker file and `treepool deps status`, and add a **CLI-only** `treepool deps share on|off` that writes the file locally (no daemon, no frozen file, effort S). You lose the app switch, an app-wide default and the status in the app.

Reply "approve", or list the numbers to change. Every default below is [PROPOSED].

- [ ] **A. Frozen files.** Approve section 1: `api/schema.json` (setting plus report) and the 6 files in `api/golden/` listed in 1.3, edited together with the schema so the schema test and the Swift round trip stay green. Nothing else frozen (`crates/core/src/backend.rs` and `types.rs` need no change [measured: no match for "deps" in either]).
- [ ] **B. The setting.** Name `deps_share`; values `"off"` and `"auto"`; **default `"off"`**; per-repository override that can be cleared (inherit). The two words are the ones the shim already reads from the marker file ([deps_hook.rs](../../crates/git-shim/src/deps_hook.rs): `auto`, anything else is off). Alternative: a boolean. Not recommended: the words are already fixed in the shim and the design draft, and changing them later is another frozen change.
- [ ] **C. App-wide default.** Include `app.deps_share` (recommended: it is how the owner's open question O1, "on by default for eligible repositories?", is answered later without a second frozen change; it ships `off`). Alternative: per-repository only (drops `AppSettings`, `AppSettingsPatch` and `ResolvedDepsShare.app_default`; four lines of schema).
- [ ] **D. The report.** A new `deps` array in `diagnostics.status`, one entry per repository that has a seed store, as `delegations` was added for D3c (section 1.2). **The design's draft `WorktreeSpace.dependencies` per-worktree figure is dropped** (needs a per-directory split of the extent inventory that does not exist; the existing shared and private bytes are already right once the seeds directory is an owner, section 2).
- [ ] **E. Refusal reasons.** Carried as an **open string** (`^[a-z][a-z0-9_]*$`), not a closed enum, so adding a design-4.6 reason later is not a frozen change (recommended). Alternative: a closed enum of the 31 codes of design 4.6, as `DelegateReason` is.
- [ ] **F. What the daemon writes.** `auto` or `off` as the whole content of `deps-share` (recommended: no deletion code, same atomic write as the `enabled` marker). If the file is absent and the setting is `off` the daemon leaves it absent. A hand-written `auto` found at daemon start with nothing stored is **adopted** as a stored per-repository `auto`, not overwritten (section 1.5). Alternative: delete the file for `off`, and overwrite a hand-written one.
- [ ] **G. Wire version.** `treepool/0` stays (R1 renames it later). Confirm no external client of `treepool/0` exists (the same statement as D3c [S92](../sources.md) and R1; this repository cannot check it).
- [ ] **H. When.** **Before R1** (recommended; R1 is still "alone, after the usability pass, before packaging", [brief](../brief.md#2026-12-07-r1-change-request-approved-as-written-bundle-prefix-chosen-r1-slot-confirmed); T2c is a short, separate frozen-file window and R1's mechanical rename then carries the new names with it, section 3). Alternatives: after R1 (same size, edits the renamed names; delays the app switch behind packaging prep), or not now. **Name the approved gate window in your reply** (charter section 4, rule 4: the D3c request was merged "in W4 with written approval").
- [ ] **I. CLI.** `treepool deps share` (show), `deps share auto|off|inherit [<repo>]`, `deps share --app auto|off` in the same PR (recommended). Alternative: schema and daemon only; the CLI comes later.
- [ ] **J. App screen.** The Swift client models change here; **the Settings screen toggle and a Dependencies row in the Space screen are a separate, non-frozen follow-up** (recommended, so this PR stays reviewable). Alternative: include a toggle.

Approval text to quote in the approval PR and in [docs/brief.md](../brief.md): "I approve the T2c change request `t2c-deps-share-setting.md` as written, with these changes: <none | list>. Decisions: A..J as recommended | <list>. Gate window: <name>. Date: <date>."

## 1. Exact changes

All of section 1 is the **complete** set. A T2c PR that touches a frozen file or an owned path differently from this section is not mergeable (charter section 4, rule 4).

### 1.1 `api/schema.json`, the setting

Today (line numbers on `cae9525`, [measured]): `AppSettings` `:1949`, `AppSettingsPatch` `:1974`, `RepoOverride` `:1995`, `RepoOverridePatch` `:2030`, `ResolvedInactivityDays` `:2083`, `ResolvedSettings` `:2170`. All five carry `"additionalProperties": false` and a closed property list, so an unknown field is rejected by the schema's own validator ([stub.rs](../../crates/daemon/src/stub.rs) loads the schema and validates every golden). `settings.get` and `settings.set` themselves are unchanged (`:441`, `:461`).

```diff
+    "DepsShare": {
+      "type": "string",
+      "enum": ["off", "auto"],
+      "description": "Tier B, the seed clone of installed npm and yarn classic dependencies (design tier-b-dependency-sharing.md). off: nothing happens. auto: after a worktree is created the Git shim may clone a verified seed of node_modules into it, and refuses silently when anything is in doubt. The two words are the whole content of <git common dir>/treepool/deps-share."
+    },
     "AppSettings": {
       "properties": {
         "inactivity_days": ..., "launch_at_login": ..., "notifications": ..., "low_space": ...,
+        "deps_share": { "$ref": "#/$defs/DepsShare" }
       },
-      "required": ["inactivity_days", "launch_at_login", "notifications", "low_space"],
+      "required": ["inactivity_days", "launch_at_login", "notifications", "low_space", "deps_share"],
     "AppSettingsPatch": {
       "properties": {
         ...,
+        "deps_share": { "$ref": "#/$defs/DepsShare" }
       },
       "required": [],                                   (unchanged)
     "RepoOverride": {
       "properties": {
         "repo_id": ..., "inactivity_days": ..., "merge_target": ...,
+        "deps_share": { "anyOf": [ { "$ref": "#/$defs/DepsShare" }, { "type": "null" } ] }
       },
-      "required": ["repo_id", "inactivity_days", "merge_target"],
+      "required": ["repo_id", "inactivity_days", "merge_target", "deps_share"],
     "RepoOverridePatch": {
       "properties": {
         ...,
+        "deps_share": { "anyOf": [ { "$ref": "#/$defs/DepsShare" }, { "type": "null" } ] }
       },
       "required": ["repo_id"],                          (unchanged)
       "description": "null clears the override so the repository inherits the app default."   (unchanged)
+    "ResolvedDepsShare": {
+      "type": "object",
+      "properties": {
+        "effective":     { "$ref": "#/$defs/DepsShare" },
+        "app_default":   { "$ref": "#/$defs/DepsShare" },
+        "repo_override": { "anyOf": [ { "$ref": "#/$defs/DepsShare" }, { "type": "null" } ] }
+      },
+      "required": ["effective", "app_default", "repo_override"],
+      "additionalProperties": false,
+      "description": "effective is repo_override when set, otherwise app_default. repo_override is null when the repository inherits or when no repo_id was given. Neither effective nor app_default is ever null: the default is off."
+    },
     "ResolvedSettings": {
       "properties": {
         "inactivity_days": ..., "merge_target": ...,
+        "deps_share": { "$ref": "#/$defs/ResolvedDepsShare" }
       },
-      "required": ["inactivity_days", "merge_target"],
+      "required": ["inactivity_days", "merge_target", "deps_share"],
```

`SettingsView` and `SettingsGetResult` carry the changes through `$ref` and need no edit. `Repo` (`:1174`, which has `merge_target` and `inactivity_days_override`) is **not** changed: the repository list does not need the setting, `settings.get` with a `repo_id` answers it. `events.settingsChanged` is **not** changed: its payload is `scope` and `repo_id` only ([measured: the golden shows no value]), and the daemon already publishes it for any `settings.set`.

Compatibility of the existing text: `ResolvedSettings`' own description already says "Adding an overridable setting adds a key here and to RepoOverride", so this follows the file's stated rule.

### 1.2 `api/schema.json`, the report (this replaces the design's CR-DEPS-2)

**What changes from the design draft, and why.** The draft added `WorktreeSpace.dependencies { shared_bytes, private_bytes, seeded }`. That is **dropped**: the figures that matter on the Space screen, shared and private bytes per worktree, are already correct once the seeds directory is an owner in the scan, and T2b did that without a schema change ([measured]: [space_report.rs:125](../../crates/daemon/src/space_report.rs) calls `deps_report::plan` and adds the seeds tree). A separate "dependencies" split of one worktree's bytes would need the E24 extent inventory to classify files by path, which it does not do [inferred from `crates/core/src/space/`, not read line by line], a new measurement item. What issue #167 actually asks for, and what T2b already computes and prints locally, is **per repository** counts: seeds, bytes and outcomes. That is what is added, in `diagnostics.status`, the same place and the same way D3c put `delegations`.

```diff
     "diagnostics.status": { "result": { "properties": {
         ..., "delegations": { "type": "array", "items": { "$ref": "#/$defs/DelegationCount" } },
+        "deps": { "type": "array", "items": { "$ref": "#/$defs/DepsRepoStatus" } },
         "attention": ...
       },
-      "required": [..., "delegations", "attention"],
+      "required": [..., "delegations", "deps", "attention"],
+    "DepsOutcomes": {
+      "type": "object",
+      "properties": {
+        "seeded":            { "type": "integer", "minimum": 0 },
+        "materialized":      { "type": "integer", "minimum": 0 },
+        "published_partial": { "type": "integer", "minimum": 0 },
+        "rolled_back":       { "type": "integer", "minimum": 0 },
+        "refused":           { "type": "integer", "minimum": 0 }
+      },
+      "required": ["seeded", "materialized", "published_partial", "rolled_back", "refused"],
+      "additionalProperties": false
+    },
+    "DepsRefusal": {
+      "type": "object",
+      "properties": {
+        "reason": { "type": "string", "pattern": "^[a-z][a-z0-9_]*$", "maxLength": 64 },
+        "count":  { "type": "integer", "minimum": 0 }
+      },
+      "required": ["reason", "count"],
+      "additionalProperties": false,
+      "description": "Refused attempts for one design 4.6 reason code, for example scripts_needed. An open set: a client shows a code it does not know as it is."
+    },
+    "DepsRepoStatus": {
+      "type": "object",
+      "properties": {
+        "repo_id":              { "$ref": "#/$defs/RepoId" },
+        "store":                { "type": "string", "enum": ["present", "unsafe"] },
+        "seed_count":           { "type": "integer", "minimum": 0 },
+        "seed_logical_bytes":   { "type": "integer", "minimum": 0 },
+        "seed_entries":         { "type": "integer", "minimum": 0 },
+        "incomplete_seeds":     { "type": "integer", "minimum": 0 },
+        "newest_seed_at":       { "anyOf": [ { "$ref": "#/$defs/Timestamp" }, { "type": "null" } ] },
+        "outcomes":             { "$ref": "#/$defs/DepsOutcomes" },
+        "refusals":             { "type": "array", "items": { "$ref": "#/$defs/DepsRefusal" } },
+        "events_truncated":     { "type": "boolean" }
+      },
+      "required": [all ten],
+      "additionalProperties": false,
+      "description": "One entry for every registered repository whose Tier B store exists (design 4.1). seed_logical_bytes is the sum of the sizes recorded in the seed markers (file sizes as written), NOT allocated bytes and not a disk cost: the disk cost of a seed is in the worktree figures of worktrees.list, where the seeds directory is one of the owners. Counts come from the end of the events log (about the last 4 MiB); events_truncated says the log is longer and the counts cover only its end. The array omits a repository with no store."
+    },
```

Design choices, each with its reason:

| Field | Why it is on the wire | Source today |
|---|---|---|
| `store` (`present`, `unsafe`) | `unsafe` means a path on the way is a symlink or not a directory and nothing was read; the app must say so rather than show zeros. `absent` is not sent: the repository is simply omitted | `StoreState` in [status.rs:36](../../crates/core/src/deps/status.rs) |
| `seed_count`, `seed_logical_bytes`, `seed_entries` | Issue #167: "no wire field reports seed counts"; the owner needs to see that a seed exists and roughly how big. Named `logical` and typed as a plain integer, **not** `Bytes` (whose description says allocated bytes from the filesystem; a marker records logical sizes) | `Status::seed_bytes`, `seed_entries` ([status.rs:109](../../crates/core/src/deps/status.rs)) |
| `incomplete_seeds` | A half-made seed (a `.partial` directory or a bad marker) is the case a user would otherwise never see | `Status.incomplete_seeds` |
| `newest_seed_at` | "How stale is it": a seed is only reused while its key matches. RFC 3339 like every other wire time (`Timestamp`), not seconds | `SeedInfo.created_unix` |
| `outcomes` (5 counts) | The coverage-style question "did Tier B do anything": seeded, materialized, published_partial, rolled_back, refused | `deps_report::counts` ([deps_report.rs:95](../../crates/daemon/src/deps_report.rs), written in T2b for exactly this and marked `#[allow(dead_code)]` "used by T2c once CR-DEPS-2 gives it a place on the wire") |
| `refusals` (reason, count) | The "why not" answer. The log holds codes only, no path, no file name, no repository text (a T1b test pins that, [events.rs header](../../crates/core/src/deps/events.rs) [measured]), so this adds no private text to the wire | `DepsCounts.refusals` |
| `events_truncated` | Honest counts: the log is read from its tail | `EventCounts.truncated` |

Left out on purpose: oldest seed age, per-seed list, node and package-manager versions, last-used time, stage directory count (all stay in `treepool deps status`; none is needed for a status line or a "why not" answer). Adding any later is another frozen change, which is the cost of that choice; the list is short on purpose [PROPOSED].

### 1.3 `api/golden/*`

Goldens are hand-kept examples the daemon's schema test, the stub validator and the Swift round-trip test all read (`crates/daemon/src/server/tests.rs`, `stub.rs`, `app/Tests/TreepoolAPITests/GoldenDecodingTests.swift`). They are **edited, not generated**, in the same PR as the schema, one fixture value each. **Six files are edited, none is added, none is deleted** (66 files today [measured]):

| File | Edit |
|---|---|
| `settings.get.response.json` | `app.deps_share: "off"`; `resolved.deps_share: { effective: "off", app_default: "off", repo_override: null }` |
| `settings.get.response.repo_override.json` | `app.deps_share: "off"`; the override entry gets `deps_share: "auto"`; `resolved.deps_share: { effective: "auto", app_default: "off", repo_override: "auto" }` |
| `settings.get.response.repo_inherits.json` | `app.deps_share: "off"`; `resolved.deps_share: { effective: "off", app_default: "off", repo_override: null }` |
| `settings.set.request.json` | patch gains `app.deps_share: "off"` and `repo_override.deps_share: "auto"` (both patch types are then covered by one golden) |
| `settings.set.response.json` | `app.deps_share: "off"`; the entries of `repo_overrides` gain `deps_share` (`null` for the existing two, `"auto"` for the one the request set) |
| `diagnostics.status.response.json` | gains `deps` with one entry, `repo_a1b2c3`, `store: "present"`, one seed, and a refusal `scripts_needed` |

Not edited: every `settings.get.request*`, `settings.get.error.*`, `settings.set.error.*`, `events.settingsChanged.notification.json` (no value on the wire), every `repos.*` golden (`Repo` is unchanged), `rpc.error.*`. The `settings.set.error.invalid_params.json` golden stays as it is (`app.inactivity_days`); the golden naming scheme allows one error file per method and kind, so a second bad-value example would need the stub's variants table changed for no gain, and the bad `deps_share` values are covered by daemon tests (section 4).

### 1.4 Daemon: settings handlers and validation

All in `crates/daemon/src/server.rs` unless said otherwise (line numbers [measured] on `cae9525`).

| Place | Change |
|---|---|
| `app_defaults` `:613` | `[(&str, Value); 4]` becomes 5; add `("deps_share", json!("off"))`. `app_settings_value` `:625` then returns it with no other change |
| `validate_app_patch` `:519` | `unknown_keys` list gains `"deps_share"`; a new arm: the value must be the string `off` or `auto`, else `RpcError::invalid_params("app.deps_share", "Must be \"off\" or \"auto\".")` |
| `RepoPatch` `:559`, `validate_repo_patch` `:565` | new field `deps_share: Option<Option<Value>>` (absent = keep, `null` = clear, `"off"`/`"auto"` = set); a bad value is `invalid_params` with field `repo_override.deps_share`; `unknown_keys` list gains it |
| `repo_overrides_value` `:634` | read `deps_share`; a repository with all three overrides absent is still skipped, as now; the entry gets `"deps_share"` (`null` when absent) |
| `settings_get` `:831` | the resolved block gains `deps_share { effective, app_default, repo_override }` with the same rule as `inactivity_days`: override if set, else the app value, else `off` |
| `settings_set` `:884` | the `("inactivity_days", ..), ("merge_target", ..)` loop gains `("deps_share", ..)`; **before** the registry write, the marker step of 1.5; the `events.settingsChanged` publication is unchanged (scope `app` or `repo`) |
| `crates/daemon/src/registry/` | **No change** (section 1.6) |
| `crates/daemon/src/stub.rs` | none for behaviour; its schema/golden tests pick up the edits through the files. If a test table lists setting keys it gains `deps_share` [inferred; the worker finds out by running it] |
| `crates/daemon/src/server/repos.rs` `diagnostics_status` `:872` | the reply gains `"deps": self.deps_values(...)`: for each registered repository, `treepool_core::deps::status::status(common_dir, now)`; omit the repository when `store == absent`; `seed_count = seeds.len()`; `seed_logical_bytes = seed_bytes()`; `newest_seed_at` from `newest_seed_age_secs`; `outcomes` and `refusals` from `deps_report::counts` (its `#[allow(dead_code)]` is removed, which is the use its comment waits for). The registry lock is **not** held while files are read (as `observed_values` does) |

Cost of the new `deps` array on `diagnostics.status`, which the app polls: per repository **with a store** one directory listing of `seeds/` plus a read of at most 4 MiB from the end of the `events` file (`EVENTS_TAIL_BYTES`, [measured]); a repository with no store costs one `lstat`. Not timed [unverified]; the worker adds a bound test (section 4, test 12) and reports the time of one call on a fixture with a full 4 MiB log.

### 1.5 Daemon: writing the marker, and keeping it correct

`crates/daemon/src/marker.rs` today writes only `enabled`/`paused` (atomic: temp file, `fsync`, `rename`; creates `treepool/` mode 0700; refuses a symlinked directory). It gains a second function for the second file, with the same atomic write, the same directory rules and the same exact bytes the shim reads ([deps_hook.rs](../../crates/git-shim/src/deps_hook.rs): `MARKER_FILE = "deps-share"`, at most 16 bytes, content `auto` after dropping one trailing `\n`, anything else off) [measured]:

```rust
/// <git common dir>/treepool/deps-share. Content is exactly `auto` or `off`, no newline.
pub fn write_deps_share(common_dir: &Path, value: DepsShare) -> io::Result<()>;
pub fn read_deps_share(common_dir: &Path) -> Option<DepsShare>;   // None: absent, unreadable, anything else
```

(`DepsShare` here is the daemon's own two-variant enum; the daemon does **not** depend on the shim crate, and the bytes are pinned by a test in each crate.)

| When | What the daemon does |
|---|---|
| `settings.set` changes `deps_share` | **Marker first, then registry** (as `repos.pause` does, `repos.rs:707`). Compute the new effective value of every repository the change affects: one repository for a `repo_override` change; every repository **without** an override for an `app` change. Write each marker. If any write fails (other than `NotFound`, a repository whose Git directory is gone or on an offline volume: skipped, repaired at the next start), put back the ones already written and return `internal_error` "Nothing was changed.", the registry untouched. Then apply the registry transaction. A **turn-off that cannot be written must never look successful**: a repository left on `auto` after the user said `off` keeps seeding |
| `repos.enroll` (new or existing) and `repos.resume` | write `deps-share` next to `enabled`, from the effective value, using the same retry message `write_marker` uses today |
| daemon start, `sync_markers` `repos.rs:587` | for every repository: if the file is absent and the effective value is `off`, do nothing (no file is created in a repository that never used Tier B); if the file is present and differs from the effective value, or the effective value is `auto` and the file is absent, write it. **Adoption (once, by rule, not by flag):** if the file contains `auto` **and no `deps_share` value is stored** for the repository **or** the app, the daemon stores `auto` as that repository's override and leaves the file. This is for the alpha operators who wrote the file by hand ([design 6.2](../design/tier-b-dependency-sharing.md#62-the-opt-in-and-whether-the-frozen-schema-must-change)); without it the first start after T2c would turn their Tier B off. Failures are counted and logged as today, never fatal |
| `repos.pause` | unchanged; `deps-share` stays. The shim reads it only after the repository is found `enabled`, so a paused repository does not seed [measured: deps_hook module doc: "only reached from the enabled path"] |
| `release --purge`, `repos.remove` | unchanged. A purge removes the whole `treepool/` state directory (`leave.rs:186`, `state_dir`), `deps-share` included; whether plain `repos.remove` leaves it is not changed by this request [not re-checked]. The stored `repo_setting` rows go with the repository (`ON DELETE CASCADE`, [measured: `registry/schema.rs:93`]) |

### 1.6 Registry migration: none

`app_setting` and `repo_setting` are key/value tables holding JSON text (`registry/schema.rs:88-96` [measured]), and the code supplies defaults for a missing key (`app_defaults`). `deps_share` is a new key. **No SQL migration, no `user_version` bump.** An existing registry loads with no stored value, so `effective` is `off` for every repository. A rolled-back daemon (an older build) ignores the unknown key: `repo_overrides_value` and `app_settings_value` read named keys only [measured].

### 1.7 Swift client: `app/Sources/Client/Models.swift`

Today (lines [measured]): `AppSettings` `:231`, `AppSettingsPatch` `:238`, `RepoOverride` `:255`, `ResolvedSettings` `:274`, `RepoOverridePatch` `:418`, `StatusResult` `:476`, `DelegationCount` `:163`.

- `public enum DepsShare: String, Codable, Sendable, Equatable { case off, auto }`.
- `AppSettings` gains `depsShare: DepsShare`; `AppSettingsPatch` gains `depsShare: DepsShare?` (and the `init` parameter, default `nil`).
- `RepoOverride` gains `depsShare: DepsShare?` (`nil` = JSON `null` = inherits).
- `RepoOverridePatch` gains `depsShare: OverridePatch<DepsShare>` (default `.keep`), with the same `decodePatch` / `encodePatch` and `CodingKeys` as `mergeTarget`.
- `ResolvedSettings` gains `depsShare: ResolvedSetting<DepsShare>`.
- `StatusResult` gains `deps: [DepsRepoStatus]`; new `DepsRepoStatus`, `DepsOutcomes`, `DepsRefusal` structs, field names as in 1.2 (`newestSeedAt: String?`, an RFC 3339 string like `DaemonInfo.startedAt`).
- **Tolerant decoding [PROPOSED]:** every **new** response field decodes with `decodeIfPresent` and a default (`depsShare` off, `deps` empty, `ResolvedSettings.depsShare` effective off), so an app newer than a still-running daemon (the login item can outlive an app update) reads the old reply instead of failing the Settings screen. The schema says "required"; the client is deliberately more forgiving than the validator. The round-trip golden test is unaffected (the goldens contain the field).

`app/Sources/Settings/*` (the views and the model's `save` paths) is **not** changed here (checklist J).

### 1.8 CLI

A new subcommand in `crates/cli/src/args.rs` (the `"deps"` arm, `:252`), `crates/cli/src/commands.rs` and `crates/cli/src/deps.rs`:

```text
treepool deps share                      show the effective value, and where it comes from, for the repository of the current directory
treepool deps share auto|off [<repo>]    set this repository's override (settings.set repo_override.deps_share)
treepool deps share inherit [<repo>]     clear the override (settings.set ... null)
treepool deps share --app auto|off       set the app-wide default (settings.set app.deps_share)
```

`<repo>` is resolved the way `pause` and `resume` resolve it (`resolve_repo`, `commands.rs:76`). `treepool deps status` is **unchanged and stays local and read-only**: it does not call the daemon and does not need it. `deps share` does need the daemon (it changes settings); with the service down it prints the existing "not running" error and changes nothing. The two commands print each other's name in their help so a user who wants to see results finds `deps status`. Today the CLI has **no settings command at all** (`grep` of `args.rs`/`commands.rs`: only `status`, `coverage`, `doctor`, `enroll`, `pause`, `resume`, `release`, `inventory`, `deps status`, `shim`, `service` [measured]), so this is the first.

### 1.9 Files the PR may touch (the owned paths)

`api/schema.json`; the six goldens of 1.3; `crates/daemon/src/server.rs`, `server/repos.rs`, `marker.rs`, `deps_report.rs` (remove the `allow(dead_code)`), their test files, `stub.rs` only if its tests need a key added; `app/Sources/Client/Models.swift` and `app/Tests/TreepoolAPITests/`, `app/Tests/TreepoolClientTests/`; `crates/cli/src/{args,commands,deps}.rs`; the tests `crates/git-shim/tests/deps_hook.rs` and a new byte-pin test **only if** the bytes are not already pinned there (it reads the file the daemon will write; read-only otherwise). **Not touched:** the shim source, `crates/core/` (it is used, not edited), `crates/daemon/src/registry/`, `app/Sources/Settings/`, `docs/` except one status line in the design's section 6.2 and the evidence file below.

## 2. Why each part is needed, and the alternative of not changing the schema

| Part | Why it is needed | What is lost without it |
|---|---|---|
| `deps_share` per repository (`RepoOverride`, patch, resolved) | The owner's goal: turn Tier B on for one repository from the app or the CLI instead of editing a file inside `.git`. The shim cannot read the daemon's settings (D2: it is in-process and daemon-optional), so the daemon's job is to **write the one file the shim reads** and to keep it right across restarts, pause and re-enroll | The switch stays a hand-made file. It works (it is how the alpha is run), but no UI can set or show it; a user cannot tell from the app whether Tier B is on |
| `deps_share` app default (`AppSettings`, patch, `app_default`) | One switch for O1 (default for the pilot) after T3, with no second frozen change | A later "on for eligible repositories" decision needs another change request |
| `diagnostics.status.deps` | Issue #167 and design 6.3: the coverage-style answer to "did it work, and if not, why" and "how big is the seed". The daemon already computes it (`deps_report::counts`, `status::seeds`) and discards it | The app shows nothing about seeds. The numbers exist only in `treepool deps status` in a terminal. The disk saving itself is still visible on the Space screen (shared and private bytes), because T2b already made the seeds directory an owner [measured: `space_report.rs:125`] |

**The alternative: no schema change (CLI-local).** Keep `deps-share` as it is, keep `treepool deps status` as it is, and add `treepool deps share on|off [<repo>]` as a **local command that writes the file** (the same atomic write as 1.5, in the CLI, no daemon, like `deps status`, which already finds the Git directory by reading `.git`). No frozen file, no gate, **effort S**. What is lost, exactly: (1) the app cannot turn it on or off or show it; (2) there is no app-wide default; (3) the registry does not know the setting, so `sync_markers`/enroll cannot repair a lost file and the daemon cannot report "on" in `repos.list`-style views; (4) no seed or outcome counts in the app; (5) two tools would own one file if the daemon ever starts writing it, so adopting the schema later means doing 1.5's adoption rule anyway. What is **not** lost: Tier B itself, its safety, its disk accounting, and `deps status`. This is a real option if the owner prefers not to open a frozen-file window now (section 6).

## 3. Compatibility

- **Protocol string `treepool/0` stays** (R1 renames it later, [R1 section 1.1](r1-rename-to-tadpole.md)); no version bump. The additions are required fields in **responses** and optional fields in **requests**.
- **Old client, new daemon.** The Rust CLI reads replies as untyped JSON and ignores unknown keys [inferred from `commands.rs`, which indexes by name]. Swift's `JSONDecoder` ignores unknown keys by default. So a client built before this change reads the new replies and never sends `deps_share` [inferred; test 15 of section 4 shows it for Swift by decoding the new goldens with the old struct definitions].
- **New client, old daemon.** An old daemon rejects `deps_share` in a `settings.set` patch as an unknown key (`invalid_params`; `unknown_keys` at `server.rs`) **and changes nothing**, because validation happens before any write [measured: `settings_set` validates first]. A new client reading an old reply is covered by the tolerant decoding in 1.7.
- **Defaults off, everywhere.** Missing key = `off`; the daemon writes no file for `off` unless one exists already; the shim treats a missing, unreadable or any other content as `off` [measured: deps_hook.rs]. A repository whose owner never touches the setting behaves exactly as today, byte for byte.
- **Storage.** No SQL change (1.6). An older daemon ignores the keys.
- **R1 (the rename), which is approved and not started.** If T2c lands first (checklist H, recommended): R1 renames the directory `<git common dir>/treepool/` to `tadpole/` with `rename(2)`, which moves `deps-share` and `deps/` with it; R1's request lists the file names inside as "`enabled`, `journal.log`, `ops/`, `swap/`, `spool/`" and does not name `deps/` or `deps-share`, so R1's migration test must also assert that **both survive the move** [PROPOSED: one added assertion, in R1]. R1's golden count ("20 of 66") is a count of files carrying the old envelope key or product strings; T2c edits `settings.set.request.json` and `diagnostics.status.response.json`, both on R1's list, so R1 recounts against `main` after T2c merges (R1's own risks section already says "anything merged between W6 and R1 gets renamed by R1"). The two requests must not be in flight together: both edit the same frozen files.
- **Shim.** Unchanged. It already reads the file the daemon will write. The shim's behaviour with `off`, an absent file and a hand-written file is unchanged.
- **Recorded evidence.** No measurement, no gate report and no earlier decision is changed. The design's CR-DEPS-1 text stays as written and gets a link to this file; its CR-DEPS-2 text is **superseded by section 1.2 and is marked so**, not deleted. CR-DEPS-1 also said to regenerate `events.settingsChanged.*`; that is **not needed** (the notification carries no value, section 1.1), and its list of daemon files (`server/repos.rs`, `registry/`, `stub.rs`) is narrowed to 1.4 (`registry/` has no change).

## 4. Tests that will be written first (red before the change)

All on disposable fixture repositories and temp directories; no network, no package manager, no launchd. Written and run **before** the implementation so each fails for the stated reason.

**Schema and goldens** (the existing machinery fails first, which is the point)
1. Edit the six goldens and the schema together as the first commit; run the daemon's golden/schema tests and the Swift round trip: the Swift round trip **fails** (models lack the fields) and the Rust ones **pass** only after the handlers return the new fields. Nothing is weakened: `golden_set_is_complete_and_has_nothing_extra` and "every golden request gets a schema-valid reply of the golden shape" stay as they are.

**Settings (daemon)**
2. Defaults: a fresh registry, `settings.get` with and without `repo_id`: `app.deps_share = "off"`, `resolved.deps_share = {off, off, null}`; no marker file exists in any enrolled repository.
3. Set and clear: app `auto` then get; repo override `auto`, `off`, `null`; effective follows "override, else app, else off"; the `repo_overrides` list omits a repository with all overrides absent and includes one with only `deps_share` set.
4. Validation: `"Auto"`, `"on"`, `true`, `1`, `""` for `app.deps_share` and for `repo_override.deps_share` give `invalid_params` with the field names `app.deps_share` and `repo_override.deps_share`; `null` for the **app** value is rejected (no clearing the app default); an unknown key is still rejected; a bad value in one half of a `settings.set` mutates **neither** half.

**The marker (daemon, and a byte pin in the shim)**
5. Bytes: set `auto` writes exactly `auto` (4 bytes, no newline); `off` writes `off`; permissions 0600, directory 0700; the shim's `read_deps_share` reads those bytes as `Auto` and `Off` (pinned in each crate).
6. Fan-out: an app change rewrites only repositories without an override; a repository with its own override is untouched; a paused repository is written; a repository whose Git directory is gone is skipped and the reply succeeds.
7. **Fail closed:** make one repository's `treepool` directory a symlink, then turn the app default from `auto` to `off`: `settings.set` returns `internal_error` "Nothing was changed.", **every marker already rewritten is put back**, and the registry still says `auto`.
8. `sync_markers`: restores a deleted `deps-share` for an `auto` repository; creates no file for an `off` repository without one; **adopts** a hand-written `auto` (nothing stored) as a stored repository override and leaves the file byte for byte; does **not** adopt when an app or repository value is stored (it then writes the stored value); an `enroll`/`resume` writes it beside `enabled`.

**Report (daemon)**
9. `diagnostics.status.deps`: no store gives `[]`; a fixture seed with a marker and a few `events` lines gives one entry whose numbers equal `deps_report::counts` and `status::seeds` for the same directory; an `unsafe` store (symlinked `deps/`) gives `store: "unsafe"` with zero counts and nothing read through the link; two repositories give two entries in registry order.
10. **No private text:** the serialized `deps` array contains no `common_dir`, no path, no file name and no refusal reason that is not `[a-z][a-z0-9_]*`; an events line whose `reason` field holds a path-like string is dropped or refused by the reader [inferred: depends on how `events` is parsed; the test decides and the worker reports].
11. Truncated log: a log larger than 4 MiB gives `events_truncated: true` and counts of the tail only.
12. Bound: one `diagnostics.status` call on a repository with a full 4 MiB log completes in a stated time on the test machine; the number is **reported, not asserted** (compute is not free; no benchmark).

**Swift**
13. `DepsShare` raw values equal the schema's enum (the pattern of D3c's `allCases` test).
14. `RepoOverridePatch` encodes `.keep` as an absent key, `.clear` as `null`, `.set(.auto)` as `"auto"`, and decodes the same three.
15. Compatibility: a reply **without** `deps_share` and without `deps` (the golden of the previous commit) decodes with `off` and `[]`; a reply with an extra unknown key decodes.

**CLI**
16. `args.rs` table: every form of 1.8 parses; `deps share auto extra extra` and `deps share --app inherit` are usage errors; `deps status` forms are unchanged.
17. Against the golden-replay daemon of `crates/cli/tests/support` (as `tests/commands.rs` does for every other command): `deps share auto` sends exactly one `settings.set` with the expected params and `deps share inherit` sends `null`; `deps share` with the service down changes nothing and exits with the existing "not running" error (`tests/not_running.rs` pattern).

**End to end (one, `#[ignore]` unless cheap)**
18. A real daemon over a temp registry and a temp repository: `settings.set` repo `auto`; the shim's own reader sees `Auto`; `settings.set` `null`; it sees `Off`. This is the "settings round trip that writes and removes the marker" of the backlog row.

`scripts/check.sh` (Rust and Swift) must be green; no test is skipped or weakened (charter section 7).

## 5. What this does NOT do

- It does **not** turn Tier B on for anyone. Default `off`; nothing enables it but the user's setting (or the adopted hand-made file).
- It does **not** change the shim, the hook, the seed store, the key, the safety rules or any Tier B behaviour; nor `crates/core/`.
- It does **not** add a method, an error kind, a notification or a wire version.
- It does **not** add a per-worktree dependency figure (dropped, section 1.2) and does not change the Space screen's numbers.
- It does **not** remove seeds. A seed-remove command (issue #167, acceptance 2) is not here; if it is ever a daemon method it is another change request; as a CLI-local command it needs none.
- It does **not** fix the near-cap scan time or the CLI's 30 s wait (issue #167, acceptance 1; those are in `space_report.rs` and `cli`, not frozen).
- It does **not** add app screens: no toggle, no Dependencies row (checklist J, a separate item).
- It does **not** decide O1 (the pilot default), O2 (scripts policy), O3 (who makes a seed) or O4 (reuse rule); T3 and the line-4 evidence are untouched, and line 4 stays "not evaluable" while fewer than 3 census repositories qualify ([brief](../brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold), item 4).
- It does **not** rename anything (R1 does), publish, install or touch the user's caches, `PATH` or any global setting.

## 6. Recommendation and effort

**Recommendation: approve now, with A to J as recommended, in a short gate window before R1.** Reasons:

1. **The decision is made.** The owner chose Tier B as the Node path on 2026-12-08. Without T2c it has no switch and no status except a hand-made file and a terminal command, which is not a releasable product [inferred].
2. **It is additive and safe by default.** `off` is the default in the schema, the daemon, the registry (no key), the shim and the golden examples; an unchanged repository behaves byte for byte as today; an old daemon rejects the new field without mutating anything.
3. **It is small for a frozen change:** one enum, one setting in five existing shapes, one resolved object, one array with a three-level shape, six edited goldens, no new method or error, no SQL. The worker has a complete spec, so the review is a diff against this file.
4. **Doing it before R1 is the cheaper order.** R1 runs alone and rewrites the same frozen files; a T2c after R1 is a second window in the packaging run-up; before R1, R1 only recounts and adds one assertion (section 3). The cost of T2c before R1 is that the owner approves a frozen-file change now rather than at the end.

**The honest counter-argument, which is the reason "defer" is a fair answer:** the design recommended approving after T3 shows the mechanism pays (design [O6](../design/tier-b-dependency-sharing.md#owner-decisions-still-open)), and T3 cannot run yet: only 2 census repositories qualify and line 4 needs 3. If Tier B were parked after T3, `deps_share` and `deps` would remain in the contract doing nothing, and removing them is another frozen change. I judge that risk small: NC-1's registered GO rule passed on 7 repositories with every invisibility check green in 14 of 14 pairs ([brief](../brief.md#2026-12-08-node-dependencies-no-own-package-manager-seed-clone-chosen-pnpm-engine-on-hold), item 4), and the fields are inert when unused. It is the owner's call.

| Option | When it fits | Effort [inferred, rough] |
|---|---|---|
| **Approve now** (recommended) | The owner wants a usable switch and status in the app for the pilot | **M**: about 1.5 to 2 days for one worker: schema and six goldens (small), daemon settings and marker logic with its fail-closed rollback and adoption rule (the bulk), the diagnostics array, Swift models and tests, the CLI command. The backlog row says L; I read it as L only because of the frozen-file review and the Swift part, which this spec makes mechanical |
| **Defer until after R1** | The owner wants R1 and packaging first and is content with the marker file for the pilot | **M** (identical, on the renamed names). Cost: the app has no switch through the pilot and the packaging run |
| **CLI-only, no schema change** | The owner prefers not to open a frozen-file window now | **S**, not gated; section 2 lists what is lost |
| **Never** | Tier B is parked after T3 | none; the marker file and `deps status` stay as an experiment flag |

## 7. How it lands

1. The owner approves this file (reply as in section 0). The orchestrator records the approval in a short docs PR as for D3c (#57) and R1: a [brief](../brief.md) entry quoting the reply, a source id in [sources.md](../sources.md), the backlog line for T2c moved from "Open, gated" and the gate window named; the design's section 6.2 gets one status line.
2. T2c then runs as **one PR** from its own `ao/` branch, opened only after the approval PR is merged, with this file and the approval linked in the body, **not in flight beside R1 or any other frozen-file item**. Tests of section 4 first. `scripts/check.sh` green on Rust and Swift.
3. Merge rule (charter section 4): native review approves the exact head; CI green; the diff touches only the paths of 1.9; **the frozen-file diff matches section 1 line for line** apart from comments and the fixture values of the goldens; a PR whose declarations differ is not mergeable. No evidence file with measured numbers is required (no number is claimed); the PR records the one reported timing of test 12.
4. After merge: the orchestrator's docs PR marks the design's CR-DEPS-2 text as superseded by section 1.2 and links the merged PR. Merging does not authorize the next gate.

If the owner changes any of A to J, the request file is updated first and the approval refers to the updated text; a worker never writes the schema text itself (charter, D3c precedent).

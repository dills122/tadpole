# SHIM-1 shim spool: what the shim leaves for the daemon

2026-12-07 · worker for item SHIM-1 of alpha round 2 · code: `crates/git-shim/src/spool.rs` · feeds the daemon item that reads it (DAEMON-1) and closes the shim side of [2.6](2.6.md) Open (1) and Open (3), and alpha-e2e gap 3 ([alpha-e2e](alpha-e2e.md))

Status: **format v1, written before the code** so the daemon reader can be built from it. The code follows this document; if the two differ, this document is the contract and the code is the bug. Format sections are normative; "Why" sections are explanation. Labels follow the [charter](../../swarm-charter.md) section 7. No timing or size-per-second figure is claimed; the sizes below are limits chosen, not measured.

## Result

Three gaps from [alpha-e2e](alpha-e2e.md), shim side, all in `crates/git-shim/` (plus one e2e test in `crates/conformance/tests/alpha_e2e.rs`). Results are [measured] on this host (macOS, Apple Git 2.50.1, debug build, `--test-threads=2`, host loaded); no timing or size-per-second figure is claimed.

| Gap | What changed | Pinned by |
|---|---|---|
| 1 | A missing commit is Git's implicit `HEAD`, resolved by `handler::resolve_commit`; `start_point` stays `None`. `-b <name> <path>`, `--detach <path>` and `<path>` alone (a new branch named after the path) are taken over. `<path>` alone passes through when the branch exists (Git checks it out), the name is invalid, or a remote-tracking branch has that name (guessRemote). `-B`, `--force`, `--no-checkout`, `--orphan` and an unborn `HEAD` still go to plain Git | `clone_create`: `forms_without_a_commit_are_created_by_clones_and_equal_plain_git` (9 spellings, output, status, refs, worktree, `Managed`), `a_commit_less_form_on_a_detached_head_equals_plain_git`, `commit_less_requests_plain_git_refuses_or_decides_itself_get_plain_gits_answer` (13 refusals and delegations, byte-equal), `an_unborn_head_with_no_commit_is_plain_git`; `alpha_e2e`: `the_forms_without_a_commit_are_created_by_clones_and_equal_plain_git` replaces `known_gap_the_form_without_a_commit_is_plain_git` |
| 2 | `TREEPOOL_GIT_SHIM_EXPLAIN=1` (exactly `1`) prints one `treepool-shim: ...` line to stderr: created, passed through (with the code and plain words), delegated (typed reason), or "did not finish". Default off | `explain_prints_one_line_and_changes_nothing_else` (9 situations: default output equals plain Git, with explain on stderr minus the line equals plain Git), `explain_is_off_unless_the_value_is_exactly_one` |
| 3 | The spool of this document | `a_creation_appends_one_created_line_with_the_documented_fields`, `created_lines_name_the_form_and_the_target`, `a_backend_delegation_appends_a_delegated_line_with_the_typed_reason`, `flags_the_backend_cannot_reproduce_append_a_delegated_line`, `a_refusal_or_a_decline_is_a_declined_line_and_never_a_delegation`, `nothing_is_written_unless_the_repository_is_enabled`, `an_unwritable_spool_never_changes_git_or_fails_it` (file, symlink, directory, read-only), `a_fifo_in_place_of_the_spool_file_does_not_block_the_shim`, `the_spool_rotates_at_the_size_cap_and_keeps_two_files`, `a_launcher_label_that_is_not_plain_is_not_recorded`, `two_shims_at_once_append_whole_lines`; unit: `spool::tests`, `report::tests::every_delegate_reason_has_the_documented_wire_name` (each wire name must appear in this file) |

[measured] `treepool-git-shim`: lib 50, `clone_create` 36, `shim` 25, `signals` 3, `conformance` 6, all passed; `treepool-conformance --test alpha_e2e` 4 passed.

The explain line and the spool are written by the shim after the decision and never change what Git prints or returns: every test above compares against plain Git. The shim still never writes the index, never needs the daemon (D2), and writes nothing in a repository whose marker is not exactly `enabled`.

### Not done, on purpose

- **No daemon code.** The reader, the periodic and hinted reconcile and the ledger feed are DAEMON-1. The cursor and dedupe rules are in "Reading rules".
- **Flag delegations cost one Git call.** A `worktree add` with `--force`, `-B`, `--orphan` or `--no-checkout` makes the shim ask Git for the common directory (one `git rev-parse`) so it can write the `delegated` line; nothing else the parser declines does. A bundled short flag (`-fd`) is not recognized and leaves no line [chosen].
- **`-B` as a separate worktree form** is still not taken over: it needs plain Git's reset semantics.
- `docs/alpha.md`, `scripts/alpha-smoke.sh` (UX-1) and `alpha-e2e.md` (history) still describe the commit-less form as a gap; I did not edit them.

## What it is

After the shim handles or hands over a `worktree add` in an **enabled** repository, it appends one line of JSON to a small per-repository file. The daemon reads those files to learn about worktrees the shim made (so `inventory` and `status` need no pause and resume), to count delegations per typed reason, and to see which launcher called.

It is a one-way, best-effort note. The shim never waits for the daemon, never needs the daemon to exist (decision D2), never writes the registry or any index, and never fails or slows a Git command because of it: every error while writing is dropped silently.

## Where

`<git common dir>/treepool/spool/` where `<git common dir>` is what `git rev-parse --path-format=absolute --git-common-dir` prints (shared by every linked checkout of one repository, the same place as the `enabled` marker of [1.6b](1.6b.md)).

| File | Role |
|---|---|
| `events.jsonl` | the current file. Append only |
| `events.old.jsonl` | the previous file, after one rotation. Never written again |

Both are optional. A missing file means no events. The directory is created by the shim (mode `0700`, files `0600`) only when `<common>/treepool/` already exists as a real directory (not a symlink) **and** the `enabled` marker there reads `enabled` (exactly the rule of [1.6b](1.6b.md): `paused`, missing, unreadable or malformed means the shim records nothing). A `spool` entry or an `events*.jsonl` that is a symlink or not a regular file is never followed and nothing is written. The shim opens with `O_NOFOLLOW | O_NONBLOCK` so a planted FIFO cannot block it.

Nothing is written in a repository that is not enrolled, so a plain repository never grows a `treepool/` directory because of the shim.

## One line

A line is UTF-8 JSON, one object, terminated by one `\n`, at most **2048 bytes** including the newline. It is written with **one `write(2)`** on a file opened `O_APPEND`, so concurrent shims interleave whole lines on a local APFS volume [inferred: POSIX makes an `O_APPEND` write land at the end; a short line is in practice not split]. No lock is taken. A reader must still treat the file as untrusted text: see "Reading rules".

Common fields (every kind):

| Field | Type | Meaning |
|---|---|---|
| `v` | integer | format version, `1` |
| `id` | string | `"<unix ms>-<shim pid>-<n>"`, `n` a per-process counter from 0. **Unique per event**: two shims running at once have different pids even within one millisecond, one process never repeats `n`, and rotation does not enter the id, so it stays unique across `events.jsonl` and `events.old.jsonl`. Treat it as an opaque string for dropping a duplicate line; not a secret, not an ordering |
| `at` | integer | unix seconds when the shim finished (the shim's own clock; a reader clamps a future value to its own now, as [2.6](2.6.md) does) |
| `kind` | string | `created`, `delegated`, `declined` or `failed` |
| `repo` | string | the git common dir, absolute, as above. Redundant with the file's location; a reader trusts the location and may compare |
| `launcher` | object | who called, below |

`launcher` carries **facts**, not a verdict; the daemon maps them to a launcher name (see "Launcher identity"):

| Field | Type | Meaning |
|---|---|---|
| `label` | string or `null` | the value of the environment variable `TREEPOOL_LAUNCHER` in the shim's environment, if set and it matches `[A-Za-z0-9._-]{1,64}`; otherwise `null` |
| `shim_dir` | string | absolute directory of the shim executable that ran (its `current_exe`, the directory part), or `null` if it cannot be read |
| `parent_pid` | integer | the shim's parent process id when it started |
| `parent_exe` | string or `null` | the **final path component** of the parent's executable (for example `claude`, `node`, `ao`, `zsh`), or `null` if it cannot be read. Never the full path, arguments or environment |
| `app` | string, **optional** | **Added 2026-12-09 (additive; owner answer L3, [launcher-setup](../../design/launcher-setup.md) section 8).** The name, never the path, of the first `<Name>.app` folder in the parent's resolved executable path, for example `Claude.app`, `ChatGPT.app`, `Visual Studio Code.app`. **Absent** (not `null`) when the parent is not inside an app bundle or the name is longer than 100 bytes, so a line the shim wrote before this change and a line without an app are the same bytes. A reader must accept a line with or without it |

Per kind, in addition:

| `kind` | Written when | Extra fields |
|---|---|---|
| `created` | the shim created the worktree through the clone backend and finished | `path` (string, absolute worktree path, as the shim registered it), `target` (`"new_branch"` or `"detached"`), `branch` (string, only with `new_branch`), `form` (`"explicit_commit"`, `"implicit_head"` for `-b`/`--detach` without a commit, or `"auto_branch"` for `add <path>` with no `-b` and no commit, which names the branch after the path's last component) |
| `delegated` | the clone backend returned `Delegate(reason)` and plain Git ran, or the request carried a flag the backend cannot reproduce (`--force`/`-f`, `-B`, `--orphan`, `--no-checkout`) | `reason` (string, exactly a `reason_wire_name` of `crates/daemon/src/coverage.rs`: `force_flag`, `reset_branch_flag`, `orphan_flag`, `no_checkout_flag`, `sparse_checkout`, `partial_clone`, `submodules`, `transforming_attributes`, `transforming_config`, `post_checkout_hook`, `hooks_unresolved`, `stale_facts`, `facts_unavailable`, `start_point_moved`, `no_source`, `volume_unsupported`, `volume_unknown`). A test in the shim pins this list against core's `DelegateReason` |
| `declined` | the shim handed the request to plain Git for a reason that is **not** a typed delegation (the commit-ish names no commit, the path form is one the shim leaves to Git, a start point that may set up tracking, a bare repository, a refusal plain Git words itself such as a path that exists or a branch that exists) | `why` (string, a short snake_case code, see below; **not** an enum the daemon must know) |
| `failed` | work began and did not finish (the unfinished worktree is kept and journaled, `Pending`) | `path` (string), `op` (string, the operation id, absent if none), `no_space` (boolean), `cause` (string, optional: the failed Git command, its exit status and the first lines it printed, one line, absent when none was recorded; added 2026-12-08) |

`declined.why` codes in v1 (only written for an enabled repository whose Git common directory the shim could read): `not_utf8`, `path_form`, `bare_repository`, `cancelled`, `not_resolvable` (the start point, or an unborn `HEAD`, names no commit), `tracking_possible`, `tracking_unknown`, `tracking_setting`, `tracking_rebase`, `branch_config_present`, `git_version_unverified` (added 2026-12-08, SHIM-2: a remote-tracking start point the shim does not word exactly), `branch_exists` (`add <path>` would check an existing branch out), `branch_name_invalid`, `remote_branch_guess` (a remote-tracking branch has the name `add <path>` would derive), `refused_path_exists`, `refused_branch_in_use`, `refused_invalid_request`, `refused_volume_offline`, `refused_busy`, `refused_other`, `message_locale` (added 2026-12-10, audit C F12: the message locale may not be English, so Git words its own lines), `branch_name_ambiguous` (added 2026-12-16: `-B` names something Git would read as more than the one branch, so Git words its own lines). A reader must accept any other string. A repository that is not enrolled or is paused gets no line at all.

**Updated 2026-12-16 ([#890](https://github.com/dills122/tadpole/issues/890)).** This supersedes the reason-only rule below for `injected_config_not_allowed`. Two optional v1 strings are `key` (the first rejected section and setting name, with any subsection replaced by `<scope>`) and `path` (the requested absolute worktree destination when parsed). Omit unsafe or oversized details. Never persist config values. A decline records intent before Git runs and creates no ledger entry. Other early declines keep the previous format.

**Updated 2026-12-15 ([#874](https://github.com/dills122/tadpole/issues/874)).** The earlier rule that only supported forms and specific flags get a repository lookup is superseded. Recognized adds can now also record `unsupported_form`, `injected_config_not_allowed`, `malformed_injected_config` and `redirected_environment`. For these early declines and early `path_form` or `not_utf8` decisions, only `v`, `id`, `at`, `kind` and `why` are present. The reader already accepts missing `repo` and `launcher` fields and uses the spool location to identify the repository. No path or injected setting is added. See the [shim policy](../../architecture/02-shim.md#indexed-settings-and-codex-desktop).

A path or branch that is not valid UTF-8 is written with U+FFFD in place of each invalid byte (lossy).

Example lines (wrapped here for reading; on disk each is one line):

```json
{"v":1,"id":"1765065600123-4242-0","at":1765065600,"kind":"created","repo":"/work/r/.git","launcher":{"label":null,"shim_dir":"/tmp/shims/claude_cli","parent_pid":4100,"parent_exe":"claude"},"path":"/work/wt","target":"new_branch","branch":"feat","form":"implicit_head"}
{"v":1,"id":"1765065700456-4390-0","at":1765065700,"kind":"delegated","repo":"/work/r/.git","launcher":{"label":"orchestrator","shim_dir":null,"parent_pid":812,"parent_exe":"ao"},"reason":"reset_branch_flag"}
{"v":1,"id":"1765065800789-4411-0","at":1765065800,"kind":"declined","repo":"/work/r/.git","launcher":{"label":null,"shim_dir":"/tmp/shims/x","parent_pid":3,"parent_exe":null},"why":"refused_path_exists"}
```

## What the spool does not hold

No file contents, no commit ids or messages, no file listing of the repository, no arguments of the Git command, no environment other than `TREEPOOL_LAUNCHER` (when well-formed), no user or host name. It does hold a worktree path (`created`, `failed`) and the shim's own directory (`shim_dir`): these are paths on the machine that already appear in `git worktree list`. A string longer than 512 bytes is cut at a character boundary and the whole line is then dropped if it still exceeds 2048 bytes.

## Size and rotation

- Each file is capped at **256 KiB**. Before appending, if `events.jsonl` is at least that size, the shim renames it to `events.old.jsonl` (replacing the previous one) and appends to a new `events.jsonl`. At most 512 KiB per repository plus one line. [chosen, not measured] A typical line is 300 to 500 bytes, so a file holds roughly 500 to 800 events.
- **Fail closed:** if a file at the cap cannot be rotated (a read-only spool directory, a directory at `events.old.jsonl`, a lost race), the shim drops the event rather than append, so a file never grows past the cap (checked on the opened descriptor).
- Rotation is two shims racing at worst: the shim re-checks that `events.jsonl` is still the file it measured before renaming, which narrows but does not close the window. A lost rotation can drop the previous file's events; it can never corrupt a line.
- There is no truncation in place and no deletion by the shim. The daemon may delete either file after it has consumed it (see below); a missing file is normal.

## Reading rules for the daemon

1. **Treat every byte as untrusted.** Open with `O_NOFOLLOW`; require a regular file; read at most 256 KiB + 2 KiB per file per pass.
2. **Only whole lines.** Process up to the last `\n`. A final fragment without `\n` is an append in progress or a torn write: leave it for the next pass and do not advance the cursor past it.
3. **Skip, never abort.** A line that is not valid UTF-8 JSON, is not an object, longer than 2048 bytes, has `v` other than `1`, an unknown `kind`, a missing or wrongly typed required field, is skipped and the next line is read. Unknown extra fields are ignored. An unknown `declined.why` or `launcher` field is accepted.
4. **Cursor per file identity.** Remember `(device, inode, byte offset)` per repository. On a pass: if `events.jsonl` has the remembered inode, read from the offset; if it has another inode, the file was rotated: read the remembered inode's file (now `events.old.jsonl`) from the offset to its end, then the new `events.jsonl` from 0. If neither matches (first pass, or the daemon was down through a rotation), read `events.old.jsonl` then `events.jsonl` from 0. A file shorter than the offset restarts from 0. Drop a line whose `id` was already seen in this daemon run (bounded set of the last 4096 ids) so a re-read is harmless.
5. **A repository the registry does not know is ignored.** The daemon reads spools only of enrolled repositories whose marker is not `paused`; an event says nothing about enrollment. It never creates a spool, never writes to one except to delete a fully consumed `events.old.jsonl`, and never prunes anything because an event is missing.
6. **What an event may change, and no more.**
   - `created`: the worktree at `path` is **hinted**: run a reconcile pass for that repository now (the next periodic pass otherwise finds it). The event itself does not set coverage. `Managed` still needs the `treepool-managed` marker of [2.6](2.6.md) in the worktree's Git admin directory; the spool never grants it.
   - `delegated`: `Ledger::record_delegated(repo, reason, at, now)`.
   - `created` also: `Ledger::record_created(repo, at, now)`.
   - `declined`, `failed`: no ledger entry (they are neither a creation nor a typed delegation; [2.6](2.6.md) "One window for both sides of the rate"). `failed` is a hint to run reconcile.
   - Every kind: `LauncherBook::observe(launcher, at, now)` when the launcher can be named (below).
7. **No clock trust.** Clamp `at` to `now`; ignore events older than the 7-day window ([2.6](2.6.md)).
8. **Memory bound.** The ledger's own 100,000-event bound applies. Counts from before a restart are re-read from the two files only (at most ~1,600 events); older counts are lost, which under-counts and never over-counts ([2.6](2.6.md)).

## Launcher identity

The 2.6 design left the rule open ("parent process name, an environment variable the launcher sets, or a per-launcher shim directory", [2.6](2.6.md) Open (3)). The shim records all three facts and decides nothing. Proposed mapping for the daemon, first match wins [inferred, not run against a live launcher]:

1. `launcher.label` equal to a wire name of `Launcher::wire_name` (`orchestrator`, `claude_cli`, `codex_desktop`, `plain_terminal`, and since 2026-12-09 `claude_desktop`, `codex_cli`, `opencode`, `cursor`, `vscode`, `jetbrains`). A launcher that can set an environment variable names itself with `TREEPOOL_LAUNCHER=<wire name>`. This is explicit and wins.
2. The **last component of `launcher.shim_dir`** equal to a wire name (one shim directory per launcher: `<root>/claude_cli/git`, `<root>/orchestrator/git`). This is the simplest and needs no process inspection, as [launcher-check](../../launcher-check.md) suggests.
3. `launcher.parent_exe`: `claude` gives `claude_cli`; `codex` gives `codex_cli` (added 2026-12-09); `ao` or an `ao`-prefixed name gives `orchestrator`. These names win even when the program sits inside an app (the Codex command-line program bundled in the ChatGPT app is `codex_cli`).
4. **`launcher.app`** (added 2026-12-09): the daemon maps the app name with a table of its own: `ChatGPT.app` gives `codex_desktop`, `Claude.app` gives `claude_desktop`, `Agent Orchestrator.app` gives `orchestrator`, `Cursor.app` gives `cursor`, `Visual Studio Code.app` gives `vscode`, `OpenCode.app` gives `opencode`, and a JetBrains IDE's app (`IntelliJ IDEA.app`, `IntelliJ IDEA CE.app`, `WebStorm.app`, `PyCharm.app`, `GoLand.app`, `CLion.app`, `Rider.app`, `RustRover.app`, `PhpStorm.app`, `RubyMine.app`, `DataGrip.app`, `DataSpell.app` and a few more) gives `jetbrains`. This is what names a `node` or Electron parent that was unnamed before [inferred: whether the parent of a real Codex or Claude desktop `git` call runs inside the `.app` is [unverified] until the hand tests of the launcher design, section 11].
5. An interactive shell (`zsh`, `bash`, `fish`, `sh`, `dash`) gives `plain_terminal`.
6. Otherwise the launcher is unnamed: the event still counts for the ledger and observes no launcher. The Claude desktop app's own `claude` program (under `~/Library/Application Support/Claude/`) is named `claude_cli` by rule 3, because the shim records only the final path component.

The shim never reads the process table beyond its parent's executable name, never walks to grandparents, and never runs `ps`. On macOS the name comes from `proc_pidpath`; elsewhere from `/proc/<pid>/exe` or `null`.

## Why one file, JSON lines, no daemon call

- **D2.** A daemon call would make the shim need the daemon or wait for it. A file append works with the service stopped and costs one `open` and one `write`.
- **Torn and untrusted input.** One line per event with a hard size and a whole-line rule means a partial write costs at most one event.
- **Two files, not a log of segments.** The daemon needs recent history across its own restart, not an archive; the Git journal and the registry are the record.
- **Facts, not names.** The launcher mapping is a policy that will change as launchers are verified; keeping it in the daemon means no shim release for it.

## Open

1. The launcher mapping above is a proposal; no live launcher was run to confirm that `parent_exe` is what is claimed for Codex desktop or Orchestrator [unverified].
2. A `created` event is written after the clone backend finished and before the shim prints its Git-style lines. A shim killed between the two leaves a worktree and a `created` line and no output, which is the same as any kill during output.
3. `events.old.jsonl` is not deleted by the shim. A repository that has been quiet for months keeps up to 512 KiB of old events. `treepool release --purge` (UX-1) removes the whole `treepool/` directory, spool included.

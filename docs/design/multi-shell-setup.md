# Choosing shells for Tadpole’s Git

[Owner decisions, 2026-12-13](../brief.md#2026-12-13-owner-decisions-on-multi-shell-setup-s128) · [S128](../sources.md) · [#767](https://github.com/dills122/tadpole/issues/767)

The owner approved one reversible line per selected file, explicit bulk apply and separate opt-in shell diagnostics. The interfaces and implementation sequence below are proposals. Multi-file writes are not available yet.

## Why inventory comes first

[Measured in #766](https://github.com/dills122/tadpole/issues/766), 21 of 28 readable processes reached the shim while five worktrees were missed. Login zsh can run macOS `path_helper` after inheriting a shim-first PATH. A fish login setting cannot tell us whether a GUI child runs zsh, imports its login environment or calls Git directly. The original invocation remains unknown. Keep file configuration, process reach and observed worktree creation separate.

## Proposed interfaces

* **Preview.** Use `tadpole setup --dry-run` and structured JSON. Repeated `--shell` selects named families once each. Reject unknown names and mixing named and bulk selectors. `--shells detected` chooses detected supported families. `--shells all` also shows absent supported families as unavailable. Report other discoveries as manual only. Keep every new edit unchecked in the app. Show shell, evidence, reason, target, exact line, create/append/reuse, blockers and undo. A file affects every program that reads it.
* **Future bulk apply (Q5).** Propose `--apply-shell-plan <fingerprint>` alongside the same bulk selector for Setup and Launcher Setup. The read-only preview returns a fingerprint binding the operation, launcher, selection, account, manifest revision, file and target identities, prior contents, exact lines, actions and dependencies. Recalculate under the record lock, print the complete plan again and refuse before writing if anything changed. Only the matching explicit flag authorizes all reviewed shell actions without prompts. It authorizes no other setup step. Neither `--yes` nor `--add-path-line` can substitute for it in bulk mode. Refuse the batch for unsafe, redirected, managed, ambiguous or linked write targets. Select safe files separately or confirm a safe in-home link individually in a terminal. Never force through a blocker. Missing and unsupported shells are informational and never write targets.
* **Future diagnostics (Q7).** Propose `tadpole doctor --shells`. Show first executable Git and competitors on the current PATH, exact lines per file, redirects, possible system reordering and available mixed-process counts. Label unknown per-shell resolution explicitly. Static inspection cannot reconstruct a login PATH. Only a separate `--probe-shell <name>` with a startup-code warning may run the reviewed executable. Bound its time and output, distinguish login and interactive modes and avoid printing environments. Keep ordinary doctor quiet about unused shells. Apply the same opt-in rule to existing launcher login probes in the verification step.

## Proposed discovery and file rules

Use the account shell and inherited `$SHELL` as separate signals. Show disagreement. Inspect absolute entries in `/etc/shells`, PATH directories and standard system and Homebrew locations for executable files. Group versions by family but retain invocation names. An allow-list entry may be stale, and a profile may outlive the shell. Never run a discovered binary or source a profile during discovery.

Recommend the supported login shell, installed zsh and supported families with specific startup files. Prefer the account setting, with a labelled environment fallback. A shared `.profile` alone does not recommend bash. See [install §5.3](install-and-setup.md#53-the-path-line).

* Use `~/.zprofile` after system login initialization. Interactive `.zshrc` and later `.zlogin` can reorder PATH again. Non-login zsh may skip the profile.
* Use the first existing bash login profile in `.bash_profile`, `.bash_login`, `.profile` order. Block on an unreadable or ambiguous earlier entry. Create `.bash_profile` only if all are absent (#516).
* Use `~/.config/fish/config.fish` after snippets. Keep the existing process-scoped fish line. Treat non-default config roots as redirects.
* Prefer manual guidance for generated or managed files. Display link destinations, check parents too and never replace a link. Unknown ownership, collisions, dangling links and special files block edits. A literal match alone gives no deletion rights.

## Proposed recovery and delivery

1. Ship passive CLI inventory and typed preview, with no new write path. Test on disposable homes with fake binaries, redirected roots, duplicate versions, stale entries, symlinks and competing profiles. Verify byte preservation and that no discovered shell runs.
2. Ship compatible readers before enabling versioned writes. Preserve each original file, exact line, creation flag, setup claim and launcher references. Treat uncertain legacy origin as requiring review. Protect rollback from older writers losing records. Never add a shell during updates.
3. Journal each file before acting. Check the shim and target again, read back and persist each result. On interruption distinguish completed, uncertain and untouched files. Never overwrite unrelated edits. Undo drops dependencies per file. Keep shared or setup-owned lines on launcher undo. Uninstall removes only unique exact owned lines and deletes a created regular file only if empty afterwards.
4. Add the app checklist and per-launcher review, including mixed reach, and the opt-in diagnostics above. Test stale confirmations, interrupted batches, migration, rollback, shared ownership and every #766 process state. The user relaunches apps. Absolute Git paths and embedded Git can still bypass the shim.

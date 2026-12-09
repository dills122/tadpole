# Launcher coverage · 2026-12-05

Scope is local macOS, Apple Git 2.50.1. This round checks executable selection only. [Sources](sources.md)

## Agent Orchestrator 0.15.9

Source at the bundled ao version commit [S13] uses a common Git workspace adapter before handing the workspace to the selected harness. Default binary is git with Go exec.CommandContext. Arguments start with -C repo worktree add, then optional --force, and either path branch or -b branch path base. The daemon launch PATH puts ~/.local/bin ahead of /usr/bin. High confidence for both providers with the default adapter and binary. No live spawn tested. Nested agent commands are separate.

## Codex desktop 26.1201.41126

Inspected .vite/build/worker.js inside the installed ChatGPT app.asar. Normal creation calls nm with worktree add --detach path revision [S12]. It prefixes git and configuration overrides including safe.bareRepository=explicit, core.hooksPath=/dev/null and core.fsmonitor. The separate restore path uses -d --no-checkout. Preserve those settings and pass restore through untouched.

The GUI launch PATH was system-only. Two Codex child processes had ~/.local/bin before /usr/bin. All resolved to /usr/bin/git. The bundled CLI reports 0.174.0-alpha.17. No desktop creation traced. Launch environments from ps are snapshots and do not establish the worker's effective PATH or later changes. A shell command inside a chat is a separate route.

## Claude Code CLI 2.1.337

Observed interception with a synthetic empty repository, no remote, empty temporary HOME, global/system Git config disabled, invalid test key and loopback API endpoint. Fixture built with git init and git commit --allow-empty -m probe, HEAD 5edfbd2f6abee7c91f605cdd6a6d681565bd1075. Invoked the installed claude --worktree probe --print /exit with a temporary bin first on PATH. Its git script forwarded to /usr/bin/git except at worktree add, where it printed PROBE_STOP and exited 72. Claude surfaced PROBE_STOP. git worktree list showed only the original fixture. Sanitized invocation follows.

```text
git -c … -c checkout.workers=10 worktree add --no-track -B worktree-probe <fixture>/.claude/worktrees/probe <HEAD>^{commit}
```

Installed code also contains --no-checkout variants. WorktreeCreate replaces the built-in route [S14]. No desktop or subagent interception test. This proves lookup only.

## Next gate

Use a temporary forwarding wrapper scoped to a disposable project and the actual launcher. Confirm one desktop creation and one Orchestrator worker per harness. Record only a hit marker and option names. Preserve all global arguments, environment and security overrides. Avoid changing system Git or installing a global shim. Pass through unsupported forms before any mutation. Then test checkout equivalence and disk savings.

## Follow-up experiment · 2026-12-05 [S16]

This supersedes the earlier untested status for Orchestrator and the desktop worker. Criterion was a forwarding wrapper hit during creation, Git exit 0, registration at the fixture commit, matching probe.txt and empty porcelain status. No storage optimization was attempted.

Local macOS, Apple Git 2.50.1. Disposable repository on main with one file containing probe and a newline, no remote, HEAD 77045a314a75edcc9628ee6801736d286459d86f. The temporary executable named git scanned for consecutive worktree and add arguments, forwarded the original argument vector to /usr/bin/git, recorded only parent PID and return code on that route, and returned the original status. Other calls exec'd /usr/bin/git.

| Route | Wrapper parent and Git exit | Result |
| --- | --- | --- |
| Orchestrator Codex | 82269 / 0 | Idle worker probe-1, test-codex branch, clean |
| Orchestrator Claude Code | 83261 / 0 | Idle worker probe-2, test-claude2 branch, clean |
| Desktop worker, wrapper first | 83006 / 0 | Detached, clean |
| Desktop worker, system-only PATH | No hit | Detached, clean |
| Desktop worker, replayed utility PATH with wrapper immediately before ~/.local/bin | 84865 / 0 | Detached, clean |

### Orchestrator method

Bundled ao 0.15.9 with temporary HOME, AO_DATA_DIR, TMPDIR, tmux socket name and AO_PORT=58439. Global and system Git config disabled. Used ao daemon, then ao project add --id probe --path <fixture> --default-branch main. Used ao spawn --project probe --harness <codex or claude-code> --mode tui --name <name> --branch <branch> --permission default --skip-agent-check with no prompt. Wrapper parent matched each daemon PID.

Without credentials Codex stopped before creation. Claude reached Git (79462 / 0) but rolled back after a readiness failure. Retried after restarting only the test daemon with a placeholder Codex API key saved in the disposable home and a placeholder Anthropic key with loopback endpoint for Claude. No model task requested. Verified worktrees with git worktree list, cmp and git status --porcelain. Killed only the two test sessions and stopped the isolated daemon. Original daemon PID 1400 remained running.

### Desktop method and limit

ChatGPT desktop 26.1201.41126. Ran the unmodified .vite/build/worker.js from app.asar in Node 22.23.3 worker_threads, with a test host acknowledging the root-ready callback. Sent the local create-worktree request for main with a temporary worktreesRoot, synced branch disabled and no setup script. Worker SHA-256 c52456f22dabf632e3bb3c56003fdd872036a8cffd565addc54a9d4d55d2e274.

Both live desktop Node utility processes showed the same launch PATH, starting with ~/.local/bin. The replay inserted the temporary bin at that position without writing to ~/.local/bin. The live app uses an Electron utility process and can update its environment. This experiment exercised the desktop creation code directly, outside the GUI. It does not prove the effective environment on a live GUI click. No app restart, global installation or login changes were needed.

Next test checkout parity and physical allocation with a clone backend in the disposable daemon. Keep live GUI coverage conditional.

## Shim PATH setup per launcher · 2026-12-06 (item 2.6)

These are instructions for the owner or a test run. Nothing in the repository installs the shim, edits a profile or changes a launch environment, and no worker puts anything on the owner's PATH. The earlier sections of this file are the evidence for each route; [coverage evidence](gates/evidence/2.6.md) says how a miss is detected.

The shim is the binary named `git` built from `crates/git-shim`. Put it in its own directory, `<shim-dir>`, next to a `git-shim.conf` with one line, `real_git = /usr/bin/git` (an absolute path; with no valid pin the shim fails closed). `<shim-dir>` must come **before** every directory that holds a `git`, including `~/.local/bin` and `/usr/bin`. An enrolled repository is intercepted only when its marker says `enabled`; anywhere else the shim runs the real Git unchanged.

| Launcher | Where its `git` is looked up | What to set | Status |
| --- | --- | --- | --- |
| Orchestrator (`ao` daemon) | The daemon's launch PATH, `~/.local/bin` ahead of `/usr/bin` [S13] | Start the `ao` daemon from a shell whose PATH begins with `<shim-dir>`; workers inherit it. Restart the daemon after any change | Wrapper hit for Codex and Claude Code workers in a disposable project [S16] |
| Claude Code CLI | The PATH of the shell that starts `claude`; `--worktree` runs `git -c … worktree add` [S14] | `PATH=<shim-dir>:$PATH claude --worktree <name>`, or export it in that session | Wrapper hit seen with a stop marker [S14]. A `WorktreeCreate` hook replaces the built-in route [S14]; a worktree it makes without a `git worktree add` through the shim is a bypass, reported as Missed |
| Codex desktop | The desktop worker's environment. One observation showed a system-only GUI launch PATH and no hit; a replayed utility PATH with `<shim-dir>` first hit [S16] | Start the app with `<shim-dir>` first in its PATH, for example `open --env PATH=<shim-dir>:/usr/bin:/bin -a <app>` [unverified: not run]. Do not use `launchctl setenv` or a login item: both change system settings | **Human check needed.** Creation code was run outside the GUI only. A live GUI click is not proven |
| Plain terminal | The interactive shell's PATH | `export PATH=<shim-dir>:$PATH` in that session. A profile edit is the owner's decision | Not exercised here; the shim's own tests run it directly |

A route that does not go through `<shim-dir>` is not an error to the shim; it is a miss to the daemon. Two checks need no daemon:

- After a creation from a launcher in an enabled disposable repository, `<common git dir>/worktrees/<name>/tadpole-managed` exists if the shim created the worktree, and does not if plain Git did or the shim handed the request on (see the 1.6b delegation rules).
- `git worktree list` shows the worktree either way. A listed worktree with no `tadpole-managed` file in an enabled repository is what the daemon reports as `Missed`.

Nested agent commands are a separate route [S13]: a launcher may reach the shim for its own `git` and not for a child's. Each route gets its own check.

## Why `claude_cli` and `codex_desktop` read `missed` on a live install · 2026-12-09

Read-only look at an alpha install (spool of one enrolled repository, `ps`, `proc_pidpath`; nothing changed). 106 spool events: 103 from a parent named `ao`, 3 from `zsh`, none from `claude` or any Codex process [measured]. Claude Code's parent name was the version number, because `proc_pidpath` returns the resolved path `~/.local/share/claude/versions/<version>` [measured on two live processes]; the shim now names a `claude/versions/<version>` path `claude`. Codex desktop was not running, and a Dock-started app has a system-only `PATH` [measured for Claude.app; Codex per the 2026-12-05 notes above]; it needs a relaunch with `TADPOLE_LAUNCHER=codex_desktop` and the shim directory first on `PATH` ([install guide, section 7](install.md#7-using-it-with-agents)). Both live results after the fix are [unverified] on a real Mac.

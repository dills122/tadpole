# Launcher setup: how Tadpole finds the coding-agent programs on a Mac and wires each one to the shim

2026-12-09 · worker session treepool-242 · request: the owner's ask of 2026-12-09, relayed by the coordinating orchestrator in a brief kept outside Git (no source id assigned): "if someone installs Tadpole and uses Orchestrator, Claude (CLI and desktop), Codex (CLI and desktop) or similar, Tadpole must DETECT which are installed and offer a Set up button in the app (and the same on the CLI) that wires that harness, shows what it will change, and can undo it." · **Status: design proposal for the owner's decision. Nothing here is decided until a dated line in the [brief](../brief.md) says so.** Every "Proposal L-n" is a recommendation the owner can accept, change or drop. No product code, script, workflow or setting is changed by this document, and the read-only look at the owner's Mac (section 2) changed nothing.

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** a run or command on this Mac with the output named; **[inferred]** read from code or docs, not run; **[unverified]** not checked. A fact read on a vendor page carries **[verified: page]** and the date, 2026-12-09. The Mac was macOS 26.6.2 [measured: `sw_vers`]. Paths use `~` for the home folder; no repository name or private path from the Mac is recorded here.

## 1. Summary

**The problem in one sentence.** A program makes a Tadpole-managed worktree only if the `git` it runs is the shim ([shim design](../architecture/02-shim.md)); today a user must work out, per program, how to make that true, and `tadpole coverage` just says `missed` ([install guide, section 7](../install.md#7-using-it-with-agents)).

**What the look at the Mac found** (details in [section 2](#2-what-is-on-the-owners-mac-measured-read-only)):

1. **The "GUI apps see a system-only PATH" worry is only half true.** The Orchestrator app itself has `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, but the `ao` daemon it starts has the shim folder first [measured: `ps eww` on both]. So the daemon's PATH is not the app's PATH. The cause is probably a login-shell import by Orchestrator [inferred: no Orchestrator source or documentation was read; the app or daemon could set PATH from another source]; only the two PATH reads are [measured]. The Claude desktop vendor page says the same of Claude desktop [verified: Claude Code docs, desktop page, 2026-12-09]; the 2026-12-05 experiment saw Codex desktop's utility processes carry `~/.local/bin` first, which a system-only PATH would not [launcher-check, S16; measured then]. **So for these three, the one PATH line the owner already approved is probably the whole wiring, plus a relaunch** [inferred; the two desktop apps are unverified on a live click].
2. **Detection must not use Spotlight.** `mdls` returned `(null)` for `Claude.app`'s bundle id; `plutil -extract CFBundleIdentifier raw …/Info.plist` returned `com.anthropic.claudefordesktop` [measured]. Read `Info.plist`.
3. **The daemon knows only four launchers** (`orchestrator`, `claude_cli`, `codex_desktop`, `plain_terminal`) [measured: `crates/daemon/src/coverage.rs`, `Launcher::ALL`], and it names a launcher from a label, the shim folder's name, or the parent's executable name only [measured: `spool.rs`, `name_launcher`]. A node or Electron parent is unnamed. Claude desktop, Codex CLI, Cursor, VS Code and JetBrains cannot show up by name today, wired or not.
4. **Two GUI-app routes in the old notes are rejected here.** `launchctl setenv PATH` would change the environment of every app the user starts, and the owner's `launchctl getenv PATH` is empty today, so setting it would replace the default for all of them [measured]. Editing a file inside another app's bundle breaks its signature and is wiped by its update.

**Proposals in one table**

| # | Proposal | Short reason |
|---|---|---|
| L-1 | A **launcher catalog** (a small table in the CLI: id, display name, bundle ids, CLI names, which process to inspect, mechanism) drives detection, the list, Set up and Undo. Detection is read-only. | One source for CLI and app. Section 3. |
| L-2 | Five **states** per launcher, in plain words, from facts only: not installed, installed and not set up, set up and a relaunch is needed, set up and waiting for a first worktree, working (the daemon's `managed`). | Tenet 7: "working" is only what the daemon has seen. Section 3.2. |
| L-3 | **Primary mechanism for apps and CLIs: the existing PATH line** ([5.3 of the install design](install-and-setup.md#53-the-path-line)), reused, plus a relaunch. A launcher's Set up records "relies on the PATH line" and adds the line if it is missing. Undo of one launcher never removes a line another launcher still needs. | Nothing new to write, already approved, already reversible. Section 4.1. |
| L-4 | **Second mechanism, opt-in: `tadpole launch <name>`**, which opens the app with `open --env PATH=…` for that one launch. Writes nothing. | `open --env` exists on this macOS [measured: `man open`]. Works when login-shell import does not. Section 4.3. |
| L-5 | **Third mechanism, later and only if tests need it: a per-app setting** (Claude Code's `env` in `~/.claude/settings.json`; Codex's `shell_environment_policy` in `~/.codex/config.toml`), with preview, a backup copy and an exact-key undo. | Both are real vendor features, but both touch a file full of the user's own settings. Section 4.4. |
| L-6 | **Rejected:** `launchctl setenv`, a login-item that sets it, an app-bundle wrapper or patched app, `sudo`, anything outside `~/.tadpole`, the shell files and (in L-5) two named settings keys. | Reasons in section 4.5. |
| L-7 | **Verification has three tiers:** the configuration is present; the environment of the running program starts with the shim folder; the daemon has seen that launcher make a worktree. Only the third says "working". A guided test uses a disposable repository and the user's own click in the app. | Section 5. |
| L-8 | `tadpole launchers list \| setup <name> \| undo <name> \| verify <name>`, each with `--dry-run` and `--json`, and a **Launchers** section in the app on the existing launcher coverage screen. Every change is previewed in plain words and asked. | Sections 6 and 7. |
| L-9 | **Naming fix needed for the apps to show up:** the shim records the *app name* of the parent's path (`ChatGPT.app`, not a path), and the daemon names more launchers from a small table. | Without it a wired Electron app stays unnamed. Section 8. |
| L-10 | Four slices, each one task and one PR. Slice 1 is read-only detection plus `list` and `verify` (about 2 agent-days); slice 2 is Set up and Undo through the PATH line and the app section (about 3). | Section 12. |

## 2. What is on the owner's Mac (measured, read-only)

Commands used, all read-only: `ls /Applications ~/Applications`, `plutil -extract … raw …/Info.plist`, `mdls`, `which -a`, `ls -l`, `ps -axo pid,ppid,comm`, `ps eww -p <pid>` (output filtered to the names `PATH`, `TADPOLE_*`, `__CFBundleIdentifier`, `XPC_SERVICE_NAME` and nothing else, because a process environment can hold secrets), `launchctl getenv` and `launchctl print gui/<uid>`, and `man open`. No worktree was created, no app was started or stopped, no setting was written.

| Program | Installed here | Bundle id and version [measured] | CLI [measured] |
|---|---|---|---|
| Orchestrator (desktop) | `/Applications/Agent Orchestrator.app` | `dev.agent-orchestrator.desktop`, 0.15.10 | `ao`, in a runtime folder it manages; not in `~/.local/bin` |
| Claude Code CLI | n/a | n/a | `~/.local/bin/claude`, a symlink to `~/.local/share/claude/versions/2.1.341` |
| Claude desktop | `/Applications/Claude.app` | `com.anthropic.claudefordesktop`, 18.57950.1 | none of its own; it keeps Claude Code under `~/Library/Application Support/Claude/claude-code/<version>/` |
| Codex CLI | not on PATH (`which codex` found nothing) | n/a | bundled inside the ChatGPT app: `ChatGPT.app/Contents/Resources/codex-cli/bin/codex`, a shell script that runs `CodexCLI.app/Contents/MacOS/codex`, version 0.174.0-alpha.17 |
| Codex desktop | `/Applications/ChatGPT.app` | `com.openai.codex`, 26.1201.41126 | see above |
| VS Code | `/Applications/Visual Studio Code.app` | `com.microsoft.VSCode`, 1.150.0 | `/usr/local/bin/code` |
| JetBrains | IntelliJ IDEA CE, WebStorm, Rider | `com.jetbrains.intellij.ce` 2025.2.5, `com.jetbrains.WebStorm` 2024.3.1, `com.jetbrains.rider` 2025.2 | none found |
| OpenCode desktop | `/Applications/OpenCode.app` | `ai.opencode.desktop`, 2.4.6 | none found |
| Cursor, Zed, Windsurf | **not installed** (not in `/Applications`; `which` found nothing) | [unverified: their bundle ids are not checked here; read them from `Info.plist` on a Mac that has them] | |
| Others seen | iTerm (`com.googlecode.iterm2`), Xcode (`com.apple.dt.Xcode`), `aider` in `~/.local/bin` (a pipx symlink) | | |

**What each program's process environment looked like** [measured: `ps eww`, PATH only, 2026-12-09]:

| Process | PATH starts with |
|---|---|
| Orchestrator app (pid 644, parent launchd) | `/usr/bin:/bin:/usr/sbin:/sbin` |
| Orchestrator's `ao` daemon (pid 1013, child of the app) | `~/.tadpole/shimbin:…` (the shim first) |
| Claude desktop main process and its helpers | `/usr/bin:/bin:/usr/sbin:/sbin` |
| Claude desktop: any `claude` child | none running; the `claude` processes seen were Orchestrator's |
| ChatGPT / Codex desktop | **not running**: nothing to read |
| `launchctl getenv PATH` (the user's launchd environment) | empty; `launchctl print gui/<uid>` lists only `SSH_AUTH_SOCK` |

Three things follow.

- **The main process of an Electron app is the wrong thing to inspect.** Orchestrator's own PATH is the system one while the daemon that runs `git` has the shell's. The check in [section 5](#5-verification-how-tadpole-proves-it-works) therefore names, per launcher, *which process runs git*, from a catalog, and reads that one.
- **The owner's login shell is fish, and the PATH line is already in `~/.config/fish/config.fish`** [measured: `~/.config/fish/config.fish` contains a Tadpole line; the login shell is fish, though a worker's `$SHELL` reads `/bin/zsh`]. Orchestrator's daemon having the shim first is consistent with Orchestrator running the login shell and reading its PATH. That is [inferred]: no Orchestrator source or documentation was read for it, and what flags it gives the shell (`-l`, `-i`) is [unverified]. It matters: zsh reads `.zprofile` for `-l` and `.zshrc` only for `-i`, so a line in the wrong file works for one app and not another.
- **Orchestrator has no setting for this that was found.** `ao --help` lists no config command [measured]; its harness folder holds only `codex`, `gemini` and `opencode-v2` [measured]. [unverified]: whether a per-project or per-harness environment setting exists inside the app.

Also measured earlier by worker 241 and kept as the ground for this design (findings file kept outside Git; the older runs are in [launcher-check](../launcher-check.md), S16): 106 shim events in one repository, 103 from parent `ao`, 3 from `zsh`, none from `claude` or Codex; `claude` as a running process is `…/versions/2.1.341`, so the shim's parent-name rule `claude` can never match it [measured by that worker with `proc_pidpath`].

## 3. Detection and state

### 3.1 What "detect" means, per launcher (L-1)

Four facts, each read-only, none needing a permission prompt [measured: every command above ran as the user with no prompt].

| Fact | How | Notes |
|---|---|---|
| **Installed** | An app: `Info.plist` of the `.app` under `/Applications` and `~/Applications` (and `/System/Applications` is skipped), matching the catalog's bundle ids. A CLI: the catalog's names looked up on the login shell's PATH and in the usual folders (`~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`), then `readlink -f` so a symlink such as `claude → …/versions/2.1.341` is understood. | **Not Spotlight** (`mdls` returned `(null)` for Claude.app) [measured]. Searching the whole disk is not done: only named folders. A Codex CLI inside the ChatGPT bundle counts as "Codex CLI, bundled with the ChatGPT app" and is **not** on the user's PATH, so it cannot be wired by a PATH line; it is reported as "used through the app" [measured]. |
| **Running** | `ps` rows whose executable path starts with the app's bundle path, or whose resolved name matches the CLI. | [measured: found Orchestrator, Claude desktop and `claude` this way]. Used to say "relaunch needed" and to find the process to inspect. |
| **Last seen** | The daemon's launcher book: the time of the last shim event it named for that launcher, inside its 7-day window [inferred: `coverage.rs`, `LauncherBook`]. | Memory-only and rebuilt from the spool at start, so it can under-count, never over-claim ([piece 07](../architecture/07-reconcile-coverage-and-looks.md)). |
| **Wired** | Defined in 3.2. | |

**Catalog for the first release** (the table is data, so a new harness is a row, not a feature):

| Id (wire name) | Display name | Installed when | Process that runs `git` | Wiring class |
|---|---|---|---|---|
| `orchestrator` | Orchestrator | `dev.agent-orchestrator.desktop` | the `ao` daemon the app starts (not the app) [measured] | A: login-shell import [inferred] |
| `claude_cli` | Claude Code (terminal) | `claude` on PATH | the `claude` process, which inherits the shell | B: shell-started |
| `claude_desktop` *(new)* | Claude (desktop) | `com.anthropic.claudefordesktop` | the `claude` processes the app starts [unverified: none running to read] | A |
| `codex_cli` *(new)* | Codex (terminal) | `codex` on PATH | the `codex` process | B |
| `codex_desktop` | Codex (ChatGPT app) | `com.openai.codex` | its Node utility or worker process [S16: two such processes carried `~/.local/bin` first] | A |
| `cursor` *(new)* | Cursor | its bundle id [unverified] | its extension host / integrated terminal | A for the app, B for its terminal |
| `vscode` *(new)* | VS Code | `com.microsoft.VSCode` | extension host and integrated terminal | A + B |
| `jetbrains` *(new)* | JetBrains IDEs | `com.jetbrains.*` | the IDE's own git calls | A |
| `plain_terminal` | Terminal | always | the user's shell | B |
| others (OpenCode, aider, Gemini, Zed, Windsurf, Xcode) | listed as "found, not supported yet" | catalog rows without a wiring class | | |

Class **A** = a GUI app started from the Dock that reads the login shell's environment at launch [Claude desktop: verified on the vendor page 2026-12-09; Orchestrator: the daemon's PATH is measured, the cause is inferred; Codex desktop: inferred from S16; JetBrains and Cursor: unverified; VS Code: the extension checks the PATH VS Code captured at start, so a change needs a restart (verified: the Claude Code VS Code page, 2026-12-09, for the Claude extension)]. Class **B** = a program started from a shell, which gets the PATH of that shell.

### 3.2 The five states (L-2)

"Wired" means three different things, so the app shows the strongest one that is proven and names it in words. Never colour alone; the words are the status ([tenet 8](../standards/core-tenets.md)).

| State (words shown) | Proven by | Next action offered |
|---|---|---|
| **Not installed** | no installed fact | hidden by default; a "show all" toggle lists it |
| **Installed, not set up** | installed; no wiring recorded and the login shell's PATH does not start with the shim folder | **Set up…** |
| **Set up. Relaunch needed** | wiring recorded, or the login shell's PATH starts with the shim folder, **and** the program's process (if running) started before that and its PATH does not start with the shim folder | instructions to quit and reopen it; **Check again** |
| **Set up. Waiting for a first worktree** | the process's PATH (or, for a program not running, the login shell's PATH) starts with the shim folder, and the daemon has not seen it | **Test…** |
| **Working** | the daemon's launcher book says `managed` for it within 7 days | none; **Undo…** stays available |

"Working" is the daemon's word and nothing else can produce it; the app and CLI never infer it from configuration. A launcher the daemon has not seen in 7 days after being wired falls back to "waiting", with the words "not seen in 7 days", which is also the honest reading of today's `missed` ([the owner may reword `missed`; see question 5](#13-open-questions-for-the-owner)).

## 4. Wiring mechanisms

Each row answers the owner's four questions: risk, reversibility, relaunch, elevated permission. **No mechanism needs `sudo`, an administrator password, or a macOS privacy permission** [inferred for each; the PATH line and `open --env` need none, and no step in this design touches a protected folder].

| Class | Mechanism | Writes | Risk | Undo | Relaunch | Elevated |
|---|---|---|---|---|---|---|
| A, B | **M1: the PATH line** (existing) | one line in one shell file, recorded | low: approved, previewed, exact-line removal; the line works for a shim folder that is missing (it is just a PATH entry) | remove the exact line, if nothing else relies on it | yes for a running app; a new terminal for shells | none |
| A | **M2: `tadpole launch <name>`** (`open --env PATH=…`) | nothing | low; the effect is only for apps launched that way | nothing to undo | it starts a fresh launch; an app already running must be quit first | none |
| A, B | **M3: a vendor setting** (Claude Code `env`; Codex `shell_environment_policy.set`) | one key in a file the user owns | medium: a file full of the user's own settings; a copied PATH goes stale | restore the key from the recorded before-value | new sessions only; a running one keeps its environment | none |
| any | **M4: per-launcher shim folder** (`~/.tadpole/shimbin/<id>/git`) | a copy of the shim per launcher | low | remove the copy | as the PATH it is put on | none |
| A | ~~`launchctl setenv`~~ | the user's launchd environment | **high** | | | rejected |

### 4.1 M1: the PATH line, reused (L-3)

For every class-A or class-B launcher that reads the login shell, **Set up is "make sure the one PATH line from [5.3](install-and-setup.md#53-the-path-line) is present, and record that this launcher relies on it".** The preview names the file and the exact line, and says which running programs will not see it until they are relaunched. The consent, the exact-line removal and the default No are the install design's, unchanged. `~/.tadpole/install.json` gets a `launchers` map ([measured: its current keys are `agents`, `app_path`, `created_at`, `created_by`, `files`, `path_line`, `repos`, `schema`, `version`]), one entry per launcher: id, time, mechanism, what was written, `relaunch_required`. The manifest stays install state owned by the CLI, not part of the daemon's API [inferred; the same reasoning as the install design, section 5.1].

**One shared line, many dependants.** Undo of `codex_desktop` removes its record and says "the PATH line stays because 2 other programs use it". The line goes only through `tadpole launchers undo --all` or the install design's `uninstall`, which lists every dependant first. This keeps "undo removes exactly what was added" ([checklist 2.6](../standards/review-checklist.md)) true for each button.

**Which file.** The approved choice is zsh `~/.zprofile`, bash `~/.bash_profile`, fish `~/.config/fish/config.fish`. The owner's login shell is fish [measured]. The catalog adds one check: **would the login shell read that file for the way this launcher starts it?** `tadpole launchers verify` runs the user's login shell the way the app is documented to (`$SHELL -l -c 'printf %s "$PATH"'`; with `-i` added as a second probe) and reports which probe sees the shim first. If only the `-i` probe does, the line is in `.zshrc` territory and the preview says the app may not see it [unverified: which flags each app uses]. Reading the shell's PATH prints one variable, never the environment.

### 4.2 Orchestrator

Class A through its daemon [the daemon's PATH is measured; that the cause is a login-shell import is inferred, so the route is unproven until a relaunch test]. Set up = M1 + relaunch. **The relaunch is the delicate part:** the `ao` daemon is a child of the Orchestrator app, so quitting the app probably stops the daemon and the agent sessions it supervises [inferred from the parent chain; what Orchestrator does with running sessions on quit is [unverified]]. **Tadpole never quits or restarts Orchestrator.** The preview says "close and reopen Orchestrator when no agent is mid-task; running agents may be interrupted [unverified]" and the app offers only **Check again**. The Orchestrator CLI has a `service` command for running the daemon without the app [measured: in `ao --help`]; a daemon started by launchd would have launchd's environment, not the login shell's [unverified], so `verify` reads the daemon's own PATH rather than assuming.

### 4.3 M2: `tadpole launch <name>` (L-4)

`open -a "<App>" --env PATH=<shim>:<current PATH>` for one launch [measured: `open --env VAR` is documented in `man open` on this macOS]. Use it when the login-shell route does not reach a program (a verified negative from section 5), and as the **test harness for the human tests in section 11**: the same app with and without the variable. It cannot be the default route because a Dock click bypasses it, and the app must be quit first (`open` on a running app does not apply `--env` to the existing process [unverified]). A "start it through Tadpole" Dock shortcut or a generated `.app` wrapper is **not** proposed: it replaces the user's Dock habit and carries a second icon.

### 4.4 M3: a vendor setting (L-5, later, only if needed)

- **Claude Code** reads an `env` object in `~/.claude/settings.json` and applies it to every session and its subprocesses, whichever way `claude` was launched, desktop local sessions included; the desktop app's own dev servers do not get it, and a variable already in the environment the desktop app starts the session with wins [verified: Claude Code docs, settings and environment-variable pages, 2026-12-09]. The owner's file has no `env` key today [measured: key names only; the file has hooks and plugin settings]. [unverified]: whether `PATH` in `env` may refer to the old PATH; if not, a copied PATH goes stale when the user installs something, so the preview must say so.
- **Codex** has `[shell_environment_policy]` with `inherit`, `set`, `filters` and `ignore_default_excludes` (secret-looking names are removed by default) [verified: Codex configuration reference, 2026-12-09]. The owner's `~/.codex/config.toml` already has a `[shell_environment_policy.set]` table [measured: header only]. **This setting governs the commands the model's shell runs, not the desktop worker that creates worktrees**, which is a Node process of the app [inferred from S16: the creation code ran in a utility process]. It could wire an agent's own `git` calls and not the "New worktree" button. Reports that login shells override an inherited PATH in Codex's curated environment ([openai/codex issue 8922](https://github.com/openai/codex/issues/8922), [verified: page, 2026-12-09, a user report, not a vendor statement]) are another reason this is not the primary route.

Rules if M3 is ever built: change **only the one key Tadpole owns**; parse the file, change the value, write it back preserving everything else; refuse if the file does not parse; copy the original to `~/.tadpole/backups/<id>-<time>/` before the first write; record the key, the before-value (or "absent") and a hash of the whole file after; **undo restores only the key, and refuses with an explanation if the file has changed in a way that overlaps** (never overwrites the user's later edit). Preview shows only the key and its new value, never other keys (the Codex file holds hashes and tokens of the user's own tools; Tadpole must not read them into a log or a manifest). Needs the owner's yes ([question 2](#13-open-questions-for-the-owner)).

### 4.5 What is rejected, and why

- **`launchctl setenv PATH` and a login-item that sets it.** Changes the launchd environment for every app started afterwards, replaces the default PATH for all of them, and survives only if a launchd agent re-sets it each login [inferred]. The earlier note already said no ([launcher-check](../launcher-check.md)); the empty `getenv` on this Mac [measured] shows what a set would replace.
- **Patching or wrapping a binary inside another app's bundle.** Breaks that app's code signature and notarization, is erased by its auto-update, and may be refused by macOS App Management [unverified on this macOS]. Never done.
- **Putting `~/.tadpole/shimbin` in `/etc/paths.d` or `/etc/paths`.** Needs `sudo`, and the project rule is no system-wide change ([install design 2.1](install-and-setup.md#21-decided-not-re-asked)).
- **`TADPOLE_LAUNCHER` in the login shell.** It would label every program started from that shell with one name. The label is only for M2 and M4, where one launcher owns the environment.

### 4.6 M4: a shim folder per launcher (kept as a naming tool)

The daemon already names a launcher from the **last component of the shim folder** [measured: `name_launcher`]. `tadpole shim install --dir ~/.tadpole/shimbin/claude_desktop` puts a copy there. It only helps where the program's PATH is set for that program alone (M2, M3), so it is not the default. It also means more copies of a hot-path binary to replace at every update ([updates, section 5 of the superseded own-updater plan](updates-own-updater.md#5-the-swap)); the app-name fact of section 8 gets the same naming without copies.

## 5. Verification: how Tadpole proves it works

Three tiers, each shown separately so the user can see how far it got ([tenet 7](../standards/core-tenets.md): measured vs estimated vs unknown). All are read-only except the guided test.

**Tier 1, configuration present** [no process needed]. The recorded artifact is still there (the line in the file, the key in the settings), and the login shell's PATH starts with the shim folder, read by running the user's login shell for one variable. Cheap and always possible. Proves nothing about the app.

**Tier 2, the program's own environment** [the program must be running]. Find the process the catalog names (3.1), read **only** `PATH` and `TADPOLE_LAUNCHER` from its environment with the same call `ps eww` makes (`KERN_PROCARGS2`), discard the rest in memory, and check the first PATH entry is the shim folder. [measured: `ps eww` read four own-user processes of three apps with no prompt. [unverified]: processes with the hardened runtime that block it, and other users' processes, which are out of scope.] This is what separates "set up, relaunch needed" from "set up". Tadpole never logs or stores the environment; only a yes/no and the first PATH entry.

**Tier 3, a worktree really went through the shim.** Two ways, both ending in the daemon's `managed`:

- **Watch** (no action): the next real shim event the daemon names for that launcher flips the state to Working. `tadpole launchers verify <name> --watch` waits (a bounded wait; it prints "nothing seen yet" and exits, never loops forever).
- **Guided test** (the user clicks in the real app): **Test…** makes a **disposable repository** under the temp folder, with one commit and made-up names, enrolls it, and shows: "Open this folder in Claude and start a task in a new worktree, then come back." The disposable repository is not in the user's list of repositories for the real ones: it is marked as a test, removed by `release --purge` and deleted afterwards, also when the user cancels or closes the app. When the daemon names that launcher on an event in that repository, the screen says "Seen: Claude desktop made a worktree through Tadpole" and the cleanup runs. This reuses the install design's `selftest` step (enrol, create through the shim, expect `created through the clone backend`, `release --purge`, delete) [inferred: 5.2 step 8] but lets the *app* be the one that runs `git`. **Tadpole does not drive the other app** (no accessibility or computer-use automation, no stored keys, no model call): the user does the one click.
- **For a terminal launcher** the same test can run without a click: the CLI starts the user's login shell, runs the throwaway `git worktree add` through it, and the daemon names `plain_terminal`. That proves the shell route, **not** `claude`; for `claude_cli` the only full proof is a real `claude --worktree` session in the test repository (worker 241 already did the lookup-only variant with a fake endpoint, [launcher-check](../launcher-check.md); Tadpole should not repeat it because it needs the user's credentials or a fake one).

**Shown managed.** After tier 3 the row says **Working** with "last seen <time>" taken from the daemon, and `tadpole coverage` lists the same launcher `managed` ([coverage design](../architecture/07-reconcile-coverage-and-looks.md)). The wire-name mapping and the "managed within 7 days" rule are the daemon's; this design adds none.

## 6. The CLI

All commands are `tadpole launchers …`, and the same code the app calls ([install design 5.4](install-and-setup.md#54-the-first-run-screen-in-the-app): one engine, two front ends). Names are the catalog ids; `<name>` may be `all` for `list`, `verify` and `undo`. `--dry-run` runs check and plan only and ends "Nothing was changed". `--json` prints the same facts the app draws. `setup` and `undo` ask, one question per change, default **No**; `--yes` accepts only the changes whose default is yes and **never** adds a PATH line, edits a foreign setting or touches a running program (the same rule as `tadpole setup`). Exit codes reuse the existing ones (0 done, 2 usage, 3 service not running, 4 refused, 5 found something to look at) [inferred from the install design].

```text
$ tadpole launchers list
Program            State                                   Last seen by Tadpole
Orchestrator       Working                                 4 minutes ago
Claude (terminal)  Set up. Waiting for a first worktree    never
Claude (desktop)   Installed, not set up                   never
Codex (ChatGPT)    Installed, not set up                   never
Codex (terminal)   Used through the ChatGPT app            -
VS Code            Installed, not set up                   never
JetBrains          Installed, not set up                   never
Not installed here: Cursor, Zed, Windsurf (use --all to list)
Found, not supported yet: OpenCode, aider
Next: tadpole launchers setup claude_desktop

$ tadpole launchers setup claude_desktop --dry-run
Set up Claude (desktop)                     (dry run: nothing will be changed)
  What it needs: the Claude app reads your login shell's PATH when it starts.
  1 Add one line to ~/.config/fish/config.fish      already there, no change
  2 Record that Claude (desktop) relies on that line      would write ~/.tadpole/install.json
  What does not change: Claude, its settings, your repositories, your other apps.
  Relaunch: Claude is running (started 09:12). Quit it and open it again to pick this up.
  Undo any time: tadpole launchers undo claude_desktop. Nothing was changed.

$ tadpole launchers verify claude_desktop
  1 Configuration     ok    login shell PATH starts with ~/.tadpole/shimbin
  2 Running program   look  Claude started before the change; its PATH does not start with the shim folder
  3 Seen by Tadpole   not yet
  State: Set up. Relaunch needed.
```

`undo <name>` prints what it will remove and what stays; `verify <name> [--watch] [--test]` runs tiers 1 to 3 as in section 5 and `--test` is the guided test. `--json` carries, per launcher: `id`, `installed`, `running`, `state`, `wired` (mechanism and artifacts, or `null`), `relaunch_required`, `last_seen`, and for each tier `ok`, `look` or `unknown` with a plain-words reason. Final field names are for the build task; the daemon's API is not changed by it [inferred: the CLI reads the daemon's coverage reply as it does today].

## 7. The app: a Launchers section

It extends the screen the owner already approved as **Launcher coverage** ([app-ui 4.6.8](app-ui.md#468-launcher-coverage-in-plain-words), which is read-only today). Wording and layout are *proposed* and belong to the owner's review; the checks of the [review checklist](../standards/review-checklist.md) section 5 apply (a label on every control, keyboard, no colour-only status, no I/O in a view, real system calls behind a protocol with a fake).

```text
Launchers
Which programs make your worktrees, and does Tadpole see them?

  Orchestrator        Working. Last seen 4 minutes ago.                 [ Undo… ]
  Claude (terminal)   Set up. Waiting for a first worktree.            [ Test… ] [ Undo… ]
  Claude (desktop)    Installed. Not set up.                            [ Set up… ]
  Codex (ChatGPT)     Set up. Relaunch needed: quit and reopen it.      [ Check again ] [ Undo… ]
  VS Code             Installed. Not set up.                            [ Set up… ]
  [ ] Show programs that are not installed
```

**Set up… opens a sheet, never a direct action:**

```text
Set up Claude (desktop)

Tadpole will:
  • Make sure this line is in ~/.config/fish/config.fish (already there):
      fish_add_path --global --move --prepend ~/.tadpole/shimbin ~/.tadpole/bin
  • Remember that Claude (desktop) uses it.
Tadpole will not change Claude, its settings, your repositories or any other app.
To undo: press Undo… next to Claude (desktop) any time.
After this: quit Claude and open it again. Tadpole will not quit it for you.

                                             [ Cancel ]   [ Yes, set up Claude (desktop) ]
```

Cancel is the default, Escape cancels, Return does not confirm ([checklist 5.4](../standards/review-checklist.md)), and the confirm button names the program. After a yes the sheet shows each step with a word (done, already done, needs a look) and ends on **Relaunch** instructions with a **Check again** button that re-runs tiers 1 and 2. **Undo…** opens the same kind of sheet: what is removed, what stays, "the line stays because 2 other programs use it". **Test…** opens the guided test of section 5 with the temporary folder path and a **Copy path** button, a visible "waiting for Claude to make a worktree" state, a **Stop** button, and a clear end ("Seen" or "Nothing seen. You can try again; nothing is left behind"). The app runs `tadpole launchers … --json` from the bundle's helper like the first-run screen does ([install design 5.4](install-and-setup.md#54-the-first-run-screen-in-the-app)) and never edits a file itself. The first-run Welcome window gets one optional step, **Launchers**, listing what was found, with every row off until the user turns it on ([tenet 4](../standards/core-tenets.md)).

## 8. What the daemon and shim need so the apps can show up (L-9)

Wiring an app is not enough: the daemon must be able to **name** it, or its worktrees count for the ledger and the launcher stays unseen ([measured: `name_launcher`; this is the exact gap in the 241 findings]).

1. **`claude_cli`: name the symlink-resolved path.** The shim reads the parent's path with `proc_pidpath` (resolved), so `…/versions/2.1.341` has no `claude` component [measured by worker 241]. That worker proposed a pure function that maps `…/claude/versions/<version>` to `claude`. This design depends on that fix and does not repeat it; it had not merged on `main` at `9acc60a3` [measured: no `normalize_parent_exe` in `crates/`].
2. **A new additive spool fact: the app name.** For any parent whose resolved path contains `<Name>.app`, the shim records `app: "<Name>.app"` (the first such component, **the name only**, never the path). `ChatGPT.app` → `codex_desktop`, `Claude.app` → `claude_desktop`, `Agent Orchestrator.app` → `orchestrator`, `Cursor.app` → `cursor`, `Visual Studio Code.app` → `vscode`, `IntelliJ IDEA CE.app`, `WebStorm.app`, `Rider.app` → `jetbrains`. It answers the "node parent could be anything" caveat in `name_launcher` [measured: the comment says `[unverified]`] without a copy of the shim per app. It keeps the spool's rule that the shim records facts and never decides ([spool contract](../gates/evidence/shim-spool.md#launcher-identity)): the mapping stays in the daemon's catalog. [unverified]: whether the parent of a Codex or Claude-desktop `git` call is a process inside the `.app` (an Electron helper or a bundled Node) or something outside it, such as a login shell; the test in section 11 reads it.
3. **More launcher names** (`claude_desktop`, `codex_cli`, `cursor`, `vscode`, `jetbrains`) are added to the daemon's `Launcher` list and the app's fixtures. The wire names do not appear in `api/schema.json` [measured: `grep` found no `claude_cli` there], so this looks like **no frozen file** [inferred]. If the build task finds otherwise it stops and writes a change request ([charter rule 4](../swarm-charter.md)). The spool format change is additive and is in `gates/evidence/shim-spool.md`, a contract file: the build task checks it is not frozen before editing.

## 9. Safety (L-6, [tenets 2, 4, 7, 10, 15](../standards/core-tenets.md))

- **Nothing is wired without a preview and a yes.** Detection and `list`, `verify`, `--dry-run` are read-only; `setup` and `undo` have one question per change, default No; `--yes` cannot add a PATH line, edit a foreign file, or quit or relaunch a program.
- **Every change is recorded and undoable by name.** The `launchers` map in `install.json` lists exactly what was written, with the exact line or key and, for M3, the before-value and a backup path. A change that fails is not recorded as done. Undo removes only what is recorded and still identical; a line or key the user has edited since is left in place and its location is printed.
- **Fail open, in both directions.** If the shim is missing, the pin is lost or the PATH line points at a folder that no longer exists, `git` still runs the real Git ([alpha gap 8](../alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha)); a launcher then reads "not seen" and doctor says why. If a launcher check cannot be made (a process that blocks reading, a shell that will not run), the row says **unknown**, never "ok" and never "working".
- **No secrets.** Reading a process or a shell reads one variable and discards the rest in memory; nothing from an environment or from a foreign settings file is written to a log, a manifest or a report. A foreign file's other keys are never shown, copied into a message or sent anywhere. No key, token or credential is read or needed. The guided test uses no account.
- **No network, no telemetry, no new permission** ([tenet 10](../standards/core-tenets.md), [checklist 5.6](../standards/review-checklist.md)). No privacy prompt: nothing here reads another app's data, uses accessibility or automation, or controls another app.
- **Never touch another program.** Tadpole does not quit, relaunch or signal a running program, does not write inside another app's bundle, and does not change global Git config or system settings ([charter hard stops](../swarm-charter.md)). It tells the user what to do.
- **Tests never touch the real Mac** ([tenet 15](../standards/core-tenets.md)): catalog and state logic use a fake process table, a fake `Info.plist` tree and a temporary HOME; the real `open`, `launchctl` and process reads sit behind one protocol with a fake ([checklist 6.4](../standards/review-checklist.md)). The human tests of section 11 are the only runs on a real login.

## 10. How it ties into doctor, coverage and the update flow

- **Doctor.** New lines in a "Launchers" section, only for programs that are installed: "Claude (desktop) is installed and not set up: `tadpole launchers setup claude_desktop`"; "Orchestrator is set up but running with an old PATH: close and reopen it"; "the PATH line is in your fish file but this program started before it". Exit 5 only for a *wired* launcher that is broken, never for a program the user chose not to wire. Doctor stays read-only and offline.
- **Coverage.** `tadpole coverage` and the app list a launcher only when it is installed (or has been seen), instead of four fixed names; a row gets the state words of 3.2 next to `managed` or `missed`; "not installed" is not "missed". Wording of `missed` as "not seen in 7 days" is the owner's decision (question 5). The coverage numbers, the rule and the 7-day window are unchanged.
- **Updates ([updates design](updates.md); the four additions below were written for the superseded swap supervisor, [updates-own-updater.md](updates-own-updater.md), and apply under the Sparkle plan to the upgrade step of `tadpole setup`, to be re-checked when the launcher slices are built).** Everything wired points at **stable paths under `~/.tadpole`** (`shimbin`, `bin`), which the update replaces in place and which the rollback restores [inferred: the updates design copies programs to those paths and keeps one previous version]. So an update **does not need to re-wire** and must never add or change wiring on its own: no new consent, no new write. Four small additions to the update flow, all read-only: the safe-point and post-swap health checks run `launchers verify all` tier 1 and 2 and report "still wired" or "a launcher no longer resolves to the shim"; `install.json`'s `launchers` map is inside the snapshot, so a rollback restores it with the programs; the "previous version" folder never includes a copy of the user's shell files (they are not ours to restore, only the recorded line is); and an update that changes the shim folder's path (it should not) must stop and say so. Updates to the *other* programs (a Claude Code auto-update flipping the `claude` symlink to a new version, a ChatGPT or Orchestrator update) need nothing from Tadpole once the naming fixes of section 8 are in; a **vendor update that changes how an app builds its environment** would show up as "set up, waiting" in doctor after a week, which is the honest outcome.

## 11. Test plan: by hand in Claude desktop and Codex desktop (for the owner or a tester)

These cannot be automated without driving another app, which this design refuses. Everything runs in a **disposable repository under the temp folder**, never a real project. One run per app per mechanism; paste the results into a `docs/usability/` note with each line labelled [measured] on the day, plus the macOS and app versions. Record **only** the first PATH entry and the launcher names, never an environment.

**Setup (once, a few minutes).** Make `$TMPDIR/launcher-test` with `git init`, one commit, a file `probe.txt`; `tadpole enroll` it as a test (the guided test does this); record `tadpole coverage` and `ls <repo>/.git/worktrees` as BEFORE. Note the login shell (`echo $SHELL`) and whether the PATH line is in the file that shell reads.

**A. Claude desktop** (`com.anthropic.claudefordesktop`, 18.57950.1 here).

| # | Step | Expected, and what to record |
|---|---|---|
| A1 | Quit Claude fully (Cmd-Q); `ps -axo pid,comm \| grep Claude.app` shows nothing | no process left |
| A2 | `tadpole launchers setup claude_desktop --dry-run`, then without `--dry-run` and answer yes | the preview matches 6; the recorded line is in the login shell's file |
| A3 | `fish -l -c 'printf %s $PATH'` (or `$SHELL -l -c …`) | starts with `~/.tadpole/shimbin` |
| A4 | Open Claude **from the Dock**, in the Code tab choose the test folder and start a task in a **new worktree** (the control's exact words are [unverified]; note them) | a worktree appears |
| A5 | While a session runs, find its `claude` process (`ps -axo pid,ppid,comm \| grep claude`) and read only its PATH: `ps eww -p <pid> \| tr ' ' '\n' \| grep '^PATH='` | **the first measured fact on whether Desktop's sessions get the login shell's PATH.** Record which process, and its first entry |
| A6 | `ls <repo>/.git/worktrees/<name>/tadpole-managed`; `tadpole coverage`; `tadpole inventory` | file exists, `claude_desktop` (or an unnamed event until section 8 is built) is shown, the worktree is `managed`; record whether the parent process name in the spool is inside `Claude.app` (`tail -1 <repo>/.git/tadpole/spool/events.jsonl`, `launcher.parent_exe`, `shim_dir`; no other field) |
| A7 | **Negative control:** quit Claude, remove the line with `undo`, open a new terminal, relaunch from the Dock, make another worktree | `git worktree list` shows it, **no** `tadpole-managed`; `tadpole coverage` shows the launcher not seen; plain Git made a correct worktree (fail open) |
| A8 | **M2:** with the line removed, `tadpole launch claude_desktop` (once built), or by hand `open -a Claude --env PATH=$HOME/.tadpole/shimbin:/usr/bin:/bin:/usr/sbin:/sbin`, make a worktree | managed again: shows `open --env` reaches the process that runs `git` |
| A9 | Repeat A4 with a **Claude Code session in the same app that runs `git worktree add` itself through the Bash tool** | a separate route [S13: "nested agent commands are separate"]; record whether it is `plain_terminal` (it goes through zsh) or `claude_*` |

**B. Codex desktop** (`com.openai.codex`, ChatGPT 26.1201.41126 here). The 2026-12-05 run exercised the creation code **outside the GUI** only [S16]; a live click is **unproven**, so these are the first measurements.

| # | Step | Expected, and what to record |
|---|---|---|
| B1 | Quit ChatGPT fully; `ps` shows no ChatGPT process | none |
| B2 | `tadpole launchers setup codex_desktop` and yes | line present |
| B3 | Open ChatGPT from the Dock, open the test folder in Codex, create a **Worktree** thread (the UI words are [unverified]) | a detached worktree (`worktree add --detach …`, [S12], [launcher-check]) appears |
| B4 | While it runs, read the PATH of the Node utility process that creates it (`ps -axo pid,ppid,comm \| grep -i chatgpt`, then `ps eww -p <pid>` filtered to `PATH=`) | S16 saw `~/.local/bin` first; **record whether the shim is first now** |
| B5 | `ls <repo>/.git/worktrees/<name>/tadpole-managed`, coverage, spool `launcher` fields | managed or not; the **parent name** the shim saw (`node`, `ChatGPT Helper`, `codex`?) decides whether the app-name fact of section 8 is enough |
| B6 | The creation passes `-c safe.bareRepository=explicit -c core.hooksPath=/dev/null -c core.fsmonitor…` [measured: S16 asar read]. Confirm the shim **took it over** or **delegated it** (spool `kind`), not failed | `created` or `delegated` with a reason; a `failed` line is a bug to file |
| B7 | **Negative control:** `undo`, relaunch from the Dock, create another | plain Git, correct, not managed |
| B8 | **M2:** `open -a ChatGPT --env PATH=…` with the line removed | managed or not |
| B9 | **Inside a Codex chat:** ask it to run `git worktree add` in the test folder | a separate route (a shell command in a sandbox); record `plain_terminal` vs a Codex name and whether `[shell_environment_policy]` mattered |

**Pass criteria for the first slice:** A5/A6 and B4/B5 answered with measured values. Nothing needs to *pass* in the sense of "managed"; the point is that every outcome is recorded, because the design assumes the login-shell route works for both apps and that is currently [inferred].

## 12. First slice, later slices and effort

Sizes use the install design's scale: S about half an agent-day, M about a day and a half, L about three [inferred there]. One task, one PR per slice (owner rule of 2026-12-09, one PR per task); never one PR per launcher.

| Slice | Content | Owned paths (proposed) | Size |
|---|---|---|---|
| **1. See** | Catalog data; read-only detection (installed, running, resolved CLI, login-shell PATH probe, process PATH read); `tadpole launchers list` and `verify` (tiers 1 and 2) with `--json`; doctor "Launchers" lines; tests with fake process table and plist tree; no write of any kind | a new `launchers` module in the CLI crate, the `args.rs` entry, doctor lines | **M** (about 2 agent-days) |
| **2. Set up and Undo (PATH line)** | `setup` and `undo` for the M1 launchers using the PATH-line step; the `launchers` map in `install.json` with dependants; `--dry-run`, `--yes` rules; the guided test with a disposable repository (reuses selftest); the app **Launchers** section with the sheets and the Welcome step | the same module, a Launchers folder in the app sources | **L** (about 3-4 agent-days; depends on the setup engine, [#335](https://github.com/dills122/tadpole/issues/335), and the PATH line step, [#337](https://github.com/dills122/tadpole/issues/337)) |
| **3. Be named** | Section 8: the `claude_cli` path fix (worker 241's), the additive `app` spool fact, the new launcher names, app fixtures | `crates/git-shim/src/spool.rs`, `crates/daemon/src/{spool,coverage}.rs`, spool contract doc | **M** (about 2 agent-days); can run **before** slice 2 and is needed for any app to show as managed |
| **4. If needed** | M2 `tadpole launch`; M3 vendor settings with backup and exact-key undo, one launcher at a time, each its own owner decision | the same module | **M** each (about 1.5-2) |

**The smallest slice that delivers the owner's ask in a useful way:** slices 1 and 3, then 2, in that order: about 7 to 8 agent-days in all, **slice 1 alone (about 2 days) is shippable and already answers "which programs are installed and is each one's environment right?"** It changes nothing on the Mac, so it carries no consent question. The human tests of section 11 should run **right after slice 1** (they need only `list` and `verify` and the existing PATH line), because their answers decide whether M2 and M3 are needed at all. Owner time: the tests (about two hours for both apps) and the open questions below.

**Status 2026-12-09 (slice 1 built, read-only; this document is otherwise unchanged).** `tadpole launchers list [--all]` and `tadpole launchers verify <name|all>` (both with `--json`), the catalog and the read-only detection are built in `crates/cli/src/launchers/`, with the owner's answers L5 (the words "not seen in 7 days"; programs not installed are hidden in the CLI text, the app part waits for the app's Launchers section) and L8 (the supported set; JetBrains, Zed, Windsurf and Gemini are listed as "found, not supported yet"). The state of a launcher is read from three facts and "Working" is only the daemon's `managed`. Two differences from the text above, both deliberate: **(1)** the test "the login shell's PATH starts with the shim folder" is "the first folder on that PATH that holds a `git` is the shim folder", because the owner's real login PATH has another tool's folder in front of the shim folder and the shim still wins [measured: `fish -l -c 'printf "%s" "$PATH"'` on the owner's Mac showed `~/.opencode/bin` first and `~/.tadpole/shimbin` second, 2026-12-09]; **(2)** the daemon's coverage reply has no time, so `list` shows "Seen in the last 7 days" or "Not seen in 7 days", not "4 minutes ago", and never says "never". The daemon now also names `claude_desktop`, `codex_cli`, `opencode`, `cursor`, `vscode` and `jetbrains` through the additive `app` spool field (section 8, items 2 and 3; owner answer L3). Not built: Set up, Undo, the guided test, the app section, doctor lines, `tadpole launch`.

**Status 2026-12-10 (slice 2 built: Set up and Undo through the PATH line; this document is otherwise unchanged).** `tadpole launchers setup <name>` and `tadpole launchers undo <name|all>` (both with `--dry-run` and `--json`; `setup` also takes `--yes`, `--add-path-line` and `--shell`) are in `crates/cli/src/launchers/wire.rs`, and the app's Launchers section has **Set Up…**, **Undo…** and **Check Again** with a sheet that shows the plain-words preview from the dry run (`app/Sources/Setup/Launchers/`). Owner answers applied: L1 (the PATH line plus a relaunch is the only mechanism; nothing calls `launchctl`, adds a login item or touches another app's bundle), L2 (no vendor settings file), L5 (not-installed programs hidden in the app unless asked for) and L6 (the Orchestrator relaunch sentence carries the warning). The record is an additive `launchers` map in `install.json`, plus `path_line.by_launchers`, which says the line was added by `launchers setup`; `launchers undo` removes the line only then and only when no other recorded program relies on it, and a line `tadpole setup` added stays for `tadpole uninstall`, which now names the programs that rely on the line before it removes it. Differences from the text above, deliberate: **(1)** in a terminal `setup` asks one question (the line's, or "Set up X?" when the line is already there) rather than one per change, since the record in `~/.tadpole` is bookkeeping for the line; **(2)** `undo --yes` is accepted (it removes only what was recorded, as `tadpole uninstall --yes` does); **(3)** `list --json` fills `wired` from the record. Safety order (review of PR #577): the shell asked for decides the file, and a line recorded in another shell's file is a refusal; `setup` writes the record (the line is Tadpole's, this program relies on it) **before** it appends the line and puts the record back if the append fails, so an interruption never leaves a line no record owns; after the question, `setup` and `undo` take an exclusive lock on `~/.tadpole`, read the record again and act on that, so an undo never removes a line another program was set up on meanwhile. `tadpole setup` and `tadpole uninstall` do not take this lock yet (follow-up). **Not built** (later work, not in this slice): the guided test (`verify --test`) and `--watch`, the Welcome step, doctor lines, `tadpole launch` (M2), vendor settings (M3, L2 says no for the first release). Everything was run on fakes and a temporary home folder; the hand tests of section 11 are still to run [unverified on a real Mac].

## 13. Open questions for the owner

**Answered 2026-12-09** in the [brief](../brief.md). **L1 clarified 2026-12-13 ([S128](../sources.md)).** A launcher may rely on multiple selected PATH lines. [Multi-shell setup](multi-shell-setup.md) supersedes the single-line constraint and single-question assumption in the historical proposal and slice 2 record. Track each file and its dependants separately. Keep user-controlled relaunch, the Orchestrator warning and L2–L8. The original questions follow for history.

1. **Primary route for apps.** Approve that Set up for an app is *the existing PATH line plus a relaunch* (M1), with `launchctl setenv`, a login item and app-bundle changes rejected (L-3, L-6)? If the human tests show an app does not read the login shell, may we then build `tadpole launch` (M2)?
2. **Vendor settings.** May a later slice write one key into `~/.claude/settings.json` (`env`) or `~/.codex/config.toml` (`shell_environment_policy.set`), with preview, backup and exact-key undo (M3)? Or never touch another program's settings file? Recommended: **not in the first release**; decide after the tests.
3. **More launchers and the shim fact.** Approve adding `claude_desktop`, `codex_cli`, `cursor`, `vscode`, `jetbrains` to the daemon's list and the additive `app` field in the spool (section 8)? It touches the shim's hot path (one extra string from the path it already reads) and a contract document; the build task checks the frozen-file list first.
4. **The test repository.** Should the guided test enrol a disposable repository in the **real** registry for a few minutes (it would show in the app's list and counts, marked as a test), or must it use a separate throwaway service and registry? The first is simpler; the second is cleaner and costs more.
5. **Wording of `missed`.** Show "Not seen in 7 days" and hide programs that are not installed (3.2, section 10)? That changes strings and tests the owner approved on 2026-12-08 ([app-ui 4.6.8](app-ui.md#468-launcher-coverage-in-plain-words)) and the CLI words, so it needs a yes.
6. **Orchestrator relaunch.** Set up for Orchestrator ends with "close and reopen Orchestrator", which may interrupt agents that are running [unverified]. Is that wording acceptable, or should Tadpole refuse to ask until Orchestrator reports no running session (not known to be possible)?
7. **Who runs the human tests** in section 11 and when, and may the owner's Mac or a second macOS account be used? The second account is cleaner for the first Claude desktop run, because it has its own login and its own launchd domain ([install design 9](install-and-setup.md#9-testing-how-each-step-is-rehearsed)).
8. **Scope of "similar".** Beyond the table in 3.1, which harnesses must be supported at launch: Cursor and Windsurf (not installed here, bundle ids unverified), Gemini CLI, OpenCode (installed here), Zed? Anything not named is listed as "found, not supported yet".

Related: [install and setup](install-and-setup.md) · [shim design](../architecture/02-shim.md) · [launcher check](../launcher-check.md) · [alpha guide](../alpha.md) · [in-app updates](updates.md) · [app UI](app-ui.md) · [core tenets](../standards/core-tenets.md) · [review checklist](../standards/review-checklist.md) · [brief](../brief.md)

# Install Tadpole

Tadpole makes new Git worktrees as copy-on-write clones on APFS, so a second, third and tenth worktree of a big repository share disk space instead of each holding a full copy. The saving is disk, not time: making a worktree takes longer than with plain Git, about three times as long in a repository of many small files (1,229 ms against 435 ms at 2,000 files) [measured, [Gate 1](gates/gate-1.md#line-2-creation-latency-pass-line-2); see [the alpha guide](alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha), gap 4]. This guide installs it, checks it works, and takes it out again. It is for someone who has never read this repository.

**What setup asks, in this order:** (1) the main question: copy the programs and the Git shim into `~/.tadpole` and start the service (`--no-service` leaves the service out); (2) one line in one shell file; (3) a login agent for the service; (4) putting the repository you are standing in under Tadpole; (5) a quick self-test on a throwaway repository; (6) a login agent for the app, if you gave it an app. Everything after the first is a separate question whose default is No, and `tadpole uninstall` undoes what was done. **Setup never changes your files, branches or worktrees.** The one thing it writes in a repository is a small `.git/tadpole` marker, and only if you enrol it. Tadpole never uses `sudo`, never downloads anything while it installs, and sends nothing anywhere (no telemetry; the only request the app can ever make is the update check you ask for in Settings, under Updates, and it is off until you do).

**Evidence labels** ([charter](swarm-charter.md)): **[measured]** run, with the output pasted; **[inferred]** read from the code; **[unverified]** not run, and the text says so. **How the outputs were made:** every command below marked [measured] was run on 2026-12-09 on a new, empty home folder (macOS 26.6.2, Apple silicon, Apple Git 2.50.1), with a build of `origin/main` at `69ddce08`. The version reads `0.0.0` because that is a development build; a release shows its own version. Your home folder appears as `/Users/you`.

## 1. Before you start

- macOS 14 or later, on an Apple silicon Mac (M1 or newer), with the home folder on APFS (the default).
- Git: the command line tools (`xcode-select --install`) or any Git you already use.
- About five minutes.
- To build from source you also need Rust (`rustup` picks the pinned version) and, for the app, Xcode with Swift.

Setup checks all of this before it writes anything and says what is wrong in plain words.

## 2. Pick a path

| You are | Use |
|---|---|
| Most people: you want the app and the command | [A: download the app](#3-install-by-download) |
| A developer who builds from source | [B: build from source](#4-install-from-source) |
| Running agents (several at once, in many worktrees) | A or B, then [using it with agents](#7-using-it-with-agents) |

Either way the same thing does the work: `tadpole setup`. The app also has a first-run window, **Set up Tadpole**, that runs the same steps one at a time ([#347](https://github.com/dills122/tadpole/issues/347), closed 2026-12-09); this guide uses the terminal command, because that is what was run.

## 3. Install by download

> **The first alpha, `v0.1.0-alpha.1`, was published on 2026-12-09 as a pre-release.** Its signature and notarization were checked on the published image ([trust page, section 1](trust.md#1-is-this-the-real-tadpole)) [measured]. The steps below follow the design ([install and setup, section 3.2](design/install-and-setup.md#32-the-alpha-tester-who-downloads-a-release)); walking through them in order, the macOS dialogs and the app's setup window have not been recorded here [unverified]. The `tadpole` commands, which are the same in both paths, were run. (Until 2026-12-09 this note said no release was published.)

1. **Download** `Tadpole-<version>.dmg` and `SHA256SUMS` from the project's Releases page. Only signed and notarized images are published.
2. **Check the download** (put both files in one folder):

   ```sh
   shasum -a 256 -c SHA256SUMS
   ```

   It prints `Tadpole-<version>.dmg: OK` [measured, for a test image]. Anything else: download again.

   **[Screenshot S1: the mounted disk image window]**
3. **Open the image** and drag **Tadpole** onto **Applications**. Open it from Applications. macOS says it was downloaded from the Internet: click **Open**.

   **[Screenshot S2: the macOS dialog about an app downloaded from the Internet]**
4. **Run setup.** When the app opens and finds nothing set up (no `~/.tadpole/install.json`), it offers its **Set up Tadpole** window ([#347](https://github.com/dills122/tadpole/issues/347): the same steps, one sentence each) [unverified: not clicked through for this guide]. Or run the app's own copy of the command in a terminal. It does exactly what `tadpole setup` does:

   ```sh
   /Applications/Tadpole.app/Contents/Helpers/tadpole setup
   ```

   **[Screenshot S4: the Welcome window]**

Go to [5. Run `tadpole setup`](#5-run-tadpole-setup).

## 4. Install from source

```sh
git clone https://github.com/dills122/tadpole.git && cd tadpole
cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim    # about a minute
target/release/tadpole setup
```

**Never put `target/release` on your `PATH`:** the file called `git` in it is the shim, and it only works with the files setup places next to it. Setup copies what it needs to `~/.tadpole`.

For the menu bar app, `scripts/make-app-bundle.sh` builds `~/.tadpole/Tadpole.app` (ad hoc signed: it runs on the Mac that built it). Then `target/release/tadpole setup --app ~/.tadpole/Tadpole.app` remembers it.

**Working in Rust repositories?** Each worktree builds its own `target/` folder, which is usually most of its size. [Rust worktrees and build output](rust-build-output.md) has the measured cost and the options.

## 5. Run `tadpole setup`

**Which `tadpole`?** Until the PATH line is in place and you have opened a new terminal, a bare `tadpole` is not found. In this guide `tadpole` means the copy you started setup with (`target/release/tadpole`, or `/Applications/Tadpole.app/Contents/Helpers/tadpole`) and, once setup has run, `~/.tadpole/bin/tadpole`. After the PATH line and a new terminal, plain `tadpole` works.

First look, changing nothing [measured]:

```sh
tadpole setup --dry-run
```

```
Tadpole setup 0.0.0 (dry run: nothing will be changed)
  1 preflight     ok            macOS 26.6.2, Apple silicon, APFS, Git 2.50.1 (Apple Git-155) at /usr/bin/git
  2 manifest      would do      write ~/.tadpole/install.json, the record of what setup does (so it can be undone)
  3 upgrade-prep  ok            not an upgrade: nothing to keep
  4 binaries      would do      copy tadpole and tadpoled to ~/.tadpole/bin (checked by checksum before they replace anything)
  5 shim          would do      install the Git shim in ~/.tadpole/shimbin, pinning the real Git /usr/bin/git (2.50.1 (Apple Git-155)) (use `--git <path>` for another)
  6 path-line     skipped       not added. Setup would add this one line to ~/.zprofile: export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole  To add it, run `tadpole setup --add-path-line`.
  7 service-login skipped       not set up. To have the service start at every login, run `tadpole setup --login-service`.
  8 service       would do      start the service now (a background process; it stops when you stop it or restart the Mac, unless you chose the login agent)
  ...
Nothing was changed.
```

Then the real thing. It prints the plan and asks [measured, from a terminal]:

```sh
tadpole setup
```

```
Make these changes? [y/N] y
Add this one line to ~/.zprofile?
  export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole
It is the only change setup makes to your shell files, and `tadpole uninstall` removes exactly this line.
Add it? [y/N] n
Start the Tadpole service by itself at every login? (A launchd agent in ~/Library/LaunchAgents that runs ~/.tadpole/bin/tadpoled; `tadpole uninstall` removes it.) [y/N] n
Put this repository under Tadpole? ...
Enrol it? [y/N] n
Run a quick self-test? It makes a throwaway repository in the temporary folder and deletes it again; none of your repositories are touched. [y/N] n
```

What each question means:

| Question | **Yes** | **No** (the default) |
|---|---|---|
| Make these changes? | Runs the numbered steps: copies the programs and the shim into `~/.tadpole`, starts the service | Nothing is written |
| Add this one line to your shell file? | Adds exactly one line to `~/.zprofile` (zsh), the first of `~/.bash_profile`, `~/.bash_login` and `~/.profile` that exists (bash; `~/.bash_profile` when none does) or `~/.config/fish/config.fish` (fish), so new terminals use the shim. For other shells setup prints the line and edits nothing. See [what setup writes](trust.md#3-what-does-it-do-on-my-mac) for the permissions of a file or folder it creates | No file is touched; you can add the line yourself later |
| Start the service at every login? | Makes a launchd agent so the service starts by itself after a restart | The service runs now, as an ordinary background process, and stops when you restart the Mac |
| Enrol this repository? | Puts the repository you are standing in under Tadpole, after showing what it holds (disk, worktrees, submodules, filters, hooks). Existing worktrees are not touched | Not enrolled; run `tadpole enroll` later |
| Run a quick self-test? | Makes a throwaway repository in the temporary folder, creates one worktree through the shim, checks it was made by cloning (this saves disk, not time), deletes everything | Skipped |
| Open the app at every login? | A launchd agent opens the app at login | Not set up |

**[Screenshot S5: the PATH-line question in the app, with the file and the line shown]**

It ends with the result [measured; the shim line is yellow because this terminal's `PATH` does not have the line yet, which the next step fixes]:

```
Setup finished.

Doctor:
[ok  ] service: running, version 0.0.0, process 92301
[ok  ] registry: readable
...
[look] shim installed: no Tadpole shim is on this terminal's PATH, so `git worktree add` runs plain Git. Fix: ...
```

**[Screenshot S7: the finished screen with the doctor result]**

**For programs that read the result (`--json`, and `--only`).** `tadpole --json setup` prints one document: `steps[]` with `n`, `id`, `status`, `detail` (and `fix` when there is one), as before. Three steps now also carry a `data` object, so a program need not read facts out of the sentence in `detail` (the sentence is unchanged) [measured: unit tests on a fake machine, 2026-12-10]:

| Step | `data` |
|---|---|
| `path-line` | `file` (the shell file, as a full path), `line` (the exact line), `shell` (`zsh`, `bash` or `fish`), `is_symlink`, `link_target` (`null` unless the file is a link), `present` (the line is already in the file). Absent when setup does not edit the user's shell |
| `shim` | `real_git` (the Git the shim pins) and `version` (for example `2.50.1`; `null` when Git would not say) |
| `enrol` | `repos[]`, one per repository looked at: `root`, `apfs` (`null` when it could not be told), `free_bytes` (`null` when unknown), `worktrees`, `submodules`, `filters`, `hooks[]` (names), `enrolled` (`null` when the service could not be asked). Absent when no repository was chosen |

`tadpole setup --only <step>` (repeat it for more) runs and reports only the named steps, so a window can run one step at a time and draw each result as it arrives. The step names are `preflight`, `manifest`, `upgrade-prep`, `binaries`, `shim`, `path-line`, `service-login`, `service`, `upgrade-verify`, `enrol`, `selftest`, `app` and `app-login`. It works with `--dry-run` and `--yes` like the whole run. Every step is still *looked at* (reading only), so a chosen step that needs an earlier one which is not done yet, and was not chosen, stops with nothing changed and says which: `this step needs the step `manifest` first, and it is not done yet`, with the command to run first. The steps run in their usual order whatever order `--only` is given in; each keeps its own number in `n`; the document gains `only` (the chosen ids) and has no `doctor` or `what_now` (run `tadpole doctor` for that). When every chosen step is skipped (its own flag was not given, or it cannot run here) and none has work to do, the outcome is `skipped` and the text says which step was skipped; `nothing_to_do` is only for chosen steps that are done ([#609](https://github.com/dills122/tadpole/issues/609)). An unknown name is a usage error that lists the steps; `--only` does not go with `--rollback`. Without `--only` nothing changes. [measured: unit tests; a streaming form (`--json-lines`) and plain-words `skipped` notes without command-line flags, also wished for in [#430](https://github.com/dills122/tadpole/issues/430) and [#431](https://github.com/dills122/tadpole/issues/431), are not built.]

Safe to repeat: a step that is already done says `already done`, and a run that stopped half way is finished by the next one. Without a terminal and without `--yes`, nothing runs. `--yes` answers the main question only; the PATH line and the login agents each need their own flag (`--add-path-line`, `--login-service`, `--login-app`).

## 6. Check that it works

1. **The PATH line.** If you said No, add it with `~/.tadpole/bin/tadpole setup --add-path-line` (one line, once; a bare `tadpole` is not found until the line is in). Open a **new terminal**, then [measured]:

   ```sh
   type -a git
   ```
   ```
   git is /Users/you/.tadpole/shimbin/git
   git is /usr/bin/git
   ```

   The Tadpole one must be first.
2. **Enrol a repository** (setup never searches your folders) [measured]. Inside the repository:

   ```sh
   tadpole enroll
   ```
   ```
   Enrolled my-project. Worktrees created from now on use Tadpole.
   my-project (repo_55fef8b4184d12e115da280b9792a39f): enabled, available, 1 worktrees (0 managed, 0 pending, 0 missed, 1 unmanaged, 0 unknown)
   ```

   Setup's own question and `tadpole setup --repo <path>` do the same after a read-only look at what the repository holds. Things Tadpole leaves to plain Git (submodules, Git LFS and filters, some hooks, sparse checkouts) are named in that look and in [the alpha guide](alpha.md#what-works-today). Existing worktrees stay as they are (`unmanaged`).
3. **Make a worktree.** It is made by cloning, so it shares disk space with your other worktrees [measured]:

   ```sh
   git worktree add -b try ../try
   tadpole inventory
   ```
   ```
   my-project (repo_55fef8b4...): enabled, available, 2 worktrees (1 managed, 0 pending, 0 missed, 1 unmanaged, 0 unknown)
     branch  id        coverage   changes  cleanup  shared        private       unmeasurable  path
     main    wt_2c49…  unmanaged  clean    current  4.1 KB        0 B           none          /Users/you/code/my-project
     try     wt_7d3d…  managed    clean    current  not measured  not measured  not measured  /Users/you/code/try
     "not measured" means Tadpole has not measured that worktree's disk use. It is not 0 bytes.
   ```
   (Columns shortened here.) `managed` means Tadpole made it. `not measured` is words, never `0 B`: nothing is claimed that was not measured.
4. **Doctor.** `tadpole doctor` checks the shim, the service and the markers and says how to fix each yellow line [measured]:

   ```
   [ok  ] shim installed: /Users/you/.tadpole/shimbin/git (found on PATH)
   [ok  ] shim first on PATH: this terminal runs the shim for `git`
   [ok  ] real git: /usr/bin/git, not the shim
   ```

   **[Screenshot S9: `tadpole doctor` all green, and one yellow line with its fix]**

The menu bar icon and window **[Screenshot S8]** come from the app; if the icon is hidden behind the notch, open Tadpole again and it opens its window.

### Check which Git a shell can find

Run `tadpole doctor --shells` for a separate report, even when the service is down. It lists executable Git paths in order, checks the startup files for the exact Tadpole line and counts readable launcher processes that find the shim path first. Add `--json` for structured output. An unused shell needs no fix. A mixed result means the readable processes disagree. It cannot tell which process created a worktree.

The report starts no shell by default. A login shell can build a different PATH. For example, macOS `path_helper` can put system Git first. Check for a redirected configuration directory (`ZDOTDIR` or `XDG_CONFIG_HOME`) before relying on a file in its usual location.

**Only if you trust your startup code**, run `tadpole doctor --shells --probe-shell zsh` to compare with a fresh non-interactive login shell. You can substitute `bash` or `fish`. The command warns before starting the shell because its startup files can run programs and change files. This samples executable lookup on PATH. Aliases, functions and programs using an absolute Git path can behave differently. Check `command -v git` in the actual creating shell when possible.

## 7. Using it with agents

An agent (or an IDE) only gets a worktree that shares disk space when **its** `git` is the shim, which means the shim folder must be first on **that program's** `PATH`. Terminals read the PATH line. Programs started from the Dock or by launchd do not read shell files and see a minimal `PATH`, so they run the real Git. Plain Git still makes a correct worktree (the shim fails open), but Tadpole does not manage it. Give such a launcher its own `PATH` that starts with `~/.tadpole/shimbin`.

### Review more than one shell

After installing the shim with `tadpole setup`, you can review one or more startup files. These commands only preview changes.

```sh
tadpole setup --shells detected
tadpole setup --shells all --json
tadpole setup --shell-plan --shell zsh
tadpole launchers setup codex_desktop --shell zsh --shell fish --dry-run
```

With repeated `--shell` names in a terminal, omit `--dry-run` to answer separately for each file. Each answer defaults to No. With `--shells detected` or `--shells all`, review the plan first. To apply it without prompts, repeat the command with the same selection and add `--apply-shell-plan` followed by the fingerprint printed in the preview. The fingerprint covers that operation, the launcher, the files and the current install record. If anything changes, preview again. Neither `--yes` nor `--add-path-line` approves a bulk plan.

A line affects every program reading the file. Login zsh reads `~/.zprofile`. Login bash uses the first existing file in `~/.bash_profile`, `~/.bash_login`, `~/.profile` order. Fish uses `~/.config/fish/config.fish`. Missing shells stay disabled. Manage redirected, generated or ambiguous files yourself. A session that sets `ZDOTDIR` or `XDG_CONFIG_HOME` (for example an Orchestrator agent terminal) blocks only *adding* a line, because that session may read another file. Ordinary `tadpole doctor` does not judge the redirect (use `tadpole doctor --shells`), and uninstall and undo still remove the exact recorded line from such a session ([#889](https://github.com/dills122/tadpole/issues/889)). An in-home link needs separate confirmation in a terminal. Check `command -v git` in the intended shell after reopening it. A recorded line cannot guarantee which Git a desktop program starts. Only `tadpole launchers verify <name> --probe-login-shell` runs the login shell, which can execute startup code.

Use `tadpole launchers undo <name> --shell zsh` for a single dependency or `tadpole launchers undo <name|all>` to review all dependencies. Setup claims and other launchers keep shared lines in place. Review older records of uncertain origin manually. Uninstall leaves external lines alone. It also leaves a line Tadpole cannot prove it wrote (an earlier record, `legacy`) even when that file holds other Tadpole references. It names the file and the lines to delete by hand, and removes the rest; it no longer stops the whole uninstall ([#876](https://github.com/dills122/tadpole/issues/876)). A line Tadpole wrote that has changed still stops uninstall, so its undo record is not lost. You decide when to relaunch apps.

The first approved change keeps a private recovery copy of the old install record. Older builds cannot change the new format. If the version kept for rollback is 0.1.0-alpha.1, alpha.2 or alpha.3, that does not matter: setup does not go back to those ([below](#going-back-to-010-alpha1-alpha2-or-alpha3)). If another kept version would lose the records, setup refuses and names `tadpole setup --retire-rollback`: it moves `~/.tadpole/previous/<version>` to `~/.tadpole/retired/` after you agree, and you can then no longer roll back to that version with setup. Moving the folder back restores the rollback. After an interruption, preview again and check the completed files. Unexpected edits need manual review. These CLI changes follow the [multi-shell decisions](design/multi-shell-setup.md) and remain [unverified] on a real installation.

*Built (2026-12-10, launcher setup slice 2):* `tadpole launchers setup <name>` and the **Set Up…** button in the app's Launchers section wire one program: they make sure the PATH line is in your login shell's startup file and record in `~/.tadpole/install.json` that the program relies on it. Each shows what it will change first (`--dry-run`, or the sheet in the app) and asks; `--yes` never adds the line, only `--add-path-line` or your answer does. `tadpole launchers undo <name|all>` (or **Undo…**) removes exactly what was recorded: the line goes only when `launchers setup` added it and no other program set up still relies on it. Tadpole never quits or restarts the program; it says when to quit and reopen it. Nothing here was tried on a real Mac with a desktop app yet [unverified on a real Mac]; the hand tests are in section 11 of the [launcher setup design](design/launcher-setup.md).

`tadpole coverage` shows which launchers used the shim and which did not [measured]:

```
Launchers (who ran `git worktree add`):
  orchestrator  not seen in 7 days
  claude_cli  not seen in 7 days
  codex_desktop  not seen in 7 days
  plain_terminal  managed
  A launcher reads `not seen in 7 days` until Tadpole sees it use the shim. `tadpole launchers list` says which programs are installed.
```

`not seen in 7 days` means exactly that, not "bypassed": a launcher that has not run `git worktree add` since the shim was installed reads the same. [The sample above was measured with the earlier wording, which printed `missed` for these rows; the words changed on 2026-12-09, owner answer L5, and `--json` still carries the wire word `missed`.] The text of `tadpole status` and `tadpole coverage` leaves out a program that is not installed on this Mac and that Tadpole has not seen; `tadpole launchers list` shows what is installed and `tadpole launchers verify <name>` checks one program.

*Built (read-only, 2026-12-09):* `tadpole launchers list [--all]` and `tadpole launchers verify <name|all>` (with `--json`) find the agent programs on this Mac and say, from facts, whether each one's `git` is the shim. They change nothing. Set up and Undo are described above.

*Built (2026-12-14, [#766](https://github.com/dills122/tadpole/issues/766)):* a program can run some processes that find the shim's `git` and others that find another one, for example a login zsh child that `path_helper` reorders. `verify` now prints the process reach (all, mixed, none, unreadable or unseen) with counts, and mixed is a look (exit 5), not a pass. Configuration is not observation: when enrolled repositories hold missed worktrees and Tadpole has not seen a set-up program make a worktree, `verify` says so, names no program as the cause, and points to `tadpole doctor --shells`, `command -v git` in the creating shell, the zsh line via `tadpole launchers setup <name> --shell zsh --dry-run` and `TADPOLE_GIT_SHIM_EXPLAIN=1` for the next add. `--json` adds `configured`, `process_reach`, `misses_without_observed_creation` and `missed_worktrees`; `state` and `state_text` are unchanged. Tested with fake process tables only, [unverified] on a real Mac.

**Codex desktop and other apps started from the Dock** [measured on 2026-12-09: a Dock-started app showed `PATH=/usr/bin:/bin:/usr/sbin:/sbin`; a Codex relaunch has not been run, [unverified] on a real Mac]. They do not see `~/.tadpole/shimbin`, so their Git is the real one and the launcher stays `not seen in 7 days` (`missed` on the wire). To bring one in, quit it and start it again with the shim first on its `PATH` and its name set, for example `open --env PATH="$HOME/.tadpole/shimbin:/usr/bin:/bin:/usr/sbin:/sbin" --env TADPOLE_LAUNCHER=codex_desktop -a <app>`. The name matters: Tadpole cannot tell a Codex desktop process from any other node or Electron program by its parent process alone. Tadpole changes neither the app nor your login settings; the relaunch is yours to do.

**Claude Code** is named by its program name. Claude Code installs as `~/.local/share/claude/versions/<version>` behind a `claude` link, and the shim reads that resolved name [measured: live process paths on 2026-12-09]. Shims built before this change record the version number instead, so `claude_cli` stays `not seen in 7 days`; run **Finish updating**, or `tadpole setup` from the new app, to pick up the fix: setup replaces a shim that differs from the new app's, and keeps the pinned real Git (`tadpole shim install` also works but needs `--dir ~/.tadpole/shimbin`) [measured 2026-12-10: a scratch home, alpha.1 then the current build]. Git calls that Claude Code makes through its shell are named `plain_terminal`; `claude_cli` turns `managed` when Claude Code itself runs `git worktree add`, for example `claude --worktree <name>`.

`missed` means plain Git made the worktree in an enrolled repository, because the shim was not in the way or the request used a form Tadpole leaves to Git (for example `-q`). `tadpole pause` is the off switch for new worktrees: they use plain Git until `tadpole resume` [measured]:

```
Paused my-project. New worktrees there use plain Git until you run `tadpole resume my-project`.
Existing worktrees are untouched.
```

## 8. Update

**By download** [unverified on a real Mac for this guide]. Quit Tadpole, drag the new `Tadpole.app` over the old one and open it. The app sees that its programs are newer than the record in `~/.tadpole/install.json` and finishes the update by itself (since alpha.5; before, it offered **Finish Updating…**, **[Screenshot S10]**). From a terminal: `tadpole setup --keep-app` from the new app (`/Applications/Tadpole.app/Contents/Helpers/tadpole setup --keep-app`); the app stays open.

**What an update does** [measured, with different programs on a throwaway home]: it stops the service, keeps **one** previous version in `~/.tadpole/previous`, copies the new programs, starts the service, and checks that what was there before is still there.

```
  3 upgrade-prep  done          stopped the service and kept version 0.0.0 in ~/.tadpole/previous/0.0.0
  4 binaries      done          copied tadpole and tadpoled to ~/.tadpole/bin
  ...
  9 upgrade-verify done          version 0.0.0 runs, and what was there before is still there
```

**If Tadpole is open when you update**, add `--keep-app` (`tadpole setup --keep-app`): the update is the same, but setup does not ask the open app to quit, and its plan ends with `The app stays open (--keep-app); restart it when this is done.` [measured: that plan line, on a throwaway home with no app open; an open app staying open is unverified on a real Mac].

**Finishing only the update** (`tadpole setup --upgrade-only`, added 2026-12-17 for the app's automatic finish, [#909](https://github.com/dills122/tadpole/issues/909)): runs only the update steps (stop the service, keep the previous version, replace the programs and the shim, start the service, check). It never touches a shell file, a login item or a repository. It stops with nothing changed when a person has to decide: Tadpole is not set up, a kept version is in the way, the programs in `~/.tadpole` were changed by something else, you went back with `--rollback` (below), the app is older than the programs, or the Git the shim uses is gone (`--git <path>` picks another). With `--json` the result is in `finish`; `--events` prints progress on stderr. The full contract is [section 13 of the finish design](design/finish-updating.md#13-the-command-line-contract-for-the-automatic-finish-2026-12-17). If keeping the previous version fails after the service was stopped, setup now starts the old service again before it stops. [measured: tests on a throwaway home with a fake service; [unverified] on a real Mac.]

**Updating from inside the app** is optional. Open **Settings** > **Updates** and press **Check now**, or enable the daily check. If this copy cannot update itself, choose **Open the Releases page** instead. Sparkle replaces the app only after you agree to install the update. After the relaunch the app finishes the update by itself: the sidebar footer shows "Finishing update…", then "Updated to {version}", and asks only when a decision is needed (since alpha.5, [#909](https://github.com/dills122/tadpole/issues/909)). A developer build signed ad hoc shows **Finish Updating…** with the Terminal line instead. The [alpha.3 Appcast workflow](https://github.com/dills122/tadpole/actions/runs/49037798531) committed the signed update feed to `site` [measured in CI]. The steps in the app are [unverified] on a real Mac for this guide. If an update has downloaded and its "Install and Relaunch" window is open, the first quit does not quit Tadpole: quitting would install the update, so Tadpole cancels the update instead and says so; quit again to quit. A `tadpole setup` or `tadpole setup --rollback` run at that moment stops with nothing changed (the app said no); run it again once Tadpole has quit. Plan: [design/updates.md](design/updates.md); the earlier own-updater plan is superseded ([design/updates-own-updater.md](design/updates-own-updater.md)).

**Roll back** [measured]:

```sh
tadpole setup --rollback
```
```
Rolled back to version 0.0.0.
The service is running again.
```

**A rollback holds the update** (since 2026-12-17): it writes `~/.tadpole/update-hold.json`, so the app does not update the programs to the version you left again by itself. Choose **Update now** in the app, or run `tadpole setup`, when you want it again; a newer version is not held. With `--keep-app` the rollback leaves the open app running. `tadpole uninstall` removes the hold. [measured: tests on a throwaway home with a fake service.]

**What a rollback does with the service's data** (`~/Library/Application Support/Tadpole`, where the list of your repositories lives): it leaves it as it is. It puts back the copy that the update saved only when the old service refuses to start because the data is newer than it understands (it says `registry schema ... is newer than this build supports`). Before it puts anything back, it copies the data as it is now to `~/.tadpole/previous/<version>/state-at-rollback/` and says so. If that copy fails, it says so, leaves your current data in place, and stops. The same goes for putting the old data back, unless it fails in the very last part, while the files are being replaced: then some files can be old and some new, and it names the folder with the copy. If the old service does not start for another reason (it is slow, or something else went wrong), the rollback leaves your data alone, says why the service did not start, and stops. If you know the old version needs the old data, run `tadpole setup --rollback --restore-state --yes`. It keeps a copy of the current data first, as above. [measured: tests on a throwaway home with a fake service; [unverified] on a real Mac.]

#### Going back to 0.1.0-alpha.1, alpha.2 or alpha.3

Setup does not go back to these three versions (owner decision 2026-12-30, [S147](sources.md)). Updating from them works as before. After such an update, `tadpole setup --rollback` refuses before it stops or changes anything. If the update itself fails, whichever step failed says how to install the old version again, and the app offers this guide instead of **Go back**. For example for alpha.3:

1. If the update was cut off part way (a power loss, a full disk), first run `/Applications/Tadpole.app/Contents/Helpers/tadpole setup` with the newer app. Uninstall leaves every program that is not the one setup recorded, and the old setup would then stop at it and ask you to move it aside.
2. **Uninstall deletes the copy of the service's data that the update kept** (`~/.tadpole/previous/0.1.0-alpha.3/state`). If the newer version could not read its data, or you are not sure, copy it first: `cp -R ~/.tadpole/previous/0.1.0-alpha.3/state ~/Desktop/tadpole-state`.
3. Run `~/.tadpole/bin/tadpole uninstall` ([section 9](#9-pause-and-uninstall)). Your repositories, worktrees and the service's data in `~/Library/Application Support/Tadpole` (the list of repositories) stay.
4. Only if that data is damaged: move `~/Library/Application Support/Tadpole` aside and put the copy from step 2 in its place under the same name. It is the data as it was just before the update.
5. Download `Tadpole-0.1.0-alpha.3.dmg` from [its release page](https://github.com/dills122/tadpole/releases/tag/v0.1.0-alpha.3).
6. Drag Tadpole to Applications, replacing the newer one, open it and set it up as in sections [3](#3-install-by-download) and [5](#5-run-tadpole-setup).

[measured: unit tests on throwaway homes with a fake service, for the refusal, the messages and the uninstall; steps 4 to 6 are [unverified] on a real Mac.] Before this change, a rollback to alpha.2 or alpha.3 rewrote the record of your PATH lines in an older layout first, and `--remove-added-shell-lines` took the added lines out ([#871](https://github.com/dills122/tadpole/issues/871)). Both are gone. This version still reads a record that such a rollback left.

**If a rollback is interrupted** (the Mac loses power, or the rollback is stopped, half way through putting the programs back): run `tadpole setup --rollback` again. It finishes the job. Until it is finished, a plain `tadpole setup` leaves `~/.tadpole/previous` alone and refuses with `A rollback to version <version> did not finish.` and the command to run. This also happens if the programs in `~/.tadpole/bin` are not the ones setup recorded. Setup no longer replaces the only complete copy of the old version with a mix of old and new programs. After the rollback is done, run `tadpole setup` from the new app again if you want the newer version. If an older build left a rollback to 0.1.0-alpha.1, alpha.2 or alpha.3 half done, run `tadpole setup` instead: it finishes the update. [measured: tests that stop a rollback between two programs, on a throwaway home with a fake service; [unverified] on a real Mac.]

**If an update is interrupted** (the Mac loses power, or setup is killed, half way through copying the programs): run `tadpole setup` again. Setup keeps the copy of the old version it made at the start in `~/.tadpole/previous`, and a second run does **not** copy over it, even though the programs in `~/.tadpole/bin` may now be part old and part new. The plan says `finish an interrupted upgrade`, the run finishes the update, and `tadpole setup --rollback` still goes back to the complete old version (0.1.0-alpha.4 or later). If you would rather not finish it, run `tadpole setup --rollback` first; it also works straight after the interruption. [measured: tests that stop between replacing `tadpole` and `tadpoled`, on a throwaway home with a fake service; [unverified] on a real Mac, where no real crash was caused.] Not touched by an interruption: the app (setup never copies it, it only records where it is) and the login agents (their files name the same program paths in every version, so setup writes them the same way each time) [inferred from the code].

## 9. Pause, and uninstall

`tadpole pause` and `tadpole resume` are in [section 7](#7-using-it-with-agents). To take Tadpole out, look first [measured]:

```sh
tadpole uninstall --dry-run
```
```
Tadpole uninstall (dry run: nothing will be changed)
  1 path-line     would do      remove the one line setup added to ~/.zprofile (only if it is still exactly that line)
  2 app           would do      quit the app if it is running (setup installed no login agent for it)
  3 service       would do      stop the service
  4 shim          would do      remove the Git shim and its config from ~/.tadpole/shimbin (only the files setup placed, unchanged)
  5 binaries      would do      remove tadpole and tadpoled from ~/.tadpole/bin (only the files setup placed, unchanged)
  6 record        would do      remove ~/.tadpole/install.json, and ~/.tadpole itself if nothing else is in it
It leaves, and does not touch:
  - your repositories and every worktree (they are ordinary files)
  - the Tadpole app, wherever you put it
  - ~/Library/Application Support/Tadpole, ~/Library/Logs/Tadpole (the registry and the log) and each enrolled repository's `.git/tadpole` marker; `tadpole uninstall --purge` removes the registry and the log, and the markers of the repositories setup enrolled (for one enrolled with `tadpole enroll`, run `tadpole release --purge <repo>`)
Nothing was changed.
```

Then `tadpole uninstall` (it asks `Remove these? [y/N]`) ends with `Tadpole is uninstalled.` [measured]. Once it has removed the shim it also says to run `hash -r`, or open a new terminal, in terminals that were already open: bash remembers where it found `git`, and until then `git` there fails with "No such file or directory", exit 127 ([measured] 2026-12-09, audit C F9; zsh looks again by itself). It removes only what setup recorded and only while those files are still the ones setup placed. If a shell startup file was replaced since setup (some editors and dotfile tools save that way), uninstall shows the line and asks about that file separately; with `--yes` it stops there instead, because the same text may mean something else in the new file ([#1058](https://github.com/dills122/tadpole/issues/1058)). It is safe to stop half way and to run again. `--purge` also removes the registry and the log, and releases and removes the `.git/tadpole` folder of **each repository setup enrolled** (the ones you picked during setup or passed with `--repo`), after a second question that names them; it never deletes a worktree. It does that first: if one of them cannot be released (work in it is unfinished, the service is not running, or the disk it is on is not connected), the run stops there with exit code 1 and removes nothing else, so you can fix it and run `tadpole uninstall --purge` again ([#1041](https://github.com/dills122/tadpole/issues/1041)). A repository you deleted, or released yourself before, does not stop it. Nor does one you moved, because Tadpole cannot tell it from a deleted one: the output names the path where no repository was found, and Tadpole's folder stays inside the moved repository, at `.git/tadpole`. A repository you enrolled later with `tadpole enroll` (section 6) is not in setup's record, so `--purge` leaves its `.git/tadpole` folder and, once the registry is gone, nothing lists it any more: run `tadpole release --purge <repo>` in each such repository **before** `tadpole uninstall --purge`, while the service is still running ([#553](https://github.com/dills122/tadpole/issues/553)). (The dry-run text above is the 2026-12-09 wording; the run that was measured printed "each repository's `.git/tadpole` marker; `tadpole uninstall --purge` removes them".) Uninstall also removes the backup in `~/.tadpole/previous/`, even without `--purge`. The app, its preferences and any update cache stay on your Mac ([what Tadpole writes](trust.md#3-what-does-it-do-on-my-mac)). Last, drag `Tadpole.app` from Applications to the Trash.

## 10. Troubleshooting

Quoted text is what the program prints. Rows marked [measured] were reproduced on a throwaway home; [inferred] rows are read from the code.

**Help on the command line** (2026-12-10, [#197](https://github.com/dills122/tadpole/issues/197); [measured] on the built binary in a pseudo-terminal and piped). `tadpole --help` lists every command; on a real terminal at least 24 columns wide and 14 lines tall it opens with the small ASCII Tadpole mark (the owner chose ASCII only, so there is no colour and `NO_COLOR` changes nothing), and it prints the text alone when the output is piped, redirected, under `--json` or on a `dumb` terminal. `tadpole <command> --help` says what that command writes and refuses, and `status`, `cleanup` and `remove` show examples:

```text
$ tadpole cleanup --help
tadpole cleanup [<repo>] [--dry-run | --apply [--yes]]
...
Examples:
  tadpole cleanup                 See what is ready to go. Removes nothing.
```

A mistyped command names the close one, for example `Unknown command `cleaup`. Did you mean `cleanup`?` (exit 2, on stderr).

| What you see | Why | What to do |
|---|---|---|
| `tadpole: command not found` ([measured]: `bash: tadpole: command not found`) | `~/.tadpole/bin` is not on `PATH` (the PATH line was declined, or this terminal is older than it) | Open a new terminal, or run `~/.tadpole/bin/tadpole ...`, or `~/.tadpole/bin/tadpole setup --add-path-line` |
| Doctor: `[look] shim installed: no Tadpole shim is on this terminal's PATH, so git worktree add runs plain Git.` ([measured]) | The shim folder is not on this terminal's `PATH` | Add the line setup showed (or `~/.tadpole/bin/tadpole setup --add-path-line`), then open a new terminal; `type -a git` must list `~/.tadpole/shimbin/git` first |
| Doctor: `[look] shim first on PATH: this terminal runs /path/to/git before the shim.` ([measured]) | Something else (Homebrew, a version manager) comes earlier on `PATH` | Put Tadpole's line after those lines in the same file, then open a new terminal. Doctor prints the `export` line; in fish it prints the `fish_add_path` line |
| An app, an IDE or an agent started from the Dock makes worktrees but `tadpole coverage` lists its launcher as `missed` | Programs started from the Dock or by launchd do not read shell files, so they have a minimal `PATH` and run the real Git ([measured]: a `git worktree add` run with `PATH=/usr/bin:/bin` made a normal worktree, and `tadpole inventory` straight afterwards did not list it) | Start that program with a `PATH` that begins with `~/.tadpole/shimbin`, or set it in its own launcher settings |
| Doctor or a command says the shim is not there, or a command prints `no Tadpole shim in <folder> (it needs both git and git-shim.conf)` ([inferred]; with `git-shim.conf` removed, [measured]: plain `git status` still worked and doctor said `no Tadpole shim is on this terminal's PATH`) | One of the two files in `~/.tadpole/shimbin` was deleted | `tadpole setup`: it puts back only what is missing. Git itself keeps working meanwhile (the shim fails open) |
| The real Git was removed or moved (a Homebrew uninstall, a Command Line Tools reinstall) and doctor says the pinned Git is not valid ([inferred]) | The shim pins one real Git when it is installed | `tadpole setup --git /path/to/git` pins another |
| `tadpole status` says `Tadpole is not running (the socket is left over from a service that stopped).` ([measured]) | The service was killed or the Mac restarted; a socket or pid file was left behind. Plain Git keeps working | `tadpole service start`. It prints what it cleaned: `Cleaned up first: removed the stale pid file ... (process N is not a running Tadpole service).` and `removed the stale socket ... (nothing was listening on it)`. It never removes a live one |
| `tadpole service start` says `The Tadpole service is already running (process N). Nothing was started.` ([measured]) | It is running; a second copy cannot use the same socket | Nothing to do. `tadpole service stop` first if you want a restart |
| `tadpole service install` says `A Tadpole service is already running as an ordinary process, and a second one cannot use the same socket.` ([inferred]: `crates/cli/src/service/login_agent.rs`; seen on the real install on 2026-12-08) | The service was started by hand and the login agent cannot share its socket | `tadpole service stop`, then `tadpole service install` again. Setup does this for you after asking |
| The service does not start at login after you moved or replaced `tadpoled` ([inferred]) | The login agent still names the old path ([#288](https://github.com/dills122/tadpole/issues/288)) | `tadpole service install` again. Setup always uses `~/.tadpole/bin/tadpoled` |
| Setup refuses: root, not macOS 14 or later, no Apple silicon, home folder not on APFS, no real Git, or `install.json` unreadable | It checks before it writes | The message says which, and what to do |
| `The socket path ... is too long for a Unix socket (limit about 100 bytes).` ([inferred]) | A `--dir` far from `~/Library` | Use a shorter folder |
| `tadpole status` exits 3 | The service is not running: a normal state | `tadpole service start` |
| `tadpole doctor` exits 5 | It found lines to look at, each with its fix | Read the `[look]` lines |
| macOS says Tadpole "is damaged" or "cannot be opened" ([unverified]) | An interrupted download, or an unsigned build you made yourself | Check `shasum -a 256 -c SHA256SUMS`; for an unsigned build see [release guide](release.md#1-rehearse-without-any-secret-a-manual-run) |
| Two Tadpole icons in the menu bar | An old bare tray plus the app | Quit the old one, open the app once ([alpha guide](alpha.md#the-tray-app-as-tadpoleapp)) |
| Upgrading from a build made before the rename | Old names | [Upgrading from the old names](alpha.md#upgrading-from-the-old-names) |

## 11. Report a problem

`tadpole trust` prints the facts to paste into an issue (version, checksums, the shim, what it manages); it reads only and opens no network connection itself (the `spctl` check it runs on the app is macOS's own, and macOS may ask Apple about the app's notarization when it checks, as it does for any app) [unverified: whether `spctl` contacts Apple was not observed]. Add what you ran and what you saw. **Leave out** repository contents, private paths and names (the command hides repository paths unless you add `--paths`). The list of what helps is in [the alpha guide](alpha.md#what-to-report).

## What this guide did not check

- The downloaded image, the macOS dialogs, the Welcome window and every screenshot: they need a real release and a real Mac [unverified]. Placeholders are marked **[Screenshot Sn]**; the list is in [`install/`](install/README.md).
- Login agents (`--login-service`, `--login-app`) were not run for this guide, because a test home does not give launchd another user; they are covered by the program's own tests and by hand on a fresh account ([#429](https://github.com/dills122/tadpole/issues/429)).
- Shells other than zsh were not run (bash and fish are [inferred] from setup's own text).

# Install and setup: a real alpha install, build and configuration path

2026-12-08 · worker session treepool-197 · request: the owner's "put together a nice user friendly install and setup guide or automated process; we are more or less ready for an alpha release, we just need a real install, build and configuration setup all hashed out" (relayed by the coordinating orchestrator in a brief kept outside Git; no source id assigned) · **Status: the eight questions of [section 11](#11-owner-decisions) were answered by the owner on 2026-12-08 (evening); the design is now the approved plan. Distribution is ONE thing, a signed and notarized `Tadpole.app` as a GitHub Release download, and the first alpha is signed from day one (decision 7): it is not published until the owner has added the signing secrets and the approval gate.** The owner's step-by-step signing checklist is [release/owner-signing-checklist.md](../release/owner-signing-checklist.md). No product code is changed by this document. The build plan ([section 10](#10-build-plan)) is filed as issues and tracked in [#353](https://github.com/dills122/tadpole/issues/353).

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** a test or a run on this host, with the evidence named; **[inferred]** reasoned, or read from the code (a claim about what the code does is [inferred] unless a test or run is cited); **[unverified]** not checked. Command names are the real ones as of `main` at `269d334` unless the text says *proposed*.

## 1. Summary

**Alpha distribution is one thing (owner decision, 2026-12-08): a signed and notarized `Tadpole.app`, downloaded from a GitHub Release on this repository.** This design makes that real. The app carries the `tadpole` command, the `tadpoled` service and the Git shim inside the bundle and opens a first-run setup screen; the same steps are available to terminal users as `tadpole setup`. The screen and the command are two front ends to one engine. The engine copies the three programs to `~/.tadpole`, installs the shim with the real Git pinned, offers one reversible PATH line, starts the service (and, only if asked, at login), enrols repositories after a dry run, runs `doctor`, and records everything it did in `~/.tadpole/install.json`, so `tadpole uninstall` can undo exactly that and nothing else. The release is a disk image (DMG: drag the app to Applications) with a `SHA256SUMS` file; a zip would work the same way and is the fallback if the image gives trouble. **Signed from day one (owner decision 7, 2026-12-08):** the first alpha is not published until the owner has added the signing secrets and the approval gate; there is no unsigned public pre-release. Unsigned builds exist only as workflow artifacts and local builds, for the owner's own testing.

**Deferred, revisit after real users:** `.pkg`, Homebrew cask or tap, `curl | sh` or any build-from-source installer, automatic update, an opt-in network version check, Intel Macs, a Mac App Store build, build provenance attestations. See [section 4](#4-distribution-for-the-alpha-one-signed-app-download).

**What the owner does by hand for the first signed release** is in [section 7.3](#73-what-the-owner-does-by-hand-for-the-first-signed-release) and, step by step for a beginner, in the [owner signing checklist](../release/owner-signing-checklist.md); what works without any of it (for the owner's own testing) is in [section 7.2](#72-what-works-without-signing-the-unsigned-build-and-gatekeeper). **Owner questions:** all eight are answered ([section 11](#11-owner-decisions)); what can start now and what waits for the owner is in [section 10.4](#104-what-can-start-now-and-what-waits-for-the-owner). **Size:** 17 open issues, about 20 agent-days, about 1 to 2 calendar weeks with 4 workers at once, plus roughly 3 to 4 hours of owner time [inferred; [section 10.3](#103-size-and-critical-path)].

## 2. Facts already decided, and the starting point

### 2.1 Decided (not re-asked)

Code is Apache-2.0, holder "Tadpole contributors", open source ([brief](../brief.md), [LICENSE](../../LICENSE)). The owner signs as an individual with the existing Apple Developer membership (option A, [brief entry 2026-12-08 item 10](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#297](https://github.com/dills122/tadpole/issues/297)); the credit to Shrimpworks goes in About. Bundle id prefix `io.github.dills122.tadpole`. macOS on Apple silicon, APFS only. **No `sudo` and no system-wide change in the alpha**: everything lives under `~/.tadpole` and `~/Library`. The PATH change is **one** reversible line the user approves. The shim fails open ([alpha guide](../alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha) gap 8). Certificates and secrets are never in the repository or in a worker prompt; the owner puts signing secrets into GitHub Actions secrets or signs by hand. **Distribution (owner decision 2026-12-08, relayed by the coordinating orchestrator, no source id): for the alpha, one thing only, a signed and notarized app as a download (a GitHub Release asset, DMG or zip) on this repository; offerings are expanded later, once there are real users.**

### 2.2 What exists today [inferred: code and docs read; the cut-over runs are [measured] where marked]

| Piece | Today | Gap for a real install |
|---|---|---|
| Build | `cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim` (about a minute per the [README](../../README.md#quick-start)); toolchain pinned in `rust-toolchain.toml` (1.97.1); the app is `swift build` in `app/` (macOS 14 or later) | No release build, no versioning: the workspace version is `0.0.0` and the license field says `UNLICENSED` while `LICENSE` is Apache-2.0 [measured: `Cargo.toml` lines 11 and 16] |
| Shim | `tadpole shim install --dir <dir>` copies the shim as `git`, writes `git-shim.conf` with `real_git` pinned to the first real Git on the PATH of the shell that ran it, refuses to pin itself or a copy of itself, never edits PATH, prints the export line (`crates/cli/src/shim.rs`) | The pin depends on the installing shell's PATH ([dogfood prep](../usability/dogfood-prep-1.md): an Orchestrator worker shell, not the owner's fish shell, pinned `/usr/bin/git`) [measured] |
| Service | `service start`/`stop`/`status`; opt-in `service install` writes `~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist` and loads it; `service uninstall` removes only that file; stale socket and pid file cleaned at start; refuses as root and while a plain-process service holds the socket (`crates/cli/src/service.rs`, `launchd.rs`) | The plist records the binary path it was given; nothing checks it later ([#288](https://github.com/dills122/tadpole/issues/288)). `service install` records `tadpoled` next to the running `tadpole`, so running it from inside an app bundle or `target/` would record a path that goes away |
| App | `scripts/make-app-bundle.sh` makes `~/.tadpole/Tadpole.app` (ad hoc signed, id `io.github.dills122.tadpole`, `LSUIElement`); `tadpole app install-login` opens that exact path at login; Settings has the Start at login switch ([UI-9](https://github.com/dills122/tadpole/pull/323)) which runs the CLI from `~/.tadpole/bin/tadpole` | Path is fixed at `~/.tadpole/Tadpole.app` in the CLI and in `app/Sources/Settings/LoginItem.swift`; a downloaded app lives in `/Applications` |
| Doctor | Checks service, protocol, registry, volumes, markers, the shim (installed, first on PATH, real Git valid) and an "After a restart" section with fix lines for zsh, bash and fish; exit 5 when something needs a look | No check that installed binaries are older than the bundle ([#259](https://github.com/dills122/tadpole/issues/259)); no plist-path check |
| Release | None. `ci.yml` and `ci-retry.yml` only; PRs run cheap Linux jobs, macOS jobs run on `main` and nightly | No release workflow, no DMG, no checksums |
| Upgrade | No command. The owner's R1 cut-over was a hand-checked script (`cutover-stageB.sh`, kept in the orchestrator's artifact folder, outside Git) | The order it taught us is in [section 6](#6-upgrade) |
| Uninstall | `service uninstall`, `app uninstall-login`, `release --purge` exist separately | Nothing removes the shim directory, the binaries or a PATH line, and nothing says what to do first |

**Lessons the cut-over taught us** [measured, 2026-12-08, stage B attempts]: (1) `service install` refused while the new daemon ran as a plain process ("a second one cannot use the same socket"), so the order is stop, then install; (2) stop everything with the *old* programs before replacing files; (3) keep a way back before the first change (a `cp -cR` clone of the state folder and a copy of the old binaries took no noticeable time on APFS); (4) only the daemon migrates state; (5) check against a recorded BEFORE (status, inventory, marker bytes, `installed_at`); (6) a connect test beats `nc -zU` for "is anything listening" on macOS; (7) a rehearsal on a scratch HOME that refuses any other HOME caught problems before the real run, but it could not exercise launchd or the tray.

## 3. The user journeys

Three people, in plain words. "You see" is what the new flow should print or show; text marked *proposed* does not exist yet, text quoted from the CLI does.

### 3.1 The developer who builds from source

Needs macOS 14 or later on Apple silicon, APFS, Git (Xcode command line tools are enough), Rust (`rustup` picks the pinned version) and Xcode with Swift for the app.

| # | You do | You see |
|---|---|---|
| 1 | `git clone https://github.com/dills122/tadpole.git && cd tadpole` | The repository. |
| 2 | `cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim` | About a minute of compiling; `target/release/{tadpole,tadpoled,git}`. The file called `git` is the shim: **never put `target/release` on your PATH.** |
| 3 | Optional, for the menu bar app: `scripts/make-app-bundle.sh --helpers target/release` (*proposed* flag, [#343](https://github.com/dills122/tadpole/issues/343)) | `Tadpole.app` in `~/.tadpole`, ad hoc signed, "not a release". Without the flag it builds the app alone, as today. |
| 4 | `target/release/tadpole setup --dry-run` (*proposed*, [#335](https://github.com/dills122/tadpole/issues/335)) | The whole plan, one line per step: what it would do, where, how to undo, and "nothing changed". |
| 5 | `target/release/tadpole setup` | The same plan, then one question per step that changes something. At the end: doctor output and a short "what now". |
| 6 | Open a new terminal; `type -a git` | `~/.tadpole/shimbin/git` first, the real Git after it. If you declined the PATH line, setup printed it with the file name. |
| 7 | `cd your-repo && git worktree add -b try ../try` (`tadpole enroll` was done in step 5) | Plain Git's output, byte for byte. `tadpole inventory` lists `try` as `managed`. |
| 8 | `tadpole uninstall --dry-run`, then `tadpole uninstall` | What would be removed, and the list of what stays (state, logs, repositories). |

### 3.2 The alpha tester who downloads a release

Needs the same Mac and no developer tools except Git (Xcode command line tools).

| # | You do | You see |
|---|---|---|
| 1 | Open the GitHub Releases page, download `Tadpole-<version>.dmg` and `SHA256SUMS` | A pre-release with release notes, known problems and the same instructions as `docs/install.md`. |
| 2 | Optional: in Terminal, `shasum -a 256 -c SHA256SUMS` in the Downloads folder | `Tadpole-<version>.dmg: OK`. |
| 3 | Double-click the DMG, drag **Tadpole** onto **Applications** | A window with the app and an Applications shortcut. |
| 4 | Open Tadpole from Applications. macOS says it was downloaded from the Internet; click Open (only signed and notarized builds are published; an unsigned build from [section 7.2](#72-what-works-without-signing-the-unsigned-build-and-gatekeeper) is for the owner's own testing) | The menu bar icon (if the icon is hidden behind the notch, open Tadpole again: it opens its window, [#263](https://github.com/dills122/tadpole/issues/263)) and the **Welcome** window. |
| 5 | Welcome shows the steps. Click **Preview** | The dry run: each step, what it does, what undoes it. Nothing changed yet. |
| 6 | Click **Set up** | Steps run one by one with a check mark each. It asks, separately: add the one line to your shell file (shown, with the file name), start Tadpole at login, open the app at login. |
| 7 | Click **Add a repository**, pick a folder | A preview (APFS or not, free space, existing worktrees stay as they are, anything that sends it to plain Git) and a confirm button. |
| 8 | The last screen shows the doctor result and "what now" | Green lines, or a yellow line with the exact fix. |
| 9 | In a new Terminal window, in the enrolled repository: `git worktree add -b try ../try` | Same as plain Git. Tadpole's window shows the worktree as managed. |
| 10 | To remove: Tadpole menu, **Uninstall…**, or `tadpole uninstall` | The list of what goes and what stays; drag the app to the Trash yourself. |

### 3.3 The agent-heavy power user

Runs several coding agents (Orchestrator, Claude Code, Codex and similar) that each call `git worktree add`. Does steps 3.2 or 3.1 first, then:

| # | You do | You see |
|---|---|---|
| 1 | Re-run setup unattended on a second Mac: `tadpole setup --yes --add-path-line --login-service --login-app --repo ~/code/app --repo ~/code/api` (*proposed* flags) | The same plan printed to the terminal, every action named; `--yes` never hides a step. Without `--add-path-line`, `--login-service` and `--login-app` those three are not done and are printed as "skipped: needs your consent". |
| 2 | Make each launcher find the shim first. Terminals read the PATH line; **apps started from the Dock or by launchd do not read shell files** | `tadpole coverage` lists each launcher as `managed` or `missed`. A launcher stays `missed` until it uses the shim [measured: [alpha guide](../alpha.md) gap 2]. Orchestrator already puts `~/.tadpole/shimbin` first in its workers' PATH [measured: [dogfood trial 1](../usability/dogfood-trial-1.md)]; for other launchers, put that folder first in the launcher's own PATH setting. |
| 3 | Let the agents work for a day. `tadpole inventory`, `tadpole coverage`, the app's Space and Cleanup screens | Per-worktree shared and private space; cleanup candidates after 14 days of inactivity ([brief](../brief.md)). |
| 4 | Stop it for a while: `tadpole pause`; look again: `tadpole doctor` | The next worktree goes to plain Git; nothing existing changes. `tadpole resume` turns it back on. |
| 5 | Update later: download the new DMG, replace the app, open it | The app notices it is newer than the installed copy and offers **Finish updating** ([section 6](#6-upgrade)). |

## 4. Distribution for the alpha: one signed app download

**The decision:** a signed and notarized `Tadpole.app`, attached to a GitHub Release as a DMG (a zip is the fallback). The tester downloads it, drags it to Applications and opens it; the first-run screen asks before every change, and `tadpole setup` does the same from a terminal. This also fits the standing rules: no administrator rights, nothing system-wide, every change asked, shown and reversible. Developers who build from source use the same engine through `tadpole setup` (no second installer).

**Deferred (revisit after real users):** a signed `.pkg` (it installs as root and has no clean uninstall, the opposite of the no-`sudo` rule), a Homebrew cask or tap (it would only repackage this same download and add a second repository to keep current), a build-from-source `install.sh` (asks testers to install Rust and Xcode and to run a piped script), automatic update, Intel Macs and the Mac App Store (its sandbox cannot run a launchd agent or put a program named `git` on the PATH). No design or issue exists for any of them.

**Why the programs are copied out of the app instead of run from it.** The launchd agent and the shim must keep working while the user replaces the app (drag a new `Tadpole.app` over the old one) and when the app is not running. So the bundle carries the programs (`Contents/Helpers`) and setup copies them to `~/.tadpole/bin`, the path the plist, the shim folder, doctor and the Settings screen already use [inferred: `app/Sources/Settings/LoginItem.swift` line 42, `crates/cli/src/launchd.rs`]. A copy is also a regular file (no symbolic links), so `service install` records the same path before and after an upgrade.

## 5. `tadpole setup`, the first-run screen and `tadpole uninstall`

### 5.1 What is on disk

| Place | Owner | What | Removed by |
|---|---|---|---|
| `/Applications/Tadpole.app` (or wherever the user put it) | the user | The app, with `Contents/Helpers/{tadpole,tadpoled,tadpole-git-shim}` | The user (Trash). Uninstall prints this. |
| `~/.tadpole/bin/{tadpole,tadpoled}` | setup | The command and the service | `uninstall` |
| `~/.tadpole/shimbin/{git,git-shim.conf}` | setup | The shim, with `real_git` pinned | `uninstall` (only those two files, only if `git-shim.conf` is ours) |
| `~/.tadpole/install.json` | setup | The manifest: version, each file with its sha256, shell file and exact line added, agents installed, app path, date, who ran it | `uninstall` (last) |
| `~/.tadpole/previous/` | upgrade | One previous version of the three programs, and a clone of the service state folder taken before the upgrade | `uninstall`; replaced at the next upgrade |
| `~/Library/LaunchAgents/io.github.dills122.tadpole.{service,app}.plist` | `service install`, `app install-login` | Opt-in agents | `uninstall` |
| One line in a shell file | setup, with consent | Puts `~/.tadpole/shimbin` and `~/.tadpole/bin` first on PATH | `uninstall` removes exactly that line |
| `~/Library/Application Support/Tadpole/` | **the daemon** | Registry, `installed_at`, `epochs.json`, socket, log | Left by `uninstall`; removed by `--purge` |
| `~/Library/Logs/Tadpole/service.log` | launchd | The agent's log | Left; removed by `--purge` |
| `<repository>/.git/tadpole/` | the daemon | Repository marker, journal | Left; `tadpole release --purge` per repository, done by `uninstall --purge` |

The manifest is install state owned by the command line; it is not part of the daemon's API and changes no frozen file [inferred]. State migration stays with the daemon alone (the R1 rule).

### 5.2 The setup steps

Proposed commands: `tadpole setup [--dry-run] [--yes] [--json] [--from <dir>] [--app <path>] [--repo <path>]… [--add-path-line] [--login-service] [--login-app] [--no-service] [--only <step>] [--repin] [--rollback]`. Every step has the same five parts: **check** (is it already true), **plan** (what it would do, in a sentence), **apply**, **verify** (read it back) and **undo** (recorded in the manifest). `--dry-run` runs check and plan only and prints "Nothing was changed."

| # | Step id | Does | Already true when | Consent | Undo |
|---|---|---|---|---|---|
| 1 | `preflight` | Reads only. macOS 14 or later, Apple silicon, not root (`sudo` is refused), `HOME` writable, the volume under `~/.tadpole` is APFS, a real Git exists. It looks for Git through `xcode-select -p` first, because running `/usr/bin/git` without the command line tools opens Apple's installer dialog [unverified on a Mac without the tools]. | n/a: always runs | none | none |
| 2 | `binaries` | Copies `tadpole` and `tadpoled` from the folder of the running `tadpole` (`Contents/Helpers` or `target/release`) or `--from` to `~/.tadpole/bin`: write a temporary name, check sha256, rename. Mode 0755. | Both files exist with the same sha256 as the source | Default yes | Remove the two files |
| 3 | `shim` | Installs the shim into `~/.tadpole/shimbin` using the existing `shim install` code, with `real_git` pinned. It shows the Git it found (path and version), asks for a different one if the user wants (Homebrew's, for example), and filters any other shim directory out of the lookup. **The pin is decided here, once, and kept across upgrades unless `--repin`.** | `git-shim.conf` names a real Git that exists and is not the shim, and the shim file equals the source | Default yes | Remove the two files |
| 4 | `path-line` | Shows the shell file and the one line, asks, appends it once. See 5.3. | The manifest line is present in the file | **Always asked.** With `--yes` it is still **not** done unless `--add-path-line` is also given | Remove the exact recorded line |
| 5 | `service` | Stops a plain-process service if one runs (asked), then either installs the launchd agent (`service install --daemon ~/.tadpole/bin/tadpoled`) or starts a plain process. **The agent records `~/.tadpole/bin/tadpoled`, never a path inside the bundle or `target/`.** | The agent is loaded and its recorded path equals the installed binary, or the user chose the plain process and it answers | Default yes to "start Tadpole's service now"; "and at every login" needs a yes or `--login-service` | `service uninstall` plus `service stop` |
| 6 | `app-login` | `app install-login` with the recorded app path. Takes effect at the next login; the app is not started by this step. | The agent file exists and names the recorded app | Default **no**; needs a yes or `--login-app` | `app uninstall-login` |
| 7 | `enrol` | For each repository: a read-only preview (volume APFS and free space, number of existing worktrees and the note that they stay unmanaged, submodules, LFS or filters that send it to plain Git, hooks), then `enroll`. No repository is found by scanning the home folder; the user names each one. | The repository is already enrolled | Asked per repository; `--repo` gives the answer for the paths named | `release` (deletes nothing) |
| 8 | `selftest` | Optional. In a throwaway repository under the temp folder: enrol, `git worktree add` through the shim, expect the explain line `created through the clone backend`, `release --purge`, delete. Modeled on step 8 of the cut-over [measured there]. | n/a | Default yes | Self-cleaning |
| 9 | `doctor` | Runs `tadpole doctor` and prints it. Exit 5 (lines to look at) is shown, not hidden. | n/a | none | none |
| 10 | `whatnow` | Six lines: open a new terminal; try `git worktree add`; `tadpole inventory`; `tadpole pause` is the off switch; `tadpole doctor` when in doubt; `tadpole uninstall` and the docs link. | n/a | none | none |

**Rules that apply to every step:**
- **Idempotent.** A second run on a finished install prints "already done" for every step and exits 0. A half-finished run is finished by the next run.
- **Never silent.** `--yes` accepts the questions whose default is yes; it never skips printing a step, and it never does the PATH line, the service-at-login or the app-at-login without their own flag. Without a terminal and without `--yes`, nothing that changes the system runs and the command says so.
- **Each step is reversible by the manifest**, and the manifest lists only what was actually done. A failed step is not recorded as done.
- **Refuse before writing.** Every refusal (not APFS, running as root, a `git` that is not the shim already in the shim folder, a symbolic link where a file should go) happens before the first write, with the plain-words reason and the fix, as the existing commands do.
- **No network.** Setup never downloads anything. The binaries come from the app or the build the user already has.
- **Exit codes** reuse the existing ones (0 done, 2 usage, 3 service not running, 4 refused, 5 doctor found something) [inferred: `args.rs` usage text].

A proposed transcript (the shape, not final wording):

```text
$ tadpole setup --dry-run
Tadpole 0.1.0-alpha.1 setup (dry run: nothing will be changed)
  1 preflight   ok    macOS 15.5, Apple silicon, APFS, Git 2.50.1 at /usr/bin/git
  2 binaries    would copy tadpole, tadpoled to ~/.tadpole/bin
  3 shim        would install the shim in ~/.tadpole/shimbin, pinning /usr/bin/git
  4 path-line   would add one line to ~/.zprofile (shown below); asks first
                  export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole
  5 service     would start the service now; asks about starting it at login
  6 app-login   would ask whether to open the Tadpole app at login (default: no)
  7 enrol       would ask which repositories; shows a preview for each
  8 selftest    would make a throwaway repository, create one worktree, delete it
Undo any time: tadpole uninstall. Nothing was changed.
```

### 5.3 The PATH line

**Amended 2026-12-13 ([S128](../sources.md)).** [Multi-shell setup](multi-shell-setup.md) supersedes the single-file limit and the single-question wording below. Show the target and exact line for each selected supported file, default No. A separate explicit bulk opt-in may approve the reviewed plan. Plain `--yes` cannot. Preserve exact undo per file. Safe in-home links require terminal confirmation. Managed, redirected and ambiguous files get copy-only advice.

**Original single-file design, retained for history.** It is the only edit to a file the user owns outside `~/.tadpole`, so it is the most carefully handled step.

- **One line, two folders.** `export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole`. The shim folder comes first so `git` is the shim; the bin folder makes `tadpole` itself available. For fish the same meaning in fish syntax (`fish_add_path --global --move --prepend …`, the form `doctor` already prints, one call with both folders). Other shells: setup prints the line and edits nothing.
- **Which file** *(owner decision 2 in [section 11](#11-owner-decisions))*: zsh `~/.zprofile`, bash `~/.bash_profile`, fish `~/.config/fish/config.fish`. **Amended 2026-12-09 (#516, a fix, not a new owner decision):** for bash, setup writes to the first of `~/.bash_profile`, `~/.bash_login` and `~/.profile` that exists, and creates `~/.bash_profile` only when none does, because a bash login shell reads only the first of them and a new `~/.bash_profile` would hide the user's `~/.profile`. A file setup created is recorded (`created` in the manifest), and uninstall removes it when nothing but the line was in it. Reason for `.zprofile` over `.zshenv`: macOS runs `path_helper` for login shells and it can reorder a PATH set earlier, and Terminal.app starts login shells, so a line at the end of `.zprofile` runs after it [inferred; [unverified] on the owner's current macOS]. The shell is detected from `$SHELL`, shown to the user, and can be overridden with `--shell`.
- **Preview and consent.** The file path, the exact line and "this is the only change to your shell files; `tadpole uninstall` removes exactly this line" are shown before the question. The default answer is no.
- **Exact removal.** The manifest stores the file and the full line. Uninstall removes only a line that is still identical; if the user edited it, uninstall says where it is and leaves it. A file that is a symbolic link is edited only after its target is shown and confirmed.
- **What the line cannot do:** it does not reach apps started from the Dock or by launchd, which do not read shell files. That is why [section 3.3](#33-the-agent-heavy-power-user) and the troubleshooting list say so, and why doctor reports per-launcher coverage.
- **Per-program wiring (proposal, 2026-12-09):** [launcher-setup.md](launcher-setup.md) designs how Tadpole detects each agent program and wires, tests and undoes it, reusing this one line. Measured there: Orchestrator's daemon already has the shim folder first on its PATH, although the app itself has a system-only PATH; the cause is inferred, not confirmed.

### 5.4 The first-run screen in the app

The Welcome window appears when `~/.tadpole/install.json` is missing, or when the bundle is newer than the manifest. It is a list of the same ten steps with, for each, one sentence ("Copies the Tadpole programs to `~/.tadpole/bin`"), its undo, and a switch for the optional ones. **Preview** runs `tadpole setup --dry-run --json` and shows the result. **Set up** runs `tadpole setup --json --only <step> …` one step at a time from the bundle's `Contents/Helpers/tadpole`, draws running, done, skipped and failed (with the fix text) per step, and ends on the doctor result, with the PATH line shown and a copy button if the user declined it. The app never edits a file itself and never runs anything before the button. A folder picker supplies repository paths. It closes safely at any point: the next open shows exactly which steps are done. Wording and layout are for the owner's review and belong in [app-ui.md](app-ui.md) when [#347](https://github.com/dills122/tadpole/issues/347) starts. The app is not sandboxed (no Mac App Store), so it can start its own helper program [inferred].

### 5.5 `tadpole uninstall`

Proposed: `tadpole uninstall [--dry-run] [--yes] [--purge]`, driven by `install.json`. It undoes what setup did, in reverse, and nothing else:

1. With `--purge` only: for each enrolled repository, `release --purge` while the service is still running (it refuses where it already refuses: unfinished operations, kept copies of files; those repositories are listed and skipped).
2. Remove the PATH line (exact match).
3. Remove the app login agent; quit the tray app.
4. Remove the service agent and stop the service (`service uninstall`, `service stop`).
5. Remove the shim folder's `git` and `git-shim.conf`, only when `git-shim.conf` is the file setup wrote.
6. Remove `~/.tadpole/bin/*` as recorded, then `previous/`, then the manifest; remove `~/.tadpole` if it is now empty.

**It leaves, and says so:** your repositories and every worktree (they are ordinary files; Tadpole never deletes them), the app in Applications, `~/Library/Application Support/Tadpole/` (registry), `~/Library/Logs/Tadpole/`, and the `.git/tadpole/` marker folders. **`--purge` also removes** the last three after a second confirmation that names the folders; it does not remove worktrees. A purged registry means the next install counts as a fresh install and its `installed_at` is new (worktrees made before that read as unmanaged, [alpha guide](../alpha.md) gap 9) [inferred: `install_epoch.rs`]. Uninstall can be run from inside the app bundle (`/Applications/Tadpole.app/Contents/Helpers/tadpole uninstall`) when `~/.tadpole/bin` is already gone. Running it twice is safe.

## 6. Upgrade

**Principle:** a new version replaces programs, never state. The daemon alone migrates its state, once and atomically, at its first start (the R1 migration worked this way [measured: cut-over stage B]).

**How a tester upgrades:** download the new DMG, quit Tadpole, drag the new `Tadpole.app` over the old one, open it. The app sees `Contents/Helpers` is newer than `install.json` and shows **Finish updating**. (From the terminal: run the new `tadpole setup`.) Setup detects a version difference and switches from "install" to "upgrade".

**The order** (the cut-over order, generalised; each line is a check that must pass before the next):

| # | Step | Why |
|---|---|---|
| 0 | Record BEFORE: `status --json`, `inventory --json`, `doctor`, the shim config, the sha256 of every installed file, each repository's marker bytes and the `installed_at` file | So "nothing was lost" is a comparison, not a feeling |
| 1 | Refuse if a `git worktree add` is running; refuse if `doctor` lists an unfinished creation (settle it with the **old** build first) | The cut-over's two freeze checks |
| 2 | Quit the tray app; **stop the service with the installed (old) `tadpole`**; confirm nothing listens on the socket (a connect test) | `service install` and the file replace both need the old service gone; stop BEFORE install |
| 3 | Keep a way back: copy the installed binaries and the shim into `~/.tadpole/previous/<old version>/`, clone-copy (`cp -cR`) the service state folder next to it | One previous version, a cheap state snapshot [measured: the cut-over's step 2] |
| 4 | Replace `tadpole`, `tadpoled` (temporary name, sha256, rename); re-run the shim install with the **same pinned `real_git`** and the new shim; check the pin did not change | A running Git keeps the old file open; a rename is atomic. The pin is the one value the cut-over compared |
| 5 | Start the service (the plist already names `~/.tadpole/bin/tadpoled`, so the agent needs no rewrite; `service start` loads it) and let the new daemon migrate | The only thing that touches state |
| 6 | `doctor` has no failing line; `status` and `inventory` counts equal BEFORE (cleanup counts may settle within 30 s); `installed_at` and marker bytes unchanged | The cut-over's check set |
| 7 | One real create in a throwaway repository (the `selftest` step); start the app | Proves the new shim and the clone path |

**On any failed check** setup stops, prints "STOPPED at step N" and the rollback command. **`tadpole setup --rollback`** stops the service, puts `previous/` back, restores the state snapshot **only if the new daemon had already migrated it** (an older daemon may refuse a newer registry [unverified]), starts the old service and runs doctor.

**How the app tells the user a newer version exists. There is no auto-update in the alpha.** The app makes no network call. It shows its own version in About and a **Check for updates** button that opens the Releases page in the browser; release notes say what changed. Testers who want a push can use GitHub's "Watch, Releases only". Separately, two local checks tell the user when the installed copy is behind: the app's **Finish updating** banner (bundle newer than `install.json`) and `tadpole doctor` lines for "installed programs differ from the ones in Tadpole.app" ([#259](https://github.com/dills122/tadpole/issues/259)) and "the agent's recorded binary path differs from the installed one" ([#288](https://github.com/dills122/tadpole/issues/288)). An opt-in network check is deferred (owner decision 5).

## 7. Release pipeline

### 7.1 The workflow

`.github/workflows/release.yml`, on a pushed tag `v*` (for example `v0.1.0-alpha.1`), plus a manual run that only uploads a workflow artifact. Free GitHub-hosted runners only, and no step runs the 18-minute full suite again.

| Job | Runner | What | Needs secrets |
|---|---|---|---|
| `verify` | ubuntu | The tag looks like `v<number>…`; the tagged commit is on `main`; the CI workflow's `check` is **green on that exact commit** (read through the API; the suite already ran on the merge to `main`) | no |
| `build` | `macos-latest` (the same label `ci.yml` uses; Apple silicon) | `rustup toolchain install` from `rust-toolchain.toml`; `cargo build --release` for the three crates; `swift build -c release`; set the version from the tag; `scripts/make-app-bundle.sh --helpers …`; then `scripts/verify-release.sh` and `scripts/alpha-smoke.sh` against the bundled programs | no |
| `sign` | same | **Required for a tag release.** Runs in the protected environment `release`, so it waits for the owner's approval; if the secrets are missing a tag run stops here with a clear message and publishes nothing (a manual run on a branch skips it and keeps its unsigned artifact). Creates a temporary keychain, imports the certificate, signs each nested program then the app (hardened runtime, timestamp, no `--deep`), notarizes the app, staples, builds the DMG, signs, notarizes and staples it, deletes the keychain in an always-run step | yes |
| `package` | same | `SHA256SUMS` and the release notes from a template. A manual branch run uploads the unsigned image (`Tadpole-<version>-unsigned.dmg`) as a workflow artifact only | no |
| `publish` | ubuntu | Runs **only after `sign` succeeded**. Creates a **draft pre-release** with the signed image, `SHA256SUMS` and notes (`gh release create --draft --prerelease`). `contents: write` only in this job. There is no path that publishes an unsigned image | no |

Design points: no third-party action (first-party actions pinned by SHA, as in `ci.yml`; the cache action already in use stays out of the release job); it never runs on a pull request or a fork; `timeout-minutes` set on every job, longer on `sign` because a notarization submission can wait [unverified: usually minutes, occasionally far longer]. Build time is small: about a minute of Rust per the README and about two minutes of Swift per `ci.md` [measured by those docs, not re-timed here]. Nothing here uses paid, larger or self-hosted runners. Because the repository is public, hosted macOS minutes are free [inferred; the `ci.yml` comment about billing refers to private repositories].

How to rehearse it without secrets: run it from the Actions page on a branch (manual run). It builds the unsigned image and uploads it as a workflow artifact; nothing is published.

### 7.2 What works without signing: the unsigned build and Gatekeeper

Without a certificate and notarization credentials the pipeline still does everything except the Apple steps: it builds, assembles the bundle, **ad hoc signs** it (`codesign --sign -`, as `make-app-bundle.sh` does today), makes `Tadpole-<version>-unsigned.dmg`, writes `SHA256SUMS` and runs the smoke check, as a **workflow artifact or a local build for the owner's own testing. It is never published** (owner decision 7: signed from day one). The image is not notarized. macOS blocks the first open of a file that came through a browser (it carries the quarantine flag). Steps for the owner's own Mac when opening such a build [unverified on the owner's macOS version: confirm by hand at [#351](https://github.com/dills122/tadpole/issues/351)]:

1. Drag Tadpole to Applications and open it. macOS says it cannot verify the app.
2. **macOS 14:** Control-click the app, choose **Open**, then **Open** again.
3. **macOS 15 and later:** the Control-click shortcut no longer offers Open. Click **Done**, open **System Settings → Privacy & Security**, scroll to the message about Tadpole and click **Open Anyway**, then confirm.
4. Fallback for the comfortable: `xattr -dr com.apple.quarantine /Applications/Tadpole.app`. The user runs this on the app they chose to trust; Tadpole never does it for them.

A file fetched with `curl` carries no quarantine flag and opens without this dialog [inferred]. The programs setup copies to `~/.tadpole/bin` are copied by Tadpole itself, not downloaded, so they carry no quarantine flag either [inferred].

### 7.3 What the owner does by hand for the first signed release

The full beginner checklist, with each Apple and GitHub claim marked verified (with its URL) or unverified, is **[release/owner-signing-checklist.md](../release/owner-signing-checklist.md)**. This section is the summary; the checklist wins if they differ. Everything is done by the owner in the owner's own Apple and GitHub accounts; no worker, orchestrator or prompt sees a certificate, a key or a password, and none goes into the repository.

1. **Certificate: Developer ID Application** (not Developer ID Installer, not Apple Development or Distribution). Create it in Xcode (Settings → Accounts → Manage Certificates → **+**) or on developer.apple.com; only the Account Holder can. Export it with its private key as a password-protected `.p12` (Xcode: Control-click the certificate → Export Certificate).
2. **Notarization credential: an App Store Connect API key** (a Team key): a `.p8` file (downloadable once), a Key ID and an Issuer ID. An app-specific password (account.apple.com → Sign-In and Security) is the fallback for signing by hand.
3. **GitHub:** repository Settings → Environments → New environment `release`, required reviewer = the owner, deployment limited to `v*` tags, then these environment secrets (names only; values never in the repository):

| Name | What it is for |
|---|---|
| `APPLE_DEVELOPER_ID_CERT_P12_BASE64` | the certificate and private key, base64 text; imported into a temporary keychain in the signing job |
| `APPLE_DEVELOPER_ID_CERT_PASSWORD` | the `.p12` password |
| `APPLE_TEAM_ID` | the ten-character Team ID that names the signing identity |
| `APPLE_NOTARY_KEY_P8_BASE64` | the API key file, base64 text |
| `APPLE_NOTARY_KEY_ID` | the key's Key ID |
| `APPLE_NOTARY_ISSUER_ID` | the team's Issuer ID |

4. **Test locally first** with the same scripts and a keychain profile made by `xcrun notarytool store-credentials`, before touching CI. The by-hand route needs no GitHub secrets at all: sign with the scripts' `--identity` option, notarize and staple, upload to the draft release. `docs/release.md` ([#345](https://github.com/dills122/tadpole/issues/345)) writes both routes out with exact commands. **Update 2026-12-09 (owner request, [brief](../brief.md#2026-12-09-owner-request-sign-on-your-own-mac-the-github-route-becomes-optional)): this by-hand route is now the recommended one and is one command, `scripts/release-local.sh`, which needs only the Developer ID identity in the login keychain and the `tadpole-notary` profile; see [Sign on your own Mac](../release.md#sign-on-your-own-mac). Steps 1 and 3 above (the `.p12`, the GitHub environment and the six secrets) are the optional, later route.**

The temporary keychain password is generated inside the job and is not kept; no secret is printed to a log; the keychain is deleted in an always-run step. Cost: nothing beyond the existing membership ([checklist Part 9](../release/owner-signing-checklist.md#9-what-it-costs)). The Gatekeeper prompt for a Developer ID app shows the individual's name and Team ID, which follows from option A [inferred].

**What waits for the owner, and what does not:** the workflow and scripts are built and tested **without** any secret (a manual branch run produces an unsigned artifact; the signing job is the one part that cannot be exercised until the secrets exist). The owner can do checklist Parts 0 to 5a at any time, in parallel with the build.

### 7.4 Where the owner clicks, release day

1. (Once, before the first tag) **Update 2026-12-09:** for the sign-on-your-own-Mac route, checklist Parts 1, 3 and 4 are enough (certificate, API key, keychain profile; then release day is `scripts/release-local.sh`, [release guide](../release.md#sign-on-your-own-mac)). The original list, kept for the GitHub route: checklist Parts 1 to 6: certificate, `.p12`, API key, keychain profile, local rehearsal, environment `release` and the six secrets. **The first alpha is not published before this is done.**
2. Merge the release PRs; confirm `main` is green.
3. Push the tag: `git tag v0.1.0-alpha.1 && git push origin v0.1.0-alpha.1`. A worker or orchestrator never pushes a release tag: publishing is a hard stop in the [charter](../swarm-charter.md).
4. Actions → the **Release** run → **Review deployments → Approve**.
5. When it ends: **Releases → the draft → Edit**. Read the notes, check the files and `SHA256SUMS`, keep **Set as a pre-release** ticked, click **Publish release**. This is the only click that makes it public.
6. Run the clean-account walkthrough ([#351](https://github.com/dills122/tadpole/issues/351)) on the downloaded, signed image before telling testers.

### 7.5 Versioning

*(Owner decision 8.)* The tag is the version: `v0.1.0-alpha.N`. One script sets it for the workspace, the daemon's reported version, the bundle's `CFBundleShortVersionString` and About, and a test checks the four agree ([#342](https://github.com/dills122/tadpole/issues/342)). `CFBundleVersion` stays the commit count as `make-app-bundle.sh` does today. A build off a tag reads `0.1.0-alpha.1+<short hash>`.

## 8. The install guide: `docs/install.md`

Owned by [#349](https://github.com/dills122/tadpole/issues/349). Written for someone who has never read this repository: short sentences, one command per box, and the output they should see under it. Every command is run on a clean HOME or account before it is published, and the output pasted.

**Outline**

1. **What Tadpole does, in two sentences** and the three things it will ask permission for (put programs in `~/.tadpole`, add one line to a shell file, start a background service).
2. **Before you start:** macOS 14 or later, Apple silicon, APFS, Git (command line tools), 5 minutes. A box: "Your repositories are never modified by setup."
3. **Pick a path:** download (most people), build from source, agents.
4. **Install by download:** verify, open the DMG, drag, first open (the signed, notarized app; the Gatekeeper dialog), the Welcome window, each question and what *Yes* and *No* mean.
5. **Install from source:** the commands of [section 3.1](#31-the-developer-who-builds-from-source).
6. **Check that it works:** `tadpole doctor`, `type -a git`, a first worktree, `tadpole inventory`.
7. **Enrol your repositories** (preview, what stays as plain Git: submodules, LFS, filters).
8. **Using it with agents:** launchers and PATH; reading `tadpole coverage`.
9. **Update:** replace the app, Finish updating, roll back.
10. **Pause, and uninstall:** `tadpole pause`; `tadpole uninstall`; what stays; how to purge; "drag the app to the Trash".
11. **Troubleshooting** (below).
12. **Report a problem:** what to include and what not (the [alpha guide](../alpha.md#what-to-report) list; no repository contents or private paths).

**Screenshots plan** (taken on a real Mac by the owner or a tester, paths redacted, light and dark, stored in `docs/install/`):

| Id | Shows | Used in |
|---|---|---|
| S1 | The mounted DMG window | 4 |
| S2 | The Gatekeeper dialog ("downloaded from the Internet") | 4 |
| S3 | `spctl` or Get Info showing a notarized, identified developer (optional) | 4 |
| S4 | The Welcome window with the step list and Preview | 4 |
| S5 | The PATH-line question with the file and the line shown | 4, 10 |
| S6 | The repository preview and confirm | 7 |
| S7 | The finished screen with the doctor result | 4, 6 |
| S8 | The menu bar icon and popover; the notch-hidden case | 4 |
| S9 | Terminal: `tadpole doctor` all green, and one yellow line with its fix | 6, 11 |
| S10 | About with the version and Check for updates; the Finish updating banner | 9 |

**Troubleshooting (real failures we hit; quoted text is from the CLI)**

| What you see | Why | Fix |
|---|---|---|
| `service install` or setup says "A Tadpole service is already running as an ordinary process, and a second one cannot use the same socket." | The service was started by hand (`service start`) and the launchd agent cannot share its socket [measured: seen on the real install, 2026-12-08, attempt 2] | `tadpole service stop`, then `tadpole service install`. Setup does this for you after asking. |
| The service does not start; "Cleaned up first: …" | A socket or pid file was left by a crash or a kill. `service start` removes a socket nobody listens on and a pid file with no process, never a live one [measured: `crates/cli/tests/restart.rs`] | Nothing: it is cleaned. If it refuses, the path holds something that is not a socket; look at it and move it. |
| `git` is still plain Git; doctor says "no Tadpole shim is on this terminal's PATH, so `git worktree add` runs plain Git." | The PATH line was declined, or this terminal was opened before it was added | Add the line setup printed to the file it named, or open a new terminal; check `type -a git` (the Tadpole one must be first). In fish the line is different; doctor prints it. |
| Doctor lists the shim but it is **not first** on PATH | Something else (Homebrew, a version manager) comes earlier | Put the Tadpole line after those lines in the same file, then `hash -r` or a new terminal |
| Worktrees made by an app (an IDE, an agent started from the Dock) show as `missed` in `tadpole coverage` | Apps started by the Dock or by launchd do not read shell files, so they run the real `git` | Set the launcher's own PATH to start with `~/.tadpole/shimbin`. Plain Git still made a correct worktree (the shim fails open) [measured: [alpha guide](../alpha.md) gap 8]. |
| Doctor says the shim directory "needs both `git` and `git-shim.conf`" | One of the two files was deleted | `tadpole setup` (it repairs only what is missing) |
| Doctor says the real Git is not valid, or the shim runs the next `git` | The Git that was pinned was removed or moved (a Homebrew uninstall, a Command Line Tools reinstall) | `tadpole setup --repin` |
| After moving or replacing `tadpoled`, the service does not come back at login | The launchd agent still names the old path ([#288](https://github.com/dills122/tadpole/issues/288)) | `tadpole service install` again. Setup always installs the agent with `~/.tadpole/bin/tadpoled`. |
| "`tadpole`: command not found" | `~/.tadpole/bin` is not on PATH (the PATH line was declined) | Run `~/.tadpole/bin/tadpole …`, or add the line |
| Two Tadpole icons in the menu bar | A bare tray started the old way plus the app | Quit the old one (`Quit Tadpole`), then open the app once ([alpha guide](../alpha.md#the-tray-app-as-tadpoleapp)) |
| macOS says Tadpole "is damaged" or "cannot be opened" | The quarantine flag plus no notarization, or an interrupted download | Check `shasum -a 256 -c SHA256SUMS`; for an unsigned build you made yourself follow [section 7.2](#72-what-works-without-signing-the-unsigned-build-and-gatekeeper) |
| "The socket path … is too long for a Unix socket" | A `--dir` far from `~/Library` | Use a shorter folder (about 100 bytes is the limit) |
| `tadpole status` exits 3 | The service is not running (a normal state; plain Git keeps working) | `tadpole service start` |
| `tadpole doctor` exits 5 | It found lines to look at, each with its fix | Read the `[look]` lines |
| An upgrade from a build made before the rename | Old names (`treepool`) <!-- legacy-name: names the old program on purpose --> | [Upgrading from the old names](../alpha.md#upgrading-from-the-old-names) |

## 9. Testing: how each step is rehearsed

**Rule:** no rehearsal ever touches the real account's launch agents. The two launchd labels are fixed in the code (`io.github.dills122.tadpole.service` and `.app`), and a fake `HOME` does not give launchd a different user, so a rehearsal that called the real `launchctl` under a scratch `HOME` would load, replace or remove the owner's live agents [inferred: `launchd.rs` lines 20 and 21]. Tests therefore use a fake `launchctl` (the `AgentEnv` host the existing tests already substitute), and the scripted rehearsal refuses to run when `HOME` is not under its own temp root, as the cut-over rehearsal did [measured: stage A, `REHEARSAL=1`].

| Step | Unit test with temp HOME and fake `launchctl` | Scripted rehearsal on a throwaway HOME ([#350](https://github.com/dills122/tadpole/issues/350)) | Fresh macOS user account (or a clean Mac or VM) | Cannot be rehearsed without a real login |
|---|---|---|---|---|
| preflight | refusal texts, root, non-APFS (a disk image) | yes | yes | |
| binaries, shim, pin | file contents, modes, sha256, atomic rename, refusals | yes | yes | |
| PATH line | exact line in zsh, bash, fish files; twice; undo; edited line | yes | yes (a real login shell reading it) | `path_helper` ordering in a real login shell |
| service agent | plist text, load/unload calls recorded | recorded calls only | **real `launchctl bootstrap`**, restart on failure | start at login and after a reboot |
| app login | plist text, refusals | recorded calls only | real open at login | the first login after install |
| enrol and preview | read-only preview on temp repositories with real Git | yes | yes | |
| selftest | self-cleaning, tested | yes | yes | |
| upgrade and rollback | BEFORE and AFTER equality on a temp HOME with an old and a new fake binary | yes | yes | |
| uninstall | HOME listing before setup equals after uninstall except the named state | yes | yes | |
| DMG and bundle layout | `hdiutil` on a stub bundle; `codesign --verify` ad hoc | | yes | |
| Gatekeeper first open, notarization | | | needs the real signed or unsigned image and a quarantined download | **notarization acceptance, Apple's online check, the real dialogs** |
| first-run screen | presentation-model tests with a fake runner | | a person clicks through ([#351](https://github.com/dills122/tadpole/issues/351)) | |

**Fresh account.** A second macOS user (System Settings → Users & Groups) has its own `gui/<uid>` launchd domain, so the real agents of the first account are not touched [inferred]; use it for everything in the third column. A virtual machine is an alternative (owner's choice of tool; installing one is outside the repository and outside this task). **Hosted runner.** Whether `launchctl bootstrap gui/<uid>` works on a GitHub macOS runner is unknown; a one-day spike in [#350](https://github.com/dills122/tadpole/issues/350) finds out. If it does, the release workflow can run the real-launchd steps with a throwaway label; if not, that column stays human.

## 10. Build plan

### 10.1 The issues, in the order to build

Filed on dills122/tadpole with `release` and P0 or P1. Existing issues are linked, not duplicated: [#177](https://github.com/dills122/tadpole/issues/177) (packaging and signing; this plan is its 6.1a and 6.2 body), [#230](https://github.com/dills122/tadpole/issues/230), [#259](https://github.com/dills122/tadpole/issues/259), [#288](https://github.com/dills122/tadpole/issues/288) (both covered by #340), [#194](https://github.com/dills122/tadpole/issues/194), [#297](https://github.com/dills122/tadpole/issues/297), [#324](https://github.com/dills122/tadpole/issues/324), [#214](https://github.com/dills122/tadpole/issues/214).

| Step | Issue | Title | Size | Pri | Owned paths | Depends on | Owner needed |
|---|---|---|---|---|---|---|---|
| 1 | [#342](https://github.com/dills122/tadpole/issues/342) | One version from the tag; fix the Cargo license field | S | P0 | `Cargo.toml`, `crates/*/Cargo.toml` (version, license lines), `scripts/set-version.sh` | none | no (decision 8 approved) |
| 1 | [#343](https://github.com/dills122/tadpole/issues/343) | Bundle carries CLI, daemon, shim in `Contents/Helpers`; hardened-runtime signing option; `make-dmg.sh` (absorbs the closed #344) | M | P0 | `scripts/make-app-bundle.sh`, `scripts/make-dmg.sh`, their tests | none | no |
| 1 | [#335](https://github.com/dills122/tadpole/issues/335) | Setup core: manifest, preflight, plan and dry run | M | P0 | `crates/cli/src/setup/`, `args.rs` | none | no |
| 2 | [#336](https://github.com/dills122/tadpole/issues/336) | Setup steps: binaries, shim, service, login agents | M | P0 | `crates/cli/src/setup/steps_*.rs` | #335 | no |
| 2 | [#337](https://github.com/dills122/tadpole/issues/337) | PATH line with preview, consent, exact undo | S | P0 | `crates/cli/src/setup/path_line.rs` | #335 | no (decision 2 approved) |
| 3 | [#338](https://github.com/dills122/tadpole/issues/338) | Enrol with preview, self-test, doctor, what-now | M | P1 | `crates/cli/src/setup/enrol.rs` | #335, #336 | no |
| 3 | [#339](https://github.com/dills122/tadpole/issues/339) | `tadpole uninstall` and `--purge` | M | P0 | `crates/cli/src/uninstall.rs` | #335, #336, #337 | no (decision 6 approved) |
| 3 | [#341](https://github.com/dills122/tadpole/issues/341) | Login agent and app use the recorded app path | S | P1 | `app_login.rs`, `LoginItem.swift` | #335 | no (decision 3 approved) |
| 3 | [#345](https://github.com/dills122/tadpole/issues/345) | `release.yml` with `verify-release.sh` (absorbs the closed #346) | L | P0 | `.github/workflows/release.yml`, `scripts/verify-release.sh`, `docs/release.md` | #342, #343 | CI file **allowed** (decision 7, 2026-12-08); signing job needs the owner's secrets to be exercised ([#352](https://github.com/dills122/tadpole/issues/352)) |
| 4 | [#340](https://github.com/dills122/tadpole/issues/340) | Upgrade and rollback; doctor checks for older binaries and plist path | M | P1 | `crates/cli/src/setup/upgrade.rs`, doctor lines | #336 | no |
| 4 | [#350](https://github.com/dills122/tadpole/issues/350) | Rehearsal harness; launchd-on-runner spike | M | P1 | `scripts/rehearse-install.sh`, `docs/usability/install-rehearsal.md` | #336 | no |
| 5 | [#347](https://github.com/dills122/tadpole/issues/347) | First-run setup screen | L | P1 | `app/Sources/Setup/` | #335 to #338, #341 | wording review |
| 5 | [#348](https://github.com/dills122/tadpole/issues/348) | About, Check for updates link, Finish updating banner | S | P1 | `app/Sources/Settings/` (About) | #340, #342 | credit wording ([#297](https://github.com/dills122/tadpole/issues/297)) |
| 6 | [#349](https://github.com/dills122/tadpole/issues/349) | `docs/install.md`, README quick start, screenshots | M | P1 | `docs/install.md`, `docs/install/`, README quick start | #338, #345, #347 | screenshots need a real Mac |
| 7 | [#351](https://github.com/dills122/tadpole/issues/351) | Clean-account walkthrough of the first image | S (human, about an hour) | P1 | docs/usability/install-click-check.md (planned, not written) | #345, #347 | **yes** |
| any time after #345 | [#352](https://github.com/dills122/tadpole/issues/352) | Owner steps: environment, secrets, tag, publish click | S (owner) | P0 | none | #345 (code); the checklist itself can start now | **all** ([owner checklist](../release/owner-signing-checklist.md)) |
| tracker | [#353](https://github.com/dills122/tadpole/issues/353) | Build order tracker | n/a | P0 | none | n/a | n/a |

Each item has a done check in its issue and stays inside its owned paths. No item touches a frozen contract: `install.json` is not in the daemon API, the enrol preview is read-only on the command-line side, and no schema or golden file changes [inferred; any item that finds otherwise stops and reports, per the charter].

### 10.2 Order and parallelism

Step 1 has three independent items. Step 2 can use up to three workers. #344 and #346 were folded into #343 and #345 to keep the plan small (17 open issues). Within steps 3 and 4, items on different paths run together; the shared files are `crates/cli/src/args.rs` (#335 adds the command, later items add flags through `setup/`, so they must rebase on #335) and `scripts/make-app-bundle.sh` (#343 only). Never two workers on one path ([charter](../swarm-charter.md) section 3).

### 10.3 Size and critical path

Rough sizing [inferred]: S about half an agent-day, M about a day and a half, L about three. That is 5 S (one of them human, one owner) + 8 M + 2 L (the release workflow and the first-run screen), about **20 agent-days** in total. Critical path: #335 → #336 → #338 or #339 → #347 → #349 (about 8 agent-days in sequence) with the release pipeline (#342, #343, #344, #345) running beside it. With 4 workers at once, and reviews, about **1 to 2 calendar weeks** to a first signed or unsigned alpha image. Owner time: decisions (about 30 minutes), environment and secrets (about an hour, once), the release run and publish click (about 30 minutes), and the walkthrough (about an hour) [inferred].

### 10.4 What can start now, and what waits for the owner

Order for the swarm (lanes run side by side; inside a lane, in this order):

| Lane | Order | Starts now? |
|---|---|---|
| Setup engine | [#335](https://github.com/dills122/tadpole/issues/335) → [#336](https://github.com/dills122/tadpole/issues/336) with [#337](https://github.com/dills122/tadpole/issues/337) and [#341](https://github.com/dills122/tadpole/issues/341) → [#338](https://github.com/dills122/tadpole/issues/338) and [#339](https://github.com/dills122/tadpole/issues/339) → [#340](https://github.com/dills122/tadpole/issues/340) | **Yes, all of it** |
| Signed-release path | [#342](https://github.com/dills122/tadpole/issues/342) and [#343](https://github.com/dills122/tadpole/issues/343) → [#345](https://github.com/dills122/tadpole/issues/345) (workflow, `verify-release.sh`, `docs/release.md`) | **Yes**: all written and tested without secrets (manual branch run, unsigned artifact, a fake `codesign` identity in tests); the real signing job cannot be exercised until the secrets exist |
| App | [#347](https://github.com/dills122/tadpole/issues/347) after #335 to #338 and #341; [#348](https://github.com/dills122/tadpole/issues/348) after #340 and #342 | Yes once their inputs merge; #347 and #348 each have a wording review; #348 needs the credit wording asked in [#297](https://github.com/dills122/tadpole/issues/297) |
| Quality | [#350](https://github.com/dills122/tadpole/issues/350) after #336 | Yes |
| Docs | [#349](https://github.com/dills122/tadpole/issues/349) (CLI parts after #338; screenshots after #347 and a signed build) | Partly |

**Blocked on the owner:**
- [#352](https://github.com/dills122/tadpole/issues/352): certificate, `.p12`, API key, GitHub environment and six secrets ([checklist](../release/owner-signing-checklist.md)). The owner can start Parts 0 to 5a today, in parallel with the build; Part 5b waits for #343 and #345; Part 6 can be done at any time before the first tag.
- The **first tag, the approval click and Publish**: nothing is published before #352 is done (owner decision 7).
- [#351](https://github.com/dills122/tadpole/issues/351): the clean-account walkthrough needs the signed image, so it waits for #352 and #345.
- Screenshots for [#349](https://github.com/dills122/tadpole/issues/349) need a real Mac.
- Wording reviews on the first-run screen (#347) and the About credit (#348, #297).

Nothing else waits: no question of section 11 is still open.

### 10.5 What this plan does not do

No auto-update, no Intel, no `.pkg`, cask or `install.sh`, no Mac App Store, no new daemon method or schema change, no change to the shim's behaviour, no benchmark, and no pilot (6.3). Re-share, hooks and the other known gaps are unchanged ([alpha guide](../alpha.md)).

## 11. Owner decisions

**Answered by the owner on 2026-12-08 (evening, explicit), relayed by the coordinating orchestrator** (see the [brief entry](../brief.md#2026-12-08-owner-decisions-on-the-install-and-setup-design-section-11)). Decision 7 **differs from the recommendation** made here.

| # | Question | Answer |
|---|---|---|
| 1 | Distribution | **Approved:** DMG with the programs carried in `Tadpole.app`, the first-run screen and `tadpole setup` as one engine; `.pkg`, cask and `install.sh` deferred. (Earlier the same day: one signed and notarized download only.) |
| 2 | The PATH line | **Amended 2026-12-13 ([S128](../sources.md)):** one reversible line per selected zsh, bash or fish file, preview, default No and exact removal. Supersedes the 2026-12-08 limit of one line total ([5.3](#53-the-path-line)). |
| 3 | Where the app lives | **Approved:** drag to Applications; programs copied to `~/.tadpole/bin`; the login agent follows the recorded app path ([#341](https://github.com/dills122/tadpole/issues/341)). |
| 4 | Defaults at the questions | **Approved as written:** service now yes, at login yes, app at login **no**, self-test yes; each a visible question. |
| 5 | Updates | **Approved:** manual only (About, a button to the Releases page, no network call from the app). |
| 6 | Uninstall | **Approved:** `--purge` off by default with a second confirmation; one previous version kept. |
| 7 | CI and signing | **Owner chose "SIGNED FROM DAY ONE" (differs from the recommendation, which allowed an unsigned first pre-release):** `release.yml` is **allowed** (an explicit exception to the swarm rule against CI changes), and the first alpha is **not published** until the owner has added the signing secrets and the approval gate. **No unsigned public pre-release.** Unsigned builds stay for the owner's own testing only (workflow artifacts, not a published release). |
| 8 | Versions | **Approved:** tags `v0.1.0-alpha.N`, always a pre-release, the tag as the single version ([7.5](#75-versioning)). |

## 12. Risks and what is unverified

- **Gatekeeper wording and steps on the owner's macOS version** are [unverified] until [#351](https://github.com/dills122/tadpole/issues/351).
- **Notarization of a bundle with command-line programs in `Contents/Helpers`** should pass when each is signed with the hardened runtime and a timestamp [inferred]; the first real submission is the test. Two submissions (app, then image) are recommended so the app carries its own ticket offline.
- **A signed Mach-O copied out of the bundle keeps its signature** and, copied by our own process, carries no quarantine flag [inferred]; a launchd job that runs it is the part nobody has seen on a real login.
- **`path_helper` ordering** for the PATH line [unverified].
- **A real Mac without the command line tools:** setup must not trigger Apple's installer dialog by running `/usr/bin/git` [unverified].
- **launchd on a hosted runner** [unverified], [#350](https://github.com/dills122/tadpole/issues/350).
- **A registry written by a newer daemon read by an older one** after a rollback [unverified]; the rollback restores the snapshot to avoid depending on it.
- **The owner's credential steps** are checked against Apple's and GitHub's pages in the [checklist](../release/owner-signing-checklist.md); the points it leaves [unverified] are whether an individual membership shows **Team Keys** (Apple's page and `notarytool --help` disagree on individual keys), which role the key needs, and the exact approval-button wording.
- **Everything in the "Today" table of [section 2.2](#22-what-exists-today-inferred-code-and-docs-read-the-cut-over-runs-are-measured-where-marked) was read, not re-run**; the code was not built for this document.

Related: [alpha guide](../alpha.md) · [README](../../README.md) · [app UI](app-ui.md) · [git hooks](git-hooks.md) · [swarm charter](../swarm-charter.md) · [brief](../brief.md)

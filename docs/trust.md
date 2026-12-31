# Can I trust Tadpole?

**Checked against the real release `v0.1.0-alpha.1`, 2026-12-09. Wording awaits the owner's approval ([#387](https://github.com/dills122/tadpole/issues/387)).** Tadpole is an early alpha. This page says what you can check for yourself, what we have and have not proven, and what is not built yet. Every command below was run on 2026-12-09 on one Apple silicon Mac (macOS 26.6.2) against the files of the published [release](https://github.com/dills122/tadpole/releases/tag/v0.1.0-alpha.1), downloaded into an empty folder and not opened or run before the checks; the output shown is what it printed (folder names shortened). Each claim carries a label: **[measured]** means a command printed it, **[unverified]** means it was not run or not seen on a real Mac, **[inferred]** means read from code or documents. Where something is not built yet, the line names the open issue. The statements in sections 2 to 4 about what the code reads, writes, runs and deletes were read from `main` on 2026-12-09 (77 commits after the release commit), not re-read at the release commit [inferred]; the checks in section 1 and the `tadpole trust` output are of the released files. The reasoning, sources and open questions are in the [design](design/trust-and-provenance.md).

Tadpole sits in front of `git` and can delete a worktree folder, so it should earn your trust with checks you can run, not with a promise.

## 1. Is this the real Tadpole?

Each release file can be checked in independent ways. Each says something different, and none says "this software is harmless" on its own.

| Check | What it tells you | What it does not tell you | Status for 0.1.0-alpha.1 |
|---|---|---|---|
| **Apple Developer ID signature and notarization** | The app was signed by one Apple Developer account and has not been changed since; Apple's automated scan found no known malicious content. "Notarization of macOS software is not App Review", says Apple ([source](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution.md)). | That a person reviewed the code. The signer is the individual who holds the membership (the project's owner); the name is in the output below. | **Passes** [measured]. |
| **Checksums** (`SHA256SUMS`, [#345](https://github.com/dills122/tadpole/issues/345)) | The file you have is the file that was published. | Where it came from. | **Passes** [measured]. The sums come from the same release, so they catch a damaged or swapped download but not a swapped release. |
| **Software bill of materials** (CycloneDX, [#390](https://github.com/dills122/tadpole/issues/390)) | A list of every Rust library inside the programs, with versions and checksums. | Whether those libraries are free of bugs. The app itself has no third-party packages, so it adds none. | **Published, matches `Cargo.lock`** [measured]. |
| **GitHub build attestation** ([#391](https://github.com/dills122/tadpole/issues/391)) | This exact file was built by this repository's release workflow, from the commit named in the release notes. | That the source at that commit is harmless. | **Not available for this release**: `gh attestation verify` finds none [measured]. It waits for the owner's yes in [#387](https://github.com/dills122/tadpole/issues/387); [#391](https://github.com/dills122/tadpole/issues/391) is open. |

### How to check a download

The release has three files: `Tadpole-0.1.0-alpha.1.dmg`, `SHA256SUMS` and `tadpole-0.1.0-alpha.1.sbom.cdx.json`. Put them in an empty folder, `cd` there, and run these. Nothing here opens or runs the download.

**1. Checksums** [measured]

```text
$ shasum -a 256 -c SHA256SUMS
Tadpole-0.1.0-alpha.1.dmg: OK
tadpole-0.1.0-alpha.1.sbom.cdx.json: OK
$ shasum -a 256 Tadpole-0.1.0-alpha.1.dmg
052303db47a2101564915ae46f6f462f4db806f9a122f198da623e2a22df3bd5  Tadpole-0.1.0-alpha.1.dmg
```

The same value is in the release notes and in the API's file digest (`sha256:052303db…`) [measured with `gh release view`].

**2. Notarization ticket** [measured]

```text
$ xcrun stapler validate Tadpole-0.1.0-alpha.1.dmg
Processing: Tadpole-0.1.0-alpha.1.dmg
The validate action worked!
```

**3. Signature of the image** [measured]

```text
$ codesign -dv --verbose=4 Tadpole-0.1.0-alpha.1.dmg
Identifier=image
Format=disk image
CodeDirectory v=20200 size=293 flags=0x0(none) hashes=1+6 location=embedded
Hash type=sha256 size=32
CDHash=84148f958f478f34cab54b02d2129c197cc1bd20
Authority=Developer ID Application: Dylan Steele (3DDR84M4JS)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Timestamp=Dec 9, 2026 at 11:30:00 AM
Notarization Ticket=stapled
TeamIdentifier=3DDR84M4JS
$ codesign --verify --strict --verbose=2 Tadpole-0.1.0-alpha.1.dmg
Tadpole-0.1.0-alpha.1.dmg: valid on disk
Tadpole-0.1.0-alpha.1.dmg: satisfies its Designated Requirement
$ spctl -a -vv -t open --context context:primary-signature Tadpole-0.1.0-alpha.1.dmg
Tadpole-0.1.0-alpha.1.dmg: accepted
source=Notarized Developer ID
origin=Developer ID Application: Dylan Steele (3DDR84M4JS)
```

(Some lines of `codesign -dv` are left out. The signer's name and Team ID are public in every signed Mac app.)

**4. The app inside, once the image is mounted or the app is in `/Applications`** [measured]. I mounted the downloaded image read-only at a private folder (not opened by Finder) and ran these on the app inside; the installed `/Applications/Tadpole.app` of the same release printed the same results and is byte-for-byte identical (`diff -r`), with the same `CDHash=64988e0f5842effffa03ae1b65ad3dad4a133334`.

```text
$ codesign --verify --deep --strict --verbose=2 /Applications/Tadpole.app
--prepared:/Applications/Tadpole.app/Contents/Helpers/tadpole
--validated:/Applications/Tadpole.app/Contents/Helpers/tadpole
--prepared:/Applications/Tadpole.app/Contents/Helpers/tadpole-git-shim
--validated:/Applications/Tadpole.app/Contents/Helpers/tadpole-git-shim
--prepared:/Applications/Tadpole.app/Contents/Helpers/tadpoled
--validated:/Applications/Tadpole.app/Contents/Helpers/tadpoled
/Applications/Tadpole.app: valid on disk
/Applications/Tadpole.app: satisfies its Designated Requirement
$ spctl --assess --type execute --verbose=4 /Applications/Tadpole.app
/Applications/Tadpole.app: accepted
source=Notarized Developer ID
$ xcrun stapler validate /Applications/Tadpole.app
The validate action worked!
$ codesign -dv --verbose=4 /Applications/Tadpole.app      # key lines
Identifier=io.github.dills122.tadpole
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20500 size=15622 flags=0x10000(runtime) hashes=481+3 location=embedded
Authority=Developer ID Application: Dylan Steele (3DDR84M4JS)
Notarization Ticket=stapled
TeamIdentifier=3DDR84M4JS
```

`flags=0x10000(runtime)` means the hardened runtime is on.

**5. The bill of materials** [measured]

```sh
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["bomFormat"], d["specVersion"], len(d["components"]), "components"); [print(c["name"], c["version"]) for c in d["components"]]' tadpole-0.1.0-alpha.1.sbom.cdx.json
```

It printed `CycloneDX 1.5 33 components`: the three programs (`tadpole-cli`, `tadpole-daemon`, `tadpole-git-shim`, each `0.1.0-alpha.1`) and 30 Rust libraries, each with a `pkg:cargo/` identifier and a SHA-256. I compared the 30 against `Cargo.lock` at the release commit `15aecbf858e26b1136e43914929d89939177951f` (`git show <commit>:Cargo.lock`): all 30 are there with the same versions. `Cargo.lock` lists more packages than the SBOM (for example `jsonschema` and `tempfile`); that these are only used by tests or tools and not shipped is **[inferred]**, not checked here. The SBOM is generated from the lock by [`scripts/make-sbom.sh`](../scripts/make-sbom.sh), so it is only as good as that script; it does not cover system libraries.

**6. All of the above in one command, from a checkout of this repository** [measured]. [`scripts/verify-release.sh`](../scripts/verify-release.sh) runs the checksum, mount, layout, version, signature, Developer ID, notarization and stapling checks. It mounts the image read-only at a private folder and runs `tadpole --version` from it only after every earlier check has passed. I ran it with `--no-smoke`, which skips the longer test run the release workflow already did:

```text
$ scripts/verify-release.sh Tadpole-0.1.0-alpha.1.dmg --no-smoke
==> Checking Tadpole-0.1.0-alpha.1.dmg
PASS  checksum: sha256 matches (052303db47a2101564915ae46f6f462f4db806f9a122f198da623e2a22df3bd5)
PASS  mount: the image mounts read-only
PASS  layout: app, Applications link, Read Me.txt, three programs in Contents/Helpers
PASS  version: the file name and the bundle both say 0.1.0-alpha.1
PASS  signature: codesign --verify --strict passes for 4 program files and the app
PASS  Developer ID: signed by a Developer ID Application, hardened runtime on
PASS  Developer ID: spctl accepts the app
PASS  Developer ID: spctl accepts the image
PASS  Developer ID: the app has a stapled notarization ticket
PASS  Developer ID: the image has a stapled notarization ticket
PASS  version: tadpole --version says 0.1.0-alpha.1 too
SKIP  smoke: alpha-smoke.sh skipped (--no-smoke)
==> all checks passed
```

**7. The build attestation** is the one check that does not work yet [measured]:

```text
$ gh attestation verify Tadpole-0.1.0-alpha.1.dmg --repo dills122/tadpole
Error: HTTP 404: Not Found (https://api.github.com/repos/dills122/tadpole/attestations/sha256:052303db…)
```

The release notes name the tag, the commit (`15aecbf858e26b1136e43914929d89939177951f`) and the [build run](https://github.com/dills122/tadpole/actions/runs/48339212793) so you can look at them yourself. The release workflow's own `verify-release.sh` pass is reported in the notes, not something this page can show you.

**What was not checked [unverified]:** the first launch of a browser-downloaded copy on a clean account, with quarantine and the Gatekeeper prompt (the clean-account walkthrough, [#351](https://github.com/dills122/tadpole/issues/351), is open); Intel Macs (the release is Apple silicon only); and `spctl` and `codesign` on any macOS version other than the one used here.

The build is **not reproducible bit for bit** (a signed disk image differs on every build by design, and we have not tested the unsigned programs). If you do not want to trust a download, you can [build it yourself from source](../README.md#quick-start).

## 2. What is inside it?

- **The programs are small.** The command line tool, the Git shim and the background service use a handful of well-known Rust libraries (`libc`, `serde_json`, `sha1`, `sha2`, and `rusqlite` with its bundled SQLite in the service). The menu bar app uses **one third-party package: [Sparkle](https://sparkle-project.org/) 2.10.1**, the update client (pinned to that exact version, listed in the bill of materials), and otherwise only Apple's own frameworks. [Measured from `Cargo.lock`, `cargo tree`, `app/Package.swift` and `app/Package.resolved`; the Rust list is in the [design, section 4](design/trust-and-provenance.md#4-supply-chain-b), which predates Sparkle and is kept as written. Before 2026-12-09 this line said the app had no third-party package.]
- **Some of those libraries run build steps** when you compile Tadpole from source (for example SQLite is compiled from C). We do not claim there is no build-time code.
- **Pinned and checked.** The Rust compiler version is pinned, `Cargo.lock` is committed, and the workflow actions are pinned to exact commits [measured]. A license, ban and source policy is in [`deny.toml`](../deny.toml); `scripts/check-deps.sh` printed `bans ok, licenses ok, sources ok` and `PASS dependency policy` on 2026-12-09 [measured]. It is a local check: no workflow runs it [measured: no match in `.github/workflows`], and its advisory check (needs the network once) was not run [unverified] ([#389](https://github.com/dills122/tadpole/issues/389), closed). A [Dependabot](../.github/dependabot.yml) file exists and GitHub's Dependabot security updates are on [measured with `gh api`, 2026-12-09].
- It is open source under the [Apache License 2.0](../LICENSE); the Cargo workspace manifest says `license = "Apache-2.0"` too (the old `UNLICENSED` value, [#342](https://github.com/dills122/tadpole/issues/342), is fixed) [measured: `Cargo.toml`].

## 3. What does it do on my Mac?

**The first alpha (v0.1.0-alpha.1) had no update client, telemetry or crash reporting.** The [alpha.3 app](https://github.com/dills122/tadpole/blob/v0.1.0-alpha.3/app/Sources/Settings/SettingsInfoSections.swift) includes an optional update check. It stays off until you ask for it. The no-network rule was confirmed by the project owner on 2026-12-09 ([tenet 10](standards/core-tenets.md#10-no-telemetry-and-no-network-calls-without-consent)), who the same day consented to that one opt-in client ([brief](brief.md#2026-12-09-design-decisions)). The programs (`tadpole`, `tadpoled`, the Git shim) hold no network client at all: we checked the code and the dependency list for any network library or call and found none [measured by search, 2026-12-09]. You can check it yourself:

```sh
cargo tree --offline -e normal -p tadpole-daemon          # no networking library in the list
grep -rnE 'TcpStream|UdpSocket|URLSession|NWConnection' crates app/Sources
lsof -nP -i -a -c tadpoled                                # internet sockets of the service: expect none
```

A one-command version, `scripts/audit-no-network.sh`, runs eight checks (network libraries, TCP and UDP use, Apple's network APIs, Git commands that contact a remote, Swift package dependencies, and three about the update client below) and prints PASS or FAIL for each ([#388](https://github.com/dills122/tadpole/issues/388)). An earlier run on `main` (77 commits after the release commit), before the update client existed, printed `PASS` for the first five rules and `audit-no-network: all rules passed` [measured, 2026-12-09]; on the branch that adds the client all eight rules printed `PASS`, rule 8 on a real ad hoc build [measured, 2026-12-09]. The audit scans source and the built `Info.plist`, not the shipped binary's behaviour, and does not scan the parked `vfs/` experiment or the test harnesses (it says so); `tadpole trust`'s network line says the programs open no network connection and that macOS's own `spctl` check may ask Apple about the app, which describes the programs’ own connections. The `spctl` check that `tadpole trust` runs may ask Apple about notarization ([command help](../crates/cli/src/help.rs)). Your own `git fetch` or `git push` still use the network, because they are plain Git; Tadpole adds nothing to them.

**The update check (the one exception).** The app contains an update client, Sparkle, **held shut by its configuration**: it does nothing until you press **Check now** in the **Updates** section of Settings, or turn on **Check for updates once a day** there (off by default). It then asks one address, `https://tadpole.shrimpworks.dev/appcast.xml` (a file on the project's own site, not GitHub), for the list of versions. It never downloads or installs anything until you choose **Install Update**, and it is set up so it cannot be switched to installing by itself (`SUEnableAutomaticChecks`, `SUAutomaticallyUpdate`, `SUAllowsAutomaticUpdates`, `SUEnableSystemProfiling` and `SUSendProfileInfo` are all off in the shipped `Info.plist`; `scripts/audit-no-network.sh --app Tadpole.app` and `scripts/verify-release.sh` fail a release where they are not). If you choose **Install Update**, the update itself downloads from **github.com**, where the release is published (GitHub then hands the file over from its own storage), so GitHub sees your internet address and the same `User-Agent` too. If you quit Tadpole while its "Install and Relaunch" window is waiting instead, the downloaded update is cancelled first; it is never installed on a quit you did not choose. Every update is checked against a signing key whose public half is inside the app, and against Apple's own signature and notarization; the list of versions itself must carry a signature made with the same key (`SURequireSignedFeed`), so an edited site cannot show a made-up update link. **What the request contains** (read from Sparkle's source, not captured): it shows your internet address to that site, and the `User-Agent` is `Tadpole/<version> Sparkle/2.10.1` [verified: source]; the ordinary headers Apple's networking adds to any web request (probably including your language setting) were not captured [unverified]. No system profile is sent (`SUSendProfileInfo` is off; that is the key Sparkle reads for it) and nothing about your repositories. The [alpha.3 Appcast run](https://github.com/dills122/tadpole/actions/runs/49037798531) committed the signed feed to the site branch [measured, 2026-12-12]. Installing an update through the app on a real Mac was outside that check.

**The helper programs are updated by the app, after an update you installed** (owner decisions of 2026-12-17, [#909](https://github.com/dills122/tadpole/issues/909)). When the app starts, it first checks its own bundle: the app and each helper must be signed with a Developer ID of the same team as the running app, and must pass a strict signature check [read in code: `app/Sources/Settings/BundleVerifier.swift`]. No helper runs before that check passes, not even the read-only look. Only then does its helper look whether the programs in `~/.tadpole` are older than the app's, and the check is repeated before every run that changes something. Then it runs its own `Contents/Helpers/tadpole setup --upgrade-only --keep-app` (an argument list, no shell, a fixed environment, an empty temporary folder), and afterwards checks that the installed programs and `install.json` are exactly the helpers it checked [read in code: `app/Sources/Settings/UpdateFinishController.swift`]. `--upgrade-only` changes only the programs in `~/.tadpole` and keeps the previous ones; it never touches a shell file, a login item or a repository ([design](design/finish-updating.md#13-the-command-line-contract-for-the-automatic-finish-2026-12-17)). It stops and asks you when a decision is needed (an older app, a bundle that does not check out, programs changed by something else, a missing Git, a version you went back from). A developer build signed ad hoc never does this by itself; it shows the line to paste into Terminal (`tadpole setup --keep-app`), which also stays behind **Finish Updating…** in Settings for this release. [unverified on a real Mac until the owner's alpha.4 to alpha.5-rc1 update.]

**What it writes.**

- `~/Library/Application Support/Tadpole/`: the service's socket, a small database it can rebuild, a log and a pid file.
- `~/Library/Logs/Tadpole/service.log`: the service's output, when it runs through its login agent.
- `<your repository>/.git/tadpole/`: a marker, a journal of what it did, short event files, kept copies of your files when it had to set them aside (`conflicts/`, `swap/`; never deleted automatically), and, only if you turn on dependency sharing, some saved dependency folders. Only in repositories you enroll. Each worktree Tadpole makes also gets a small marker file in Git's own folder for that worktree (`.git/worktrees/<name>/`).
- `~/.tadpole/` holds the programs, the Git shim and `install.json` after setup. A source build can put `Tadpole.app` there. A downloaded app stays in Applications.
- When setup upgrades the programs, it keeps one previous version and a copy of the service’s records in `~/.tadpole/previous/<version>/`. A [rollback](install.md#8-update) normally keeps the current records. If it restores the older records, it first saves the current ones under `state-at-rollback/` in that version’s folder, adding a number if needed. Uninstall removes the `previous/` folder even without `--purge` ([upgrade](../crates/cli/src/setup/upgrade/prep.rs), [restoring records](../crates/cli/src/setup/upgrade/restore_state.rs), [uninstall](../crates/cli/src/uninstall/plan.rs)).
- `~/Library/LaunchAgents/`: **only if you ask** (setup's login questions or `--login-service` / `--login-app`, or `tadpole service install`, `tadpole app install-login`), one file each, removable with `tadpole uninstall` or the matching `uninstall` command.
- The app's own settings (first-launch flag, sort order, the update-check switch) in `~/Library/Preferences/io.github.dills122.tadpole.plist`, and, once you have checked for updates, the update client's cache under `~/Library/Caches` and `~/Library/HTTPStorages` for that name [unverified: not looked at]. `tadpole uninstall`, even with `--purge`, does not remove the app's own files; delete them with the app if you want them gone.
- A new worktree folder: files cloned from a sibling worktree, each checked against the Git object it must equal.
- **Your shell file: one line, only if you say yes.** `tadpole setup` asks before it adds one line that puts the shim and the programs first on your `PATH` (or you pass `--add-path-line`; a plain `--yes` never adds it). The line ends `# added by Tadpole` and goes in `~/.zprofile` for zsh or `~/.config/fish/config.fish` for fish. For bash, setup uses the first file it finds among `~/.bash_profile`, `~/.bash_login` and `~/.profile`, in that order. It creates `~/.bash_profile` only if none exists. `tadpole setup --dry-run` prints the exact line and file first. `tadpole uninstall` removes exactly that line, and only while it is still the line setup added. If you skip it, setup shows the line and says to run `tadpole setup --add-path-line` to add it later. If setup has to create the file or a folder on the way to it (for example `~/.config` or `~/.config/fish` on a fresh account), it makes them private to you: folders are `0700` and a new file is `0600`, while an existing file keeps its own permissions and metadata. If another tool needs to read `~/.config`, run `chmod 755 ~/.config`. [read in code: `crates/cli/src/setup/shell_inventory/write/file.rs`]
- It **never edits your Git configuration.**

**What it runs.** The real `git`, `xcode-select -p` (to find the real Git), `ps`, `pgrep`, `kill` and `id` (to manage its own service), `launchctl` (only for the two opt-in login agents), your repository's own `post-checkout` hook when the repository has one (you chose that hook; Tadpole adds no code to it), and, only if you switch on dependency sharing, `npm ls --offline` with scripts disabled. Also, only in the commands that need them: `sw_vers` and `df` (setup's checks of the macOS version and free space); `osascript` (setup and uninstall ask the app to quit before they replace or remove its programs); `codesign`, `spctl` and `xcrun stapler` (`tadpole trust`, read only); and, for `tadpole launchers list` and `verify`, `plutil` (to read an app's bundle name), `ps eww -p <pid>`, which reads another running program's **whole environment** (API tokens often live there; Tadpole keeps only its `PATH`, in memory, and drops the rest), and **your login shell**, started as `$SHELL -l -c` and `$SHELL -l -i -c`, which runs your shell's startup files (`~/.zprofile`, `~/.zshrc` and the like) so Tadpole can see the `PATH` they set ([`launchers/host.rs`](../crates/cli/src/launchers/host.rs); added 2026-12-09 from the [#520](https://github.com/dills122/tadpole/issues/520) review).

**What it deletes.**

- A worktree folder, **after a preview and your confirmation.** Normal removal and cleanup run `git worktree remove` **without** `--force`. `tadpole remove <path>` shows a dry run and asks you to type the folder name. It refuses the main checkout, locked or busy worktrees, unmerged branches, unknown state, and anything it cannot check ([how it decides](../crates/daemon/src/remove.rs)). Your branches are left alone by removal. Files that Git ignores in that folder go with it; the preview lists them.
- **Force removal is different: it runs `git worktree remove --force`.** It is in the app's Remove screen only (not on the command line), for one worktree at a time, after the app lists what will be lost and you type the worktree's full path. It deletes what normal removal refuses to: uncommitted changes, untracked and ignored files, nested repositories in that folder, an unfinished merge or rebase, and the worktree of a branch that is not merged or not confirmed merged. The branch itself stays; a detached commit is shown so you can keep it with `git branch`. What it deletes cannot be undone. It never overrides these: the main checkout, a locked worktree, a worktree in use (a process in it, or a change inside the settle period), a missing or unreadable folder, and any check that could not run ([how it decides](../crates/daemon/src/force.rs)). **One more refusal, known and parked for alpha.2 ([#621](https://github.com/dills122/tadpole/issues/621)):** a worktree whose files were edited within the inactivity period (14 days by default) is refused too, with "unavailable", because Tadpole keeps no record of your last work there and will not guess. Nothing is deleted. Wait until it has been quiet for that period, use normal Remove if the worktree is clean, or remove it with Git yourself.
- If a `git fetch` moves the starting commit while Tadpole is creating a worktree, Tadpole can [undo its own registration](../crates/core/src/clone/backend/create/undo.rs). It checks that the new folder contains only Git’s `.git` file, removes that file and tries to remove the empty folder. If another file appears, it keeps that file, tries to put `.git` back and stops. Once the folder is gone, `git worktree remove` clears the registration without `--force`. Tadpole checks that the new branch still points to the commit Git registered before deleting the branch. After a successful rollback, plain Git handles the original request.
- Tadpole also cleans up its own staging folders after a failed creation, event files and login-agent files. If you ask for `tadpole release --purge`, it removes the repository’s `.git/tadpole` folder unless it holds copies of your files or unfinished operations.
- We found **no code path that removes an existing worktree without a confirmation from you**; the rollback above only undoes a worktree Tadpole registered a moment earlier. That is read from the code, not proven by a test ([design 5.2](design/trust-and-provenance.md#52-what-tadpole-reads-writes-runs-and-deletes)).

**Git settings from launchers.** A launcher such as Codex Desktop can supply credentials and HTTP settings for specific URLs. The [shim allowlist](architecture/02-shim.md#indexed-settings-and-codex-desktop) preserves approved indexed settings for Git. Other injected settings go to plain Git. For an enabled repository the shim can record a handoff reason. When an indexed key is rejected, the local spool can include the requested worktree path and the first rejected key name. The shim omits config values and replaces key subsections such as URLs with `<scope>`. Doctor can show these details for missed coverage. Older records may give only the repository and reason.

**If it breaks, Git still works.** The shim runs the next real `git` unchanged when it cannot do its job (the "fail open" rule, tenet 2). One cost: about 3 ms on every `git` call, and it adds its recursion guard to the environment of every process Git starts: `TADPOLE_GIT_SHIM_ACTIVE`, and for one release also its name before the rename, `TREEPOOL_GIT_SHIM_ACTIVE` (finding P1 of the [passthrough check](usability/passthrough-1.md)). Everything else a hook, alias, editor or helper sees is what plain Git gives it. Until 2026-12-10 that was not quite true on a Mac with Xcode selected: the shim skipped Apple's `/usr/bin/git` launcher for every command, so hooks and aliases lost the `SDKROOT`, `CPATH`, `LIBRARY_PATH` and `MANPATH` the launcher adds ([#630](https://github.com/dills122/tadpole/issues/630), fixed; a pass-through now runs the pinned Git as configured). One known limit remains: when Tadpole creates a worktree itself (the clone path), the hooks its own Git calls fire and the `post-checkout` hook it runs do not get those four variables.

**How to undo it.** Today: `tadpole pause`, `tadpole release`, `tadpole service uninstall`, `tadpole app uninstall-login`, then delete the shim folder and the app; your worktrees stay as ordinary files ([guide](alpha.md#turn-it-all-off)). **`tadpole uninstall` undoes what `tadpole setup` did, and only that** ([#339](https://github.com/dills122/tadpole/issues/339), closed). It works from the record `~/.tadpole/install.json` and removes the PATH line (only if it is still exactly the line setup added), the login agents, the service, and the programs and shim setup placed (only while they are still the files setup placed). **It does not remove the Tadpole app, your repositories or your worktrees.** Without `--purge` it also leaves the registry and log folders and each repository's `.git/tadpole` marker, and says so; `--purge` additionally releases and purges the repositories setup enrolled (only those: a repository you enrolled with `tadpole enroll` is not in the record and keeps its `.git/tadpole` folder, so run `tadpole release --purge` there first, [#553](https://github.com/dills122/tadpole/issues/553)) and, after a second question that names them, deletes the registry and log folders. `--dry-run` prints what it would remove and changes nothing. If you did not use `tadpole setup`, or you want to go step by step, the manual list above still applies. I read its `--help` from the installed alpha and from the source on `main` [measured: same text]; I did not run it, because that would undo the installed copy [unverified in this check].

**A report you can paste into an issue:** `tadpole trust` prints the version, the build commit (when the build records one), each program's checksum and whether it matches the install record, the shim's `git-shim.conf` checksum and whether that matches the record too (a changed pin needs a look), where the shim is and which Git it is pinned to (its version is read only when the config matches the record and the install folder is private), the app's signature checks (each skipped with a reason when a tool or the app is missing), whether the service is running, what Tadpole manages, and the last few actions from its journals. It only reads, never starts the service, and shows no repository names or paths unless you add `--paths`. `tadpole --json trust` prints the same facts in a fixed layout ([#392](https://github.com/dills122/tadpole/issues/392)). Run on the installed alpha (same `CDHash` as the downloaded image) on 2026-12-09 it printed, in part [measured]:

```text
$ /Applications/Tadpole.app/Contents/Helpers/tadpole trust
Tadpole 0.1.0-alpha.1 (build commit 15aecbf858e26b1136e43914929d89939177951f)
programs
  tadpole   /Applications/Tadpole.app/Contents/Helpers/tadpole  sha256 b0ccce6e22fd3b0ca73bbff01d2628f18d8dc2253fe5d3c110648413e31018e3
  tadpoled  /Applications/Tadpole.app/Contents/Helpers/tadpoled  sha256 be631bbc8d09d5e92cab40f2df183f5b3b73942994c97effd35d8408c4cd67a8
  git shim  ~/.tadpole/shimbin/git  sha256 db3f072a…  (matches the install record: yes)
  the shim is pinned to the real Git at /usr/bin/git (git version 2.50.1 (Apple Git-155))
app
  /Applications/Tadpole.app
    ok   codesign: the signature is valid
    ok   spctl: macOS accepts the app
    ok   stapler: The validate action worked!
…
network
  none by design: this program makes no network calls. Check: scripts/audit-no-network.sh
Nothing here needs a look.
```

The build commit it reports is the one in the release notes. The report was not tried on a second Mac or a clean account [unverified].

## 4. Why believe it is safe, and what is not proven

What exists today, each linked to the evidence:

- **It is tested against plain Git.** A [pass-through check](usability/passthrough-1.md) ran 3,926 command pairs, plain Git against the Tadpole shim, in five repository states: 3,851 identical, and every one of the other 75 is listed and explained; no blocking difference [measured, 2026-12-08].
- **It was used for real work.** In a [dogfood trial](usability/dogfood-trial-1.md) the maintainers' own tooling created a worktree through the shim and every Git command in the normal flow matched plain Git [measured, one worktree on one machine].
- **A creation interrupted at any step is recovered or rolled back**, by design and by tests that kill it at each step ([clone engine and journal](architecture/04-clone-engine-and-journal.md)). **A creation did fail once in about 12 during the trial and left a half-built worktree ([#262](https://github.com/dills122/tadpole/issues/262)).** The cause was a race with `git fetch` moving the start point; the issue is closed as fixed (the registration is now taken back and the request goes to plain Git, with tests) [read from the issue's closing notes; not re-measured in this check].
- **Removal is guarded** by the engine rules above and Git's own refusals.
- The project's [measurements and gates](gates/README.md), including the ones that missed, and its [CI](../.github/workflows/ci.yml) are public.

The [safety evidence page](safety-evidence.md) ties each safety claim to the exact test or measurement, and lists what is not proven ([#393](https://github.com/dills122/tadpole/issues/393)).

**What we have not proven:**

- There is **no third-party security audit**. Nobody outside the project has reviewed the code.
- It is an **alpha**, for macOS on Apple silicon with APFS only.
- Only Apple Git 2.50.1 was compared. Interactive Git sessions (editors, `rebase -i`, `add -p`), real network remotes and your keychain were not part of the comparison. Repositories with submodules, LFS, filters or some hooks are handed to plain Git, so Tadpole neither helps nor changes anything there.
- Between our last check and the deletion, a process could start using a worktree; Git's refusal covers files it can see, not everything.
- "Space freed" numbers are estimates; Time Machine snapshots can change what you really get back, and that case has not been tested.
- The build is not reproducible.

## 5. How it is built

- **Open source**, Apache-2.0, public CI, copyright held by "Tadpole contributors".
- **Most of the code, tests and documents were written by AI coding agents**, working in parallel under a written [charter](swarm-charter.md) and the project owner's direction. What gates a change: one item per pull request, tests first and never weakened, green checks on the exact commit, an independent reviewing agent's approval on that exact commit, 16 written [tenets](standards/core-tenets.md) and a [review checklist](standards/review-checklist.md), and the owner decides every rule about what Tadpole may delete. This is **not** a substitute for an independent human audit, which has not happened.
- **No secrets in the repository**, by rule. GitHub secret scanning is on; push protection is not [measured with `gh api`, 2026-12-09] ([#387](https://github.com/dills122/tadpole/issues/387) is still open for the owner's other decisions).
- Release signing keys live only in a GitHub environment named `release` that has required reviewers and a branch policy [measured: environment settings via `gh api`, 2026-12-09; the secrets themselves are not readable and were not checked].
- `main` is protected on GitHub [measured: `gh api` branch `protected: true`]; what the rules require was not read.
- The AI-assisted paragraph above is the wording proposed in the design; the owner's approval is still open ([#387](https://github.com/dills122/tadpole/issues/387), item 6). "A human reads the gate reports" in the design is the owner's to confirm and is left out here.
- Maintainers are named "Tadpole contributors" in [`NOTICE`](../NOTICE), as the owner decided on 2026-12-08 [measured].
- Credit: the Shrimpworks credit is pending the owner's links ([#297](https://github.com/dills122/tadpole/issues/297), open); this page names and links nothing until then.

## 6. Report a problem

Please report a security problem through GitHub's private advisory form (**Security** tab, **Report a vulnerability**, or directly at https://github.com/dills122/tadpole/security/advisories/new) as [SECURITY.md](../SECURITY.md) says. GitHub reports private vulnerability reporting as enabled for this repository [measured with `gh api`, 2026-12-09; I did not open the form]. This is the only reporting route; a GitHub account is needed, and please do not post details publicly ([#397](https://github.com/dills122/tadpole/issues/397) is closed). Everything else goes in a normal issue.

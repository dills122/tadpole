# Can I trust Tadpole?

**DRAFT, 2026-12-09.** Tadpole is an early alpha. This page says what you can check for yourself, what we have and have not proven, and what is not built yet. Where something is **planned**, it says so and links the issue; nothing on this page is claimed that was not checked. The first signed release does not exist yet, so the download checks below describe what you will be able to do, and will be re-run on the real file before the first public alpha ([#394](https://github.com/dills122/tadpole/issues/394)). The reasoning, sources and open questions are in the [design](design/trust-and-provenance.md).

Tadpole sits in front of `git` and can delete a worktree folder, so it should earn your trust with checks you can run, not with a promise.

## 1. Is this the real Tadpole?

When the first alpha is published, every release file will come with four independent checks. Each says something different, and none says "this software is harmless" on its own.

| Check | What it tells you | What it does not tell you |
|---|---|---|
| **Apple Developer ID signature and notarization** | The app was signed by one Apple Developer account and has not been changed since; Apple's automated scan found no known malicious content. "Notarization of macOS software is not App Review", says Apple ([source](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution.md)). | That a person reviewed the code. The signer will be the individual who holds the membership (the project's owner). |
| **GitHub build attestation** (planned, [#391](https://github.com/dills122/tadpole/issues/391)) | This exact file was built by this repository's release workflow, from the commit named in the release notes. | That the source at that commit is harmless. |
| **Checksums** (`SHA256SUMS`, planned, [#345](https://github.com/dills122/tadpole/issues/345)) | The file you have is the file that was published. | Where it came from (the attestation covers that). |
| **Software bill of materials** (planned, [#390](https://github.com/dills122/tadpole/issues/390)) | A list of every library inside it, with versions. | Whether those libraries are free of bugs. |

**How to check a download** (planned; these commands exist on macOS and in the GitHub CLI, but have not been run against a real Tadpole release yet):

```sh
shasum -a 256 -c SHA256SUMS
gh attestation verify Tadpole-<version>.dmg --repo dills122/tadpole
xcrun stapler validate Tadpole-<version>.dmg
codesign --verify --deep --strict --verbose=2 /Applications/Tadpole.app
spctl --assess --type execute --verbose=4 /Applications/Tadpole.app
```

The release notes will name the commit and the build run so you can look at them. The build is **not reproducible bit for bit** (a signed disk image differs on every build by design, and we have not tested the unsigned programs). If you do not want to trust a download, you can [build it yourself from source](../README.md#quick-start).

## 2. What is inside it?

- **The programs are small.** The command line tool, the Git shim and the background service use a handful of well-known Rust libraries (`libc`, `serde_json`, `sha1`, `sha2`, and `rusqlite` with its bundled SQLite in the service). The menu bar app uses **no third-party packages**, only Apple's own frameworks. [Measured 2026-12-09 from `Cargo.lock`, `cargo tree` and `app/Package.swift`; the full list is in the [design, section 4](design/trust-and-provenance.md#4-supply-chain-b).]
- **Some of those libraries run build steps** when you compile Tadpole from source (for example SQLite is compiled from C). We do not claim there is no build-time code.
- **Pinned and checked.** The Rust compiler version is pinned, `Cargo.lock` is committed, and the workflow actions are pinned to exact commits [measured]. A license and advisory policy is planned ([#389](https://github.com/dills122/tadpole/issues/389)).
- It is open source under the [Apache License 2.0](../LICENSE). One known inconsistency: the Cargo workspace still says `UNLICENSED` in its manifest ([#342](https://github.com/dills122/tadpole/issues/342)); the license file is the Apache one.

## 3. What does it do on my Mac?

**It makes no network calls and sends no data anywhere.** There is no telemetry, no update check, no crash reporting. That is a rule the project owner confirmed on 2026-12-09 ([tenet 10](standards/core-tenets.md#10-no-telemetry-and-no-network-calls-without-consent)). We checked the code and the dependency list for any network library or network call and found none in the programs we ship [measured by search, 2026-12-09]. You can check it yourself:

```sh
cargo tree --offline -e normal -p tadpole-daemon          # no networking library in the list
grep -rnE 'TcpStream|UdpSocket|URLSession|NWConnection' crates app/Sources
lsof -nP -i -a -c tadpoled                                # internet sockets of the service: expect none
```

A one-command version, `scripts/audit-no-network.sh`, runs five checks (network libraries, TCP and UDP use, Apple's network APIs, Git commands that contact a remote, Swift package dependencies) and prints PASS or FAIL for each ([#388](https://github.com/dills122/tadpole/issues/388)). Your own `git fetch` or `git push` still use the network, because they are plain Git; Tadpole adds nothing to them.

**What it writes.**

- `~/Library/Application Support/Tadpole/`: the service's socket, a small database it can rebuild, a log and a pid file.
- `<your repository>/.git/tadpole/`: a marker, a journal of what it did, short event files, and, only if you turn on dependency sharing, some saved dependency folders. Only in repositories you enroll.
- `~/.tadpole/`: the app, its programs and the Git shim, once you install them.
- `~/Library/LaunchAgents/`: **only if you ask** (`tadpole service install`, `tadpole app install-login`), one file each, removable with the matching `uninstall` command.
- A new worktree folder: files cloned from a sibling worktree, each checked against the Git object it must equal.
- It **never edits your shell profile, your PATH or your Git configuration.** It prints one `export PATH=` line for you to run.

**What it runs.** The real `git`, `xcode-select -p` (to find the real Git), `ps`, `pgrep`, `kill` and `id` (to manage its own service), `launchctl` (only for the two opt-in login agents), your repository's own `post-checkout` hook when the repository has one (you chose that hook; Tadpole adds no code to it), and, only if you switch on dependency sharing, `npm ls --offline` with scripts disabled.

**What it deletes.**

- A worktree folder, **only through `git worktree remove` without `--force`, after a preview and your confirmation.** `tadpole remove <path>` shows a dry run and asks you to type the folder name. It refuses the main checkout, locked or busy worktrees, unmerged branches, unknown state, and anything it cannot check ([how it decides](../crates/daemon/src/remove.rs)). Your branches are left alone by removal. Files that Git ignores in that folder go with it; the preview lists them.
- A separate "force" path exists for one worktree at a time, after you type the full path, and never for the hard blocks above.
- Its own leftovers: staging folders of a failed creation (journaled, so a crash is recovered), and, in one case, the new worktree and branch it just made. If Git's start point moves while Tadpole is creating a worktree (a `git fetch` is enough), Tadpole takes back what it registered: it runs `git worktree remove --force` on the new folder, but only if the folder holds nothing but Git's own `.git` file, then deletes the branch Git created for it, but only if that branch still points at the start commit. Plain Git then handles the request. No work is lost, but the new, empty branch name can disappear. Also its event files, its login-agent files, and, if you ask with `tadpole release --purge`, the repository's `.git/tadpole` folder (refused while it holds copies of your files).
- We found **no code path that removes an existing worktree without a confirmation from you**; the rollback above only undoes a worktree Tadpole registered a moment earlier. That is read from the code, not proven by a test ([design 5.2](design/trust-and-provenance.md#52-what-tadpole-reads-writes-runs-and-deletes)).

**If it breaks, Git still works.** The shim runs the next real `git` unchanged when it cannot do its job (the "fail open" rule, tenet 2). One cost: about 3 ms on every `git` call, and it adds one environment variable (the shim's recursion guard; its name is in finding P1 of the [passthrough check](usability/passthrough-1.md)) to every process Git starts.

**How to undo it.** Today: `tadpole pause`, `tadpole release`, `tadpole service uninstall`, `tadpole app uninstall-login`, then delete the shim folder and the app; your worktrees stay as ordinary files ([guide](alpha.md#turn-it-all-off)). **A single `tadpole uninstall` is planned and is not built yet** ([#339](https://github.com/dills122/tadpole/issues/339)).

**A report you can paste into an issue:** `tadpole trust` prints the version, the build commit (when the build records one), each program's checksum and whether it matches the install record, where the shim is and which Git it is pinned to, the app's signature checks (each skipped with a reason when a tool or the app is missing), whether the service is running, what Tadpole manages, and the last few actions from its journals. It only reads, never starts the service, and shows no repository names or paths unless you add `--paths`. `tadpole --json trust` prints the same facts in a fixed layout ([#392](https://github.com/dills122/tadpole/issues/392)). Not yet checked on a real signed build.

## 4. Why believe it is safe, and what is not proven

What exists today, each linked to the evidence:

- **It is tested against plain Git.** A [pass-through check](usability/passthrough-1.md) ran 3,926 command pairs, plain Git against the Tadpole shim, in five repository states: 3,851 identical, and every one of the other 75 is listed and explained; no blocking difference [measured, 2026-12-08].
- **It was used for real work.** In a [dogfood trial](usability/dogfood-trial-1.md) the maintainers' own tooling created a worktree through the shim and every Git command in the normal flow matched plain Git [measured, one worktree on one machine].
- **A creation interrupted at any step is recovered or rolled back**, by design and by tests that kill it at each step ([clone engine and journal](architecture/04-clone-engine-and-journal.md)). **A creation did fail once in about 12 during the trial and left a half-built worktree; it is open as [#262](https://github.com/dills122/tadpole/issues/262).**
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
- **No secrets in the repository**, by rule; GitHub secret scanning is not yet switched on to check it ([#387](https://github.com/dills122/tadpole/issues/387)).
- Release signing keys live only in a protected GitHub environment that the owner must approve before a signing job can use them.
- Credit: the Shrimpworks credit is pending the owner's links.

## 6. Report a problem

Please report a security problem through GitHub's private advisory form (**Security** tab, **Report a vulnerability**) as [SECURITY.md](../SECURITY.md) says. **That route is not switched on yet** ([#387](https://github.com/dills122/tadpole/issues/387), [#397](https://github.com/dills122/tadpole/issues/397)); until it is, please do not post details publicly; open an issue that says only that you have a security report, and a maintainer will try to arrange a private channel (best effort, as in SECURITY.md). Everything else goes in a normal issue.

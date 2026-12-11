# Install rehearsal 1: setup, upgrade, rollback and uninstall on a throwaway home

2026-12-09 · issue [#350](https://github.com/dills122/tadpole/issues/350) · script: [`scripts/rehearse-install.sh`](../../scripts/rehearse-install.sh), test: [`scripts/test-rehearse-install.sh`](../../scripts/test-rehearse-install.sh) · design: [install and setup, section 9](../design/install-and-setup.md#9-testing-how-each-step-is-rehearsed) · built from `origin/main` at `69ddce08`

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** run on this host (macOS 26.6.2, Apple silicon, Apple Git 2.50.1), output pasted below; **[inferred]** reasoned from code; **[unverified]** not run.

For the later Sparkle feed, Finish updating, failure-injection and rollback harness,
see the [update rehearsal](../testing/update-rehearsal.md). The measurements below
remain the original install/uninstall record.

## What it does

One command makes a throwaway home folder under `/tmp`, runs the real `tadpole`, `tadpoled` and shim in it with a clean environment (`env -i`, system folders only on `PATH`), and prints a table of PASS, FAIL and SKIP steps. The real `~/.tadpole`, `~/Library`, shell files, Git config and launch agents are never read or written. The script refuses to run as root, off macOS, when its scratch folder is inside a Git work tree, or when the home it was about to use is not inside its own scratch folder.

```sh
scripts/rehearse-install.sh --bin-dir target/release                      # setup .. uninstall
scripts/rehearse-install.sh --bin-dir target/release --app PATH/Tadpole.app --dmg PATH/Tadpole-<version>-unsigned.dmg
```

| Step group | Checked |
|---|---|
| `setup --dry-run` | prints the plan; the home is still empty |
| `setup --yes` | `install.json`; `tadpole` and `tadpoled` copied with the same checksums; the shim installed in `shimbin` and pinning `/usr/bin/git`; the service answers; no launch agent and no shell file written |
| `setup` again | every step says already done; checksums unchanged |
| `--add-path-line --shell zsh` | one line in `~/.zprofile`, and not two after a second run |
| `--repo <path>` | the repository gets its `.git/tadpole` marker and is listed by `tadpole inventory` |
| upgrade | different programs (one byte added, signed ad hoc again) replace the old ones; one previous version kept; the upgrade check says what was there is still there; the service runs again; the repository stays enrolled |
| rollback | `setup --rollback` puts the earlier programs back; the service runs again |
| `uninstall` | `--dry-run` changes nothing; `--yes` removes the programs, the shim, `install.json` and the PATH line and stops the service; the repository and its files are untouched; the registry stays; a second run is safe |
| `--app` | the same setup, service and uninstall from the programs in `Tadpole.app/Contents/Helpers` (the shim there is `tadpole-git-shim` and lands as `git` in `shimbin`) |
| `--dmg` | `scripts/verify-release.sh` (without its smoke test) on the finished image |

## Result [measured]

Run on 2026-12-09 with release builds of `origin/main` and a bundle and unsigned image made by `scripts/make-app-bundle.sh --helpers` and `scripts/make-dmg.sh`:

```
==> No step failed.   (31 PASS, 1 SKIP, 0 FAIL)
SKIP  login agents (launchd)  (not rehearsed here: ...)
```

A run with programs that do nothing exits 1 and prints FAIL rows (the test checks this), and the scratch folder and the throwaway service are removed on every exit path.

## What is deliberately not rehearsed

**Login agents (launchd).** The programs call `/bin/launchctl` by absolute path, so a fake `launchctl` earlier on `PATH` is not used, and a scratch `HOME` does not give launchd another user: `--login-service` or `--login-app` in a rehearsal would load, replace or remove the owner's real agents [inferred: `crates/cli/src/launchd.rs`, `RealHost`]. So the script never passes those flags (the test greps the script for them), the service runs as a plain background process of the throwaway home, and the table says SKIP with the reason. Login agents are covered by the unit tests with a fake host and, for the real thing, by hand on a fresh macOS account (design section 9). Whether to give the programs a test-only way to substitute `launchctl` is a decision, filed as [#429](https://github.com/dills122/tadpole/issues/429).

Also not covered: a real fresh account, the app's first-run window, Gatekeeper and quarantine, a signed and notarized image, `--purge`, and an upgrade between two real releases (the second set of programs is the same build with one byte added) [unverified].

## Spike: can `launchctl bootstrap gui/<uid>` work on a hosted macOS runner?

**Not run. Needs the owner's OK to push a one-job throwaway workflow.** A hosted runner is the only way to find out, which means a workflow file on a pushed branch, and the rules forbid adding a CI job or changing a workflow without the owner's word (the one approved workflow change was `release.yml`, by owner decision; see [the Swift and macOS guide](../standards/swift-macos-guide.md)). The orchestrator will ask. Until then the answer to the design's question is **unknown** [unverified]. What the spike would do (about one minute, one job, never merged): print the runner image name and version, then try `launchctl bootstrap gui/$(id -u)` and `launchctl bootstrap user/$(id -u)` with a throwaway label and a plist that runs `/usr/bin/true`, and `bootout` afterwards. A hosted runner has no login session, so the `gui/` domain may not exist there [inferred, not checked].

## What a test seam for `launchctl` would need (recommendation, post-alpha; the owner decides)

No behaviour changes now ([#429](https://github.com/dills122/tadpole/issues/429), [#307](https://github.com/dills122/tadpole/issues/307)). If the owner wants login agents rehearsed, the seam would have to meet these conditions [inferred from `crates/cli/src/launchd.rs`]:

- **Only in test builds.** The override exists behind a compile-time switch (a Cargo feature or `cfg(test)`) that a release build does not contain. **Never an environment variable** a user, a script or an attacker could set in a release build: such a variable would let anyone redirect `launchctl` (the call that loads and unloads programs at login) to a program of their choosing, or point the labels at the real agents.
- **What it replaces:** the `Host` seam already exists (`RealHost` runs `/bin/launchctl`; tests give a fake). The missing part is a way for a built `tadpole` binary, run by a script, to use a fake host and a throwaway label prefix while still writing its plists under the scratch home. So the test build would take both from a file or an argument that only that build reads.
- **The labels:** the two labels are constants. A test build would need them as a prefix it can change, so a throwaway label can never equal the real `io.github.dills122.tadpole.service` or `.app`, and the real label would still be refused in a test build when the home is not a scratch one.
- **A guard against the real account:** the test build must refuse the override unless the home is under the system temporary folder, as the rehearsal script does for itself.
- **Not enough on its own:** a scratch `HOME` does not give launchd another user. Only a fake host, or a second macOS account, keeps the real agents safe.

Until then the rehearsal skips login agents, and the real calls are checked by hand on a fresh account.

## Findings

- The CLI's `launchctl` seam (above): [#429](https://github.com/dills122/tadpole/issues/429).
- `scripts/alpha-smoke.sh` takes the first `git` on `PATH` for the real Git. On a Mac that already has Tadpole set up, that is the live shim, and four steps fail [measured on 2026-12-09, see [release guide](../release.md#6-what-is-and-is-not-verified)]. The rehearsal avoids this by using only system folders on `PATH`; `scripts/verify-release.sh` leaves `~/.tadpole` entries out of `PATH` for the smoke test.
- Nothing else failed. No product code was changed.

# Rehearsing an update without using the installed app

The alpha.3 update rehearsal exercises real CLI setup, the daemon, shim and
rollback in disposable directories. It is an **on-demand test**, with no PR CI
job and no automatic schedule. If it is scheduled later, run it at most nightly,
following [the CI tiers and real-volume rule](../ci.md). The
[tier table](../../scripts/ci-tiers.txt) selects Cargo targets, so it needs no
entry for this standalone script.

```sh
scripts/rehearse-update.sh --json /tmp/update-summary.json
python3 -B scripts/test-rehearse-update.py
```

Needs macOS on Apple silicon/APFS, Bash 3.2+, Python 3.9+, clang, codesign,
OpenSSL with Ed25519 support, and cached Rust dependencies. The default builds
release helpers twice **offline**, from a disposable `git archive HEAD`, using
[set-version.sh](../../scripts/set-version.sh). The workspace is not versioned
or edited. Only checksum-verified public crate archives and the required sparse
index entries are copied into a scratch Cargo HOME; account credentials/config
are excluded. Cargo has offline mode, network denial and `RUSTUP_AUTO_INSTALL=0`;
a missing cache/toolchain refuses the run instead of installing anything. OLD is `0.0.1-rehearsal`, build 1001; NEW is `0.0.2-rehearsal`, build
1002. The differing versions are real compile-time helper versions, not bytes
appended to an executable.

Reuse two trusted builds, or select a pinned source commit:

```sh
scripts/rehearse-update.sh --old-bin-dir /tmp/old --new-bin-dir /tmp/new \
  --json /tmp/update-summary.json --keep
scripts/rehearse-update.sh --source-ref <commit> --scenario slow-stop \
  --json /tmp/slow-stop.json
```

Each binary directory must contain `tadpole`, `tadpoled` and `git`. Both CLIs
must report different versions. When reusing binaries, the caller is responsible
for their source provenance: the summary's `source_ref` identifies the requested
source ref, not an attestation about externally supplied binaries. `--scenario`
is repeatable and rejects unknown names before building. `--keep` keeps scratch
files for inspection, but still stops the scratch processes. Without it, the
marked root is removed even on failure. Put `--json` in a temporary directory to
preserve the summary after cleanup; paths outside temporary directories are
refused. Exit 0 means no FAIL, 1 means at least one FAIL, 2 means an argument or
prerequisite or safety refusal. JSON records the selected scenario subset and
final exit code; source-ref and prerequisite failures also write JSON.
INT, TERM and HUP stop/reap the driver before cleanup. The launcher uses
`python -I -B`: caller `PYTHONOPTIMIZE`/Python configuration cannot disable the
checks. A direct optimized (`-O`/`-OO`) driver invocation refuses before executing
programs, with exit 2 and prerequisite JSON. **A SKIP is incomplete coverage, never a release pass.**

## The route and its seams

The shell entry point [rehearse-update.sh](../../scripts/rehearse-update.sh)
reuses [lib-safe-tmp.sh](../../scripts/lib-safe-tmp.sh) and
[lib-sparkle.sh](../../scripts/lib-sparkle.sh). The
[Python driver](../../scripts/lib-update-rehearsal.py) uses the existing
[app assembler](../../scripts/make-app-bundle.sh) and
[fake framework library](../../scripts/lib-fake-sparkle.sh). The bundle's main
executable and framework are packaging fixtures, not the real Swift UI. Each
bundle and its real helpers are ad-hoc signed; the bundle's versions differ.

Every scenario gets a new HOME, socket, prefix, registry, Git repository,
linked worktree and environment. Its PATH contains only the fixture tools and
system directories. The pre-HOME temp guard and cleanup use system Git, and the
build PATH is limited to the selected Rust toolchain and system tools. Product
commands run inside a write sandbox allowing only the marked root and `/dev/null`;
`xcrun_nocache=1` disables the Apple Git launcher's account temp-cache writes.
The harness never launches a real app, uses `/Applications`, or registers a job
with real launchd.

The [safety library](../../scripts/lib-update-safety.py) takes read-only owner
canaries before the run, after each scenario and at exit: real service state/PID
(the only real launchctl call, fixed `print`), socket inode, binary checksums,
shim/install record/agent, `/Applications/Tadpole.app` metadata and recursive
metadata listing, the owner's `.zprofile` digest, and the account Sparkle-cache
listing. Any change to those hard surfaces aborts the entire run;
it does not attribute the cause. Login-keychain metadata is recorded as
**informational** because the equal-duration quiet control below changed it with
no harness running. The live daemon-state directory's metadata listing is also
observed informationally: the real daemon may legitimately write it. No state
file contents are read by this observation. Every command sandbox denies Unix
socket connections under that owner-state directory and reads of its file data,
in addition to denying all outside-root writes. A missing `REHEARSE_ROOT`
refuses execution instead of falling through to an unsandboxed process.
Every product/build/tool command sandbox denies reads and
writes of the account `Library/Keychains`, execution of `/usr/bin/security` and
keychain-service Mach lookup. Fake-path negative tests prove those kernel rules
without opening a real keychain or executing the real security tool. This is
enforced prevention, not a measured zero count of attempted/denied accesses;
no denial-log trace is collected. JSON records nonsecret before/after values
(PID/state, inode, checksums, metadata and a hash of the cache listing). Self-tests
mutate fake owner surfaces to prove detection. No account-cache contents or
keychain items are read; the existing account cache is never cleaned.

The CLI uses absolute `/bin/launchctl` and `/usr/bin/osascript` paths. Before
signing, the driver replaces those literal strings **in the scratch CLI copy**
with same-length relative names, preserving Mach-O offsets. It refuses a CLI
without the launchctl or real-label literal. The real service label is replaced
with a same-length scratch label. A preflight rejects every copied helper that
still contains the real absolute commands, label or account install paths. Setup runs with cwd equal to the guarded scratch
HOME; those relative programs are copies of
[lib-fake-update-host.py](../../scripts/lib-fake-update-host.py). A scratch
`pgrep` simulates app presence for the busy-quit case. The fake host checks cwd
and its HOME marker before acting, validates its scratch label and verifies a
recorded PID's executable is beneath this HOME before signalling (read-only
`proc_pidpath`; setuid `ps` cannot run inside the sandbox). It records calls and only starts/stops the
real scratch daemon; it never delegates to the real launchctl or osascript.
The patch changes no production source or production executable.

Setup installs OLD, opts into the fake login service and a scratch PATH line,
enrolls the fixture and creates a linked worktree with the supported separate
`-q -b` flags. Both managed RPC coverage and a durable `tadpole-managed` marker
are required before any scenario runs; their preservation is checked afterwards. Stale-socket checks require the
initial residue, independently injected bootstrap residue and final NEW socket
to have three distinct identities; daemon cleanup alone cannot satisfy the CLI
cleanup assertion.
NEW is archived as a ZIP (the
DMG-like archive supported by Sparkle); no image is mounted for this route.
A random, throwaway Ed25519 seed is generated in memory. Its public half is
written into both scratch bundles. The private seed is passed only on stdin to
Sparkle's tools with **every call explicitly using `--ed-key-file -`**. Neither
`generate_keys` nor the real keychain/release key is used. A command-runner
preflight rejects signing calls without that explicit stdin key argument,
keychain commands and key generation; a self-test exercises those refusals.

The tools default to the pinned SwiftPM artifact's `bin` directory, or
`--sparkle-bin DIR`. Missing tools produce explicit SKIP rows; the script never
fetches or installs them. Tools are copied and ad-hoc signed in scratch. A
[Foundation cache seam](../../scripts/lib-update-cache.m) redirects
`NSCachesDirectory` there: this OS ignores HOME for that API. Each tool also runs
inside a sandbox that permits writes only under the marked scratch root and
refuses network access, reads of the account HOME and keychain-service access.
The shared command policy denies `com.apple.SecurityServer`, the
`com.apple.securityd` prefix and the `com.apple.security.` prefix, matching this
host's securityd/secd plist registrations. Harmless `bootstrap_look_up` probes
must succeed outside the policy and fail inside it for each rule group; they do
not access a keychain item. A Foundation probe and a denied-write probe must also
pass before a feed command can run, and Sparkle must actually create its scratch cache. This prevents an OS or
upstream cache fallback from writing into the account's cache. With the tools
present it:

1. Generates and verifies the signed appcast with `generate_appcast` and
   `sign_update`, and verifies the enclosure signature.
2. Serves the feed and enclosure from a bound `127.0.0.1` ephemeral port,
   downloads them, and checks URL, byte length, signature and build number.
3. Requires Sparkle to reject a corrupted enclosure. Generates OLD and NEW
   entries together and checks Sparkle orders builds 1002, 1001. Generates a
   valid signed OLD offer and checks the local feed guard rejects it when the
   installed build is 1002. This tests tool ordering and the local guard; it
   does not claim SPUUpdater's user-driver downgrade handling was driven.
4. Extracts the verified downloaded archive and checks its bundle signature
   and helper bytes. The simulated bundle swap uses this extracted bundle.

The driver models Sparkle's bundle swap into scratch `Applications/Tadpole.app`
and invokes NEW `Contents/Helpers/tadpole setup` as **Finish updating** does.
Assertions check every helper's installed SHA-256 against the bundle and
`install.json`, the shim's real-Git pin, the agent's installed-daemon path, the
running daemon's RPC version, the manifest version/app path, complete OLD bytes
and state under `previous/`, and real `setup --rollback` returning to OLD.
Repository/worktree IDs, branches, paths, HEADs, enrollment marker bytes and
worktree contents must survive. Volatile UI fields and `recovery.lock` (a
coordination file, not an enrollment marker) are excluded from identity
comparisons. Plain Git is the oracle for status, HEAD and worktree listing
before and after updates, failures and reruns.

## Failure scenarios and expected outcomes

Each scenario has its own fresh install; a failure never prevents subsequent
scenarios, except an owner-canary change aborts immediately. A fault point not reached is FAIL, not PASS or SKIP. The
[test-only fault dylib](../../scripts/lib-update-fault.c) is loaded only into the
ad-hoc-signed scratch CLI. Its target must lie below that scenario's HOME.
It matches exact final paths (or a checksum temp prefix followed only by a PID),
records the actual matched path and clears DYLD injection before any child exec.
The scenarios assert that path and the exact failed setup step ID.

| Scenario | Expected result |
| --- | --- |
| `update-and-rollback` | NEW helpers, shim, agent, daemon and manifest agree; OLD rollback restores bytes/version and preserves Git/registry state. |
| `slow-stop` | Fake bootout returns while OLD still listens, then stops OLD after an injected delay; setup waits and completes with NEW. No elapsed-time assertion. Regression for #627/#646. |
| `stale-socket` | The CLI cleans an initial dead socket. Fake bootstrap creates additional dead residue after CLI cleanup and leaves it in place; the daemon replaces that inode and NEW answers RPC. |
| `keeps-answering` | Fake bootout leaves OLD answering; setup refuses, leaves installed bytes unchanged and plain Git works. |
| `quit-refused` | Fake app-presence/quit returns WorkGuard busy; setup refuses before replacement. Real Swift WorkGuard is not executed. |
| `concurrent-setup` | First setup is held inside fake bootout with its lock held; second setup is refused; first completes after release. |
| `helper-checksum` | The installed-bin temp copy (never the previous/ backup) is changed at close; the `binaries` step reports checksum mismatch, leaves installed helpers intact, and a clean rerun succeeds. |
| `disk-full-seam` | Rename of the new CLI returns ENOSPC; the `binaries` step fails; plain Git works and a clean rerun succeeds. This is syscall injection, not a full volume. |
| `kill-{upgrade-prep,binaries-cli,binaries-daemon,shim,pin}-{before,after}` | SIGKILL before/after each selected atomic placement; plain Git works, rerun installs NEW and preserves a complete OLD rollback. |
| `kill-record-1` through `kill-record-8` | Cases 1–7 kill each observed commit on the unchanged-PATH update. Case 8 removes the fixture-owned PATH line and opts into repair, producing an eighth real commit; rerun restores that line and recovers version/app-path state. |
| `kill-{bootout,bootstrap}-{before,after}` | SIGKILL setup from inside fake launchctl; clean rerun recovers and preserves OLD rollback. |
| `downgrade-feed` | Sparkle orders NEW above OLD and the local guard rejects the valid signed OLD offer. SKIP without the tools. |

Read-only/unchosen steps have no mid-step mutation to kill: preflight, the
existing manifest/PATH checks, enrolment and self-test not selected by Finish
updating, and app-login not opted into. This is reported as SKIP instead of
claiming kill coverage. The actual disk-full-volume scenario is also SKIP:
this harness does not fill or mount any volume. Its bounded ENOSPC seam covers
error propagation and rerun; volume exhaustion remains unverified.

## What is still GUI-only or needs a production seam

**SPUUpdater and a headless user driver are not instantiated.** Feed generation,
signature verification, enclosure transport and build ordering use Sparkle's
own tools; the actual installer, application quit acknowledgement and relaunch
are not run. The #647 GUI relaunch case remains SKIP. A release gate still needs
a disposable-account GUI run showing the real app can quit, relaunch NEW, and
finish setup, including the real busy WorkGuard refusal. The scratch GUI
runbook for the quit and relaunch part is [gui-update-run.md](gui-update-run.md).

**Real launchd remains SKIP** (#307/#429). The labels/domain are hard-coded:
a scratch HOME is still the same login launchd domain. A real rehearsal needs
injectable labels, domain and launchctl executable (or a disposable login
account), plus observable shutdown acknowledgement. The fake exercises setup's
agent writing, path pinning, stop barrier and daemon restart; it cannot prove
real launchd's scheduling/restart behavior. No app/crate/schema/frozen file is
changed to add those seams here.

## Recorded comparison

[measured on macOS/APFS, 2026-12-10 Toronto] Two scratch debug builds from pinned
`origin/main` **`d535ed938583be71b65dfb4ee17593b78774ed22`** reproduced #627:
`slow-stop` exited 1, `upgrade-prep` failed with “Something still answers on the
service's socket after stopping it.” The fake recorded `bootout`; no installed
programs had been replaced. This is a product regression result, distinct from
harness-development assertion/checkpoint corrections.

[measured, same host] Two scratch builds from #646's verified head
**`03e0bf3c443c9e212269c8361c8287c30555232a`** passed `slow-stop`: after the same
fake bootout delay, setup waited, installed NEW, restarted its daemon and passed
byte/manifest/registry checks. #646 was open when this comparison was run; the
harness does not edit or carry its source fix. The final PR records the complete
matrix, tool verification and exact local-check counts.

[measured, same host; **superseded for managed-worktree coverage**] The first
acceptance matrix against that #646 head, using its two release helper builds,
completed with **33 PASS, 0 FAIL, 4 SKIP**, exit 0. Review later found that its
combined `-qb` flag delegated creation to plain Git. That count therefore did
not establish preservation of a managed worktree. The corrected fixture now
refuses unmanaged fallback, uses separate flags and checks the durable marker.
The transport check passed with network and account-HOME reads denied.
Its original keychain Mach names were later found incorrect; that run did not
establish service denial. Explicit throwaway-key arguments still protected the
signing calls. The full local `scripts/check.sh fast`
passed: formatting, Clippy with warnings denied, 1,887 Rust tests across 39
targets (8 ignored), and 1,024 Swift tests (1 skipped, 0 failures). The harness's
15 cheap self-tests, Bash parsing, ShellCheck and documentation link checks
passed. No crate or app source was changed, so there is no touched-crate
before/after test count. The earlier HOME-only Sparkle development runs did not
confine Foundation's cache; that gap was found and corrected before the final
acceptance matrix. The account cache was not inspected or cleaned.

[measured, same host; corrected managed fixture, **superseded for checksum/stale-socket coverage**] Against the newer
#646 head **`2f51f6bbb0a8e7d6726fa1f82bd47e5ec68bc858`**, the default offline
release build and confined transport check passed. The complete matrix with
required managed coverage and durable-marker preservation then completed with
**33 PASS, 0 FAIL, 4 SKIP**, exit 0. The corrected managed-fixture `slow-stop`
baseline on `d535ed93` still failed at the same #627 socket barrier. The 15
self-tests include actual `/bin/bash` empty-argument dispatch and a hostile
caller-PATH Git probe; both failed before their launcher fixes and pass now.
Independent review then found the checksum seam hit a previous/ backup before
Binaries, and fake launchd removed dead sockets before the daemon could handle
them. Those two PASS rows did not establish the claimed product coverage. The
new seams assert the failed `binaries` step and the daemon's inode replacement.


[measured, 2026-12-11 Toronto] Merged main
**`b81258f83bc82f794f2f0bc74829a244b8f032ef`** built both release versions with
the scratch-only offline Cargo cache and passed `slow-stop`; all eight owner
canary surfaces remained unchanged (5 comparisons). The corrected original-main
baseline again failed at #627, with unchanged canaries. The first full corrected
main matrix passed Sparkle, update/rollback, slow-stop and both stale-socket
boundaries, then **aborted** because the login-keychain metadata canary changed.
The cause was not attributed; the other seven surfaces remained stable. That
aborted run is not a complete acceptance matrix. Correct keychain-service Mach
lookup negative probes had passed before signing. All 29 harness self-tests,
ShellCheck, Bash syntax, standalone Cargo fmt and documentation-link checks pass.


[measured, 2026-12-11 Toronto; controlled keychain experiment] Three consecutive
`stale-socket` runs all exited 0, taking 69.3767, 69.1010 and 69.0345 seconds
(total 207.5132). Before and after each run the login-keychain metadata was
identical: mtime `1796965837463203000` ns, inode `311998455`, size `374748` bytes.
A subsequent **207.5139-second quiet control**, with no harness/task commands
running, changed it to mtime `1796966736685329000` ns, inode `312003649`, size
`372492` bytes. This demonstrates an outside writer; the earlier change was not
reproduced by the scenario and cannot be attributed from mtime. Per the owner
coordination, metadata is informational, with kernel-enforced access denials
and unchanged hard canaries required for the final matrix.


[measured, final guarded matrix, same merged main] The complete run finished
**34 PASS, 1 FAIL, 4 SKIP**, exit 1. All **63 hard-canary comparisons** were
unchanged, including the real app's metadata. The only FAIL was `kill-record-8`:
no eighth rename occurred. A fresh scratch trace observed exactly seven
`install.json` renames on the unchanged-PATH update route; all seven were
already covered by passing SIGKILL cases. The fixture now makes case 8 explicitly
repair its removed, setup-owned PATH line with `--add-path-line`, adding an actual
eighth commit instead of weakening the unreached-fault assertion. This exercises
PATH repair but does not claim SIGKILL inside the append itself. The original
failed summary is retained. The corrected `kill-record-8` targeted run then
finished **6 PASS, 0 FAIL, 4 SKIP**, exit 0, with all five hard-canary comparisons
unchanged. Its SIGKILL hit the eighth real commit and rerun restored the exact
scratch profile bytes. All 29 self-tests and hygiene checks passed again after
the fixture correction. This is full-run evidence plus a targeted correction,
not a claim that a second complete matrix was run.


[measured, optimization review correction, 2026-12-11 Toronto] Two new tests
first reproduced caller `PYTHONOPTIMIZE=1` disabling the managed/failed-step
assertions and direct `-O` reaching source lookup. With isolated `-I -B` launching
and explicit optimized-driver refusal, all **31 self-tests** pass. A real
`helper-checksum` rehearsal with caller `PYTHONOPTIMIZE=1` finished **6 PASS,
0 FAIL, 4 SKIP**, exit 0; all five hard-canary comparisons were unchanged and
the scratch root was removed. The checksum fault hit, the exact `binaries` step
refused it, and clean rerun recovered. This targeted validation does not replace
the recorded full-matrix and corrected case-8 evidence above.


[measured, final stale-socket/safety follow-up, 2026-12-11 Toronto] The fake
bootstrap regression now feeds its actual initial-socket inode into the
scenario verifier and requires rejection if that initial socket survived.
Missing-root, nested-app/profile, owner-socket denial (isolated from file-data
denial), moved step-order, interruption at prerequisite/build/exit phases, and
exit-canary read-error regressions all pass: **36 self-tests**. Interrupted runs
record FAIL and exit 130 in JSON; an unreadable/incomplete exit comparison is
FAIL with `unchanged: null`, rather than an unrecorded exception or success.
A targeted `stale-socket` + `helper-checksum` run with `PYTHONOPTIMIZE=1` completed
**7 PASS, 0 FAIL, 4 SKIP**, exit 0. All **seven comparisons across ten hard-canary
surfaces** were unchanged. Live-state metadata changed (informational), while
keychain metadata did not. The original full-matrix and separate case-8 evidence
remain qualified above; no second full matrix is claimed.

The earlier [install rehearsal](../usability/install-rehearsal.md) remains the
record for install/uninstall; its measurements are not replaced by this update
rehearsal.

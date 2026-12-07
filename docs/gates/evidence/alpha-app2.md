# ALPHA-APP2 · the 3.4 dialogs in the menu bar window, launcher coverage, honest space, and a real-daemon test harness

2026-12-07 · alpha round 2 item APP-2. Follows [alpha-app](alpha-app.md) (ALPHA-APP) and [3.4](3.4.md). Code: `app/Sources/App/` (`AppModel.swift`, `Views.swift`, `ConnectionBanner.swift`), `app/Sources/Enroll/LauncherCoverageView.swift`, small hooks in `app/Sources/Repos/ReposView.swift` and `app/Sources/Worktrees/WorktreesView.swift`, `WorktreesPresentation.swift`. Tests: `app/Tests/TreepoolClientTests/{MenuBarDialogsWiringTests,LauncherCoverageViewTests,RealDaemon,RealDaemonTests}.swift`, `TreepoolWorktreesTests/WorktreesSpaceTests.swift`, `TreepoolAppTests/AppModelTests.swift`. This file holds no performance numbers. Labels follow the [swarm charter](../../swarm-charter.md): [measured] a test in this PR asserts it and passed on one local run (targeted `swift test --filter`, then one full `swift test` of `app/`; CI runs the full check); [inferred] reasoned; [unverified] not seen on a screen or not run.

Nothing in `api/`, `crates/` or `Models.swift` changed. The app stays thin: it words what the daemon reported and decides nothing.

## What changed

1. **Dialogs wired in (3.4 "Open").** `AppModel` now owns a `RepoDialogModel` and a `RemoveWorktreeModel` built from the same client. In `MenuBarContentView` the repository row's menu (Pause, Resume, Remove from Tadpole) and "Enroll a repository…" open the 3.4 review dialog **in place of the list** (inline, so it is still there if the window closes). A worktree row, once expanded, has "Remove this worktree…", which asks the daemon for a dry run only and shows the preview dialog. Closing any dialog refetches the lists and status. Both dialog bodies sit in a `ScrollView` capped at 360 pt (review fix), so a long review scrolls instead of being clipped; with golden coverage the bare dialog is 829 pt and the window 525 pt [measured, one run, `testALongReviewIsHeightBoundedAndScrolls`]; how it scrolls on screen is [unverified]. The older inline confirmations in `ReposView` stay as the default when no caller overrides them (`onEnroll`, `onRowRequest`), and are not used by the window any more. [measured]: review sends nothing; confirm sends exactly one call; an id the list does not hold opens nothing; enroll opens the path step without touching the daemon; the remove button sends one `worktrees.remove` with `dry_run: true`.
2. **Launcher coverage screen.** A "Launcher coverage" link under the counts opens a screen built from `diagnostics.status` (`CoverageExplanation.make(status:)`): each launcher with "Seen using Tadpole" / "Not seen yet" / "Being checked" / "Bypasses Tadpole" / "Not known", what was handed to plain Git and why, the missed explanation, and the footnote. Only `managed` is worded as covered. Until the daemon has answered, `AppModel.coverage` is nil and the screen says coverage is not available; an empty launcher list says "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered." [measured]
3. **Space.** The rule stays in `WorktreesPresentation.spaceSummary` and `spaceDetail`. All three byte fields 0 with no unmeasurable files: "space unknown" (today's daemon, see [2.2b](2.2b.md) section 3). Unmeasurable files are now worded, never added to the byte numbers: "2.0 MB private, 1.0 MB shared, 3 files not measured"; with no measured bytes at all, "space not measured (1 file)"; the expanded detail adds "at most 12.0 KB allocated, not counted above". A zero beside real numbers is kept (a primary checkout shares nothing). No code path prints "0 B" for a worktree that was not measured. [measured] `WorktreesSpaceTests`. The golden worktree list still decodes and shows its numbers.
4. **Service not running.** The red banner now names the by-hand start in every launch-agent state: "run `treepoold` in a terminal". The app never starts the daemon and never registers anything on its own; the **Start service** button (a user click that registers a launch agent) only appears when the app was built into a bundle with the plist, as before. [measured] `ConnectionBannerTests`. **Command names:** UX-1's `treepool service start|stop` is not on `main` yet ([docs/alpha.md](../../alpha.md) names only `treepoold`), so the banner says `treepoold`. The wording is one constant (`byHand` in `ConnectionBanner.howToStart`); switch it when UX-1 merges. [inferred]
5. **Brand.** Unchanged and used as merged: the menu bar template image (`brand-menubar-template.png`, falls back to an SF Symbol) and the in-app mark (`brand-mark-light/dark.png`) in the window header.

## The real-daemon harness

`RealDaemon` (a test helper) runs the real `treepoold` as a **child process of one test**: temp socket, temp registry, temp `HOME`, Git with no global or system config, repository fixtures generated inside the same temp directory. The child is terminated and the directory removed when the test ends [measured: no `treepoold` process left after the full run]. It never uses launchd or the default socket.

- Binary: `$TREEPOOLD_BIN`, else `target/debug|release/treepoold`; if neither exists it runs `cargo build -p treepool-daemon` once into the repository's own `target/`; with no `cargo` the tests are **skipped with a reason**, not passed. On this host the binary was built beforehand (`CARGO_BUILD_JOBS=2`, `nice`).
- `RealDaemonTests` (6) [measured]: status and empty list over the real socket, no banner, no launcher claimed covered; enroll through the dialog writes `.git/treepool/enabled` = `enabled`; pause writes `paused` and only after confirm; resume writes `enabled` again; remove from Tadpole deregisters and the repository and its files are still there; enrolling a plain folder shows the daemon's own error and adds nothing; worktree rows from the real daemon never read as `0 B`; the remove-worktree dialog asks for a dry run and deletes nothing; with the daemon stopped the window shows "Tadpole service is not running" with the `treepoold` instruction.

What the real daemon sent in the run, quoted from test output [measured]: the primary worktree row reads `main | coverage unknown | space unknown`; `worktrees.remove` (dry run) is answered `not_implemented`, which the dialog words as "This version of the Tadpole service does not support that yet." So the remove-worktree dialog is wired but cannot complete against today's daemon.

## Screen by screen: real or stubbed

"Real" means exercised in a test against the real `treepoold`; "golden" means exercised against the golden-serving stub; "rendered" means drawn to an image by `ImageRenderer`, which checks it draws, not how it looks.

| Screen | Data | State |
|---|---|---|
| Service not running banner | real client, real stopped daemon | real, text asserted [measured]; **look [unverified]** |
| Header, repository and worktree counts | real daemon | real [measured]; look [unverified] |
| All repositories list | real daemon (enroll, pause, resume, remove change it) | real [measured]; look [unverified] |
| Enroll dialog (path step, review, result) | real daemon | real flow [measured]; `NSOpenPanel` inside a menu bar window **[unverified]** (tests type the path) |
| Pause, Resume, Remove from Tadpole dialogs | real daemon | real flow, markers checked on disk [measured]; look [unverified] |
| Launcher coverage screen | status from the real daemon (no launcher seen yet) and golden status (three launchers) | words [measured]; real daemon has **no launcher data to show yet** because the shim feed is not wired (DAEMON-1); look [unverified] |
| Repository's worktree list | real daemon (primary only) and golden (five rows) | real [measured]; rows beyond the primary are golden only |
| Space line | real: always "space unknown" today; golden and synthetic: measured and unmeasurable cases | words [measured]; **real measured numbers not seen** (SPACE-1 not merged when this was written) |
| Remove worktree dialog | real daemon answers `not_implemented`; golden has no `worktrees.remove` | preview, blockers and removal words are covered by the 3.4 tests with fakes; **never completed against a real daemon** |
| Menu bar icon (template image) | n/a | loads from the bundle [measured, `BrandImagesTests`]; look in a real menu bar **[unverified]** |

No screenshot comparison and no UI automation were run, and no screen was looked at in this run. Everything about layout, window height, focus loss and the folder chooser is [unverified]. The "Start service" button and launchd were not exercised (a fake registrar fails the test if called).

## Open questions and follow-ups

1. When UX-1 merges, change the by-hand start text in `ConnectionBanner.howToStart` to its command and update the test string.
2. When SPACE-1 merges, re-run `testWorktreesFromTheRealDaemonNeverShowUnmeasuredSpaceAsZero` and quote the real numbers here; if it signals "not measured" some other way than all-zero plus no unmeasurable files, change `isUnmeasured` (one function).
3. When DAEMON-1 feeds launcher coverage, add a real-daemon assertion for a launcher line.
4. The remove-worktree dialog needs a daemon that implements `worktrees.remove` (5.x) before it can be run end to end.
5. CI's swift job has no prebuilt daemon: the harness builds it with cargo on first use, which adds build time to that job. If that is too slow, scripts/check.sh (not owned here) can build the daemon before `swift test`, or `TREEPOOLD_BIN` can point at the rust job's artifact. [unverified until CI runs]

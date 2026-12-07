# ALPHA-APP · the menu bar app shows the daemon's real data

2026-12-06 · alpha lane item ALPHA-APP. Code: `app/Sources/Repos/RepoActions.swift`, `ReposModel.swift`, `ReposView.swift`, `app/Sources/Worktrees/WorktreesPresentation.swift`, `app/Sources/App/ConnectionBanner.swift`. Tests: `app/Tests/TreepoolReposTests/RepoActionsTests.swift`, `TreepoolWorktreesTests/WorktreesSpaceTests.swift`, `TreepoolClientTests/AppActionsWiringTests.swift`, `TreepoolAppTests/AppModelTests.swift` (`ConnectionBannerTests`). This file holds no performance numbers. [measured] means a test in this PR asserts it and passed on one local run (targeted `swift test --filter`, the full check runs in CI).

The app already had a daemon client, a repositories list and a worktree list (items 3.1 to 3.3). This item makes them usable against the real daemon from [2.2b](2.2b.md): actions with confirmations, honest space numbers and a clear "service not running" screen. Nothing in `api/` or `Models.swift` changed (D3c, PR #72, owns those).

## Screens

The app is one menu bar window. Product name in all new text is Tadpole; identifiers stay `treepool` until the rename PR.

### 1. Service not running

Shown when the socket is missing, refuses, is not readable or the handshake fails. The socket is `$TREEPOOL_SOCKET`, else `~/Library/Application Support/Treepool/treepool.sock`, the same path the daemon and the CLI use ([2.5](2.5.md)).

- Red banner "Tadpole service is not running" with the reason, then "Git keeps working normally in the meantime" and how to start it: run `treepoold` in a terminal when the app has no launch agent to offer (the case for a bare build), or a **Start service** / **Open Login Items settings** button when it has one.
- The app retries on its own with backoff. It never starts the daemon and never registers a launch agent by itself; the one registering path is the **Start service** button, a user click, as before. No list is shown while the service is down.
- Wrong protocol version shows "Service version mismatch"; a registry that cannot be read shows "Registry unavailable".

### 2. All repositories

Repositories grouped by volume (mount path, free space or "free space unknown", "offline", "not APFS"). Each row: name, an **enabled** or **paused** label, "moved" or "volume offline" when so, path, "5 worktrees, 2 managed", coverage chips (pending, missed, unmanaged, unknown) and cleanup chips, a red dot for attention items. Clicking a row opens screen 3. Data: `repos.list` and `diagnostics.status`, refetched on every change notification.

- **Enroll a repository…** at the top: type an absolute path (a leading `~` is expanded; a relative path is refused before anything is sent) or **Choose folder…**, then **Continue** opens the confirmation. The folder chooser is the macOS open panel; the menu bar window may close while it is open, and the pending confirmation is still there when it is reopened [unverified, needs a manual run].
- The **⋯** menu on a row: **Pause…** (for an enabled repository), **Resume…** (for a paused one), **Remove from Tadpole…**.
- Every action first shows an inline confirmation that says what it does and, separately, what it does not do. Nothing is sent until the confirm button; **Cancel** sends nothing.
- After the daemon answers, a green or red result line appears (dismissable) and the list is refetched, also after a failure.

What each confirmation says (the exact strings are asserted in `RepoActionsTests`):

| Action | Does | Does not |
|---|---|---|
| Enroll | adds the path; new worktrees may use clones when safe, plain Git otherwise; writes one marker file inside `.git` (`treepool/enabled`) | change, move or delete any file in the working tree; touch existing worktrees |
| Pause | new worktrees in it are created by plain Git; stays listed | delete, move or change any file, branch or worktree |
| Resume | rechecks the repository, then new worktrees may use clones; existing ones are looked at again | delete, move or change anything |
| Remove from Tadpole | removes it from the list, stops managing it (and says how many worktrees stop being tracked); new worktrees are plain Git | **delete the repository, any worktree, branch, commit or file on disk**; it can be enrolled again |

Remove maps to `repos.remove`, which only deregisters ([2.2b](2.2b.md) section 2). Release never deletes files; the app has no delete action at all. Result wording is also plain: for example "acme-web was removed from Tadpole. 3 worktrees are no longer tracked. No file was deleted." A repository enrolled twice, or a moved one, says "already enrolled, nothing new was added". Errors use the daemon's own message (it owns what it changed), except `not_implemented` ("This version of the Tadpole service does not support that yet.") and connection failures ("…so nothing was changed. Start it and try again.").

### 3. One repository's worktrees

Compact rows from `worktrees.list`: branch or "detached at <short head>", primary or linked, coverage ("managed", "pending (busy process)", "missed", "unmanaged", "coverage unknown"), local changes, cleanup group, a lock icon for protected ones, "missing" or "volume offline" when the directory is not plainly there, and a **space line**. A row expands to path, head, coverage, local changes, merge status, activity, protections, cleanup reasons and space. Read only: removing worktrees is a later item (3.4 and 5.5).

**Space is never shown as zero when it is unknown.** [2.2b section 3](2.2b.md) says the daemon sends `0` in all three space fields until the space report (item 4.1) is wired, and that this means "not measured". So:

| Daemon sends | Space line | Detail "space" |
|---|---|---|
| shared, private and reclaimable all 0 | "space unknown" | "unknown (not measured yet)" |
| any non-zero number | "2.4 GB private, 0 B shared" (a zero beside real numbers is kept: a primary checkout shares nothing) | shared, private and reclaimable in bytes |

The reclaimable chip appears only above 0. [measured] `WorktreesSpaceTests`. Cost of the rule: a genuinely empty worktree with a measured 0/0/0 would also read "unknown". That errs to the honest side. When D3c adds `space.unmeasurable`, the files counted there are worded in one function, `WorktreesPresentation.spaceDetail`/`spaceSummary`; no other code reads the space numbers. The golden list still decodes with the current models.

## What is stubbed or not exercised

- **Real daemon:** not run in this PR. Every test uses the golden-serving `TestDaemon` (an in-process server on a temp socket, replies are `api/golden/*.json`) or fakes, so the wire shapes are the real ones, but the answers are canned. [unverified] against a live `treepoold`; the daemon's own side is covered by 2.2b.
- **Rendering:** the views are rendered to images in tests (`ImageRenderer`, no screen permission) and checked only for non-empty output. No screenshot comparison, no UI automation, and the SwiftUI layout was not looked at on a screen in this run. [unverified]
- **Menu bar window and `NSOpenPanel` behaviour** (focus loss, popover closing): not tested.
- **Space numbers, local changes, merge state, cleanup groups** are mostly "unknown" from the real daemon today (2.2b section 3), so those screens show unknown, not a made-up value.
- **Worktree actions** (remove, force remove, cleanup) and settings are not in this item.
- **Notifications:** repos and worktree lists refresh on `repoChanged`, `worktreeChanged`, `attentionChanged` and `resync`; unchanged from 3.2 and 3.3.

## Tests [measured]

`RepoActionsTests` (15: nothing sent before confirmation, cancel sends nothing, confirm sends exactly one call and refetches, each action's method and id, unknown id opens nothing, read-only model, daemon error wording from the goldens, confirmation strings, golden result wording, path normalizing, views render), `WorktreesSpaceTests` (3), `AppActionsWiringTests` (3, against the golden test daemon: `repos.pause` is on the wire only after confirmation with `repo_id`, remove and enroll, a daemon error reaches the user), `ConnectionBannerTests.testTheDownBannerSaysHowToStartTheServiceInEveryLaunchAgentState`. The existing snapshot, model and wiring suites pass unchanged except the banner title (Treepool to Tadpole). Targeted runs only, load was high; no timing claim is made.

## Open questions

1. `repos.enroll` has no "moved" or "could not check volume" answer in the schema (2.2b open question 1); the app words what the daemon returns.
2. Should **Remove from Tadpole** be called "Release" to match the CLI (`treepool release`)? The app says "Remove from Tadpole" because it says what a person sees; the CLI keeps `release`.
3. The Start service button still registers a launch agent on click, which needs the plist in an app bundle (item 6.1). A bare `swift run` shows the `treepoold` instruction instead.

# 10 · The app (menu bar and window)

**In plain words.** The app is a small macOS program that lives in the menu bar. Clicking its icon opens a short popover that says whether everything is fine and what needs attention. "Open Tadpole" opens a normal window with a sidebar: overview, worktrees, space, cleanup, attention, launchers and settings. The app does no thinking about Git or disk itself, with two named, read-only exceptions (the Space screen's ignored-file scan and its check that a scanned checkout is still the same one, see below): it asks the daemon and shows the answer, and nothing is sent that changes anything until a person clicks a confirm button. If the daemon is not running, the app says so and keeps trying to reconnect.

## Purpose

Show the daemon's facts (repositories, worktrees, coverage, space, cleanup candidates, attention) in plain language, and offer the few actions people need (enroll, pause, resume, release, remove a worktree, force-remove with a typed path, bulk cleanup, settings), each behind a preview and a confirm.

## Where the code lives

`app/` is one Swift package (`app/Package.swift`, swift-tools 6.0, macOS 14, name `Tadpole`, no Xcode project). Targets under `app/Sources/`:

| Target | Folder | Role |
|---|---|---|
| `TadpoleClient` | `Client/` | wire models (`Models.swift`), JSON-RPC client (`DaemonClient`, `RPC.swift`, `DaemonClient+Methods.swift`), socket (`UnixSocketConnection`), `ConnectionState`, `RefreshCoalescer`, `LaunchAgent` and `ServiceManagementRegistrar` |
| `TadpoleCore` | `Core/` | UI-free policy every screen shares (swift-arch WP4, ADR-6): wording (`PlainWords`, `RepoActionWording`), formatting (`ByteFormat`), clocks, `FromLastTimeNotice`, `WorktreesSource`, the quit and update policy (`WorkGuard`), `InstallLayout` and `InstallRecord`, `BlockingWork`, and the `MutatingFlow` contract |
| `TadpoleUI` | `UI/` | design tokens (`Tokens.swift`), status chips and mapping from daemon enums to words and colour, banners, empty state, sheets, bounded scroll |
| `TadpoleRepos` | `Repos/` | All repositories list: `ReposModel`, `ReposPresentation`, `ReposView`. A leaf: only `TadpoleApp` imports it |
| `TadpoleWorktrees` | `Worktrees/` | repository and worktree table, inspector, sort and filter (`WorktreeTableQuery`), `WorktreesModel` |
| `TadpoleEnroll` | `Enroll/` | enroll, pause, resume, release dialogs, honest launcher coverage wording (`CoverageExplanation`), removal guide |
| `TadpoleSpace` | `Space/` | Space screen, `IgnoredScanner` (a per-directory scan done in the app), `DependencyDetection`, `BuildAdvice` |
| `TadpoleCleanup` | `Cleanup/` | Cleanup screen over `cleanup.candidates` and `cleanup.remove` |
| `TadpoleRemove` | `Remove/` | single-worktree removal and the separate force flow |
| `TadpoleSettings` | `Settings/` | settings form, attention guidance, `ShimProbe`, `LoginItem` |
| `TadpoleSetup` | `Setup/` | the first-run setup screens: they run the bundled `tadpole setup --json` and draw its answer |
| `TadpoleApp` | `App/` | `AppModel`, popover (`Popover/`), main window (`Window/`), menu bar scene (`Views.swift`), resources (brand images) |
| `TadpoleMenuBar` (executable) | `App/Main/TadpoleMenuBarMain.swift` | `@main`; the only place the real client and the real login-item control are constructed |

Dependencies point one way (Client, Core, UI, screens, App, executable): `TadpoleClient` has none; `TadpoleCore` and `TadpoleUI` depend on the client; each screen target depends on the client, `TadpoleCore` and `TadpoleUI`, and never on another screen except `TadpoleRemove` on `TadpoleEnroll`; `TadpoleApp` depends on all of them and builds one `AppEnvironment` of adapters; the executable depends on `TadpoleApp`. `PackageGraphTests` fails on an undeclared import or a sideways edge. Tests: `app/Tests/Tadpole*Tests/` (one test target per screen target, plus `TadpoleAPITests` for the golden files and `TadpoleClientTests` with the wiring tests).

## Technology and patterns

- **SwiftUI with the Observation framework**, `@MainActor @Observable` models, Swift concurrency (`actor DaemonClient`, `AsyncStream`). SwiftPM only, so `swift build` and `swift test` are all CI needs.
- **Three layers per screen: model, presentation, view.** The model (`ReposModel`, `WorktreesModel`, `CleanupModel`, ...) holds state and talks to a protocol (`ReposSource`, performers such as `RepoActionsPerformer`, `CleanupPerformer`); the **presentation** is a pure function from daemon data to display values (`ReposPresentation`, `WorktreesPresentation`, `SpacePresentation`, `PopoverSummary`); the view only draws. The live source wraps `DaemonClient`; tests give a fake. This is why almost everything is testable without a screen.
- **The app holds no business rules.** `AppModel` mirrors the client and the daemon's own status ("Holds no business rules"). Words that depend on evidence (`CoverageExplanation`) are made from the last `diagnostics.status` and are nil until the daemon answers, so nothing is claimed without data.
- **One client, one link.** `DaemonClient` is an actor: connect, handshake with `diagnostics.status`, subscribe to all four topics, pump messages; on loss back off (`ReconnectPolicy.standard`: 0.5 s doubling to 15 s) and retry for ever until `stop()`. Calls made while down, or whose request could not be written, throw `notConnected` (never sent, so nothing changed); a connection lost after the request was sent throws `connectionLost` (the daemon may have carried it out, so the app never says nothing changed, issue #521). Each request has a 10 s timeout. States (`ConnectionState`): `idle`, `connecting(attempt)`, `connected`, `registryUnavailable`, `daemonDown(reason, attempt)` (reasons: socket missing, refused, permission denied, unreachable, connection lost), `incompatible(supported)`. The banner is a pure function of the state and the launch-agent status.
- **Event batching.** `RefreshCoalescer` (default window 150 ms) turns a burst of "something changed" hints into few reads: it runs the read at once when idle; hints that arrive while it runs, or within the window after it, collapse into one more run after the window; the last hint is never lost; `request()` returns at once. Reason, measured: the daemon sends an event for every look it finishes (39 in the first 30 s after a cold start), and each used to start a full re-read. `AppModel` (status), `ReposModel` and `WorktreesModel` use it. The window is injectable (`Sleeper`) so tests release it by hand.
- **Refresh policy (issue #929, 2026-12-17).** Every subscriber gets the service's events through `RefreshPolicy` (`Core/RefreshPolicy.swift`), never straight from the client, except the window's worktree table (see the coordinated table read below). While the popover and the window are closed (since 2026-12-23 a minimised, covered or hidden window counts as closed, see the next item), the always-on lists (`ReposModel`, `StatusStore`) only hold the hints, one per kind and repository, and send no request. Opening the popover shows what is held at once, then reads the list and the status once (`AppModel.popoverVisibilityChanged`, fed by `PopoverVisibilityReader` in the menu bar scene). Opening the window lets the held hints through, so a list that missed a change reads once. While anything is open, an event passes at once and the ones after it wait out a 10 s window and pass together, so a list reads at most about once per 10 s, limited to the repository the hint names on the window's screens. The badge's status reads a held attention change after at most 5 min while closed. A fresh connection always passes. Measured on the test daemon with the owner's 4 repositories reported changed every 30 s: 4 requests per idle minute before, 0 after.
- **The coordinated table read (issue #999).** The window's worktree table hears every event as it comes, also while a read is in flight (`ScreenFeed.follow`). A row the event names (every row after lost events, a reconnect, a closed dialog, or time spent hidden) keeps its Remove controls disabled until a list asked for after that is on screen; a change of size only, or of the repository's own record, holds nothing. Any burst becomes one read after the running one, gathered for 150 ms and no sooner than 10 s after the last read events started (a reconnect does not wait). Rows the service confirmed removed leave the table at once. After a failed refresh over a live connection, only the single removal review opens (the service judges it again); force removal, from the row or offered after a refused removal, waits for a current list that holds the row, and is not offered for a row that cannot be removed. A Cleanup removal also drops the list Space had kept. Size polls back off (3, 6, 12, 24, 48, 48 s), then stop; one that falls due during a read waits for that read instead of replacing it. Hiding the table ends all of it. `WindowWorkspace.followsWorktreeEvents = false` puts the table back on the earlier observer. A held row is a UI guard only: the service still decides what can be removed.
- **Visible-only refresh (owner decision 2026-12-23).** Only what a person can see is read again. `ScreenPresence` (`App/VisibleRefresh.swift`; `AppKitScreenPresence` in the running app) says whether a main window or the popover is on screen: a minimised, fully covered or app-hidden window is not. [unverified] on a real Mac: tests use a fake.
  - **Not on screen** is treated as closed. The window's screens are paused (no event reads, no measuring poll, no minute clock), the repository list holds its hints, no timer runs, and a screen opened meanwhile (a popover link, the page's own task) is not read until it can be seen. A paused Cleanup keeps its preview and a running removal; a Space folder scan in the app goes on. A window being opened is taken at its word until AppKit next reports on that window; the popover's and other panels' changes do not count.
  - **Back on screen** reads the current screen once, since its events were not heard. A Space or Cleanup list kept behind another section is not read then, only when its own section is shown. The repository list reads once: the held hint, or else a catch-up when its answer is older than 30 s.
  - **While on screen**, `VisibleRefresh` reads it again about every 6 min: the repository list (Overview, a repository section before one is chosen, or the popover) and the current section's worktrees, space or cleanup list (not while a cleanup preview, review or result is up: a read that falls due then is made once the list is back). Visibility is asked again when the timer fires. Attention, Launchers, Settings and the status have no timed read.
  - **Still read with nothing on screen:** the badge's status after a change (`diagnostics.status`, which reads the registry and starts no look), and one read of the list and status at launch and on each fresh connection.
  - The timed read relies on a list read starting a fresh look in the service once its last one is old; the service's own timer is not what keeps an open screen current.
- **Cached first paint.** The app does not keep its own cache across launches. A fast first screen comes from two places: (1) the daemon answers lists from its last known data at once (stale-while-revalidate, piece 07), so a cold connect is one round trip; (2) a model keeps the previous presentation on screen when a refresh fails (`ReposModel.loadError` with the old presentation retained; `WorktreesModel` likewise), and `hasLoaded` distinguishes "nothing yet" from "empty". [inferred from the models; there is no on-disk app cache]
- **The Space scan exception (owner decision Q4, 2026-12-12, [S124](../sources.md)).** Everything above holds except this and the check below: the Space screen measures ignored files **inside the app**. `IgnoredScanner` (`Space/IgnoredScanner.swift`) runs `git ls-files --others --ignored --exclude-standard` on one worktree and walks the directories it lists. It is a named exception, not a precedent: it only reads, it changes nothing, it runs only when the person asks for a scan, and it stops when the Space screen is discarded (it keeps running while the window is merely hidden, owner decision Q6). **Moving it to the daemon is a post-MVP candidate** (a contract change at a gate). The [Swift guide, section 8](../standards/swift-macos-guide.md#8-the-daemon-client) states the same rule for people writing app code.
- **The retained scan check (owner decision 2026-12-24, [S142](../sources.md)).** A finished scan stays while the person moves around one repository. To show it only for the checkout it walked, the app does `lstat` on the checkout folder and its `.git`, off the main actor: at the start and end of a scan the person asked for, and when Space is shown again or refreshed while on screen. Inode number and birth time are held in memory only; no contents, walk, log, file or network. The [Swift guide, section 8](../standards/swift-macos-guide.md#8-the-daemon-client) states the same rule.
- **Notifications are hints.** An event carries ids; the model refetches. After `.connected` (re-subscription) state read earlier is stale and every model refetches.
- **Side effects behind seams.** Anything that edits the person's machine is behind a protocol and **no test may construct the real one** (guard tests check): `ServiceManagementLaunchAgentRegistrar` (login items via `SMAppService`; called only from an explicit click, never at startup) and `CLILoginItem` (runs `tadpole app install-login` or `uninstall-login`).
- **Single instance.** A lock file (`~/Library/Application Support/Tadpole/tray.lock`, `SingleInstance.swift`) plus a distributed notification (`DistributedShowWindowChannel`) so a second launch asks the first to open its window and exits.
- **Offscreen render tests.** `*RenderTests` build the real SwiftUI view in an `NSHostingView` placed in a never-shown `NSWindow`, call `layoutSubtreeIfNeeded`, `displayIfNeeded` and `cacheDisplay` into an `NSBitmapImageRep`, and assert layout facts and that the picture is not blank (more than one colour in a sparse pixel grid). They compare no screenshot ("the look has not been seen on a screen" [unverified]); offscreen capture does not paint sidebar vibrancy or the toolbar, so those are checked from data (`MainSection.sidebar`) and by the owner's click-check. `PolishLayoutTests` measure real text layout (wrapping, truncation) the same way.

## Finding the socket and the daemon

`SocketLocator.defaultPath()` (in `Client/LaunchAgent.swift`): `$TADPOLE_SOCKET` if set and non-empty (for a development build against a stub daemon), else `~/Library/Application Support/Tadpole/tadpole.sock`. It matches `socket_path` in `diagnostics.status`. The app **does not start the daemon by itself**. When it is down the banner explains (no socket file, a stale socket nothing answers, permission, or a different protocol version) and offers a "Start service" action that registers the daemon's launch agent through `SMAppService` (only from the click; `status()` reports `notFound` when the agent plist is not inside an app bundle, as with a bare `swift run`). Setup by hand is `tadpole service install` or `tadpole service start` (piece 09).

## Layers and the way a screen is built

```mermaid
flowchart TB
  subgraph exe["TadpoleMenuBar executable"]
    main["TadpoleMenuBarMain @main"]
  end
  subgraph appt["TadpoleApp"]
    appmodel["AppModel<br/>connection, status, banner"]
    pop["Popover<br/>MenuBarExtra window style"]
    win["Main window<br/>sidebar and detail"]
    ws["WindowWorkspace<br/>per-screen models"]
  end
  subgraph screens["Screen targets"]
    repos["TadpoleRepos"]
    wts["TadpoleWorktrees"]
    enr["TadpoleEnroll"]
    spc["TadpoleSpace"]
    cln["TadpoleCleanup"]
    rem["TadpoleRemove"]
    set["TadpoleSettings"]
  end
  ui["TadpoleUI<br/>tokens, chips, banners"]
  core["TadpoleCore<br/>wording, formatting, quit policy"]
  subgraph cl["TadpoleClient"]
    dc["DaemonClient actor"]
    co["RefreshCoalescer"]
    mod["Models, RPC, ConnectionState"]
    sock["UnixSocketConnection"]
  end
  daemon[("tadpoled<br/>tadpole.sock")]
  main --> appmodel
  appmodel --> pop
  appmodel --> win
  win --> ws
  ws --> screens
  pop --> repos
  screens --> ui
  screens --> core
  appmodel --> core
  appmodel --> cl
  screens --> cl
  dc --> sock
  sock -- "JSON-RPC lines" --> daemon
  dc --> mod
  co -.-> screens
```

## Popover versus window

- **Popover** (`MenuBarExtra` with `.menuBarExtraStyle(.window)`, `MenuBarContentView`): a summary and four actions, no screen, dialog or scroll area of its own, so its height is its content's and it is never cut at the foot. A row opens that repository in the window; "Review" opens Attention; "Review cleanup" opens Cleanup. The menu-bar icon is a template image, or a warning triangle when the registry is unavailable, the protocol is incompatible or the daemon is down.
- **Window** (`TadpoleMainWindowScene`, `MainWindowView`): sidebar order `MainSection`: Overview, Worktrees, Space, Cleanup, Attention, Launchers, Settings (Cmd-1 to Cmd-4 and Cmd-comma). Worktrees, Space and Cleanup need a repository chosen first (`needsRepository`). The app runs as an accessory (no Dock icon, `LSUIElement` true); `WindowLifecycle` switches to a regular app while a window is open and back when it closes. First launch decides once whether to show the window (`FirstLaunchStore`, `UserDefaults`).
- Design record and owner decisions: [app-ui](../design/app-ui.md) (popover plus window approved 2026-12-08; P0 to P3 labels; polish before big features).

## Sequence: open, list, remove

```mermaid
sequenceDiagram
  autonumber
  actor P as Person
  participant V as View and models
  participant C as DaemonClient
  participant D as tadpoled
  P->>V: launch app or log in
  V->>C: start connect loop
  C->>D: connect, diagnostics.status, events.subscribe
  D-->>C: status, subscription
  C-->>V: connected, banner clears
  V->>C: repos.list via coalescer
  C->>D: repos.list
  D-->>V: repositories with counts
  P->>V: pick a repository, open Worktrees
  V->>C: worktrees.list
  D-->>V: rows, some not looked at yet
  D-->>C: events.worktreeChanged (looks finished)
  C-->>V: hints, spaced out by the refresh policy, coalesced to one refetch
  V->>C: worktrees.list again
  P->>V: choose Remove on a worktree
  V->>C: worktrees.remove dry_run true
  D-->>V: preview of what would be lost
  P->>V: confirm
  V->>C: worktrees.remove dry_run false
  D-->>V: removed, or skipped with a reason, or changed
```

## Failure behaviour

- Daemon down: banner with the reason; reconnect with backoff; calls throw `notConnected`; screens keep the last presentation and show the error.
- Incompatible version: banner names what the daemon supports; no calls change anything.
- Registry unavailable: state `registryUnavailable`, shown as such.
- Slow list: screens show rows "not looked at yet" and fill in on events.
- Request failure: `loadError` shown inline; previous data stays.
- A confirmation whose preview was lost (daemon restarted): the daemon answers `changed` and the dialog says to preview again.

## Not built yet

- Signed, notarized, packaged app: `scripts/make-app-bundle.sh` makes an ad hoc signed `~/.tadpole/Tadpole.app` for the building Mac (piece 12). The `SMAppService` path needs the agent plist inside a bundle that does not exist yet, so "Start service" reports `notFound` from a bare build.
- A grouped Attention screen as the design describes it: today every attention kind is explained on an existing screen chosen by `MainSection.forAttention` (the source comment says "until the grouped Attention screen (UI-8)"). [unverified whether UI-8 has since changed this]
- An on-disk cache of the last lists for an instant first paint across launches.
- Screenshots in tests: none are compared; the look was checked by hand only.

# Swift and macOS development guide for the Tadpole app

**STATUS: APPROVED AS REFERENCE (owner, 2026-12-09); the guide's open recommendations stay open.** Written 2026-12-08 for the `app/` SwiftPM package. **Refreshed 2026-12-12 (swift-arch WP6, after the round-2 architecture report, [S124](../sources.md); ADR-2, ADR-3 and the ADR-9 recipe updated by WP2):** stale facts corrected (module table, escape-hatch count, AppKit bridges, logging, dependencies, test count, the raw-error gap) and the architecture decisions ADR-2 to ADR-9 added as [section 25](#25-architecture-decisions-adrs). It describes what the code does today and recommends what to do next. Sections that propose something new say **RECOMMENDATION**; the owner decides. The [core tenets](core-tenets.md) it relies on are approved (2026-12-09); anything marked **RECOMMENDATION** is still the owner's decision.

How to read it: each section starts with the plain rule, then **Do** / **Don't**, then a real example with the file it comes from. Every statement about an Apple API carries a label: **[verified: link]** (read on Apple's documentation site on 2026-12-08), **[inferred]** (reasoned from our code or from a well-known pattern, not checked against Apple's text), or **[unverified]** (do not rely on it; check before using). Statements about our own history are labelled with the issue or PR.

Contents: [1 Layout](#1-the-package-and-its-layers) · [2 Toolchain](#2-language-level-and-toolchain) · [3 Concurrency](#3-concurrency) · [4 SwiftUI on macOS](#4-swiftui-patterns-on-macos) · [5 Keyboard, focus and menus](#5-keyboard-focus-and-menu-commands) · [6 Windows, menu bar and Dock](#6-windows-scenes-the-menu-bar-and-the-dock) · [7 AppKit](#7-appkit-interop) · [8 Daemon client](#8-the-daemon-client) · [9 Errors and text](#9-errors-and-user-facing-text) · [10 Logging](#10-logging) · [11 Persistence](#11-persistence) · [12 Resources](#12-resources-and-bundles) · [13 Localization](#13-localization-readiness) · [14 Appearance](#14-appearance) · [15 HIG](#15-human-interface-guidelines-for-macos) · [16 Accessibility](#16-accessibility-checklist) · [17 Distribution](#17-signing-notarization-and-sandboxing) · [18 Login items and launchd](#18-login-items-launchd-and-the-minimal-path) · [19 Testing](#19-testing) · [20 Build and CI](#20-build-and-ci) · [21 Dependencies](#21-dependencies) · [22 Style](#22-code-style-and-formatting) · [23 Pitfalls](#23-pitfalls-we-hit) · [24 Before a UI PR](#24-before-you-open-a-ui-pull-request) · [25 Architecture decisions (ADR-1 to ADR-9)](#25-architecture-decisions-adrs)

---

## 1. The package and its layers

`app/Package.swift` (swift-tools-version 6.0, `platforms: [.macOS(.v14)]`) defines one library target per area plus one executable (13 targets in all, plus the test-only `TadpoleTestSupport`; one external package, Sparkle, only in `TadpoleApp`, section 21):

| Layer | Targets (paths under `app/Sources/`) | Rule |
|---|---|---|
| Client | `TadpoleClient` (`Client/`) | Models, the daemon client, reconnect, launch-agent registration, `NewestAnswer`, `RefreshCoalescer`, `AppLog`. No UI, no SwiftUI import. |
| Core | `TadpoleCore` (`Core/`) | UI-free policy shared by every screen: wording (`PlainWords`, `RepoActionWording`), `ByteFormat`, `MinuteClock`, `FromLastTimeNotice`, `WorktreesSource`, the quit and update policy (`WorkGuard`), `InstallLayout`, `BlockingWork`, the `MutatingFlow` contract, and the screen lifecycle kit: `ScreenFeed`, `LoadState`, `ListContent`, `SectionHost`. No SwiftUI import. A screen never becomes the shared kernel: shared code goes here. |
| Shared UI | `TadpoleUI` (`UI/`) | Tokens (`Tokens.swift`), status words (`StatusMapping.swift`), components, sheets, `UILongList`. Depends on Client. |
| Screens | `TadpoleRepos`, `TadpoleWorktrees`, `TadpoleEnroll`, `TadpoleSpace`, `TadpoleCleanup`, `TadpoleRemove`, `TadpoleSettings`, `TadpoleSetup` | Each screen is a pair: a **model** (`@Observable`, `@MainActor`) plus a pure **presentation** (plain structs of words and numbers) and a view. |
| App | `TadpoleApp` (`App/`), executable `TadpoleMenuBar` (`App/Main/`) | `AppModel` joins the screens; scenes and commands live here. |

**Do** keep this direction of dependency: Client, Core, UI, screens, App, executable, a strict one-way graph with no cycles. Screens depend on Client, Core and UI and never on each other; the one allowed edge is `TadpoleRemove` to `TadpoleEnroll` ([ADR-6](#adr-6--layering-and-where-shared-code-goes)). `TadpoleRepos` is a leaf that only `TadpoleApp` imports. `PackageGraphTests` fails on an undeclared import, a sideways or upward edge, or any other screen-to-screen edge. **Do** put behaviour in the model or presentation type so a test can read it without drawing a view (0 of 21 model and presentation files import SwiftUI or AppKit [measured by the report]). **Don't** import SwiftUI into `TadpoleClient`.

Example of the split: `ReposModel` (`app/Sources/Repos/ReposModel.swift`) holds state and calls a `ReposSource`; `ReposPresentation` (`ReposPresentation.swift`) turns a daemon reply into rows of text that a snapshot test compares byte for byte (`app/Tests/TadpoleReposTests/Snapshots/`).

## 2. Language level and toolchain

- `Package.swift` declares `swift-tools-version:6.0` and sets no `swiftLanguageModes`. [measured: `swift package dump-package` on 2026-12-08 printed `toolsVersion 6.0.0` and no `swiftLanguageVersions`.] That a 6.0 manifest then builds in the **Swift 6 language mode** is documented by the Swift project's migration guide [unverified: the page was not readable by script; confirm at <https://www.swift.org/migration/documentation/migrationguide/>]. Our code is consistent with it: it uses `@MainActor`, `Sendable` and a few explicit escape hatches (section 3).
- The local toolchain used for this guide: Apple Swift 6.3.3 on macOS 26 [measured: `swift --version`]. A comment in `app/Sources/App/Window/TadpoleMainWindowScene.swift` records that Swift 6.3 fails to compile one shape of scene builder; see section 23.
- **Deployment target is macOS 14** (`.macOS(.v14)`), the owner's decision of 2026-12-08 ([brief](../brief.md), question 6). APIs newer than 14 are wrapped in `#available`. Known 15+ APIs in play: `Scene.defaultLaunchBehavior(_:)` is macOS 15.0 [verified: [defaultLaunchBehavior](https://developer.apple.com/documentation/swiftui/scene/defaultlaunchbehavior(_:))]. `@Observable` and `@Bindable` are macOS 14.0 [verified: [Observable](https://developer.apple.com/documentation/observation/observable), [Bindable](https://developer.apple.com/documentation/swiftui/bindable)]; `onKeyPress` is macOS 14.0 [verified: [onKeyPress](https://developer.apple.com/documentation/swiftui/view/onkeypress(phases:action:))]; `Window` and `MenuBarExtra` are macOS 13.0 [verified: [Window](https://developer.apple.com/documentation/swiftui/window), [MenuBarExtra](https://developer.apple.com/documentation/swiftui/menubarextra)]; `Table` is 12.0 [verified: [Table](https://developer.apple.com/documentation/swiftui/table)].
- **Toolchain pinning. RECOMMENDATION.** The Rust side pins its compiler (`rust-toolchain.toml`: `channel = "1.97.1"`). The Swift side has no equivalent file: whatever Xcode is installed builds the app. Record the Xcode and Swift version in the PR body of any change that depends on a compiler behaviour, and in CI notes once the release workflow exists ([install design](../design/install-and-setup.md)). Do not add a version-manager tool without the owner's decision.
- **Don't** raise the deployment target, the tools version or the language mode inside a feature PR. Each is its own item and the owner's call (tenet 5 and 14).

## 3. Concurrency

### What we use now

| Need | Our pattern | Where |
|---|---|---|
| State that views read | `@MainActor @Observable final class` | `AppModel` (`App/AppModel.swift`), `ReposModel` |
| One owner of a connection and its pending calls | an `actor` | `DaemonClient` (`Client/DaemonClient.swift`) |
| Values crossing isolation | `struct` / `enum` marked `Sendable` | `Client/Models.swift`, `ClientError`, `ConnectionState` |
| Pushing events to many listeners | `AsyncStream` plus a small broadcaster | `Broadcaster` in `Client/ConnectionState.swift` |
| Many hints, few reads | a `@MainActor` coalescer | `RefreshCoalescer` (`Client/RefreshCoalescer.swift`) |
| Anything that touches the system | a protocol the model owns, real one built in one place | `LaunchAgentRegistrar`, `LoginItemControl`, `ActivationControlling` |

### Do

- **Do** mark view-facing models `@MainActor` so no view ever reads them from a background thread. `ReposModel` and `AppModel` do.
- **Do** keep an actor's state private and expose small `async` methods. `DaemonClient` keeps `pending`, `connection` and `nextId` private; callers only `await client.call(...)`.
- **Do** make everything that crosses an actor boundary `Sendable`. Prefer value types. A generic call such as `call<P: Codable & Sendable, R: Codable & Sendable>` states the requirement in its signature (`DaemonClient.swift`).
- **Do** use structured concurrency for fan-out inside one function. `DaemonReposSource.load()` reads the list and the status together:

```swift
// app/Sources/Repos/ReposModel.swift
public func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
    async let list = client.reposList()
    async let status = client.status()
    return try await (list, status.attention)
}
```

- **Do** store long-lived `Task`s in the owner (`AppModel.tasks`) and cancel them in one place. A cancelled loop must check `Task.isCancelled` (see `DaemonClient.runLoop`).
- **Do** capture `[weak self]` in a task that outlives the call, as `DaemonClient.start()` and `AppModel.start()` do, so a model can be freed.
- **Do** guard against a stale task that wakes up late. `RefreshCoalescer` keeps a `generation` counter for this: a cancelled task that woke late once marked its replacement as finished (found while writing the cancel test, PR #355). For a refresh that writes observable state take the ticket from the model's `ScreenFeed` (`feed.begin()` / `feed.accepts(_:)`, which wraps `NewestAnswer`, swift-audit B1 #727): [ADR-2](#adr-2--reads-newest-answer-wins-and-one-load-state-contract).

### Don't

- **Don't** use `DispatchQueue.main.async` or completion handlers in new code; use `await` and `@MainActor`. [inferred: the codebase uses neither for its own logic.]
- **Don't** call `Task.sleep` to "wait for something to be ready" in production or in tests. A wait you can name (a stream element, a gate) is a continuation or an `await`; a wait for time passing goes through an injected sleeper (section 19).
- **Don't** hold a lock across an `await`. [inferred: the one lock-based type, `UnixSocketConnection`, holds its `NSLock` only around a blocking socket write and the closed flag, never across an `await`.]
- **Don't** use `Task.detached` to "get off the main actor" by reflex; mark the work `nonisolated` or put it in an actor.

### Swift 6 strict concurrency: what we adopt now, what later

**Now (already true).** Language mode follows the 6.0 manifest (section 2). The package builds, so every `Sendable` and isolation check passes today, with these explicit escape hatches, all documented in code:

- `@unchecked Sendable` on types that guard their own state with a lock or a one-shot flag: `UnixSocketConnection`, `Broadcaster`, `UserDefaultsWorktreeSortStore` and the notification `Receiver` inside `DistributedShowWindowChannel`. [measured: `grep -rn "@unchecked Sendable\|nonisolated(unsafe)" app/Sources` printed 5 sites on 2026-12-12; it printed 11 on 2026-12-08 and the review in #380 removed the rest.] Test fakes may also carry one.
- `nonisolated(unsafe)` on `UserDefaults` in `UserDefaultsFirstLaunchStore` (`App/Window/FirstLaunch.swift`), because `UserDefaults` is not marked `Sendable` in the SDK we build against [inferred]. It is the fifth of the 5 sites.

**Rule for new code:** an `@unchecked Sendable` or `nonisolated(unsafe)` needs a one-line comment saying what protects the state, and a reviewer must be able to check that claim. A new one without the comment is a review blocker (checklist item).

**Later. RECOMMENDATION.** (a) Keep the count above from growing: `UncheckedSendableTests` fails if a site has no comment above it or if the count goes over its cap (5; the history is in issue [#380](https://github.com/dills122/tadpole/issues/380)). Replace the lock-based ones with actors where the call sites already `await`. (b) Do not adopt typed throws, `~Copyable`, or the newest isolation features (for example `nonisolated(nonsending)`, `@concurrent`) until the toolchain pinning above exists and the owner agrees; they depend on the compiler version. [unverified: exact availability by toolchain.]

## 4. SwiftUI patterns on macOS

### State ownership

| Wrapper | Use it for | Our example |
|---|---|---|
| `@State` | state a view creates and owns; also how the app root owns its model | `@State private var model: AppModel` in `App/Main/TadpoleMenuBarMain.swift` |
| `@Observable` class (Observation) | shared model state; no `@Published` | all `*Model` types |
| `@Bindable` | a binding into an `@Observable` model's property | `@Bindable var table: WorktreeTableState` in `Worktrees/WorktreesTableView.swift` |
| `@Environment` | system values and values injected for a subtree | `\.colorScheme`, `\.openWindow`, `\.windowLifecycle` (`Popover/PopoverView.swift`) |
| `@FocusState` | which field has focus (section 5) | `searchFocused` in `WorktreesTableView.swift` |

[verified: [Observable](https://developer.apple.com/documentation/observation/observable) says to use the `@Observable` macro rather than conforming by hand; [Bindable](https://developer.apple.com/documentation/swiftui/bindable) is macOS 14.] The migration article from `ObservableObject` is at <https://developer.apple.com/documentation/swiftui/migrating-from-the-observable-object-protocol-to-the-observable-macro> [verified: page exists, read 2026-12-08].

**Do** mark properties a view must not react to with `@ObservationIgnored`, as `AppModel` does for its collaborators. **Do** make state `public private(set)` and change it only through methods (`ReposModel.presentation`). **Don't** use `ObservableObject` or `@Published` in new code; none exist in `app/Sources` [measured by grep].

### View models and presentation

Keep **three** things apart: the daemon's data (`Models.swift`), the words and numbers the screen shows (a `*Presentation` struct), and the SwiftUI view. The presentation type is pure: the same input gives the same words, so a text snapshot test can pin it. `StatusMapping` (`UI/StatusMapping.swift`) is the model of this: one function per daemon enum returns words, a symbol name, a tone and a style, and a test (`StatusMappingTests.testEveryCaseHasWordsAndNoneIsColourOnly`) fails if a status is colour alone.

**Don't** compute display text inside `body`. **Don't** let a view call the daemon; it asks its model.

### Identity, `ForEach` and `Table`

- `ForEach` and `Table` need stable identity. Use the daemon's id (a repository id, a worktree path), never an array index or a fresh `UUID()` per refresh, or selection and scroll position reset on every refresh. [inferred: standard SwiftUI behaviour; our rows are `Identifiable` by daemon id (`WorktreeTableRow.swift`).]
- `Table` provides vertical scrolling and, on macOS, horizontal scrolling when columns do not fit [verified: [Table](https://developer.apple.com/documentation/swiftui/table)]. Our worktrees table uses `TableColumn(..., sortUsing:)` with a comparator per column and a `selection:` binding (`WorktreesTableView.swift`).
- **Do** keep sort and filter as pure functions of the row array (`WorktreeTableQuery.swift`) so they are tested without a view, and persist only the sort (section 11).
- For small, fixed forms (Settings), use `Form`/`Grid` or plain stacks with `UISpacing` constants, not a `Table`. [inferred]

### View body purity and performance

- `body` is a pure function of state: no I/O, no `Task` started per evaluation, no date or random reads that change the result. Start work from `.task`, `.onAppear`, `.onChange`, or a model method.
- Keep `body` cheap: pass small value types in, split large views into small ones, and do sorting and filtering in the model or a pure type, not inline in `body`. [inferred]
- **Do** coalesce bursts before they reach the view (section 8). A burst of daemon events once caused a full re-read per event (`RefreshCoalescer` doc comment: 39 events in the first 30 s after a cold start [measured]).
- **Don't** put a `GeometryReader` or a layout-dependent decision where a fixed token will do. The popover once clipped its last row because its height depended on a line that wrapped after sizing; the fix reports the popover's own height and wraps every sentence ([ui-polish-1](../usability/ui-polish-1/README.md), defect 1). The original cause is [inferred] and the fix is [unverified] on a real Mac.

### Sheets, alerts and destructive actions

`UISheet.swift` is the one sheet shell: a spec of buttons, an Escape/Cancel shortcut, `.interactiveDismissDisabled()`, and destructive buttons that **never** answer Return:

```swift
// app/Sources/UI/UISheet.swift
case .cancel:   base.keyboardShortcut(.cancelAction)
case .primary:  if spec.answersReturn { base.buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction) }
                else { base.buttonStyle(.bordered) }
// .destructive: red, and never the Return key: a deleting button is pressed on purpose.
```

**Do** build every confirmation from `SheetButtonSpec` so these rules come for free, and give a destructive button an `accessibilityLabel` that says what it removes ("Remove worktree <path>"). **Don't** make a red button the default action. A modal sheet blocks the parent window in macOS [verified: [Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets)]; do not stack sheets.

### Toolbars

Toolbar items are AppKit chrome. They do not draw in offscreen tests (section 19), so they are checked by hand on a real Mac. The system adds an overflow menu itself when items no longer fit; do not add one [verified: [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars)]. Every toolbar button needs a text label or `.help`, and a keyboard route through a menu item.

## 5. Keyboard, focus and menu commands

**Rule: a key equivalent that deletes or removes anything is not allowed unless it cannot fire from a text field, from a non-removable row or from stale state. That design does not exist yet (issue #357), so there is none.**

The incident (PR #329 and issue #357): UI-10 added `⌘⌫` for Remove Worktree… and dropped it after three review rounds. `⌘⌫` is also a text-editing shortcut. A menu key equivalent is matched by the menu before the focused field sees it, and each guard added (dialog open, search field focused, row not removable, stale focus after a screen change) opened another case. The menu item now has no shortcut and is disabled unless a removable row is selected and no dialog is open:

```swift
// app/Sources/App/Window/AppShortcuts.swift
static let removeWorktreeTitle = "Remove Worktree…"   // no key equivalent on purpose
static func removeWorktreeEnabled(selectedRowRemovable: Bool, removeFlowOpen: Bool,
                                  cleanupSheetOpen: Bool, repoDialogOpen: Bool) -> Bool {
    selectedRowRemovable && !removeFlowOpen && !cleanupSheetOpen && !repoDialogOpen
}
```

The claim that the menu is matched before the text field is how the incident was reported in #357 [inferred: from the issue, not re-measured]. The general macOS rule that a menu command and a text-editing key can collide is why Apple's HIG says to use standard shortcuts only for their standard meanings [verified: [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards) exists; the exact sentence was not extracted, so treat the rule as [inferred]].

### Do

- **Do** declare shortcuts once, as values in a table (`AppShortcuts`), build the menu from it and test the table: no duplicates, none for force remove (`ShortcutTableTests`).
- **Do** use the standard ones for their standard meaning: `⌘,` Settings (`TadpoleCommands` replaces the `appSettings` group) [verified: [Settings HIG](https://developer.apple.com/design/human-interface-guidelines/settings) names Command-Comma], `⌘Q`, `⌘W`, `⌘F` for find, `⌘R` for refresh.
- **Do** disable a menu item when it cannot act (`.disabled(model.workspace.navigationLocked)`), rather than let it run and show an error.
- **Do** give `.keyboardShortcut(.cancelAction)` to Cancel and `.defaultAction` only to a safe primary button (`UISheet.swift`). [verified: [KeyboardShortcut](https://developer.apple.com/documentation/swiftui/keyboardshortcut), macOS 11.]

### `@FocusState` pitfalls

`@FocusState` describes where focus is in the scene; setting it moves focus, and the value resets to `nil`/`false` when focus leaves [verified: [FocusState](https://developer.apple.com/documentation/swiftui/focusstate)]. Our search field uses a counter instead of a Bool so the model can ask for focus repeatedly, even when the field already has it:

```swift
// Worktrees/WorktreesTableView.swift
@FocusState private var searchFocused: Bool
.onChange(of: table.searchFocusRequest) { _, _ in searchFocused = true }
// Worktrees/WorktreeTableState.swift
public func requestSearchFocus() { searchFocusRequest += 1 }
```

- **Do** drive focus from model state with a changing value, not a Bool you set to `true` when it may already be `true` (no change, no `onChange`). [inferred from the pattern above.]
- **Don't** read `@FocusState` to decide whether a destructive action is safe. It is stale after a screen change; the incident above is the example.
- `onKeyPress` runs only while the view has focus and returns `.handled` or `.ignored` [verified: [onKeyPress](https://developer.apple.com/documentation/swiftui/view/onkeypress(phases:action:))]. Prefer a menu command plus a table over `onKeyPress` for anything with an effect.
- Invisible measuring copies must be non-focusable: `BoundedScroll` disables its hidden copy so the keyboard cannot focus a field in it ([ui-polish-1](../usability/ui-polish-1/README.md), defect 2).

## 6. Windows, scenes, the menu bar and the Dock

### Scenes

The app has two scenes, in this order (`TadpoleMenuBarMain.swift`): the menu bar scene, then one main window. The window is a `Window` (a single, unique window), not a `WindowGroup`: a second "window" would be a second view of the same daemon state [verified: [Window](https://developer.apple.com/documentation/swiftui/window): "a scene that presents its content in a single, unique window"]. The window uses `.defaultSize` and `.windowResizability(.contentMinSize)` (`TadpoleMainWindowScene.swift`) [verified: [windowResizability](https://developer.apple.com/documentation/swiftui/windowresizability) page exists].

### Settings

**Decision (owner, 2026-12-08):** Settings is a **sidebar item** that `⌘,` selects, not a SwiftUI `Settings` scene ([app-ui.md](../design/app-ui.md), section 6 item 2). Keep it that way; do not add a second Settings scene. HIG: people expect `⌘,` for settings [verified: [Settings](https://developer.apple.com/design/human-interface-guidelines/settings)].

### Menu bar extra: `MenuBarExtra` or `NSStatusItem`

`MenuBarExtra` (macOS 13) renders a persistent control in the menu bar, and an app that has only that extra is terminated if the user removes it from the menu bar [verified: [MenuBarExtra](https://developer.apple.com/documentation/swiftui/menubarextra)]. Its styles include `.menu` (a pull-down menu) and `.window` [verified: [MenuBarExtraStyle](https://developer.apple.com/documentation/swiftui/menubarextrastyle)]. We use the window style for the summary popover (owner decision: popover, not a plain menu). **Recommendation:** stay with `MenuBarExtra`; drop to an `NSStatusItem` only for something it cannot do (for example a status-item badge) and only with an owner-approved item. [inferred]

Known limit: when the menu bar is full (notch overflow) the icon can be hidden and the app unreachable (issue #263). The fix is a second route to the window: a second launch, `--show-window`, and a reopen all ask the running copy to open its window (`ShowWindowRequests`, `DistributedShowWindowChannel`). **Don't** make the icon the only way in.

### Dock icon only while a window is open

The app is an agent app: `LSUIElement` is `true` in `Info.plist` [verified: [LSUIElement](https://developer.apple.com/documentation/bundleresources/information-property-list/lsuielement): "an agent app that runs in the background and doesn't appear in the Dock"], and `scripts/make-app-bundle.sh` writes it. While a window is open the app switches itself to a regular app (`setActivationPolicy(.regular)`) and back to `.accessory` on close (`WindowLifecycle`, behind an `ActivationControlling` protocol so tests never change the Dock of the machine they run on). Opening order that the code uses: regular policy, a short wait, the open call, then activate (`WindowLifecycle.present`); the order comes from one author's report for macOS 15 [unverified].

**Do** keep the activation change behind the protocol. **Don't** change the policy from a view.

**Window opened by `defaultLaunchBehavior`.** `Scene.defaultLaunchBehavior(_:)` is macOS 15 [verified, link in section 2]. Our scene does not use it; it closes an unwanted window in `windowAppeared` instead, because guarding it needed two scenes and the Swift 6.3 compiler failed on that shape (comment in `TadpoleMainWindowScene.swift`). This is [unverified] on a real Mac.

## 7. AppKit interop

**Rule:** stay in SwiftUI unless SwiftUI has no way to do it. Today `app/Sources` uses AppKit directly for: `NSApplication` activation (`WindowLifecycle`), `NSImage` for the menu bar template and brand marks (`BrandImages`), the `NSApplicationDelegateAdaptor` reopen hook, and `NSWindow` identification (`WindowObserver`). It has **three `NSViewRepresentable`s** [measured: grep on 2026-12-12]: `WindowObserver` (`App/Window/WindowObserver.swift`), `SidebarCollapseBehavior` (`App/Window/SidebarCollapseBehavior.swift`) and `PopoverScreenReader` (`App/Popover/PopoverView.swift`). They follow [ADR-8](#adr-8--appkit-bridges); swift-audit B3 (#729) fixed the one that held its window alive.

- **When to add one.** `NSViewRepresentable` wraps an AppKit view for SwiftUI; you write `makeNSView` and `updateNSView`, and need a `Coordinator` to send events back to SwiftUI [verified: [NSViewRepresentable](https://developer.apple.com/documentation/swiftui/nsviewrepresentable), macOS 10.15]. Reasons that justify it: a control SwiftUI lacks, text behaviour SwiftUI cannot do, or a measured performance need. A style preference does not.
- **Do** put AppKit behind a small protocol with a fake for tests (`ActivationControlling`, `NSAppActivation`).
- **Don't** reach for `NSApp.windows` to find "the" window. `WindowObserver` and `WindowLifecycle.isTadpoleWindow` track our own windows by identity.

## 8. The daemon client

The app talks to the daemon over a Unix domain socket with newline-delimited JSON-RPC. The daemon is the only source of truth about repositories; the app never reads Git or the registry itself (tenet 1), **with two named, read-only exceptions. The first (owner decision Q4, 2026-12-12, [S124](../sources.md)):** the Space screen's ignored-file scan runs in the app. `IgnoredScanner` (`Space/IgnoredScanner.swift`) starts `git ls-files --others --ignored --exclude-standard` on one worktree and walks the directories it names to measure them. It only reads, it changes nothing, and it runs only when the person asks for a scan. It stays until the daemon offers an equivalent; **moving it to the daemon is a post-MVP candidate** (gate work with a contract change request), not part of the current work. The second (owner decision 2026-12-24, [S142](../sources.md)): to keep a finished scan only for the checkout it walked, the app does `lstat` on that checkout's folder and its `.git` (`CheckoutStamp`, `Space/SpaceModel.swift`), off the main actor through `BlockingWork`. It does so only for Space scans the person asked for: at the start and end of a scan, and to check a retained result when Space is shown again or refreshed while on screen, never for a hidden window or a screen behind another section. The inode number and birth time stay in memory: nothing is read from contents, walked, logged, saved or sent. A checkout that cannot be read is shown on the current screen and not retained. A new in-app read of Git or of the disk is not covered by these exceptions: it needs the owner's decision. Both are recorded in [architecture 10](../architecture/10-app.md).

### Connection model (`Client/DaemonClient.swift`, `UnixSocketConnection.swift`)

- `DaemonClient` is an `actor`. `start()` runs a connect loop: connect, handshake with `diagnostics.status`, subscribe to every event topic, pump messages, and on loss back off and retry. It never gives up until `stop()`. A call made while down throws `ClientError.notConnected` at once.
- State and events are `AsyncStream`s (`stateUpdates()`, `eventUpdates()`); `state` is readable without awaiting (`nonisolated`).
- Reads happen on a dedicated thread (`tadpole.socket.reader`) doing blocking POSIX reads and yielding lines to an `AsyncStream<Data>`. A line over 16 MiB ends the connection (`maxLineBytes`); the daemon never sends one.

### Timeouts and cancelling

Every request has a timeout (`requestTimeout`, default 10 s). **Cancelling the calling `Task` does not cancel the daemon call:** `rawCall` waits on a checked continuation with no cancellation handler [measured by the report: 0 occurrences of `withTaskCancellationHandler` in `Client/`], so a cancelled read holds its pending slot until the timeout. A model therefore never relies on `Task.cancel()` for correctness; it checks its `NewestAnswer` ticket ([ADR-2](#adr-2--reads-newest-answer-wins-and-one-load-state-contract)). Mutating calls must never become cancellable: "cancelled" must not read as "did not happen". The call stores a `CheckedContinuation` in `pending[id]` and starts a sleeper that calls `expire(id)`. When the peer closes, `readerEnded` fails every pending call with `connectionLost` at once rather than waiting for the timeout.

### Why one slow call must not block others

Because the client is an actor, an `await` inside `rawCall` releases the actor; the next call can send its request while the first waits for its reply. Replies are matched to requests by `id` (`receive`), not by order. **Don't** add a lock or a serial queue around `call`; that would let one slow answer hold up the rest. **Don't** make the request timeout longer to "fix" a slow method; shorten what the method does. [inferred from the code above; there is no test that two slow calls overlap, so add one if this area changes.]

### Backpressure and coalescing

The socket's line stream is `.unbounded` (`UnixSocketConnection`), so a slow consumer grows memory; the fan-out to listeners is bounded: each event stream keeps the newest 256 events, and a stream that overflowed is handed a `resync` marker so the model reads everything again (`Broadcaster.events()`, swift-audit B2, #728). **Mitigation in place:** notifications are only hints. A model never applies an event; it refetches. A burst of hints becomes few reads through `RefreshCoalescer`: the first hint runs at once, hints during the read or its window collapse into one more run after `delay`, and the last hint is never lost. `AppModel.start()` and `ReposModel` use it. **RECOMMENDATION:** if a model ever needs the event contents, use a bounded buffer (`.bufferingNewest`) and say what is dropped. [inferred]

### Limits the app promises

What the app is meant to handle, so a feature does not quietly assume more. These are promises about the app, not measurements of its limits.

| Limit | Promise | Why that number |
|---|---|---|
| **Worktrees per repository** | **5,000** (owner decision Q5, 2026-12-12, [S124](../sources.md)). Above it the app is not promised to stay smooth or even to fit in one reply. | The owner's choice of what to support. For context, not as a promise: `UILongList` scrolled flat at 10,000 rows in the long-list spike [measured, spike LIST-SCROLL, #697]; one reply line is capped at 16 MiB (`maxLineBytes`), about 20,900 rows at roughly 800 bytes a row [inferred: arithmetic from the report's row-size estimate]; and the line reader rescans its buffer for each chunk, so a very large single reply costs quadratic time (8 MiB: 1.75 s in a release-build copy of the loop [measured by the report]). WP5 fixes the framing. |
| **Space scans and the window** | A scan the person started **keeps running while the window is hidden** (owner decision Q6) and **stops when the Space screen is discarded** (switching repository or closing the section; `WindowWorkspace` calls `space?.stopScans()`, swift-audit B1, #727). | Hiding is not leaving; discarding is. A hidden window must not throw away minutes of scanning, and a discarded screen must not scan for nobody. The code already behaves so [inferred: read on 2026-12-12]: `WindowWorkspace.setVisible(false)` calls `SpaceModel.stop()`, which ends the event task and the polls and leaves running scans alone; `closeRepoScreens()` calls `stopScans()`. |
| **Cached data** | One repository at a time per screen; nothing is kept across launches. | Keeps memory flat (`Space`, `Worktrees`, `Cleanup` models free after `stop()` [measured by three reviewers]). |
| **Event buffer** | 256 events per listener, then a resync. | `Broadcaster.events()` (B2). |
| **Request time** | 10 s for a read, 300 s for a removal. | `DaemonClient` timeouts. |

### Cached first paint

A screen shows the previous presentation while a refresh runs and keeps it if the refresh fails (`ReposModel.loadError` doc comment: "The previous presentation stays on screen"). **Do** keep that: never blank a screen because one read failed. The popover and window show the cached state first and the banner says the service is not reachable ([`ConnectionBanner.swift`](../../app/Sources/App/ConnectionBanner.swift)).

### Rules for a new method

1. Add it to `DaemonClient+Methods.swift` as a typed function over `call(_:_:as:)`; add the models to `Models.swift`.
2. The model must decode the shared golden files in `api/golden/` (`TadpoleAPITests/GoldenDecodingTests.swift`). `api/schema.json` and `api/golden/*` are frozen (charter section 4): a Swift change never edits them.
3. Decode errors report the **type and coding path only, never the message content** (`DaemonClient.describe`).
4. **Unknown values from a newer daemon.** Decide the enum's group under [ADR-1](#adr-1--wire-compatibility): an advisory enum gets `unrecognized(String)`, a safety-bearing one stays strict, and a new response field is optional. Add the cross-version fixture pair (`WireCompatibilityTests`).
5. **Typed methods equal the schema.** `MethodContractTests` (`Tests/TadpoleAPITests`) fails if the methods the client calls differ from the frozen schema's `x-methods` in either direction.

## 9. Errors and user-facing text

**Rule:** a person never sees an error code, a type name or Swift's `"\(error)"`. They see what happened, what it means, and what to do (tenet 8). `ClientError.description` ("daemon error unsupported_version: ...") is for logs and tests, not for the screen.

- **Do** model refusals as typed values and map them to words in one place (`StatusMapping`, `CoverageExplanation`, `SettingsPresentation`). Example of good copy: `"The Tadpole shim is first on this app's PATH (\(dir))."` and the caveat line under it, "This app checks its own PATH. A terminal or an agent program can have a different one." (`Settings/SettingsPresentation.swift`).
- **Do** say what is unknown. `AppModel.coverage` is `nil` until the daemon has answered "so nothing is claimed without data".
- **Do** keep the previous good data on screen when a read fails (section 8).
- **The raw-error gap found on 2026-12-08 is closed** [measured: `grep -rn '"\\(error)"' app/Sources` printed nothing on 2026-12-12]. `Repos`, `Space`, `Worktrees`, `Cleanup` and `Settings` models all store `RepoActionWording.failure(error)` (`Repos/RepoActions.swift`) in `loadError` and keep `RepoActionWording.developerDetails(error)` for the Details control (issue [#378](https://github.com/dills122/tadpole/issues/378)). **Don't** reopen the gap: a new model uses the same mapper. What is still open is *how a failed first load is drawn*: at least four different ways [reviewers, confirmed in part by the round-2 report] ([ADR-2](#adr-2--reads-newest-answer-wins-and-one-load-state-contract), issue #723).

## 10. Logging

**Current state [measured: `grep -rn "AppLog\." app/Sources` printed 3 call sites on 2026-12-12; on 2026-12-08 there was no logging at all]:** `AppLog` (`Client/AppLog.swift`) holds two `Logger`s (categories `daemon` and `cleanup`) and `AppLog.kind(error)`, which records only the error's *type name*. The three call sites log a failed status refresh, a failed worktree lookup and a failed idle-days read. Because `kind` is the type, every client failure reads `ClientError`; connection changes and handshake failures are not logged at all [measured by the round-2 report]. Closing that is part of WP1 (a closed set of failure categories, never daemon text).

**Rules** for logging (some are already followed by `AppLog`):

- Use `Logger(subsystem: "io.github.dills122.tadpole", category: "<area>")`, through `AppLog`. `Logger` is macOS 11+ and gives each message a level [verified: [Logger](https://developer.apple.com/documentation/os/logger)]. The subsystem is the bundle id from `make-app-bundle.sh`.
- Interpolated strings and objects are **redacted by default**; mark a value public only when it holds nothing private, and use a hashed form when you need to correlate [verified: [Logger](https://developer.apple.com/documentation/os/logger), [OSLogPrivacy](https://developer.apple.com/documentation/os/oslogprivacy)]. For this project **a repository path, a branch name and a worktree path are private**: never log them with `.public` (tenet 15; the charter's data rules).
- Never log message content from the daemon (matches `DaemonClient.describe`: type and coding path only). Never log secrets or environment.
- Logging is local to the Mac; it is not telemetry and must not become a network call (tenet 10).

## 11. Persistence

| What | Where | Rule |
|---|---|---|
| Tiny UI choices (sort order, "first launch decided") | `UserDefaults`, key prefix `tadpole.` | Read and write behind a protocol with an in-memory twin (`WorktreeSortStore`/`MemoryWorktreeSortStore`, `FirstLaunchStore`). |
| Everything about repositories, worktrees, settings that the daemon owns | the daemon's registry, over RPC | The app never keeps its own copy as truth. |
| Files | none today | If one is ever needed, use `~/Library/Application Support/Tadpole`, not the repository and not `~/.tadpole` (that is the programs' folder, [install design](../design/install-and-setup.md)). [RECOMMENDATION] |

**Do** use a key constant (`"tadpole.worktrees.sort"`, `"tadpole.firstLaunchWindowDecided"`). **Don't** store paths of the owner's repositories in `UserDefaults`. **Don't** let a test write the real `UserDefaults.standard`; tests pass a `UserDefaults(suiteName:)` or the memory store. [inferred]

## 12. Resources and bundles

**Rule: look in `Bundle.main.resourceURL` first, and touch `Bundle.module` only if that misses.**

The incident [inferred: from the comments in `BrandImages.swift` and `scripts/make-app-bundle.sh`; no issue number is in the repository]: SwiftPM's generated `Bundle.module` looks for the resource bundle next to the executable (inside a `.app`, the app root, where `codesign` allows no loose content) and then at the absolute build path baked in at compile time, and calls `fatalError` if both miss. A packaged `Tadpole.app` therefore **crashed on launch** when it loaded brand images. The fix:

```swift
// app/Sources/App/BrandImages.swift
static func appResourceBundle(resourceURL: URL? = Bundle.main.resourceURL) -> Bundle? {
    guard let url = resourceURL?.appendingPathComponent("\(resourceBundleName).bundle", isDirectory: true)
    else { return nil }
    return Bundle(url: url)
}
private static func load(_ name: String, points: CGFloat) -> NSImage? {
    let resources = appResourceBundle() ?? Bundle.module   // Bundle.module only on a miss (swift run, tests)
    ...
}
```

`Bundle.main.resourceURL` is the app's `Contents/Resources` [verified: [resourceURL](https://developer.apple.com/documentation/foundation/bundle/resourceurl) page exists; that it is `Contents/Resources` for a macOS app is [inferred: standard bundle layout]]. `make-app-bundle.sh` copies `Tadpole_TadpoleApp.bundle` into it.

- **Do** use plain PNGs with `.process("Resources")`, not an asset catalog: `swift build` copies an `.xcassets` folder without compiling it, so `Image("name", bundle: .module)` finds nothing outside an Xcode build (comment in `Package.swift` and `BrandImages.swift`). [inferred: our own measurement in those comments.] SwiftPM's resource documentation is at <https://developer.apple.com/documentation/xcode/bundling-resources-with-a-swift-package> [verified: page exists; it does not discuss the packaged-app case].
- **Do** make every lookup optional with a fallback (an SF Symbol), so a missing resource never leaves a blank slot or a crash.
- **Do** test both paths (`BrandImagesTests`).
- **Don't** reference `Bundle.module` anywhere new without the `Bundle.main` check in front of it.

## 13. Localization readiness

The app is English only today and the owner has not asked for more. **RECOMMENDATION:** stay ready without building it.

- Put user-facing sentences in the presentation layer (they already are), not inside views, so extraction later touches few files.
- Build sentences from whole strings, not by concatenating fragments, and use `String(localized:)` or `LocalizedStringKey` when the first translation is scheduled. [inferred]
- Format numbers, bytes and dates through formatters (`ByteFormat.swift`, `TimestampFormat.swift`), never by hand, so units and separators follow the person's locale. [inferred]
- Don't bake English plurals into code paths that need counts; keep a helper per phrase.

## 14. Appearance

- **Colours:** use semantic and system colours so light, dark, Increase Contrast and accent changes just work [verified: [Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode): semantic colours "automatically adapt to the current appearance"]. The tone vocabulary in `StatusMapping` maps to system colours; brand colours are never used for text (design 4.9). The owner kept the system accent (decision 5, [brief](../brief.md)).
- **Colour is never the only cue** [verified: [Color](https://developer.apple.com/design/human-interface-guidelines/color): "Avoid relying solely on color..."]. Words always, plus a symbol for any colour. Also read `accessibilityDifferentiateWithoutColor` where a symbol is the only difference [verified: [accessibilityDifferentiateWithoutColor](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilitydifferentiatewithoutcolor)].
- **Type:** use `UIType` roles, which are SwiftUI text styles, so the system font and weight follow the platform (`UI/Tokens.swift`). A test over all of `app/Sources` rejects `.caption`, `.caption2`, `.footnote`, fixed point sizes and raw text styles (`TokensTests`, `PolishLayoutTests`). **macOS has no Dynamic Type slider like iOS** [inferred: macOS text size is set per app or by the user in Accessibility settings for some system UI; we do not claim to scale]. We therefore do not promise text scaling; we keep a readable floor (11 pt, `UIType.floorSize`) and make layouts wrap, not clip.
- **Spacing and shapes:** `UISpacing` on a 4 pt grid; `UIShape` for radii and hit targets (minimum 20 pt, default 28 pt).
- **Red is for errors only.** An informational count is secondary text; "Not covered" is an orange chip with a symbol (ui-polish-1, defect 6).
- **Hover, pressed and pointing hand** belong to clickable rows (`UIRowButtonStyle`); a non-clickable line has none.
- **Motion:** read `accessibilityReduceMotion` and avoid large animations when it is true [verified: [accessibilityReduceMotion](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityreducemotion)]. Nothing disappears by itself: a result or error stays until the person dismisses it.

## 15. Human Interface Guidelines for macOS

The Apple guidelines are the tie-breaker when our design note is silent. Pages read on 2026-12-08: [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars), [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars), [Menus](https://developer.apple.com/design/human-interface-guidelines/menus), [The menu bar](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar), [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards), [Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets), [Undo and redo](https://developer.apple.com/design/human-interface-guidelines/undo-and-redo), [Windows](https://developer.apple.com/design/human-interface-guidelines/windows), [Settings](https://developer.apple.com/design/human-interface-guidelines/settings), [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts), [Writing](https://developer.apple.com/design/human-interface-guidelines/writing), [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility), [Privacy](https://developer.apple.com/design/human-interface-guidelines/privacy).

What we apply, and what the page said where I extracted a sentence:

| Area | Our practice | Source |
|---|---|---|
| Sidebar | The sidebar is the app's top-level navigation; in macOS include Show/Hide Sidebar in the View menu and do not hide it by default so it stays discoverable. We show it by default. **We do not yet have a View-menu Show/Hide Sidebar item [inferred: not found in `TadpoleCommands`]; recommendation: add it.** | [verified: [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars)] |
| Tables | Sortable, resizable columns; selection; context menu; text inside cells wraps or truncates only for paths and names. | [inferred; the HIG Tables page returned 404 for the URL pattern we tried, so no HIG claim is made] |
| Sheets | Modal in macOS; keep them short and single-purpose; consider a window for a self-contained task. | [verified: [Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets)] |
| Toolbars | System overflow is automatic; do not add your own overflow. | [verified: [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars)] |
| Menus and keyboard | Every command is reachable from a menu; shortcuts follow standard meanings (section 5). | [inferred; see section 5] |
| Undo | Undo and redo help people explore safely. **Our removal is not undoable**, so it needs a dry run and a typed confirmation instead (tenets 3 and 4). Say so in the sheet. | [verified: [Undo and redo](https://developer.apple.com/design/human-interface-guidelines/undo-and-redo): reverse many types of actions] |
| Accessibility labels and VoiceOver | Every control has a label; images that only decorate are hidden from VoiceOver (`.accessibilityHidden(true)` on symbols next to words). | [verified: [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility)] |
| Contrast | Minimum 4.5:1 for text up to 17 pt, 3:1 for 18 pt or bold; provide higher contrast when Increase Contrast is on. We rely on system colours; **we have not measured our contrast ratios** (ui-10 says so). | [verified: [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) table] |
| Reduce motion | Section 14. | [verified: [accessibilityReduceMotion](https://developer.apple.com/documentation/swiftui/environmentvalues/accessibilityreducemotion)] |
| Privacy prompts | If the app ever asks for a permission, the purpose string is one brief, specific sentence in sentence case. We ask for none today [inferred]. | [verified: [Privacy](https://developer.apple.com/design/human-interface-guidelines/privacy)] |

HIG note: some pages describe the newest "Liquid Glass" materials. Our minimum is macOS 14, so do not adopt a material that needs a newer system without an `#available` fallback. [inferred]

## 16. Accessibility checklist

Run this on every UI PR (it is repeated, shorter, in the [review checklist](review-checklist.md)). It mirrors [docs/usability/ui-10](../usability/ui-10/README.md), which maps each automatable item to its test and holds the written manual script.

1. Every button, toggle and row action has a text label VoiceOver can read. Icon-only buttons have `.accessibilityLabel` and `.help`.
2. Decorative images and symbols next to words are `accessibilityHidden(true)`. A group that reads as one thing uses `accessibilityElement(children: .combine)` (see `ReposView.swift`).
3. A destructive button says what it removes ("Remove worktree <path>").
4. Everything works with the keyboard only (Full Keyboard Access on): Tab order follows reading order, the focus ring is visible, Escape cancels, Return never confirms a destructive step.
5. No status is colour alone (a test enforces it for chips).
6. Text uses `UIType` roles; nothing below the 11 pt floor.
7. Hit targets are at least 20 pt, default 28 pt.
8. Light, dark and Increase Contrast checked; Reduce Motion respected.
9. A truncated or wrapped text keeps its full meaning (path and names may truncate in the middle; sentences wrap).
10. VoiceOver reading order of a new screen was tried by a person. **A worker cannot do this**; say so in the PR ("[unverified] on a real Mac") and add the step to the owner's click-check script.

## 17. Signing, notarization and sandboxing

The alpha is one **signed and notarized app download**, Developer ID, outside the Mac App Store (owner decision, 2026-12-08, [brief](../brief.md); [install design](../design/install-and-setup.md); [owner checklist](../release/owner-signing-checklist.md)). Signing and publishing are **human-only** steps (charter section 10); a worker never does them.

- **Notarization** is required for Developer ID software built after June 1, 2019, for macOS 10.15 and later; requirements include a Developer ID certificate (not ad hoc, not a development certificate), the **Hardened Runtime** for the app and command-line targets, and a **secure timestamp** [verified: [Notarizing macOS software before distribution](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)].
- **Hardened Runtime** restricts capabilities (for example loading third-party frameworks) and protected resources; an app that needs an exception adds a specific entitlement [verified: [Configuring the hardened runtime](https://developer.apple.com/documentation/xcode/configuring-the-hardened-runtime)]. **Rule:** add no entitlement without the owner's approval and a one-line reason in the PR; start with none. We ship no plug-ins and load no third-party frameworks [inferred], so none should be needed.
- **Sandbox.** App Sandbox is not used. The app needs to talk to a Unix socket in the user's home and read repository folders chosen by the user; this is a **Developer ID app, not an App Store app**, so the sandbox is optional [inferred]. **Open question for the owner** (not decided anywhere): whether to sandbox the app and leave the daemon and shim unsandboxed. Until decided, write nothing that assumes a sandbox container.
- **Today's builds** are ad hoc signed (`codesign --sign -`) by `scripts/make-app-bundle.sh` and run only on the Mac that built them ("THIS IS NOT A RELEASE", comment in the script).
- **Bundled programs** (daemon, CLI, shim in `Contents/Helpers`) are signed as part of the same release; a program copied to `~/.tadpole/bin` keeps its signature ([install design](../design/install-and-setup.md)).
- **Don't** commit a certificate, key, profile or secret. The release workflow reads them from the owner's secrets (tenet 15).

## 18. Login items, launchd and the minimal PATH

**What we do.** Two launchd user agents, both opt-in: the service (`io.github.dills122.tadpole.service`, runs the daemon) and the app login item (`io.github.dills122.tadpole.app`, `open -a` once per login, no KeepAlive). Both are plists in `~/Library/LaunchAgents` written by `tadpole service install` and `tadpole app install-login`; removing them is `uninstall` of the same command (tenet 4). The Settings switch "Start Tadpole at login" runs `tadpole app install-login` through `CLILoginItem` (`Settings/LoginItem.swift`) and does nothing until the person flips it.

**`SMAppService` is the Apple route.** It registers login items, launch agents and launch daemons that live inside the app bundle, for macOS 13 and later [verified: [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice)]. For an agent, the plist must be in the calling app's `Contents/Library/LaunchAgents` [verified: [agent(plistName:)](https://developer.apple.com/documentation/servicemanagement/smappservice/agent(plistname:))]. The code has a wrapper, `ServiceManagementLaunchAgentRegistrar` (`Client/ServiceManagementRegistrar.swift`), but until packaging ships such a plist, `status()` reports `.notFound` and the app uses the plist-in-`~/Library/LaunchAgents` route. The install design chose to copy programs to `~/.tadpole/bin` so the agent does not point into a replaceable bundle (issue #341). **RECOMMENDATION:** keep the plist route for the alpha; revisit `SMAppService` when the app is the only thing installed. The owner decides.

**The minimal PATH.** A program started by launchd (a login item, an agent, a daemon) does **not** read shell startup files, so it runs with a minimal `PATH`. Our service plist sets one explicitly: `/usr/bin:/bin:/usr/sbin:/sbin` (`crates/cli/src/launchd.rs`, `service_plist`). Apple's `launchd.plist(5)` documents `EnvironmentVariables` as "additional environmental variables" but **does not state a default `PATH` value** [verified: man page text read 2026-12-08 at <https://keith.github.io/xcode-man-pages/launchd.plist.5.html>; the default value itself is [unverified] here and rests on our own plist and community reports].

**The incident (false "no shim" warning).** `PathShimProbe` (`Settings/ShimProbe.swift`) asks "is a Tadpole shim first on PATH?" by reading **this app's own `PATH`**. An app started from the Dock or by launchd has the minimal PATH, so the probe could say "No Tadpole shim was found" while the user's terminal and agents were fine. The code comment says so, and the words under the result now say "This app checks its own PATH. A terminal or an agent program can have a different one." The same root cause explains why apps started by the Dock or launchd run the real `git` and show as `missed` in `tadpole coverage` ([install design, sections 3 and 8](../design/install-and-setup.md)). [inferred: the incident is described in the task that requested this guide; the repository records the cause in those comments and design lines, not in an issue.]

- **Do** treat the app's own environment as unrelated to the user's shell. Say whose PATH was read in the words.
- **Do** put the environment a launchd job needs in its plist, and give absolute paths to programs.
- **Don't** infer the user's shell setup from `ProcessInfo.processInfo.environment`. **RECOMMENDATION:** a probe that must know the user's PATH asks the CLI (`tadpole doctor`) rather than guessing in the app.

## 19. Testing

Run: `swift test` in `app/` (one command inside `scripts/check.sh swift`; `scripts/check.sh fast` is the PR gate, [CONTRIBUTING](../../CONTRIBUTING.md)). The package uses **XCTest** [measured: `import XCTest` in every test file]. At the time of writing the suite had **1,308 tests, 8 skipped, 0 failures** [measured: `scripts/check.sh fast` on swift-arch WP6's head, 2026-12-12; 1,277 on B3 #729's head per its PR body]; it was about 620 on 2026-12-08 (PR #355). The suite runs only after merge (section 20), so run it yourself before you open a PR.

### What a good test looks like here

- **Model tests with fakes.** A screen model takes a source and a performer protocol; the test passes a fake (`Tests/TadpoleSettingsTests/Support.swift`, `FakeLoginItem`). The model's rules (what is enabled, what is sent after confirm) are asserted without a view.
- **Pure presentation tests and text snapshots.** `ReposSnapshotTests` compares a presentation's text to a file in `Snapshots/`. A changed sentence changes the file in the same PR, on purpose (UI-8 changed copy deliberately and never deleted a test).
- **Golden decoding** of the shared API files (`GoldenDecodingTests`) so the Swift models and the daemon agree.
- **A real daemon, in a sandbox.** `RealDaemon` (`Tests/TadpoleClientTests/RealDaemon.swift`) runs the real `tadpoled` as a child on a temp socket, temp registry and **temp HOME**, and skips with a reason if the binary is missing rather than passing without running.
- **Guard tests** read the test sources to make sure nobody constructs `CLILoginItem` or `ServiceManagementLaunchAgentRegistrar` (tenet 15). Others read the sources for a rule: `UncheckedSendableTests` (every escape hatch is commented and the count is capped), `MethodContractTests` (the client's methods equal the schema's `x-methods`), and the token and layout scans.
- **Lifetime tests** (`TadpoleTestSupport/Lifetime.swift`, [ADR-3](#adr-3--model-lifetime-owner-pause-dispose-and-a-safety-net)). A model that is freed has not necessarily stopped, so the check has two halves. `assertFreed(_:streams:build:use:)` builds the object, uses it, drops it, and checks that it was freed **and** that every `TrackedStream` it was handed ended (its consumer let go). `HeapProbe.assertSteady` runs a start-and-stop cycle many times and fails if the malloc heap grows by more than a small allowance per cycle. Neither reads a clock: a wait is a count of `Task.yield()` turns. Examples: `ReposLifetimeTests`, `SpaceLifetimeTests`, `CleanupLifetimeTests`; the kit's own tests (`LifetimeKitTests`) check that it fails when it should. **Do** give each new model, window root and `NSViewRepresentable` an `assertFreed` test. Test both paths: `use: { $0.stop() }` for the explicit end, and no `use` at all for the `ScreenFeed` backstop (a model dropped without `stop()` must still end its subscription).

### Time: no wall-clock sleeps

**Rule:** a test never waits for time to pass and never asserts on elapsed time. Anything with a delay takes an injected sleeper or clock.

The incident (#354, fixed by #355): `RefreshCoalescerTests.testABurstBecomesTheFirstRunAndOneMore` counted reads over real sleeps (a 60 ms read, 1 ms between hints, a 20 ms window) and failed on a loaded macOS runner with "4 > 3". The fix gave the coalescer a `Sleeper` parameter and rewrote the test around a manual sleeper and a read gate:

```swift
// app/Sources/Client/RefreshCoalescer.swift
public typealias Sleeper = @MainActor (Duration) async -> Void
public init(delay: Duration = .milliseconds(150),
            sleeper: @escaping Sleeper = { try? await Task.sleep(for: $0) },
            action: @escaping @MainActor () async -> Void)
```

The same pattern: `WindowLifecycle` takes `now: () -> ContinuousClock.Instant`; `ReposModel.refreshSleeper` is `internal` for tests. [measured: `grep -rn "Task.sleep\|Date()" app/Tests | wc -l` printed 51 on 2026-12-08, so some timing-based tests may remain; PR #355 reports the Worktrees and Space model tests wait on conditions. A cleanup issue is a RECOMMENDATION, not part of this PR.]

### Offscreen rendering and its limits

Render tests (`UIPolishRenderTests`, `*ViewRenderTests`, `MainWindowRenderTests`) draw a SwiftUI view offscreen (`ImageRenderer` or an offscreen `NSHostingView`) to catch layout bugs (clipping, wrapping) and to produce pictures for review ([app-ui.md](../design/app-ui.md), test approach). `ImageRenderer` is macOS 13+ [verified: [ImageRenderer](https://developer.apple.com/documentation/swiftui/imagerenderer)]. **They cannot see:**

- **The window sidebar and toolbar** (AppKit chrome): the sidebar draws as a white or black block in window pictures (ui-polish-1, "What could not be seen"). Do not conclude anything about the sidebar from a picture.
- The popover's own frame and material, hover and pressed states, the pointing hand, focus rings, a button in the key state (an inactive offscreen window draws it grey), Increase Contrast, Reduce Transparency, larger text.

So: a render test proves layout in a controlled case; it never proves "looks right on a Mac". Say "[unverified] on a real Mac" and add a step to the owner's click-check ([ui-1-click-check.md](../usability/ui-1-click-check.md)).

**Picture review practice:** commit pictures only under `docs/usability/<item>/` with the README that says what each shows, in light and dark; use made-up names and paths (the polish harness uses a throwaway shim directory so no machine path is drawn); view them yourself before claiming a layout is fixed.

### Never touch the real machine

No test touches the owner's real `HOME`, the live daemon socket, the login items, the Dock activation policy, or real repositories. Use a temp directory (`scripts/lib-safe-tmp.sh` for shell, `NSTemporaryDirectory()` for Swift), a fake performer, and `ActivationControlling` fakes. A test that needs the real thing is a script the owner runs, not a unit test.

## 20. Build and CI

- Local gate: `scripts/check.sh fast` before a PR; `swift build` and `swift test` in `app/` for Swift-only work. Say what it printed (CONTRIBUTING).
- macOS runners are scarce. A PR runs only cheap Linux checks; the macOS `rust` and `swift` jobs run on `main`, nightly, and on a PR labelled `run-mac` ([ci.md](../ci.md)). **Do not** add a CI job, change a workflow, or "fix" a red test you did not touch; report a flake and ask for a re-run (common brief, rule 4). The one approved workflow change is the release workflow, by owner decision.
- A Swift-only change that cannot be checked on Linux is listed in the PR as "macOS suite runs on main".
- Run each heavy suite at most once, at the end. Hard timeouts on anything you start.
- **The Swift warnings ratchet** (owner decision Q7, swift-arch WP6). `scripts/check.sh swift` (and so `fast` and `all`) touches the files in `app/Sources` before it builds, so the compiler prints every warning again (an up-to-date build prints none), and counts the distinct `file:line:col` **warning sites in `app/Sources`**. The count may only go down: a build with more sites than `SWIFT_WARNING_BASELINE` (`scripts/lib-swift-warnings.sh`) fails. **Do** fix a warning you cause. **Do** lower the baseline in the same change when you fix one. **Don't** raise it to make a build pass. Warnings in a dependency and in test targets are not counted. The baseline started at **9 sites** [measured on a clean build, Apple Swift 6.3.3, 2026-12-12: the `UILongList ==` isolation warning (4 sites, fixed by making `Row` and `UIListRowContext` `Sendable`), two "trailing closure is confusable" in `SingleInstance.swift`, one deprecated `.function` key modifier in `UILongList.swift`, and two "converting non-Sendable function value" in `CleanupView.swift` and `SpaceView.swift`] and fell to **5** after the equality fix. [#712](https://github.com/dills122/tadpole/issues/712) lowered the baseline to **2** by fixing the modifier and the two callbacks. Both remaining sites are in `SingleInstance.swift`. The ratchet's own cases live in `scripts/test-ci-tiers.sh`, which an existing CI job (`changes`) already runs; it adds no CI job. The macOS suite itself still runs only after merge, so the ratchet is a local gate: say what it printed in the PR.
- **Which PRs get a macOS run (Q7, a proposal for the owner).** Today a pull request runs the Swift suite only with the `run-mac` label. The owner said yes to running it automatically for pull requests that touch `app/Sources/Client` (the connection) and `app/Sources/App/Window` (the window workspace). That needs a change to `.github/workflows/ci.yml`, which a worker does not make; the exact diff is in the pull request of swift-arch WP6 for the owner to apply. Until then the orchestrator adds `run-mac` by hand to such a PR.
- **Scroll frame budgets (Q8).** Run `scripts/check.sh scroll` manually before release on a Mac, as described in the [release guide](../release.md#per-release). It sets `TADPOLE_SCROLL_BUDGETS=1` for a release test build. The CPU limits live in `ScrollBudget` (`TadpoleTestSupport/ScrollCostProbe.swift`). The owner kept timing out of CI. Nightly checks remain a proposal.

## 21. Dependencies

**Policy: prefer none.** `app/Package.swift` has **one** external package: **Sparkle, pinned to exactly 2.10.1**, the update client, used only by `TadpoleApp` (owner decision 2026-12-09, [updates design](../design/updates.md)). `scripts/audit-no-network.sh` and `scripts/make-sbom.sh` fail on any other package or version, so a bump is a deliberate edit of `scripts/lib-sparkle.sh` and `Package.swift` together [measured: `dependencies:` entry read on 2026-12-12]. Everything else is Apple frameworks (SwiftUI, AppKit, Foundation, Observation, ServiceManagement). Round 2 adds no dependency: no state framework, no DI container.

To add one (needs the owner's approval, because it adds supply-chain risk and a build input):

1. Say what it does that Apple's frameworks and 50 lines of ours cannot.
2. Check licence compatibility with Apache-2.0 and the NOTICE file.
3. Check maintenance (last release, open issues), size, and what it pulls in.
4. Pin an exact version or revision in `Package.resolved`, and commit the lockfile.
5. Confirm it builds offline and without a network step in CI, and does not phone home (tenet 10).
6. Add it behind a protocol so it can be removed.

No network installs by a worker ever (common brief, rule 7).

## 22. Code style and formatting

The repository has **no SwiftLint or swift-format configuration and CI runs none** [measured: no such files, none called by `scripts/check.sh`]. **RECOMMENDATION only; do not add tooling to CI.** If the owner wants it later, start with `swift-format` (Apple's) in lint mode and a small config, applied to new files first.

What the code already does, and new code follows:

- Four-space indentation, lines up to roughly 120 characters, trailing closures where the call reads like a sentence.
- Doc comments (`///`) on every public type and method, written in plain words and saying **why**. Many comments carry evidence labels ([unverified], [inferred]) and cite the design note section (`docs/design/app-ui.md 4.8`).
- One main type per file, named for the type; screen files grouped by area (section 1). Tests mirror the source name.
- `public` only where another target needs it; `internal` by default; `private` for helpers.
- `final` on classes. `struct` and `enum` for values. No force unwraps (`!`) or `try!` in app code; use `guard let` with a plain-words fallback. [inferred: not enforced by a tool.]
- No emojis, no jargon in user-visible strings.
- Comments describe the current state, not the history. History belongs in the PR and the brief.

## 23. Pitfalls we hit

Each row is a real incident with where it is recorded. Read it before the topic.

| # | What went wrong | Rule it taught | Where |
|---|---|---|---|
| 1 | `⌘⌫` for Remove Worktree… collided with text editing; each guard opened a new edge case; shortcut dropped after three review rounds | A destructive key equivalent must not fire from a text field, a non-removable row or stale state (section 5) | PR #329, issue #357, `AppShortcuts.swift` |
| 2 | A wall-clock coalescer test failed on a loaded runner ("4 > 3") | Inject the sleeper; never assert on elapsed time (section 19) | issue #354, PR #355 |
| 3 | A cancelled task that woke late marked its replacement finished | Use a generation counter for restartable tasks (section 3) | PR #355, `RefreshCoalescer.swift` |
| 4 | Packaged app crashed loading images: `Bundle.module` calls `fatalError` when the resource bundle is not where SwiftPM expects | `Bundle.main.resourceURL` first (section 12) | `BrandImages.swift`, `scripts/make-app-bundle.sh` |
| 5 | Window pictures showed a white or black sidebar | Offscreen render does not draw AppKit chrome; do not judge the sidebar from pictures (section 19) | `docs/usability/ui-polish-1/README.md` |
| 6 | The Settings screen warned "no shim found" while the user's PATH was fine | A launchd or Dock app has a minimal PATH; probe the right environment and say whose it is (section 18) | `ShimProbe.swift`, [install design](../design/install-and-setup.md) |
| 7 | Popover clipped its last row; Settings opened scrolled down; an invisible measuring copy took keyboard focus | Layout must not depend on a truncate-then-wrap; hidden copies must not be focusable (section 4, 5) | ui-polish-1, defects 1 and 2 |
| 8 | A scene shape (two `#available`-guarded scenes) failed on the Swift 6.3 compiler | Prefer a runtime fix over an exotic scene shape; record compiler-version limits in a comment | `TadpoleMainWindowScene.swift` |
| 9 | The menu bar icon was hidden by a full menu bar and the app was unreachable | Provide a second route to the window (section 6) | issue #263 |
| 10 | Opening the window as an agent app needed a particular order (regular policy, wait, open, activate) | Keep activation behind a protocol; mark order as [unverified] until clicked on a real Mac (section 6) | `WindowLifecycle.swift`, ui-1-click-check |
| 11 | Raw `"\(error)"` text could reach the screen (three models) | Map errors to plain words in one place (section 9). **Closed** by `RepoActionWording.failure`; kept as the record | issue #378 [measured: no `"\(error)"` left in `app/Sources` on 2026-12-12] |
| 12 | "freed X" can differ from space really returned on a Mac with Time Machine local snapshots | Say what is measured, estimated or unknown; keep the caveat (tenet 7) | issue #210, ui-6 |
| 13 | Four refreshing models had no newest-answer guard: a slow older answer could overwrite a newer one | `NewestAnswer`, checked on both the success and the failure path (ADR-2) | swift-audit B1, #727 |
| 14 | A burst of events overflowed a listener's buffer and dropped the only hint; Settings and Attention never refreshed after a reconnect | Overflow ends with a `resync` marker; every screen that shows daemon data follows events (ADR-3, ADR-5) | swift-audit B2, #728 |
| 15 | A `WindowObserver` notification block held its `NSWindow` strongly, so a closed window stayed alive; blocking pipe reads and `waitUntilExit` ran on Swift's cooperative pool | Weak captures in AppKit bridges (ADR-8); blocking work through `BlockingWork` (ADR-4) | swift-audit B3, #729 |
| 16 | A weak reference to a model said "freed" while its event task kept listening for the life of the app | The lifetime check has two halves: object freed and subscription ended (ADR-3.4) | round-2 report, S2; `assertFreed` |

## 24. Before you open a UI pull request

Copy this list into the PR body and tick it. Items a worker cannot verify are written as "[unverified] on a real Mac", never ticked as done.

- [ ] Behaviour is in a model or presentation type with a test written first; views only draw it.
- [ ] No destructive key equivalent; destructive buttons say what they remove and never answer Return.
- [ ] Every new string is plain words with no code, no jargon, no "protected"; unknown and estimated values say so.
- [ ] No status is colour alone; text uses `UIType`; spacing uses `UISpacing`; red only for errors.
- [ ] Every control has an accessibility label; decorative images are hidden; the keyboard path exists.
- [ ] Light and dark pictures made offscreen and looked at, with what they cannot show written down.
- [ ] No new `Task.sleep` in a test; time is injected.
- [ ] No test touches the real HOME, login items, Dock policy or live daemon; no real repository names or paths in fixtures.
- [ ] New `@unchecked Sendable` / `nonisolated(unsafe)` has a comment naming what protects the state.
- [ ] A new model, window root or `NSViewRepresentable` has an `assertFreed` test (ADR-3.5); `scripts/check.sh swift` printed no more warning sites than the baseline (section 20).
- [ ] No `Bundle.module` without the `Bundle.main` check first; resource lookups have a fallback.
- [ ] Only owned paths touched; no frozen file; no new dependency, entitlement or CI change.
- [ ] `swift test` in `app/` (or `scripts/check.sh fast`) run, with the printed result in the PR; macOS-only checks listed as such.
- [ ] A click-check step added for anything that can only be seen on a real Mac.

## 25. Architecture decisions (ADRs)

**STATUS: conventions, adopted with the owner's answers of 2026-12-12 to the round-2 architecture report ([brief](../brief.md#2026-12-12-owner-decisions-swift-architecture-round-2-nine-answers-s124), [S124](../sources.md)).** The reasons, the evidence and the work packages are in that report (tracking issue [#730](https://github.com/dills122/tadpole/issues/730)). Each entry says what to do **and what exists in the code today**: several rules are met by a helper that a later work package (WP) builds, and until then the rule is followed by hand. A rule that needs a helper which does not exist yet is marked **(arrives with WPn)**. Where an entry conflicts with sections 1 to 24, this section wins for new code and the older text is fixed in the same PR.

| ADR | Topic | Built by |
|---|---|---|
| [1](#adr-1--wire-compatibility) | Wire compatibility (unknown values, missing fields, version skew) | WP1 |
| [2](#adr-2--reads-newest-answer-wins-and-one-load-state-contract) | Reads: newest answer wins, one load-state contract | `NewestAnswer` (B1), `LoadState` and `ListContent` (WP2) |
| [3](#adr-3--model-lifetime-owner-pause-dispose-and-a-safety-net) | Model lifetime: owner, pause, dispose, safety net | `assertFreed` (WP6); `ScreenFeed`, `FeedTasks`, `SectionHost` (WP2) |
| [4](#adr-4--blocking-io-and-child-processes) | Blocking I/O and child processes | `BlockingWork` exists (B3); `ProgramRunner` with WP5 |
| [5](#adr-5--one-owner-per-shared-daemon-fact) | One owner per shared daemon fact | WP3 |
| [6](#adr-6--layering-and-where-shared-code-goes) | Layering and where shared code goes | `TadpoleCore`, `AppEnvironment`, `PackageGraphTests`, `CompositionRootTests` (WP4) |
| [7](#adr-7--mutating-features-declare-their-quit-and-relaunch-behaviour) | Mutating features declare quit and relaunch behaviour | `MutatingFlow` and the `UpdateSafetyTests` table (WP4) |
| [8](#adr-8--appkit-bridges) | AppKit bridges | B3 fixed one bridge; the rule is in force now |
| [9](#adr-9--recipe-adding-a-feature-section) | Recipe: adding a feature section | shortened by WP2 and WP4 |

### ADR-1 · Wire compatibility

- **Context.** The daemon ships inside the app. After an app update the *old* service keeps running until Finish Updating, so a new app meets an old service on every update; an older app can meet a newer service after a downgrade or with a second copy. Before this rule one unknown enum value or one missing field in the startup status failed the handshake, and the app showed "Tadpole service is not running" and retried for ever [measured: re-run over a socket on the real `Models.swift` on 2026-12-12; `WireCompatibilityTests` records it red on main]. Owner decision Q1, 2026-12-12: yes ([S124](../sources.md)).
- **Rule.**
  1. **Additive within `tadpole/0`.** The service may add response fields, and add values to *advisory* enums, without a tag change. Removing or renaming a field, or changing what one means, needs a new major tag.
  2. **Tolerant decoding for advisory and display enums only.** An unknown value of these can be shown as "unknown" without changing what the app allows. They conform to `AdvisoryWireEnum` (`Client/Models.swift`), have a `case unrecognized(String)` that keeps the wire name, and never fail a read. The case is `unrecognized`, not `unknown`, because `CoverageState` already has `unknown`: the service's own "cannot tell". A switch over one of these must say what an unrecognized value does; the answer is "nothing is decided from it".
  3. **Strict decoding for safety-bearing values.** Cleanup groups and reasons, protections, removal blockers, removal statuses and reasons, presence, management, availability and the like stay closed enums. An unknown one fails the read, so the row or action is unavailable. **An unknown safety value is never treated as removable, clean or covered.**
  4. **New response fields are optional (`T?`) in Swift for at least one release.** nil means "not reported by this service", which is not the same as none.
  5. **The handshake tells "answered something I cannot read" from "not running"**, logs the model type and coding path, never content, and words it honestly.
  6. **Every contract change request adds one cross-version fixture pair:** a new app with an old service, and an old app with a new service, as `TestDaemon` tests.
- **In code today.** Advisory (6): `AttentionKind`, `DelegateReason`, `PendingReason`, `CoverageState`, `RegistryState`, `ResyncReason`. Everything else in `Models.swift` is strict; `WireEnumPolicyTests` lists both groups, so moving an enum from one to the other shows in a diff. `StatusResult.delegations` is optional (added after the first contract). `DownReason.unreadableAnswer(path)` is the distinct failure; every connection-state change is logged once with a closed-set category (`ConnectionLogEntry`, log category `connection`). **Wording on screen is unchanged:** an unreadable answer keeps the banner sentence the failed handshake had, an unrecognized attention item has no line and is not counted, an unrecognized delegation reason is left out, and an unrecognized coverage state or pending reason reuses the existing "Unknown / Not known / still checking" words. The skew banner and an "Unknown" row are the owner's to word (Q2, held).
- **Checklist for a daemon change.** A new field: optional in Swift, with a test that the reply without it connects. A new value in an advisory enum: add the case and its words, and keep `unrecognized` handled. A new value in a safety enum: it is a contract change request; the old app must refuse the row, and a test must show it.
- **Not covered.** A notification the app cannot decode is still dropped (`DaemonClient.receive` uses `try?`), and a list reply with one unknown safety value fails as a whole, by design.
- **Test.** `WireCompatibilityTests` (unknown advisory values connect, a missing optional field connects, unknown safety values refuse the action, notifications keep their hint), `ConnectionFailureTests`, `WireEnumPolicyTests`, `UnrecognizedValueWordsTests`.

### ADR-2 · Reads: newest answer wins, and one load-state contract

- **Rule.**
  1. Every refresh that writes observable state takes a `NewestAnswer` ticket before its first `await` and checks it after the last `await`, on **both** the success and the failure path. A new hand-written generation counter is a review blocker.
  2. **Cancelling a task does not guard against a stale answer.** A cancelled daemon read must still be ticket-checked, because the call itself does not stop (section 8).
  3. Screen data is one `LoadState<Value>`: the value, where it came from (none, cached, live), the last success, the last failure (words plus details) and whether the link is down. One pure function turns it into the phase the screen draws: loading, failed (with Retry), empty, or content (possibly stale). **A failed read never makes a screen count as loaded**, and retained data stays visible when a refresh fails.
  4. A feature's own workflow phases (preview, review, removing, result) stay their own enums; they are not folded into the load state.
- **In code today (after WP2).** `LoadState<Value>` and `LoadPhase.make` are in `Core/LoadState.swift`; `ScreenFeed<Value>` owns the ticket (`Core/ScreenFeed.swift`) and Repos, Space, Cleanup, Worktrees and Settings all use it, so none keeps a refresh counter by hand (Launchers and `AppModel.refreshStatus` still use `NewestAnswer` directly). Each model keeps its public `hasLoaded`, `loadError`, `loadErrorDetails`, `lastUpdated` and `isFromLastTime` as read-only views of the feed's state, so what a screen draws is unchanged. The rule Space and Worktrees each copied is one function, `ListContent.classify` (`Core/ListContent.swift`). **Still open, and visible, so held for the owner's eyes (batch B4):** `SettingsModel.hasLoaded` is still "a read finished, also after a failure" (the page draws from it together with `loadError`), a failed first load is still drawn several ways (Repos spinner plus banner, #723; Cleanup and Settings a raw banner), and no shared state view draws the phases yet. `LoadState.linkIsDown` is fed by Worktrees only; Cleanup keeps its own `connectionLost` rule.
- **Test.** A model test against a fake: first load, a failure that keeps the data, a late answer that is dropped.

### ADR-3 · Model lifetime: owner, pause, dispose, and a safety net

- **Rule.**
  1. Only `AppModel` and `WindowWorkspace` create, activate, pause and dispose screen models. A view never owns a long-lived model.
  2. Every long-lived task (event loop, coalescer, poll, notice timer) belongs to a shared `ScreenFeed`, whose task handles live in a small `Sendable` box that **cancels them in its own `deinit`**, so a forgotten `stop()` cannot leak. `stop()` stays the explicit path.
  3. **Pause and dispose are different verbs.** Hiding the window pauses reads. Disposing a model (switching repository, closing the section) also cancels its read-only jobs, such as a Space scan. A confirmed mutation keeps its own owner and its result stays reachable. (This is the owner's Q6 answer; see the limits table in section 8.)
  4. **A weak capture is not cleanup.** A test checks that the subscription ended, not only that the model was freed.
  5. Each new model, window root and `NSViewRepresentable` ships with an `assertFreed` test.
- **In code today (after WP2).** All five rules hold. The event loop, coalescer, poll, notice wait and `stop()` live once, in `ScreenFeed`; Repos, Space, Cleanup, Worktrees and Settings compose one. Its tasks sit in a `FeedTasks` box whose `deinit` cancels them, so dropping a model without `stop()` ends its subscription [measured: before WP2, 5 of 5 "forgot `stop()`" tests failed; with the `deinit` removed they fail again]. `pause()` (hidden window, section off screen) and `dispose()` (model thrown away; Space also stops its scans, Cleanup drops a waiting preview) are separate `SectionHost` verbs, and `WindowWorkspace` loops over its hosts by a typed `SectionHostKey`. Two `stop()` variants keep each model's old behaviour: Cleanup drops answers on the way but a later `refresh()` still applies, and Settings' `stop()` only ends the observation. Examples: `ScreenFeedTests`, `*LifetimeTests` (Space, Repos, Cleanup, Worktrees, Settings), `SectionHostTests`.
- **Test.** `assertFreed(...)` with the model's `TrackedStream`s; `HeapProbe.assertSteady` for start-and-stop loops.

### ADR-4 · Blocking I/O and child processes

- **Rule.**
  1. Nothing blocking (pipe reads, `waitUntilExit`, file walks, socket writes) runs on Swift's cooperative thread pool or on the main actor. It goes through `BlockingWork`.
  2. A child process is started only through one `ProgramRunner` that requires a timeout, drains stdout and stderr at the same time, caps the output, takes an explicit environment, and maps cancel to terminate and then kill.
  3. Setup keeps its owner-approved "stop waiting, the helper runs on" behaviour (#662, [brief](../brief.md#2026-12-11-owner-decision-setup-stop-waiting-after-five-minutes-s123)) as an explicit option of the runner.
  4. CPU-only work, such as preparing table rows, stays an ordinary detached task with a cancellation bridge.
- **In code today.** `BlockingWork` and `ProgramRunner` are in `TadpoleCore` (`Core/BlockingWork.swift`, `Core/ProgramRunner.swift`; WP5). A request must name its `limit` (`.terminate(after:grace:)`) and its `environment`; both streams are read at once and kept up to a limit (`stdoutLimit`, `stderrLimit`); a timeout or a cancelled task sends SIGTERM and, after the grace, SIGKILL; `.leaveRunning` is Setup's mode (no time limit, the helper is never ended, only a cancelled task stops the wait; the model owns the owner-approved "stop waiting"). Time is an injected `schedule`, so a test fires a timeout by hand. `CLILoginItem`, `ProcessSetupRunner` and `GitIgnoredPathLister` all start their program through it; a new shell-out does the same. The Git listing is read up to 8 MiB and a longer one makes the Space scan partial. **Transport (WP5):** `LineFramer` cuts lines scanning each byte once (an 8 MiB line: 1.76 s before, 0.9 ms after [measured, release, in memory]); a reply over 16 MiB is dropped as it arrives, its request fails with `ClientError.replyTooLarge` (shown with the words of an unreadable answer; its own words are held for the owner), the link stays up and `reply_too_large` is logged. A cancelled read frees itself only: an unfinished write is left to finish and is bounded by its own timer, so no other request is dropped. The six reads are cancellable (`call(... cancellable: true)`: `CancellationError` at once, slot freed); calls that change something never are.

### ADR-5 · One owner per shared daemon fact

- **Rule.**
  1. `diagnostics.status` has exactly one store (`StatusStore`, in `Core`; `AppEnvironment` builds it and `AppModel` owns it), seeded by the handshake and refreshed by attention and resync events. A fresh connection does not read it again: the handshake just did. Repos, Settings, Attention and the repo dialog read the store; they never call `status()` themselves. A screen that must have the service's word now (the repo dialog's coverage) calls `StatusStore.read()`, which applies the answer for everyone.
  2. Any read needed by two or more screens follows the same rule.
  3. The event-to-screen mapping is one pure, tested table (`ClientEvent.affects(scope)`). A new event topic must update it.
- **In code today.** Done by WP3. `StatusStore` (`Core/StatusStore.swift`, built on `ScreenFeed`) is the only caller of `client.status()` besides the handshake. `SettingsPerformer` has no `status()`, `ReposSource.load` returns the list only, and `DaemonCoverageSource` reads through the store. `StatusStore.current` is the status while the link is up (the badge and the menu claim nothing otherwise), `lastKnown` is the last answer (a page that draws last time's data keeps drawing it), and `revision` counts the answers applied. `Repos` and `Settings` build their `presentation` from the store, so a new status redraws them with no read. The event table is `ClientEvent.affects(_:)` in `Core/EventScope.swift`, pinned row by row in `EventScopeTests`; a notification or scope that is not placed does not compile, and a subscribed topic without a row fails a test. Measured (`StatusReadCountTests`, a real `AppModel` and `DaemonClient` on the `TestDaemon`, Attention page open): one attention event was 3 status, 2 list and 1 settings read, now 1, 2 and 1; one window Refresh was 3 status reads, now 1; a fresh connection was 4, now 1. A new shared read follows the same shape (one store, screens read it).

### ADR-6 · Layering and where shared code goes

- **Rule.**
  1. Layers: Client (wire and transport) → **Core** (UI-free shared policy: wording, formatting, clocks, load state, `ScreenFeed`, quit and update policy, install layout, `BlockingWork`, `ProgramRunner`) → UI (SwiftUI components and tokens only) → features → App (composition, routing, cross-feature policy) → executable.
  2. A feature never imports another feature unless they share a real flow. Remove → Enroll is the one existing case, until removal is consolidated.
  3. Every directly imported module is a declared dependency in `Package.swift`.
  4. `public` only when another source target needs it; tests use `@testable`.
  5. Adapters (`Daemon*`) are built in one `AppEnvironment` value that `main` builds. **No default argument may name a `.shared` singleton.**
- **In code today.** `TadpoleCore` exists (owner decision Q3: **one** new UI-free target) and `TadpoleRepos` is a leaf. Every directly imported module is declared, and `PackageGraphTests` enforces the layers and the one Remove → Enroll edge. `main` builds one `AppEnvironment` (`AppEnvironment.daemonBacked` is the only place a `Daemon*(client:)` adapter is built); `AppModel(environment:)` and `WindowWorkspace(environment:)` build none, and no default argument names `.shared` (`CompositionRootTests`). The process-wide `WorkGuard.shared`, `QuitRequest.shared` and `ShowWindowRequests.shared` still exist because SwiftUI builds the app delegate without arguments; only `main` and that delegate name them.

### ADR-7 · Mutating features declare their quit and relaunch behaviour

- **Rule.**
  1. Each mutating feature exposes two read-only facts: `mutationInProgress` (blocks Quit) and `outcomeNeedsAcknowledgement` (holds an update relaunch).
  2. `App` combines them; one row per flow in a contract table, tested in `UpdateSafetyTests`.
  3. A new mutating flow cannot merge without its row and a fake-driven test. A read-only flow declares "neither".
- **In code today.** `MutatingFlow` (in `TadpoleCore`) is adopted by setup, launchers, normal removal, force removal and cleanup; `AppModel` only combines their answers over `MutatingFlowName`, whose switch stops compiling for a new flow, and the `UpdateSafetyTests` table has one row per flow and fails for a case without one. Finish Updating is the next mutating flow and must add its case and row. **Keep "work running" separate from "a result is still on screen"**; the `WorkGuard` tests and the table pin it. The enroll, pause, resume and remove-from-Tadpole dialog has never held Quit or a relaunch (one quick call); that is unchanged and open as an owner decision.

### ADR-8 · AppKit bridges

- **Rule.**
  1. Notification observers in an `NSView` or a representable capture only weak references, or are selector-based. They are removed on detach, in `dismantleNSView` and in `deinit`.
  2. Never capture an `NSWindow` or `NSView` strongly in an escaping closure.
  3. Each bridge has an offscreen test for both disposal and reuse of the same window (never ordered front). `WindowObserverLifetimeTests` is the example.
  4. A layout helper that builds its content more than once must say so, and its content holds no `.task`, `.onAppear` or owned models. `BoundedScroll` builds a hidden measuring copy that still runs `.task` and `.onAppear` [measured by the report: `appearances=2 tasks=2`]; nothing inside it starts work today, so this is a latent trap, not a bug.
- **In code today.** Three bridges (section 7). B3 (#729) moved `WindowObserver` to weak captures. Rule 4 has no test yet; add one when a bridge or `BoundedScroll` content changes.

### ADR-9 · Recipe: adding a feature section

*The path after WP2 and WP4 (before them it was 12 to 13 Swift files and about five matching hand edits in `WindowWorkspace`). A new read-only screen over existing data is now: a port, a model, a presentation, two views, a route and tests.*

1. **Data.** Reuse an existing typed read if it covers the need. A new daemon method is a contract change request at a gate (schema, goldens, the decoder map, the Rust handler), plus an ADR-1 cross-version fixture pair. `MethodContractTests` fails until the typed method and the schema agree.
2. **Port.** In the feature target, a 1 to 2 method protocol (`XSource`) and a `DaemonXSource` adapter. Register the adapter once in `AppEnvironment` (a field, built in `daemonBacked`); `AppModel` and `WindowWorkspace` take it from there.
3. **Model.** A `@MainActor @Observable final class XModel: SectionHost` that holds `@ObservationIgnored let feed = ScreenFeed<Value>()` and nothing else for timing. `refresh()` is: `let ticket = feed.begin()`, read, `guard feed.accepts(ticket)`, then `feed.succeeded(value, at:)` or, in `catch`, `guard feed.accepts(ticket)` and `feed.failed(LoadFailure(...))`. `observe(_:refreshNow:)` calls `feed.observe(events, refreshNow:, wants:, refresh:)`, where `wants` is the event scope (ADR-5); `stop()` calls `feed.stop()`; `pause()` and `dispose()` call it too (and `dispose()` also ends read-only jobs the model started). Expose `hasLoaded`, `loadError` and the rest as read-only views of `feed.state`. Add `schedulePoll(awaiting:refresh:)` only if the data is measured later. State is `public private(set)`; no SwiftUI import. Never keep your own generation counter, task handle or coalescer.
4. **Presentation.** A pure `XPresentation.make(...)` holds every user sentence.
5. **View.** A thin `XView(model:)` and a pure `XContentView(presentation:, actions)`. Pick the body with `model.feed.state.phase(isEmpty:)` (or `ListContent.classify` for a list), so loading, failed, empty and stale are decided once. Drawing each phase is still per screen: the shared state view is held with the visible batch (ADR-2 above). Tokens only (`UIType`, `UISpacing`, `UITextColor`); long lists use `UILongList`.
6. **Route.** Add a `MainSection` case (`App/Window/MainSection.swift`); the compiler lists every switch (title, symbol, shortcut, needs-repository). In `WindowWorkspace` add a `SectionHostKey` case and say in its two functions when the model listens (`observes(whileOn:)`) and when the window's Refresh reads it (`refreshes(whileOn:)`), add the model's `host(_:)` arm, and build it in `navigate(to:)`. The loop then refreshes, pauses, disposes and re-keys it (`neededModels`) with no further edits. `SectionHostTests` pins the table, so a new key fails there until you pin it.
7. **Mutating?** Add the ADR-7 row, and a `WindowSheet` case if the feature has a sheet. Sheets are still wired as separate booleans with hand-written precedence masks; the single `.sheet(item:)` change is **held for the owner** (Q9), so keep following the existing pattern.
8. **Tests.** A model test against a fake (first load, failure keeps data, late answer dropped); a `*LifetimeTests` file with `assertFreed` both with and without `stop()`; one navigation test through `AppModel`; one `TestDaemon` test for a new method; a presentation snapshot; update the `MainSectionTests` pin.
9. **`Package.swift`.** The target, its direct dependencies (ADR-6.3), and the test target.
10. **Docs.** Update the module table in section 1 and [architecture 10](../architecture/10-app.md) if a target was added.

Companion: the repository-wide [review checklist](review-checklist.md).

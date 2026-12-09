> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

# App UI design: sources

2026-12-08 · supports [app-ui.md](app-ui.md) · accessed 2026-12-08 · IDs `U1` to `U63` (not every number is used) are **local to this file and app-ui.md**. They are not the repository's `S` numbers in [sources.md](../sources.md), and none of them is an owner statement.

**How each page was read.** "Read" means the full text of the page (or the quoted section) was fetched and read in this session. "Snippet only" means the page was **not** opened by this worker (Apple Developer Forums returned a "security verification" interstitial to automated clients), so the claim rests on a search-result summary and is labelled [unverified]. Apple's Human Interface Guidelines (HIG) pages were read through Apple's own JSON endpoint for each page (`https://developer.apple.com/tutorials/data/design/human-interface-guidelines/<page>.json`), which carries the same text as the web page; the canonical URL is the one listed. SwiftUI and AppKit pages were read through Apple's Markdown endpoint (the canonical URL plus `.md`). Third-party code was read from a shallow clone at the commit named, in a temporary directory outside this repository; nothing was built or run.

**Labels used in app-ui.md.** **[documented]** a cited page says it. **[source-read]** read in a cited open-source file at the pinned commit. **[inferred]** reasoned here from the above, not shown by any source. **[PROPOSED]** a design choice for the owner, not decided. **[measured]** only used for facts about this repository or arithmetic run here (for example the contrast ratios in app-ui.md section 4.9). Charter labels ([charter](../swarm-charter.md) section 7) apply to repository facts.

## Apple Human Interface Guidelines (all read)

| ID | Page | What it was used for |
|---|---|---|
| U1 | [The menu bar](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar) | "Display a menu, not a popover" for a menu bar extra, unless the function is too complex for a menu; people decide whether the extra shows; do not rely on its presence; menu bar height 24 pt; Settings in the app menu; Window menu; dynamic items |
| U2 | [Popovers](https://developer.apple.com/design/human-interface-guidelines/popovers) | small, a few related tasks; do not use a popover for a warning; always save work on automatic close; one at a time; detachable on macOS |
| U3 | [Windows](https://developer.apple.com/design/human-interface-guidelines/windows) | primary and auxiliary windows; avoid custom window UI; avoid critical items in a bottom bar; main, key and inactive states |
| U4 | [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars) | two levels at most; let people hide it; sidebar row size small, medium or large; icon colours follow the system accent; avoid critical actions at the bottom |
| U5 | [Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables) | macOS: sortable and resizable columns, alternating rows, outline views; short row text; middle truncation |
| U6 | [Settings](https://developer.apple.com/design/human-interface-guidelines/settings) | few settings; good defaults; task-specific options belong in the task; macOS settings window, Command-Comma, panes, restore last pane |
| U7 | [Typography](https://developer.apple.com/design/human-interface-guidelines/typography) | macOS default 13 pt, minimum 10 pt; macOS has no Dynamic Type; macOS text-style table (Body 13, Callout 12, Subheadline 11, Footnote 10, Caption 10, Title 3 15, Title 2 17, Title 1 22) |
| U8 | [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) | contrast 4.5:1 up to 17 pt; macOS control size 28 pt default and 20 pt minimum; do not rely on colour alone; Full Keyboard Access; Reduce Motion; VoiceOver labels |
| U9 | [Color](https://developer.apple.com/design/human-interface-guidelines/color) | semantic system colours adapt to light, dark and Increase Contrast; do not redefine their meaning |
| U10 | [Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode) | respect the appearance; use semantic colours; no hard-coded values |
| U11 | [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts) | alert for uncommon destructive actions that cannot be undone; specific verb button titles, not OK; Cancel on the leading side; Escape cancels; do not alert for common undoable actions |
| U12 | [Loading](https://developer.apple.com/design/human-interface-guidelines/loading) | show something as soon as possible; keep people working while content loads |
| U13 | [Progress indicators](https://developer.apple.com/design/human-interface-guidelines/progress-indicators) | prefer determinate; keep moving; let people cancel; describe the task without "loading" |
| U14 | [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars) | macOS toolbar in the window frame; every toolbar item is also a menu command; the system adds the overflow menu |
| U15 | [Layout](https://developer.apple.com/design/human-interface-guidelines/layout) | macOS: no controls or critical information at the bottom of a window; support resizing |
| U16 | [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards) | standard shortcuts (Command-Comma for settings, Command-Period to cancel); do not repurpose standard shortcuts |

## SwiftUI and AppKit reference (all read unless noted)

| ID | Page | What it was used for |
|---|---|---|
| U20 | [MenuBarExtra](https://developer.apple.com/documentation/swiftui/menubarextra) | macOS 13+; `LSUIElement` for no Dock icon; `.window` style for "more complex or data rich" extras; an app that only shows in the menu bar is terminated if the extra is removed |
| U21 | [WindowMenuBarExtraStyle](https://developer.apple.com/documentation/swiftui/windowmenubarextrastyle) | "renders its contents in a popover-like window" |
| U22 | [Window](https://developer.apple.com/documentation/swiftui/window) | macOS 13+; a single, unique window; listed in the Window menu; opened by `openWindow` |
| U23 | [Settings](https://developer.apple.com/documentation/swiftui/settings) | macOS 11+; enables the Settings menu item and its shortcut |
| U24 | [OpenWindowAction](https://developer.apple.com/documentation/swiftui/openwindowaction) | macOS 13+; open a scene by `id` |
| U25 | [NavigationSplitView](https://developer.apple.com/documentation/swiftui/navigationsplitview) | macOS 13+; two or three columns; the list selection drives the detail |
| U26 | [navigationSplitViewColumnWidth(min:ideal:max:)](https://developer.apple.com/documentation/swiftui/view/navigationsplitviewcolumnwidth(min:ideal:max:)) | flexible preferred column width; the system may use another width |
| U27 | [Table](https://developer.apple.com/documentation/swiftui/table) | macOS 12+; columns, selection, scrolls vertically, and horizontally on macOS |
| U28 | [inspector(isPresented:content:)](https://developer.apple.com/documentation/swiftui/view/inspector(ispresented:content:)) | macOS 14+; trailing column |
| U29 | [defaultSize(width:height:)](https://developer.apple.com/documentation/swiftui/scene/defaultsize(width:height:)) and [WindowResizability](https://developer.apple.com/documentation/swiftui/windowresizability) | macOS 13+; scene default size; content-based min and max |
| U30 | [defaultLaunchBehavior(_:)](https://developer.apple.com/documentation/swiftui/scene/defaultlaunchbehavior(_:)) | **macOS 15+**; on macOS it also picks the scene shown when a running app's icon is clicked with no visible windows |
| U31 | [restorationBehavior(_:)](https://developer.apple.com/documentation/swiftui/scene/restorationbehavior(_:)) | **macOS 15+**; whether the system restores a scene |
| U32 | [openSettings](https://developer.apple.com/documentation/swiftui/environmentvalues/opensettings) and [SettingsLink](https://developer.apple.com/documentation/swiftui/settingslink) | macOS 14+ |
| U33 | [confirmationDialog](https://developer.apple.com/documentation/swiftui/view/confirmationdialog(_:ispresented:titlevisibility:actions:message:)) | macOS 13+; the system dialog for a destructive confirmation |
| U34 | [NSPopover](https://developer.apple.com/documentation/appkit/nspopover) | transient and semi-transient behaviours; detachable |
| U35 | [LSUIElement](https://developer.apple.com/documentation/bundleresources/information-property-list/lsuielement) | "an agent app that runs in the background and doesn't appear in the Dock" (Info.plist key) |
| U36 | [NSStatusItem](https://developer.apple.com/documentation/appkit/nsstatusitem) | the AppKit route to a status item (page fetched; only its existence and role are used) |

## Third-party and community (labelled by how it was read)

| ID | Source | Read? | Used for |
|---|---|---|---|
| U40 | Peter Steinberger, [Showing Settings from macOS Menu Bar Items: A 5-Hour Journey](https://steipete.me/posts/2025/showing-settings-from-macos-menu-bar-items/), 2025-06-17 | **Read** | `SettingsLink` and `openSettings` are unreliable from a `MenuBarExtra`; the old selector stopped working in macOS 14; `openSettings` "currently works on macOS 15, but doesn't work on macOS Tahoe (26)"; a window cannot become key with no Dock icon; workaround: switch the activation policy to `.regular`, activate, open, switch back to `.accessory`; a second author's addition in the same post (macOS 15.5): a hidden `Window` scene must be declared before the `Settings` scene or `openSettings()` fails silently. One author's report each, not Apple |
| U41 | Apple Developer Forums, [a `.window` MenuBarExtra whose ScrollView lays out wrongly](https://developer.apple.com/forums/thread/741601) | Snippet only [unverified] | reply suggests `.fixedSize(horizontal: false, vertical: true)` on the ScrollView; matches issue #223 in this repository |
| U42 | Apple Developer Forums, [SwiftUI Table on macOS hanging with large number of rows](https://developer.apple.com/forums/thread/765653) and [macOS SwiftUI Table Performance Issue](https://developer.apple.com/forums/thread/739849) | Snippet only [unverified] | reports of slow `Table` at "about 100 entries" growing, some caused by the app's own code; replies conflict on whether it is fixed |
| U43 | Apple Developer Forums, [NSApp.activate() does not work with menu bar (background) apps](https://developer.apple.com/forums/thread/836619) and [Best practice for activating a menubar app](https://developer.apple.com/forums/thread/832795) | Snippet only [unverified] | `openWindow` plus `NSApp.activate()` still misbehaves from an accessory app; the policy switch is the common workaround |
| U44 | [orchetect/MenuBarExtraAccess](https://www.github.com/orchetect/MenuBarExtraAccess) | Snippet only [unverified] | a library that adds programmatic show/hide and the underlying `NSWindow` to a `.window` style `MenuBarExtra` (there is no built-in dismiss in the pages read) |
| U45 | [macOS menu bar with SwiftUI and NSPopover](https://techconcepts.org/blog/macos-menu-bar-swiftui-nspopover) | Snippet only [unverified] | blog claim: `NSPopover.contentSize` acts as a maximum and taller content is clipped |
| U46 | Apple Developer Forums, [Data-driven WindowGroup opens window when the application starts](https://developer.apple.com/forums/thread/719666) | Snippet only [unverified] | a reported `WindowGroup` behaviour; the reason to prefer a single `Window` scene |

## Open-source menu bar apps (code read at the pinned commit)

Shallow clones taken 2026-12-08. Paths are relative to each repository root. Line numbers are at the commit shown and may move.

| ID | Repository and commit | What was read |
|---|---|---|
| U50 | [p0deje/Maccy](https://github.com/p0deje/Maccy) `4f63376667ef8f104f3e211d615551b1983df0ef` (2026-12-06) | `Maccy/Extensions/Defaults.Keys+Names.swift:74` default `windowSize` is 450 × 800; `Maccy/FloatingPanel.swift:6` the popup is an `NSPanel` subclass, saves its size on resize (`:134`) and opens at `min(saved height, content height)` (`:86-90`); `Maccy/Info.plist:25` `LSUIElement` true; `Maccy/Settings/IgnoreSettingsPane.swift:19`, `AdvancedSettingsPane.swift:41` settings panes are 350 to 500 wide |
| U51 | [exelban/stats](https://github.com/exelban/stats) `3a6215a21ba226294f2e736b0af989f2392a4756` (2026-12-08) | `Kit/constants.swift:14-22` popup width 280, height 300, margins 8, header 42, process row 22; `Kit/module/popup.swift:126` the popup is an `NSPanel`; `Stats/Views/Settings.swift:26-27` settings window content 540 × 480 with a 180-wide sidebar (AppKit); `Stats/AppDelegate.swift:115-123` shows a Dock icon (`.regular`) only when the user opted in and a main-capable window is visible, else `.accessory`; `Stats/Supporting Files/Info.plist` has `LSUIElement` |
| U52 | [jordanbaird/Ice](https://github.com/jordanbaird/Ice) `11edd39115f3f43a83ae114b5348df6a0e1741cf` (2025-09-20; older than the others) | `Ice/Settings/SettingsWindow.swift:20-24` a SwiftUI `Window` scene, `.frame(minWidth: 825, minHeight: 500)`, `.defaultSize(width: 900, height: 625)`, `.windowResizability(.contentSize)`; `Ice/Settings/SettingsView.swift:12-26,40,65` `NavigationSplitView` with sidebar width 190 / 210 / 230 and row height 26 / 32 / 34 by system sidebar size; `Ice/Main/AppState.swift:255-292` activates by switching the activation policy and, the first time, activating through the Dock process |
| U53 | [rxhanson/Rectangle](https://github.com/rxhanson/Rectangle) `99bfa5487867cea10961594d59a051359b0cc195` (2026-12-07) | `Rectangle/AppDelegate.swift:61,69` the status item shows an `NSMenu` (`statusMenu`); a separate settings window (`Rectangle/SettingsWindow/`); `Rectangle/Info.plist:36` `LSUIElement` true |
| U54 | [MonitorControl/MonitorControl](https://github.com/MonitorControl/MonitorControl) `7cfe64500d19cbbcbf82121a91c826f658a403bd` (2026-10-14) | `MonitorControl/Support/AppDelegate.swift:364` `statusItem.menu = menu` (an `NSMenu` built by `MenuHandler`); a separate Preferences window with panes (`MonitorControl/View Controllers/Preferences/`); `MonitorControl/Info.plist:27` `LSUIElement` true |

## This repository (read)

| ID | File | Used for |
|---|---|---|
| U60 | `app/Sources/App/Views.swift`, `AppModel.swift`, `Main/TreepoolMenuBarMain.swift` | current popover: one `MenuBarExtra` with `.window` style, fixed 320 pt width, 360 pt scroll bound, inline dialogs, `setActivationPolicy(.accessory)` in code |
| U61 | `app/Sources/{Repos,Worktrees,Space,Cleanup,Remove,Enroll,Settings}` | current screens, wording and presentation types |
| U62 | [GitHub issue #223](https://github.com/dills122/tadpole/issues/223) | the owner's first look: a small popover with an empty strip where the repository list should be; the fix in flight (`BoundedScroll`, `StatusSummary`) |
| U63 | [docs/first-release.md](../first-release.md), [docs/alpha.md](../alpha.md), [docs/brand.md](../brand.md), [docs/usability/pass-1.md](../usability/pass-1.md) | product scope, known gaps, palette and mark rules, and the fact that no worker could screenshot or click the menu bar window |

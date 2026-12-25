> **Names note (2026-12-08, R1).** Product, program, crate and file names in this document are as of its date. The product, the programs and the crates are now called Tadpole (`tadpole`, `tadpoled`, `tadpole-*`); the current names are in [naming.md](../naming.md).

# Tadpole app UI: how to build it properly

2026-12-08 · worker treepool-149 · **a design proposal, not a decision and not a build: no app code is changed** · ordered by the owner on 2026-12-08 after the first real look at the tray app ([issue #223](https://github.com/dills122/tadpole/issues/223), [U62](app-ui-sources.md)) · sources: [app-ui-sources.md](app-ui-sources.md) (IDs `U1` to `U63`, local to these two files)

**Labels.** **[documented]** a cited page says it. **[source-read]** read in cited open-source code at a pinned commit. **[inferred]** reasoned here, shown by no source. **[PROPOSED]** a design choice the owner has not decided. **[measured]** a fact about this repository or arithmetic run here. **[unverified]** not checked, or seen only in a search snippet. Nothing outside section 6 is an owner decision. Section 6 lists the ten questions; on 2026-12-08 the owner approved them "as recommended", recorded in [brief.md](../brief.md#2026-12-08-app-ui-design-approved-all-ten-section-6-answers-as-recommended) ([S110](../sources.md)). Question 10 had no recommendation and is not settled (see there). Everything else, including the sizes in 4.2, stays [PROPOSED].

## Result in one paragraph

Build **a small summary popover plus a resizable main window** (option B in section 3). The popover answers "is anything wrong, and how much disk is free?" in one glance and never hosts a destructive step. Everything you work in (repositories, a worktrees table with sorting and search, space, cleanup, removal, attention, launcher coverage, settings) lives in **one `Window` scene, 1100 × 680 pt by default, 860 × 540 pt minimum**, with a **210 pt sidebar** and an optional **320 pt inspector**. Text moves up to the macOS default of **13 pt with an 11 pt floor** (today the popover uses 10 pt text widely). Statuses become **icon plus words chips**, never colour alone. The current models and presentation types stay; the views are replaced. Every stage in section 5 works against the daemon as it is today: **no daemon, schema or protocol change is needed**. The one risky part is opening a window from a menu bar app on macOS 26, which needs a real-Mac check (4.11).

## 1. Goals and the people using it

**Who.** A developer who runs many coding-agent worktrees on one Mac: a few to a few dozen per repository, across one to ten repositories. The owner's own first run has 1 repository, 14 worktrees, 1 volume and 7 attention items, all `missed_coverage`, one per worktree ([U62](app-ui-sources.md), [measured] by the worker who wrote #223). The owner's order asks the design to handle 13 to 200 worktrees per repository (13 is close to the owner's own 14; the 200 is the order's upper figure, not a measured user).

**What they do, in order of how often.**

1. **Glance.** Is Tadpole running, is anything wrong, is a disk low? Several times a day, for two seconds. This is the popover's only job.
2. **Find and judge a worktree.** Which ones are finished, which have local changes, which were made without Tadpole? Daily, for a minute. This needs a sortable, searchable table.
3. **Remove safely.** Review what a removal would delete, then confirm. Weekly, with care. This needs room to read and a clear point of no return.
4. **Understand and tune.** Why is something "not covered", how much space do worktrees really share, what threshold flags idle worktrees. Rarely, with patience. This needs plain words and the numbers' limits stated.

**Goals for the UI.**

- **G1** Readable at a normal viewing distance without squinting: macOS default 13 pt text, nothing under 11 pt that a person must read (4.3).
- **G2** One calm place for work: a window people can resize, keep open beside a terminal, and reopen where they left it.
- **G3** Honest words. Coverage is a claim about what Tadpole observed, never "protected" ([CoverageExplanation](../../app/Sources/Enroll/CoverageExplanation.swift) wording rule, kept). Estimates say they are estimates ([alpha gaps 3 and 7](../alpha.md)).
- **G4** A destructive step is always (a) reached on purpose, (b) previewed, (c) confirmed in words that name what is lost, and (d) never inside a popover (U2: "avoid using a popover to show a warning").
- **G5** Keyboard and VoiceOver complete: every action reachable without a pointer (U8, U16).
- **G6** Change as little working code as possible. Models, presentations and their tests stay (section 4.12).

**Non-goals.** No new daemon feature, no new storage behaviour, no notifications work, no onboarding flow, no packaging or signing (those are items 6.1a and R1), no redesign of the brand ([brand.md](../brand.md)).

## 2. Findings

### 2.1 The app today [measured, read from the code; U60, U61]

| Thing | Today | Source |
|---|---|---|
| Surface | one `MenuBarExtra` with `.menuBarExtraStyle(.window)`; no other scene | [`Views.swift`](../../app/Sources/App/Views.swift) `TreepoolMenuBarScene` |
| Size | fixed `width: 320`; each screen is a `ScrollView` bounded to `maxHeight: 360` | `Views.swift` `MenuBarContentView` |
| Screens | one at a time, swapped inline: repositories, a repository (a segmented picker for Worktrees, Space, Cleanup), settings and attention, launcher coverage, enroll and pause dialogs, removal dialogs | `Views.swift` `content` |
| Text | `.body` and `.callout` for titles; `.caption` and `.caption2` for most facts, warnings and explanations | `ReposView.swift`, `WorktreesView.swift`, `SpaceView.swift`, `CleanupView.swift` |
| Lists | `ForEach` in a `VStack` inside the `ScrollView`: no sorting, no search, no columns, one `DisclosureGroup` per worktree | `WorktreesView.swift` |
| Destructive steps | rendered inline inside the popover (remove, force remove with a typed path, cleanup review) | `RemoveViews.swift`, `CleanupView.swift` |
| Activation | `setActivationPolicy(.accessory)` in code; no Info.plist yet (SwiftPM executable), so no `LSUIElement` | [`TreepoolMenuBarMain.swift`](../../app/Sources/App/Main/TadpoleMenuBarMain.swift) |
| Open defect | the repository list can render as an empty strip in the real window; cause [inferred], fix (`BoundedScroll`) in flight | [#223](https://github.com/dills122/tadpole/issues/223) |
| What nobody has seen | no worker could screenshot or click the menu bar window; the screens "were built and their tests pass, but nobody has yet clicked through them" | [usability pass 1](../usability/pass-1.md), [alpha gap 6](../alpha.md) |

The owner's first look: a small dark popover reading "Tadpole, 1 repositories, 14 worktrees, 7 need attention, Launcher coverage, Settings and attention, Quit". It works, but it is small and hard to use and see. The popover is 320 pt wide and holds a three-level app (list, repository, dialog) in 360 pt of height. The size complaint is a symptom: the shape is wrong for the job, not just the numbers.

### 2.2 Apple's guidance (HIG, all pages read; [U1 to U16](app-ui-sources.md))

| # | Finding | Label | Consequence here |
|---|---|---|---|
| F1 | "Display a menu, not a popover, when people click your menu bar extra. Unless the app functionality you want to expose is too complex for a menu, avoid presenting it in a popover." The menu bar is 24 pt tall. People, not the app, decide whether the extra shows, and the system may hide it: "avoid relying on the presence of menu bar extras"; offer the functionality another way too. | [documented] U1 | A popover is justified only for what a menu cannot do (a grouped attention summary, a repository list with counts and free space). Keep it a summary. Provide a second way in: a window that reopens when the app icon is clicked (U30) or a Dock menu. |
| F2 | Popovers: "a small amount of information or functionality"; "limit the amount of functionality in the popover to a few related tasks"; "avoid making a popover too big"; "avoid using a popover to show a warning. People can miss a popover or accidentally close it"; "always save work when automatically closing a nonmodal popover"; never a hierarchy of popovers; macOS popovers can be detached into a panel. | [documented] U2 | Move every multi-step and destructive flow out of the popover (G4). A closed popover must lose nothing. |
| F3 | Windows: a primary window "presents the main navigation and content of an app"; "avoid creating custom window UI"; "avoid putting critical information or actions in a bottom bar" because windows get moved off the bottom edge. Windows must "adapt fluidly to different sizes". | [documented] U3, U15 | Use a system window and toolbar. Put the primary action ("Review removal…") in the toolbar, not a footer (4.6.5). |
| F4 | Sidebars: "show no more than two levels of hierarchy"; let people hide it; row height and glyph size follow the sidebar size in System Settings (small, medium, large); icons use the system accent colour; "avoid putting critical information or actions at the bottom of a sidebar". | [documented] U4 | A sidebar of at most two levels (section, then repository). Do not hard-code row height or an icon colour. |
| F5 | Tables on macOS: "let people click a column heading to sort"; "let people resize columns"; "consider alternating row colors"; keep row text succinct; "an ellipsis in the middle of text" preserves both ends (good for paths); use an outline view for hierarchy. | [documented] U5 | The worktrees list becomes a `Table` with sortable, resizable columns and middle-truncated paths. |
| F6 | Settings: "minimize the number of settings"; good defaults; options for a task belong "in the screens they affect"; on macOS the Settings item lives in the app menu with Command-Comma; panes in a toolbar; "restore the most recently viewed pane". | [documented] U6 | Few settings, in a form. The Cleanup threshold already is a task setting: also offer it on the Cleanup screen (4.6.5). |
| F7 | Type: macOS default size 13 pt, **minimum 10 pt**; "macOS doesn't support Dynamic Type"; text styles on macOS: Body 13, Callout 12, Subheadline 11, Footnote 10, Caption 1 and 2 10, Title 3 15, Title 2 17, Title 1 22; avoid light weights. | [documented] U7 | People cannot enlarge text on macOS, so the size we ship is the size they get. Today's `.caption` and `.caption2` text is at the 10 pt minimum [inferred: assumes SwiftUI's `.caption` and `.caption2` resolve to the HIG's 10 pt Caption styles; checked in UI-0]. Use 13 pt for content, 11 pt as the floor (4.3). |
| F8 | Accessibility: contrast at least 4.5:1 for text up to 17 pt, and a higher-contrast scheme when Increase Contrast is on; macOS controls 28 pt by default, **20 pt minimum**; "convey information with more than color alone"; Full Keyboard Access; Reduce Motion; label everything for VoiceOver. | [documented] U8 | Chips carry an icon and words. Every clickable thing is at least 20 pt, preferably 28 pt, tall. |
| F9 | Colour and Dark Mode: semantic system colours adapt to light, dark and Increase Contrast; do not redefine their meaning; do not hard-code values. | [documented] U9, U10 | Use system colours for status. Brand colours only for the mark (4.9). |
| F10 | Alerts: for "an uncommon destructive action that people can't undo"; do not alert for "common, undoable actions"; button titles are specific verbs, not OK; Cancel on the leading side; the default button on the trailing side; Escape or Command-Period cancels. | [documented] U11, U16 | Removal confirmation uses a verb ("Remove Worktree"), Cancel on the left, Escape cancels. Pause and Resume are undoable and stay light. |
| F11 | Loading and progress: show something as soon as possible; prefer determinate progress; keep it moving; offer Cancel when stopping is safe; "avoid vague terms like loading". | [documented] U12, U13 | Show cached rows with an "Updated" time while refreshing. Name the task: "Checking what is in this worktree…". |
| F12 | Toolbars: every toolbar item should also be a menu command; the system manages the overflow. Menus: provide a Window menu even with one window. | [documented] U14, U1 | Each toolbar button gets a menu command and a shortcut (4.8). |

### 2.3 SwiftUI and AppKit facts ([U20 to U36](app-ui-sources.md))

| # | Finding | Label | Consequence here |
|---|---|---|---|
| F13 | `MenuBarExtra` (macOS 13+) has a menu look by default and a `.window` style that "renders its contents in a popover-like window". For "more complex or data rich" extras use `.window`. For menu-bar-only apps set `LSUIElement`. "An app that only shows in the menu bar will be automatically terminated if the user removes the extra from the menu bar." | [documented] U20, U21, U35 | Keep `.window` for the popover. Closing the last window must not quit the app: an acceptance check (4.11). |
| F14 | `Window` (macOS 13+) is "a single, unique window", listed in the Window menu, opened with `openWindow(id:)`. `WindowGroup` makes many windows. `defaultSize`, `windowResizability` (macOS 13+) set size; `defaultLaunchBehavior` and `restorationBehavior` are **macOS 15+**. | [documented] U22, U24, U29 to U31 | Use one `Window` scene with `defaultSize` and a `frame(minWidth:minHeight:)`. The package targets macOS 14, so the macOS 15 modifiers need `#available` guards or a floor change (6.6). |
| F15 | `NavigationSplitView` (macOS 13+) with `navigationSplitViewColumnWidth(min:ideal:max:)` for the sidebar; "if you specify a width that the current presentation environment doesn't support, SwiftUI may use a different width". `Table` (macOS 12+) scrolls vertically and, on macOS, horizontally. `inspector(isPresented:content:)` is macOS 14+. | [documented] U25 to U28 | All available at the package's macOS 14 floor. Treat widths as preferences and test them on a real Mac. |
| F16 | `Settings` scene (macOS 11+) enables the Settings menu item. `openSettings` and `SettingsLink` are macOS 14+. From a menu bar app they are unreliable: the old selector stopped in macOS 14, `openSettings` "currently works on macOS 15, but doesn't work on macOS Tahoe (26)", a window "can't become selected when there's no Dock icon", and the author's workaround is to switch the activation policy to `.regular`, activate, open, then return to `.accessory`. | [documented] U23, U32; one author's report U40 (not Apple) | Do not depend on the `Settings` scene being openable from the popover. Make Settings a sidebar item of the main window (4.5), and open the window itself with the policy switch (4.11). The `openWindow` plus `NSApp.activate()` problem is also reported on Apple's forums ([unverified], snippet only, U43). |
| F17 | A `.window` `MenuBarExtra` with a `ScrollView` can lay out wrongly; a forum reply suggests `.fixedSize(horizontal: false, vertical: true)`. There is no built-in programmatic dismiss in the pages read; a library adds one. | [unverified] U41, U44 | Matches [#223](https://github.com/dills122/tadpole/issues/223). Keep the popover content short enough never to need a scroll view (a row cap that depends on the attention card, 4.2), and size the rest from content. If dismissing the popover from code proves impossible, fall back to `NSStatusItem` plus `NSPopover` (4.11). |
| F18 | `NSPopover` is `transient` (closes on most interaction) or `semi-transient`, can be positioned from the status button and detached; a blog reports `contentSize` acts as a maximum. | [documented] U34; the blog claim [unverified] U45 | The AppKit fallback gives programmatic `performClose`. |
| F19 | SwiftUI `Table` on macOS has reports of slow scrolling and updates, from "about 100 entries" growing, some caused by the app's own code, replies disagree on whether it is fixed; an NSTableView wrapper is the fallback people use. | [unverified] U42 (snippets) | 13 to 200 rows is probably fine [inferred]. Keep row values precomputed and light (our presentations already are), and check scrolling on a real Mac with 200 fake rows before relying on it. Fall back to an `NSViewRepresentable` table only if that check fails. |

### 2.4 How well-known open-source menu bar utilities are built (code read, [U50 to U54](app-ui-sources.md))

| App | Click on the icon | Content size | Main or settings window | Dock icon |
|---|---|---|---|---|
| **Stats** (exelban) | a custom `NSPanel` popup per module (`PopupWindow: NSPanel`) | **280 × 300 pt** plus 8 pt margins and a 42 pt header; process rows 22 pt | settings: **540 × 480** content with a **180 pt** sidebar, AppKit | `.accessory` by default; `.regular` only when the user opted in and a main-capable window is visible |
| **Maccy** (p0deje) | a floating `NSPanel` (not a popover), placed under the status item or at a saved position | default **450 × 800 pt**, user-resizable, size saved; opens at the content height up to the saved height | separate settings panes, 350 to 500 pt wide | `LSUIElement` |
| **Ice** (jordanbaird) | a menu bar manager; how its icon click works was not read | settings window **default 900 × 625**, **min 825 × 500**, `contentSize` resizability; sidebar **190 / 210 / 230 pt** with row height **26 / 32 / 34 pt** by the system sidebar size; `NavigationSplitView` | a SwiftUI `Window` scene | switches the activation policy to bring the window forward; first activation goes through the Dock process |
| **Rectangle** (rxhanson) | an `NSMenu` on the status item | a menu, no popover | a separate settings window | `LSUIElement` |
| **MonitorControl** | `statusItem.menu = menu`, an `NSMenu` with custom items | a menu | a Preferences window with panes | `LSUIElement` |

What this shows [inferred from the table]: the apps that keep content in the tray keep it **small and fixed** (Stats at about 296 pt wide) or treat it as a **launcher-like panel** (Maccy); every app with real configuration puts it in an **ordinary resizable window** of roughly **800 to 900 pt wide, 500 to 625 pt tall** with a sidebar of **180 to 230 pt**; none stacks a three-level app inside its tray surface. Apps that need a window while accessory switch activation policy at runtime (Stats, Ice). This is a sample of five; it is not a survey.

## 3. Options

| | **A. Popover only, made bigger** | **B. Popover as summary plus a resizable main window (recommended)** | **C. Full window app** |
|---|---|---|---|
| Shape | keep the one `MenuBarExtra`, widen to about 420 and raise the height cap to about 640 | a small summary popover, plus one `Window` scene for all work | a normal app: Dock icon, one main window; the menu bar item shrinks to status and Quit or goes away |
| Owner's complaint ("small, hard to use and see") | partly: bigger text and width, still one narrow column and no table | fixes it: room, a table, a sidebar, a stable layout | fixes it |
| 13 to 200 worktrees | a long scroll of rows, no columns, no sort, no search | a sortable, searchable `Table` | same as B |
| HIG fit | strains F1 (a popover for a complex app), F2 (warnings and destructive steps in a popover), F3 | follows F1 to F3: the popover is a small summary, work is in a window | follows F3; ignores that Tadpole is a background service the user does not run all day |
| Destructive flows | stay inline in a popover that closes on an outside click | sheets in a window | sheets in a window |
| Fits the product ("a background app with a tray icon and a basic UI", [first-release.md](../first-release.md)) | yes, but cramped | yes: first-release already says "closing the window leaves management running" and lists "shortcuts to Add repository, Review cleanup and Settings" on the tray | weakest: a permanent Dock icon and Command-Tab entry for a utility |
| Hardest technical part | `.window` popover sizing (#223) and scroll bugs (F17); no dismiss API | opening and focusing a window from an accessory app on macOS 26 (F16, 4.11) | none: a regular app activates normally |
| Effort | S to M | L (stages in section 5) | L, same screens as B plus Dock and quit behaviour |
| Reversibility | n/a | one line (the activation policy) turns B into C; the window code is identical | going back to B means adding the popover |
| Verdict | **reject**: it keeps the cause of the complaint | **recommend** | **keep as a switch**, not the default (6.1) |

Why not A: the work to make a popover do a window's job (resize, sort, search, safe destructive steps) is the work of building a window, and a popover still closes when a person clicks away. Why not C as the default: it is the lowest-risk to build, but it changes what the product is without the owner asking, and B reaches C by flipping the activation policy if the macOS 26 activation work (4.11) turns out too fragile.

## 4. Recommendation: option B

### 4.1 The shape

```
 menu bar icon ──click──►  POPOVER (summary, 360 pt)  ──"Open Tadpole"──►  MAIN WINDOW (1100 x 680)
   (template mark)          status, attention, repos,                        sidebar | table | inspector
                            free space, 4 actions                            sheets for every confirmation
                                                                               ⌘, → Settings (a sidebar item)
```

One shared `AppModel` feeds both surfaces. The popover reads; the window reads and acts. Closing either loses nothing, because dialog state lives in the model, as it does now (`Views.swift` comment on inline dialogs).

### 4.2 Exact sizes [PROPOSED]

All sizes are points. "Evidence" says where a number comes from; where it says **[inferred]** it is a starting value to adjust after the owner has seen it on a real Mac.

| Thing | Value | Evidence |
|---|---|---|
| **Popover width** | **360** (today 320) | between Stats' 296 total and Maccy's 450 (U50, U51); room for a 13 pt repository name, a 11 pt second line and a trailing count without truncating common names [inferred] |
| **Popover height** | sized to content, **min 140, max 520** | 520 leaves clearance on a 13-inch laptop (about 800 pt of usable height under a 24 pt menu bar, U1) [inferred]; popover guidance says "only big enough to display its contents" (U2) |
| Popover padding | 16 horizontal, 12 vertical per group; 8 between lines | 4 pt grid (4.3) |
| Popover repository rows | **48** tall, two lines (13 pt name, 11 pt detail). **Row cap depends on the attention card**: with no card, show all if there are **6 or fewer**, else **5** plus a 28 pt "N more in the window" row; with the card, show all if **4 or fewer**, else **3** plus the "N more" row. The popover never scrolls | arithmetic below; the cap keeps the content under the 520 pt maximum so no `ScrollView` is needed (F17) |
| Popover height budget [measured arithmetic] | chrome without the card: header 44 + section label 24 + four action rows 4 × 28 = 112 + three 12 pt group gaps 36 = **216**. The attention card (about three text lines and a 28 pt button inside 12 pt padding, **88**) plus its gap 12 adds **100**, so chrome with the card = **316**. Row room under 520: 520 − 216 = **304** (6 rows = 288 fit; 5 rows + the 28 pt "more" row = 268 fit; 7 rows = 336 do not), and with the card 520 − 316 = **204** (4 rows = 192 fit; 3 rows + "more" = 172 fit; 5 rows = 240 do not). The owner's case (1 repository, attention card shown) is 316 + 48 = **364** | the 44, 28 and 48 pt values are 4.2's own; the 24 pt label and 88 pt card are [inferred] and are re-measured in UI-2 |
| Popover on a short display | rows allowed = floor((min(520, usable height − 40) − chrome) / 48), never fewer than 1; the "N more" row absorbs the rest | [inferred]; the 40 pt margin keeps the popover clear of the Dock and the screen edge |
| Popover height budget, measured in UI-2 (2026-12-08) [measured] | **Supersedes the arithmetic in the row above** (it left out the 16 pt insets): chrome without the card **247**, the card **106 plus its lines**, a row 48. Under 520 that is 5 rows without the card (not 6) and 1 or 2 with it. [docs/usability/ui-2/README.md](../usability/ui-2/README.md) | measured from the real layout by `PopoverSummaryLayoutTests` |
| Popover action rows | **28** tall | macOS default control size (U8) |
| **Main window default** | **1100 × 680** | fits a 1280 × 800 display with a Dock [inferred]; larger than Ice's 900 × 625 because ours holds a table plus an inspector (U52) |
| **Main window minimum** | **860 × 540** | sidebar 180 + table 640 + margins; near Ice's 825 × 500 minimum (U52) |
| Window resize and memory | resizable; remember size and position per launch | `defaultSize` sets only the first size; restoration is up to the system, and `restorationBehavior` needs macOS 15 (U29, U31); verify on a real Mac |
| **Sidebar** | **ideal 210, min 180, max 280**; row height from the system (do not set) | Ice 190 to 230 (U52), HIG sidebar sizes (U4), `navigationSplitViewColumnWidth(min:ideal:max:)` (U26) |
| **Inspector** | **ideal 320, min 280, max 420**, closed by default | `inspector` (U28) [inferred sizes]. At the default window, opening it leaves the table 570 wide, so the table scrolls sideways by about 70 pt (F15); acceptable, or hide the "Last active" column |
| **Table rows** | system row height at the regular control size (about 24 pt [inferred]); Overview cards 64; Cleanup rows 48 | the system table draws its own rows; check in item UI-4 |
| **Table columns (Worktrees)** | Branch 160 to 320 flexible; Coverage 100; Changes 90; Cleanup 120; Space 80 (right-aligned); Last active 90 | sum at minimum = 640 [measured arithmetic] |
| Sheets | **520** wide, content scrolls above a fixed button row, max **500** tall (was 600; **changed 2026-12-10, issue #603**: the smallest window is 540 tall, so a sheet is capped at that less a 40 pt margin and its content scrolls above the fixed buttons); the force sheet is **560** wide | the existing rule "buttons stay reachable" (`Views.swift`); [inferred] widths |
| **Page (every main-window screen)** | **full width of the pane**, `UISpacing.windowInset` (20) padding on all four sides, title and content on the same edges; one shared container, `ScreenPage` (`app/Sources/UI/PageContainer.swift`); no screen sets a page width (**added 2026-12-11, owner request FIX-PAGE-WIDTH**) | owner's preference: full width, left and right edges aligned with the table screens [unverified on a real screen]; frames measured offscreen by `PageWidthTests` |
| Settings page | form sections, ~~content column max **640**~~ **no maximum width** (**superseded 2026-12-11**, FIX-PAGE-WIDTH; the 720 pt cap on the other text screens is removed in the same change) | was: readable line length [inferred]; now the page row above |
| Hit targets | at least **20**, default **28** tall | U8 |
| Menu bar icon | the existing 18 pt template mark; attention state in 4.6.1 | [brand.md](../brand.md), U1 (24 pt bar) |

### 4.3 Type, spacing, shape

**Type scale.** Use SwiftUI's built-in text styles so the system fonts, weights and tracking follow the platform (U7). The sizes below are the HIG macOS table (U7); that SwiftUI's styles produce those sizes is [inferred] and is checked in item UI-0 by reading the resolved `NSFont` sizes.

| Use | Style (SwiftUI) | Size | Weight |
|---|---|---|---|
| Window or screen title (in content) | `.title2` | 17 | semibold |
| Sheet title, section header | `.headline` | 13 | bold |
| Row primary text, buttons, table cells | `.body` | 13 | regular, names medium |
| Explanations and second lines | `.callout` | 12 | regular, secondary colour |
| Chips, counts, timestamps, table headers | `.subheadline` | **11** | medium for chips |
| Paths, hashes, commands | `.system(.callout, design: .monospaced)` | 12 | regular; middle truncation |
| Numbers in columns | `.monospacedDigit()` | as above | so sizes line up |

**Rules.** The **floor is 11 pt** (Subheadline) for anything a person must read. **`.caption` and `.caption2` (10 pt) are not used for content**, only for a footnote that is repeated elsewhere. No light weights (U7). Secondary text uses the system secondary colour, which meets contrast in both appearances [documented as semantic colours, U9; the ratios are not computed here for system colours].

**Spacing** on a 4 pt grid: 4, 8, 12, 16, 20, 24. Window content inset 20; popover inset 16; between sections 20; between rows inside a group 8; chip height 20 with 8 pt horizontal padding; card corner radius 10; chip corner radius full (capsule). [PROPOSED, inferred from the 4 pt grid in common practice; no source gives these.]

### 4.4 Status chips: one vocabulary

A chip is **an SF Symbol plus words** (never colour alone, F8), in a capsule with a tinted background at about 15% of the system colour and text in the system colour or primary, whichever meets 4.5:1 in both appearances (checked in UI-0). **Healthy and neutral states are plain secondary text, not chips**: chips are for what needs a look, so a table of 200 rows is not a wall of badges [PROPOSED]. The wording follows the existing rule that only "managed" is worded as covered and nothing says "protected" ([CoverageExplanation](../../app/Sources/Enroll/CoverageExplanation.swift)).

| Fact (daemon field) | Words | Symbol | System colour | Shown as |
|---|---|---|---|---|
| Coverage `managed` | Covered | `checkmark.circle` | green | plain text with symbol (no capsule) |
| Coverage `pending` (+ reason) | Checking | `clock` | secondary | plain; tooltip: "A program is still using it" etc. (existing sentences) |
| Coverage `missed` | **Not covered** | `exclamationmark.triangle` | orange | **chip** |
| Coverage `unmanaged` on a linked worktree | Outside Tadpole | `minus.circle` | secondary | plain |
| Coverage `unmanaged` on the main checkout | Main checkout | `folder` | secondary | plain; Tadpole never manages it |
| Coverage `unknown` | Unknown | `questionmark.circle` | secondary | plain |
| Local changes `clean` | Clean | none | secondary | plain |
| Local changes `changes` | **Has changes** | `pencil.circle` | orange | **chip** |
| Local changes `unknown` | Changes unknown | `questionmark.circle` | secondary | plain |
| Cleanup `current` | Current | none | secondary | plain |
| Cleanup `needs_review` | **Needs review** | `eye` | orange | **chip** |
| Cleanup `ready_to_remove` | **Ready to remove** | `trash.circle` | accent (system) | **chip** |
| Presence `missing` | **Folder missing** | `xmark.octagon` | red | **chip** |
| Presence `volume_offline` | **Disk offline** | `externaldrive.badge.xmark` | orange | **chip** |
| Protection `main` or `locked` | Main checkout, Locked | `lock.fill` | secondary | plain, with a lock |
| Merge `included` (target) | In `main` | `checkmark` | secondary | plain; the target name is the daemon's |
| Merge `not_confirmed` | Not confirmed | none | secondary | plain; tooltip explains squash and rebase ([first-release.md](../first-release.md)) |
| Activity `idle` N days | Idle 12 days | none | secondary | plain; `active` shows "Active now" |
| Repository `paused` | **Paused** | `pause.circle` | orange | **chip** |
| Repository `moved` / volume offline | **Moved** / **Disk offline** | `arrow.triangle.turn.up.right.circle` / as above | orange | **chip** |

VoiceOver reads a chip as its words ("Not covered"), and the symbol is hidden from it (U8).

### 4.5 Navigation map

| Surface | What lives there | What never does |
|---|---|---|
| **Popover** (glance) | service state; attention summary (one line per kind, at most 3, "Review all"); repositories (name, worktree count, free space, a chip if something needs a look; at most 6, or 4 when the attention card shows, then "N more in the window"); four actions: **Open Tadpole**, **Review cleanup** (shown with the "ready" count when above zero), **Settings…**, **Quit Tadpole** | any removal or force removal; any dialog; the worktrees table; long text; sheets |
| **Main window sidebar** | **Overview**; **Needs attention** (badge); **Cleanup** (all repositories; badge = ready count); a **Repositories** section with one row per enrolled repository; an **App** section with **Launchers** and **Settings** | a third level |
| **Window: Overview** | repositories grouped by disk, free space, counts, chips, attention banner; Enroll button | per-worktree rows |
| **Window: a repository** | a segmented control in the toolbar: **Worktrees** (table, search, inspector), **Space**, **Cleanup** (this repository) | settings |
| **Window: Cleanup (all)** | every ready, needs-review and current worktree across repositories; review and remove | force removal |
| **Window: Needs attention** | grouped items with their next step | settings forms |
| **Window: Launchers** | plain-words launcher coverage (4.6.8) | removal |
| **Window: Settings** | the form (4.6.9); `⌘,` selects it | per-repository actions |
| **Sheets** (over the window) | enroll, pause, resume, remove from Tadpole, remove worktree, force remove, cleanup review | anything that is not a decision |

Navigation state is one value in the model (`MainSection`: overview, attention, cleanup, repository(id, tab), launchers, settings). The popover sets it before it opens the window, so "Review all" lands on Needs attention and a repository row lands on that repository.

### 4.6 Screens

All wireframes are ASCII at roughly true proportion. `[ ]` is a button or control, `( )` a chip, `>` a disclosure, `#` the selected row, `...` truncated text.

#### 4.6.1 Popover (360 wide)

Menu bar icon: the existing template mark. When the service is up and `attention > 0`, add a small filled dot after the mark [PROPOSED; needs a second template image or a composed `Label`, whether a label with an image and text renders in the menu bar is [unverified]]. Connection errors keep today's warning triangle.

```
+--------------------------------------------------+
|  (mark)  Tadpole                        Running  |  header, 44. "Running" = service connected
+--------------------------------------------------+
|  (!) 7 worktrees were made without Tadpole       |  attention card, only if attention > 0
|      They work, but each is a full copy.         |  12 pt secondary
|      [ Review ]                                  |
+--------------------------------------------------+
|  REPOSITORIES                                    |  11 pt, secondary, uppercase
|  treepool                         14 worktrees   |  48 tall rows
|  /System/Volumes/Data . 182 GB free   (Not co..) |
|  forage                            3 worktrees   |
|  /Volumes/Fast . 40 GB free                      |
|  ...                                             |
+--------------------------------------------------+
|  [ Open Tadpole ]                          Return|  28 tall rows
|  Review cleanup (2 ready)                        |
|  Settings...                                  ⌘, |
|  Quit Tadpole                                 ⌘Q |
+--------------------------------------------------+
```

Service down (today's banner, kept): the attention card becomes a red "Tadpole service is not running" card with the existing explanation and its **Start service** or **Open Login Items settings** button, and the repository section is replaced by "Showing nothing until the service answers."; "Open Tadpole" still works and shows the same banner in the window.

#### 4.6.2 Main window frame and Overview

```
+------------------------------------------------------------------------------------------+
| (o)(o)(o)   Tadpole                       [Enroll Repository...]  [Refresh]  [search]    |
+--------------------+---------------------------------------------------------------------+
|  Overview        # |  Overview                                                           |
|  Needs attention 7 |                                                                     |
|  Cleanup         2 |  (!) 7 worktrees were made without Tadpole.        [ Review ]       |
|                    |                                                                     |
|  REPOSITORIES      |  /System/Volumes/Data      182.4 GB free                            |
|  > treepool    14  |  +---------------------------------------------------------------+  |
|    forage       3  |  | treepool                                      [ ... ]  >      |  |
|                    |  | /Users/you/repos/treepool                                     |  |
|  APP               |  | 14 worktrees, 7 covered  (Not covered 7) (Ready to remove 2)  |  |
|  Launchers         |  +---------------------------------------------------------------+  |
|  Settings          |  /Volumes/Fast   40 GB free                                         |
|                    |  +---------------------------------------------------------------+  |
|                    |  | forage                                        [ ... ]  >      |  |
|                    |  +---------------------------------------------------------------+  |
+--------------------+---------------------------------------------------------------------+
```

Information design: one **card per repository** (64 pt) grouped under its disk, with the existing `ReposPresentation` text (`worktreesText`, `coverageChips`, `cleanupChips`) re-set as chips (4.4). The card's `...` menu keeps Pause, Resume and Remove from Tadpole (each opens a sheet). A paused repository shows a **Paused** chip and a single sentence: "New worktrees here use plain Git. Existing ones keep working." (from `SettingsPresentation.pausedText`, kept).

#### 4.6.3 A repository: Worktrees

```
+--------------------+------------------------------------------------------------------+--------------------+
|  ...sidebar...     | treepool  [ Worktrees | Space | Cleanup ]  (search...)           | Inspector      [x] |
|                    +------------------------------------------------------------------+ feature/login      |
|                    | Filter: [All] [Not covered 7] [Has changes 1] [Ready 2]          | Path               |
|                    +------------------------------------------------------------------+ /Users/.../login   |
|                    | Branch            Coverage       Changes    Cleanup         Space| Branch feature/..  |
|                    |  main  (lock)     Main checkout  Clean      Current             -| Head   4f2a91c     |
|                    |#feature/login     (Not covered)  Clean      (Ready to rem.)  1.2G| Coverage           |
|                    | fix/typo          (Not covered)  (Has chg)  (Needs review)   310M| Not covered. Made  |
|                    | agent-7           Covered        Clean      Current           12M| without Tadpole.   |
|                    | detached 4f2a91c  (Not covered)  Clean      Current          900M| Changes  Clean     |
|                    | ...200 rows scroll; headers sort; columns resize...              | Merge    In main   |
|                    +------------------------------------------------------------------+ Activity Idle 12d  |
|                    | 14 worktrees . 7 not covered . 2 ready to remove                 | Space 1.2 GB priv. |
|                    +------------------------------------------------------------------+ [Reveal in Finder] |
|                    |                                                                  | [Copy Path]        |
|                    |                                                                  | [Remove...]        |
|                    |                                                                  | > Advanced         |
+--------------------+------------------------------------------------------------------+--------------------+
```

> **Update 2026-12-08, owner feedback ([#330](https://github.com/dills122/tadpole/issues/330)): supersedes the column list and default sort above.** The first real look found the table opaque. The columns are now, in this order: **Worktree** (folder name in bold, the path under it in secondary text, cut in the middle, whole path on hover and in Copy Path), **Branch**, **Size** (the worktree's own space, "1.2 GB"; "Measuring…" only while the app is still asking, otherwise "Unknown" with the reason on hover, never "not measured" as a final state), **Last active** ("3 days ago", the date on hover; "Unknown" says why on hover), **State** (Clean, Has changes or Can't tell, symbol and words), then Coverage. The Cleanup column is gone from this table (the Cleanup screen groups by it; the "Ready to remove" filter chip stays). Default sort: **Last active, oldest first**. Pictures: [usability/ui-cleanup-table](../usability/ui-cleanup-table/).

> **Storage columns, staged behind a switch ([#1002](https://github.com/dills122/tadpole/issues/1002), part of alpha.8).** The table above and the Space screen below stay as they are. `defaults write io.github.dills122.tadpole tadpole.worktrees.storage -bool true` adds a **Storage** toggle to Worktrees. Turned on, **Private**, **Shared** and **Reclaimable** take the place of Size, from the list the table already has, with Scan all, Stop and "What these numbers are" above the table and each worktree's scan details, reasons and advice in the inspector. Nothing is walked until asked. In a narrow window the other columns give way before Worktree, State and Coverage do. `defaults delete io.github.dills122.tadpole tadpole.worktrees.storage` goes back. Either command takes effect the next time Tadpole is opened.

- **Columns** (default): Branch (with a lock for main or locked), Coverage, Changes, Cleanup, Space (private bytes, right-aligned, `monospacedDigit`), Last active. Optional: Merge, Reclaimable, Path (middle truncation, F5). Every header sorts; clicking again reverses (F5).
- **Default sort** [PROPOSED]: Cleanup group (Ready to remove, then Needs review, then Current), then Last active oldest first, so the worktrees most likely to be removable are on top. The person's choice is remembered.
- **Search** filters by branch and path, as the person types; **filter chips** are shortcuts for the three questions people ask (not covered, has changes, ready to remove).
- **Inspector** replaces today's per-row `DisclosureGroup`: the same details the presentation already builds (`WorktreesPresentation.Detail`: path, branch, head, coverage, local changes, merge, activity, cleanup reasons, space) as a labelled list with selectable text. Actions: Reveal in Finder, Copy Path, **Remove…** (opens the review sheet). **Advanced** (collapsed) holds **Force remove…**, with the existing warning that it skips Git's check and is a separate step ([RemoveViews.swift](../../app/Sources/Remove/RemoveViews.swift)).
- **Footer line** is a one-line count, **not** an action bar (F3); actions are in the toolbar and the context menu (Remove…, Reveal, Copy Path).
- **Rows missing or offline** are dimmed with the Folder missing or Disk offline chip and cannot be removed from here.
- A repository with only the main checkout shows the empty state in 4.7.

#### 4.6.4 A repository: Space

The facts, wording and limits stay as in `SpacePresentation`; the layout changes so they are readable.

```
+-------------------------------------------------------------------------------------------------+
| Space   (i What these numbers are)                                         [ Scan all ]         |
+-------------------------------------------------------------------------------------------------+
| Worktree        Private bar     Private  Shared   Reclaimable   Ignored folders                 |
| feature/login   [#########]     1.2 GB   40 MB    about 1.1 GB  [ Scan ]                        |
| fix/typo        [##]            310 MB   40 MB    about 300 MB  node_modules 2.1 GB (at least)  |
| agent-7         [ ]             12 MB    40 MB    about 10 MB   Not scanned                     |
| old-spike       Space not measured (3 files)                                                    |
+-------------------------------------------------------------------------------------------------+
```

- A `Table` sorted by private bytes (largest first), with an **inline bar** scaled to the largest row. The bar is a visual aid only; the number beside it is the fact.
- The four-line explanation ("What these numbers are") moves behind an **(i) popover button**; it is not always-on 10 pt text. Its sentences stay exactly as in `SpacePresentation.noticeLines`.
- **Scan** (the bounded walk of ignored folders; never changes a file) per row or for all. While a scan runs: a determinate bar if the scanner reports a count, else indeterminate with "Scanning ignored folders in feature/login…"; **Stop** is offered because a scan changes nothing.
- "Space not measured" rows keep their words: **never `0 B`** ([alpha gap 3](../alpha.md), `WorktreesPresentation.isUnmeasured`).
- Per-folder rows (logical and allocated size, hard links) appear in the inspector for the selected worktree after a scan, as they do now; no per-folder physical number is invented.

#### 4.6.5 Cleanup (all repositories, or one)

```
+---------------------------------------------------------------------------------------------------------+
| Cleanup  (Repository: All v)  [ ] Show current       3 selected . about 1.4 GB   [ Review removal... ]  |
+---------------------------------------------------------------------------------------------------------+
| READY TO REMOVE                                                          [ Select all ready ]           |
|  [x] feature/login   treepool   idle 41 days, merged into main        about 1.1 GB                      |
|  [x] agent-3         treepool   idle 33 days, merged into main        about 300 MB                      |
|  [ ] spike-1         forage     idle 60 days, merged into main        space not measured                |
| NEEDS REVIEW                                                                                            |
|      fix/typo        treepool   local changes, not merged             Cannot be selected here           |
| Sizes are estimates. The amount freed is measured after removal and can differ.                         |
+---------------------------------------------------------------------------------------------------------+
```

> **Update 2026-12-08, owner feedback ([#330](https://github.com/dills122/tadpole/issues/330)): supersedes the wireframe rows above.** Cleanup is a table with the same columns as Worktrees (a leading checkbox, Worktree with its path, Branch, Size, Last active, State), sortable by clicking a header (default Last active, oldest first, inside each group). Each row has **one plain line** saying why ("Merged into main, clean, idle 21 days") and, for a worktree that cannot be selected, a **short reason in words** ("Has uncommitted changes", "Used recently", "Not merged into main", "Locked") instead of "Cannot be selected here". The service's raw evidence words ("idle beyond threshold, integration confirmed", the estimate for what removal frees) sit behind a small **Details** line per row. Safety is unchanged: what is selectable, the preview, the review sheet and the confirmation are the service's and the app's existing rules. Pictures: [usability/ui-cleanup-table](../usability/ui-cleanup-table/).

- The **primary action sits in the toolbar** with the selection summary beside it (F3). The estimate shown before review is what the daemon says (`combinedEstimateBytes` or the preview), never a client-side sum ([CleanupPresentation](../../app/Sources/Cleanup/CleanupPresentation.swift) rule kept).
- **Current** worktrees are hidden unless **Show current** is on. Needs review rows are visible but unselectable, with the reason in words.
- A per-repository **"Flag after [30] days idle"** stepper is offered here as well as in Settings (F6); it uses the existing `settings.set`.
- The review is a **sheet** (4.6.6), then a result list: removed, skipped and failed shown separately ([first-release.md](../first-release.md)). Navigation away stays locked while a removal runs or its result is unread (`AppModel.navigationLocked`, kept).
- While removing: an indeterminate bar and "Removing 3 worktrees…" (the daemon call is one request, so per-item progress is not available [inferred, `cleanup.remove`]). No Cancel once the request is sent, and the sheet says so.

#### 4.6.6 Remove confirmation (one worktree) and force remove

Two separate sheets, as today (`RemoveFlowView`): the normal one, and a force one reached only after the normal removal failed, or from Advanced in the inspector. **Neither runs without the person pressing the destructive button; neither has a default Return action that deletes** (F10).

```
+---------------------------------------------------------+
|  Remove this worktree?                                  |
|                                                         |
|  /Users/you/repos/treepool-feature-login                |  monospaced, middle-truncated
|                                                         |
|  (trash) This deletes the worktree's folder and the     |
|          files in it. The branch is kept.               |
|                                                         |
|  Nothing would be lost: no uncommitted files, no        |
|  commits that exist only here.                          |
|     -- or --                                            |
|  You would lose:                                        |
|    - 3 uncommitted files                                |
|    - 2 commits that are on no other branch              |
|  Contains another repository: vendor/lib                |
|                                                         |
|  Frees about 1.1 GB (estimate).                         |
|  (i) Tadpole could not check one process list entry...  |  existing processNote, shown when present
|                                                         |
|  Not what you meant?  Pause, Remove from Tadpole and    |
|  Remove worktree are three different things. (more)     |
|                                                         |
|                          [ Cancel ]  [ Remove Worktree ]|  Cancel leading; destructive style
+---------------------------------------------------------+
```

- Title and button use the verb ("Remove Worktree"), not "OK" (F10). Escape cancels. Return does **not** confirm while there is anything at risk.
- A sheet, not SwiftUI's `confirmationDialog` (U33), because the preview is long and variable [inferred]; the button rules are the alert rules (F10).
- The text is the daemon's preview, worded by the existing types (`RemoveWorktreeModel`, `RemovalChoice`, `OtherChoicesBlock`); only the layout changes.
- **Force** sheet: a red header "Force remove skips Git's safety check and cannot be undone", the same lists, then **"Type the full path to confirm"** with the exact path shown above the field; **Force Remove** stays disabled until the text equals the path (`ForceRemoveModel.canConfirm`). No keyboard shortcut and no menu command exist for force remove.
- While the preview loads: "Checking what is in this worktree. Nothing is deleted." with an indeterminate bar and a Cancel (the check changes nothing).

#### 4.6.7 Needs attention

Today every `missed_coverage` item is its own line, so the owner's one repository shows "7 need attention" for what is one situation. Group client-side by kind and repository, with the individual worktrees one click away.

```
+---------------------------------------------------------------------------------+
| Needs attention                                                                 |
+---------------------------------------------------------------------------------+
| (!) 7 worktrees in treepool were made without Tadpole                     >     |
|     They work normally. Each has its own full copy of the files, so they do     |
|     not save disk space. Nothing is changed or moved in them.                   |
|     If new worktrees keep showing up here, check that the Tadpole shim is first |
|     on PATH for the program that makes them.   [ Show worktrees ]  [ Launchers ]|
| (!) The Tadpole shim is not first on PATH                                 >     |
|     /usr/local/bin/git runs before the shim in ~/.tadpole/shimbin, so new       |
|     worktrees will not use Tadpole.                                             |
|     [ Copy the PATH line ]   (i This app checks its own PATH; a terminal or     |
|                               an agent program can differ.)                     |
| (!) Free space is low on /System/Volumes/Data                             >     |
|     [ Open Cleanup ]                                                            |
+---------------------------------------------------------------------------------+
```

- The kinds and their next steps are the existing `AttentionLine`s (service down, shim not first or missing, `low_space`, `volume_offline`, `repo_moved`, `missed_coverage`, `daemon_trouble`); this screen groups `missed_coverage` and adds a button per next step that already exists (open the filtered worktrees, open Cleanup, copy a command). Proposed copy for the `missed_coverage` group is in the wireframe above; it restates `missedExplanation` ("a full copy of every file, nothing changed or moved") in fewer words and **needs the owner's approval of the wording** because changing it means updating tests that assert the current sentences (item UI-8). [PROPOSED]
- The count on the sidebar badge and in the popover is the **number of groups needing a look**, not the number of items, with the item count in the group title ("7 worktrees"). [PROPOSED; the daemon's `attention` array is unchanged.]

#### 4.6.8 Launcher coverage, in plain words

> **Layout superseded 2026-12-15 (owner decision, [brief](../brief.md#2026-12-15-owner-decisions-a-lighter-launchers-page-and-settings-page-s132)).** The window's Launchers page no longer shows the two lists drawn below. Each program is one row, with what the service saw merged into it, one short line and at most one button. The rest of the row is under an inline "Details" disclosure. "Your worktrees" is one summary line with "Why not all?" folded under it, together with "Handed to plain Git". The question heading is dropped. The wording rule, the sentences and the footnote below are unchanged and still apply word for word. The mockup below is kept as the record of the earlier layout.

What this screen answers: "Which of the programs that make my worktrees are making them through Tadpole?" The facts and the rule are unchanged (`CoverageExplanation`: only `managed` is worded as covered; everything else is "not covered, or not known to be"); the words and order change.

Today the screen opens with "N of M worktrees are covered. The rest are not, or are not known to be." and per-launcher labels "Seen using Tadpole", "Not seen yet", "Being checked", "Bypasses Tadpole", "Not known". [PROPOSED] rewrite:

```
+---------------------------------------------------------------------------------+
| Launchers                                                                       |
| Which programs make your worktrees, and does Tadpole see them?                  |
+---------------------------------------------------------------------------------+
| Tadpole saves disk space only for worktrees made through its Git shim. This     |
| page shows what it has actually seen.                                           |
|                                                                                 |
| YOUR WORKTREES                                                                  |
|   7 of 14 were made through Tadpole.                                            |
|   7 were not. They work normally, but each is a full copy.                      |
|                                                                                 |
| PROGRAMS                                                                        |
|   Claude Code      Seen using Tadpole       Worktrees it makes go through       |
|                                             Tadpole.                            |
|   Orchestrator     Not seen in 7 days       Not seen making a worktree in the   |
|                                             last 7 days. Until it does,         |
|                                             assume it bypasses it.              |
|   Terminal git     Being checked            Waiting for a program that is still |
|                                             using it. Not covered yet.          |
|                                                                                 |
| HANDED TO PLAIN GIT                                                             |
|   12 requests ran plain Git instead, because the repository uses sparse         |
|   checkout (9) or because --force was used (3). Git made those worktrees        |
|   correctly; they are not shared.                                               |
|                                                                                 |
| (i) "Covered" means Tadpole saw the worktree made through its Git shim. It is   |
|     not a promise about worktrees made some other way.                          |
+---------------------------------------------------------------------------------+
```

Changes from today, each deliberate: a one-sentence purpose first; "your worktrees" before "programs"; the counts as two plain sentences; the reason a request went to plain Git is joined to its count; the footnote kept verbatim ([`footnoteText`](../../app/Sources/Enroll/CoverageExplanation.swift)). Launcher names, states and delegation reasons come from the daemon and are not renamed here. The line "assume it bypasses it" is the existing `missed` sentence and is not softened. **Reworded 2026-12-09 (owner answer L5, [launcher-setup](launcher-setup.md) question 5):** the label "Not seen yet" is now "Not seen in 7 days" and the detail starts "Tadpole has not seen it create a worktree through the Git shim in the last 7 days."; programs that are not installed are to be hidden, which needs the launcher detection of `tadpole launchers list --json` and is built with the app's Launchers section (the CLI text already hides them).

#### 4.6.9 Settings

> **Layout superseded 2026-12-15 (owner decision; recorded in [the brief](../brief.md) by [#872](https://github.com/dills122/tadpole/pull/872)).** Settings shows its everyday controls first, each with one short line: start at login, the idle days and the daily update check. The rarely changed parts (low free space, paused repositories, cleanup details, the Git shim, what an update check sends, help and information) are each folded behind one line that says their current value. They start folded each time the page is opened. A part that needs a look (a volume below its minimum, the shim not first or missing) carries a marker and opens itself. The service being down and errors are said above everything. Every sentence is kept word for word. The form below is kept as the record of the earlier layout.

> **Settings B, staged behind a switch ([#1000](https://github.com/dills122/tadpole/issues/1000), part of alpha.8).** The layout above stays the default until the new one passes the Mac checks ([#1005](https://github.com/dills122/tadpole/issues/1005)). `defaults write io.github.dills122.tadpole tadpole.settings.layout groups` shows four headed groups instead: General (start at login), Cleanup (the idle days typed as a number from 1 to 10,000, with every sentence of "Cleanup details"), Low free space (unfolded) and Updates (the full note in sight). Paused repositories, the Git shim and help stay folded below, and About stays, until their new homes are confirmed. `defaults delete io.github.dills122.tadpole tadpole.settings.layout` goes back.

A grouped `Form` in the window (not a separate `Settings` scene, see F16 and question 6.2), in the order of what people change. Few settings, good defaults (F6).

```
+---------------------------------------------------------------------------------+
| Settings                                                                        |
+---------------------------------------------------------------------------------+
| CLEANUP                                                                         |
|   Flag a worktree as idle after   [ 14 ] days   (stepper)                       |
|   A worktree with no activity for 14 days counts as idle. Idle alone never      |
|   makes a worktree ready to remove.                                             |
|   2 repositories use their own number.                                          |
| LOW DISK SPACE                                                                  |
|   When space is low   ( Warn only | Decline new worktrees )                     |
|   Warn only: low free space shows a warning and nothing is blocked.             |
|   /System/Volumes/Data   182 GB free     Minimum [ 20 ] GB   [Clear]            |
|   /Volumes/Fast           40 GB free     Minimum [  -  ] GB                     |
| PAUSED REPOSITORIES                                                             |
|   forage          [ Resume... ]                                                 |
| GIT SHIM                                                                        |
|   The Tadpole shim is first on this app's PATH (~/.tadpole/shimbin).            |
|   This app checks its own PATH. A terminal or an agent program can differ.      |
| TADPOLE SERVICE                                                                 |
|   Running.   [ Copy "treepool service stop" ]                                   |
+---------------------------------------------------------------------------------+
```

Behaviour and text are `SettingsPresentation` as it is; the layout moves from stacked captions to a form with numeric steppers and clear-button rows. Each change saves on commit (the existing `settings.set` calls) and shows an inline "Saved" or the error beside the control. The service section is shown only when it needs the person's action, as now.

#### 4.6.10 Enroll, pause, resume, remove from Tadpole

These stay as the existing dialogs (`RepoDialogView`) re-hosted as **sheets** (520 wide): Enroll opens a **native folder picker** first (the existing `NSOpenPanel` button becomes the primary route, with the path field below it), then the review with the coverage block, then the confirm. Pause and Resume are undoable and use one sentence plus a button, not an alert (F10). Remove from Tadpole keeps its "does and does not" lists.

### 4.7 Empty, loading and error states

| State | Where | What the person sees |
|---|---|---|
| **No repositories** | Overview, popover | an illustration-free empty state: the mark at 48 pt, "No repositories yet", one sentence "Enroll a repository to start managing its worktrees.", and a **[ Enroll Repository… ]** default button. Popover shows the same sentence and a button that opens the window. |
| **Only the main checkout** | Worktrees | "No other worktrees yet. Tadpole shares disk between worktrees you create with `git worktree add`." and the main checkout row. |
| **No cleanup candidates** | Cleanup | "Nothing is ready to remove." plus the idle threshold sentence and a link to Settings. |
| **Nothing needs attention** | Attention, popover | "Nothing needs your attention." with a check symbol; the popover omits the card. |
| **First load** | any list | the rows area shows a small `ProgressView` with the task named ("Reading repositories…"), not the word "Loading", and the toolbar stays usable (F11). |
| **Refresh** | any list | the last rows stay; a quiet "Updated 14:02" in the footer line changes; an inline "Could not refresh: …" banner (orange) if it failed, with the old data still shown (today's `loadError` behaviour, kept). |
| **Service down or incompatible** | popover and window | the existing `ConnectionBanner` text, now a full-width banner above the content, with its **Start service** or **Open Login Items settings** button; all lists show the last data dimmed or an empty state "Showing nothing until the service answers". |
| **Disk offline, folder missing, repository moved** | rows | chips (4.4); the row is dimmed; removal is disabled with the reason as a tooltip. |
| **Long action** | sheets | an indeterminate bar with a named task; Cancel only where the work changes nothing (preview, scan); never a Cancel that pretends to undo a removal (F11). |
| **Failure of an action** | sheets | a red result row with the daemon's message and a **Done** button; partial results listed per worktree (removed, skipped, failed) as the cleanup result does now. |

### 4.8 Keyboard shortcuts [PROPOSED]

Custom shortcuts only where needed (U16). Every toolbar item is also a menu command (F12). Standard shortcuts are not repurposed.

| Shortcut | Action | Where |
|---|---|---|
| `⌘,` | Settings (selects the Settings sidebar item; opens the window if closed) | anywhere, standard (U16) |
| `⌘1` to `⌘4` | Overview, Needs attention, Cleanup, Launchers | window |
| `⌘F` | focus the search field | worktrees, cleanup |
| `⌘R` | Refresh | window |
| `⇧⌘E` | Enroll Repository… | window |
| `⌘⌫` | Remove Worktree… (opens the review sheet, never deletes) | a selected worktree |
| `⌥⌘I` | Show or hide the inspector | worktrees |
| `⌘W` | close the window (the app keeps running) | window |
| `⌘Q` | Quit Tadpole | popover and window |
| `Esc`, `⌘.` | Cancel a sheet or a preview | sheets (U11, U16) |
| `Return` | the default button, **except** the destructive button of a removal sheet | sheets |
| Arrow keys, `Space`, `Tab` | move through the sidebar, table and sheet controls (system behaviour, Full Keyboard Access) | all |

No shortcut or menu command exists for **force remove**. A global hotkey to open Tadpole is not proposed (a custom global shortcut needs more than a window; ask first).

### 4.9 Dark and light, colour and contrast

- **Use system colours** for text, backgrounds, separators and status (F9). The window, popover and sheets follow the system appearance and Increase Contrast with no code (U9, U10).
- **The mark** switches by colour scheme as it does now (`BrandImages.mark(for:)`); the menu bar uses the template image so the system tints it.
- **Accent.** Do not override the system accent colour: sidebar icons and selection follow the person's choice (U4). The brand's Deep pine (`#164E38`) is for the mark and the empty-state mark only (6.5).
- **Brand colour contrast** [measured arithmetic, WCAG relative luminance, run here]: Deep pine on Warm ivory **8.75:1**; Light pine on Dark surface **10.11:1**; Sage (dark mode) on Dark surface **6.59:1**; Pond sage on Warm ivory **2.45:1** (fails 4.5:1 for text, so Pond sage is never used for text on ivory); Deep pine on Dark surface **1.56:1** (never put the light-mode mark colour on the dark surface; this is the kit's own "don't", [brand.md](../brand.md)). Ivory on Dark surface 13.67:1.
- Status text colours use the system colour of the same name (green, orange, red) **plus a symbol**; they are never the only signal (F8). UI-0 checks each chip's text against 4.5:1 in light, dark and Increase Contrast.
- Check **both appearances and Increase Contrast** for every screen before it is called done (checklist 4.10).

### 4.10 Accessibility checklist

Each item is testable by a person with the app on a Mac; the automatable ones are marked.

- [ ] **Text size** floor 11 pt for content; no `.caption` or `.caption2` for required reading (a grep test over `app/Sources`, automatable).
- [ ] **Contrast** 4.5:1 for text up to 17 pt in light, dark and Increase Contrast; chips checked (U8).
- [ ] **Not colour alone**: every status has a symbol and words (a presentation test that no chip lacks either, automatable).
- [ ] **Targets** at least 20 pt tall, 28 pt where space allows (U8).
- [ ] **Keyboard only**: every sidebar item, table row action, toolbar button, sheet button and menu is reachable with Full Keyboard Access on; tab order follows reading order; focus is visible (U8, U16).
- [ ] **VoiceOver**: each control has a label; chips read as words; the table announces column names and the selected row; the row actions menu says "Actions for <name>" as it does now; decorative images (the mark) are hidden (existing); sheet titles are announced when a sheet opens; a destructive button says what it deletes ("Remove worktree feature/login").
- [ ] **Escape and Command-Period** cancel every sheet and preview; Return never confirms a destructive step with data at risk (U11, U16).
- [ ] **Reduce Motion**: no animation is required to understand a state change; transitions are system ones (U8).
- [ ] **Window**: resizes down to the minimum without clipping controls; restores size and position; Mission Control and Stage Manager behave (system window, U3).
- [ ] **Popover**: reachable from the keyboard (the menu bar extra can be focused with Full Keyboard Access), closes on Escape, loses nothing when it closes (U2). [unverified: how a `.window` `MenuBarExtra` handles keyboard focus]
- [ ] **No time-boxed UI**: nothing auto-dismisses a result or error; results stay until Done (U8).

### 4.11 How the window opens from a menu bar app (the risky part)

1. **Scenes.** `MenuBarExtra { popover }.menuBarExtraStyle(.window)` and `Window("Tadpole", id: "main") { MainWindow(model:) }`, in that order, with `.defaultSize(width: 1100, height: 680)` and `.frame(minWidth: 860, minHeight: 540)` on the content. No `WindowGroup` (it can open several windows, and a forum thread reports a data-driven `WindowGroup` opening at launch, [unverified] U46) and no `Settings` scene (F16). If a `Settings` scene is added later, declare the `Window` scene **before** it: a second author in the same post found, on macOS 15.5, that a hidden `Window` declared after `Settings` made `openSettings()` "fail silently" and that moving it before made it "work perfectly" (U40, [documented] by that author, not by Apple).
2. **Opening.** The popover's **Open Tadpole** sets `model.section`, then runs: set the activation policy to `.regular`, wait about 100 ms, `openWindow(id: "main")`, `NSApp.activate()`. This is the sequence one author reports as working on macOS 15 and needing a hidden-window variant on macOS 26 (U40). Stats and Ice use the same idea (U51, U52). **Not tested here and not testable by a worker** ([usability pass 1](../usability/pass-1.md): screen capture and clicking are not available): item UI-1 ends with an owner click-check on the owner's macOS 26 Mac.
3. **Closing.** When the last Tadpole window closes (`NSWindow.willCloseNotification`), set the policy back to `.accessory`. The app keeps running with only the menu bar icon (F13 acceptance check: close the window, the icon stays and the service is untouched; first-release.md already says "closing the window leaves management running").
4. **Dismissing the popover** when the window opens: no built-in call was found in the pages read (F17). If closing the popover from code is not possible, switch the tray from `MenuBarExtra` to **`NSStatusItem` (U36) plus a transient `NSPopover` (U34)** hosting the same SwiftUI view (`NSHostingController`), which can be closed from code, at the cost of owning the status item code. Decide at UI-1 with a spike of one afternoon; the SwiftUI views do not change.
5. **Dock-click reopen.** With the window closed and the app `.accessory` there is no Dock icon; the reopen path is the menu bar icon (F1 says the icon may be hidden, so the Settings item `⌘,` and a "Show in Dock" setting are the second way in, question 6.1). `defaultLaunchBehavior` (macOS 15+) could present the window on a Dock-click, guarded by `#available` (U30).
6. **Packaging.** With a real bundle (item 6.1a), set `LSUIElement` true in Info.plist (U35) so the app starts as an accessory app; the runtime `.regular` switch above still applies. Until then the code's `setActivationPolicy(.accessory)` stays. [inferred: the two compose; no source tests the combination]

### 4.12 What stays and what is replaced

| Stays (models, presentations, tests) | Replaced or added (views and shell) |
|---|---|
| `AppModel`, `ReposModel`, `WorktreesModel`, `SpaceModel`, `CleanupModel`, `SettingsModel`, `RepoDialogModel`, `RemoveFlowModel` and their `…Presentation` types | `MenuBarContentView` (becomes the summary popover), a new `MainWindow` shell and sidebar, a `MainSection` navigation value |
| Every sentence builder: `CoverageExplanation`, `ActionConfirmation`, `RemovalChoice`, `SettingsPresentation.attentionLines`, `ConnectionBanner` | Table, inspector, sheets, chips and empty states (new view files) |
| The pure `…ListView(presentation:)` views and their render and snapshot tests | the list views are re-set; each target keeps its own `…View` and snapshot tests |
| Daemon calls, events, the protocol and goldens | nothing |

## 5. Staged implementation plan

The app is a Swift package ([`app/Package.swift`](../../app/Package.swift), macOS 14, targets `TreepoolClient`, `Repos`, `Worktrees`, `Enroll`, `Space`, `Cleanup`, `Remove`, `Settings`, `App`, and the `TreepoolMenuBar` executable). Current screens come from items 3.3 to 5.5, APP-WIRE-2 and the in-flight #223.

**Effort scale** (what one worker does in one PR). **S**: one target, under about 150 changed lines, pure tests. **M**: a screen with its presentation changes and tests, one or two targets. **L**: a new scene or a cross-cutting change that also needs a real-Mac check.

**Daemon, schema or protocol change: none, for every item below.** Everything reads fields `worktrees.list`, `repos.list`, `cleanup.candidates`, `diagnostics.status` and `settings.get` already return. Wishes that would **need** a daemon change are listed after the table and are not part of this plan.

**Test approach.** Behaviour in pure presentation types, tested as today (text snapshots under each target's `Tests/*/Snapshots`, fakes for sources). Views: render-smoke tests with `ImageRenderer` or an offscreen `NSHostingView` (the method #223 used). A short **manual click-check script per stage** for the owner, because no worker can click or screenshot the menu bar window (usability pass 1). Per the owner's 2026-12-07 rule (no benchmarks, no speculative extras), the 200-row check is a "renders and scrolls" smoke test, not a timing.

| Item | What | Owned paths (under `app/`) | Depends on | Effort | Tests | Daemon change |
|---|---|---|---|---|---|---|
| **UI-0** Tokens and shared parts | New target `TreepoolUI`: type styles, spacing constants, `StatusChip`, `EmptyStateView`, `InlineBanner`, a chip mapping from daemon enums to words, symbols and colours (4.4); check resolved `NSFont` sizes against 4.3 | `Package.swift` (one new target and the dependency lines), `Sources/UI/` (new), `Tests/TreepoolUITests/` (new) | none (start after the #223 fix merges, so the two do not edit the same `Views.swift` lines) | M | chip mapping table test (every enum case has words and a symbol; none is colour-only); contrast helper test over the system-colour pairs where computable; a grep test that no content text uses `.caption` or `.caption2` | none |
| **UI-1** Window shell and opening | `Window` scene, `MainSection` navigation value in `AppModel`, sidebar (`NavigationSplitView`), toolbar and menu commands, `openWindow` plus the activation-policy switch and its restore on close, the dismiss-the-popover decision (4.11 item 4) | `Sources/App/` (`AppModel.swift`, `Views.swift`, new `Window/`), `Sources/App/Main/TreepoolMenuBarMain.swift`, `Tests/TreepoolAppTests/` | UI-0 | **L** | `AppModel` tests: `open(section:)`, deep links from popover rows, `navigationLocked` still holds across sections; a render-smoke test of the shell; **owner click-check on macOS 26** (open, close, reopen, Dock icon appears and disappears, app survives closing the window) | none |
| **UI-2** Popover rebuilt as a summary | replace `MenuBarContentView` content with the summary (4.6.1): header, attention card, repository rows capped by the 4.2 height budget (6, or 4 with the card), four actions; remove inline dialogs and screens from it; menu bar attention dot if feasible | `Sources/App/Views.swift`, new `Sources/App/Popover/`, `Tests/TreepoolAppTests/` | UI-0, UI-1 | M | `StatusSummary` presentation tests (the type #223 adds; grouped attention line, "N more", empty and service-down variants); a pure test of the row-cap function (6 and 7 rows without the card, 4 and 5 with it, 0 rows, a short display) and a render-smoke at 360 pt width that checks the fitting height never exceeds 520 | none |
| **UI-3** Overview screen | repository cards grouped by disk, chips, row menu opening sheets | `Sources/Repos/` (`ReposView.swift`, a new overview view; `ReposPresentation` unchanged), `Tests/TreepoolReposTests/` | UI-0, UI-1 | M | existing `ReposSnapshotTests` unchanged and green; a render-smoke test per state (empty, loading, error, paused, offline) | none |
| **UI-4** Worktrees table and inspector | `Table` with sortable and resizable columns, default sort, search, filter chips, inspector, context menu; presentation gains sort keys and filter predicates (pure) | `Sources/Worktrees/`, `Tests/TreepoolWorktreesTests/` | UI-0, UI-1 | **L** | pure tests for sort keys (stable, unmeasured last), filters and search; existing `WorktreesSnapshotTests` kept (the `details` strings do not change); render-smoke with 200 fake rows; a manual scroll check on a real Mac, with a documented fallback to an `NSTableView` wrapper only if it fails (F19) | none |
| **UI-5** Cleanup screen | toolbar action, groups, show-current toggle, per-repo idle stepper, result list | `Sources/Cleanup/`, `Tests/TreepoolCleanupTests/` | UI-0, UI-1, UI-7 (sheet) | M | the existing model and presentation tests unchanged; new presentation tests for the toolbar summary text and the hidden-current rule | none |
| **UI-6** Space screen | table with inline bars, (i) popover for the notice, scan states | `Sources/Space/`, `Tests/TreepoolSpaceTests/` | UI-0, UI-1 | M | bar-scale function test (largest row = full, zero and unmeasured = empty with words); existing `SpacePresentation` tests unchanged | none |
| **UI-7** Sheets for removal and dialogs | host `RepoDialogView`, `RemoveFlowView`, cleanup review and force remove as sheets with the 4.6.6 layout and rules (Return never confirms with data at risk; verb buttons) | `Sources/Remove/`, `Sources/Enroll/` (views only), `Tests/TreepoolRemoveTests/`, `Tests/TreepoolEnrollTests/` | UI-0, UI-1 | M | existing model tests unchanged (these are the safety tests and are not weakened); new tests: the default button is not the destructive one when anything is at risk; the force button is disabled until the exact path is typed (already a model test, kept) | none |
| **UI-8** Attention and Launchers rewrite | group `missed_coverage` by repository, add per-item buttons; rewrite the coverage words (4.6.8) | `Sources/Settings/` (`SettingsPresentation` attention grouping), `Sources/Enroll/` (`CoverageExplanation`, `LauncherCoverageView`), their tests | UI-0, UI-1; **owner approves the new wording first** (6.4) | M | grouping tests; **updated** wording tests: every changed sentence is changed deliberately with the owner's approval, none deleted or skipped | none |
| **UI-9** Settings form | the grouped form with steppers and a saved state | `Sources/Settings/` (`SettingsScreen.swift`), `Tests/TreepoolSettingsTests/` | UI-0, UI-1 | S | existing `SettingsPresentation` tests unchanged; the commit-on-change path reuses the existing performer fakes | none |
| **UI-10** Keyboard, accessibility and appearance pass | menu commands and shortcuts (4.8), VoiceOver labels, the checklist in 4.10, light and dark and Increase Contrast review | `Sources/App/` (commands), small label edits across targets (coordinate through the orchestrator to avoid overlap) | UI-2 to UI-9 | S | the automatable checklist items (no small fonts, no colour-only chip); a written manual script for the rest | none |

**Order.** UI-0 and UI-1 first (everything depends on them; UI-1 carries the risk, so do it early). Then UI-2, UI-3 and UI-4 can run in parallel (different targets). UI-7 before UI-5. UI-8 waits for the owner's wording approval. UI-10 last. The owner can stop after UI-1, UI-2, UI-3 and UI-4 and already have a window, a summary popover and the worktrees table.

**What can be done without any daemon or schema change.** All of it. The grouping of attention items, the chip words, the default sort, the filters and the search are derived on the client from fields that exist today.

**Wishes that would need a daemon change (not planned, listed so they are not lost; file as issues if the owner wants them).**
- Per-item progress and Cancel for `cleanup.remove` (today one request; 4.6.5 uses an indeterminate bar).
- A server-side `worktrees.list` page or filter for repositories beyond a few hundred worktrees (the 200-row figure needs none).
- An `attention` item that already groups by kind and repository.
- A reason on `missed` coverage (today the app words it from the owner's re-share decision; [`missedExplanation`](../../app/Sources/Enroll/CoverageExplanation.swift) says so).

## 6. Open questions for the owner

Each has a recommended answer. On 2026-12-08 the owner approved the answers "as recommended" in one relayed phrase ([brief.md](../brief.md#2026-12-08-app-ui-design-approved-all-ten-section-6-answers-as-recommended), [S110](../sources.md)). Items 1 to 9 are marked **DECIDED** below with the recommended answer text kept as written. Item 10 had no recommendation and stays open.

1. **DECIDED (owner, 2026-12-08): as recommended.** **Dock icon while the window is open.** Recommended: show it only while a Tadpole window is open (switch to `.regular`, back to `.accessory` on close), as Stats does when opted in (U51). Alternatives: never show it (hard on macOS 26, F16, U40), or always show it (option C). Also: add a "Show Tadpole in the Dock" setting?
2. **DECIDED (owner, 2026-12-08): as recommended.** **Settings as a sidebar item or a separate `Settings` window.** Recommended: a sidebar item now (the `Settings` scene is unreliable from a menu bar app, F16), and `⌘,` selects it. A separate window is the HIG-conventional shape (U6) and can be added once the activation work is proven.
3. **DECIDED (owner, 2026-12-08): as recommended: the summary popover.** **Popover or plain menu on click.** HIG says a menu unless the content is too complex (F1). Recommended: the summary popover, because a grouped attention summary and per-repository free space do not fit a menu. Confirm, or ask for a plain `NSMenu` (like Rectangle and MonitorControl) with everything else in the window.
4. **DECIDED (owner, 2026-12-08): as recommended: the rewrite is approved.** **Wording changes.** Approve the plain-words rewrite of Launcher coverage (4.6.8) and of the grouped attention copy (4.6.7). They change sentences that tests assert today.
5. **DECIDED (owner, 2026-12-08): as recommended: keep the system accent.** **Brand tint.** Keep the system accent (recommended) or tint controls with Deep pine? A brand tint overrides the person's accent choice in the sidebar (U4).
6. **DECIDED (owner, 2026-12-08): as recommended: keep macOS 14 and guard the two macOS 15 calls with `#available`.** **macOS floor.** The package targets macOS 14; `defaultLaunchBehavior` and `restorationBehavior` need macOS 15 (U30, U31). Recommended: keep 14 and guard those two with `#available`. Which macOS versions must the owner's testers run?
7. **DECIDED (owner, 2026-12-08): as recommended.** **Launch behaviour.** Open the main window at first launch, or only on click? Recommended: at first launch when no repository is enrolled (it shows the empty state and the Enroll button), never again automatically.
8. **DECIDED (owner, 2026-12-08): as recommended: count of groups needing a look.** **Attention badge meaning.** Count of items (today: 7) or of groups needing a look (4.6.7, recommended)? The daemon's number stays unchanged either way.
9. **DECIDED (owner, 2026-12-08): as recommended: the owner, on macOS 26, with a ten-line script per stage.** **Click-checks.** No worker can click or screenshot the menu bar window (usability pass 1). Who does the click-check after UI-1 and each later stage, and on which macOS version? Recommended: the owner, on macOS 26, with a ten-line script per stage.
10. **OPEN, confirm (owner approved all ten "as recommended", but this question carried no recommendation).** **Menu bar attention dot.** Worth a second template image? Needs an asset in [`docs/brand/`](../brand.md) and the owner's say; the kit already warns the 18 pt template is detail-limited.

## 7. What this document does not cover

- **Nothing was run or seen.** No app code was built or changed. No worker session could open or screenshot a menu bar window, so every size in section 4.2 is a starting value to adjust on a real Mac, and the macOS 26 activation behaviour in 4.11 is untested here ([unverified]).
- **Sources not opened.** Apple Developer Forums returned a verification interstitial, so U41 to U44 rest on search snippets and are marked [unverified]. The open-source survey is five apps, read at one commit each; Ice's commit is from 2025-09-20 and may differ from its release.
- **HIG text** was read through Apple's JSON endpoint for each page; the HIG changes (the Sidebars page lists a change on June 8, 2026).
- **Not researched:** Swift Charts, `TableColumnCustomization`, `NSToolbar` customization specifics, notification UI (`NotificationPrefs` exists in settings), localization, Stage Manager, multiple displays, and RTL layout. The accessibility checklist is a plan, not an audit.
- **Not decided:** section 6 item 10 (the menu bar attention dot), and everything marked [PROPOSED]. Items 1 to 9 of section 6 are decided (2026-12-08).
- **Not verified:** that SwiftUI's built-in text styles resolve to the HIG sizes on macOS 26 (checked in UI-0); that `Table` handles 200 rows smoothly here (F19); that the proposed popover and window sizes look right on the owner's display.
- **No change** to [sources.md](../sources.md), [brief.md](../brief.md) or any other file; the source IDs here are local to [app-ui-sources.md](app-ui-sources.md).

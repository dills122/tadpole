# UI-POLISH-1: layout and style pass (2026-12-08)

Owner order 2026-12-08: clean up margins, padding, spacing, typography, section gaps and clickability across the app,
with no change in behaviour. Layout and style only. No daemon call, model, wire shape or test meaning changed, and no
explanatory sentence was reworded (that is UI-8). Only affordance labels changed, and none was needed beyond the status
words below.

Design rules applied: [docs/design/app-ui.md](../../design/app-ui.md) 4.2 (sizes), 4.3 (type and spacing), 4.4 (chip
vocabulary), 4.7 (states), 4.10 (accessibility). The shared parts are in `app/Sources/UI/` (`Components.swift` is new).

## What was seen, and how

[measured] These pictures were drawn offscreen by `app/Tests/TreepoolClientTests/UIPolishRenderTests.swift`: the real
`MenuBarContentView` (360 pt wide, its own fitting height) and the real `MainWindowView` (1100 x 680 and 860 x 540), light
and dark, over a stub daemon serving realistic data (one repository, 22 worktrees with long branch names, measured and
unmeasured space, four attention items). The data shapes come from the live daemon (read only: `diagnostics.status`,
`repos.list`, `worktrees.list`, `cleanup.candidates`, `settings.get`); every path and id in the fixtures is made up
(`PolishFixtures.swift`), and the harness puts a throwaway shim directory (a unique temp directory per run, removed afterwards) first on PATH so no machine path is drawn; the committed pictures were made with an earlier fixed `/tmp` name, a regenerated set shows a temp path.

`before-*` was drawn from `origin/main` (710093d) with the same harness, `after-*` from this branch.

Regenerate: `TREEPOOL_POLISH_DIR=/tmp/out swift test --filter UIPolishRenderTests` (from `app/`). Without that variable the
same layouts are drawn and the layout assertions run, and nothing is written.

| Screen | Before | After |
|---|---|---|
| Popover, repositories | [before](before-popover-1-main-dark.png), [light](before-popover-1-main-light.png) | [after](after-popover-1-main-dark.png), [light](after-popover-1-main-light.png) |
| Popover, worktrees | [before](before-popover-2-worktrees-dark.png) | [after](after-popover-2-worktrees-dark.png), [one row open](after-popover-2b-worktree-expanded-dark.png) |
| Popover, space | | [after](after-popover-3-space-dark.png) |
| Popover, settings | [before](before-popover-6-settings-dark.png) | [after](after-popover-6-settings-dark.png) |
| Popover, remove review | [before](before-popover-7-remove-dark.png) | [after](after-popover-7-remove-dark.png) |
| Popover, service down | [before](before-popover-10-service-down-dark.png) | [after](after-popover-10-service-down-dark.png) |
| Window, overview | [before](before-window-1100-overview-dark.png) | [after](after-window-1100-overview-dark.png) |
| Window, worktrees | [before](before-window-1100-worktrees-dark.png) | [after](after-window-1100-worktrees-dark.png) |
| Window, cleanup | | [after](after-window-1100-cleanup-light.png) |
| Window, launcher coverage (860 x 540) | | [after](after-window-860-launcherCoverage-dark.png) |
| Window, settings | [before 1100](before-window-1100-settings-dark.png), [860 light](before-window-860-settings-light.png) | [after 1100](after-window-1100-settings-dark.png), [860 light](after-window-860-settings-light.png) |

All 48 pictures of each run are not kept (size); the ones above are.

## The owner's eight defects

| # | Defect | Change |
|---|---|---|
| 1 | "Quit Tadpole" clipped by the popover's foot | The popover reports its own height (`fixedSize` vertically) and every sentence in it wraps in full, so its height no longer depends on a line that truncated first and wrapped later. Quit is now a 28 pt row with the `⌘Q` hint and a 16 pt inset below it. [inferred] cause: a line that wrapped after the window had been sized. [unverified] on a real Mac: not reproducible offscreen. |
| 2 | Settings opens scrolled down | `BoundedScroll` scrolls to its top when a screen appears, and its invisible measuring copy is disabled so the keyboard cannot focus a field in it. [inferred] cause. [unverified] on a real Mac. The links above the page are also hidden while a sub-screen is open, so the page and its buttons have the room. |
| 3 | Icon links misaligned | `UIActionRow`: every icon sits in one 20 pt column (`UIShape.iconColumn`), the label starts at one x. Test: `PolishLayoutTests.testIconLinksShareOneLabelColumnWhateverTheIconWidth` and `PopoverPolishLayoutTests`. |
| 4 | Attention line wrapped once, truncated twice | One `UIActionRow` on the main screens (wraps in full) and it is absent on sub-screens instead of a second, cut copy. Test: the line's height is at least the height of its full text. |
| 5 | Worktree rows | One layout: name and kind on line 1, state chips on line 2 (wrapping as a group), one size line, the chevron on the trailing edge (also on repository rows). The size appears once (`WorktreesPresentation.Row.sizeText`; the old `spaceText` and `reclaimText` are unchanged). |
| 6 | Red for information | 4.4 vocabulary: "Not covered", "Has changes", "Needs review" are orange chips with a symbol; "Ready to remove" the accent chip; counts that are only information ("6 unmanaged") are secondary text; red is for errors only. The red dot beside "enabled" meant "an attention item names this repository"; it is gone from rows (the chips say why) and a volume with an item says "Needs attention" in words. "enabled" is the normal state and is no longer worded; "Paused" and "Moved" are chips. |
| 7 | Inputs look disabled | Bordered number fields with the saved value in them (or "e.g. 20" and the unit "GB" or "days"); a button is enabled exactly when the field holds a whole number that differs from what is saved (`SettingsContentView.canSave`). Return in the field saves. |
| 8 | Type and spacing | `UIType` and `UISpacing` only (a test over all of `app/Sources` rejects `.caption`, `.caption2`, `.footnote`, fixed sizes and raw text styles). 16 pt popover inset, 20 pt window inset, 20 between sections, 8 between lines in a group, 12 above and below a divider, section headings are `headline` (13 bold) over 13 pt body and 12 pt secondary explanations. Truncation only for paths and names (middle); a test rejects `lineLimit` and `truncationMode` outside the shared helpers and the chips. |

Also: every clickable thing is a `UIRowButtonStyle` row (hover highlight, a stronger pressed highlight, pointing hand,
dimmed when disabled, VoiceOver label and hint); non-clickable lines have none of that. Dialogs and sub-screens had a
private 12 pt inset that put their text 12 pt right of everything else in the popover; the host sets the sides now.
The window content is capped at 720 pt (settings form 640) and every screen has a title in its content. (Superseded 2026-12-11 by FIX-PAGE-WIDTH: every screen now uses the full width of its pane; see [app-ui.md 4.2](../../design/app-ui.md#42-exact-sizes-proposed).)

Popover width is now 360 pt (docs/design/app-ui.md 4.2; it was 320). The inline screens stay in the popover: UI-2 removes them.

## What could not be seen

- The window's sidebar and toolbar do not paint offscreen (the sidebar shows as a white or black block in the window
  pictures). Their rows are the system list; the sidebar was not changed in this pass.
- The popover's own frame and material, the real menu bar window sizing, hover and pressed states, the pointing hand,
  focus rings, and the Open Tadpole button in the key state (it draws grey in an inactive offscreen window).
- Light and dark were drawn; Increase Contrast, Reduce Transparency and larger text sizes were not.
- Defects 1 and 2 are sized and scrolled correctly in layout tests, but the originals came from the real menu bar window
  and need the owner's click-check (see [ui-1-click-check.md](../ui-1-click-check.md)).

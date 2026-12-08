# UI-4: the worktrees table and inspector (2026-12-08)

Item UI-4 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.3), issue #238, with #261 (the list is unsorted; a detached
HEAD says only "detached at <sha>") and #260 (a calm "Measuring…" for space the one-second first look has not measured yet).
Window only; the popover has no worktrees any more (UI-2).

Pictures (drawn offscreen by `UIPolishRenderTests.testWorktreesTableStates`, [measured] layouts; the sidebar and toolbar do not
paint offscreen, and neither does the inspector column, so the inspector is drawn on its own):
[table, dark](window-1100-table-default-dark.png), [light](window-1100-table-default-light.png),
[at the 860 x 540 minimum window](window-860-table-default-dark.png) (the columns scroll sideways there),
[search "restage" with the Not covered chip](window-1100-table-filtered-light.png), [sorted by Space, largest first](window-1100-table-space-sorted-dark.png),
inspector: [branch row](window-inspector-branch-light.png), [detached row](window-inspector-detached-dark.png),
[a worktree on an offline disk, Remove disabled with the reason](window-inspector-missing-dark.png).

## What it is

- A `Table` of the repository's worktrees: **Branch** (a detached HEAD shows its folder's name), **Coverage**, **Changes**,
  **Cleanup**, **Space** (private bytes, right-aligned, digits of equal width) and **Last active**. Every header sorts; a second click reverses. Columns
  resize. The table scrolls inside itself and fills the window; the rows are in their own scroll area, not the page's.
- **Default sort** (4.6.3): Cleanup group (Ready to remove, Needs review, Current), then Last active oldest first, so the
  likeliest removals are on top. The order is **stable**: rows that tie keep the daemon's order, so the list no longer shuffles
  between refreshes (#261). A row with no figure (space not measured, no activity yet) sorts **last whichever way the column runs**.
  The person's choice is remembered (`UserDefaults`, key `tadpole.worktrees.sort`; an unreadable value falls back to the default).
- **Search** (branch, folder, path, short commit; every word must match, any case) and three **filter chips** with counts: Not
  covered, Has changes, Ready to remove. Chips narrow: with two on, a row must match both. The count on a chip is what it would
  show on top of the search and the other chips.
- A one-line **footer**: "22 worktrees · 6 not covered · 2 ready to remove", or "Showing 4 of 22 worktrees" when something hides rows. Not
  an action bar (design F3).
- **Inspector** (closed until opened with its button): the details the presentation already builds (path, branch, head, coverage,
  local changes, merge, activity, cleanup, space), selectable; **Reveal in Finder**, **Copy Path**, **Remove…**; **Force remove…**
  inside a collapsed **Advanced** with "Force removal is a separate step that skips Git's safety check." Remove and Force remove only open
  the existing review sheets; nothing is deleted here.
- **Context menu** on a row: Remove…, Reveal in Finder, Copy Path.
- A worktree whose folder is **missing** or whose disk is **offline** is dimmed with its chip, and Remove is disabled with the reason.
- A repository with only the main checkout shows the 4.7 sentence under its row.

## #261: which worktree is it

The Branch cell has two lines: the branch (or, for a detached HEAD, the folder's name) and, in secondary text, a detached row's
short commit and the path with `~` for home, cut at the front so the folder that tells worktrees apart stays. A path column of its own
did not fit next to chips that are not cut off at the default window width (tried and measured: the chips read "Ready to remo…").

## #260: "Measuring…"

A worktree with all three byte figures zero and no unmeasurable files is **not measured yet**, and says **Measuring…** in the Space
column (and "Measuring…" in the inspector's space line), never `0 B` and never a blank. `WorktreesModel` asks again every 3 seconds, at
most 10 times, while any row is still measuring, and every change event refreshes anyway, so the numbers appear without a click and a daemon
that never measures is not asked forever. Files the daemon looked at and could not measure are a different thing: "Not measured", no polling.
**Not done here:** the Space screen's own wording ("Incremental physical: not measured") is rebuilt in UI-6 (#240) and its tests assert the
current words; the issue's "same wording" for it follows there.

## Deviations from the design, on purpose

| Design says | Here | Why |
|---|---|---|
| search in the toolbar | search field above the table | a toolbar does not paint offscreen, so it could not be looked at; one field is as easy to move later |
| optional columns Merge, Reclaimable, Path | not columns; Path is the Branch cell's second line; Merge and Reclaimable are in the inspector | width at the default window; the sort keys for them exist in `WorktreeTableQuery` |
| shortcuts ⌘F, ⌘⌫, ⌥⌘I | not added | the keyboard pass is UI-10 |
| Table column customization | not added | needs macOS 14.4 or later [unverified]; the package floor is 14 |

## Tests

`WorktreeTableQueryTests` (18, pure: default order, stability, unmeasured last both ways, every column and its reverse, natural branch order, chips, search,
footer, empty state, detached and branch rows, Measuring…, missing and offline, spoken names, 200 rows), `WorktreeTableStateTests` (10: the sort is remembered
and reverses, selection survives refresh, filters, the bounded wait), `WorktreesTableLayoutTests` (5, the real `Table`: every column fits the default
window's content without a sideways scroll, six named columns, 200 rows scroll inside the table, search field present, empty and main-only states draw).
The old per-row list view and its VoiceOver-value tests were removed with the view they tested; the name cell's spoken text is `WorktreeTableRow.spokenName`
(kind, protected, folder missing), and the state columns read their own words.

## Not seen

The sidebar and toolbar, the inspector column (offscreen cannot draw it), real scrolling, column dragging, header-click sorting, the context menu and the
selection highlight on a real Mac. **Owner click-check:** open a repository (Worktrees), click each header twice, drag a column edge, type in the search box, click the
chips, select a row and press Inspector, right-click a row, quit and relaunch (the sort should be remembered). [unverified] The fallback of design F19 (an `NSTableView` wrapper) is
only needed if scrolling 200 rows is not smooth on a real Mac.

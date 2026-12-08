# UI-2: the popover is a summary (2026-12-08)

Owner order 2026-12-08 (phase 2 of the UI polish order; design approved the same day): the menu bar popover becomes the
**summary** of [docs/design/app-ui.md](../../design/app-ui.md) 4.6.1. Header, attention card, repository rows, four
actions. **No inline detail screens** (worktrees, space, cleanup, settings, launcher coverage, remove, enroll) and **no
scroll area**: a repository row or an action opens the right section of the main window (the deep links come from UI-1).
It follows [UI-POLISH-1](../ui-polish-1/README.md), which restyled every screen the window still shows.

Pictures (drawn offscreen by `UIPolishRenderTests`, 360 pt wide, [measured]; see the UI-POLISH-1 README for what offscreen
drawing cannot show):
[owner's case, dark](popover-1-main-dark.png) and [light](popover-1-main-light.png) (one repository, the card),
[three kinds of attention](popover-2-three-kinds-light.png), [eight repositories, no card](popover-3-many-no-card-dark.png),
[eight repositories with the card](popover-4-many-with-card-dark.png), [a paused repository](popover-5-paused-light.png),
[no repositories](popover-6-empty-light.png), [service down](popover-7-service-down-dark.png).

## What the popover is now

| Part | What it shows | Where a click goes |
|---|---|---|
| Header | mark, "Tadpole", "Running" while the service answers | |
| Attention card | one line per kind of attention item (at most three), "They work, but each is a full copy." when worktrees were made without Tadpole, and **Review** | Review: window, Attention |
| Repositories | name, one chip only if something needs a look (Paused, Moved, Disk offline, else "Not covered"), worktree count, disk and free space; at most as many rows as fit under 520 pt, then "N more in the window" | a row: that repository's Worktrees in the window; "N more": Overview |
| Actions | **Open Tadpole** (Return), **Review cleanup** (with "(N ready)" above zero), **Settings…** (⌘,), **Quit Tadpole** (⌘Q) | window at where it was, Cleanup (the repository's, or the chooser with several), Settings |
| Service down | the existing red banner with its Start service or Open Login Items button, and "Showing nothing until the service answers." | |
| No repositories | "No repositories yet", the one sentence, **Enroll Repository…** (opens the window and its enroll sheet) | |

The attention words for missed coverage are the ones the owner approved (design 4.6.7 and section 6 item 4); the other
kinds reuse the sentences of `SettingsPresentation.attentionLines` without their trailing full stop.

## Measured, against the design's arithmetic

[measured] from the real layout, 2026-12-08, by `PopoverSummaryLayoutTests` (it prints `POPOVER-HEIGHT` lines) and kept
honest by its height assertions. The design's figures in 4.2 are **superseded** where they differ (the design file is
unchanged; this is the later number):

| | Design 4.2 (estimate) | Measured |
|---|---|---|
| Chrome without the card | 216 (leaves out the 16 pt insets above and below) | **247** (header 44, label, four 28 pt rows, three 12 pt gaps, one divider, 32 pt of insets) |
| Attention card | 88 + 12 gap = 100 | **106 plus its lines** (17 pt each, 8 pt between): 123 for a one-line card, 171 for three kinds |
| Repository row | 48 | 48 |
| Rows under 520 without the card | 6 | **5** (a sixth would make 535); the sixth and later go to "N more" |
| Rows under 520 with the card | 4 | 2 for a one-line card, 1 for a three-kind card (the cap counts a long line as two, so it is a little conservative: 3 rows would still fit under a one-line card); the owner's case (1 repository and the card) is 295 + 123 = 418 pt |

So fewer rows fit than the design's table said, because the table left the insets out. The cap is computed, not fixed
(`PopoverLayout.rows`): the budget is `min(520, usable screen height - 40)`, minus the chrome and the card, divided by 48,
never fewer than one row, and the "more" row takes its 28 pt when rows are left out. A card line is counted as the lines it
would wrap to (44 characters a line), so the estimate is never short; the test over ten repository and attention counts
asserts the drawn height never exceeds 520.

## What was removed, and what happened to its tests

`AppModel` no longer holds the popover's copies of the worktrees, space, cleanup and settings models, `selectRepo`,
`closeRepo`, `openSpace`, `openCleanup`, `openSettings`, `showCoverage`, `navigationLocked`, the popover dialog surface and
`from:` parameters (the window is the only place a dialog opens). The window's `WindowWorkspace` is unchanged and now the
only owner of those screens.

- Ported to the window with the same assertions: the Space and Cleanup wiring, "screens need an open repository", the
  cleanup lock (navigation refused while a removal runs or its result is open), the dry-run-only remove, the force-remove
  exact-path rule, the daemon's not-implemented messages, settings read through the client, worktrees read from the
  daemon, coverage built from status, dialogs bounded to 600 pt in the sheet.
- Removed because the thing they tested is gone: `PopoverScreensLayoutTests` (inline screens bounded between the tabs and
  Quit), the "window and popover do not share screens" tests (there is one surface with screens now), the popover half of
  the dialog-surface test, and `StatusSummary.attention(count:)` with its test (replaced by `PopoverSummaryTests`).
- New: `PopoverSummaryTests` (grouped lines, order, cap of three, singular and plural, note only when worktrees were made
  without Tadpole, empty, loading, failed, service down, chip priority, the row cap with a short screen and with the card),
  `PopoverSummaryLayoutTests` (360 wide, Quit not cut, no scroll area, one label column, the height budget, the "more" row).

## Owner click-check (the popover half of [ui-1-click-check.md](../ui-1-click-check.md), replacing its steps 1 and 9)

Nothing below has been seen on a screen. [unverified] Setup as in the UI-1 check, with at least one repository enrolled.

1. Click the menu bar icon. Expect the layout of the pictures above: no scroll bar, nothing cut at the foot, **Quit
   Tadpole** fully visible (the UI-POLISH-1 defect 1 must be gone).
2. Click a repository row. Expect the window to open on that repository's Worktrees and the popover to close.
3. Click **Review** on the card. Expect the window on Attention. Click **Review cleanup**: the repository's Cleanup (the
   chooser with several repositories). Click **Settings…**: Settings, and **⌘,** in the popover does the same.
4. Press **Return** in the popover: the window opens. Press **⌘Q**: the app quits.
5. With more repositories than fit, check "N more in the window" opens Overview.
6. Stop the service: the red card and "Showing nothing until the service answers." replace the list; Open Tadpole still works.
7. Hover each row: a faint highlight and the pointing hand (macOS 15 and later use the system link pointer; macOS 14 the
   hand). Press and hold: a stronger highlight.
8. Enroll from an empty service: **Enroll Repository…** opens the window with the enroll sheet.

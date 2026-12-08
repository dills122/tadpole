# UI-3: the Overview as cards (2026-12-08)

Item UI-3 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.2, 4.7), issue #237. Layout and style only: `ReposPresentation` and its snapshots
are unchanged, and the dialogs still open as the same sheets (UI-7 restyles them).

Pictures (drawn offscreen by `UIPolishRenderTests.testOverviewStates`, [measured] layouts; the window's sidebar and toolbar do not paint offscreen):
[window, dark](window-1100-overview-cards-dark.png), [light](window-1100-overview-cards-light.png), [at the 860 x 540 minimum](window-860-overview-cards-dark.png);
one repository ([light](state-overview-one-light.png)), [two disks with a paused repository](state-overview-two-disks-light.png),
[a disk offline](state-overview-offline-dark.png), [no repositories](state-overview-empty-dark.png), [loading](state-overview-loading-light.png),
[a failed refresh with the list kept](state-overview-error-light.png).

## What changed

- **One card per repository**, at least 64 pt tall, grouped under its disk (mount path, free space, "not APFS", and "Needs attention" in words when an
  attention item names the disk). Card: name (13 pt bold) and a chip if it is Paused, Moved or its disk is offline; the path (monospaced, middle-cut);
  then **the worktree count and the counts that need a look on one wrapping line**: "4 missed" and "4 needs review" are orange chips, "N ready to remove" the accent chip,
  neutral counts ("6 unmanaged") plain secondary text. No red.
- The whole card opens the repository (hover and pressed states, pointing hand, VoiceOver reads name, then chips, path, counts). The **`…` menu** keeps Pause…/Resume…/Remove from Tadpole…, each
  opening its review sheet; the **chevron is on the trailing edge** of every card, the menu just left of it (tested).
- **Attention banner** above the repositories ("4 worktrees in treepool were made without Tadpole" and **Review**, which opens Attention): the same grouped words as the popover's card
  (`PopoverSummary.attentionCard`), so no new sentence.
- **Empty state** (4.7): the icon, "No repositories yet", "Enroll a repository to start managing its worktrees." and a default **Enroll Repository…** button. The in-content "Enroll a repository…" link is gone from the
  Overview because the toolbar has the button (the chooser on the Worktrees, Space and Cleanup screens keeps it).
- Loading shows a small spinner and "Loading repositories"; a failed refresh keeps the cards and shows the orange banner above them (both as before).

## Not done, on purpose

- The paused-repository sentence of 4.6.2 ("New worktrees here use plain Git. Existing ones keep working.") is **not** shown: the design quotes it as "from `SettingsPresentation.pausedText`, kept", but that text says something
  different, and a new sentence is a wording change (UI-8 waits for the owner). The Paused chip says the state.
- Grouping by disk in the toolbar's order, and the "free space low" colouring, are not changed.

## Tests

`OverviewLayoutTests` (6, real layout from frames): cards at least 64 tall and not overlapping, chevron on the trailing edge 12 pt in, menu left of it, one chevron column, a disk heading between groups, every state draws at the window's width (moved and paused, offline, empty with and without Enroll, loading, failed,
refresh failed), the empty state offers Enroll only when it can act, a paused card says so. `ReposSnapshotTests` (presentation text) unchanged and green.
`swift test` in `app/`: **497 tests, 0 failures, 1 skipped**.

## Not seen

The sidebar and toolbar, hover and pressed states, the pointing hand, the `…` menu opening, and the sheets it opens, on a real Mac. [unverified]

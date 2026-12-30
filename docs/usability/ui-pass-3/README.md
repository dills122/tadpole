# UI pass 3: the defects pass 2 filed (#598 to #604)

**STATUS: for the owner, 2026-12-10.** Pass 2 ([ui-pass-2](../ui-pass-2/README.md)) filed seven polish defects it did not fix. This pass fixes all seven in the app (Swift only; the service protocol and the removal and cleanup confirmation logic are untouched). Everything here is **[unverified] on a real Mac** until you tick the [click-check](#for-the-owner-on-a-real-mac) at the end. The "before" pictures are pass 2's `after-*` pictures (that pass is the state of `main` before this one); the "after" pictures are `after-*` in this folder. To redraw, in `app/`:

```
TADPOLE_UI_PASS2_DIR=/tmp/pass3 swift test --filter UIPass2RenderTests
```

Sizes: 1100 = default window (1100 × 680), 860 = smallest (860 × 540). The window's sidebar and toolbar are AppKit chrome and draw as a white or black block offscreen. Sheets are drawn at 1×, the committed pictures are reduced to 256 colours.

## What changed

| Issue | Fix | Before | After |
|---|---|---|---|
| [#598](https://github.com/dills122/tadpole/issues/598) Inspector shows the service's raw words | The inspector's values use the words of the table and its chips ([design 4.4](../../design/app-ui.md#44-status-chips-one-vocabulary)): "Outside Tadpole", "Has changes: unstaged, untracked", "Not confirmed against origin/main", "Needs review: idle past your threshold, merge not confirmed against origin/main, has local data". Path, branch and head are verbatim. The service's own words stay one click away behind a **Details** button, as in Cleanup. `WorktreesPresentation.Detail` is not changed (UI-4 tests and snapshots stay as they were); the plain words are a new `InspectorWords` (`app/Sources/Worktrees/InspectorWords.swift`). The space line says "not removable" for the main checkout, never "reclaimable 0 B". | [inspector-branch](../ui-pass-2/after-inspector-branch-light.png) | [light](after-inspector-branch-light.png), [dark](after-inspector-branch-dark.png) |
| [#599](https://github.com/dills122/tadpole/issues/599) Coverage block names programs by id | `LauncherNames` (`app/Sources/Enroll/LauncherNames.swift`) gives each id the name the Set up rows use: "Claude Code (terminal)", "Terminal", "Orchestrator". An id the app has no name for is shown as the service sent it. The Set up names come from the command-line program's catalog (`crates/cli/src/launchers/catalog.rs`); a test reads that file so the two lists cannot drift. No protocol change: the service still sends ids. Used on the Launchers screen and in the Pause, Remove from Tadpole and Enroll sheets. | [pause](../ui-pass-2/after-sheet-pause-light.png), [launchers](../ui-pass-2/after-window-launchers-1100-light.png) | [pause](after-sheet-pause-light.png), [launchers](after-window-launchers-1100-light.png) |
| [#600](https://github.com/dills122/tadpole/issues/600) Red and accent control text under 4.5:1 | The destructive button's words are primary and its red is a trash symbol beside them (it was red words, 3.57:1 on white; 2.81:1 measured from the picture on its pink tint). "Clear filters" is a small bordered button with primary words (it was accent link text, 4.02:1). "Details" in the inspector is the same kind of button. See the measurements below. **This touches the shared button row of the removal sheets: colour and symbol only, no logic.** | [remove](../ui-pass-2/after-sheet-remove-worktree-light.png), [no match](../ui-pass-2/after-window-worktrees-no-match-860-light.png) | [remove](after-sheet-remove-worktree-light.png), [no match](after-window-worktrees-no-match-860-light.png) |
| [#601](https://github.com/dills122/tadpole/issues/601) Cards say missed/unmanaged/managed | Cards say what the table says: "21 worktrees, 11 covered", "4 not covered", "6 outside Tadpole", "1 checking" (design 4.6.2 already drew its card this way). `ReposPresentation` text and its four snapshots changed on purpose. | [overview](../ui-pass-2/after-window-overview-1100-light.png) | [overview](after-window-overview-1100-light.png) |
| [#602](https://github.com/dills122/tadpole/issues/602) Table cuts State and Coverage at 860 | Below a 720 pt pane the Branch column gives way (the pane at 860 is 600 pt); the other five columns are 108 / 84 / 90 / 104 / 108 pt wide at least and fit. The branch is in the inspector and in the Worktree cell's hover text. With the inspector open the table is narrower still: State now shows fully and Coverage is partly cut (before: both gone), and it scrolls sideways. | [860](../ui-pass-2/after-window-worktrees-table-860-light.png), [inspector open](../ui-pass-2/after-window-worktrees-inspector-open-1100-light.png) | [860](after-window-worktrees-table-860-light.png), [inspector open](after-window-worktrees-inspector-open-1100-light.png) |
| [#603](https://github.com/dills122/tadpole/issues/603) Pause and Remove from Tadpole sheets taller than the smallest window | A sheet is capped at 500 pt (the smallest window, 540, less a 40 pt margin; it was 600). The content scrolls above the fixed buttons. [Design 4.2](../../design/app-ui.md#42-exact-sizes-proposed) is updated with the date. | [pause](../ui-pass-2/after-sheet-pause-light.png) | [pause](after-sheet-pause-light.png), [remove from Tadpole](after-sheet-remove-from-tadpole-light.png) |
| [#604](https://github.com/dills122/tadpole/issues/604) Space says "about 0 B" for the main checkout | The Reclaimable cell of the main checkout says "Not removable", with a hover sentence. A linked worktree keeps the service's estimate, even when it is zero. | [space](../ui-pass-2/after-window-space-1100-light.png) | [space](after-window-space-1100-light.png) |

## Contrast, measured

[measured, offscreen render of this branch: the highest contrast between a text's pixels and the pixels around it, read with a throwaway script; anti-aliasing keeps small text a little under its colour ratio. The colour ratios of pass 2's table still hold: primary 14.94 light / 12.23 dark, system red 3.57 / 4.86, control accent 4.02 / 4.15.] The floor is 4.5:1 ([design 4.9](../../design/app-ui.md#49-dark-and-light-colour-and-contrast)).

| Text | Light before | Light after | Dark before | Dark after |
|---|---|---|---|---|
| Destructive button, "Remove Worktree" | 2.81 (red on its tint) | **13.02** (primary on the button) | 3.62 | **9.76** |
| "Clear filters" (small bordered button) | 4.02 [from the colour; accent link text] | **6.45** [pixels] | 4.15 [colour] | **7.54** |
| Overview card chips ("4 not covered", "6 outside Tadpole") | same colours as before | 13.03 | | |
| Space, "Not removable" | | 15.13 | | |
| Inspector values | | 16.29 | | |
| Pause sheet, program names and states | | 14.94 | | |
| Worktrees table at 860, State and Coverage | | 13.69 | | |

Not under the floor any more, from this pass: the destructive label and "Clear filters". Still under it, and unchanged: hint text (field and column labels, 3.84 light), the chevrons and decorative symbols, About's links are in the system link colour (5.26 [colour]). The red of the trash symbol and the orange of the warning symbols are symbols, which carry no words ([design 4.4](../../design/app-ui.md#44-status-chips-one-vocabulary)).

## Tests

Tests were written before the code for each change. New: `InspectorWordsTests` (11), `LauncherNamesTests` (4, including the read of the Rust catalog), four in `SpaceTableTests` and `WorktreesTableLayoutTests` (the Space cells for a main and a linked worktree, the 860 pt fit, the Branch breakpoint), one in `MainSectionTests` (sheet cap against the window's minimum), two in `TextContrastSourceTests` (no accent link text; destructive button words primary, red on a symbol). Changed on purpose: the four Repos snapshots, `RowStyleTests` (new words), `MenuBarDialogsWiringTests` (the cap is read from `UISheet`), and the Space test helper now makes linked worktrees (the golden template is the main checkout).

## Not changed

- Keyboard focus order was not changed: no view had its order altered here; the new Details button follows the values in reading order. Focus order stays **[unverified]** (an offscreen view exposes no accessibility tree, see pass 2).
- The inspector's Coverage column is still partly cut with the inspector open at the default window (State is shown fully now). A further step would hide Last active as well (design 4.2 names that option); left for the owner.
- Launcher names are repeated in Swift (a test pins them to the Rust catalog). A later change could send the display name with `diagnostics.status`; that is a protocol change and is not done here.

## For the owner, on a real Mac

Light and Dark, at the default window and at 860 × 540 (drag it down).

- [ ] **Worktrees at 860 × 540** (inspector closed): Worktree, Size, Last active, State and Coverage are all visible with no sideways scroll; "Has changes" is not cut. Hover a row's name: the tooltip names the branch. At the default window the Branch column is back.
- [ ] **Worktrees with the inspector open** at the default window: the table scrolls sideways a little; State is whole. Acceptable?
- [ ] **Inspector**: select a row. The values read "Outside Tadpole", "Has changes: …", "Needs review: …". Press **Details**: the service's own words appear. VoiceOver reads "Show the service's own words".
- [ ] **Remove sheet** (Remove… on a worktree): the Remove Worktree button has a red trash symbol and black (white in Dark) words. Does it still look like the dangerous button? **Return still does not confirm it**; Escape cancels.
- [ ] **Force Remove** (Advanced → Force remove…): same button; it stays disabled until the path is typed.
- [ ] **Pause and Remove from Tadpole at 860 × 540**: open each on a repository. Cancel and Pause (or Remove) are visible and reachable; the long text scrolls inside the sheet.
- [ ] **Launchers** and the **Pause** sheet: programs read "Claude Code (terminal)", "Terminal", "Orchestrator", like the Set up rows above them.
- [ ] **Overview**: cards read "N covered", "N not covered", "N outside Tadpole".
- (Removed 2026-12-30 with the Space screen, [S147](../../sources.md).) **Space**: the main checkout's Reclaimable cell says "Not removable"; hover says why.
- [ ] **Clear filters**: with a filter on, the small bordered button sits right of the chips; Tab reaches it after the chips.
- [ ] **Increase Contrast** on: text stays readable.

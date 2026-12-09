# UI-10: keyboard, accessibility and appearance pass (2026-12-08)

Item UI-10 of [docs/design/app-ui.md](../../design/app-ui.md) (4.8 to 4.10), issue #244. No daemon or schema change. Nothing here was run on a real Mac: the automatable checks are tests, the rest is the written script below. [unverified] on a real Mac.

## What changed

- **Shortcuts as one table** (`AppShortcuts`), the menu commands are built from it. New, from 4.8: **Find Worktree** `⌘F` (focuses the search field of the open repository's worktrees), **Show or Hide Inspector** `⌥⌘I`, and a **Remove Worktree…** menu item with deliberately no key equivalent (it opens the review sheet, and is off for a row that cannot be removed or while a dialog is open), in a **Worktrees** menu that is off unless the worktrees screen is open. Already there: `⌘,` Settings, `⌘R` Refresh, `⇧⌘E` Enroll Repository…, `⌘1` to `⌘4` for Overview, Attention, Cleanup, Launchers. **No shortcut or menu command for Force Remove** (a test asserts it). `Esc`, `⌘.` and Return on sheets were done in UI-7.
- **VoiceOver**: the red confirm buttons are read with what they remove, "Remove worktree <path>" and "Force remove worktree <path>"; the words on screen are unchanged. (`SheetButtonSpec.accessibilityLabel`.)

## Automatable items of the 4.10 checklist, and the test that covers each

| Item | Covered by |
|---|---|
| no `.caption` or `.caption2` for content | `TokensTests` and `PolishLayoutTests` (grep over `app/Sources`) |
| no chip is colour alone (words, and a symbol for any colour) | `StatusMappingTests.testEveryCaseHasWordsAndNoneIsColourOnly` |
| chips read as their words, symbol hidden | `StatusMappingTests.testAccessibilityLabelIsTheWordsAndTheSymbolIsHidden` |
| shortcuts match the design table, none shared, none for force remove | `ShortcutTableTests` |
| Return never confirms a destructive step; Escape cancels | `SheetTests`, `DialogSheetSpecTests`, `ForceSheetSpecTests`, `CleanupSheetSpecTests` |
| a destructive button says what it deletes | `RemoveSheetAccessibilityTests`, `ForceSheetAccessibilityTests` |
| Find asks the search field for focus; the inspector toggles | `WorktreeTableKeyboardTests` |

## Manual script (a person with the app on a Mac; tick each)

Run each in **light**, **dark** and with **Increase Contrast** on (System Settings, Accessibility, Display), and with **Reduce Motion** on once.

1. Open the window from the menu bar icon. Every sidebar item is reachable with the arrow keys; `⌘1` to `⌘4` and `⌘,` switch screens.
2. **Full Keyboard Access** on (System Settings, Keyboard): Tab visits the sidebar, the toolbar buttons, the table, the inspector and the buttons of a sheet in reading order, and the focus ring is visible each time.
3. On Worktrees: `⌘F` puts the cursor in the search field (also when it is already used and after clicking elsewhere). `⌥⌘I` shows and hides the inspector. Select a row: **Worktrees, Remove Worktree…** (no key equivalent) opens the **review sheet** and nothing is deleted; `Esc` closes it. Select a missing or offline worktree: the menu item is dim. `⌘⌫` does nothing in the app: it stays text editing.
4. Open Remove Worktree and Force Remove sheets: Return does nothing on the red button; `Esc` and `⌘.` cancel; the Force Remove button stays dim until the exact path is typed.
5. **VoiceOver** (`⌘F5`): the sidebar says its item and the attention count; a chip reads as words ("Not covered"); the table announces column names and the selected row; the row actions say "Actions for <name>"; the red button reads "Remove worktree <path>"; a sheet's title is read when it opens; the mark is skipped.
6. Window: drag it to the minimum size (860 by 540): no control is clipped. Quit and reopen: size and position are restored.
7. Popover: with Full Keyboard Access, the menu bar icon can be focused and opened; `Esc` closes it; nothing is lost when it closes. [unverified how a `.window` menu bar extra takes keyboard focus]
8. Nothing disappears by itself: a cleanup result and an error stay until Done.
9. Contrast: in dark and Increase Contrast, read every chip and secondary line; note any that is hard to read as an issue (the brand colours are never used for text, 4.9).

## Not done

- The Cleanup screen has no search field, so `⌘F` does nothing there (4.8 lists Cleanup; there is nothing to focus).
- No measured contrast ratios for the system colours (design 4.9 says they are the system's).

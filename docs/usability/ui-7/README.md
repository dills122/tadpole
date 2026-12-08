# UI-7: sheets for removal and dialogs (2026-12-08)

Item UI-7 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.6, 4.6.10, 4.2 sheets), issue #241. The dialog views were already shown in the
window as sheets (UI-1) inside a plain scroll area, so their buttons scrolled away with a long review and nothing said which key did what. Now each
dialog **is** a sheet: a title, content in a scroll area above a **fixed button row**, at most 600 pt tall, 520 wide (the force sheet 560).
Models, daemon calls and every sentence the dialogs say are unchanged; **no model test was touched** (see Tests).

Pictures (drawn offscreen by `UIPolishRenderTests.testSheetStates`, [measured] layouts; the system's sheet material and the dimmed window behind are not drawn):
[remove one worktree](sheet-remove-worktree-light.png), [force remove, nothing typed](sheet-force-untyped-light.png), [force remove, exact path typed](sheet-force-typed-dark.png),
[remove a repository from Tadpole (a long review that scrolls)](sheet-remove-from-tadpole-dark.png), [pause a repository](sheet-pause-review-light.png),
[enroll, choose a path](sheet-enroll-path-dark.png), [cleanup review](sheet-cleanup-review-light.png).

## The rules (4.6.6, F10), as values

`SheetButtonSpec` and `SheetSpec` (`TreepoolUI/UISheet.swift`) say what each button is called, how it looks and which keys reach it. The dialogs build their spec from their
model's phase, and the view draws from the spec, so the rules are tested without a view.

- **Return never confirms a destructive step.** A `.destructive` button cannot be made to answer Return, whatever is asked of it. Remove Worktree, Force Remove, Remove N Worktrees and Remove from Tadpole are red and never the default.
  Pause, Resume, Enroll's Continue and every Done answer Return.
- **Escape cancels.** Only Cancel answers Escape; at most one button answers either key; a destructive button is never the only way out (`SheetSpec.followsTheRules`, asserted for every state of every dialog).
- **Buttons are verbs, not "OK"**: Cancel, Continue, Pause (each action's own label), **Remove Worktree**, **Force Remove**, **Remove N Worktrees**, **Done**. A sheet that is showing a result is titled "Result".
- **The check can be cancelled; the removal cannot.** While a preview loads ("Checking what is in this worktree. Nothing is deleted.") there is a Cancel (the check changes nothing; the models already allowed it). Once a removal request is sent, Cancel is disabled with a tooltip, never an enabled button that pretends to undo.
- **Force Remove** is its own sheet, 560 wide, with a red title ("Force remove <path>?"), the existing warning lines, the exact path shown above the field, and a red **Force Remove** button that stays **disabled until the exact path is typed** and has no keyboard shortcut anywhere. It is reached only from a failed removal (**Force Remove…**, a separate leading button next to Done, never the default) or from the inspector's Advanced section.
- **Enroll** puts the folder picker first (**Choose folder…** is the prominent button) and the path field under it; Return in the field continues.
- **The cleanup review is a sheet too**: preview, review, removal and result open over the cleanup page (the page keeps showing the list under it), with the same rules. It is ready for UI-5.

## Behaviour that changed (and why)

| Before | Now | Why |
|---|---|---|
| Remove from Tadpole's confirm answered Return | it does not | it is a removal; no file is deleted, but "Return never confirms a removal" is the simpler rule to hold |
| the preview sheets had no Cancel | they have one | 4.6.6; the models already cancel a preview |
| Cancel stayed enabled while performing | it is disabled with a tooltip | no Cancel that pretends to undo (F11) |
| button labels "Remove worktree", "Force remove" | "Remove Worktree", "Force Remove" | verb labels, title case (design 4.6.6) |

`DialogSheet` (a scroll area round the whole dialog, buttons included) is gone; `BoundedScroll` moved from the app target to `TreepoolUI` so every sheet uses it.

## Tests

Existing model tests (`RepoDialogModelTests`, `RemoveWorktreeModelTests`, `ForceRemoveModelTests`, `RemoveFlowTests`, `CleanupModelTests`, ...) **unchanged and green**. New:
`SheetTests` (9: a destructive button never answers Return, only Cancel answers Escape, the rules, 520 and 560 wide, never taller than 600 and the buttons stay, chrome measured at 117 pt),
`DialogSheetSpecTests` (9: every repository-dialog and worktree-removal state; Return and Escape; Force Remove… only after a failure),
`ForceSheetSpecTests` (5: **the force button is disabled for every wrong path** and enabled only for the exact one, red, never Return, 560 wide),
`CleanupSheetSpecTests` (5). One wiring test changed shape, not meaning: the long-review test now measures the sheet (at most 600, fills to the bound) instead of the old scroll wrapper.
`swift test` in `app/`: 519 tests, 0 failures, 1 skipped.

## Not seen

The system sheet material, the dimmed window behind it, the sheet's slide-in, and Return and Escape on a real Mac. [unverified] Owner click-check: remove a worktree (Return does nothing, Escape cancels, Cancel closes, Remove Worktree is red), force remove (the button wakes only on the exact path),
pause a repository (Return confirms), enroll (the picker first), run a cleanup (the review is a sheet; there is no Cancel after the request is sent).

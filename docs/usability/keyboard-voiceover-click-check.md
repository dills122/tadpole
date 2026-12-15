# Keyboard, VoiceOver and list polish click-check (swift-audit C3 + B5)

**STATUS: for the owner, 2026-12-12.** Written with the PR that fixes items A1, A3, A4, A5, A7 and A12 of the 2026-12-11 Swift audit and AA, Y, AL and Z of its list batch. A worker cannot press keys on a real Mac, hear VoiceOver or see a focus ring; everything below is [unverified] on a real Mac until you tick it (guide [section 19](../standards/swift-macos-guide.md#19-testing)). Companion: [app polish click-check](app-polish-click-check.md).

Turn on Full Keyboard Access (System Settings, Keyboard) for steps 1 to 3 and VoiceOver (⌘F5) for steps 4 to 6.

| # | Do | Expect | Fail if |
|---|---|---|---|
| 1 | **Scan one worktree by keyboard.** Space screen, Tab into the list, Down to a row, press Control-Return, then Return. | A menu with **Scan ignored folders** opens at that row; Return starts that worktree's scan. A row already scanning, or one that cannot be scanned, opens no menu. | No menu, a menu away from the row, or the wrong worktree scans. |
| 2 | **Search ring.** Worktrees, press Tab until the search box has focus (or ⌘F). | A blue focus ring is drawn around the whole search box. | No visible ring. |
| 3 | **Overview menu at the card.** Overview, Tab into the list, Down to a card, move the pointer to the far side of the screen, press Control-Return. | The Pause / Resume / Remove from Tadpole… menu opens at the card, not at the pointer. | The menu opens where the pointer is. |
| 4 | **Destructive buttons name their target.** With VoiceOver, open Remove from Tadpole… on a repository, a failed worktree removal's result (Force Remove…), and Cleanup's removal review. | VoiceOver reads the repository name or the worktree path (Cleanup: the first path and how many more) with the button. | "Remove from Tadpole" or "Remove 3 worktrees" with no subject. |
| 5 | **Attention buttons.** Attention with two repositories that have worktrees made without Tadpole; VO-Right through the buttons. | Each button reads its own line, for example "Show worktrees: 2 worktrees in acme were made without Tadpole". | Two buttons that read the same. |
| 6 | **A failed setup step.** Run setup so one step fails (or open a saved failed result); VO-Right to the step. | VoiceOver reads the step, its state, what went wrong and the fix. | Only "title: state". |

Also eye-check, on any list: a click that drags off a row button and is cancelled (for example, by switching apps mid-press) leaves the button undimmed (Z).

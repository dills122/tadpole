# UI-5: Cleanup screen (2026-12-08)

Item UI-5 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.5), issue #239. Daemon and schema unchanged.

What changed on the Cleanup screen of a repository:

- **Toolbar**: a selection summary ("Nothing selected", "3 selected") and the primary **Review removal…** button, with **Clear**. The summary is a count only: what a selection would free comes from the preview, never a client-side sum.
- **Show current** checkbox. Current worktrees are hidden by default; the checkbox says how many are hidden ("Show current (7)"). When only current worktrees exist the empty text says so.
- **Flag after N days idle** stepper for this repository, through `settings.get` (effective value) and `settings.set` with a repository override. The list is read again after a change because the daemon decides the groups. Hidden when the value cannot be read.
- **Result sheet** lists **Removed**, **Skipped** and **Failed** under their own headings, under the unchanged summary sentence.

Pictures (offscreen, [measured] layout; the window toolbar and sidebar are AppKit chrome and are not drawn offscreen, so the toolbar buttons are [unverified] on a real Mac):
[window, light](window-1100-cleanup-light.png), [window, dark](window-1100-cleanup-dark.png), [result sheet](sheet-cleanup-result-light.png).

Not done: an "All repositories" cleanup page (the window opens Cleanup per repository; the daemon call already allows all).

# UI-8: Attention and Launchers wording (2026-12-08)

Item UI-8 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.7 and 4.6.8), issues #242 and #229. The wording is the owner's, approved on 2026-12-08 as written in those sections. Daemon unchanged.

**Attention** (`SettingsPresentation.attention`, used by the window and by Settings): `missed_coverage` items are one line per repository ("7 worktrees in acme-web were made without Tadpole", with the approved explanation; singular variant for one). Each line can carry a note and buttons for next steps that already exist: **Show worktrees** (opens that repository filtered to "Not covered"), **Launchers**, **Open Cleanup** (low space), **Copy the PATH line** (shim not first). Titles lose their trailing period, like the popover's. The shim line's "Put <dir> first on PATH" sentence is gone (the button copies the line) and its "This app checks its own PATH" caveat is a separate note. The sidebar badge already counted groups.

**Launchers** (the sidebar item and screen are now called "Launchers"): the question, one purpose sentence, **Your worktrees** ("7 of 14 were made through Tadpole." / "7 were not. They work normally, but each is a full copy."), **Programs** (labels unchanged), **Handed to plain Git** (one sentence joining the reasons and counts), then the footnote verbatim. Worktrees still being checked or not known are **not** called full copies (a deliberate departure from the one-line wireframe, to keep the "only managed is covered, nothing is claimed beyond what is seen" rule). The repository dialogs keep their own block; their headline and counts use the same plain words ("made through Tadpole", "made without Tadpole (not covered)", "outside Tadpole (not covered)").

Wording tests changed deliberately: `CoverageExplanationTests` (headline, repository lines), `RepoDialogModelTests` (two assertions of the same sentences), Settings `PresentationTests` (attention titles, shim line), `MainSectionTests` (sidebar title). None was deleted or skipped. New: `LauncherScreenWordsTests` (7) and `AttentionGroupingTests` (5).

Pictures (offscreen): [attention](window-1100-attention-light.png), [launchers, light](window-1100-launcherCoverage-light.png), [launchers, dark](window-1100-launcherCoverage-dark.png). The attention picture shows the fixture's one group.

Not done: Copy buttons on the "install the shim" line (it has no directory to copy); the popover wording (already the approved grouped words from UI-2).

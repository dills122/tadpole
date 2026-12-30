# UI-6: Space screen (2026-12-08)

> **Removed 2026-12-30 ([S147](../../sources.md)).** This is the record of what was built. The Time Machine caveat is now under Cleanup's estimates.

Item UI-6 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.4), issue #240. Daemon and schema unchanged; every sentence of `SpacePresentation` (the four notice lines, the physical-estimate line, the scan lines, the advice) is unchanged and still in the row details.

- **A table**, one row per worktree, sorted by private bytes (largest first, unmeasured last): Worktree, an inline **bar** scaled to the largest row, Private, Shared, Reclaimable ("about 1.1 GB"), and a per-row **Scan**. The bar is a picture only; the number beside it is the fact (`SpacePresentation.barFraction`: largest = full, zero or no largest = empty, never above full).
- **Ignored folders** summary under each name: "Ignored folders not scanned", "Scanning ignored folders…", or the largest folder named ("node_modules 2.1 GB (at least), 2 more"). A click on the row opens the full details (path, every sentence, folders, advice).
- **Not measured** rows say **"Space not measured"** in the number columns, with an empty bar, never `0 B`.
- **"What these numbers are"** is behind an (i) button (the notice lines, unchanged) and **Scan all** scans every scannable worktree one after another.
- **Time Machine caveat** (owner decision on #210, 2026-12-08), one line under the table and in the (i) popover: "On a Mac with Time Machine local snapshots, the space actually freed by a removal can be lower than these numbers." The real-snapshot check (#210) has not run, so "freed" is not promised.

Pictures (offscreen, [measured] layout; the window toolbar and sidebar are not drawn offscreen): [light](window-1100-space-light.png), [dark](window-1100-space-dark.png).

Not done: **Stop** for a running scan (the scanner is not cancellable; each scan is bounded by its own entry and time limit), a determinate progress bar, and the caveat on the Cleanup screen's "Measured after" line.

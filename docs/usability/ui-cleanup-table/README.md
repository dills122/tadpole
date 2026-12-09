# Cleanup and Worktrees tables in plain words (2026-12-08)

Owner feedback on the first real look, issue #330. Offscreen renders at 1100 x 680 (and 860 wide), light and dark, with the polish fixtures (22 worktrees, long paths and branch names, detached heads, unmeasured and unknown sizes and dates). The window toolbar and sidebar are not drawn offscreen. [unverified] on a real Mac.

- [cleanup, light](window-1100-cleanup-light.png), [cleanup, dark](window-1100-cleanup-dark.png), [cleanup, 860](window-860-cleanup-light.png)
- [worktrees, light](window-1100-table-default-light.png), [worktrees, dark](window-1100-table-default-dark.png), [worktrees, 860](window-860-table-default-light.png)

Data used: only existing daemon fields (`worktrees.list`, `cleanup.candidates`). What the service does not give, shown honestly: a worktree it has not measured is "Measuring…" while the app asks again (every 3 s, ten times), then "Unknown" with a hover sentence; a worktree with no activity date is "Unknown". See the Daemon wish issues filed from this work.

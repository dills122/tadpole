# Tadpole savings demo

> **Removed from the main branch on 2026-12-30** (owner decision S147). [What was removed and how to restore it](archived/harnesses-and-demo-2026-12-30.md). The full guide is [this page at the last commit that had the demo](https://github.com/dills122/tadpole/blob/646eda7c541eee5f9c73cb3b21e8af137cb4f4a2/docs/demo.md).

`tadpole-demo` made a disposable copy of a repository, created the same worktrees twice (plain Git, then Tadpole's clone engine) on two fresh disk images, and printed what each way cost. It then checked that both sets had the same commits, index, status, bytes and modes.

One recorded run [measured], 2026-12-06, a debug build on a very busy Mac, 400 generated files of about 8 KiB, 3 worktrees:

| | Plain Git | Tadpole |
|---|---:|---:|
| Disk used by all 3 worktrees | 10.1 MiB | 940 KiB |
| Files and modes equal to plain Git | n/a | yes |

The files were synthetic, so this is not a claim about a real repository, and the load makes its timings useless. Creation times are in [e1](gates/evidence/e1.md). To see sizes in your own repository, use `tadpole space`.

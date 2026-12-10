# CLI banner: how to use it

> **Implemented 2026-12-10 ([#197](https://github.com/dills122/tadpole/issues/197)), first version:** `crates/cli/src/banner.rs` prints the compact ASCII art above `tadpole --help` and `tadpole help` only, under rules 1 of section 3 (terminal, not `--json`, `TERM` set and not `dumb`, at least 24 x 14, unreadable size counts as too small). ASCII only, as the owner answered question 7 on 2026-12-08, so there is no colour, no light or dark setting and `NO_COLOR` changes nothing. **Not done:** the large art and a welcome screen (a bare `tadpole` is still a usage error, exit 2, because changing it would change a command's behavior), a quiet or no-banner flag (piping, `--json` and `TERM=dumb` already suppress it), Braille. Section 6's colour tests do not apply. The older text below stays as written.

For the CLI worker. The CLI of item 2.5 is in flight as PR #68; this document is written so that the banner is added **after #68 merges**, in a small follow-up (backlog item [BRAND-CLI](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#brand-and-identity-items-added-2026-12-06)). Nothing here changes `crates/cli`. Background and the kit's own suggestions: [../brand.md](../brand.md) and [README-source.md](README-source.md) (section 4). <!-- legacy-name: the link target is a historical file whose name is kept -->

The thresholds below are **recommendations for the first version**, not measured values and not owner decisions. The kit's rules (show art only on welcome or help, never in machine output, respect `NO_COLOR`, ASCII when unsure) are stated in its README and are firm.

## 1. The files

All in this directory. The mark is Undercurrent, the provisional primary ([../brand.md](../brand.md)). Pip's banners are not committed (they are in the kit zip) and would be added only if the owner picks Pip.

| File | Columns x lines | Needs | Use |
|---|---|---|---|
| `undercurrent-compact.ascii.txt` | 24 x 11 | Nothing (plain ASCII) | **Default.** Safe everywhere. |
| `undercurrent-large.ascii.txt` | 40 x 19 | Nothing | Large screens only (section 3). |
| `undercurrent-compact.braille.txt`, `undercurrent-large.braille.txt` | 24 x 11, 40 x 19 | UTF-8 and a font with Braille patterns | Optional nicer monochrome. |
| `undercurrent-dark-compact.ansi`, `undercurrent-dark-large.ansi` | 24 x 11, 40 x 19 | UTF-8, 24-bit colour, **dark** terminal background | Colour, dark. |
| `undercurrent-light-compact.ansi`, `undercurrent-light-large.ansi` | 24 x 11, 40 x 19 | UTF-8, 24-bit colour, **light** terminal background | Colour, light. |

The `.ansi` files use only SGR sequences (`ESC[38;2;r;g;bm`, `ESC[48;2;r;g;bm`, `ESC[0m`) with the half blocks `▀` and `▄`. They contain no cursor movement, no clear screen and no title sequences (checked at commit time). They are text approximations of the vector art, not terminal images.

Embed the files in the binary (for example with `include_str!`) so the CLI does not read from disk at run time, and keep the files here as the source.

## 2. When to show it

**Show** (only when section 3 allows): the welcome screen, which is the bare command with no subcommand, and the top-level `--help`.

**Never show** on:
- `--json` output, or any command a script is likely to parse (`status`, `inventory`, `doctor` when they print machine output).
- Any subcommand's own output, success lines or progress.
- Error messages. They must read fully without art and go to stderr.
- `--version`, which stays one line.
- Shell completion output, and anything piped or redirected.

No banner is printed by the daemon, the git shim or `tadpole-demo` output that the user may compare or parse.

## 3. Decision order

Evaluate top to bottom; the first rule that applies wins.

1. **Suppress the art entirely** (print the normal text and nothing else) if any of these hold:
   - stdout is **not a terminal** (piped, redirected, captured);
   - the command is in machine mode (`--json`) or is not the welcome or help screen;
   - the user passed a quiet or no-banner option (name decided by the CLI worker; keep it documented in `--help`);
   - `TERM` is `dumb` or unset;
   - the terminal is **narrower than 24 columns** or shorter than 14 lines (the compact art is 24 x 11 and the help text needs room). When the size cannot be read, treat it as too narrow.
2. **Choose the size.** Default **compact**. Use **large** only when the terminal is at least **80 columns and 30 lines** and the screen is the welcome screen.
3. **Choose the form.**
   - Use an **`.ansi`** file only if **all** hold: stdout is a terminal; `NO_COLOR` is unset or empty; the locale is UTF-8 (`LC_ALL`, `LC_CTYPE` or `LANG` names UTF-8); `COLORTERM` is `truecolor` or `24bit`; and the user has said whether the terminal is light or dark (a setting or flag, see below).
   - Otherwise use the **plain ASCII** file. Use **Braille** only if the locale is UTF-8, `NO_COLOR` is irrelevant (Braille has no colour), and the CLI worker wants it; ASCII-only is acceptable and smaller.
4. **Light or dark.** A program cannot reliably tell the background colour (`COLORFGBG` is only set by some terminals). So **when it is unknown, use ASCII**, which is colour-free and reads on both. Offering a setting or flag to pick light or dark is an owner question ([../brand.md](../brand.md), open question 7). Do not guess from the terminal name.

## 4. `NO_COLOR` and colour handling

- Follow the [NO_COLOR](https://no-color.org) convention: when the `NO_COLOR` environment variable is present and not empty, emit **no ANSI colour sequences anywhere**. For the banner that means the `.ansi` files are out and the ASCII (or Braille) file is used. An explicit `--color` or similar option from the user may override the environment, as the convention allows.
- Treat true-colour art as a capability-detected extra, never the default. The kit says the same.
- Never emit raw escape codes to redirected output; the "not a terminal" rule in section 3 covers this.
- Write the banner to **stdout** as part of the help text (it is part of the intended output), never to stderr.

## 5. Narrow terminal and bad fonts

- Width below 24 columns: no art (rule 1). Do not wrap or truncate the art; a wrapped banner is worse than none.
- Between 24 and 79 columns: compact. Do not scale or crop it. Print any text below or beside it only if the width allows; below is simpler.
- Large needs 80 columns and 30 lines. If either is smaller, use compact.
- If the font lacks Braille or block characters the user sees boxes. The default (ASCII) avoids this. Offer an option to force ASCII; do not try to detect fonts.

## 6. Tests for the follow-up PR

The CLI worker should add, with golden text rather than screenshots:
- stdout piped: output equals the plain help text, byte for byte, with no banner and no `ESC`;
- `NO_COLOR=1`, terminal, truecolour: banner is ASCII, no `ESC`;
- `--json` and an error path: no banner;
- width 20: no banner; width 24 to 79: compact; 80 x 30: large;
- UTF-8 truecolour terminal with the light or dark setting: the matching `.ansi` file, no other escape sequences;
- every embedded banner's line count and width matches the table in section 1 (guards against a wrong file being embedded).

## 7. What this document does not decide

The flag and setting names, whether Braille is used at all, the exact thresholds above, and whether Pip appears on a welcome screen (the kit suggests Pip for a friendly welcome and Undercurrent for brand output; the repository follows the primary mark until the owner decides). Any name printed next to the banner follows [../naming.md](../naming.md): new user-facing strings say Tadpole, existing ones and the binary name change together in R1, and nothing public uses the name before the availability check (R1b). Do not rename the command or its existing strings in the banner PR.

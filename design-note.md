# Design note: tadpole.shrimpworks.dev

2026-12-10. Design and build of the public site, on the `site` branch. Method: the repository's
`claude-ui-design-system`, `hallmark-design`, `frontend-design-review` and `web-accessibility`
skills (on `main`, `.agents/skills/`). This file is public at `/design-note.md`, like the README.

## Purpose

Explain in one screen what Tadpole does and for whom, say plainly that it is an early alpha
for macOS only, and get the right people to a checked download. Earn trust with checks a
reader can run and with the measured results, including the ones that missed. Every product
claim is taken from `README.md`, `docs/trust.md`, `docs/install.md`, `docs/alpha.md` and
`docs/how-it-works.md` on `main`; nothing is invented. If this site and `docs/trust.md`
ever disagree, `docs/trust.md` wins (the trust page says so).

## Audience

Developers on Apple silicon Macs who keep many Git worktrees of one repository open, above all
people running several coding agents in parallel, one worktree each. They read commands, are
sceptical of tools that sit in front of `git`, and want to know what it deletes before anything
else. So: plain words, real commands in monospace, limits stated next to benefits, no
marketing superlatives.

## Pages

| Path | Job |
|---|---|
| `/` | Hero with the idea in one sentence and one picture; why it exists; four rules it keeps; the menu bar app (real render); what it does not do; three steps; closing link to the 10-minute guide |
| `/how-it-works/` | The APFS clone idea; the five-step flow of `git worktree add`; when it steps aside to plain Git; the pieces; the measured numbers, good and bad; turning it off |
| `/download/` | Alpha status in plain words and a link to GitHub Releases (there is no stable release; `/releases/latest` would skip pre-releases, so the link is the releases list); requirements; four install steps with the check commands; updates; build from source; remove |
| `/trust/` | Short version of `docs/trust.md`: at a glance, is this the real Tadpole, what it sends, writes, runs and deletes, what is and is not proven, how it is built, report a problem |
| `/faq/` | Eighteen short answers in native `<details>`, grouped, each linking to the long answer |
| `/404.html` | Three ways back |

Every page has the same header, the footer credit "Made by Dylan Steele at Shrimpworks"
(linking https://dsteele.dev and https://shwimp.studio), the GitHub repository and the licence line.

## Visual direction and the hero idea

A field notebook for disk blocks: warm ivory paper, deep pine ink (both from the brand kit),
monospace labels in small caps for the "instrument" voice, thin rules instead of cards and shadows.
The brand mark stays small in the header; the page does not decorate with it.

The hero picture is a **block map**: four checkouts of the same ten blocks. With plain Git all 40
are solid. With Tadpole only the main checkout's ten are solid, the agents' worktrees are dashed
outlines (shared), and the three blocks the agents edited fill in. It is the whole product in one
image, drawn as inline SVG, captioned as an illustration, not a measurement. Meaning is carried
by **shape** (solid against dashed outline) and by text, never by colour alone.

There is one real screenshot: the menu bar popover from `docs/usability/popover-readability/`,
drawn offscreen by the app's own SwiftUI code with sample data. Its caption says that. No browser,
phone or window chrome is faked around it. The 1x, 256-colour sheet renders were left out as too soft.

## Type

System fonts only (owner decision 2026-12-08: system font, no custom typeface). No font files.

| Token | Size | Use |
|---|---|---|
| `--t-xs` | 0.8125rem (13 px) | Monospace eyebrows, tags, table heads |
| `--t-sm` | 0.9375rem (15 px) | Captions, tables, notes, footer |
| `--t-base` | 1.0625rem (17 px), line height 1.6 | Body |
| `--t-lg` | clamp(1.125rem, 1.05rem + 0.35vw, 1.3125rem) | Lede |
| `--t-xl` | clamp(1.375rem, 1.15rem + 0.9vw, 1.75rem) | H2 |
| `--t-h1` | clamp(2rem, 1.55rem + 1.9vw, 2.875rem) | Page H1 |
| `--t-hero` | clamp(2.25rem, 1.45rem + 3.4vw, 4rem), weight 800, tracking -0.03em | Home H1 |

Sans: `system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", sans-serif`.
Mono: `ui-monospace, "SF Mono", SFMono-Regular, Menlo, Consolas, monospace`. Headings stay upright.
Prose is capped at 42rem.

## Colour tokens and measured contrast

Brand values from `docs/brand.md`: deep pine `#164E38`, pond sage `#78A88D`, warm ivory `#F7F4EA`,
dark surface `#132B22`, light pine `#B5DDC5`, sage (dark mode) `#83B79A`. Ratios are WCAG 2
relative-luminance contrast, computed from the hex values with a throwaway script on 2026-12-10
[measured from the values; not from rendered pixels]. Floors: text 4.5:1, large text and meaningful
graphics or borders 3:1.

| Pair | Light | Ratio | Dark | Ratio |
|---|---|---|---|---|
| `--ink` on `--paper` (body text) | `#14241C` / `#F7F4EA` | 14.69 | `#E8EFE9` / `#0F1B16` | 15.10 |
| `--ink` on `--band` (banded sections, footer) | `#14241C` / `#EEE9DA` | 13.32 | `#E8EFE9` / `#13231C` | 13.97 |
| `--ink` on `--code-bg` (code) | `#14241C` / `#EEE9DA` | 13.32 | `#E8EFE9` / `#16271F` | 13.36 |
| `--ink-2` on `--paper` (secondary text) | `#45574C` / `#F7F4EA` | 7.01 | `#A8BBAF` / `#0F1B16` | 8.74 |
| `--ink-2` on `--band` | `#45574C` / `#EEE9DA` | 6.36 | `#A8BBAF` / `#13231C` | 8.09 |
| `--ink-2` on `--raised` (diagram frame) | `#45574C` / `#FFFDF7` | 7.59 | `#A8BBAF` / `#132B22` | 7.44 |
| `--pine` on `--paper` (links, quiet button) | `#164E38` / `#F7F4EA` | 8.75 | `#B5DDC5` / `#0F1B16` | 11.87 |
| `--pine` on `--band` (links) | `#164E38` / `#EEE9DA` | 7.93 | `#B5DDC5` / `#13231C` | 10.98 |
| `--on-pine` on `--pine` (primary button) | `#F7F4EA` / `#164E38` | 8.75 | `#0F1B16` / `#B5DDC5` | 11.87 |
| `--on-pine` on `--pine-hover` (button hover) | `#F7F4EA` / `#0F3B2A` | 11.36 | `#0F1B16` / `#D3EEDD` | 14.34 |
| `--alpha-ink` on `--alpha-bg` (alpha notice) | `#5E3B00` / `#F5E6BE` | 8.06 | `#F2CB7A` / `#2E2410` | 9.88 |
| `--pine` solid block on `--raised` (graphic) | `#164E38` / `#FFFDF7` | 9.47 | `#B5DDC5` / `#132B22` | 10.11 |
| `--sage-line` dashed block on `--raised` (graphic) | `#5C7A68` / `#FFFDF7` | 4.65 | `#83B79A` / `#132B22` | 6.59 |
| `--edge` borders on `--paper` (tags, quiet button) | `#7F8F84` / `#F7F4EA` | 3.10 | `#6F887A` / `#0F1B16` | 4.61 |
| `--focus` ring on `--paper` | `#164E38` / `#F7F4EA` | 8.75 | `#B5DDC5` / `#0F1B16` | 11.87 |
| `--line` on `--paper` | `#D5CFBD` / `#F7F4EA` | 1.41 | `#2A3D33` / `#0F1B16` | 1.53 |

`--line` is for decorative dividers only and carries no meaning. Pond sage `#78A88D` itself is
2.45:1 on ivory, under the 3:1 graphic floor, so the light theme uses the darker `--sage-line`
for the dashed "shared" blocks instead. The light `--edge` (3.10:1) passes the 3:1 floor with
little margin; it only outlines elements whose text already passes on its own.

## Space, shape, layout

4 px base: `--s1` 0.25rem, `--s2` 0.5, `--s3` 0.75, `--s4` 1, `--s5` 1.5, `--s6` 2, `--s7` 3,
`--s8` 4.5, `--s9` 6rem. Radii 4 px and 8 px. No shadows. Shell 72rem, prose 42rem. Breakpoints are
where the content needs them: 40rem (tables stack), 48rem (two-column lists), 56rem (split
sections), 60rem (hero two columns), 64rem (sticky side contents on long pages).
Tap targets are at least 44 px high (nav links, footer links, FAQ rows); buttons are 48 px.

## Motion

One animation: in the hero block map, the three edited blocks fill in, one after another
(700 ms each, from 0.5 s), to show that only edits take new space. Link underlines and button
colours change in 160 ms. With `prefers-reduced-motion: reduce` every transition and animation is
off and the diagram shows its final state. Nothing loops, nothing autoplays.

## Light and dark

Both themes follow `prefers-color-scheme`; there is no toggle, because a toggle needs JavaScript
and the site has none. The logo swaps between the brand's light and dark masters with
`<picture>`, and so does the popover screenshot. `forced-colors` (Windows High Contrast) maps the
diagram to system colours.

## Constraints kept

- Static HTML and CSS only. No JavaScript, no external fonts, trackers or third-party requests.
- The content security policy in `_headers` (`default-src 'none'; style-src 'self'; img-src 'self'`)
  is unchanged and the pages need nothing outside it: no inline `style` attributes, inline SVG
  styled from `style.css`.
- `appcast.xml` and `_headers` are byte-for-byte unchanged.
- Images: two popover PNGs (about 100 KB each) and the brand social preview (68 KB) for link
  previews. Everything else is text, CSS and inline SVG.

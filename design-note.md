# Design note: tadpole.shrimpworks.dev

2026-12-10. Design and build of the public site, on the `site` branch. Method: the repository's
`claude-ui-design-system`, `hallmark-design`, `frontend-design-review` and `web-accessibility`
skills (on `main`, `.agents/skills/`). This file is public at `/design-note.md`, like the README.

**Revised 2026-12-19: visual refresh** (owner request: prettier, calmer, less text-heavy, a
polished Mac app site). Routes, links, anchors, page `<head>`s and the facts are unchanged; the
look changed. Sections below describe the site as it is now. Where the 2026-12-10 direction was
replaced, the old line is kept and marked *superseded 2026-12-19*.

## Purpose

Explain in one screen what Tadpole does and for whom, say plainly that it is an early alpha
for macOS only, and get the right people to a checked download. Earn trust with checks a
reader can run and with the measured results, including the ones that missed. Every product
claim is taken from `README.md`, `docs/trust.md`, `docs/install.md`, `docs/alpha.md` and
`docs/how-it-works.md` on `main`; nothing is invented. If this site and `docs/trust.md`
ever disagree, `docs/trust.md` wins (the trust page says so).

**Content brought up to date on 2026-12-19** (the site still described 0.1.0-alpha.1 as "the released
alpha" while 0.1.0-alpha.5 was out). Nothing new is claimed; each changed sentence has one of
these sources:

| What the site now says | Source |
|---|---|
| Five alphas, all pre-releases; the newest on 19 December 2026 is 0.1.0-alpha.5, published 18 December 2026; each release has a `.dmg`, `SHA256SUMS` and an `.sbom.cdx.json` | GitHub releases of `dills122/tadpole`, read with `gh release list` and `gh release view` on 2026-12-19 [measured] |
| Download three files, and `shasum -c` prints `OK` for the disk image and the bill of materials | Run on the 0.1.0-alpha.5 files on 2026-12-19: with only the disk image and `SHA256SUMS` in the folder, `shasum -a 256 -c SHA256SUMS` also prints `FAILED open or read` for the missing bill of materials and exits 1; with all three it prints two `OK` lines [measured]. The old step said two files. Same instruction as the alpha.5 release notes |
| The checks table on `/trust/` is for 0.1.0-alpha.5: signature and notarization pass, checksums pass, bill of materials published, build attestation passes | Run on one Mac on 2026-12-19 on the downloaded release files, without opening the image: `codesign --verify --strict`, `spctl -a -t open --context context:primary-signature` (`accepted`, `source=Notarized Developer ID`), `xcrun stapler validate` (`The validate action worked!`), `shasum -a 256 -c SHA256SUMS`, and `gh attestation verify Tadpole-0.1.0-alpha.5.dmg --repo dills122/tadpole` (exit 0; SLSA provenance from `release.yml` at the release tag) [measured]. The GitHub API lists an attestation for the disk image of alpha.2 to alpha.5 and none for alpha.1 [measured]. The bill of materials was not compared with `Cargo.lock` again |
| 0.1.0-alpha.1 had no update check; from 0.1.0-alpha.2 on the app has one, off until you ask | `docs/release-notes/0.1.0-alpha.2.md` and `docs/trust.md` section 3 on `main` |
| Where to ask for a check, by version: the bottom of the sidebar and **Tadpole › Check for Updates…** from 0.1.0-alpha.5; **Check now** in Settings in alpha.3 and alpha.4; **Check now** in **About Tadpole** in alpha.2; the switch **Check for updates once a day** in all of them | Read from the app source at each release tag on 2026-12-19 [read from code]: `AboutViews.swift` at `v0.1.0-alpha.2` draws the switch and **Check now** in the About sheet; `SettingsInfoSections.swift` at `v0.1.0-alpha.3` and `v0.1.0-alpha.4` draws both in Settings ("moved from the About sheet, owner 2026-12-11"); at `v0.1.0-alpha.5` Settings keeps only the switch and the check is in the sidebar footer and the app menu (`TadpoleMainWindowScene.swift`, "owner decision 13, 2026-12-17"). **Check now** is not a button in alpha.5. An earlier version of this row said all three strings were in the alpha.5 source; **Check now** was only in comments there (corrected after review). The alpha.5 release notes say "open About" for alpha.4; the tagged source puts it in Settings, and the page follows the source |
| After **Install Update** and **Install and Relaunch**, Tadpole finishes the update by itself, with no Terminal step, since alpha.5; a hand update (quit Tadpole first, as `docs/install.md` section 8 says) finishes the same way; in a test on one Mac on 18 December 2026 the finishing step took about six seconds | `docs/release-notes/0.1.0-alpha.5.md` |
| The first-run setup "starts with **Welcome to Tadpole**" (the pages used to name a **Set up Tadpole** window) | Read from the app source at each release tag on 2026-12-19 [read from code]: `SetupStrings.swift` has the sheet title "Set up Tadpole" in alpha.1 to alpha.4; in `v0.1.0-alpha.5` that title is gone, the first screen is "Welcome to Tadpole", and the menu item that opens setup again is "Set Up Tadpole…". `README.md` and `docs/install.md` on `main` still say "Set up Tadpole" |
| Quit Tadpole from its menu bar icon before updating by hand | `docs/install.md` section 8 ("Quit Tadpole, drag the new `Tadpole.app` over the old one"); the popover has **Quit Tadpole** in every release tag from alpha.1 to alpha.5 [read from code] |
| After an update you installed, alpha.5 and later check the signing team of the app and its helpers, then run their own `tadpole setup --upgrade-only`, which never touches a shell file, a login item or a repository | `docs/trust.md` section 3 on `main` ("The helper programs are updated by the app, after an update you installed") |
| Checked on 2026-12-19 against the source at tag `v0.1.0-alpha.5` and found to match [read from code]: every command and flag the pages name (`setup`, `--dry-run`, `--rollback`, `enroll`, `pause`, `resume`, `release`, `doctor`, `coverage`, `trust`, `--paths`, `uninstall`, `launchers list` and `verify`); the three package names in the build-from-source step; `Contents/Helpers/tadpole`; the shell line ending `# added by Tadpole`; the popover items in the screenshot (Open Tadpole, Review cleanup, Settings…, Quit Tadpole); the window pages (Overview, Worktrees, Space, Cleanup); and force removal by typing the full path | The tagged source; the helper path also on the installed 0.1.0-alpha.5 app |
| Some recovery paths, such as an update interrupted half way, have only been run in tests | `docs/install.md` section 8 on `main` ("[unverified] on a real Mac, where no real crash was caused") |
| The update request's address and `User-Agent` (`Sparkle/2.10.1`) | Unchanged; `app/Package.swift` at tag `v0.1.0-alpha.5` still pins Sparkle to 2.10.1 [read from code] |

Left as they were, because their source still says the same: the clean-account first launch has
not been walked through (issue #351 is open), dependency sharing is "still being built and not
part of the alpha path" (`docs/how-it-works.md`), only Apple Git 2.50.1 was compared, and
`docs/trust.md` itself is still the 2026-12-09 check of 0.1.0-alpha.1.

**Content brought up to date on 2026-12-24** for 0.1.0-alpha.6 (tag `v0.1.0-alpha.6`, commit
`1784bfa7`). The 2026-12-19 table above stays as the record of that day.

| What the site now says | Source |
|---|---|
| The newest release is 0.1.0-alpha.6, published 24 December 2026 as a signed and notarized disk image | GitHub release `v0.1.0-alpha.6`, read with `gh release view` on 2026-12-24 [measured] |
| The checks table on `/trust/` is for 0.1.0-alpha.6 | Run on one Mac on 2026-12-24 on the three files, downloaded without signing in, without opening the image: `shasum -a 256 -c SHA256SUMS` (both `OK`), `xcrun stapler validate`, `codesign --verify --strict`, `spctl -a -t open --context context:primary-signature` (`accepted`, `source=Notarized Developer ID`), and `gh attestation verify` for each file (from `release.yml` at the tag, commit `1784bfa7`) [measured]. The bill of materials was not compared with `Cargo.lock` again |
| Creating a worktree takes about two to three times as long as with plain Git in tests with small files; large worktrees are created a little faster than before | `docs/release-notes/0.1.0-alpha.6.md`. The Gate 1 times on `/how-it-works/` are kept and marked as older. `docs/how-it-works.md` and `docs/install.md` on `main` still say about three times |

**Release update on 2026-12-24** for 0.1.0-alpha.7 (build 662, tag `v0.1.0-alpha.7`, commit
`a22f97d8`). The alpha.6 checks and earlier timings above are historical.

- `/download/` links to the three GitHub release files. Anonymous downloads matched the published
  sizes and SHA-256 digests. Both entries in `SHA256SUMS` passed [measured]. The update instructions
  for alpha.5 and alpha.6 follow the alpha.7 release notes.
- `/trust/` reports checks on one Mac [measured]. The disk image and app passed Developer ID,
  Gatekeeper and stapled notarization checks. `gh attestation verify` verified all three files
  against `release.yml` at the tag. The signed feed and disk image verified with the public key
  in the tagged source. The app in the read-only image reported build 662.

## Audience

Developers on Apple silicon Macs who keep many Git worktrees of one repository open, above all
people running several coding agents in parallel, one worktree each. They read commands, are
sceptical of tools that sit in front of `git`, and want to know what it deletes before anything
else. So: plain words, real commands in monospace, limits stated next to benefits, no
marketing superlatives.

## Pages

| Path | Job |
|---|---|
| `/` | Hero with the idea in one sentence and one picture; why it exists, with three measured results (Tadpole, pnpm and Cargo); four rules it keeps; the menu bar app (real render); three steps; what it does not do; closing link to the 10-minute guide |
| `/how-it-works/` | The APFS clone idea; the five-step flow of `git worktree add`; when it steps aside to plain Git; the pieces; the measured numbers, good and bad; turning it off |
| `/download/` | The brand mark, alpha status in plain words and a link to GitHub Releases (there is no stable release; `/releases/latest` would skip pre-releases, so the link is the releases list); a contents list; requirements; four install steps with the check commands; updates; build from source; remove |
| `/trust/` | Short version of `docs/trust.md`: at a glance, is this the real Tadpole, what it sends, writes, runs and deletes, what is and is not proven, how it is built, report a problem |
| `/faq/` | Eighteen short answers in native `<details>`, in four grouped lists, each linking to the long answer |
| `/404.html` | The brand mark and three ways back |

Every page has the same header (the brand, four links and a Download button), the footer credit "Made by Dylan Steele at Shrimpworks"
(linking https://dsteele.dev and https://shwimp.studio), the GitHub repository and the licence line.

## Visual direction and the hero idea

A calm Mac app page: warm ivory paper and deep pine ink (both from the brand kit), soft rounded
cards with a hairline border and a low shadow, in the manner of the app's own sidebar footer card
(a quiet rounded fill, tinted only when the state matters). Sans-serif labels; monospace is for
commands only. One pine-tinted surface (`--tint`) marks what is Tadpole's: the "With Tadpole"
panel, the "What changes" card, the numbered badges and the screenshot stage. Amber is only for
the alpha notice and for results that missed. No decorative imagery; the one gradient is a faint
pine wash behind each page's heading.

The brand mark is in the header and footer, and stands once, larger (72 px), above the heading of
the download page and the 404 page.

*Superseded 2026-12-19:* "A field notebook for disk blocks: [...] monospace labels in small caps
for the 'instrument' voice, thin rules instead of cards and shadows. The brand mark stays small
in the header; the page does not decorate with it."

The hero picture is a **block map**: four checkouts of the same ten blocks, as two panels side by
side (stacked on a phone). With plain Git all 40 are solid. With Tadpole only the main checkout's
ten are solid, the agents' worktrees are dashed outlines (shared), and the three blocks the agents
edited fill in. Each panel ends in its count, 40 and 13 blocks on disk. It is the whole product
in one image, built from plain HTML boxes styled in `style.css` (*superseded 2026-12-19:* "drawn
as inline SVG"), exposed to assistive technology as one image with the same title and description
as before, and captioned as an illustration, not a measurement. Meaning is carried by **shape**
(solid against dashed outline) and by text, never by colour alone.

The three cards describe separate tests. Only the first measures Tadpole savings.
Sources on main at `301ed5f6` for the parallel agent copy and the numbers on How it works:

- `docs/install.md`, section 7, covers terminal agents and PATH. VS Code opens
  the ordinary folder. No automatic coverage of Dock launches is assumed.
- `docs/gates/gate-1.md`, lines 4 and 2, gives the 96.2–99.4% range (R2, R3,
  R6, five pairs, ten worktrees, tracked files only) and warm width-one medians
  to clean status (435 vs 1,229 ms and 3,610 vs 10,700 ms for 2,000 and 20,000
  2 KiB files). See #554 and `docs/gates/evidence/perf-1.md` for the disclosure
  and inconclusive launcher experiment. Gate 1b and 1d cover builds.
- `docs/gates/evidence/node-deps-spike.md`, setup and M0, R2 auto, pnpm
  10.13.1, three offline installs with scripts off on one APFS volume.
  Median logical size 262 MiB, private blocks 0.5 MiB, free-space delta
  8.5 MiB including metadata. M3 records import failures and version changes.
- `docs/rust-build-output.md`, Measured settings for worker worktrees (S126),
  gives 5,237 vs 1,577 MiB across three sequential builds of plain copies of
  7d8f792b plus 84 MiB of local cache in the configured arm with SCCACHE_BASEDIRS.
  The 70% figure rounds (1 − 1,577 / 5,237) × 100 for build output alone.
  Cargo profile settings reduce disk use. sccache reuses compilation work.

There is one real screenshot: the menu bar popover from `docs/usability/popover-readability/`,
drawn offscreen by the app's own SwiftUI code with sample data. Its caption says that. It sits on
a plain tinted panel with a shadow under it. No browser, phone or window chrome is faked around it. The 1x, 256-colour sheet renders were left out as too soft.

## Type

System fonts only (owner decision 2026-12-08: system font, no custom typeface). No font files.

| Token | Size | Use |
|---|---|---|
| `--t-xs` | 0.8125rem (13 px) | Eyebrows (sans, weight 650, upper case), tags, table heads |
| `--t-sm` | 0.9375rem (15 px) | Captions, tables, notes, card text, footer |
| `--t-base` | 1.0625rem (17 px), line height 1.6 | Body |
| `--t-lg` | clamp(1.125rem, 1.04rem + 0.42vw, 1.3125rem) | Lede |
| `--t-h3` | 1.1875rem (19 px) | H3 |
| `--t-xl` | clamp(1.625rem, 1.32rem + 1.3vw, 2.25rem) | H2 |
| `--t-h1` | clamp(2.125rem, 1.6rem + 2.3vw, 3.25rem) | Page H1, closing panel heading |
| `--t-stat` | clamp(2rem, 1.6rem + 1.5vw, 2.75rem), weight 750 | Measured results, block counts |
| `--t-hero` | clamp(2.25rem, 1.3rem + 4.2vw, 4.5rem), weight 800, tracking -0.035em | Home H1 |

The scale was made larger on 2026-12-19 (the 2026-12-10 values were H2 up to 1.75rem, page H1 up
to 2.875rem, home H1 up to 4rem, and monospace eyebrows). Code blocks are 0.875rem (14 px).

Sans: `system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", sans-serif`.
Mono: `ui-monospace, "SF Mono", SFMono-Regular, Menlo, Consolas, monospace`. Headings stay upright.
Prose is capped at 42rem. Headings use `text-wrap: balance` where the browser has it.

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
| *superseded 2026-12-19:* `--ink` on `--code-bg` (code) | `#14241C` / `#EEE9DA` | 13.32 | `#E8EFE9` / `#16271F` | 13.36 |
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

Pairs added on 2026-12-19, computed the same way from the hex values that day
[measured from the values; not from rendered pixels]:

| Pair | Light | Ratio | Dark | Ratio |
|---|---|---|---|---|
| `--ink` on `--raised` (cards) | `#14241C` / `#FFFDF7` | 15.89 | `#E8EFE9` / `#132B22` | 12.86 |
| `--pine` on `--raised` (links, numbers in cards) | `#164E38` / `#FFFDF7` | 9.47 | `#B5DDC5` / `#132B22` | 10.11 |
| `--ink` on `--tint` (tinted cards) | `#14241C` / `#E4ECE1` | 13.38 | `#E8EFE9` / `#173A2C` | 10.70 |
| `--ink-2` on `--tint` | `#45574C` / `#E4ECE1` | 6.39 | `#A8BBAF` / `#173A2C` | 6.19 |
| `--pine` on `--tint` (eyebrow, count, badge number, solid block) | `#164E38` / `#E4ECE1` | 7.97 | `#B5DDC5` / `#173A2C` | 8.41 |
| `--sage-line` dashed block on `--tint` (graphic) | `#5C7A68` / `#E4ECE1` | 3.92 | `#83B79A` / `#173A2C` | 5.49 |
| `--ink-2` on `--wash` over `--paper` (requirement chips) | `#45574C` / `#ECEAE0` | 6.40 | `#A8BBAF` / `#1E2A25` | 7.35 |
| `--ink-2` on `--wash` over `--band` | `#45574C` on 5% ink over `#EEE9DA` | 5.78 | `#A8BBAF` on 7% ink over `#13231C` | 6.74 |
| `--sage-line` dashed block on `--wash` over `--raised` (graphic) | `#5C7A68` on 5% ink over `#FFFDF7` | 4.22 | `#83B79A` on 7% ink over `#132B22` | 5.43 |
| `--code-ink` on `--code-bg` (code blocks) | `#E8EFE9` / `#12261D` | 13.59 | `#E8EFE9` / `#0A1410` | 16.02 |
| `--code-ink-2` on `--code-bg` | `#A8BBAF` / `#12261D` | 7.87 | `#A8BBAF` / `#0A1410` | 9.27 |
| `--on-panel` on `--panel` (closing panel) | `#F7F4EA` / `#164E38` | 8.75 | `#E8EFE9` / `#173A2C` | 10.70 |
| `--on-panel-2` on `--panel` | `#CFE3D6` / `#164E38` | 7.16 | `#B7C9BD` / `#173A2C` | 7.21 |
| `--on-panel-btn` on `--panel-btn` (button in the panel) | `#164E38` / `#F7F4EA` | 8.75 | `#0F1B16` / `#B5DDC5` | 11.87 |
| `--panel-edge` on `--panel` (quiet button border) | `#9DBFAB` / `#164E38` | 4.80 | `#8AA596` / `#173A2C` | 4.71 |
| `--edge` on `--raised` (quiet button and tag borders) | `#7F8F84` / `#FFFDF7` | 3.35 | `#6F887A` / `#132B22` | 3.92 |
| `--alpha-ink` on `--raised` (the missed result) | `#5E3B00` / `#FFFDF7` | 9.82 | `#F2CB7A` / `#132B22` | 9.74 |
| `--alpha-rule` on `--raised` (limit marks) | `#9C6B12` / `#FFFDF7` | 4.56 | `#D9A441` / `#132B22` | 6.69 |
| `--alpha-rule` on `--alpha-bg` (alpha label outline) | `#9C6B12` / `#F5E6BE` | 3.74 | `#D9A441` / `#2E2410` | 6.79 |

On 2026-12-19 the rendered pages were also checked in headless Chromium: the colour and the
composited background of every text element on all six pages, light and dark, at 320, 375, 414,
768, 1024, 1280 and 1680 px, with every FAQ answer open. Nothing was under 4.5:1 (3:1 for large
text); the lowest of the pairs sampled by hand was 6.15:1 [measured from computed styles;
gradients are not part of that check, and the tint they fade to is covered by the table above].

`--tint-line`, `--alpha-line` and `--code-line` are decorative card hairlines, like `--line`.
`--wash` is 5% ink in light and 7% in dark, laid over whatever is behind it. `--edge` on `--band`
is 2.81:1 in light, under the floor, so no quiet button or tag sits directly on a banded section.

`--line` is for decorative dividers only and carries no meaning. Pond sage `#78A88D` itself is
2.45:1 on ivory, under the 3:1 graphic floor, so the light theme uses the darker `--sage-line`
for the dashed "shared" blocks instead. The light `--edge` (3.10:1) passes the 3:1 floor with
little margin; it only outlines elements whose text already passes on its own.

## Space, shape, layout

4 px base: `--s1` 0.25rem, `--s2` 0.5, `--s3` 0.75, `--s4` 1, `--s5` 1.5, `--s6` 2, `--s7` 3,
`--s8` 4.5, `--s9` 6rem. Radii: 6 px and 10 px (small controls), 12 px (buttons), 16 px
(cards), 24 px (the block map frame, screenshot stage and closing panel), and full pills for tags.
Three soft shadows (`--shadow-sm`, `-md`, `-lg`): cards, the primary button and block map, and the
screenshot. Every card also has a hairline border, so nothing depends on a shadow to be seen.
Shell 72rem, prose 42rem. *Superseded 2026-12-19:* "Radii 4 px and 8 px. No shadows."

Breakpoints are where the content needs them: 40rem (tables stack below it, fact cards pair up
above it), 48rem (header on one row and sticky, block map panels side by side, rule cards in two
columns), 36rem to 52rem (each measured result is one row: the number on the left, its
explanation on the right), 44rem (three steps in a row), 52rem (three results in a row), 56rem (split sections, FAQ group
headings beside their lists, footer in two columns), 64rem (sticky side contents on long pages).
*Superseded 2026-12-19:* "60rem (hero two columns)"; the hero is one centred column.
Section rhythm is one value, `clamp(3rem, 7vw, 5.5rem)` above and below, alternating paper and
band.

On a phone the header is two rows: the brand and the Download button, then the four links. Every
header item is in normal flow and may wrap, so with larger text the button moves to its own row
instead of covering the brand. From
48rem it is one sticky row with a translucent, blurred background where the browser supports
`backdrop-filter` and a solid one where it does not; `scroll-padding-top` keeps anchors and
focused elements clear of it, and `scroll-padding-bottom` keeps a focused element off the very
bottom edge. The focus ring is a 3 px outline that follows each element's own corners.

Tap targets are at least 44 px high on a phone (nav links, footer links, FAQ rows; the header
button is 40 px) and at least 36 px on the desktop header and footer; buttons are 48 px.

Larger text: every one-column grid has a track that can shrink, and the footer's two link columns
fall back to one. On 2026-12-19 all six pages were loaded in headless Chromium with the browser's
default font size set to 20, 24 and 32 px, at 320, 360, 390, 414, 600, 768, 1024 and 1280 px:
nothing in the header overlapped and no element reached past the viewport [measured].

Code blocks are a dark terminal block in both themes, wrapped rather than scrolled sideways; the
one long path has `<wbr>` after each slash so it breaks there. Inline code is a faint `--wash`
chip that moves to the next line whole and wraps inside only when it is longer than a line, so
`--dry-run` is never split at its hyphen. FAQ groups are one rounded list each, in the manner of a
macOS settings list, with a chevron that turns when a row is open.

## Motion

One animation: in the hero block map, the three edited blocks fill in, one after another
(700 ms each, from 0.5 s), to show that only edits take new space. Link underlines, button and
row colours and the FAQ chevron change in 160 ms. With `prefers-reduced-motion: reduce` every transition and animation is
off and the diagram shows its final state. Nothing loops, nothing autoplays.

## Light and dark

Both themes follow `prefers-color-scheme`; there is no toggle, because a toggle needs JavaScript
and the site has none. The logo swaps between the brand's light and dark masters with
`<picture>`, and so does the popover screenshot. `forced-colors` (Windows High Contrast) maps the
diagram to system colours, shows it in its final state, and outlines the buttons and panels.

## Functional check, 2026-12-19

Run with Playwright in a scratch directory against a local server that sends the real `_headers`
policy, in **Chromium, WebKit (the Safari engine) and Firefox**, on all six pages, at 1280 px and
390 px, light and dark, and again with JavaScript off [measured in headless builds of the three
engines; not on a real Safari, a real Firefox or a phone].

- Every page loads with status 200 and the policy header; no console error, policy violation or
  failed request; every image loads; no sideways overflow.
- Every internal link was clicked in each engine and landed on the right page; an anchor link lands
  with its target below the sticky header. Every `href` anchor has a matching `id`, and no `id` is
  used twice. An unknown path gets the 404 page with status 404, and its links lead back.
- All 21 external links returned 200 after redirects (checked once, with `curl`), and each GitHub
  `#anchor` is a real heading in the file on `main`. The release assets of 0.1.0-alpha.5 and the
  address in `appcast.xml` returned 200.
- Keyboard: the skip link is the first stop, is visible when focused, and the next stop after it
  is inside the main content. Tab order equals source order on every page. Every stop shows the
  focus ring, is at least half inside the viewport and is never under the sticky header (Firefox
  leaves 6 of 672 stops partly cut off at the bottom edge; the others are fully in view). FAQ rows
  open and close with Enter and Space. Header links work with Enter. In WebKit links are reached
  with Option+Tab, which is Safari's default.
- No target is under 24 by 24 px, covered by another element, or overlapping another target.
- With JavaScript off the pages are the same, FAQ rows open and links navigate.
- Larger text: default font 20 and 24 px at 320 px wide and 24 px at 390 px (Chromium, Firefox),
  and page zoom of 150% and 200% on a 320 px window, 200% on 640 px and 400% on 1280 px (all
  three): no header overlap and nothing past the viewport.

One thing to know, kept on purpose: on a phone the Download button is drawn beside the brand but
comes after the four links in the tab order, because the source order is brand, links, Download
(the order drawn on wider screens).

## Print

Printed pages are black on white with the navigation, buttons and contents lists left out. The
closing panel and code blocks turn white with a black outline, and their text, including the
panel's paragraph, turns black. The block map's solid blocks and the step numbers keep their fill
on paper (`print-color-adjust: exact`), because the fill is the meaning, and the block map prints
in its final state. On 2026-12-19 the home and download pages were printed to PDF from headless
Chromium with background printing off and read page by page [measured in Chromium only].

## Constraints kept

- Static HTML and CSS only. No JavaScript, no external fonts, trackers or third-party requests.
- The content security policy in `_headers` (`default-src 'none'; style-src 'self'; img-src 'self'`)
  is unchanged and the pages need nothing outside it: no inline `style` attributes, and the
  diagram is HTML styled from `style.css`. On 2026-12-19 the pages were loaded with that policy
  applied and logged no violation.
- `appcast.xml` and `_headers` are byte-for-byte unchanged.
- Images: two popover PNGs (about 100 KB each) and the brand social preview (68 KB) for link
  previews. Everything else is text and CSS.

# UI pass 2: every app screen, measured

**STATUS: for the owner, 2026-12-10.** One polish pass over every window screen and sheet of the app, drawn offscreen in Light and Dark at the default window (1100 × 680) and the smallest (860 × 540), with the made-up data of `PolishFixtures`. Everything here is **[unverified] on a real Mac** until you tick the [checklist](#for-the-owner-on-a-real-mac) at the end. The pass stays inside the approved design ([app-ui.md](../../design/app-ui.md)): no feature was added, the service protocol is unchanged, and the removal and cleanup confirmation logic is untouched (only how their words are coloured changed). The popover had its own pass in [popover-readability](../popover-readability/README.md) and is not redrawn here.

To redraw, in `app/`:

```
TADPOLE_UI_PASS2_DIR=/tmp/pass2 swift test --filter UIPass2RenderTests
TADPOLE_SETUP_RENDER_DIR=/tmp/pass2/setup TADPOLE_ABOUT_RENDER_DIR=/tmp/pass2/about \
  swift test --filter "SetupViewRenderTests|LaunchersViewRenderTests|AboutRenderTests"
```

The "before" pictures were drawn by the same test on `origin/main` at `3a9aa9dd`, exported with `git archive` into a temporary folder. The committed pictures are reduced to 256 colours (and sheets to 1×) to keep the folder near 5 MB; the measurements below were taken from the full pictures.

## What changed

| # | Change | Why | Pictures |
|---|---|---|---|
| 1 | **Content text is primary, app-wide.** A new token, `UITextColor` in `app/Sources/UI/Tokens.swift`: `content` (primary) for everything a person reads (explanations, second lines, paths, sizes, states, progress, notices), `hint` (secondary) for what only names or decorates content (field and column labels, the step counter, shortcut hints, the Details toggle, symbols). 66 call sites moved to the token; none uses the system secondary colour directly any more (`TextContrastSourceTests.testNoViewUsesTheSystemSecondaryColourDirectly`). Chosen by the orchestrator (answer "A", 2026-12-10) after #585 left the app-wide change open; it is not yet an owner decision, and the owner may undo it. **Revert:** set `UITextColor.content` back to `.secondary` (one line) and update `testContentIsPrimaryAndHintsAreSecondary`. | System secondary measured **3.95:1** on the light window background, under the 4.5:1 floor of [design 4.9](../../design/app-ui.md#49-dark-and-light-colour-and-contrast) | every `after-window-*`, especially `*-worktrees-table-*`, `*-cleanup-*`, `*-settings-*` |
| 2 | **No words in orange, red or green.** A new `UIToneLabel`: the symbol keeps the tone's colour, the words are primary. Used for: Overview "Needs attention" and the disk note; Cleanup's "cannot be selected" reasons, the idle-threshold error and the review's "Would not be removed" lines; the cleanup result's Skipped and Failed headings; the removal sheets' blockers, "what is deleted" line and outcome; the enroll sheet's errors and "missed" heading; Settings' "Saved" and below-minimum line; Space's warning advice; the inspector's "cannot be removed" reason. The warning sheet title (force remove) is primary beside its red triangle. Several of these were orange text **with no symbol** (colour alone, checklist 5.2); each now has one. Rule: `TextContrastSourceTests.testColouredForegroundsAreOnlyOnSymbols`. | As text on white, system orange measured **2.31:1**, red **3.57:1**, green **2.22:1**. [Design 4.4](../../design/app-ui.md#44-status-chips-one-vocabulary) already says "text in the system colour or primary, whichever meets 4.5:1" | `*-window-overview-*`, `*-window-cleanup-860-*`, `*-sheet-remove-worktree-*`, `*-sheet-force-remove-*`, `*-sheet-cleanup-review-*` |
| 3 | **Service down: no endless spinner.** With the service away and nothing read yet, Overview and the "choose a repository" screens showed "Loading repositories" for as long as the service was down. They now say the popover's sentence, "Showing nothing until the service answers.", centred (`ServiceWait`, `ServiceWaitTests`). Lists read earlier stay on screen. | [Design 4.7](../../design/app-ui.md#47-empty-loading-and-error-states), "Service down or incompatible" | `*-window-service-down-*` |
| 4 | **Cleanup paths keep their end.** In the narrow worktree column at 860 pt the path was cut in the middle to "/User…le-115", which tells rows apart by nothing; it is now cut at the front ("…/tadpole/tadpole-115"), as the Worktrees table's narrow columns already are (`uiPathTail`). | Truncation that loses the meaning ([guide 16, item 9](../../standards/swift-macos-guide.md#16-accessibility-checklist)) | `*-window-cleanup-860-*` |
| 5 | **Launchers: the coverage part has a heading.** Since the Set up section was added above it, the coverage question "Which programs make your worktrees, and does Tadpole see them?" sat as a grey line under Set up and read as a stray note. In the window it is now the heading of the coverage part (same words; the old screen layout with its own title is unchanged). | Hierarchy | `*-window-launchers-*` |
| 6 | **"daemon" → "service"** in the one-worktree removal review: "The service found no uncommitted files or unique commits.", as the force sheet already says (`DialogSheetSpecTests.testTheNothingAtRiskLineSaysServiceNotDaemon`). | Plain words (checklist 5.1) | `*-sheet-remove-worktree-*` |
| 7 | **A dimmed cleanup checkbox says why to VoiceOver**: "Select tadpole-120", hint "Cannot be selected: Not merged into main" (`CleanupTableWordsTests.testACheckboxThatCannotBeSelectedSaysWhyAndASelectableOneSaysNothing`). | VoiceOver read only "dimmed" | not visible in a picture |
| 8 | **The enroll sheet's path field has a label**: "Path of a Git repository". | VoiceOver read only the example path in the placeholder | not visible in a picture |

## Contrast, measured

**From the colours** [measured: each `NSColor` resolved in the aqua and darkAqua appearances on this Mac (macOS 26), composited over the window background, WCAG relative luminance; a throwaway script, not committed]. The window background resolved to white in light and 0.118 grey in dark.

| Text colour | Light | Dark | Used for, after this pass |
|---|---|---|---|
| primary (`labelColor`) | 14.94 | 12.23 | all content |
| secondary (`secondaryLabelColor`) | **3.95** | 5.89 | hints and labels only (`UITextColor.hint`) |
| tertiary | **1.88** | **2.26** | chevrons only (decorative, hidden from VoiceOver) |
| system orange | **2.31** | 7.47 | symbols and chip tints only |
| system red | **3.57** | 4.86 | symbols, tints, and the destructive button's label (#600) |
| system green | **2.22** | 8.25 | symbols only |
| control accent | **4.02** | **4.15** | "Clear filters", the Scan buttons' text, links in the accent colour (#600) |
| link colour | 5.26 | 5.89 | About's links |
| primary on a 15% orange tint | 13.56 | 9.60 | banners and chips |

Asking for the Increase Contrast appearances returned the same values, so Increase Contrast is **[unverified]**.

**From the pictures** [measured, offscreen render; the highest contrast between a text's pixels and the background beside it, read with a throwaway script]. The offscreen backdrop is white in light and 0.12 grey in dark, like the resolved window background; anti-aliasing of small text keeps pixel ratios a little under the colour ratios.

| Screen: text | Light before | Light after | Dark before | Dark after |
|---|---|---|---|---|
| Attention: explanation under a title | 3.74 | **13.58** | 6.15 | 12.84 |
| Overview: "Needs attention" | 2.28 | **14.35** | 7.55 | 13.08 |
| Overview: "279.8 GB free" | 2.92 | **8.19** | 4.84 | 9.55 |
| Worktrees: path under the folder name | 3.23 | **10.53** | 5.64 | 11.70 |
| Worktrees: footer count line | 4.23 | **16.29** | 6.69 | 14.08 |
| Cleanup: reason a row cannot be selected | 2.28 | **14.35** | 7.55 | 13.08 |
| Cleanup: path under the folder name | 3.45 | **13.01** | 5.79 | 12.25 |
| Space: "Ignored folders not scanned" | 3.79 | **14.16** | 6.15 | 12.84 |
| Settings: explanation line | 3.84 | **14.16** | 6.23 | 13.08 |
| Launchers: state words ("Working.") | 3.36 | **11.20** | 5.64 | 11.68 |
| Remove sheet: what is deleted | 3.57 | **14.94** | 4.80 | 12.14 |
| Force sheet: title | 3.57 | **14.94** | 4.80 | 12.14 |
| Pause sheet: "Does not …" lines | 3.95 | **14.94** | 5.86 | 12.14 |
| Cleanup review: "Would not be removed" line | 2.31 | **14.94** | 7.38 | 12.14 |
| About: Updates paragraph | 3.83 | **13.26** | 5.43 | 10.81 |
| Setup review: "This look changed nothing." | 3.83 | **13.26** | 5.43 | 10.81 |
| Inspector: field label "path" (a hint, kept secondary) | 3.84 | 3.84 | 6.08 | 6.08 |

The floor is 4.5:1 for text up to 17 pt. After this pass every content line measured clears it in both appearances; what stays under it in light is hint text (labels that name a value beside it), decorative symbols and chevrons, and two control colours (red and accent, #600).

## Every screen

Sizes: **1100** = default window, **860** = smallest. "Fits" means nothing is clipped or cut in a way that loses meaning in the picture. The window's sidebar and toolbar are AppKit chrome and draw as a white or black block offscreen; nothing is concluded about them.

| Screen | Pictures (`after-` unless noted) | Lowest content contrast, light / dark (before → after) | Truncation and clipping | Hierarchy, wording, states | Keyboard and VoiceOver (from the sources) |
|---|---|---|---|---|---|
| Attention | `window-attention-1100`, `-860` | 3.74 → 13.58 / 6.15 → 12.84 | fits at both sizes | title, then grouped items with their next-step buttons; "Nothing needs a look." when clear; failure keeps old items under a Retry banner | each next step is a labelled button; the warning symbols are hidden |
| Overview (cards) | `window-overview-1100`, `-860` | 2.28 → 14.35 / 7.55 → 13.08 | fits; the attention banner breaks "/System/Volumes/Data" at a slash (acceptable) | card chips still say "missed / unmanaged / managed" while the table says "Not covered / Outside Tadpole / Covered" (#601) | row menu "Actions for <name>"; cards combine into one element |
| First run (no repository, update banner) | `window-first-run-empty-update-banner-1100`, `-860` | primary already | fits | empty state centred with **Enroll Repository…**; the update banner on top. The setup sheet itself: `sheet-setup-review` | the banner's button is labelled |
| Service down | `window-service-down-*`, `window-service-down-attention-*` | primary on the red tint 12.75 | fits | **was** an endless "Loading repositories"; **now** "Showing nothing until the service answers." The banner flips between "Connecting" and "not running" while it retries (by design) | banner is one combined element |
| Worktrees table | `window-worktrees-table-1100`, `-860` (and `before-`) | 3.23 → 10.53 / 5.64 → 11.70 | at 860 the State and Coverage columns are past the right edge and need the sideways scroll (known limit, click-check 5; #602) | default sort Last active; "Measuring…" never "0 B" | search field, filter chips, sort headers and the inspector toggle are labelled |
| Worktrees filtered and no match | `window-worktrees-filtered-*`, `window-worktrees-no-match-*` | primary | fits | "No worktree matches." with **Clear filters**, centred | "Clear search" is labelled |
| Inspector | `inspector-branch`, `inspector-missing`, `window-worktrees-inspector-open-*` (and `before-`) | values primary; field labels are hints (3.84 light) | fits at 320 pt; long values wrap | values are the service's own words ("unmanaged", "integration not confirmed"); design 4.6.3 kept them as they are (#598) | Reveal, Copy Path, Remove… and the Advanced force step are labelled buttons |
| Space | `window-space-1100`, `-860` | 3.79 → 14.16 / 6.15 → 12.84 | names cut in the middle at 860 ("ao/wire-app-s…ns/app-wire-2"), full on hover | the main checkout shows "about 0 B" reclaimable (#604) | "What these numbers are" and each Scan are labelled |
| Cleanup | `window-cleanup-1100`, `-860` (and `before-`) | 2.28 → 14.35 / 7.55 → 13.08 | **was** "/User…le-115" at 860; **now** "…/tadpole/tadpole-115" | groups Ready to remove, Needs review; a reason in words for every row that cannot be selected | checkboxes "Select <folder>", **now** with "Cannot be selected: <reason>"; Details "Details for <folder>"; sort headers "Sort by <column>" |
| Cleanup review sheet | `sheet-cleanup-review` | 2.31 → 14.94 / 7.38 → 12.14 | 520 × 263 | "Nothing has been deleted yet" first; the button names the count | Return never confirms; Escape cancels (unchanged) |
| Remove worktree sheet | `sheet-remove-worktree` | 3.57 → 14.94 / 4.80 → 12.14 | 520 × 371 | "daemon" → "service" | destructive button "Remove worktree <path>" |
| Force remove sheet | `sheet-force-remove` | 3.57 → 14.94 / 4.80 → 12.14 | 560 × 282 | title primary beside the red triangle | Force Remove disabled until the path is typed (unchanged) |
| Enroll (path) | `sheet-enroll-path` | primary | 520 × 196 | errors are now words plus a symbol | Choose folder… is labelled; the path field **now** reads "Path of a Git repository" (it read only its placeholder) |
| Pause, Remove from Tadpole | `sheet-pause`, `sheet-remove-from-tadpole` | 3.95 → 14.94 / 5.86 → 12.14 | **592 pt tall: taller than the 540 pt smallest window** (under the design's 600 cap; #603) | the coverage block names programs by the service's ids, "claude_cli", "plain_terminal" (#599) | Cancel and the verb button |
| Settings | `window-settings-1100`, `-860` (and `before-`) | 3.84 → 14.16 / 6.23 → 13.08 | fits; below the fold at 860 the page scrolls | "Saved" and below-minimum now words plus a symbol | toggles, steppers and fields are labelled |
| Launchers | `window-launchers-1100`, `-860` | 3.36 → 11.20 / 5.64 → 11.68 | fits | the coverage part **now** has its heading; the program list in it still uses ids (#599) | Set Up…, Undo… and Check Again name their program ("Set up Terminal") |
| Launcher set up sheet | `sheet-launcher-set-up` | primary | 520 × 462 | the change is shown before anything is done | Return never confirms |
| About with Updates | `sheet-about-updates` | 3.83 → 13.26 / 5.43 → 10.81 | 460 wide | a long privacy paragraph, now readable | the daily-check toggle and Check now are labelled |
| Update banner | `update-banner` | primary | fits | "Finish Updating…" | labelled |

**Keyboard focus and VoiceOver: what could and could not be checked.** An offscreen `NSHostingView` exposes **no** accessibility children [measured: `accessibilityChildren()` returned 0 for a view with a Text, a Button and a labelled Image]; SwiftUI builds that tree only for a live accessibility client, so the tree could not be read here. Labels were checked in the sources instead: every icon-only button has `accessibilityLabel` and `help`, every destructive button names what it removes, decorative symbols are hidden, and the two gaps found (the dimmed cleanup checkbox, the enroll path field) are fixed. Focus order and what VoiceOver actually reads are **[unverified]** and on the checklist below.

## Not fixed here (one issue each, label `polish`)

| Issue | What | Priority |
|---|---|---|
| [#598](https://github.com/dills122/tadpole/issues/598) | Inspector values use the service's own words ("coverage unmanaged", "local changes unstaged, untracked", "cleanup needs review: idle beyond threshold, integration not confirmed, local data"). Design 4.6.3 kept the detail strings, so rewording is an owner decision. `after-inspector-branch-light.png` | P2 |
| [#599](https://github.com/dills122/tadpole/issues/599) | The coverage block (Launchers, Pause, Remove from Tadpole, Enroll) names programs by id ("claude_cli", "plain_terminal") while the Set up rows say "Claude Code (terminal)". Design 4.6.8 said not to rename them; the app now has display names. `after-sheet-pause-light.png`, `after-window-launchers-1100-light.png` | P2 |
| [#600](https://github.com/dills122/tadpole/issues/600) | Control text in red or accent is under 4.5:1 in light: the destructive button's red label (3.57 on white, less on its pink tint), "Clear filters" and other accent-coloured text (4.02). These are system control looks on the removal sheets, so changing them is for the owner. `after-sheet-remove-worktree-light.png`, `after-window-worktrees-no-match-860-light.png` | P3 |
| [#601](https://github.com/dills122/tadpole/issues/601) | Overview card chips say "4 missed", "6 unmanaged", "11 managed"; the table and design 4.4 say "Not covered", "Outside Tadpole", "Covered". `after-window-overview-1100-light.png` | P3 |
| [#602](https://github.com/dills122/tadpole/issues/602) | At the smallest window the Worktrees table's State and Coverage columns are past the edge (sideways scroll; known limit in click-check 5 with no issue until now). `after-window-worktrees-table-860-light.png` | P3 |
| [#603](https://github.com/dills122/tadpole/issues/603) | Pause and Remove from Tadpole sheets are 592 pt tall, more than the 540 pt smallest window; how AppKit places such a sheet is [unverified]. `after-sheet-pause-light.png` | P3 |
| [#604](https://github.com/dills122/tadpole/issues/604) | Space shows "about 0 B" reclaimable for the main checkout, which can never be removed. `after-window-space-1100-light.png` | P3 |

## What the pictures cannot show

The sidebar, the toolbar, sheets attached to a real window, focus rings, hover and pressed states, the pointing hand, Increase Contrast, Reduce Transparency, and what VoiceOver reads ([Swift and macOS guide, 19](../../standards/swift-macos-guide.md#offscreen-rendering-and-its-limits)).

## For the owner, on a real Mac

Light and Dark, at the default window and at the smallest (drag it down to 860 × 540).

- [ ] **Look**: Worktrees, Cleanup and Settings. Second lines are now black (white in dark) instead of grey. Is the hierarchy still clear (names bold, second lines smaller)? If you prefer grey, the revert is one line (`UITextColor.content` in `app/Sources/UI/Tokens.swift`).
- [ ] **Warnings**: Cleanup's "cannot be selected" reasons, the Remove sheet's "what is deleted" line, the force sheet title. Each has a coloured symbol and readable black (white) words.
- [ ] **Service down**: `tadpole service stop`, open the window: "Showing nothing until the service answers." (no spinner that never ends). Start it again: the lists come back by themselves.
- [ ] **Cleanup at 860**: paths end in the worktree's folder ("…/tadpole-115").
- [ ] **Sheets at 540 pt tall**: open Pause on a repository with the window at its smallest. Can you reach Cancel and Pause?
- [ ] **VoiceOver**: in Cleanup, move to a dimmed checkbox: it reads "Select <folder>" then "Cannot be selected: <reason>". Tab through Cleanup and Worktrees with Full Keyboard Access on: focus follows reading order and every control can be reached.
- [ ] **Increase Contrast** on: text stays readable; chips keep their symbol and words.

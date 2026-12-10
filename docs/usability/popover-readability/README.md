# Popover readability (issue #224)

**STATUS: for the owner, 2026-12-10.** Before and after pictures of the menu bar popover, drawn offscreen by `UIPolishRenderTests.testPopoverReadabilityPictures` with the made-up data of `PolishFixtures`. Everything here is **[unverified] on a real Mac** until you tick the click-check at the end. The popover stays inside the approved design ([app-ui.md 4.6.1](../../design/app-ui.md#461-popover-360-wide)): 360 pt wide, sized to its content, at most 520 pt tall, no scroll area, the same four actions. No feature was added and the service protocol is unchanged.

To redraw: `TREEPOOL_POLISH_DIR=/tmp/popover swift test --filter UIPolishRenderTests/testPopoverReadabilityPictures` in `app/`.

## Sizes

The popover is 360 pt wide on every screen, so the only size that changes is the height it may use.

- **default**: a normal screen (900 pt usable), so the 520 pt cap applies.
- **smallest**: the shortest real screen named here, a 13-inch Mac at the "Larger Text" display setting (1024 × 640 pt), about 556 pt usable under the menu bar and the Dock [inferred], so the height budget is 516 pt and the row cap bites. States that look the same at both sizes are shown once.

## What changed, and what to look at

| # | Pictures | Before | After |
|---|---|---|---|
| 1 | `*-1-one-repo-card-default-*` | Light-grey second lines ("They work, but each is a full copy.", the disk and free space, "Running") | The same words in the primary text colour; "Running" has a green check beside it (words and a symbol, never colour alone) |
| 2 | `*-2-three-kinds-smallest-*` | The reassurance "They work, but each is a full copy." sat under all three lines, so it read as if it explained low space and the moved repository | It sits under the line it explains (worktrees made without Tadpole) |
| 3 | `*-3-many-with-card-smallest-*` | Short screen with the card: 2 rows and "6 more in the window" | The same cap; each row has the name on its own line and the chip, count and free space under it |
| 4 | `*-4-long-names-paused-default-*` | "custom…n-service": a long name was cut to make room for the chip and the count on the same line | The name has the whole line and is drawn whole; the chip, "21 worktrees" and "279.8 GB free" are under it in full |
| 5 | `*-5-empty-default-*` | "No repositories yet", a grey sentence and the Enroll button | The same calm layout; the sentence is in the primary colour |
| 6 | `*-6-service-down-default-*` | "The service socket does not exist. Retrying automatically." in grey on the red tint | "The app cannot find the service. It keeps trying by itself." in the primary colour |

The disk path moved: it was the second line ("/System/Volumes/Data · 279.8 GB free"); now it is added after the free space only when the whole path fits ("5 worktrees · 182.4 GB free on /"), so it is never cut. With a long path such as `/System/Volumes/Data` it does not fit, and the row shows "21 worktrees · 279.8 GB free". Hovering the row shows the name and every fact with the disk, and VoiceOver reads them all ("Not covered, 21 worktrees, 279.8 GB free on /System/Volumes/Data"). The window's Overview still groups repositories by disk.

All service-down and registry banner sentences were reworded without "socket", "registry", "handshake" or "status check" (`ConnectionBannerTests.testTheBannerUsesNoJargonForAnyDownReasonOrRegistryState`). The version-mismatch banner keeps its version names (an existing test requires them). The same banner shows in the window, so it changes there too.

## Contrast, measured from the pictures

The highest contrast between a text's pixels and the background beside it, WCAG relative luminance, read from the PNGs with a throwaway script (it is not committed) [measured, offscreen render]. The offscreen backdrop is a flat grey (white 0.96 in light, 0.12 in dark), not the real popover material, so the numbers on a real Mac will differ [unverified].

| Text | Light before | Light after | Dark before | Dark after |
|---|---|---|---|---|
| Card note, on the orange tint | 3.04 | 11.31 | 4.73 | 7.99 |
| Row second line | 3.07 | 12.11 | 6.25 | 11.35 |
| "Running" | 3.07 | 12.11 | 6.25 | 11.35 |
| Service-down sentence, on the red tint | 3.03 | 10.89 | 5.20 | 9.09 |

The floor is 4.5:1 for text up to 17 pt ([app-ui.md 4.9](../../design/app-ui.md#49-dark-and-light-colour-and-contrast)). The system secondary colour measured about 3:1 in light offscreen, so in the popover grey is now kept for labels and hints only: the "REPOSITORIES" heading, the shortcut hints (↩, ⌘,, ⌘Q), the chevrons and "N more in the window"'s icon. Design 4.3 says secondary text "meets contrast in both appearances [documented ... the ratios are not computed here]"; this measurement does not agree in light, and the rest of the app still uses the secondary colour for second lines. Whether to change that app-wide is an owner decision, not made here.

## Heights

`PopoverSummaryLayoutTests` printed, after: 1 repository 295 pt; 6 or more 515 pt; with the card, 1 repository 414 pt and 4 or more 490 pt [measured, offscreen]. Every case stays under 520 pt. The one-repository-with-card picture went from 418 to 414 pt because the note now sits 4 pt under its line instead of 8 pt under the whole card.

## What the pictures cannot show

The popover's own frame and material, vibrancy, hover and pressed states, the pointing hand, focus rings, Increase Contrast, Reduce Transparency and VoiceOver ([Swift and macOS guide, 19](../../standards/swift-macos-guide.md#offscreen-rendering-and-its-limits)).

## Click-check for the owner

Open the popover from the menu bar in Light and in Dark, on your normal screen and, if you can, with System Settings, Displays, "Larger Text".

| # | Do | Expect | Fail if |
|---|---|---|---|
| 1 | Look at the popover with one repository that has worktrees made without Tadpole. | Every sentence is easy to read on the real material; "Running" has a green check; the card says what happened, then "They work, but each is a full copy." right under it, then **Review**. | Any sentence looks faint, or the note reads as if it belongs to another line. |
| 2 | Give a repository a long name (or look at your longest one). | The name is whole on its line; the chip, count and free space are whole under it. Hovering shows the name and the disk. | A cut name or a cut count or free space. |
| 3 | Stop the service (`tadpole service stop`) and open the popover. | The red card says "The app cannot find the service. It keeps trying by itself." and how to start it, in readable text. | "socket" or other technical words, or faint text on the red. |
| 4 | With VoiceOver on, move through the popover. | The header reads "Tadpole, Running"; a row reads its name, then the chip, the count, the free space and the disk; **Review** has the hint "Opens Needs attention in the window". | A row that does not say its disk, or an unlabelled control. A worker cannot try this. |
| 5 | With Full Keyboard Access on, Tab through the popover; press Return, ⌘, and Escape. | Focus moves top to bottom (Review, each row, the actions); Return opens Tadpole; ⌘, opens Settings; Escape closes the popover. | A control focus cannot reach. |
| 6 | Turn on Increase Contrast. | Text stays readable; chips keep their symbol and words. | Anything that disappears. |

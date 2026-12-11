# About screen: the maker credit and the links ([#297](https://github.com/dills122/tadpole/issues/297))

> **Superseded in part, 2026-12-11 (owner request: "our About screen is way too busy, cut it down a lot").** About now
> shows only the icon, the name, the version and build, the credit line and two links (Project page on GitHub,
> Website). "Report a problem", "Read the license" and the two maker links moved to **Help and information** at the
> bottom of Settings, with the speed line and the license line; the update controls moved to **Settings > Updates**.
> The five-link checklist below is the record of the earlier screen. See [the brief](../../brief.md#2026-12-11-about-cut-down-owner-request).

**STATUS: for the owner, 2026-12-10.** Swift only; the service protocol and the removal and update flows are untouched. Everything here is **[unverified] on a real Mac** until you tick the [click-check](#for-the-owner-on-a-real-mac). To redraw, in `app/`:

```
TADPOLE_ABOUT_RENDER_DIR=/tmp/about swift test --filter AboutRenderTests
```

Before: [light](../ui-pass-2/after-sheet-about-updates-light.png) (pass 2; pass 3 then capped sheets at 500 pt, which pushed the links below the fold). After: [light](after-sheet-about-light.png), [dark](after-sheet-about-dark.png). The pictures are drawn offscreen at the sheet's own 460 pt width, reduced to 256 colours; the sheet scrolls above its fixed Close button, so the Updates text is cut at the bottom of the picture.

## What changed

| What | Detail |
|---|---|
| Maker name | `AboutLinkSet.current.makerName` is "Dylan Steele" (owner answer, 2026-12-10). |
| Credit form | ONE constant, `AboutLinks.creditForm` (`app/Sources/Settings/AboutLinks.swift`). `.personAtOrganisation` (shipped) reads **"Made by Dylan Steele at Shrimpworks"**; `.organisationOnly` reads **"Made by Shrimpworks"**. The owner confirmed this form (2026-12-10, relayed by the orchestrator). |
| Links | Added "Report a problem on GitHub" (`https://github.com/dills122/tadpole/issues`, the tracker the README already names). Repository and license links were there. The Links section now sits above Updates so it is not below the fold. |
| Maker links | Owner final answer (2026-12-10, Q20): `AboutLinkSet.current.makerSite` = `https://dsteele.dev` ("Maker's site") and `makerOrganisation` = `https://shwimp.studio` ("Shrimpworks"). https only; a value set back to `nil` draws no link. |
| Contrast | No new colours. Credit and licence are primary and secondary text (14.94 / 12.23 primary, [ui-pass-3](../ui-pass-3/README.md#contrast-measured)); links keep the system link colour (5.26 [colour], the one allowed use, pinned by `testNoButtonIsDrawnAsAccentColouredLinkText`). |
| VoiceOver | Each link is read as "<title>. Opens in your browser." (existing `a11yOpensBrowser`; `testEveryLinkHasWordsAndAnAccessibilityLabelNamingWhereItGoes`); reading order follows drawing order, links before updates. An offscreen view has no accessibility tree, so the spoken result is **[unverified]**. |

## Tests

Written before the code. In `AboutTests` (TadpoleSettingsTests): the shipped credit names Dylan Steele and Shrimpworks; each `AboutCreditForm` reads as asked and a missing name falls back to "Made by Shrimpworks"; the two maker addresses are exactly the owner's; **no dead or placeholder link shows** (all five shipped links are https on github.com, dsteele.dev or shwimp.studio, with no user, query, fragment or placeholder text, and the model opens exactly those five); a link with no address is not drawn; the links are drawn before the Updates text. Full Swift suite: see the PR body [measured, this branch].

## For the owner, on a real Mac

Light and Dark. Open **About Tadpole…** (the app's Settings or menu).

- [ ] The credit line reads "Made by Dylan Steele at Shrimpworks". (the form the owner confirmed)
- [ ] Links lists "Project page on GitHub", "Report a problem on GitHub", "Read the license", "Maker's site" (opens dsteele.dev) and "Shrimpworks" (opens shwimp.studio), and nothing else. Each opens the right page in your browser.
- [ ] All five links are visible without scrolling at the default sheet; the Updates text may scroll.
- [ ] VoiceOver on a link reads "Project page on GitHub. Opens in your browser."; Tab reaches each link, then Check now and Close.
- [ ] Increase Contrast on: the link text stays readable.
- [ ] Nothing in About looks like a placeholder or a dead link.

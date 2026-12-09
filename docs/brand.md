# Tadpole brand and identity

**Status: provisional.** The product name Tadpole was adopted by the owner on 2026-12-06 ([naming.md](naming.md), [brief entry](brief.md#2026-12-06-product-name-tadpole-adopted-and-vocabulary-scope)). The logo and brand kit below were made by the owner with another agent and handed to this repository as a zip (kept outside Git). The **kit's own README names Undercurrent as the official product mark and Pip as an alternate**, and this repository follows that. Whether the owner explicitly confirmed Undercurrent as the app mark is **not recorded anywhere in the repository**: see [Open questions](#5-open-questions-for-the-owner-not-decided-here), item 1. Until the owner confirms, treat the choice as provisional and cheap to reverse (the alternate family is kept in [`brand/alt/`](#4-the-alternate-pip)).

**Licence of these files (owner decision of 2026-12-07 and 2026-12-08, [brief](brief.md#2026-12-08-license-copyright-holder-apple-developer-account-and-open-source)): everything in `docs/brand/` is all rights reserved and is not under the Apache License 2.0 that covers the code.** The Tadpole name, logo and brand kit may not be reused without the owner's permission. The same note is in [NOTICE](../NOTICE). The repository is public; the files can be viewed and the README shows the mark, but viewing is not a licence to reuse them.

Nothing here is a trademark or availability claim. Name availability is unchecked ([R1b](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1b-name-availability-check-owner-task-not-a-worker-item)), and the kit says the same. <!-- legacy-name: the link target is a historical file whose name is kept -->

The kit's README, verbatim, is kept in [brand/README-source.md](brand/README-source.md). It is the source for everything in section 1. It describes the zip layout, so file names in it (`web/…`, `macos/…`) point into the zip, not into this repository; the repository layout is in section 3.

![Contact sheet from the kit: Undercurrent (primary, light and dark), Pip (alternate), and the two macOS app icons](brand/preview.png)

*Kit contact sheet (`brand/preview.png`). Its caption "Pip / primary" means the primary colour mode of the Pip artwork; it does not make Pip the product mark. The kit README says Pip is "deliberately an alternate icon, not the default product mark".*

## 1. The identity, as the kit defines it

| Item | What the kit says |
|---|---|
| **Undercurrent** (primary, "official product mark") | Three independent tadpoles orbit a shared filesystem core. A broken inner ring suggests an undercurrent. The idea maps to the product: several independent worktrees over one shared store. |
| **Pip** (alternate) | A friendly standalone tadpole mascot. Optional alternate app icon. May appear on a CLI welcome or help screen and on a website as the mascot. |
| Provenance | Both marks were "manually reconstructed as editable vector artwork from the selected concept images, retaining the chosen forms and colors"; they are **not exact pixel traces**. The kit calls the imagery "original Tadpole branding created for this project" with no third-party logos. These are the kit's statements; this repository has not verified them. |

### Palette (hex values from the kit)

| Name | Hex | Role |
|---|---|---|
| Deep pine | `#164E38` | Primary mark colour on light surfaces |
| Pond sage | `#78A88D` | Secondary colour (the lighter tadpole, inner ring, core) |
| Warm ivory | `#F7F4EA` | App icon tile and light surface |
| Dark surface | `#132B22` | Optional dark background (kit: "optional") |
| Light pine | `#B5DDC5` | Dark-background adaptation of deep pine |
| Sage (dark mode) | `#83B79A` | Dark-background adaptation of pond sage |

The kit gives no contrast ratios, no type scale and no named text colours. None are claimed here.

### Modes

Each mark has four SVG masters: **light**, **dark**, **black** and **white**. All have transparent backgrounds. Light and dark are full colour with explicit face fills. Black and white are single-colour with transparent cut-outs, for single-colour surfaces and template rendering.

### Usage rules from the kit

Do:
- Use the **light** version on light surfaces, the **dark** adaptation on dark surfaces, and **black or white** for single-colour surfaces and template rendering.
- Keep **generous clear space** around the mark.
- Use one AppIcon set only per target (see the macOS don't below).
- Switch assets by **application theme state** when the app theme overrides the OS setting.
- Use an **empty `alt`** when the mark is purely decorative, and `alt="Tadpole"` when it stands as the logo.
- Preview the app icon on a real Dock and the menu bar item on a real menu bar before shipping (the kit says this was not done).

Don't:
- Stretch the artwork or change its proportions.
- Put the full-colour mark on a surface it was not made for (light on dark or the reverse).
- Add **two AppIcon sets of the same name** to one target.
- Use Pip as the default product mark.
- Use the 192 and 512 px web PNGs as maskable manifest icons (the kit says they are not designed for it).
- Show CLI art in JSON output, scripts, piped stdout, narrow terminals or machine-oriented commands; see [brand/cli-banner.md](brand/cli-banner.md).
- Expect the 18 px menu bar template to keep the tiny central arcs distinct: the kit warns they "may become less distinct".

## 2. Decision record (provisional)

| Date | Decision | Who | Status |
|---|---|---|---|
| 2026-12-06 | Product name **Tadpole** | Owner | Decided. Availability unchecked. |
| 2026-12-06 | Brand kit supplied by the owner (zip, outside Git) | Owner | Received. No owner statement on file about which mark is the app mark. |
| 2026-12-06 | **Undercurrent is the app and product mark; Pip is a kept alternate** | The kit README, followed by this worker | **Provisional.** Needs the owner's confirmation. Reversing it means swapping the files named in section 3, not redesigning anything. |
| 2026-12-06 | Mark files live in this repository under `docs/brand/`; the app carries three small PNGs | This PR | Proposal until merged. |

This record is also in the [brief](brief.md#2026-12-06-brand-kit-received-undercurrent-follows-the-kit-provisionally). No source id has been assigned: the zip is outside Git and the owner's message to the orchestrator is in a brief kept outside Git.

## 3. What is in the repository

Only the assets the project needs are committed. The other mark's raster exports, web favicons, 192 and 512 px PNGs and `.ico` files are **not** committed; they stay in the kit zip.

| Path | What | Size |
|---|---|---|
| [`brand/README-source.md`](brand/README-source.md) | Kit README, unchanged | 7 KB |
| [`brand/svg/`](brand/svg/) | Undercurrent SVG masters: `undercurrent-light.svg`, `-dark.svg`, `-black.svg`, `-white.svg` | 5.4 KB |
| [`brand/macos/undercurrent-app-icon.svg`](brand/macos/undercurrent-app-icon.svg) | App icon source (ivory rounded tile) | 1.4 KB |
| [`brand/macos/Tadpole.icns`](brand/macos/Tadpole.icns) | Prebuilt icon file for non-Xcode packaging (the kit's `undercurrent.icns`, renamed) | 144 KB |
| [`brand/macos/Tadpole.xcassets/`](brand/macos/Tadpole.xcassets/) | Xcode catalog: `AppIcon.appiconset` (16 to 512 pt, 1x and 2x), `UndercurrentMenuBar.imageset` (template, 18 and 36 px), `Undercurrent.imageset` (light and dark, 256 and 512 px) | 280 KB |
| [`brand/cli/`](brand/cli/) | Undercurrent terminal art, 8 text files: ASCII, Braille and ANSI (light and dark terminal), each compact (24 columns, 11 lines) and large (40 columns, 19 lines) | 42 KB |
| [`brand/alt/pip/`](brand/alt/pip/) | Alternate family: Pip SVG masters only | 3.4 KB |
| [`brand/preview.png`](brand/preview.png) | Kit contact sheet showing both families | 128 KB |
| [`../app/Sources/App/Resources/`](../app/Sources/App/Resources/) | Three PNGs used by the app (copies of catalog files): `brand-menubar-template.png` (36 px), `brand-mark-light.png` and `brand-mark-dark.png` (256 px) | 25 KB |

The SVGs were checked before copying: no `<script>`, no `href`, no embedded raster, no external reference. The CLI `.ansi` files were checked: the only escape sequences are SGR colour (`ESC [ … m`, 24-bit foreground and background) and reset; widths are 24 and 40 columns.

### What the app does with them

Wired in this PR ([`app/Sources/App/BrandImages.swift`](../app/Sources/App/BrandImages.swift), [`Views.swift`](../app/Sources/App/Views.swift)):

- **Menu bar:** the Undercurrent template image replaces the `tree` symbol while the connection is connected, connecting or idle. The warning triangle stays for the error states. If the PNG cannot be loaded the old `tree` symbol is used, so the item is never blank.
- **In-app mark:** a 24 pt mark beside the title in the menu bar window, light or dark by colour scheme, hidden from accessibility (the title names the app).
- **Test:** `BrandImagesTests` checks that the three PNGs load, that the menu bar image is a template and that the light and dark marks differ.

**Why plain PNGs and not the catalog.** With SwiftPM, `swift build` copies an `.xcassets` folder into the resource bundle **without compiling it** (verified on Swift 6.3.3 in this repository: the bundle holds the raw `Tadpole.xcassets` folder and no `Assets.car`). `Image("Name", bundle: .module)` would then find nothing, and the menu bar item would be blank. A catalog is only compiled by an Xcode build. So the app target carries the three PNGs it needs and loads them by URL. The full catalog is kept under `docs/brand/macos/` for packaging.

#### What remains (not done here)

- **The `.app` icon.** `TadpoleMenuBar` is an executable target built by SwiftPM and has no bundle. The icon appears only once packaging (item 6.1a) builds a real bundle. 6.1a should copy `docs/brand/macos/Tadpole.icns` into `Contents/Resources/`, set `CFBundleIconFile` to `Tadpole` in `Info.plist`, and use the same file for the dmg volume icon. Alternatively, an Xcode build can use `Tadpole.xcassets/AppIcon.appiconset`. Use one route, not both.
- **Visual check.** Nobody has seen the icon in a Dock, the menu bar template on a real menu bar, or the light and dark marks in the app window. The kit says the same of its own files. The owner should look once the app runs.
- **The `.icns`** was not re-exported natively. The kit suggests `iconutil -c icns macos/undercurrent.iconset -o Tadpole.icns` if a native re-export is preferred; the iconset folder is not committed (the catalog has the same PNGs).
- **User-facing strings.** The app still says "Tadpole" ("Tadpole" title, "Quit Tadpole", the service banner). That is rename item R1's job and is not changed here.

### README header

Added to `README.md` in this PR (PR #74, the README rewrite, has merged). It is 96 px, centred above the title, and switches with the viewer's colour scheme on GitHub:

```html
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/svg/undercurrent-dark.svg">
    <img src="docs/brand/svg/undercurrent-light.svg" alt="Tadpole" width="96" height="96">
  </picture>
</p>
```

Paths are relative to the repository root. If the README moves, or the image is shown on a docs site, the paths change. *(Written when the repository was private; it is public now.)* The repository was private; the logo becomes public only if the repository does, which is the owner's call (open question 8).

## 4. The alternate (Pip)

Kept so the owner can still choose, as SVG masters only (light, dark, black, white) in [`brand/alt/pip/`](brand/alt/pip/), plus the shared [contact sheet](brand/preview.png). Not committed: Pip's PNGs, `.icns`, iconset, `xcassets`, favicons and CLI banners. All of those are in the kit zip and can be regenerated from the SVGs, or copied from the zip if the owner picks Pip.

**To switch to Pip as the app mark later:** copy the zip's `macos/pip.xcassets` and `macos/pip.icns` in place of the Undercurrent ones (renaming the icns to `Tadpole.icns`), regenerate the three app PNGs from `Pip.imageset` and `PipMenuBar.imageset`, update `docs/brand/svg/`, and note the decision in the brief. The kit says Pip is meant for the mascot role either way.

## 5. Open questions (for the owner; not decided here)

> **Answered 2026-12-08 (owner, [brief entry](brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording), [#191](https://github.com/dills122/tadpole/issues/191)).** Questions 1 to 5, 7 and 8 are answered below, each marked *Answered*; question 6 stays an owner click-check item, tracked in [#175](https://github.com/dills122/tadpole/issues/175). The original text of each question is kept.

1. *Answered 2026-12-08: **Undercurrent is the app mark** (Pip stays the alternate).* **Which mark is the app mark?** The kit says Undercurrent is official and Pip an alternate; this repository followed it. Please confirm, or choose Pip, or ask for a different treatment.
2. *Answered: the name check R1b was answered on 2026-12-07 (the owner keeps the name Tadpole and accepts the remaining risk, [R1b entry](brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk)). Undercurrent and Pip are still names of the marks only.* **Trademark and name availability.** The kit says the names and branding "have not been checked for trademark or distribution-name availability". Nobody has searched crates.io, Homebrew, GitHub, domains or any trademark register for Tadpole, Undercurrent or Pip. Item R1b is the owner's check ([naming.md](naming.md)). Note that **Undercurrent and Pip are names of the marks only**; no decision uses them as product or feature names, and none should until checked.
3. *Answered 2026-12-08: **the system font; no custom typeface** and no font files.* **Fonts and licences.** The kit specifies **no typeface** and ships **no wordmark**: the marks are symbols only. The contact sheet is set in a sans-serif face the kit does not name. If a wordmark, website or installer needs type, a font must be chosen and its licence checked. The kit supplies no font files.
4. **Licence of the assets.** *Answered 2026-12-08: all rights reserved, see the note at the top and [NOTICE](../NOTICE).* The text below is kept as written and is superseded on the licence question only. The kit states no licence for the artwork and no copyright holder. It says the imagery is original. The repository has no licence statement for these files either. Who holds the rights, and under what licence they are released with the repository, is undecided. Until then, do not assume the marks are open for reuse, and do not add a licence header to them.
5. *Answered 2026-12-08: **the concept images are AI-generated under the owner's direction.** Copyright in AI-generated images may be limited or unavailable, so a hand-made or commissioned final mark is advisable before a wider launch (a note from this repository, not legal advice; no commission is requested now).* **Provenance of the concept images.** The marks were reconstructed "from the selected concept images". The kit does not say how those concept images were made (for example by an image generator, a designer, or a stock source), and this repository cannot tell. If the answer affects copyright or trademark registrability, the owner should confirm it. This worker makes no claim either way.
6. *Not answered: stays an owner click-check item, tracked in [#175](https://github.com/dills122/tadpole/issues/175).* **Does the app mark need a native check?** The kit says the `.icns` and catalog references were checked structurally but not built in Xcode or viewed on a real Dock or menu bar. The owner (or a human with the running app) should look; see "What remains" above.
7. *Answered 2026-12-08: **ASCII only; no setting.*** **Light or dark terminal art.** A CLI cannot reliably tell whether the terminal background is light or dark. The CLI banner doc defaults to plain ASCII (works on both) unless the user chooses. Does the owner want a setting for this, or ASCII only?
8. *Answered 2026-12-08: **the public repository and the public brand files are accepted**; the brand stays all rights reserved.* **Scope of use before the availability check.** [naming.md](naming.md) says nothing public may use the name until R1b. The same applies to the marks: *(Superseded as a fact on 2026-12-08: the repository is public [measured, GitHub API on that date] and the README shows the mark. The name question is answered in the [R1b entry](brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk).)* The text as written: this repository is private, but a README logo, a release asset or a website would make them public. The owner decides when.

## 6. Plan items

Brand and identity items are in the [backlog v2](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#brand-and-identity-items-added-2026-12-06): the app icon and menu bar wiring (done in this PR, with what remains), the CLI banner (after PR #68 merges), the README header (done in this PR), packaging icons for 6.1a, and the rename PR R1 carrying the brand strings. <!-- legacy-name: the link target is a historical file whose name is kept -->

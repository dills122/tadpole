# Tadpole brand asset kit

**Undercurrent** is the official product mark. Three independent tadpoles orbit the shared filesystem core, with a broken inner ring suggesting an undercurrent. **Pip** is the friendly standalone mascot. Both were manually reconstructed as editable vector artwork from the selected concept images, retaining the chosen forms and colors; they are not exact pixel traces.

## Quick start

| Use | Recommended file |
|---|---|
| Website logo / light background | `web/undercurrent-light.svg` |
| Website logo / dark background | `web/undercurrent-dark.svg` |
| Website mascot | `web/pip-light.svg` or `web/pip-dark.svg` |
| Browser favicon | `web/favicon.svg`, `web/favicon.ico` |
| Apple touch icon | `web/apple-touch-icon.png` |
| App install icons | `web/icon-192.png`, `web/icon-512.png` |
| Native macOS app icon | `macos/undercurrent.icns` |
| Xcode asset catalog | `macos/undercurrent.xcassets/` |
| Optional alternate Pip app icon | `macos/pip.icns` or `macos/pip.xcassets/` |
| macOS menu bar | UndercurrentMenuBar or PipMenuBar template image set |
| CLI | `cli/undercurrent-compact.ascii.txt`, `cli/pip-compact.braille.txt`, or the ANSI alternatives |

## 1. Artwork and color

- Primary deep pine: `#164E38`
- Pond sage: `#78A88D`
- Warm ivory: `#F7F4EA`
- Optional dark surface: `#132B22`
- Dark-background adaptations: light pine `#B5DDC5`, sage `#83B79A`.

The SVG files in `svg/` are the editable source masters. Light/dark full-color variants have explicit facial-feature fills; black/white monochrome variants use transparent cutouts. All masters have transparent backgrounds. PNG exports are grouped by artwork and color mode; sizes are widths in pixels, with the mascot retaining its natural aspect ratio. Use the light version against light surfaces, the dark adaptation against dark surfaces, and monochrome for single-color surfaces or template rendering. Keep generous clear space and do not stretch the artwork.

The app icon variants use an ivory rounded tile with transparent corners. The web favicons and install PNGs use that same tile, while favicon.svg is the transparent standalone primary mark. Pip is deliberately an alternate icon, not the default product mark.

## 2. Website

Copy the needed files from `web/` into a static asset directory, e.g. `/assets/tadpole/`.

```html
<link rel="icon" type="image/svg+xml" href="/assets/tadpole/favicon.svg">
<link rel="icon" href="/assets/tadpole/favicon.ico" sizes="any">
<link rel="apple-touch-icon" href="/assets/tadpole/apple-touch-icon.png">

<picture>
  <source media="(prefers-color-scheme: dark)"
          srcset="/assets/tadpole/undercurrent-dark.svg">
  <img src="/assets/tadpole/undercurrent-light.svg"
       alt="Tadpole" width="48" height="48">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)"
          srcset="/assets/tadpole/pip-dark.svg">
  <img src="/assets/tadpole/pip-light.svg"
       alt="Pip, the Tadpole mascot" width="320">
</picture>
```

If application theme overrides OS preference, select the matching asset using application theme state instead. For decorative uses, use an empty alt attribute. The 192/512 PNGs are suitable for ordinary manifest icons; they are not specially designed maskable icons. No web manifest is supplied because the actual site scope, routes and application settings are unknown.

## 3. macOS

Use **one** of the supplied AppIcon sets with the desired primary artwork:

- Copy `macos/undercurrent.xcassets/AppIcon.appiconset` into the existing application's asset catalog, or add the complete catalog if appropriate.
- The individual iconsets contain the standard 16, 32, 128, 256 and 512-point filenames and @2x companions through 1024 pixels.
- Prebuilt ICNS files are provided for non-Xcode workflows. On macOS, if a native re-export is preferred:

```sh
iconutil -c icns macos/undercurrent.iconset -o Tadpole.icns
iconutil -c icns macos/pip.iconset -o Pip.icns
```

The application image sets provide light/default and dark appearance variants at 1x and 2x. The menu bar image sets provide 18/36-pixel black template artwork with transparent facial features, suitable for tinting by the system. Merge the uniquely named image sets from the two catalogs if both are being included. Do not add two AppIcon sets of the same name to the same target.

SwiftUI example (after copying image sets into the project's catalog):

```swift
Image("Pip")
    .resizable()
    .scaledToFit()
    .frame(width: 120)

Image("UndercurrentMenuBar")
    .renderingMode(.template)
```

For AppKit, use the matching template image and mark it as a template if necessary. A monochrome mark at menu bar size is intentionally simplified by the limited raster resolution; tiny central arcs may become less distinct.

The ICNS container and asset catalog references have been checked structurally, but the package was created outside macOS and has not been built in Xcode or visually tested on a real Dock/menu bar. Preview those in the target app before shipping. No app bundle identifier, entitlements or project settings have been changed.

## 4. CLI

Each asset has compact (24 columns) and large (40 columns) terminal representations:

- `*.ascii.txt`: plain ASCII, safe on non-Unicode terminals.
- `*.braille.txt`: Unicode Braille pattern approximation; requires a compatible terminal font.
- `*-light-*.ansi` / `*-dark-*.ansi`: actual ANSI true-color sequences with upper/lower half-blocks. Choose for light or dark **terminal background**. These aren't terminal images; they are text approximations from the vector raster.

Example:

```sh
cat cli/pip-compact.ascii.txt
cat cli/undercurrent-compact.braille.txt
cat cli/pip-dark-compact.ansi
```

Use the ASCII fallback by default when capabilities are unknown. ANSI display requires a compatible terminal, UTF-8 and 24-bit color support. Some terminal emulators can render native graphics, but those protocols are not universal; the transparent PNGs can be used by an optional terminal-specific integration.

Suggested CLI behavior:

- Show Pip optionally on a welcome/help screen; use Undercurrent in brand-oriented output.
- Disable artwork for JSON output, scripts, piped stdout, narrow terminals and machine-oriented commands.
- Respect `NO_COLOR` and explicit user preferences.
- Keep ordinary error messages readable with no art required.
- Treat true-color art as an opt-in or capability-detected embellishment; do not emit raw escape codes to redirected output.
- If a terminal font lacks Braille or block characters, fall back to the plain ASCII files.

## 5. Directory layout

```
svg/               Editable vector masters (both marks, four modes)
png/               Transparent raster exports, multiple resolutions
web/               Deployment-ready web assets and favicon aliases
macos/             ICNS, standalone iconsets, Xcode catalogs, templates
cli/               ASCII, Braille, ANSI terminal artwork
preview.png        Visual contact sheet
README.md          This integration guide
```

All imagery is original Tadpole branding created for this project. No third-party software logos are embedded. The proposed names and branding have not been checked for trademark or distribution-name availability.

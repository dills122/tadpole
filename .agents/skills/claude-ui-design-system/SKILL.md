---
name: ui-design-system
description: Define and review design tokens, component states, responsive layouts, accessibility and developer handoff for an authorized UI task.
---

# UI Design System

Adapted and condensed from AI Central's `claude-ui-design-system`, upstream
`alirezarezvani/claude-skills` at `fcd4fa1b203a9a0dc44d2482af21adfb53b7a727`, MIT.
See [LICENSE](LICENSE). This text-only edition omits the token generator, framework/tool
setup and long references. It does not authorize a redesign, installs or new tooling.

## Establish the existing system

Read the project's brand and UI guidance first. Preserve existing tokens and system fonts.
Use the approved app system accent for SwiftUI; do not apply a web palette to native controls.
For the public site, work only on its authorized `site` branch and task-owned paths.

## Tokens

1. Identify the existing brand color and visual direction; do not choose an arbitrary preset.
2. Define named semantic tokens for text, surfaces, primary/secondary actions, focus and feedback.
3. Keep typography, spacing, borders, shadows, motion and breakpoints in the same small vocabulary.
4. For HTML/CSS, hand-author CSS custom properties using the site's existing conventions.
   No generator, Node setup, Tailwind or design-tool plugin is needed.
5. Check every foreground/background pair: normal text at least 4.5:1, large text at least 3:1,
   meaningful graphics and UI boundaries at least 3:1. Large means 18pt regular or 14pt bold.
   A calculated palette alone does not prove contrast.

## Components and states

- Inventory the components actually needed. Compose simple controls into larger structures;
  do not build an abstract library for a small static page.
- Map component colors, type and spacing to named tokens. Document only the variants in use.
- Cover default, hover, active, focus, disabled, loading, error and empty states when applicable.
- Use native HTML controls and semantic landmarks. Give icon controls accessible names.
- Keep focus visible and navigation keyboard operable; never communicate status by color alone.

## Responsive design

- Start with content and narrow layouts. Use fluid sizing such as CSS `clamp()` where appropriate.
- Choose breakpoints where content needs them; sample scales are examples, not mandated values.
- Check typography, spacing, images and controls at phone, tablet and desktop widths.
- Avoid overflow and clipped text; verify zoom and reduced-motion settings.
- Prefer comfortable 44px targets; meet the applicable accessibility minimum with spacing exceptions.

## Handoff and verification

- Record token names, usage, component states and accessibility decisions in the authorized handoff.
- Use existing CSS and documentation conventions. No framework, Figma sync, build pipeline,
  telemetry or external font installation is implied.
- Check the actual page in the approved session browser; report observed results and anything
  not checked. A token table is not evidence of a working or accessible interface.

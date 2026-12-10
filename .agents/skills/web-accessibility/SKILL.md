---
name: accessibility
description: Review semantic HTML, keyboard access, focus, contrast, motion, labels and responsive usability for an authorized web task.
license: MIT
metadata:
  author: web-quality-skills
  version: "1.1-tadpole.1"
---

# Accessibility

Condensed from AI Central's `web-accessibility`, upstream `addyosmani/web-quality-skills`
at `7b59d48aaf1f793935002f4998dfccc656f40839` (version 1.1), MIT; see [LICENSE](LICENSE).
This text-only edition omits tool installs, inapplicable login/media examples and long references.
It corrects the upstream contrast table's large-text units from px to pt.
Project standards win; this skill grants no permission to alter the site or install audit tools.

## Perceivable

- Provide informative image alt text; give decorative images empty alt text.
- Give icon buttons accessible names; hide decorative SVGs from assistive technology.
- Normal text needs 4.5:1 contrast; large text needs 3:1. Large text is at least 18pt regular
  or 14pt bold (24px or about 18.67px). UI components and meaningful graphics need 3:1.
- Use words and, when useful, symbols alongside color for status and errors.
- Keep content usable at 200% zoom and reflowing in narrow viewports.

## Operable

- Prefer native `button`, `a href` and form controls, with their built-in keyboard activation.
  Do not add duplicate Enter/Space handlers to native buttons.
- Keep keyboard focus visible, in logical order and clear of sticky/overlapping content.
- Provide a skip link when navigation repeats; use semantic landmarks and a heading hierarchy.
- Avoid keyboard traps. Dialogs manage focus while open and restore it on close.
- Meet the WCAG 2.2 AA 24 by 24 CSS-pixel target requirement or its spacing/inline exceptions;
  44 by 44 is a comfortable recommendation, not a universal AA threshold.
- Respect reduced motion. Provide pointer alternatives to dragging when dragging is present.

## Understandable and robust

- Set the page language; keep repeated navigation and help in consistent positions.
- Use meaningful link text and programmatic form labels, not placeholders alone.
- Associate errors with controls; use appropriate live announcements for dynamic results.
- Prefer native semantics to ARIA; when needed, keep roles, states and names accurate.
- Avoid auto-playing media and controls that force a time limit without a way to extend it.

## Verify the actual experience

Use already available tools only; do not install global packages or fetch an audit CLI.
Automated reports cannot establish full conformance on their own.

- Tab through the page; activate controls with the keyboard and check focus visibility/order.
- Check with VoiceOver where available; report when it was not checked.
- Inspect contrast, narrow layouts, zoom and reduced-motion behavior.
- Check labels, alt text, headings and landmarks in the approved browser.
- Report concrete findings with affected elements, user impact and evidence; avoid compliance
  claims for checks that did not run.

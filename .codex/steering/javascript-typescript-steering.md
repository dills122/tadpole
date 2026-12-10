# JavaScript Steering For The Static Site

Adapted excerpts from AI Central's JavaScript/TypeScript steering. Applies only to browser
JavaScript if needed on the `site` branch. The inspected site is static HTML/CSS without a
package manifest; this guide does not introduce Node, TypeScript, a framework or a build step.
Project instructions and dated owner decisions take precedence.

- Keep module initialization free of hidden network, timer and registration side effects.
- Prefer explicit data flow, `const`, small cohesive functions and native browser APIs.
- Separate transformations from DOM/event adapters; reuse existing helpers before adding another.
- Validate external data for type, size, range, encoding and allowed values before use.
- Never use `eval`, `new Function` or string-built code with variable input.
- Use context-appropriate HTML/URL escaping; avoid injecting untrusted HTML.
- Keep secrets out of source, client bundles, errors, logs and fixtures.
- Throw `Error` instances, preserve causes and handle rejected promises explicitly.
- Await, return or deliberately own every promise; bound concurrent work and retries.
- Remove listeners, timers and handles on completion or cancellation.
- Bound caches and buffered data; preserve clarity over speculative optimization.
- Add no analytics, external fonts, remote assets or other network calls without the
  consent required by [project standards](../../docs/standards/core-tenets.md).
- Keep interactions semantic, keyboard accessible and functional without JavaScript where possible.
- Test actual behavior and failure paths with existing tools. Inspect console errors and
  desktop/mobile layouts in the session's approved browser when available.

[Testing gates](testing-quality-gates-steering.md) govern cost and CI. No new PR CI job,
package toolchain, TypeScript migration or dependency is authorized by these excerpts.

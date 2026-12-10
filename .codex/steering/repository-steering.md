# Repository Scope And Priorities

Adapted from AI Central's repository steering; provenance and exceptions are in
[the import record](../AI-CENTRAL.md). Project instructions and dated owner decisions win.

Tadpole makes ordinary Git worktrees share unchanged file blocks on macOS/APFS.
Git is the source of truth; failures hand work back to plain Git. Preserve user files,
reversibility, evidence labels and the frozen contracts.

## Active boundaries

- Rust workspace: core, shim, daemon and CLI. Keep policy separate from I/O adapters.
- `app/`: Swift/SwiftUI macOS app. Follow the approved
  [Swift and macOS guide](../../docs/standards/swift-macos-guide.md).
- `scripts/`: declared shell dialects and existing test entry points.
- `.github/workflows/`: GitHub Actions YAML; follow [CI policy](../../docs/ci.md).
  This guidance creates no jobs, hooks or automation.
- `infra/cloudflare/`: OpenTofu/HCL. Workers write code only; no credentials,
  plan, apply, state mutation or account access. The one-task X3 waiver is not reusable.
- Markdown: keep owner decisions in [the brief](../../docs/brief.md), evidence in
  [sources](../../docs/sources.md), preserve earlier measurements and label superseded proposals.
  Check relative links and source IDs after edits.
- Public HTML/CSS and any JavaScript belong to the `site` branch, never `main`.
  Guidance on `main` does not authorize a site redesign or change its branch ownership.

## Safe change boundaries

- Keep changes localized to the requested task; no unrelated refactors or generated churn.
- Prefer existing helpers, tokens and conventions over new abstractions or dependencies.
- Do not rename registered project paths, change public APIs or storage semantics incidentally.
- Frozen files need the owner's approved change request before any edit; a generic
  contract-first instruction never authorizes changing them.
- One task, one PR from its authorized base. Workers never merge.
- Skills describe methods; they do not authorize installs, network access, publishing,
  additional workers, extra reviews or changes outside assigned paths.

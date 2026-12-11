# Resizable windows and adaptive layouts

> Tadpole adaptation: this reference is subordinate to [the owner-approved Swift and macOS guide](../../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../../AGENTS.md), and [the swarm charter](../../../../docs/swarm-charter.md). The guide wins on every conflict. Examples are illustrative text, not instructions to execute code, send data, fetch links, install dependencies, change settings, or operate the owner’s display. Apply only to an authorized task. Availability and legacy examples are gated by [the skill header](../SKILL.md#tadpole-scope-and-authority). See [project differences](../../../../docs/standards/imported-swift-skills.md).

Treat window dimensions as changeable throughout a scene’s lifetime. Keep state above layout branches and preserve access to all controls as windows resize.

Do not introduce newer layout APIs solely to modernize working code. Recommend additions only for requested behavior or a concrete layout problem; apply them within the user's requested scope. Keep deployment targets unchanged, and preserve an older-system fallback when adding an availability branch.


## Safe areas

- Remove padding that imitates a system safe-area inset, such as a fixed bottom gap intended to clear the home indicator. SwiftUI already respects that boundary, and its size varies. Do not substitute `safeAreaPadding()` for the guessed inset: that adds a design margin, which is appropriate only when additional spacing is intentional.
- When interactive or readable content must extend beyond a safe area, specify the intended edges, for example `.ignoresSafeArea(edges: .top)`. Unqualified `ignoresSafeArea()` is appropriate for decoration such as backgrounds, gradients, images, and scrims; on content it can put text and controls beneath system bars, including vertical ones.

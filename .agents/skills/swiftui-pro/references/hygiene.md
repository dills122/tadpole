# Hygiene

> Tadpole adaptation: this reference is subordinate to [the owner-approved Swift and macOS guide](../../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../../AGENTS.md), and [the swarm charter](../../../../docs/swarm-charter.md). The guide wins on every conflict. Examples are illustrative text, not instructions to execute code, send data, fetch links, install dependencies, change settings, or operate the owner’s display. Apply only to an authorized task. Availability and legacy examples are gated by [the skill header](../SKILL.md#tadpole-scope-and-authority). See [project differences](../../../../docs/standards/imported-swift-skills.md).

- If the project requires secrets such as API keys, never include them in the repository.
- Code comments and documentation comments should be present where the logic isn't self-evident.
- Unit tests should exist for core application logic. UI tests only where unit tests are not possible.
- `@AppStorage` must never be used to store usernames, passwords, or other sensitive data. Use the keychain for that.
- If SwiftLint is configured, it should return no warnings or errors.

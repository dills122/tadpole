# Where the imported skills differ from our guide

2026-12-11 · Owner-approved text-only import for [issue #694](https://github.com/dills122/tadpole/issues/694).
The imported [SwiftUI Pro](../../.agents/skills/swiftui-pro/SKILL.md) and
[Swift Concurrency](../../.agents/skills/swift-concurrency/SKILL.md) skills are subordinate
to the [owner-approved Swift and macOS guide](swift-macos-guide.md), [AGENTS.md](../../AGENTS.md)
and the [swarm charter](../swarm-charter.md). They add review references, not new authority.
The guide's open recommendations remain open; importing a skill does not approve them.

| Upstream advice or example | Our rule retained |
| --- | --- |
| SwiftUI Pro defaults to iOS 27 / Swift 6.4 and includes folding-phone and Xcode 27 APIs. | [Inferred from the manifest](../../app/Package.swift): Swift tools 6.0, no language-mode override, hence Swift 6 language mode by default; macOS 14 minimum. This is not a Swift 5-mode package, and tools version is not a compiler pin. Removed mobile-only directions and changed `@ContentBuilder` examples to `@ViewBuilder`. New SDK/compiler features need verification and a separate authorized decision; keep macOS 14 fallbacks. |
| SwiftUI Pro permits legacy `ObservableObject`/`@Published`; concurrency examples also use them. | Guide §§3–4: new view-facing models use explicit `@MainActor @Observable`, `@ObservationIgnored` collaborators and Sendable boundary values. Retained legacy examples are historical comparisons only. No default-isolation setting change or blanket MainActor annotation for backend work. |
| Concurrency recommends `@concurrent` task entry by default and shows isolated conformances, isolated deinit, `Mutex` and `Observations`. | Guide §3 gates new isolation features on toolchain pinning and owner agreement. Prefer existing actor/nonisolated boundaries; do not adopt a new feature merely to follow a skill. `Mutex` is macOS 15+, isolated deinit examples cite macOS 15.4+, and `Observations` is macOS 26; none is an unconditional macOS 14 solution. Swift 6-only syntax and error enforcement are not Swift 5-mode advice. |
| Cancellation/debounce/retry examples omit generation guards; a delayed retry clears a stored task handle after waiting. | Guide §3 and incident 3: restartable tasks guard stale replies **and cleanup** with generation tokens. Cancellation and actor serialization alone do not prevent a late task from overwriting its replacement. The retry recipe was removed. |
| Concurrency prefers Swift Testing, ConcurrencyExtras and sometimes sleep-based tests; it offers build/migration commands, settings and dependency recipes. | Guide §§19–22: retain XCTest, injected time, explicit gates, fake system controls and disposable HOME/socket paths. Removed framework-migration, install, command, GUI and settings directions. Existing verification policy controls authorized code changes. |
| SwiftUI advice includes iOS hit targets, generic font/storage choices, `ImageRenderer`, `#bundle` and view-level formatting. | Guide §§4, 12, 14, 16 and 19: retain UIType/UISpacing and macOS hit targets, model/presentation/view separation, Bundle.main-first resource fallback and host-faithful offscreen checks. `ImageRenderer` advice does not prove AppKit-hosted layout or authorize a live-display check. |

Owner's UI verification ladder note: see [issue #694](https://github.com/dills122/tadpole/issues/694).

The [import record](../../.codex/AI-CENTRAL.md#swift-text-skills-added-2026-12-11) links the
two exact pins and per-file SHA-256/removal ledgers. All remaining Swift snippets are inert
illustrations, not instructions to execute code or send data. External links are citations only.
No hook, plugin, MCP configuration, executable helper or new build dependency is imported.

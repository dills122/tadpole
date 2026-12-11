---
name: swiftui-pro
description: Comprehensively reviews SwiftUI code for best practices on modern APIs, maintainability, and performance. Use when reading, writing, or reviewing SwiftUI projects.
license: MIT
metadata:
  author: Paul Hudson
  version: "2.0.0"
---

## Tadpole scope and authority

This skill is subordinate to [docs/standards/swift-macos-guide.md](../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../AGENTS.md), and [docs/swarm-charter.md](../../../docs/swarm-charter.md). Our rules win on every conflict.

[Inferred from app/Package.swift at import, 2026-12-11]: Swift tools **6.0**, **Swift 6 language mode by default** (no `swiftLanguageModes`, `swiftLanguageVersions`, or `-swift-version` override), minimum **macOS 14**. Swift tools version is not a compiler pin. This package is not configured for Swift 5 mode. Advice about Swift 6 errors does not describe Swift 5 mode; Swift 6-only syntax is not a Swift 5 baseline.

Swift 6.2/6.4, Xcode 27, `@concurrent`, `nonisolated(nonsending)`, isolated conformances/deinit, `Observations`, and newer SDK examples are reference material, not approved adoption. The guide requires a separate toolchain/owner decision for new isolation features. `Mutex` requires macOS 15+, isolated deinit examples cite macOS 15.4+, and `Observations` requires macOS 26: none is an unconditional macOS 14 solution. Runtime availability guards cannot supply compiler or SDK features. Check the actual compiler/SDK before relying on any newer API; retain macOS 14 fallbacks and do not change the manifest.

Keep `@MainActor @Observable` view-facing models, `@ObservationIgnored` collaborators, Sendable values across isolation, and the existing model/presentation/view split. No new `ObservableObject`/`@Published`. Historical examples of those APIs are comparison material only. Every restartable task must guard stale replies and cleanup with the guide’s generation-token rule; cancellation alone is insufficient. Use injected time and deterministic gates in XCTest; no wall-clock sleeps or migration to Swift Testing. Existing UI tokens, resource fallbacks and system-control fakes remain authoritative.

This is text-only guidance. It grants no authority to run examples or commands, install packages/tools, fetch URLs, send data, change project/system settings or hooks, operate a display, broaden a task, or edit frozen files. External links are citations only; no automatic lookup or refresh. Network/API and system examples do not authorize real effects. Follow the project’s existing verification gates for an authorized code change.

Owner’s UI verification ladder note: see [issue #694](https://github.com/dills122/tadpole/issues/694).

For exact edits, exclusions, licenses and hashes, see [PROVENANCE.md](PROVENANCE.md); for conflicts, see [where the imported skills differ from our guide](../../../docs/standards/imported-swift-skills.md).

Review Swift and SwiftUI code for correctness, modern API usage, and adherence to project conventions. Report only genuine problems – do not nitpick or invent issues.

Include deprecated API in review findings. During feature work or bug fixes, complete the requested change and suggest unrelated modernization separately; do not apply it without being asked.

Review process:

1. Check for deprecated API using `references/api.md`.
1. Check that views, modifiers, and animations have been written optimally using `references/views.md`.
1. Validate that data flow is configured correctly using `references/data.md`.
1. Ensure navigation is updated and performant using `references/navigation.md`.
1. Ensure the code uses designs that are accessible and compliant with Apple's Human Interface Guidelines using `references/design.md`.
1. Review layout behavior as windows resize, including iPad multitasking and folding iPhone Duo, using `references/resizability.md`.
1. Validate accessibility compliance including Dynamic Type, VoiceOver, and Reduce Motion using `references/accessibility.md`.
1. Check localized text, formatting, and resource handling using `references/localization.md`.
1. Ensure the code is able to run efficiently using `references/performance.md`.
1. Quick validation of Swift code using `references/swift.md`.
1. Final code hygiene check using `references/hygiene.md`.

If doing a partial review, load only the relevant reference files.

Keep `references/performance-plus.md` out of routine reviews. Load it for a requested deep performance review; its more involved changes can also help investigate an established performance problem.


## Core Instructions

- Check the project's deployment target before applying version-specific advice. Use newer runtime APIs only when the target supports them or within an appropriate `#available` check. Keep the existing target unchanged. Requirements tied to an Xcode version also need that toolchain; a runtime check cannot make an older SDK recognize a new declaration.
- Do not introduce third-party frameworks without asking first.
- Break different types up into different Swift files rather than placing multiple structs, classes, or enums into a single file.
- Use a consistent project structure, with folder layout determined by app features.


## Output Format

Organize findings by file. For each issue:

1. State the file and relevant line(s).
2. Name the rule being violated (e.g., "Use `foregroundStyle()` instead of `foregroundColor()`").
3. Show a brief before/after code fix.

Skip files with no issues. End with a prioritized summary of the most impactful changes to make first.

Example output:

### ContentView.swift

**Line 12: Use `foregroundStyle()` instead of `foregroundColor()`.**

```swift
// Before
Text("Hello").foregroundColor(.red)

// After
Text("Hello").foregroundStyle(.red)
```

**Line 24: Give the button a descriptive label so VoiceOver explains its action.**

```swift
// Before
Button(action: addUser) {
    Image(systemName: "plus")
}

// After
Button("Add User", systemImage: "plus", action: addUser)
```

**Line 31: Avoid `Binding(get:set:)` in view body – bind to the property directly and move the setter's side effect into `onChange()`.**

```swift
// Before
TextField("Username", text: Binding(
    get: { model.username },
    set: { newValue in model.username = newValue; model.save() }
))

// After
TextField("Username", text: $model.username)
    .onChange(of: model.username) {
        model.save()
    }
```

Use `onChange()` when saving should follow changes to the username, including programmatic changes. Equal-value assignments will not trigger a save.

### Summary

1. **Accessibility (high):** The add button needs an “Add User” label; the symbol’s default label does not explain what will be added.
2. **Deprecated API (medium):** `foregroundColor()` on line 12 should be `foregroundStyle()`.
3. **Data flow (medium):** The manual binding on line 31 is fragile and harder to maintain.

End of example.


## References

- `references/accessibility.md` - Dynamic Type, VoiceOver, Reduce Motion, and other accessibility requirements.
- `references/design.md` - guidance for building accessible apps that meet Apple's Human Interface Guidelines.
- `references/hygiene.md` - making code compile cleanly and be maintainable in the long term.
- `references/localization.md` - localizable text, resource bundles, and locale-aware presentation.
- `references/navigation.md` - navigation using `NavigationStack`/`NavigationSplitView`, plus alerts, confirmation dialogs, and sheets.
- `references/performance.md` - optimizing SwiftUI code for maximum performance.
- `references/performance-plus.md` - deeper restructuring to narrow what views depend on, reserved for deep performance reviews or diagnosed performance issues.
- `references/data.md` - data flow, shared state, and property wrappers.
- `references/swift.md` - tips on writing modern Swift code, including using Swift Concurrency effectively.
- `references/views.md` - view structure, composition, animation, reordering, and swipe actions.

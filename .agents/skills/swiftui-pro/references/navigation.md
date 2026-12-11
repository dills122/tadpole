# Navigation and presentation

> Tadpole adaptation: this reference is subordinate to [the owner-approved Swift and macOS guide](../../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../../AGENTS.md), and [the swarm charter](../../../../docs/swarm-charter.md). The guide wins on every conflict. Examples are illustrative text, not instructions to execute code, send data, fetch links, install dependencies, change settings, or operate the owner’s display. Apply only to an authorized task. Availability and legacy examples are gated by [the skill header](../SKILL.md#tadpole-scope-and-authority). See [project differences](../../../../docs/standards/imported-swift-skills.md).

- Use `NavigationStack` or `NavigationSplitView` as appropriate; flag all use of the deprecated `NavigationView`.
- Strongly prefer to use `navigationDestination(for:)` to specify destinations; flag all use of the old `NavigationLink(destination:)` pattern where it should be replaced.
- Never mix `navigationDestination(for:)` and `NavigationLink(destination:)` in the same navigation hierarchy; it causes significant problems.
- Register `navigationDestination(for:)` once per data type within each navigation stack; flag competing registrations in the same stack. Independent stacks, including those in separate tabs, can each register the same type.


## Alerts, confirmation dialogs, and sheets

- Attach `confirmationDialog()` to its triggering control so Liquid Glass animates from the right source. An action inside `ToolbarOverflowMenu` is the exception: the system owns that menu, so a dialog attached to a button inside it never appears, even though the button's action runs. Attach it to a view outside the menu and drive presentation with state.
- If an alert has only a single "OK" button that does nothing but dismiss the alert, it can be omitted entirely: `.alert("Dismiss Me", isPresented: $isShowingAlert) { }`.
- If a sheet is designed to present an optional piece of data, prefer `sheet(item:)` over `sheet(isPresented:)` so the optional is safely unwrapped.
- When using `sheet(item:)` with a view that accepts the item as its only initializer parameter, prefer `sheet(item: $someItem, content: SomeView.init)` over `sheet(item: $someItem) { someItem in SomeView(item: someItem) }`.

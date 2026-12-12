# swift-concurrency: provenance and local adaptations

- Upstream: https://github.com/AvdLee/Swift-Concurrency-Agent-Skill
- Owner/author: Antoine van der Lee (AvdLee / SwiftLee).
- Pinned commit: `3b1580d8398e0b5408b3bf0bada0e941a1cfc642`.
- Fetch date: 2026-12-11 (America/Toronto).
- License: [MIT](LICENSE), copied byte-for-byte from the pinned root LICENSE.
- Method: GitHub REST recursive tree at that exact commit, then raw Contents API requests with `ref=3b1580d8398e0b5408b3bf0bada0e941a1cfc642` into a new empty disposable directory. Only Markdown, LICENSE and display YAML (inspection only) were fetched. No upstream code or snippet was run; no interpreter or script was run inside the download directory.
- Review: every imported source file read end to end as untrusted data, including Swift code fences; UTF-8 control/format characters, hidden HTML and long base64-like tokens checked. Ordinary Unicode punctuation, emoji and tree-drawing glyphs are visible guidance, not hidden directives. No secret/credential request or hidden payload found. Remaining code fences are illustrative Swift, not executable helpers; URLs are citations only.
- Scope: real directory here; portable relative alias `.codex/skills/swift-concurrency` → `../../.agents/skills/swift-concurrency`, mirroring PR #620.
- Authority: this skill is subordinate to [the Swift guide](../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../AGENTS.md), and [the charter](../../../docs/swarm-charter.md). See [conflicts](../../../docs/standards/imported-swift-skills.md).

## Files and SHA-256

Source paths are relative to the pinned upstream repository. Imported paths are relative to this directory. Hashes cover exact bytes; the two columns distinguish audit inputs from adapted copies. PROVENANCE.md itself is project-authored, not an upstream import.

| Upstream file | Imported file | Source SHA-256 | Imported SHA-256 |
| --- | --- | --- | --- |
| `skills/swift-concurrency/SKILL.md` | [SKILL.md](SKILL.md) | `8c667b2ff988251c7c291abe046b77d7b8fcfbe3b5ed36961e25e224b1ead491` | `cb6051877c2d6eae63197884d8f14b338a165b5e21f46b0999802da308f527b9` |
| `skills/swift-concurrency/references/_index.md` | [references/_index.md](references/_index.md) | `7e9e076d885ef05402a67aa8a84b83e63a3c29b3d005816f6acb4c30b6d76531` | `20454029781e8637f5ac83a4b2c29fbcd8177882cb80a65a604402ec697327b0` |
| `skills/swift-concurrency/references/actors.md` | [references/actors.md](references/actors.md) | `2de7cebbdd1cbc2b7c9312c7b59a3f44ada0456b6e74579aae7fba3e02b0b5fe` | `739274987fe47fa2d0bd935fd7d2430583bb4517824f93017bb1f96ea95e3e44` |
| `skills/swift-concurrency/references/async-algorithms.md` | [references/async-algorithms.md](references/async-algorithms.md) | `9e16790e9b81850a37b3de995220074491f3efd5accab1f5daa0a633625fed40` | `b69ac1eba8c22046f6b5007b9280e40c3c86d24f5ea48c63e98fedf5c2615c45` |
| `skills/swift-concurrency/references/async-await-basics.md` | [references/async-await-basics.md](references/async-await-basics.md) | `e550aba692af77cf660ad6f754a65c52b01505cad234d159a6d47a919faaf536` | `29ab9c328d0c087dc0293176d44942e210208e135e7efb76b3fc2cacfff2abc7` |
| `skills/swift-concurrency/references/async-sequences.md` | [references/async-sequences.md](references/async-sequences.md) | `33d853118e37c1ac380c253200571efa44fe7127b9b6512ba95b43e670a5f453` | `6a7c54314a3e8dd4029719508839c32ba9f0bff4d251956ae7472699c6e43558` |
| `skills/swift-concurrency/references/core-data.md` | [references/core-data.md](references/core-data.md) | `c89c4846fa64a2389abf807684ed373a6c0e6d16351dfa051e1fd71b85444d00` | `9800c9e366009c2a1c382cc10f8b52e134452a5cbbbec560a905950c0e107250` |
| `skills/swift-concurrency/references/glossary.md` | [references/glossary.md](references/glossary.md) | `20dd1f05717810944af675db215d758efa5d1c7b487ee007faae1ec4e2a7c36f` | `9224c35de8a725f31fd193b8d795a93993a40ed91ce3f998118dc5639ec29553` |
| `skills/swift-concurrency/references/linting.md` | [references/linting.md](references/linting.md) | `ead994f6e254208acf298a588ad9a49bbd9779530f31e01c74c4d32d06a7bd4a` | `6ba8eb70d473c0c055b13d2ca8d4cb2d805bee272b78eaa465bdf84bfd67e4c3` |
| `skills/swift-concurrency/references/memory-management.md` | [references/memory-management.md](references/memory-management.md) | `28dcb8a7ff7411390ca0b7f1b0db16d6b00c3705bd6ed1f9b649c476bf0a7554` | `f9e799bd6851a27237f11d9eb2b497bfeb5ce334d718aee234c1de59a9b53773` |
| `skills/swift-concurrency/references/migration.md` | [references/migration.md](references/migration.md) | `9115da8228d3a19426869627c28b7ed444f8d783723039293cceb46a1fc1c570` | `f6819b30d8ae497411b1f13a3e5c42b2070a0f6d195296ab4b7268057c662090` |
| `skills/swift-concurrency/references/observation.md` | [references/observation.md](references/observation.md) | `5f08a877b7e29220acbbbec4cecdea5e3a0daa55b4fcdc390d0d46547ac33d8b` | `43cd62817ad570441a230fa4645dff534d6857b2e3b8027dedafb97c3a706098` |
| `skills/swift-concurrency/references/performance.md` | [references/performance.md](references/performance.md) | `dfd74c1c592ce42c520b54a309ba2b50e228608efa055fd6b597067e9ad71668` | `df0796c39cb237838d6fc6052cd2c3867827b99bc1b0aae51e7cc19bc43f4b66` |
| `skills/swift-concurrency/references/sendable.md` | [references/sendable.md](references/sendable.md) | `af8e026b3c205d3c3acb58bf9a59e456f063f564845f38020a91cac511a08ca8` | `7668b21795041ad42d3012c33f4d32cca7c3231e868630afab734523a7d96351` |
| `skills/swift-concurrency/references/tasks.md` | [references/tasks.md](references/tasks.md) | `0401a762683454149d5ca532684901f4fb5597a6821acacc8d49d037db9a37e9` | `4c2e42a9db6dc76d6ccfd3859955aba64cb713e0ce72a41ddc09537158df9a9b` |
| `skills/swift-concurrency/references/testing.md` | [references/testing.md](references/testing.md) | `3df9e839b3338dd473115d9ac8787a42d91b50a537fe40c55cf66d21034679db` | `5d224aedbddf99c8a8d275d03063c02f4250d519ffb8dbb2fca60af4dbd253b5` |
| `skills/swift-concurrency/references/threading.md` | [references/threading.md](references/threading.md) | `0a4e44bd27fdf852cf5f8f5aa64cfe15ba229fb7c885b3f69ed2afdbfac8752a` | `890dc14bc2fa65eccd373720b0addd75fa3b842456a37bd69a1470c768339c80` |
| `LICENSE` | [LICENSE](LICENSE) | `8f5fd8e5cddb015b5627e45e68b256356586144288a4a0a3db87e38bcb0c9155` | `8f5fd8e5cddb015b5627e45e68b256356586144288a4a0a3db87e38bcb0c9155` |

## Excluded files

`skills/swift-concurrency/agents/openai.yaml` is pure display metadata (names, descriptions, icon paths, color), but is omitted to keep the import Markdown plus license only. Root `agents/openai.yaml` is catalog/skill-registration metadata (`skills:`), not a pure display file, and is omitted. All plugin/marketplace manifests, assets, package.json, workflows, upstream sync-readme.js script under its .github/scripts directory, installation/README/contribution recipes, and upstream alias are omitted. No scripts, binaries, hooks, MCP configuration or command registration imported. The upstream tree has **15 topic references plus `_index.md`**; the index is retained for navigation, making 16 reference Markdown files.

## Removal and edit ledger

### SKILL.md

- Removed 2 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Task entry isolation”: blanket concurrent-task prescriptions conflict with our gated isolation policy.
- Removed section “Swift 6 Migration Quick Guide”: build/test commands and migration directions are replaced by project verification policy.
- Removed section “Common Scenarios”: default @concurrent example bypassed the project feature gate.
- Adapted Fast Path/background fixes/testing router/verification to explicit MainActor, existing XCTest gates and owner-approved isolation features.
- Added project authority/platform/safety/availability header and issue #694 pointer.

### references/_index.md

- Added project authority and illustrative-only safety header.

### references/actors.md

- Removed 11 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Custom Actor Executors”: advanced DispatchQueue implementation conflicts with the guide’s new-code concurrency direction.
- Removed remaining settings/tool/dependency/blanket-entry directions: **Enable**: `InferIsolatedConformances` upcoming feature.
- Added project authority and illustrative-only safety header.

### references/async-algorithms.md

- Removed section “Installation”: dependency manifest recipe would introduce an unapproved package.
- Added project authority and illustrative-only safety header.

### references/async-await-basics.md

- Removed 5 course promotion/cross-promotion line(s), including tracking URLs.
- Added project authority and illustrative-only safety header.

### references/async-sequences.md

- Removed 4 course promotion/cross-promotion line(s), including tracking URLs.
- Removed remaining settings/tool/dependency/blanket-entry directions: **Solution**: Create separate streams or use third-party libraries (AsyncExtensions).
- Added project authority and illustrative-only safety header.

### references/core-data.md

- Removed 5 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Default MainActor Isolation”: manual code generation and build setting changes are not authorized.
- Removed section “Debugging”: launch arguments and sanitizer/scheme changes are not imported.
- Removed section “Migration Strategy”: settings/code generation adoption recipe is outside this package’s scope.
- Removed remaining settings/tool/dependency/blanket-entry directions: 7. **Enable Core Data debugging** - catch thread violations | 10. **Test with Thread Sanitizer** - catch violations early
- Added project authority and illustrative-only safety header.

### references/glossary.md

- Added project authority and illustrative-only safety header.

### references/linting.md

- Added project authority and illustrative-only safety header.

### references/memory-management.md

- Removed 3 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Detection Strategies”: run-app/Xcode/Instruments operations are outside worker display authority.
- Removed section “Testing for Leaks”: sleep-based XCTest and invalid weak SwiftUI value example conflict with deterministic test policy.
- Added project authority and illustrative-only safety header.

### references/migration.md

- Removed 12 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “The Concurrency Rabbit Hole”: directions to change strict checking do not apply to this Swift 6 package.
- Removed section “Six Migration Habits for Success”: mode/default-isolation changes, weakening checks and multi-PR migration directions conflict with project rules.
- Removed section “Step-by-Step Migration Process”: dependency updates, settings and feature changes require separate owner decisions.
- Removed section “Migration Tooling for Upcoming Features”: migration commands, fix-its and settings mutation are excluded.
- Removed section “Using Xcode Refactoring”: Xcode GUI, derived-data clearing and restart directions are excluded.
- Removed section “Migrating from Combine/RxSwift”: outdated Observations claim, extra dependency and debounce examples without stale-task guards.
- Removed section “When to Use AsyncAlgorithms”: package adoption and Published suggestions do not override the guide.
- Removed section “Real-World Migration Examples”: dependency adoption, property-only isolation and task replacement without generation guards conflict with the guide.
- Removed section “Anti-Patterns to Avoid”: blanket AsyncAlgorithms adoption is not authorized.
- Removed section “Common Challenges”: dependency updates, mode changes and weakening strict checking conflict with project policy.
- Removed section “Summary”: migration commands and multiple PR directions do not apply to this import.
- Removed remaining settings/tool/dependency/blanket-entry directions: 2. **Check for updates first**: Library might have a newer version with concurrency support | 4. **Revisit regularly**: Set reminders to check if library has been updated
- Added project authority and illustrative-only safety header.

### references/observation.md

- Removed 1 course promotion/cross-promotion line(s), including tracking URLs.
- Added project authority and illustrative-only safety header.

### references/performance.md

- Removed 5 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Using Xcode Instruments”: GUI profiling directions do not authorize worker display access.
- Removed section “5. Match Task entry isolation to its synchronous prefix”: blanket concurrent task advice and retry cleanup without a generation token conflict with the guide.
- Removed section “4. Use non-suspending APIs”: the comparison incorrectly treats synchronous Task.checkCancellation as suspending.
- Removed section “Analyzing Suspensions in Instruments”: GUI operations and newer concurrent-task recipe are excluded.
- Removed section “Debugging Performance”: automatic profiling and re-profiling directions are outside task authority.
- Removed remaining settings/tool/dependency/blanket-entry directions: Anti-patterns to avoid with unstructured tasks: | - Starting on inherited `@MainActor` when nothing in the synchronous prefix (before first `await`) needs main actor. | - Moving trivial non-main lines off `@MainActor` when the same synchronous prefix already includes required main-actor mutation. | 3. **Use Instruments regularly** - catch issues early | 9. **Test on real devices** - simulators lie | 10. **Monitor in production** - real usage patterns differ
- Added project authority and illustrative-only safety header.

### references/sendable.md

- Removed 11 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Copy-on-write makes mutability safe”: the claim that every struct mutation creates a copy can imply that sharing one mutable binding is safe.
- Removed remaining settings/tool/dependency/blanket-entry directions: **Detection**: Enable Thread Sanitizer in scheme settings. | 8. **Test with Thread Sanitizer** - catches runtime data races
- Added project authority and illustrative-only safety header.

### references/tasks.md

- Removed 12 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Task entry isolation”: blanket concurrent-task prescription is gated by our guide.
- Removed section “Priority configuration”: analytics example conflicts with no telemetry.
- Removed section “Discarding Task Groups”: analytics/log uploads and UIApplication example are unnecessary effects and iOS scope.
- Removed section “Task.sleep() vs Task.yield()”: raw sleep debounce recipe conflicts with injected time and stale-task rules.
- Removed section “Advanced: Task Timeout Pattern”: raw sleep timeout must use project-owned injected timing.
- Removed remaining settings/tool/dependency/blanket-entry directions: - Picking entry isolation from the enclosing context rather than the task's synchronous prefix — `Task { await someActor.x() }` from a `@MainActor` context should be `Task { @concurrent in ... }`; a `Task` whose prefix mutates `@MainActor` state should stay on inherited `@MainActor` even if it also has a `print`.
- Added project authority and illustrative-only safety header.

### references/testing.md

- Removed 4 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Recommendation: Use Swift Testing”: the project retains XCTest.
- Removed section “Swift Testing Basics”: framework migration is not authorized.
- Removed section “Awaiting Async Callbacks”: Swift Testing and observation callbacks are replaced by deterministic XCTest guidance.
- Removed section “Setup and Teardown”: Swift Testing scoping traits are outside the current test framework.
- Removed section “Handling Flaky Tests”: ConcurrencyExtras installation and executor replacement are not authorized.
- Removed section “Main serial executor for all tests”: global executor replacement is not the project test strategy.
- Removed section “Common Patterns”: Swift Testing, ConcurrencyExtras and sleep examples conflict with the project strategy.
- Removed section “Testing Memory Management”: sleep-based deallocation tests conflict with deterministic gates.
- Removed section “Best Practices”: Swift Testing/executor adoption advice is replaced by our test policy.
- Removed section “Migration from XCTest”: test framework migration is not authorized.
- Removed section “Troubleshooting”: executor/dependency prescriptions do not apply.
- Removed section “Common Mistakes Agents Make”: blanket executor prescription is replaced by injected gates.
- Removed section “Testing Checklist”: framework/executor checklist is replaced by project verification policy.
- Retitled XCTest section and added project deterministic-gate/cancellation/stale-reply policy.
- Added project authority and illustrative-only safety header.

### references/threading.md

- Removed 6 course promotion/cross-promotion line(s), including tracking URLs.
- Removed section “Choosing Task entry isolation”: blanket concurrent-task recommendation conflicts with gated adoption.
- Removed section “Thread Execution Patterns”: Thread.current async examples conflict with Swift 6 diagnostics.
- Removed section “Swift 6.2 Changes”: settings enablement and async Thread.current examples are unsuitable baseline guidance.
- Removed section “Default Isolation Domain (SE-466)”: default-isolation settings recipe conflicts with explicit project ownership.
- Removed section “Debugging Thread Execution”: Thread.current workaround bypasses the diagnostic and GUI instructions are excluded.
- Removed section “Why Sendable Matters”: async Thread.current example is invalid in Swift 6 mode.
- Removed section “Migration Strategy”: mode/default-isolation/feature enablement needs separate owner decisions.
- Removed remaining settings/tool/dependency/blanket-entry directions: The same entry-isolation rule applies to any unstructured task: choose startup isolation by what the synchronous prefix needs. If nothing before the first `await` needs the main actor—whether that first operation is `Task.sleep`, an actor hop, a `print`, or a Sendable computation—prefer `Task { @concurrent in ... }` and hop back with `MainActor.run` only for the UI mutation. If the synchronous prefix already needs main actor for one statement, keep nearby cheap lines on main with it instead of splitting them out. | 8. **Enable Swift 6.2 features** - easier migration, better defaults | 9. **Set default isolation for apps** - reduce false warnings | - Picking task entry isolation by the enclosing context instead of by the task's synchronous prefix. A `Task { ... }` from `@MainActor` whose first `await` immediately hops away (with no main-actor work before it) should usually be `Task { @concurrent in ... }`.
- Added project authority and illustrative-only safety header.


## Final adaptation pass

- All references: removed stale plain-text Jump to lists after section removal; linked the local availability header so standalone reference reads retain the same gates.
- `references/testing.md`: Removed now-irrelevant Swift Testing/ConcurrencyExtras further-learning links.
- `SKILL.md`: Removed Swift Testing fix option; gated newer isolated-conformance suggestion at its use site.
- `references/async-algorithms.md`: Retitled Overview after removal of the installation subsection.
- `references/testing.md`: removed observation onChange/fulfillment example: onChange fires before the new value is committed, so the assertion needs an explicit post-change gate.
- `references/memory-management.md`: Removed weak-self polling recipes that promote self across a suspension; substituted project-owned cancellation/generation/lifetime guidance.
- `references/threading.md`: Replaced blanket no-mutation-after-await with project revalidation/generation rule.

- Final safety pass: removed residual launch-argument/Memory Graph operation directions from `references/memory-management.md`.

- All adapted Markdown: trimmed upstream trailing whitespace and normalized final newlines; unchanged LICENSE bytes retained.

## Review follow-up

- `references/async-algorithms.md` and `references/observation.md`: added explicit no-AsyncAlgorithms dependency boundary, injected sleeper/clock and generation-token rules; rewrote the manual-debounce mistake, solution, Best Practices items 1/6/7 and observation example comments to preserve the project-compatible pattern.

## Owner-authorized third review round (2026-12-11)

- `references/memory-management.md`: removed the three remaining sections “Long-running task (weak self required)”, “Cancellable work with cleanup” and “Polling service”. Their weak-self loops promoted the owner across suspension and swallowed sleep cancellation; they lacked generation guards. This completes the weak-self polling removal stated in the final adaptation ledger above.
- Aligned the long-running-task decision-tree branch and Best Practices items 1, 2, 3 and 8 with stored task ownership, explicit cancellation, narrow strong captures and generation guards on restartable replies and cleanup. No replacement polling recipe or executable helper was added.
- Refreshed the imported memory-management.md SHA-256; the pinned source hash and every other source/imported hash remain unchanged.

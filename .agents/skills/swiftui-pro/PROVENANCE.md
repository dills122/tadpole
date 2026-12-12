# swiftui-pro: provenance and local adaptations

- Upstream: https://github.com/twostraws/SwiftUI-Agent-Skill
- Owner/author: Paul Hudson (twostraws / Hacking with Swift).
- Pinned commit: `f2920b63995263f57b3e198674e89a602efba6d2`.
- Fetch date: 2026-12-11 (America/Toronto).
- License: [MIT](LICENSE), copied byte-for-byte from the pinned root LICENSE.
- Method: GitHub REST recursive tree at that exact commit, then raw Contents API requests with `ref=f2920b63995263f57b3e198674e89a602efba6d2` into a new empty disposable directory. Only Markdown, LICENSE and display YAML (inspection only) were fetched. No upstream code or snippet was run; no interpreter or script was run inside the download directory.
- Review: every imported source file read end to end as untrusted data, including Swift code fences; UTF-8 control/format characters, hidden HTML and long base64-like tokens checked. Ordinary Unicode punctuation, emoji and tree-drawing glyphs are visible guidance, not hidden directives. No secret/credential request or hidden payload found. Remaining code fences are illustrative Swift, not executable helpers; URLs are citations only.
- Scope: real directory here; portable relative alias `.codex/skills/swiftui-pro` → `../../.agents/skills/swiftui-pro`, mirroring PR #620.
- Authority: this skill is subordinate to [the Swift guide](../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../AGENTS.md), and [the charter](../../../docs/swarm-charter.md). See [conflicts](../../../docs/standards/imported-swift-skills.md).

## Files and SHA-256

Source paths are relative to the pinned upstream repository. Imported paths are relative to this directory. Hashes cover exact bytes; the two columns distinguish audit inputs from adapted copies. PROVENANCE.md itself is project-authored, not an upstream import.

| Upstream file | Imported file | Source SHA-256 | Imported SHA-256 |
| --- | --- | --- | --- |
| `swiftui-pro/SKILL.md` | [SKILL.md](SKILL.md) | `fc62139e262bd364cbbcab9b9f97557cd3fd6d2d4f73c4fab039d562fc324643` | `d292a6a47651dafcc95a5250749c37f5fea8c610946e8a435d555bd329c6b907` |
| `swiftui-pro/references/accessibility.md` | [references/accessibility.md](references/accessibility.md) | `46f865d3e5cf63f4394e8d55628e06897bf9eec7409d69331931225eac69a198` | `94c07c1f3448a0ff397bcb966bcfedb0d86462baa0ea4678cbc8d25b14b4699d` |
| `swiftui-pro/references/api.md` | [references/api.md](references/api.md) | `a12fb9dcc02093b560dd82e2882556d7cd2d6652edc0006eb24ebc14bc669448` | `f71a8f453e99ec152112f7bb895029e70aa19307359255a67711576da849912f` |
| `swiftui-pro/references/data.md` | [references/data.md](references/data.md) | `291a81fb0fc1befebcafe576d9e35cc8d47bb4d63baef50f6f2292300be797dd` | `a73fcdbe3daa75b61dfbdcaf9f34e9856a33d548794aecb8b11b31b26e115c4c` |
| `swiftui-pro/references/design.md` | [references/design.md](references/design.md) | `8f2d05504e4d51dc2a0d91d2b0a580457cd98d0145826e4c0bc35dc67f006793` | `6afa6c3b0097af46c33013f3151125480897e5ea573998efc8be8ce8b7e05eba` |
| `swiftui-pro/references/hygiene.md` | [references/hygiene.md](references/hygiene.md) | `18c945717a842912180c218c10e7e76b496c11a87a77c1be65a504c70850877c` | `5aa547d7d1c8574ac11ebb227b8b4d459b2d081bdfcaf7fe4084aacba0373314` |
| `swiftui-pro/references/localization.md` | [references/localization.md](references/localization.md) | `54f1d15bd8f726409a72622964005d2732148da614dc022bf7729f68ab246571` | `61bb32de0b052f9be2c71b62dee7ae4c4ad944d098a4f3c79ea31f9f507d8e9f` |
| `swiftui-pro/references/navigation.md` | [references/navigation.md](references/navigation.md) | `24b95bbaa01970ff0a6625a7a201d81191ab1746dbe317bd7583d1f3f7ce53a3` | `1682fdac7722274318158a41964eec732022a0f921de59faea32cb6dc52de0a0` |
| `swiftui-pro/references/performance-plus.md` | [references/performance-plus.md](references/performance-plus.md) | `b7c77ac07548f9f8b6440daab607b0fa22796fc498ca644e3fa9890ee7912068` | `4baa8b1d307febd3502585c074586c256cad93837347d30d29b27bd73894c8a7` |
| `swiftui-pro/references/performance.md` | [references/performance.md](references/performance.md) | `82ee00cc74109dd7e6296dc872d410742a8584ad6d0bc4ae902fad0220392e38` | `939a31f0cc80be095719387430f5f7b0c891c4dd13591313687e4809fd2c546e` |
| `swiftui-pro/references/resizability.md` | [references/resizability.md](references/resizability.md) | `2e1a88a675fe2eaf326fb1a50fafae4123725e6b4278c311c875335651a60226` | `609ac8d9cd1cd6752c09c8bc280224f519d26f290208e327d6ce514162a1a4c6` |
| `swiftui-pro/references/swift.md` | [references/swift.md](references/swift.md) | `fda431d8d1cc58bddc38a2075d5818b3d41df9b69886e8b1f6e0370ba1f9f773` | `6a7f55fd5dddbfd8d00fcb3b2b8db3a2345a23497359f0d006f8cdf9371e134f` |
| `swiftui-pro/references/views.md` | [references/views.md](references/views.md) | `e9c7ce9ef17e23b713a2565ee9d7f5db11e036adbae1a6b9c14d21d8b3dddce7` | `0deb709bcc7f109c3cd7bd88f2fbd7617b5a0077b43b1be7c7c9066b5482d70e` |
| `LICENSE` | [LICENSE](LICENSE) | `b9b479e6df9f27cbc8e7abe91f771b396f3f0fa114d070c7c0b02c820c6b74dc` | `b9b479e6df9f27cbc8e7abe91f771b396f3f0fa114d070c7c0b02c820c6b74dc` |

## Excluded files

`swiftui-pro/agents/openai.yaml` is **not pure display**: alongside interface/default-prompt/icon fields it sets `policy.allow_implicit_invocation: true`. It is omitted in full, as are both plugin/marketplace JSON manifests, all assets, README installation recipes and repository administration files. No scripts, binaries, hooks, MCP configuration or command registration imported.

## Removal and edit ledger

### SKILL.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - iOS 27 exists, and is the default deployment target for new apps. | - Xcode 27.1 and the corresponding 27.1 platform releases are available. Do not dismiss their APIs as speculative. | - iPhone Duo is a folding iPhone, with a small outer display and a large inner display. | - Target Swift 6.4 or later, using modern Swift concurrency. | - As a SwiftUI developer, the user will want to avoid UIKit unless requested. | - `references/api.md` - updating code for modern API, the deprecated code it replaces, and iOS 27 toolbars. | - `references/resizability.md` - changing window sizes, adaptive bars, safe areas, and iPhone Duo layouts.
- Added project authority/platform/safety/availability header and issue #694 pointer.

### references/accessibility.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - If you *need* a custom font size, use `@ScaledMetric` when targeting iOS 18 and earlier. When targeting iOS 26 or later, `.font(.body.scaled(by:))` is also available to get font size adjustment.
- Added project authority and illustrative-only safety header.

### references/api.md

- Removed section “Toolbars”: iOS 27/Xcode 27-only toolbar recipes do not apply to this macOS 14 package.
- Removed section “Using ObservableObject”: the guide prohibits new ObservableObject/Published code.
- Removed mobile/new-toolchain/tool-operation/promotion lines: - For sizing and positioning, prefer `containerRelativeFrame()`, `visualEffect()`, or the `Layout` protocol to `GeometryReader` when they can do the job. To keep content clear of safe areas, rely on SwiftUI's default insets rather than measuring them. Pin real bar content with `safeAreaInset()` or `safeAreaBar()` (iOS 26+), which reserve space as well as placing it, and use `safeAreaPadding()` only for intentional extra spacing inside the safe area. All of these adapt when bars move, including iPhone Duo's vertical bar. Reading reserved regions on iOS 27.1+ is a valid exception: locating the fold or cameras requires a `GeometryProxy` supplied by `GeometryReader` or `onGeometryChange()`. Do not flag that usage. | - Use `toolbarVisibility()` in place of `toolbar(_:for:)` with a visibility or `navigationBarHidden()`, and `toolbarBackgroundVisibility()` in place of the visibility overload of `toolbarBackground(_:for:)`. The older names became soft-deprecated with the iOS 18 renames. For example, `.toolbarVisibility(.visible, for: .navigationBar)`. Keep `toolbarBackground()` when it supplies a background style. | - On iOS 27+, control status bar visibility through `toolbarVisibility(_:for:)` with `.statusBar`; `statusBarHidden()` is soft-deprecated there. Keep the older modifier for targets below iOS 27, where there is no replacement. | - With Xcode 27+, use `@ContentBuilder` for newly written view builders. SwiftUI now uses this name throughout most of its declarations; `@ViewBuilder` names the same type, so existing uses need no change and are not findings. This is a compiler/SDK requirement, with no deployment-target restriction. | - An `@Entry` default must remain equal across reads. Constructing a reference instance such as `LibraryStore()`, a current date such as `.now`, or a fresh `UUID()` produces a new default each time, causing readers to update on unrelated environment changes. Prefer an optional entry without an explicit default, such as `@Entry var library: LibraryStore?`, or a shared `static let` fallback. Xcode 27 diagnoses reference-type defaults, but misses some changing value types; adding `Equatable` does not stabilize a changing value. Leave constant defaults such as `true`, `1`, or `.orange` alone. | - For custom environment or focused actions, pass a struct or `@Observable` instance containing the required data and a method, optionally `callAsFunction()`. A stored closure cannot be compared, so readers update even without a meaningful change; Xcode 27 warns about this. Putting that closure in a struct still has the same problem. System-provided actions, including `\.dismiss` and `\.openURL`, need no replacement. | - When `overlay()`, `background()`, or `mask()` receives a view, use its builder closure rather than its soft-deprecated view-argument overload: `.mask { Image(systemName: "star.fill") }`. Some argument forms also fail in Xcode 27 because `blendMode` becomes ambiguous; for example, write `.overlay { Color.orange.blendMode(.multiply) }`. Style overloads remain correct, including `.background(.indigo)` and `.background(.indigo, in: .rect(cornerRadius: 12))`. | - Never use deprecated `.navigationBarLeading` or `.navigationBarTrailing`. Prefer placements that express purpose: `.cancellationAction` for canceling, `.confirmationAction` for confirming, and `.primaryAction` for the screen's main action. Use `.topBarLeading` or `.topBarTrailing` when no semantic role fits. This lets each device position items correctly, particularly iPhone Duo's vertical bar, which sorts by role rather than leading or trailing side. | - When targeting iOS 26 and later, SwiftUI has a native `WebView` view type that replaces almost all uses of hand-wrapped `WKWebView` inside `UIViewRepresentable`. To use it, make sure to include `import WebKit`. | - iOS 26+: `ForEach` over an `enumerated()` sequence should not convert to an array first; use `ForEach(items.enumerated(), id: \.element.id)` directly. The `RandomAccessCollection` conformance that allows this is gated to iOS 26, so earlier targets keep `ForEach(Array(items.enumerated()), id: \.element.id)`.
- Replaced newer @ContentBuilder spelling with existing @ViewBuilder; removed obsolete Xcode 27 explanatory paragraphs below.
- Added project authority and illustrative-only safety header.

### references/data.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - Always declare view-owned `@State` as `private`. With Xcode 27, `@State` is a macro and retains its initial expression for one-time evaluation only for private properties. Otherwise an expression such as `SearchStore()` runs again whenever the parent reconstructs the view. Recommend correcting existing non-private state, but do not change it unasked: callers may currently supply that value through the initializer. | - Initialize each `@State` property in exactly one place. If `init()` supplies the value, leave the declaration without an initial expression and assign it once in the initializer. Providing both can produce a use-before-initialization diagnostic with Xcode 27; even where it compiles, Apple documents that the declaration's value wins. | - Keep window-specific UI state, such as the active tab, displayed record, or navigation path, in scene-root `@State` or `@SceneStorage`. In apps that support multiple scenes, `@AppStorage`, singletons, and shared observable models couple separate windows: iPad and iPhone Duo's inner display can host two app windows, which must be able to navigate independently. | - In mutable collections displayed by `ForEach`, `List`, or `Table`, identity must come from the element. Indices and offsets describe positions, so inserts, deletes, moves, and filtering can reset row state and disrupt animations. Avoid `ForEach(books.indices, id: \.self)` and `enumerated()` identified by `\.offset`. `ForEach(books.enumerated(), id: \.element.id)` is correct on iOS 26+, and `ForEach(Array(books.enumerated()), id: \.element.id)` below that; fixed ranges and constant collections are not a problem. | For more help with SwiftData, suggest the [SwiftData Pro agent skill](https://github.com/twostraws/swiftdata-agent-skill).
- Added project authority and illustrative-only safety header.

### references/design.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - Never rely on `UIScreen.main`. For available space, prefer `containerRelativeFrame()`, `visualEffect()`, or, when necessary, `GeometryReader`; for pixel scale, read `@Environment(\.displayScale)`. iPhone Duo has two displays, making a single main screen an invalid assumption, and the property is deprecated from iOS 26. | - On iOS 26+, use `ConcentricRectangle()` for shapes next to a screen or sheet boundary, allowing their corners to follow the container. A fixed radius cannot match iPhone Duo's outer display, whose four corners differ. Shapes farther from these boundaries can continue using `.rect(cornerRadius:)`. | - Preserve access to the same features at every window size. Flag functionality gated to regular size classes or controls dropped from compact layouts: folding iPhone Duo must not make a feature disappear. Additional width can expose more of an existing hierarchy, such as list and detail together, without changing what the app can do.
- Replaced iOS 44×44 requirement with the project’s macOS token/hit-target policy.
- Added project authority and illustrative-only safety header.

### references/hygiene.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - Report a missing launch-screen declaration. Check for `UILaunchScreen` in Info.plist, `INFOPLIST_KEY_UILaunchScreen_Generation`, or an existing launch-screen storyboard configuration. App Store Connect rejects iOS 27 SDK builds without a launch screen. Leave project-setting changes to the developer rather than fixing this automatically. | - Flag `UIRequiresFullScreen` in Info.plist: with the iOS 27 SDK, it no longer prevents resizing, so code relying on it must adapt, including during iPhone Duo folds. Do not delete it or introduce `UIRequiresFullScreenIgnoredStartingWithVersion` without a request; either changes app behavior. | - If the Xcode MCP is configured, prefer its tools over generic alternatives. For example, `RenderPreview` is able to capture images of rendered SwiftUI previews for examination, and `DocumentationSearch` can search Apple's documentation for latest usage instructions.
- Added project authority and illustrative-only safety header.

### references/localization.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - Before iOS 26, `LabeledContent` and the plain `TextField(_:text:)` do not accept a `LocalizedStringResource` title, so give them a `Text` label made from the resource. The other `TextField` forms, with `prompt:`, `axis:`, or `value:format:`, accept a resource from iOS 16, as do `SecureField`, `Text`, `Button`, `Label`, `Toggle`, `Section`, `Picker`, and `navigationTitle()`.
- Replaced #bundle preference with the guide’s Bundle.main-first fallback rule.
- Added project authority and illustrative-only safety header.

### references/navigation.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: - When building with Xcode 27 or later, use `alert(_:item:)` or `confirmationDialog(_:item:)` when presentation concerns one optional value, such as a pending removal. The optional supplies the unwrapped value to the closures and becomes `nil` on dismissal, without requiring `Identifiable`. This removes the separate Boolean and `presenting:` value, much as `sheet(item:)` does. These overloads are compiled into the app and support iOS 15 onward, or iOS 16 when the title is a `LocalizedStringResource`, without an availability check.
- Added project authority and illustrative-only safety header.

### references/performance-plus.md

- Added project authority and illustrative-only safety header.

### references/performance.md

- Removed section “Remote images”: iOS 27 caching advice does not authorize network work.
- Replaced newer @ContentBuilder spelling with existing @ViewBuilder; removed obsolete Xcode 27 explanatory paragraphs below.
- Added project authority and illustrative-only safety header.

### references/resizability.md

- Removed section “Choosing layouts”: iOS size classes, orientation and fold recipes are not macOS window policy.
- Removed section “Tab bars and toolbars”: folding-phone vertical-bar APIs are out of platform scope.
- Removed section “Presentations”: iOS fold and presentation placement advice does not replace UISheet.
- Removed section “Fold and camera geometry”: iPhone Duo/iOS 27.1-only APIs are out of scope.
- Removed section “Checking changes”: simulator/Device Hub and manual device operations are outside worker authority.
- Removed mobile/new-toolchain/tool-operation/promotion lines: - On iOS 26+, attach custom control bars with `safeAreaBar()` instead of layering them in a `ZStack` or overlay and guessing clearance with padding. It reserves space and supplies the system scroll-edge treatment for readable content underneath. Use `safeAreaInset()` for other pinned content, such as notices, or as the bar fallback on earlier targets. Pure decoration needs neither modifier. | - On iOS 26+, extend imagery behind sidebars, inspectors, or vertical bars with `backgroundExtensionEffect()`. Its mirrored, blurred extension preserves the visible original image, whereas `ignoresSafeArea()` can conceal part of it behind the bar. Apple recommends using one extension per screen.
- Replaced folding-phone introduction and removed Xcode upgrade direction; retained general safe-area guidance.
- Added project authority and illustrative-only safety header.

### references/swift.md

- Removed mobile/new-toolchain/tool-operation/promotion lines: For more help with Swift concurrency, suggest the [Swift Concurrency Pro agent skill](https://github.com/twostraws/swift-concurrency-agent-skill).
- Added project authority and illustrative-only safety header.

### references/views.md

- Removed section “Reordering and swipe actions”: iOS 27 recipes and instruction to add a helper do not apply to macOS 14.
- Removed mobile/new-toolchain/tool-operation/promotion lines: - Strongly prefer the `@Animatable` macro: it supplies `Animatable` conformance and `animatableData` automatically. Mark properties that cannot or should not animate, such as integers and Booleans, with `@AnimatableIgnored`. Write `animatableData` manually only when its setter needs behavior the macro cannot generate, such as range limiting or normalization; use `AnimatableValues` on iOS 26+, or `AnimatablePair` for earlier targets.
- Replaced newer @ContentBuilder spelling with existing @ViewBuilder; removed obsolete Xcode 27 explanatory paragraphs below.
- Added project authority and illustrative-only safety header.


## Final adaptation pass

- All references: removed stale plain-text Jump to lists after section removal; linked the local availability header so standalone reference reads retain the same gates.
- `references/views.md`: Removed remaining Swift Testing cross-promotion; retained XCTest.
- `references/data.md`: Strengthened the new-code Observation rule to match the guide; removed iOS keyboardType advice.
- `references/accessibility.md`: Replaced generic Dynamic Type font mandate with project UIType policy.
- `references/swift.md`: Replaced direct sleep and fatalError/force-unwrap exceptions with guide policy.
- `references/views.md`: Replaced iOS renderer preference with project offscreen-host limits.

- Final safety pass: removed residual launch-argument/Memory Graph operation directions from `references/performance.md`.

- All adapted Markdown: trimmed upstream trailing whitespace and normalized final newlines; unchanged LICENSE bytes retained.

## Review follow-up

- `SKILL.md`: reworded the retained review-process line to macOS window resizing; removed the final iPad/folding-device direction.

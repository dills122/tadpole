import AppKit
import SwiftUI
import TadpoleUI

/// Spacing belongs to the content page, independently of the window toolbar's glass groups.
enum CleanupActionBarMetrics {
    static let gap = UISpacing.scale[2]
    static let inset = UISpacing.windowInset
}

/// An opaque page surface and a muted indigo tint with sufficient white-label contrast in both appearances.
/// Native buttons choose their own label colour when the window is inactive; forcing white would fail there.
enum CleanupActionBarColors {
    static let background = Color(nsColor: .windowBackgroundColor)
    // A fixed sRGB tint: system indigo becomes too light for white text in dark appearance.
    static let reviewTint = Color(.sRGB, red: 0.31, green: 0.29, blue: 0.68)
    static func reviewText(enabled: Bool, active: Bool) -> Color { enabled && active ? .white : .primary }
}

/// Selection actions stay visible at the bottom of the page, so the empty state is quiet and there is no motion.
/// Review opens the existing preview; it never removes anything or gains a Return/Escape shortcut.
public struct CleanupActionBar: View {
    let model: CleanupModel
    let review: @MainActor () async -> Void
    let clear: @MainActor () -> Void
    let isAvailable: Bool
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.appearsActive) private var appearsActive

    public init(model: CleanupModel, isAvailable: Bool = true, review: (@MainActor () async -> Void)? = nil) {
        self.model = model
        self.isAvailable = isAvailable
        self.clear = { model.clearSelection() }
        self.review = review ?? { await model.review() }
    }

    public var body: some View {
        let p = model.presentation
        let canClear = isEnabled && isAvailable && p.canReview && model.phase == .list
        // Off while the list, or a ticked row, may be old (#1003). Clearing ticks stays possible.
        let enabled = canClear && model.canReview
        VStack(spacing: 0) {
            Divider()
            HStack(spacing: CleanupActionBarMetrics.gap) {
                Text(p.selectionText).uiExplanation()
                    .accessibilityLabel(p.selectionText)
                    .accessibilityIdentifier("cleanup.selectionSummary")
                    .actionBarFrame("summary")
                Spacer(minLength: CleanupActionBarMetrics.gap)
                Button("Clear", action: clear)
                    .buttonStyle(.borderless)
                    .foregroundStyle(UITextColor.content)
                    .disabled(!canClear)
                    .accessibilityIdentifier("cleanup.clearSelection")
                    .actionBarFrame("clear")
                Button { Task { await review() } } label: {
                    Text("Review removal…").foregroundStyle(CleanupActionBarColors.reviewText(enabled: enabled, active: appearsActive))
                }
                .buttonStyle(.borderedProminent)
                .tint(CleanupActionBarColors.reviewTint)
                .disabled(!enabled)
                .accessibilityIdentifier("cleanup.reviewRemoval")
                .actionBarFrame("review")
                .help(
                    canClear && !enabled
                        ? "The list has to be read again before a removal can be reviewed."
                        : "Check what would be removed. Nothing is deleted until you confirm.")
            }
            .font(UIType.font(.body))
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, CleanupActionBarMetrics.inset)
            .padding(.vertical, UISpacing.scale[2])
        }
        .background(CleanupActionBarColors.background)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Cleanup selection actions")
        .accessibilityIdentifier("cleanup.selectionActions")
        .actionBarFrame("bar")
    }
}

/// Bounds for offscreen layout checks. Anchors add no geometry reader or layout pass to the bar.
struct CleanupActionBarFramesKey: PreferenceKey {
    static let defaultValue: [String: Anchor<CGRect>] = [:]
    static func reduce(value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]) {
        value.merge(nextValue()) { $1 }
    }
}

private extension View {
    func actionBarFrame(_ key: String) -> some View {
        transformAnchorPreference(key: CleanupActionBarFramesKey.self, value: .bounds) { $0[key] = $1 }
    }
}

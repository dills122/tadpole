import SwiftUI
import TreepoolClient

/// The launcher coverage screen: which programs Tadpole has seen create worktrees through
/// its Git shim, what it handed to plain Git and why, and what "covered" means. No logic of
/// its own: every sentence comes from `CoverageExplanation`, itself a pure function of
/// `diagnostics.status`.
public struct LauncherCoverageView: View {
    let explanation: CoverageExplanation?

    /// Nil explanation means the daemon has not answered; nothing is claimed.
    public init(explanation: CoverageExplanation?) { self.explanation = explanation }

    static let emptyText =
        "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered."

    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Launcher coverage").font(.headline)
            if let explanation {
                if explanation.launchers.isEmpty {
                    Text(Self.emptyText).font(.callout).foregroundStyle(.secondary)
                }
                CoverageBlock(explanation: explanation, error: nil)
            } else {
                Text("Coverage is not available while the Tadpole service is not answering.")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}

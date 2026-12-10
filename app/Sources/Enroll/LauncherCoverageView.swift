import SwiftUI
import TadpoleClient
import TadpoleUI

/// The launcher coverage screen: which programs Tadpole has seen create worktrees through
/// its Git shim, what it handed to plain Git and why, and what "covered" means. No logic of
/// its own: every sentence comes from `CoverageExplanation`, itself a pure function of
/// `diagnostics.status`.
public struct LauncherCoverageView: View {
    let explanation: CoverageExplanation?
    let showsHeading: Bool

    /// Nil explanation means the daemon has not answered; nothing is claimed.
    public init(explanation: CoverageExplanation?, showsHeading: Bool = true) {
        self.explanation = explanation
        self.showsHeading = showsHeading
    }

    static let emptyText =
        "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered."

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if showsHeading {
                UISectionHeading(CoverageExplanation.screenTitle)
                Text(CoverageExplanation.screenQuestion).uiExplanation()
            } else {
                // In the window the screen's title is above the Set up section, so the question heads this part of the
                // screen; as a grey line under Set up it read as a stray note (UI pass 2).
                UISectionHeading(CoverageExplanation.screenQuestion)
            }
            if let explanation {
                Text(explanation.purpose).font(UIType.font(.body)).uiWrapping()
                UISection("Your worktrees") {
                    ForEach(explanation.worktreeLines, id: \.self) {
                        Text($0).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                UISection("Programs") {
                    if explanation.launchers.isEmpty {
                        Text(Self.emptyText).uiExplanation()
                    }
                    ForEach(explanation.launchers) { LauncherRow(line: $0) }
                }
                if let summary = explanation.delegationSummary {
                    UISection("Handed to plain Git") { Text(summary).uiExplanation() }
                }
                Label {
                    Text(explanation.footnote).uiExplanation()
                } icon: {
                    Image(systemName: "info.circle").foregroundStyle(UITextColor.hint)
                }
            } else {
                Text("Coverage is not available while the Tadpole service is not answering.").uiExplanation()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One program: its name, how Tadpole sees it, and what that means.
struct LauncherRow: View {
    let line: CoverageExplanation.LauncherLine

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Image(systemName: line.isCovered ? "checkmark.circle" : "questionmark.circle")
                    .foregroundStyle(line.isCovered ? .green : .orange)
                    .frame(width: UIShape.iconColumn).accessibilityHidden(true)
                Text(line.launcher).font(UIType.font(.body).weight(.medium))
                Text(line.label).font(UIType.font(.body)).foregroundStyle(UITextColor.content)
            }
            Text(line.detail).uiExplanation().padding(.leading, UIShape.iconColumn + UISpacing.betweenRows)
        }
        .accessibilityElement(children: .combine)
    }
}

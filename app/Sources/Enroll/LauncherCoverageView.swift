import SwiftUI
import TadpoleClient
import TadpoleUI

/// The top of the Launchers page (owner decision 2026-12-15): one summary line, with the rest of "your worktrees" and
/// what was handed to plain Git folded under it. The programs themselves are rows of the Launchers list, not repeated here.
public struct LauncherCoverageSummaryView: View {
    let explanation: CoverageExplanation?
    let isExpanded: Binding<Bool>

    /// The id of its disclosure in the page's set of open disclosures.
    public static let disclosureId = "launchers.coverage"

    public init(explanation: CoverageExplanation?, isExpanded: Binding<Bool>) {
        self.explanation = explanation
        self.isExpanded = isExpanded
    }

    public var body: some View {
        Group {
            if let explanation {
                if explanation.summaryDetails.isEmpty {
                    Text(explanation.summaryLine).font(UIType.font(.body).weight(.medium)).uiWrapping()
                } else {
                    DisclosureGroup(isExpanded: isExpanded) {
                        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                            ForEach(explanation.summaryDetails, id: \.self) {
                                Text($0).uiExplanation().textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .padding(.top, UISpacing.scale[0])
                    } label: {
                        UIFlowLayout {
                            Text(explanation.summaryLine).font(UIType.font(.body).weight(.medium))
                            Text(explanation.summaryDisclosureTitle).font(UIType.font(.subheadline))
                                .foregroundStyle(UITextColor.hint)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            } else {
                Text(CoverageExplanation.notAnsweringText).uiExplanation()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The bottom of the Launchers page: what "covered" means, always shown and word for word (owner-approved, 4.6.8), and
/// the empty-state sentence when the service has seen no program.
public struct LauncherCoverageFootnote: View {
    let explanation: CoverageExplanation?

    static let emptyText =
        "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered."

    public init(explanation: CoverageExplanation?) { self.explanation = explanation }

    public var body: some View {
        if let explanation {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                if explanation.launchers.isEmpty {
                    Text(Self.emptyText).uiExplanation()
                }
                Label {
                    Text(explanation.footnote).uiExplanation()
                } icon: {
                    Image(systemName: "info.circle").foregroundStyle(UITextColor.hint)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

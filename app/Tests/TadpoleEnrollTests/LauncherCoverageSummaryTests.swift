import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleEnroll

/// The Launchers page's summary (owner decision 2026-12-15): one line on screen, the rest folded word for word, and the
/// footnote always shown. The golden `diagnostics.status`: 2 of 5 worktrees managed, 6 requests handed to plain Git.
@MainActor
final class LauncherCoverageSummaryTests: XCTestCase {
    func status(_ edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusResult {
        try golden("diagnostics.status", edit: edit)
    }

    func testTheSummaryIsTheFirstSentenceAndTheRestIsFoldedWordForWord() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertEqual(e.summaryLine, "2 of 5 were made through Tadpole.")
        XCTAssertEqual(e.summaryDisclosureTitle, "Why not all?")
        XCTAssertEqual(e.summaryDetails, Array(e.worktreeLines.dropFirst()) + [try XCTUnwrap(e.delegationSummary)])
        // Nothing of the old screen's "Your worktrees" and "Handed to plain Git" is lost.
        XCTAssertEqual(Set([e.summaryLine] + e.summaryDetails), Set(e.worktreeLines + [try XCTUnwrap(e.delegationSummary)]))
    }

    func testAllMadeThroughTadpoleWithNoPlainGitRequestsHasNothingToFold() throws {
        let e = CoverageExplanation.make(status: try status { r in
            r["counts"] = ["repos": 1, "worktrees": 3, "managed": 3, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
            r["delegations"] = []
        })
        XCTAssertEqual(e.summaryLine, "All 3 were made through Tadpole.")
        XCTAssertTrue(e.summaryDetails.isEmpty)
    }

    func testPlainGitRequestsAloneAreFoldedUnderTheirOwnTitle() throws {
        let e = CoverageExplanation.make(status: try status { r in
            r["counts"] = ["repos": 1, "worktrees": 3, "managed": 3, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        })
        XCTAssertEqual(e.summaryDisclosureTitle, "Handed to plain Git")
        XCTAssertEqual(e.summaryDetails, [try XCTUnwrap(e.delegationSummary)])
    }

    private func height<V: View>(_ view: V) -> CGFloat {
        let host = NSHostingView(rootView: view.frame(width: 600))
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        return host.fittingSize.height
    }

    func testTheSummaryStartsFoldedAndOpensItsSentences() throws {
        let e = CoverageExplanation.make(status: try status())
        let folded = height(LauncherCoverageSummaryView(explanation: e, isExpanded: .constant(false)))
        let open = height(LauncherCoverageSummaryView(explanation: e, isExpanded: .constant(true)))
        XCTAssertGreaterThan(open, folded + 20)
        XCTAssertGreaterThan(height(LauncherCoverageSummaryView(explanation: nil, isExpanded: .constant(false))), 0,
                             "no answer from the service is said, not left blank")
    }

    func testTheFootnoteIsAlwaysShownAndTheEmptyStateIsSaid() throws {
        let e = CoverageExplanation.make(status: try status())
        XCTAssertGreaterThan(height(LauncherCoverageFootnote(explanation: e)), 10)
        let none = CoverageExplanation.make(status: try status { $0["launchers"] = [] })
        XCTAssertGreaterThan(height(LauncherCoverageFootnote(explanation: none)), height(LauncherCoverageFootnote(explanation: e)),
                             "the empty-state sentence is added above the footnote")
    }
}

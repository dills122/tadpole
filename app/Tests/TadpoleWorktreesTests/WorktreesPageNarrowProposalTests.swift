import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleWorktrees

/// FIX-REPO-OPEN-BLANK, the cause on its own. The window's split view sizes its detail pane from the pane's answer at a
/// near-zero width. The Worktrees page answered 1397 pt tall there for a repository with one worktree (the footer note
/// wraps word by word), 648 pt for none, and the window was laid out that tall, centred. Its answer at a thin proposal
/// must be what it is at the narrowest width the pane really gets (580 pt: the 860 pt window less its 280 pt sidebar).
@MainActor
final class WorktreesPageNarrowProposalTests: XCTestCase {
    private func rows(_ n: Int) throws -> [WorktreeTableRow] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let all = try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))).result.worktrees
        return all.prefix(n).map { WorktreeTableRow.make($0) }
    }

    private func page(_ rows: [WorktreeTableRow], hasLoaded: Bool = true, loadError: String? = nil) -> some View {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.setRows(rows)
        return ScreenPage(scrolls: false, spacing: UISpacing.scale[2]) {
            Text("Repository")
            WorktreesTable(table: state, hasLoaded: hasLoaded, loadError: loadError)
        }
    }

    private func height(_ view: some View, proposing size: CGSize) -> CGFloat {
        let probe = HostProbe(view, width: 842)
        defer { probe.close() }
        probe.settle()
        return probe.controller.sizeThatFits(in: size).height
    }

    private func assertNoGrowthAtThinProposals(_ make: () throws -> some View, _ label: String,
                                               file: StaticString = #filePath, line: UInt = #line) rethrows {
        let narrowest = height(try make(), proposing: CGSize(width: 580, height: 0))
        for size in [CGSize.zero, CGSize(width: 1, height: 1), CGSize(width: 100, height: 0), CGSize(width: 300, height: 0)] {
            XCTAssertLessThanOrEqual(height(try make(), proposing: size), narrowest + 0.5,
                                     "\(label): asked at \(size) it answers taller than at the narrowest real pane (\(narrowest))",
                                     file: file, line: line)
        }
    }

    func testAPageWithOneWorktreeDoesNotGrowAtAThinProposal() throws {
        try assertNoGrowthAtThinProposals({ page(try rows(1)) }, "one worktree")
    }

    func testAPageWithNoWorktreesDoesNotGrowAtAThinProposal() throws {
        try assertNoGrowthAtThinProposals({ page([]) }, "no worktrees")
    }

    func testAFailedFirstLoadDoesNotGrowAtAThinProposal() throws {
        try assertNoGrowthAtThinProposals({ page([], hasLoaded: false, loadError: "The service did not answer in time.") }, "failed load")
    }
}

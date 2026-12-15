import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleWorktrees

/// Swift audit C4 (A13, A8): the narrowest supported pane (an 860 pt window with the sidebar dragged to its 280 pt maximum
/// leaves 580 pt, 540 pt inside the 20 pt insets) shows its columns without a sideways scroll in both scroller styles
/// (#688), and the clear-search glyph is a 20 pt target.
extension WorktreesTableLayoutTests {
    func visibleTitles(_ tableView: NSTableView) -> [String] { tableView.tableColumns.filter { !$0.isHidden }.map(\.title) }

    func testTheColumnsFitTheWidestSidebarAtTheSmallestWindowInBothScrollerStyles() async throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        for (name, style) in [("overlay", NSScroller.Style.overlay), ("legacy", .legacy)] {
            try await ScrollerStyle.with(style) {
                for pane: CGFloat in [540, 530, 600] {
                    let h = self.host(self.state(rows), width: pane + 40)
                    let tableView = try XCTUnwrap(self.all(NSTableView.self, in: h).first)
                    let scroll = try XCTUnwrap(tableView.enclosingScrollView)
                    XCTAssertLessThanOrEqual(
                        tableView.frame.width, scroll.contentView.bounds.width + 1,
                        "\(name) \(pane) pt pane: columns \(tableView.frame.width) pt wider than \(scroll.contentView.bounds.width): "
                        + self.visibleTitles(tableView).joined(separator: ", "))
                    for title in ["Worktree", "State", "Coverage"] {
                        XCTAssertTrue(self.visibleTitles(tableView).contains(title), "\(name) \(pane) pt pane keeps \(title)")
                    }
                }
            }
        }
    }

    func testTheClearSearchGlyphIsAtLeastTheMinimumHitTarget() throws {
        let s = state(try golden().map { WorktreeTableRow.make($0) })
        s.search = "fix"
        let f = FrameReader.frames(UIFrameReportKey.self, of: WorktreesTable(table: s).padding(20), width: 880, height: 520)
        let clear = try XCTUnwrap(f["worktrees.clearSearch"], "\(f.keys.sorted())")
        XCTAssertGreaterThanOrEqual(clear.width, UIShape.minimumHitTarget)
        XCTAssertGreaterThanOrEqual(clear.height, UIShape.minimumHitTarget)
    }

    /// Ladder rungs L1 and L3 (#694) on the narrow table page: every proposal gets an answer that fits the pane, and it draws.
    func testTheNarrowPageAnswersEveryProposalAndDraws() async throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        for (name, style) in [("overlay", NSScroller.Style.overlay), ("legacy", .legacy)] {
            try await ScrollerStyle.with(style) {
                for dark in [false, true] {
                    let width: CGFloat = 540
                    let probe = HostProbe(WorktreesTable(table: self.state(rows)), width: width, appearance: dark ? .darkAqua : .aqua)
                    defer { probe.close() }
                    let sizes = probe.measure(width: width, finite: 400)
                    print("HOST-PROBE worktrees \(name) \(dark ? "dark" : "light") \(sizes)")
                    for (label, size) in [("zero", sizes.zero), ("finite", sizes.finite), ("large", sizes.large), ("ideal", sizes.ideal)] {
                        XCTAssertGreaterThan(size.height, 0, "\(name) \(label): collapsed")
                        XCTAssertLessThanOrEqual(size.width, width + 0.5, "\(name) \(label): wider than the proposal")
                    }
                    probe.resize(CGSize(width: width, height: 400))
                    HostProbe.assertDrawsContent(probe, "worktrees-narrow-\(name)-\(dark ? "dark" : "light")")
                }
            }
        }
    }
}

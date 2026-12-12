import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleRepos

/// The scroll-cost harness for the Overview's repository cards (issues #697 and #699), in the window's page shape,
/// hosted the AppKit way in a window that is never shown.
@MainActor
final class OverviewScrollCostTests: XCTestCase {
    func list(_ n: Int) throws -> ReposListResult {
        try golden("repos.list") { r in
            let base = r["repos"] as! [[String: Any]]
            r["repos"] = (0..<n).map { i -> [String: Any] in
                var repo = base[i % base.count]
                repo["id"] = "repo_\(i)"
                repo["display_name"] = "project-\(i)"
                repo["primary_path"] = "/Users/dev/code/project-\(i)"
                return repo
            }
        }
    }

    func probe(_ n: Int, _ listProbe: UIListProbe? = nil) throws -> ScrollCostProbe {
        let p = ReposPresentation.make(list: try list(n), attention: [])
        return ScrollCostProbe(
            ProbePage { ReposListView(presentation: p, onSelect: { _ in }, onRowAction: { _, _ in }) }
                .environment(\.uiListProbe, listProbe))
    }

    func report(_ n: Int, _ listProbe: UIListProbe? = nil) throws -> ScrollCostProbe.Report {
        let p = try probe(n, listProbe)
        defer { p.close() }
        XCTAssertTrue(p.isOffscreen)
        let r = p.run("overview", rows: n)
        if ScrollBudget.printsReports { print(r) }
        return r
    }

    /// The "…" `Menu` and the card `Button` added AppKit views for every card that scrolled in (+150 at 200 cards
    /// before #699). The lean card adds none.
    func testScrollingBuildsNoAppKitViewsPerCard() throws {
        let base = try probe(1)
        let baseline = base.builtViews
        base.close()
        for n in ScrollBudget.rowCounts {
            let r = try report(n)
            XCTAssertGreaterThan(r.scrolledPoints, 4_000, "\(n) cards: the list scrolled (\(r.scrolledPoints) pt)")
            XCTAssertLessThanOrEqual(r.viewsScrolled, baseline + 10, "\(n) cards: \(r.viewsScrolled) views, \(baseline) for one card")
        }
    }

    /// Release build, `TADPOLE_SCROLL_BUDGETS=1` only (nightly).
    func testScrollingFitsTheFrameBudget() throws {
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        for n in ScrollBudget.rowCounts {
            let r = try report(n)
            print(r)
            XCTAssertLessThanOrEqual(r.cpuMedian, ScrollBudget.medianCPU, "\(n) cards: \(r)")
            XCTAssertLessThanOrEqual(r.cpuP95, ScrollBudget.p95CPU, "\(n) cards: \(r)")
            XCTAssertLessThanOrEqual(r.dragToEndCPU, ScrollBudget.dragToEndCPU, "\(n) cards: \(r)")
        }
    }
}

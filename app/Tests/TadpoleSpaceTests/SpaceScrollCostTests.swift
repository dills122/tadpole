import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleSpace

/// The scroll-cost harness for the Space list (issues #697 and #700), in the window's page shape, hosted the AppKit way
/// in a window that is never shown.
@MainActor
final class SpaceScrollCostTests: XCTestCase {
    func presentation(_ n: Int) throws -> SpacePresentation {
        let list = try worktrees(spaces: (0..<n).map { i in
            ["private_bytes": 1_000_000 * (i % 97 + 1), "shared_bytes": 2_000, "estimated_reclaimable_bytes": 900_000]
        })
        return SpacePresentation.make(worktrees: list, scans: [:])
    }

    func probe(_ n: Int, _ listProbe: UIListProbe? = nil) throws -> ScrollCostProbe {
        let p = try presentation(n)
        return ScrollCostProbe(ProbePage { SpaceContentView(presentation: p) }.environment(\.uiListProbe, listProbe))
    }

    func report(_ n: Int, _ listProbe: UIListProbe? = nil) throws -> ScrollCostProbe.Report {
        let p = try probe(n, listProbe)
        defer { p.close() }
        XCTAssertTrue(p.isOffscreen)
        let r = p.run("space", rows: n)
        if ScrollBudget.printsReports { print(r) }
        return r
    }

    /// The disclosure `Button` and the bordered "Scan" `Button` added AppKit views for every row that scrolled in.
    func testScrollingBuildsNoAppKitViewsPerRow() throws {
        let base = try probe(1)
        let baseline = base.builtViews
        base.close()
        for n in ScrollBudget.rowCounts {
            let r = try report(n)
            XCTAssertGreaterThan(r.scrolledPoints, 4_000, "\(n) rows: the list scrolled (\(r.scrolledPoints) pt)")
            XCTAssertLessThanOrEqual(r.viewsScrolled, baseline + 10, "\(n) rows: \(r.viewsScrolled) views, \(baseline) for one row")
        }
    }

    /// Each row that scrolls in runs its body about once.
    func testEachRowThatScrollsInRunsItsBodyAboutOnce() throws {
        for n in ScrollBudget.rowCounts {
            let counter = UIListProbe()
            let p = try probe(n, counter)
            let before = counter.rowBodies
            let r = p.run("space", rows: n)
            let bodies = counter.rowBodies - before
            p.close()
            let rowsPassed = r.scrolledPoints / (r.documentHeight / CGFloat(n))
            XCTAssertGreaterThan(bodies, 0, "\(n) rows: the rows are the standard list's")
            XCTAssertLessThanOrEqual(Double(bodies) / Double(rowsPassed), 1.5, "\(n) rows: \(bodies) bodies for \(rowsPassed) rows")
        }
    }

    /// Release build, `TADPOLE_SCROLL_BUDGETS=1` only (nightly).
    func testScrollingFitsTheFrameBudget() throws {
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        for n in ScrollBudget.rowCounts {
            let r = try report(n)
            print(r)
            XCTAssertLessThanOrEqual(r.cpuMedian, ScrollBudget.medianCPU, "\(n) rows: \(r)")
            XCTAssertLessThanOrEqual(r.cpuP95, ScrollBudget.p95CPU, "\(n) rows: \(r)")
            XCTAssertLessThanOrEqual(r.dragToEndCPU, ScrollBudget.dragToEndCPU, "\(n) rows: \(r)")
        }
    }
}

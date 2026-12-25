import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// The Worktrees table in the long-list harness (issue #697): it keeps its SwiftUI `Table` (AppKit reuses its cells)
/// and must stay smooth. Hosted the AppKit way in a window that is never shown.
@MainActor
final class WorktreesScrollCostTests: XCTestCase {
    func rows(_ n: Int) throws -> [WorktreeTableRow] {
        let list: WorktreesListResult = try golden("worktrees.list") { r in
            let template = (r["worktrees"] as! [[String: Any]])[0]
            r["worktrees"] = (0..<n).map { i -> [String: Any] in
                var w = template
                w["id"] = "wt_\(i)"
                w["branch"] = "feature/b-\(i)"
                w["path"] = "/Users/dev/code/acme-worktrees/wt-\(i)"
                w["kind"] = "linked"
                w["protections"] = [String]()
                return w
            }
        }
        return list.worktrees.map { WorktreeTableRow.make($0, home: "/Users/dev") }
    }

    /// The window's Worktrees screen: the table fills the pane under the title and scrolls itself.
    func probe(_ n: Int, storage: Bool = false) throws -> ScrollCostProbe {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.offersStorage = storage
        state.showsStorage = storage
        state.setRows(try rows(n))
        return ScrollCostProbe(
            VStack(alignment: .leading, spacing: 8) {
                Text("Title").font(.title2)
                WorktreesTable(table: state, now: Date(timeIntervalSince1970: 1_800_000_000))
            }
            .padding(20)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading))
    }

    func report(_ n: Int, storage: Bool = false) throws -> ScrollCostProbe.Report {
        let p = try probe(n, storage: storage)
        defer { p.close() }
        XCTAssertTrue(p.isOffscreen)
        let r = p.run(storage ? "worktrees-storage" : "worktrees", rows: n)
        if ScrollBudget.printsReports { print(r) }
        return r
    }

    /// The table reuses its cells: scrolling 4,800 pt does not grow the AppKit views with the rows scrolled past,
    /// with or without the storage columns (#1002).
    func testScrollingReusesTheTablesCells() throws {
        for storage in [false, true] {
            for n in ScrollBudget.rowCounts {
                let r = try report(n, storage: storage)
                XCTAssertGreaterThan(r.scrolledPoints, 4_000, "\(n) rows: the table scrolled (\(r.scrolledPoints) pt)")
                XCTAssertLessThanOrEqual(r.viewsScrolled, r.viewsBuilt + 40, "\(n) rows, storage \(storage): \(r)")
            }
        }
    }

    /// Manual pre-release check (`scripts/check.sh scroll`).
    func testScrollingFitsTheFrameBudget() throws {
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        for storage in [false, true] {
            for n in ScrollBudget.rowCounts {
                let r = try report(n, storage: storage)
                print(r)
                XCTAssertLessThanOrEqual(r.cpuMedian, ScrollBudget.medianCPU, "\(n) rows: \(r)")
                XCTAssertLessThanOrEqual(r.cpuP95, ScrollBudget.p95CPU, "\(n) rows: \(r)")
                XCTAssertLessThanOrEqual(r.dragToEndCPU, ScrollBudget.dragToEndCPU, "\(n) rows: \(r)")
            }
        }
    }
}

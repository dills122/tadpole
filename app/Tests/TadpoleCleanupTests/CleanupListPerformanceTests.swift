import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// Issue #680: a long cleanup list builds only the rows on screen, a resize lays out only those, and a checkbox
/// changes one row instead of rebuilding them all. Hosted offscreen; no window is ever shown.
@MainActor
final class CleanupListPerformanceTests: XCTestCase {
    func loaded(_ n: Int) async throws -> CleanupModel {
        let m = CleanupModel(performer: try FakePerformer(candidates: .success(try candidates(count: n))))
        await m.refresh()
        return m
    }

    func screen(_ m: CleanupModel) -> OffscreenScreen {
        OffscreenScreen(CleanupView(model: m, hostsSheet: true), width: 890, maxWidth: nil)
    }

    /// 200 rows build no more than 13 do (a handful more at most): only what is on screen is built.
    func testA200RowListBuildsOnlyTheRowsOnScreen() async throws {
        let small = screen(try await loaded(13))
        let large = screen(try await loaded(200))
        defer { small.close(); large.close() }
        XCTAssertGreaterThan(small.builtViews, 20, "the probe sees the rows' checkboxes")
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "200 rows built \(large.builtViews) views, 13 built \(small.builtViews)")
        // A sidebar slide does not build the rows below the fold either.
        _ = large.slide(from: 890, to: 1100)
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "after a resize: \(large.builtViews)")
    }

    /// The layout budget of a sidebar slide: 200 rows cost about what 13 do, not fifteen times as much.
    func testASidebarSlideCostsAbout200RowsWhatItCosts13() async throws {
        let small = screen(try await loaded(13))
        let large = screen(try await loaded(200))
        defer { small.close(); large.close() }
        _ = small.slide(from: 890, to: 1100); _ = large.slide(from: 890, to: 1100)  // warm up
        let s = small.slide(from: 890, to: 1100)
        let l = large.slide(from: 890, to: 1100)
        XCTAssertLessThan(l, 3 * s + 10, String(format: "mean layout per frame: 200 rows %.1f ms, 13 rows %.1f ms", l, s))
    }

    /// A checkbox changes the selection and the toolbar's count; every row's value stays as it was, so no row is rebuilt.
    func testACheckboxLeavesEveryRowAsItWas() async throws {
        let m = try await loaded(200)
        let before = m.presentation.groups
        m.toggle("wt_5")
        XCTAssertEqual(m.selection, ["wt_5"])
        XCTAssertEqual(m.presentation.selectionText, "1 selected")
        XCTAssertTrue(m.presentation.canReview)
        XCTAssertTrue(m.presentation.groups == before, "a checkbox does not rebuild the rows")
        m.selectGroup(.readyToRemove)
        XCTAssertTrue(m.presentation.groups == before, "rows unchanged")
        m.clearSelection()
        XCTAssertEqual(m.presentation.selectionText, "Nothing selected")
        XCTAssertFalse(m.presentation.canReview)
        XCTAssertTrue(m.presentation.groups == before, "rows unchanged")
    }

    /// A checkbox does not word the rows again: at 500 rows a click costs a small fraction of what rebuilding the rows
    /// does (it took ~40 ms per 200 rows in a release build before issue #680, and grows with the list).
    func testACheckboxCostsFarLessThanRebuildingTheRows() async throws {
        let m = try await loaded(500)
        func ms(_ body: () -> Void) -> Double {
            let start = ContinuousClock.now
            body()
            let d = ContinuousClock.now - start
            return Double(d.components.seconds) * 1000 + Double(d.components.attoseconds) / 1e15
        }
        let rebuild = (0..<3).map { _ in ms { m.setShowCurrent(m.showCurrent) } }.min()!
        let click = (0..<3).map { _ in ms { m.toggle("wt_7") } }.min()!
        XCTAssertLessThan(click * 10, rebuild, String(format: "a click %.2f ms, a rebuild %.2f ms", click, rebuild))
    }

    /// The row's checkbox is read from the selection: a selectable row in it is on, every other row is off.
    func testARowIsCheckedFromTheSelection() async throws {
        let m = try await loaded(13)
        m.toggle("wt_1")
        let rows = m.presentation.groups.flatMap(\.rows)
        XCTAssertEqual(rows.filter { $0.isSelected(in: m.selection) }.map(\.id), ["wt_1"])
        let seeded = CleanupPresentation.make(try candidates(count: 3), selection: [], selectionOff: true)
        XCTAssertTrue(seeded.groups.flatMap(\.rows).allSatisfy { !$0.isSelected(in: ["wt_0", "wt_1", "wt_2"]) },
                      "a list from last time checks nothing, whatever the selection")
    }
}

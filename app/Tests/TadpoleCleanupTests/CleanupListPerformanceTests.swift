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
        large.slide(from: 890, to: 1100)
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "after a resize: \(large.builtViews)")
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

    /// A checkbox does not word the rows again: the rows are the very same storage after a click, not a fresh copy
    /// with equal values (`make` builds every row anew; it took ~40 ms per 200 rows in a release build before #680).
    func testACheckboxKeepsTheRowsItDoesNotRebuildThem() async throws {
        let m = try await loaded(200)
        let before = m.presentation
        func storage(_ p: CleanupPresentation) -> [UnsafeRawPointer?] {
            [p.groups.withUnsafeBufferPointer { UnsafeRawPointer($0.baseAddress) }]
                + p.groups.map { g in g.rows.withUnsafeBufferPointer { UnsafeRawPointer($0.baseAddress) } }
        }
        m.toggle("wt_7")
        m.selectGroup(.readyToRemove)
        m.clearSelection()
        XCTAssertEqual(storage(m.presentation), storage(before), "a click kept every row as it was")
        // The control: a real rebuild (Show current) makes new rows.
        m.setShowCurrent(m.showCurrent)
        XCTAssertNotEqual(storage(m.presentation), storage(before))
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

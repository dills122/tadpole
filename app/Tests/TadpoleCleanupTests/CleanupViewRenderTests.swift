import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleUI
@testable import TadpoleCleanup

/// Rendered to an image with no screen permission; checks only that each phase draws (the page, and the sheet the
/// window hosts over it for the review and the result).
/// No screenshot comparison: the layout has not been looked at on a screen. [unverified]
@MainActor
final class CleanupViewRenderTests: XCTestCase {
    func renders<V: View>(_ view: V, _ what: String) {
        let r = ImageRenderer(content: view.frame(width: 360))
        r.scale = 1
        XCTAssertNotNil(r.cgImage, what)
    }

    func testEveryPhaseDraws() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(performer: p)
        renders(CleanupView(model: m), "loading")
        await m.refresh()
        renders(CleanupView(model: m), "list")
        m.toggle("wt_feat01")
        renders(CleanupView(model: m), "selected")
        await m.review()
        renders(CleanupView(model: m), "reviewing")
        renders(CleanupSheetView(model: m), "reviewing sheet")
        await m.confirm()
        renders(CleanupView(model: m), "finished")
        renders(CleanupSheetView(model: m), "finished sheet")
        let failing = CleanupModel(performer: try FakePerformer(candidates: .failure(ClientError.notConnected)))
        await failing.refresh()
        renders(CleanupView(model: failing), "load error")
    }

    // MARK: Spacing and overflow (#478), read from frames

    /// The narrowest window's content: 860 pt window, 180 pt sidebar, 20 pt inset on each side (`MainWindowMetrics`).
    static let narrowestContent: CGFloat = 860 - 180 - 2 * 20

    func testTheFixedColumnsLeaveTheWorktreeColumnRoomAtTheNarrowestWindow() {
        let left = Self.narrowestContent - CleanupColumns.fixedWidth
        XCTAssertGreaterThanOrEqual(left, 100, "the worktree column keeps at least 100 pt (\(left) pt left)")
        XCTAssertGreaterThanOrEqual(CleanupColumns.gap, UISpacing.scale[2], "columns are a standard gap apart")
    }

    func testARowStaysShortAtTheNarrowestWindowBecauseItsSentenceUsesTheWholeRow() async throws {
        let m = CleanupModel(performer: try FakePerformer())
        await m.refresh()
        let row = try XCTUnwrap(m.presentation.groups.first?.rows.first)
        for width in [Self.narrowestContent, 900] {
            let host = NSHostingView(rootView: CleanupRowView(row: row, onToggle: { _ in }).frame(width: width))
            let size = host.fittingSize
            // Folder, path and one sentence line: three lines of text plus padding. A sentence squeezed into the
            // worktree column wrapped a word per line and made the row several times taller.
            XCTAssertLessThan(size.height, 100, "row at \(width) pt is \(size.height) pt tall")
        }
    }

    func testTheActionBarHasItsOwnSpacingAndInset() {
        XCTAssertGreaterThanOrEqual(CleanupActionBarMetrics.gap, UISpacing.scale[1])
        XCTAssertGreaterThanOrEqual(CleanupActionBarMetrics.inset, UISpacing.scale[1], "the summary and buttons have a page inset")
    }
}

import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleCleanup

/// Issue #701: the Cleanup review and result sheets list one line per selected worktree (76 on the owner's large
/// repository, hundreds possible). Measured first, as the issue asks: how long the sheet takes to open and what a scroll
/// costs, with the sheet hosted the AppKit way (a hosting controller in a window that is never shown) at the sheet's
/// width and its 500 pt ceiling.
@MainActor
final class CleanupSheetScrollCostTests: XCTestCase {
    func review(_ n: Int) throws -> CleanupReview {
        .make(try removeResult(
            dryRun: true,
            removed: (0..<n).map { removal("wt_\($0)", status: "removed", estimated: 48_000_000) },
            skipped: (0..<max(1, n / 10)).map { removal("wt_s\($0)", status: "skipped", reason: "busy") },
            estimate: 48_000_000 * n))
    }

    func result(_ n: Int) throws -> CleanupResultLists {
        .make(try removeResult(
            dryRun: false,
            removed: (0..<n).map { removal("wt_\($0)", status: "removed", estimated: 48_000_000, measured: 0) },
            skipped: (0..<max(1, n / 10)).map { removal("wt_s\($0)", status: "skipped", reason: "busy") },
            failed: (0..<max(1, n / 20)).map { removal("wt_f\($0)", status: "failed", reason: "error") },
            estimate: 48_000_000 * n, measured: 0))
    }

    func reviewSheet(_ n: Int) throws -> some View {
        let r = try review(n)
        return UISheet(CleanupSheet.spec(phase: .reviewing(r)), perform: { _ in }) { CleanupReviewBody(review: r) }
    }

    func resultSheet(_ n: Int) throws -> some View {
        let r = try result(n)
        return UISheet(CleanupSheet.spec(phase: .finished(.done("done"))), perform: { _ in }) { CleanupResultView(lists: r) }
    }

    func report<V: View>(_ label: String, _ n: Int, _ sheet: V) -> ScrollCostProbe.Report {
        let p = ScrollCostProbe(sheet, width: 520, height: UISheet<EmptyView>.maxHeight)
        defer { p.close() }
        XCTAssertTrue(p.isOffscreen)
        let r = p.run(label, rows: n)
        if ScrollBudget.printsReports { print(r) }
        return r
    }

    /// Over 12 lines, the lines scroll in a box of the standard long list: the sheet builds the lines on screen, not
    /// every line. Before #701 the eager list built two AppKit views per line (4,010 at 2,000 lines, 3.6 s to open).
    /// The lines stay selectable, which costs AppKit views for the lines on screen; that number does not grow with the
    /// lines.
    func testLongSheetsBuildTheLinesOnScreenNotEveryLine() throws {
        for (label, make) in [
            ("review-sheet", { (n: Int) in AnyView(try self.reviewSheet(n)) }),
            ("result-sheet", { (n: Int) in AnyView(try self.resultSheet(n)) }),
        ] {
            var first: ScrollCostProbe.Report?
            for n in ScrollBudget.rowCounts {
                let r = report(label, n, try make(n))
                XCTAssertGreaterThan(r.scrolledPoints, 1_000, "\(label) \(n): the lines scroll (\(r))")
                XCTAssertLessThan(r.viewsBuilt, 200, "\(label) \(n): opening builds the lines on screen only (\(r))")
                if let first {
                    XCTAssertLessThanOrEqual(r.viewsScrolled, first.viewsScrolled + 20, "\(label) \(n) vs \(first.rows): \(r)")
                } else {
                    first = r
                }
            }
        }
    }

    /// Twelve lines or fewer are plain lines, as before: no box, no scroll area of their own.
    func testShortSheetsKeepTheirPlainLines() throws {
        let short = ScrollCostProbe(try reviewSheet(12), width: 520, height: UISheet<EmptyView>.maxHeight)
        defer { short.close() }
        XCTAssertLessThan(short.listScrollView?.documentView?.frame.height ?? 0, UISheet<EmptyView>.maxHeight)
        XCTAssertEqual(CleanupSheetLines<CleanupReview.Line, EmptyView>.eagerLimit, 12)
    }

    /// L1 (issue #694): the review sheet hosted as AppKit hosts a sheet's content, a hosting controller in a panel that
    /// is never shown, answers every proposal with a finite size within its 500 pt ceiling, the same at 200 and 2,000
    /// lines. (The zero-height answer is recorded, not asserted: that is #691, the sheet shell's own open issue.)
    func testTheSheetAnswersEveryProposalWithinItsCeilingWhateverTheLines() throws {
        var unspecified: [Int: CGSize] = [:]
        for n in [13, 200, 2_000] {
            let root = HostedRoot(try reviewSheet(n), width: 520, height: UISheet<EmptyView>.maxHeight, panel: true)
            XCTAssertTrue(root.isOffscreen)
            let s = root.sizes(finite: CGSize(width: 520, height: UISheet<EmptyView>.maxHeight))
            root.close()
            print("review-sheet \(n) lines: \(s)")
            XCTAssertTrue(s.allFinite, "\(n): \(s)")
            XCTAssertLessThanOrEqual(s.unspecified.height, UISheet<EmptyView>.maxHeight + 0.5, "\(n): \(s)")
            XCTAssertLessThanOrEqual(s.finite.height, UISheet<EmptyView>.maxHeight + 0.5, "\(n): \(s)")
            XCTAssertLessThanOrEqual(s.large.height, UISheet<EmptyView>.maxHeight + 0.5, "\(n): \(s)")
            XCTAssertGreaterThan(s.unspecified.height, 200, "\(n): the sheet is not collapsed (\(s))")
            unspecified[n] = s.unspecified
        }
        XCTAssertEqual(unspecified[2_000], unspecified[200], "2,000 lines size the sheet as 200 do")
    }

    /// Release build, `TADPOLE_SCROLL_BUDGETS=1` only (nightly): a scroll frame fits 120 Hz and the sheet opens within
    /// a quarter of a second at 2,000 lines.
    func testLongSheetsFitTheFrameBudget() throws {
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        for n in ScrollBudget.rowCounts {
            for (label, sheet) in [("review-sheet", AnyView(try reviewSheet(n))), ("result-sheet", AnyView(try resultSheet(n)))] {
                let r = report(label, n, sheet)
                print(r)
                XCTAssertLessThanOrEqual(r.cpuP95, ScrollBudget.p95CPU, "\(label) \(n): \(r)")
                XCTAssertLessThanOrEqual(r.firstBuildCPU, 250, "\(label) \(n): \(r)")
            }
        }
    }
}

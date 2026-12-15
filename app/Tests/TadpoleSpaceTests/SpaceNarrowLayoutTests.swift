import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleSpace

/// Swift audit C4 (A2, A9): at the narrowest supported content widths (an 860 pt window with the sidebar dragged to its
/// 280 pt maximum leaves 540 pt, or about 525 pt beside a legacy scroller) the worktree's name keeps a readable column, the
/// "Worktree" header stays on one line, Scan stays inside the list, and the disclosure is a 20 pt target. Hosted offscreen
/// in both scroller styles (#688); no window is ever shown.
@MainActor
final class SpaceNarrowLayoutTests: XCTestCase {
    /// Four widths: both ends of the narrow band, a wide window, and the width the full layout starts at.
    static let widths: [CGFloat] = [525, 540, 610, 900]
    /// The narrowest the name gets before the row gives something else up: the same floor Cleanup uses (#665).
    static let titleMinimum: CGFloat = SpaceColumnsLayout.titleMinimum

    func presentation() throws -> SpacePresentation {
        let ws = try worktrees(spaces: [
            ["shared_bytes": 10_000, "private_bytes": 2_000_000, "estimated_reclaimable_bytes": 1_000_000],
            ["shared_bytes": 20_000, "private_bytes": 3_000_000, "estimated_reclaimable_bytes": 2_000_000],
        ])
        return SpacePresentation.make(worktrees: ws, scans: [:])
    }

    func frames(at width: CGFloat) throws -> [String: CGRect] {
        FrameReader.frames(UIFrameReportKey.self, of: SpaceContentView(presentation: try presentation()), width: width)
    }

    func eachScrollerStyle(_ body: @MainActor @escaping (String) async throws -> Void) async throws {
        try await ScrollerStyle.with(.overlay) { try await body("overlay") }
        try await ScrollerStyle.with(.legacy) { try await body("legacy") }
    }

    func testTheWorktreeNameKeepsAReadableColumnAtNarrowWidths() async throws {
        try await eachScrollerStyle { style in
            for width in Self.widths {
                let f = try self.frames(at: width)
                // The disclosure is the chevron, a gap and the name; its accessibility element hides the name's own frame.
                let disclosure = try XCTUnwrap(f["space.disclosure.wt_0"], "\(style) \(width) pt: \(f.keys.sorted())")
                let title = disclosure.width - UIShape.iconColumn - UISpacing.betweenRows
                XCTAssertGreaterThanOrEqual(title, Self.titleMinimum, "\(style) \(width) pt: the worktree name gets \(title) pt")
            }
        }
    }

    func testTheHeaderWordStaysOnOneLineAndScanStaysInsideTheList() async throws {
        try await eachScrollerStyle { style in
            for width in Self.widths {
                let f = try self.frames(at: width)
                let header = try XCTUnwrap(f["space.header.worktree"], "\(style) \(width) pt")
                XCTAssertLessThan(header.height, 20, "\(style) \(width) pt: the header word wraps (\(header.height) pt tall)")
                let scan = try XCTUnwrap(f["space.scan.wt_0"], "\(style) \(width) pt")
                XCTAssertLessThanOrEqual(scan.maxX, width + 0.5, "\(style) \(width) pt: Scan runs past the list")
                XCTAssertGreaterThanOrEqual(scan.minX, 0, "\(style) \(width) pt")
            }
        }
    }

    /// A9: the disclosure's click target is at least 20 pt tall (UIShape.minimumHitTarget), wide or narrow.
    func testTheDisclosureIsAtLeastTheMinimumHitTarget() async throws {
        try await eachScrollerStyle { style in
            for width in Self.widths {
                let disclosure = try XCTUnwrap(try self.frames(at: width)["space.disclosure.wt_0"], "\(style) \(width) pt")
                XCTAssertGreaterThanOrEqual(disclosure.height, UIShape.minimumHitTarget, "\(style) \(width) pt")
                XCTAssertGreaterThanOrEqual(disclosure.width, UIShape.minimumHitTarget, "\(style) \(width) pt")
            }
        }
    }

    /// Ladder rungs L1 and L3 (#694) on the compact page: the hosted root answers every proposal (zero, nil, finite, large) with
    /// a size that fits its width, and draws, light and dark, beside each scroller style.
    func testTheCompactPageAnswersEveryProposalAndDraws() async throws {
        try await eachScrollerStyle { style in
            for dark in [false, true] {
                let width: CGFloat = 540
                let probe = HostProbe(
                    SpaceContentView(presentation: try self.presentation()), width: width, appearance: dark ? .darkAqua : .aqua)
                defer { probe.close() }
                let sizes = probe.measure(width: width, finite: 300)
                print("HOST-PROBE space \(style) \(dark ? "dark" : "light") \(sizes)")
                XCTAssertGreaterThan(sizes.ideal.height, 0, "\(style): collapsed with no proposal")
                // The nil proposal asks for the one-line row's ideal width, which a page never gets: it is laid out at the
                // pane's width, so only the finite proposals must fit.
                for (name, size) in [("zero", sizes.zero), ("finite", sizes.finite), ("large", sizes.large)] {
                    XCTAssertGreaterThan(size.height, 0, "\(style) \(name): collapsed")
                    XCTAssertLessThanOrEqual(size.width, width + 0.5, "\(style) \(name): wider than the proposal")
                }
                probe.resize(CGSize(width: width, height: 400))
                HostProbe.assertDrawsContent(probe, "space-compact-\(style)-\(dark ? "dark" : "light")")
            }
        }
    }

    /// The rule that picks the layout: the one-line row keeps the name at least `titleMinimum` wide beside a legacy scroller.
    func testTheCompactRowStartsWhereTheNameWouldGetTooNarrow() {
        XCTAssertEqual(SpaceColumnsLayout.fixedWidth, 492, "the fixed columns the audit measured")
        XCTAssertTrue(SpaceColumnsLayout.isCompact(width: 525))
        XCTAssertTrue(SpaceColumnsLayout.isCompact(width: 540))
        XCTAssertTrue(SpaceColumnsLayout.isCompact(width: 610))
        XCTAssertFalse(SpaceColumnsLayout.isCompact(width: 900))
        let edge = SpaceColumnsLayout.compactBelow
        XCTAssertEqual(edge - SpaceColumnsLayout.scrollerAllowance - SpaceColumnsLayout.fixedWidth, SpaceColumnsLayout.titleMinimum)
        XCTAssertTrue(SpaceColumnsLayout.isCompact(width: edge - 1))
        XCTAssertFalse(SpaceColumnsLayout.isCompact(width: edge))
    }
}

import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// Issue #665: at the narrowest supported content widths (an 860 pt window with the widest sidebar leaves about
/// 530 pt) the worktree's folder and path keep a useful column, and the header still lines up with the rows.
/// Hosted offscreen; no window is ever shown.
@MainActor
final class CleanupNarrowLayoutTests: XCTestCase {
    static let longFolder = "payments-service-refactor-of-the-ledger-reconciliation"
    static let longPath = "/Users/someone/Developer/clients/acme-corporation/worktrees/\(longFolder)"

    func presentation() throws -> CleanupPresentation {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            w["path"] = Self.longPath
            w["branch"] = "feature/ledger-reconciliation-with-a-long-branch-name"
            list[0]["worktree"] = w
            r["candidates"] = [list[0]]
        }
        return CleanupPresentation.make(c, selection: [])
    }

    final class Frames { var value: [String: CGRect] = [:] }

    /// The header's and the first row's column frames at a content width, in the list's coordinates.
    func frames(at width: CGFloat) throws -> [String: CGRect] {
        let box = Frames()
        let view = CleanupListView(presentation: try presentation())
            .frame(width: width)
            .overlayPreferenceValue(CleanupColumnFramesKey.self) { anchors in
                GeometryReader { proxy in
                    let _ = { box.value = anchors.mapValues { proxy[$0] } }()
                    Color.clear
                }
            }
        let host = NSHostingView(rootView: view)
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: width, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: width, height: 600)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        host.layoutSubtreeIfNeeded()
        window.contentView = nil
        return box.value
    }

    func testTheWorktreeColumnKeepsAUsefulWidthAtNarrowWidths() throws {
        let id = try XCTUnwrap(try presentation().groups.first?.rows.first?.id)
        for width: CGFloat in [530, 540, 600, 680, 900] {
            let f = try frames(at: width)
            let identity = try XCTUnwrap(f["\(id).identity"], "\(width) pt: \(f.keys.sorted())")
            let state = try XCTUnwrap(f["\(id).state"])
            XCTAssertGreaterThanOrEqual(
                identity.width, CleanupColumnsLayout.identityMinimum, "\(width) pt: the folder and path get \(identity.width) pt")
            XCTAssertLessThanOrEqual(identity.maxX, state.minX, "\(width) pt: the worktree column never runs under State")
            XCTAssertLessThanOrEqual(state.maxX, width + 0.5, "\(width) pt: State stays inside the list")
        }
    }

    func testTheHeaderLinesUpWithTheRowsInBothLayouts() throws {
        let id = try XCTUnwrap(try presentation().groups.first?.rows.first?.id)
        for width: CGFloat in [530, 600, 680, 900] {
            let f = try frames(at: width)
            for column in ["identity", "state", "branch"] {
                let header = try XCTUnwrap(f["header.\(column)"], "\(width) pt header \(column)")
                let row = try XCTUnwrap(f["\(id).\(column)"], "\(width) pt row \(column)")
                XCTAssertEqual(header.minX, row.minX, accuracy: 1, "\(width) pt: \(column) starts where its header does")
                XCTAssertEqual(header.width, row.width, accuracy: 1, "\(width) pt: \(column) is as wide as its header")
            }
        }
    }

    /// Wide enough, the row is one line as before; narrow, Branch, Size and Last active move under the worktree.
    func testBranchMovesToASecondLineOnlyWhenNarrow() throws {
        let id = try XCTUnwrap(try presentation().groups.first?.rows.first?.id)
        let wide = try frames(at: 900)
        XCTAssertEqual(try XCTUnwrap(wide["\(id).branch"]).minY, try XCTUnwrap(wide["\(id).identity"]).minY, accuracy: 1)
        let narrow = try frames(at: 530)
        XCTAssertGreaterThanOrEqual(
            try XCTUnwrap(narrow["\(id).branch"]).minY, try XCTUnwrap(narrow["\(id).identity"]).maxY - 0.5,
            "the branch is under the folder and path")
        XCTAssertFalse(CleanupColumnsLayout.isCompact(width: 900))
        XCTAssertTrue(CleanupColumnsLayout.isCompact(width: 530))
    }
}

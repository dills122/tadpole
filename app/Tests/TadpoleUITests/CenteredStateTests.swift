import AppKit
import SwiftUI
import XCTest
@testable import TadpoleUI

/// Issue #479: an empty, loading or "choose" state sits in the middle of its container, horizontally and
/// vertically, and stays there when the container is resized. These are frames read from a hosted layout,
/// not pictures. They say nothing about the window's toolbar or sidebar, which do not draw offscreen.
@MainActor
final class CenteredStateTests: XCTestCase {
    final class Box { var frame: CGRect? }

    /// Hosts `content` in a container of `size` and returns the frame of the centred block in the
    /// container's own coordinates.
    private func frame<V: View>(of content: V, in size: CGSize, window: NSWindow? = nil) -> CGRect? {
        let box = Box()
        let root = content
            .frame(width: size.width, height: size.height, alignment: .topLeading)
            .coordinateSpace(name: CenteredState<EmptyView>.coordinateSpaceName)
            .onPreferenceChange(CenteredStateFrameKey.self) { box.frame = $0 }
        let host = NSHostingView(rootView: root)
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        host.layoutSubtreeIfNeeded()
        return box.frame
    }

    private func assertCentred(_ r: CGRect?, in size: CGSize, _ what: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let r = try XCTUnwrap(r, "\(what): the state reported no frame", file: file, line: line)
        XCTAssertEqual(r.midX, size.width / 2, accuracy: 1, "\(what): not centred sideways", file: file, line: line)
        XCTAssertEqual(r.midY, size.height / 2, accuracy: 1, "\(what): not centred top to bottom", file: file, line: line)
    }

    private let sizes = [CGSize(width: 640, height: 480), CGSize(width: 420, height: 300), CGSize(width: 900, height: 360)]

    func testTheEmptyStateIsCentredInContainersOfEverySize() throws {
        for size in sizes {
            let view = EmptyStateView(symbol: "checkmark.circle", title: "Nothing needs a look.")
            try assertCentred(frame(of: view, in: size), in: size, "empty state \(size)")
        }
    }

    func testAnEmptyStateWithAMessageAndAButtonIsCentredToo() throws {
        let size = CGSize(width: 640, height: 480)
        let view = EmptyStateView(
            symbol: "tray", title: "No repositories yet", message: "Enroll a repository to start managing its worktrees.",
            actionTitle: "Enroll Repository…", action: {})
        try assertCentred(frame(of: view, in: size), in: size, "empty state with button")
    }

    func testALoadingStateIsCentred() throws {
        for size in sizes {
            try assertCentred(frame(of: CenteredLoading("Loading worktrees"), in: size), in: size, "loading \(size)")
        }
    }

    func testALongSentenceWrapsAtTheMaximumWidthAndStaysCentred() throws {
        let size = CGSize(width: 900, height: 400)
        let long = String(repeating: "This is a long sentence that has to wrap. ", count: 12)
        let view = EmptyStateView(symbol: "tray", title: "Nothing here", message: long)
        let r = try XCTUnwrap(frame(of: view, in: size))
        XCTAssertLessThanOrEqual(r.width, CenteredState<EmptyView>.maxContentWidth + 1)
        try assertCentred(r, in: size, "long message")
    }

    func testAnArbitraryBlockInCenteredStateIsCentred() throws {
        let size = CGSize(width: 500, height: 500)
        let view = CenteredState { Text("Choose a repository to see its worktrees.") }
        try assertCentred(frame(of: view, in: size), in: size, "choose text")
    }

    /// The popover is as tall as its content, so a state there is centred sideways only and takes no more height than it needs.
    func testWithoutFillingHeightTheStateIsCentredSidewaysAndKeepsItsOwnHeight() throws {
        let size = CGSize(width: 360, height: 400)
        let view = EmptyStateView(symbol: "tray", title: "No repositories yet", fillsHeight: false)
        let r = try XCTUnwrap(frame(of: view, in: size))
        XCTAssertEqual(r.midX, size.width / 2, accuracy: 1)
        XCTAssertLessThan(r.height, size.height / 2, "it did not grow to fill the container")
    }
}

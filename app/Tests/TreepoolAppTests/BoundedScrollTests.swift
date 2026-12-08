import AppKit
import SwiftUI
import XCTest
@testable import TreepoolApp
import TreepoolUI

/// A scroll area inside the self-sizing menu bar window must never collapse to nothing
/// and never grow past its cap (owner screenshot 2026-12-08: an empty strip where the
/// repository list belongs). The window sizes itself from the hosting view's fitting size.
@MainActor
final class BoundedScrollTests: XCTestCase {
    func fitting<V: View>(_ view: V) -> CGFloat { NSHostingView(rootView: view.frame(width: 320)).fittingSize.height }

    func rows(_ n: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) { ForEach(0..<n, id: \.self) { Text("row \($0)").frame(height: 20) } }
    }

    func testShortContentGetsItsOwnHeight() {
        XCTAssertEqual(fitting(BoundedScroll(maxHeight: 360) { self.rows(5) }), 100, accuracy: 1)
    }

    func testLongContentIsCapped() {
        XCTAssertEqual(fitting(BoundedScroll(maxHeight: 360) { self.rows(100) }), 360, accuracy: 1)
    }

    func testTheWindowSizeIncludesTheScrollArea() {
        let bare = fitting(VStack { Text("header"); Divider(); Divider() })
        let with = fitting(VStack { Text("header"); Divider(); BoundedScroll(maxHeight: 360) { self.rows(5) }; Divider() })
        // 100 for the rows plus one more 8-point stack gap for the extra child.
        XCTAssertEqual(with - bare, 108, accuracy: 1)
    }
}

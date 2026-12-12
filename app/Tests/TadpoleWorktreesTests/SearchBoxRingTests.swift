import AppKit
import SwiftUI
import XCTest
@testable import TadpoleWorktrees

/// Swift-audit A3: the Worktrees search box draws its own box around a plain text field, which draws no ring, so
/// Tab into it showed nothing. The box now draws the keyboard focus ring while the field has focus.
@MainActor
final class SearchBoxRingTests: XCTestCase {
    func testTheBoxDrawsTheFocusRingOnlyWhileTheFieldHasFocus() {
        let idle = SearchBoxStyle.border(focused: false)
        let focused = SearchBoxStyle.border(focused: true)
        XCTAssertEqual(focused.width, 2, "as the list's focus ring")
        XCTAssertEqual(focused.color, Color(nsColor: .keyboardFocusIndicatorColor))
        XCTAssertLessThan(idle.width, focused.width)
        XCTAssertNotEqual(idle.color, focused.color)
    }
}

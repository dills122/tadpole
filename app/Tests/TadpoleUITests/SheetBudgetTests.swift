import AppKit
import SwiftUI
import XCTest
@testable import TadpoleUI

/// #672: the entire sheet, including wrapped chrome, must fit under a 540 pt parent.
@MainActor
final class SheetBudgetTests: XCTestCase {
    private let buttons = [
        SheetButtonSpec("cancel", "Cancel", .cancel),
        SheetButtonSpec("remove", "Force Remove", .destructive),
    ]

    func testTwentyTwoComponentTitleAndLongReviewFitUnderTheTotalCap() {
        let path = String(repeating: "/long-folder-name", count: 22)
        for width: CGFloat in [520, 560] {
            let sheet = UISheet(SheetSpec(title: "Force remove \(path)?", isWarning: true, buttons: buttons),
                                width: width, perform: { _ in }) {
                VStack { ForEach(0..<80, id: \.self) { Text("A line of a long review \($0)") } }
            }
            let size = NSHostingView(rootView: sheet).fittingSize
            print("SHEET-BUDGET long-title width=\(width) size=\(size)")
            XCTAssertEqual(size.width, width, accuracy: 0.5)
            XCTAssertLessThanOrEqual(size.height, 500.5)
            XCTAssertLessThan(size.height, 540)
        }
    }
}

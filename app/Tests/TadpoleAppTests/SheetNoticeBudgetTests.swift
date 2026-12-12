import AppKit
import SwiftUI
import XCTest
import TadpoleCore
import TadpoleSettings
import TadpoleUI
@testable import TadpoleApp

@MainActor
final class SheetNoticeBudgetTests: XCTestCase {
    func testLongResultWithRealHeldNoticeFitsUnderMinimumWindow() {
        let spec = SheetSpec(title: "Result", buttons: [SheetButtonSpec("done", "Done", .primary, returnKey: true)])
        let sheet = UISheet(spec, perform: { _ in }) {
            VStack { ForEach(0..<80, id: \.self) { Text("Result line \($0)") } }
        }.updateHeldLine(WorkGuard.updateHeldNotice)
        let host = NSHostingView(rootView: sheet)
        let size = host.fittingSize
        print("SHEET-BUDGET held-result size=\(size)")
        XCTAssertLessThanOrEqual(size.height, 500.5)
        XCTAssertLessThan(size.height, 540)
        let short = UISheet(spec, perform: { _ in }) { Text("Finished.") }
        let plain = NSHostingView(rootView: short).fittingSize
        let notified = NSHostingView(rootView: short.updateHeldLine(WorkGuard.updateHeldNotice)).fittingSize
        XCTAssertEqual(notified.width, 520, accuracy: 0.5)
        XCTAssertGreaterThan(notified.height, plain.height + 30, "the notice remains present within the sheet")
    }
}

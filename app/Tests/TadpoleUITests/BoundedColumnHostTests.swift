import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleUI

/// #691, rungs L1 and L3 of #694: a `BoundedColumn` (and so every `UISheet`) hosted the way AppKit hosts it answers
/// its ideal height, capped at its budget, to a zero or nil height proposal. Before the fix it answered 0 pt to a
/// zero-height proposal (a 520 × 133 sheet measured 520 × 0, and the panel's minimum was 520 × 0): the shape that
/// opened the menu-bar popover as a blank 32 pt panel (#692).
@MainActor
final class BoundedColumnHostTests: XCTestCase {
    private var probes: [HostProbe] = []

    override func tearDown() async throws {
        for probe in probes { probe.close() }
        probes = []
    }

    private func probe<V: View>(_ root: V, width: CGFloat, dark: Bool = false) -> HostProbe {
        let probe = HostProbe(root, width: width, appearance: dark ? .darkAqua : .aqua)
        probes.append(probe)
        return probe
    }

    private static let buttons = [
        SheetButtonSpec("cancel", "Cancel", .cancel),
        SheetButtonSpec("go", "Continue", .primary, returnKey: true),
    ]

    private static func lines(_ n: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) { ForEach(0..<n, id: \.self) { Text("A line of the review \($0)").frame(height: 20) } }
    }

    func testAShortSheetHoldsItsIdealHeightAtEveryProposal() {
        for dark in [false, true] {
            let sheet = UISheet(SheetSpec(title: "A short sheet", buttons: Self.buttons), perform: { _ in }) {
                Text("One line of content.")
            }
            let p = probe(sheet, width: 520, dark: dark)
            let sizes = p.measure(width: 520)
            XCTAssertEqual(sizes.ideal.width, 520, accuracy: 0.5)
            HostProbe.assertHoldsItsHeight(sizes, budget: UISheet<EmptyView>.maxHeight, atLeast: 100, "short sheet dark=\(dark)")
            HostProbe.assertDrawsContent(p, "host-probe-short-sheet-\(dark ? "dark" : "light")")
        }
    }

    func testALongSheetHoldsItsBudgetAtEveryProposal() {
        let sheet = UISheet(SheetSpec(title: "A long review", buttons: Self.buttons), perform: { _ in }) { Self.lines(80) }
        let sizes = probe(sheet, width: 520).measure(width: 520)
        HostProbe.assertHoldsItsHeight(sizes, budget: UISheet<EmptyView>.maxHeight, atLeast: 400, "long sheet")
        XCTAssertEqual(sizes.ideal.height, UISheet<EmptyView>.maxHeight, accuracy: 0.5, "a long sheet fills its budget")
    }

    func testASheetWithTheHeldNoticeHoldsItsHeight() {
        let sheet = UISheet(SheetSpec(title: "Done", buttons: Self.buttons), perform: { _ in }) { Text("Finished.") }
            .environment(\.sheetNotice, "An update is waiting until this finishes.")
        let sizes = probe(sheet, width: 520).measure(width: 520)
        HostProbe.assertHoldsItsHeight(sizes, budget: UISheet<EmptyView>.maxHeight, atLeast: 140, "held-notice sheet")
    }

    func testABareBoundedColumnHoldsItsIdealHeight() {
        for rows in [2, 40] {
            let column = BoundedColumn(maxHeight: 300) {
                Text("Header").frame(height: 40)
            } content: {
                Self.lines(rows)
            } footer: {
                Button("Done") {}.frame(height: 30)
            }
            .frame(width: 400)
            let sizes = probe(column, width: 400).measure(width: 400)
            HostProbe.assertHoldsItsHeight(sizes, budget: 300, atLeast: 70 + CGFloat(min(rows, 2)) * 20 - 0.5, "column rows=\(rows)")
        }
    }

    /// A finite proposal under the ideal still bounds the column (the main window's smaller pages keep working):
    /// the body scrolls in what remains, and the column never reports more than it was offered, down to the chrome.
    func testAFiniteProposalStillBoundsTheColumn() {
        let column = BoundedColumn(maxHeight: 300) {
            Text("Header").frame(height: 40)
        } content: {
            Self.lines(40)
        } footer: {
            Button("Done") {}.frame(height: 30)
        }
        .frame(width: 400)
        let p = probe(column, width: 400)
        let sizes = p.measure(width: 400, finite: 200)
        XCTAssertEqual(sizes.finite.height, 200, accuracy: 0.5)
    }
}

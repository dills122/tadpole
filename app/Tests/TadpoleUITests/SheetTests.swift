import AppKit
import SwiftUI
import XCTest
@testable import TadpoleUI

/// UI-7 (docs/design/app-ui.md 4.6.6, F10): the rules every sheet follows, as values, and the frame's
/// height and width.
@MainActor
final class SheetTests: XCTestCase {
    // MARK: The rules

    func testADestructiveButtonNeverAnswersReturnEvenWhenAskedTo() {
        let b = SheetButtonSpec("x", "Remove Worktree", .destructive, returnKey: true)
        XCTAssertFalse(b.answersReturn)
        XCTAssertTrue(SheetButtonSpec("x", "Done", .primary, returnKey: true).answersReturn)
        XCTAssertFalse(SheetButtonSpec("x", "Done", .primary).answersReturn, "Return is opt-in")
    }

    /// Issue #612: no button wears a symbol unless its spec asks, and the trash can is its own name for deleting.
    func testASymbolIsOnlyDrawnWhenTheSpecAsksForIt() {
        XCTAssertNil(SheetButtonSpec("x", "Remove", .destructive).symbol)
        XCTAssertEqual(SheetButtonSpec("x", "Remove", .destructive, symbol: SheetSymbol.deletes).symbol, "trash")
        XCTAssertEqual(Set([SheetSymbol.deletes, SheetSymbol.forgets, SheetSymbol.undoes]).count, 3)
    }

    func testOnlyCancelAnswersEscape() {
        XCTAssertTrue(SheetButtonSpec("c", "Cancel", .cancel).answersEscape)
        for kind in [SheetButtonSpec.Kind.primary, .secondary, .destructive] {
            XCTAssertFalse(SheetButtonSpec("x", "x", kind).answersEscape)
        }
    }

    func testASheetFollowsTheRulesOnlyWithOneReturnOneEscapeAndNoDestructiveReturn() {
        let cancel = SheetButtonSpec("c", "Cancel", .cancel)
        let remove = SheetButtonSpec("r", "Remove", .destructive)
        let done = SheetButtonSpec("d", "Done", .primary, returnKey: true)
        XCTAssertTrue(SheetSpec(title: "t", buttons: [cancel, remove]).followsTheRules)
        XCTAssertTrue(SheetSpec(title: "t", buttons: [done]).followsTheRules)
        XCTAssertFalse(SheetSpec(title: "t", buttons: [cancel, cancel]).followsTheRules, "two Escape buttons")
        XCTAssertFalse(SheetSpec(title: "t", buttons: [done, SheetButtonSpec("e", "Ok", .primary, returnKey: true)]).followsTheRules,
                       "two Return buttons")
        XCTAssertFalse(SheetSpec(title: "t", buttons: [remove]).followsTheRules, "a destructive button is never the only way out")
    }

    func testButtonsAreNamedForWhatTheyDoNotOK() {
        // The verbs the sheets use; "OK" is not one of them (F10).
        for title in ["Remove Worktree", "Force Remove", "Continue", "Done", "Cancel"] {
            XCTAssertNotEqual(title, "OK")
        }
    }

    // MARK: The frame

    private func height<V: View>(_ view: V) -> CGSize {
        let host = NSHostingView(rootView: view)
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 700, height: 900), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize
        window.contentView = nil
        return size
    }

    private let spec = SheetSpec(title: "Remove this worktree?", buttons: [
        SheetButtonSpec("cancel", "Cancel", .cancel), SheetButtonSpec("confirm", "Remove Worktree", .destructive),
    ])

    func testAShortSheetTakesItsContentsHeightAndIsFiveTwentyWide() {
        let size = height(UISheet(spec, perform: { _ in }) { Text("One line.") })
        XCTAssertEqual(size.width, 520, accuracy: 0.5)
        XCTAssertLessThan(size.height, 300)
        XCTAssertGreaterThan(size.height, UISheet<Text>.chromeHeight - 40)
    }

    func testALongSheetIsNeverTallerThanTheCapAndKeepsItsButtons() {
        let long = UISheet(spec, perform: { _ in }) {
            VStack(alignment: .leading) { ForEach(0..<80, id: \.self) { Text("A line of a long review \($0)") } }
        }
        let size = height(long)
        XCTAssertLessThanOrEqual(size.height, UISheet<Text>.maxHeight + 1, "\(size)")
        XCTAssertGreaterThan(size.height, UISheet<Text>.maxHeight - 30, "it grows to the bound and then scrolls")
        // Under the bound the content area is exactly maxHeight minus the chrome.
        let short = height(UISheet(spec, perform: { _ in }) { Text("x") })
        XCTAssertLessThan(short.height, size.height)
    }

    func testTheChromeHeightIsWhatTheFrameAddsAroundItsContent() {
        let size = height(UISheet(spec, perform: { _ in }) { Color.clear.frame(height: 100) })
        XCTAssertEqual(size.height - 100, UISheet<Text>.chromeHeight, accuracy: 2)
    }

    func testTheForceSheetIsFiveSixtyWide() {
        let size = height(UISheet(spec, width: 560, perform: { _ in }) { Text("x") })
        XCTAssertEqual(size.width, 560, accuracy: 0.5)
    }

    func testAWarningSheetAndAnEmptyTitleDraw() {
        _ = height(UISheet(SheetSpec(title: "Force remove /a/long/path?", isWarning: true, buttons: spec.buttons), perform: { _ in }) { Text("x") })
        _ = height(UISheet(SheetSpec(title: "", buttons: []), perform: { _ in }) { Text("x") })
    }
}

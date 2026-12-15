import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleSpace

/// Swift-audit A1: a person using only the keyboard can scan one worktree. The list is one keyboard stop (owner
/// decision 2026-12-11), so the route is Control-Return on the row, which opens the row's actions menu; its one item
/// scans that worktree's ignored folders. The pointer may be anywhere (A4), so the menu opens at the row.
@MainActor
final class SpaceKeyboardTests: XCTestCase {
    private var scanned: [String] = []

    private static func space(_ bytes: Int) -> [String: Int] {
        ["shared_bytes": 0, "private_bytes": bytes, "estimated_reclaimable_bytes": 0]
    }

    private func host(_ presentation: SpacePresentation, _ keys: UIListProbe) -> ScrollCostProbe {
        ScrollCostProbe(
            ProbePage { SpaceContentView(presentation: presentation, onScan: { [self] in scanned.append($0) }) }
                .environment(\.uiListProbe, keys))
    }

    func testControlReturnOnASpaceRowOffersToScanThatWorktree() throws {
        let presentation = SpacePresentation.make(worktrees: try worktrees(spaces: [Self.space(10), Self.space(20)]), scans: [:])
        let first = try XCTUnwrap(presentation.sections.first)
        XCTAssertTrue(first.canScan)
        var opened: [(NSMenu, UIRowMenu.Anchor)] = []
        let original = UIRowMenu.opener
        UIRowMenu.opener = { opened.append(($0, $1)) }
        defer { UIRowMenu.opener = original }

        let keys = UIListProbe()
        let p = host(presentation, keys)
        defer { p.close() }
        keys.window = p.host.window
        keys.send(.move(1))
        p.settle()
        XCTAssertEqual(keys.focusedRow, first.id)
        keys.send(.showMenu)
        p.settle()

        let (menu, anchor) = try XCTUnwrap(opened.first, "Control-Return opened no menu")
        XCTAssertEqual(menu.items.map(\.title), ["Scan ignored folders"])
        guard case .screen = anchor else { return XCTFail("the menu opens at the pointer, not at the row: \(anchor)") }
        menu.performActionForItem(at: 0)
        XCTAssertEqual(scanned, [first.id])
    }

    func testARowThatCannotBeScannedOffersNoMenu() throws {
        let presentation = SpacePresentation.make(worktrees: try worktrees(space: Self.space(10)), scans: [:])
        let section = try XCTUnwrap(presentation.sections.first)
        let scanning = SpacePresentation.make(
            worktrees: try worktrees(space: Self.space(10)), scans: [section.id: .scanning])
        XCTAssertFalse(try XCTUnwrap(scanning.sections.first).canScan)
        XCTAssertEqual(SpaceRowView.menuItems(for: try XCTUnwrap(scanning.sections.first), onScan: { _ in }).count, 0)
        XCTAssertEqual(SpaceRowView.menuItems(for: section, onScan: { _ in }).count, 1)
    }
}

import SwiftUI
import XCTest
@testable import TadpoleApp

/// docs/design/app-ui.md 4.8: the shortcuts of the window, as one table the menu commands are built from.
final class ShortcutTableTests: XCTestCase {
    func find(_ id: AppShortcut.ID) throws -> AppShortcut {
        try XCTUnwrap(AppShortcuts.all.first { $0.id == id }, "\(id)")
    }

    func testTheShortcutsAreTheOnesInTheDesignTable() throws {
        XCTAssertEqual(try find(.settings).key, ",")
        XCTAssertEqual(try find(.settings).modifiers, .command)
        XCTAssertEqual(try find(.refresh).key, "r")
        XCTAssertEqual(try find(.refresh).modifiers, .command)
        XCTAssertEqual(try find(.enroll).key, "e")
        XCTAssertEqual(try find(.enroll).modifiers, [.command, .shift])
        XCTAssertEqual(try find(.find).key, "f")
        XCTAssertEqual(try find(.find).modifiers, .command)
        XCTAssertEqual(try find(.inspector).key, "i")
        XCTAssertEqual(try find(.inspector).modifiers, [.command, .option])
        // #379: the standard macOS key for the sidebar, in the View menu.
        XCTAssertEqual(try find(.sidebar).key, "s")
        XCTAssertEqual(try find(.sidebar).modifiers, [.command, .control])
    }

    func testNoTwoCommandsShareAShortcutAndNoneIsForForceRemove() {
        let combos = AppShortcuts.all.map { "\($0.key.character)-\($0.modifiers.rawValue)" }
        XCTAssertEqual(Set(combos).count, combos.count, "\(combos)")
        XCTAssertFalse(AppShortcuts.all.contains { $0.title.lowercased().contains("force") }, "force remove has no shortcut")
    }

    func testRemoveWorktreeHasNoShortcutAtAll() {
        XCTAssertFalse(AppShortcuts.all.contains { $0.title.lowercased().contains("remove") }, "removal is never one stray keypress away")
        XCTAssertEqual(AppShortcuts.removeWorktreeTitle, "Remove Worktree…")
    }

    func testSectionShortcutsStayCmd1To4() {
        XCTAssertEqual(
            [MainSection.overview, .attention, .cleanup, .launcherCoverage].map(\.shortcut), ["1", "2", "3", "4"])
    }
}

/// The Remove Worktree… menu item (no key equivalent) is off unless a removable row is selected and no sheet is up
/// (which sheet is up is covered over every pair by OneSheetAtATimeTests).
final class RemoveCommandStateTests: XCTestCase {
    func testOnlyForARemovableSelectionWithNoSheetUp() {
        XCTAssertTrue(AppShortcuts.removeWorktreeEnabled(selectedRowRemovable: true, mayOpenSheet: true))
        XCTAssertFalse(
            AppShortcuts.removeWorktreeEnabled(selectedRowRemovable: false, mayOpenSheet: true),
            "no selection, or a missing or offline worktree")
        XCTAssertFalse(AppShortcuts.removeWorktreeEnabled(selectedRowRemovable: true, mayOpenSheet: false), "a sheet is up")
    }
}

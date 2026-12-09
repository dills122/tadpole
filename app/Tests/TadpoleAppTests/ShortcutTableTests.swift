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

/// The Remove Worktree… menu item (no key equivalent) is off unless a removable row is selected and no dialog is open.
final class RemoveCommandStateTests: XCTestCase {
    func enabled(removable: Bool = true, flow: Bool = false, cleanup: Bool = false, dialog: Bool = false) -> Bool {
        AppShortcuts.removeWorktreeEnabled(
            selectedRowRemovable: removable, removeFlowOpen: flow, cleanupSheetOpen: cleanup, repoDialogOpen: dialog)
    }

    func testOnlyForARemovableSelectionWithNoDialogOpen() {
        XCTAssertTrue(enabled())
        XCTAssertFalse(enabled(removable: false), "no selection, or a missing or offline worktree")
        XCTAssertFalse(enabled(flow: true))
        XCTAssertFalse(enabled(cleanup: true))
        XCTAssertFalse(enabled(dialog: true), "the Enroll or Pause dialog is open")
    }
}

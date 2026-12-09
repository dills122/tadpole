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
        XCTAssertEqual(try find(.removeWorktree).key, .delete)
        XCTAssertEqual(try find(.removeWorktree).modifiers, .command)
    }

    func testNoTwoCommandsShareAShortcutAndNoneIsForForceRemove() {
        let combos = AppShortcuts.all.map { "\($0.key.character)-\($0.modifiers.rawValue)" }
        XCTAssertEqual(Set(combos).count, combos.count, "\(combos)")
        XCTAssertFalse(AppShortcuts.all.contains { $0.title.lowercased().contains("force") }, "force remove has no shortcut")
    }

    func testTheRemoveShortcutOnlyOpensAReviewSoItsTitleSaysSo() throws {
        XCTAssertEqual(try find(.removeWorktree).title, "Remove Worktree…")
    }

    func testSectionShortcutsStayCmd1To4() {
        XCTAssertEqual(
            [MainSection.overview, .attention, .cleanup, .launcherCoverage].map(\.shortcut), ["1", "2", "3", "4"])
    }
}

/// Review of #329: a menu command bypasses the window's modal sheet, so Remove Worktree… is off whenever
/// any dialog is open.
final class RemoveCommandStateTests: XCTestCase {
    func testOnlyWithASelectionAndNoDialogOpen() {
        XCTAssertTrue(AppShortcuts.removeWorktreeEnabled(hasSelection: true, removeFlowOpen: false, cleanupSheetOpen: false, repoDialogOpen: false))
        XCTAssertFalse(AppShortcuts.removeWorktreeEnabled(hasSelection: false, removeFlowOpen: false, cleanupSheetOpen: false, repoDialogOpen: false))
        XCTAssertFalse(AppShortcuts.removeWorktreeEnabled(hasSelection: true, removeFlowOpen: true, cleanupSheetOpen: false, repoDialogOpen: false))
        XCTAssertFalse(AppShortcuts.removeWorktreeEnabled(hasSelection: true, removeFlowOpen: false, cleanupSheetOpen: true, repoDialogOpen: false))
        XCTAssertFalse(AppShortcuts.removeWorktreeEnabled(hasSelection: true, removeFlowOpen: false, cleanupSheetOpen: false, repoDialogOpen: true),
                       "the Enroll or Pause dialog is open")
    }
}

import SwiftUI

/// One keyboard shortcut of the window (docs/design/app-ui.md 4.8), as a value, so the menu commands are
/// built from one table and a test can read it. There is none for force remove, by design.
struct AppShortcut: Equatable {
    enum ID: String, CaseIterable {
        case settings, refresh, enroll, find, inspector, removeWorktree
    }

    let id: ID
    let title: String
    let key: KeyEquivalent
    let modifiers: EventModifiers
}

enum AppShortcuts {
    static let settings = AppShortcut(id: .settings, title: "Settings…", key: ",", modifiers: .command)
    static let refresh = AppShortcut(id: .refresh, title: "Refresh", key: "r", modifiers: .command)
    static let enroll = AppShortcut(id: .enroll, title: "Enroll Repository…", key: "e", modifiers: [.command, .shift])
    static let find = AppShortcut(id: .find, title: "Find Worktree", key: "f", modifiers: .command)
    static let inspector = AppShortcut(id: .inspector, title: "Show or Hide Inspector", key: "i", modifiers: [.command, .option])
    /// Opens the review sheet; it never deletes by itself.
    static let removeWorktree = AppShortcut(id: .removeWorktree, title: "Remove Worktree…", key: .delete, modifiers: .command)

    /// Remove Worktree… acts on a selected worktree and only when no dialog is open: a menu command is not
    /// stopped by the window's modal sheet, so each dialog is checked here.
    static func removeWorktreeEnabled(hasSelection: Bool, removeFlowOpen: Bool, cleanupSheetOpen: Bool, repoDialogOpen: Bool) -> Bool {
        hasSelection && !removeFlowOpen && !cleanupSheetOpen && !repoDialogOpen
    }

    static let all = [settings, refresh, enroll, find, inspector, removeWorktree]
}

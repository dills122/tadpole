import SwiftUI

/// One keyboard shortcut of the window (docs/design/app-ui.md 4.8), as a value, so the menu commands are
/// built from one table and a test can read it. There is none for force remove, by design.
struct AppShortcut: Equatable {
    enum ID: String, CaseIterable {
        case settings, refresh, enroll, find, inspector, sidebar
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
    /// The View menu's sidebar item. Its title changes with the state (`SidebarState.menuTitle`); the key is the standard one.
    static let sidebar = AppShortcut(id: .sidebar, title: "Show or Hide Sidebar", key: "s", modifiers: [.command, .control])
    /// The menu item "Remove Worktree…" has no key equivalent on purpose: removal is never one stray keypress
    /// away (a shortcut such as Cmd-Delete is also text editing). It opens the review sheet and is off unless the
    /// selected row can be removed from here and no dialog is open.
    static let removeWorktreeTitle = "Remove Worktree…"
    /// The menu item that opens the first-run setup again (item #347). No key equivalent: it is not something to
    /// do by a stray keypress, and the table above stays the list of shortcuts.
    static let setUpTitle = "Set Up Tadpole…"
    /// The app menu's About item. No key equivalent: the system's own About item has none either.
    static let aboutTitle = "About Tadpole"

    static func removeWorktreeEnabled(
        selectedRowRemovable: Bool, removeFlowOpen: Bool, cleanupSheetOpen: Bool, repoDialogOpen: Bool
    ) -> Bool {
        selectedRowRemovable && !removeFlowOpen && !cleanupSheetOpen && !repoDialogOpen
    }

    static let all = [settings, refresh, enroll, find, inspector, sidebar]
}

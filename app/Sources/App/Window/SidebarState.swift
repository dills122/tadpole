import Observation
import SwiftUI

/// Whether the main window's sidebar is shown. One value, so the View menu's Show Sidebar / Hide Sidebar item
/// (its title and its action) and the window's column stay in step, including when the person drags the sidebar shut.
@MainActor
@Observable
public final class SidebarState {
    public private(set) var isVisible = true

    public init() {}

    /// "Hide Sidebar" while it is shown, "Show Sidebar" while it is hidden.
    public var menuTitle: String { isVisible ? "Hide Sidebar" : "Show Sidebar" }

    /// What the window's split view is told, and how it reports a change back.
    public var columnVisibility: NavigationSplitViewVisibility {
        get { isVisible ? .all : .detailOnly }
        set { isVisible = newValue != .detailOnly }
    }

    static func animation(reduceMotion: Bool) -> Animation? { reduceMotion ? nil : .default }

    public func toggle() { isVisible.toggle() }
}

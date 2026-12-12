import Foundation
import TadpoleClient

/// The main window's sidebar items, in sidebar order (docs/design/app-ui.md 4.5, item UI-1).
/// The raw value is the id used in menus and tests.
public enum MainSection: String, CaseIterable, Identifiable, Sendable, Hashable {
    case overview
    case worktrees
    case space
    case cleanup
    case attention
    case launcherCoverage
    case settings

    public var id: String { rawValue }

    /// The sidebar, top to bottom.
    public static let sidebar: [MainSection] = allCases

    public var title: String {
        switch self {
        case .overview: return "Overview"
        case .worktrees: return "Worktrees"
        case .space: return "Space"
        case .cleanup: return "Cleanup"
        case .attention: return "Attention"
        case .launcherCoverage: return "Launchers"
        case .settings: return "Settings"
        }
    }

    /// SF Symbol. The sidebar draws it in the system accent colour (owner decision: no brand tint).
    public var symbol: String {
        switch self {
        case .overview: return "square.grid.2x2"
        case .worktrees: return "list.bullet.indent"
        case .space: return "internaldrive"
        case .cleanup: return "trash.slash"
        case .attention: return "exclamationmark.bubble"
        case .launcherCoverage: return "checkmark.shield"
        case .settings: return "gearshape"
        }
    }

    /// The key for Cmd+key (docs/design/app-ui.md 4.8): Cmd-1 to Cmd-4 and Cmd-comma.
    public var shortcut: Character? {
        switch self {
        case .overview: return "1"
        case .attention: return "2"
        case .cleanup: return "3"
        case .launcherCoverage: return "4"
        case .settings: return ","
        case .worktrees, .space: return nil
        }
    }

    /// Shows one repository's data, so it needs a repository chosen first.
    public var needsRepository: Bool {
        switch self {
        case .worktrees, .space, .cleanup: return true
        default: return false
        }
    }

    /// Where an attention item of this kind is explained. Until the grouped Attention screen
    /// (UI-8) every kind has a home that exists today.
    public static func forAttention(_ kind: AttentionKind) -> MainSection {
        switch kind {
        case .lowSpace: return .cleanup
        case .volumeOffline, .repoMoved: return .overview
        case .missedCoverage: return .launcherCoverage
        case .daemonTrouble: return .settings
        case .unrecognized: return .attention
        }
    }
}

/// How many groups of attention items need a look: one per kind and repository (or volume
/// for the disk kinds). Seven `missed_coverage` items in one repository are one group.
public enum AttentionGroups {
    public static func count(_ items: [AttentionItem]) -> Int {
        // A kind this app has not heard of has no line on the Attention page, so it is not counted (ADR-1.2).
        Set(items.filter { !$0.kind.isUnrecognized }.map { item -> String in
            switch item.kind {
            case .lowSpace, .volumeOffline: return "\(item.kind.rawValue):\(item.volumeId ?? "")"
            default: return "\(item.kind.rawValue):\(item.repoId ?? "")"
            }
        }).count
    }
}

/// Sizes of the main window, from docs/design/app-ui.md 4.2 [PROPOSED; adjust after a real-Mac look].
public enum MainWindowMetrics {
    public static let windowID = "main"
    public static let defaultWidth: CGFloat = 1100
    public static let defaultHeight: CGFloat = 680
    public static let minWidth: CGFloat = 860
    public static let minHeight: CGFloat = 540
    public static let sidebarMin: CGFloat = 180
    public static let sidebarIdeal: CGFloat = 210
    public static let sidebarMax: CGFloat = 280
}

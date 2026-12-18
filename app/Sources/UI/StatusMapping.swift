import Foundation
import TadpoleClient

/// How strongly a status draws the eye. The colour is the system colour named in
/// docs/design/app-ui.md 4.4; it is never the only cue (words always, a symbol for any colour).
public enum StatusTone: Sendable, Equatable {
    /// green
    case good
    /// orange
    case caution
    /// red
    case critical
    /// the system accent colour
    case accent
    /// secondary
    case neutral
}

/// Chips are for what needs a look. Healthy and neutral states are plain text.
public enum StatusStyle: Sendable, Equatable { case chip, plain }

/// Words, symbol, colour and presentation for one fact the daemon reports.
public struct StatusDescriptor: Equatable, Sendable {
    public let words: String
    /// SF Symbol name, nil when the words stand alone.
    public let symbol: String?
    public let tone: StatusTone
    public let style: StatusStyle
    /// A tooltip. Not part of the VoiceOver label.
    public let help: String?

    /// VoiceOver reads the words; the symbol is hidden from it.
    public var accessibilityLabel: String { words }

    public init(_ words: String, symbol: String? = nil, tone: StatusTone = .neutral,
                style: StatusStyle = .plain, help: String? = nil) {
        self.words = words
        self.symbol = symbol
        self.tone = tone
        self.style = style
        self.help = help
    }
}

/// The chip vocabulary, docs/design/app-ui.md 4.4, one function per daemon enum. Pure: the same
/// input always gives the same words. The wording rule stays: only `managed` is worded as covered
/// and nothing says "protected".
public enum StatusMapping {
    private static let unknownSymbol = "questionmark.circle"

    public static func coverage(_ state: CoverageState, kind: WorktreeKind = .linked,
                                pendingReason: PendingReason? = nil) -> StatusDescriptor {
        switch state {
        case .managed: return .init("Covered", symbol: "checkmark.circle", tone: .good)
        case .pending: return .init("Checking", symbol: "clock", help: pendingText(pendingReason))
        case .missed: return .init("Not covered", symbol: "exclamationmark.triangle", tone: .caution, style: .chip)
        case .unmanaged:
            return kind == .main
                ? .init("Main checkout", symbol: "folder")
                : .init("Outside Tadpole", symbol: "minus.circle")
        // A state this app has not heard of (ADR-1.2) is worded as the service's own "cannot tell": never as covered.
        case .unknown, .unrecognized: return .init("Unknown", symbol: unknownSymbol)
        }
    }

    public static func localChanges(_ state: ChangeState) -> StatusDescriptor {
        switch state {
        case .clean: return .init("Clean", symbol: "checkmark.circle", help: "No uncommitted changes.")
        case .changes:
            return .init("Has changes", symbol: "pencil.circle", tone: .caution, style: .chip,
                         help: "Files changed or added here that are not committed.")
        case .unknown:
            return .init("Can't tell", symbol: unknownSymbol, help: "Tadpole could not check this worktree for uncommitted changes.")
        }
    }

    public static func cleanup(_ group: CleanupGroup) -> StatusDescriptor {
        switch group {
        case .current: return .init("Current")
        case .needsReview: return .init("Needs review", symbol: "eye", tone: .caution, style: .chip)
        case .readyToRemove: return .init("Ready to remove", symbol: "trash.circle", tone: .accent, style: .chip)
        }
    }

    /// nil for a folder that is present: nothing to show.
    public static func presence(_ presence: Presence) -> StatusDescriptor? {
        switch presence {
        case .present: return nil
        case .missing: return .init("Folder missing", symbol: "xmark.octagon", tone: .critical, style: .chip)
        case .volumeOffline: return diskOffline
        case .unknown: return .init("Unknown", symbol: unknownSymbol)
        }
    }

    public static func protection(_ protection: Protection) -> StatusDescriptor {
        switch protection {
        case .main: return .init("Main checkout", symbol: "lock.fill")
        case .locked: return .init("Locked", symbol: "lock.fill")
        }
    }

    /// `target` is the daemon's merge target name ("main" when it did not say).
    public static func merge(_ state: MergeState, target: String? = nil) -> StatusDescriptor {
        switch state {
        case .included: return .init("In \(target ?? "main")", symbol: "checkmark")
        case .notConfirmed:
            return .init("Not confirmed", help: "Tadpole cannot confirm this branch is in the target. "
                + "A squash or rebase merge can leave a branch looking unmerged even though its work is there.")
        case .unknown: return .init("Merge unknown", symbol: unknownSymbol)
        }
    }

    /// `idleDays` is the service's `inactive_days`. With `active` it means "last used that long ago, still inside the
    /// inactivity period", which is not "Active now" (issue #740).
    public static func activity(_ state: ActivityState, idleDays: Int? = nil) -> StatusDescriptor {
        switch state {
        case .active:
            guard let d = idleDays else { return .init("Active now") }
            return .init(d == 0 ? "Last active today" : d == 1 ? "Last active yesterday" : "Last active \(d) days ago")
        case .idle:
            guard let d = idleDays else { return .init("Idle") }
            return .init("Idle \(d) \(d == 1 ? "day" : "days")")
        case .unknown: return .init("Activity unknown", symbol: unknownSymbol)
        }
    }

    /// The facts about a repository that need a look. Empty for a healthy one. A moved or offline
    /// repository comes before a paused one.
    public static func repository(management: Management, availability: Availability) -> [StatusDescriptor] {
        var out: [StatusDescriptor] = []
        switch availability {
        case .available: break
        case .moved:
            out.append(.init("Moved", symbol: "arrow.triangle.turn.up.right.circle", tone: .caution, style: .chip))
        case .volumeOffline: out.append(diskOffline)
        case .unknown: out.append(.init("Unknown", symbol: unknownSymbol))
        }
        if management == .paused {
            out.append(.init("Paused", symbol: "pause.circle", tone: .caution, style: .chip))
        }
        return out
    }

    private static let diskOffline = StatusDescriptor(
        "Disk offline", symbol: "externaldrive.badge.xmark", tone: .caution, style: .chip)

    /// Why a worktree is still pending, in one sentence. One copy: `CoverageExplanation` uses it too.
    package static func pendingText(_ reason: PendingReason?) -> String {
        switch reason {
        case .busyProcess?: return "A program is still using it, so Tadpole is waiting. Not covered yet."
        case .recentChange?: return "It changed a moment ago, so Tadpole is waiting. Not covered yet."
        case .awaitingSettle?: return "Tadpole is waiting for it to settle. Not covered yet."
        case .permissionUnknown?: return "Tadpole is not sure it may look at it. Not covered yet."
        case nil, .unrecognized?: return "Tadpole is still checking. Not covered yet."
        }
    }
}

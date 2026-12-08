import Foundation
import TreepoolClient
import TreepoolRepos
import TreepoolUI

/// What a worktree's space column says. A worktree the daemon has not measured yet (the first look
/// is capped at one second, so a cold cache returns zeros) is "Measuring…", never `0 B` and never a
/// blank (issue #260; `WorktreesPresentation.isUnmeasured` is the rule, alpha gap 3).
public enum SpaceDisplay: Equatable, Sendable {
    case measured(privateBytes: Int, sharedBytes: Int, reclaimableBytes: Int, unmeasurableFiles: Int)
    /// All zeros and no files that could not be measured: not measured yet.
    case measuring
    /// All zeros, but some files could not be measured: the daemon looked and could not tell.
    case notMeasured(files: Int)

    public static func make(_ s: WorktreeSpace) -> SpaceDisplay {
        if WorktreesPresentation.isUnmeasured(s) {
            return s.unmeasurable.files > 0 ? .notMeasured(files: s.unmeasurable.files) : .measuring
        }
        return .measured(
            privateBytes: s.privateBytes, sharedBytes: s.sharedBytes, reclaimableBytes: s.estimatedReclaimableBytes,
            unmeasurableFiles: s.unmeasurable.files)
    }

    public static let measuringWords = "Measuring…"

    /// The private size for the space column. Never blank, never "0 B" for a worktree not measured.
    public var cellText: String {
        switch self {
        case .measured(let p, _, _, _): return ByteFormat.string(p)
        case .measuring: return Self.measuringWords
        case .notMeasured: return "Not measured"
        }
    }

    public var reclaimableText: String {
        switch self {
        case .measured(_, _, let r, _): return r > 0 ? ByteFormat.string(r) : "None"
        case .measuring: return Self.measuringWords
        case .notMeasured: return "Not measured"
        }
    }

    /// Still waiting for the daemon's first measurement: the model asks again until it arrives.
    public var isMeasuring: Bool { self == .measuring }

    public var privateBytes: Int? {
        if case .measured(let p, _, _, _) = self { return p }
        return nil
    }

    public var reclaimableBytes: Int? {
        if case .measured(_, _, let r, _) = self { return r }
        return nil
    }
}

/// One row of the worktrees table: the daemon's facts for a worktree with the words and sort keys the
/// table needs. A pure function of one `Worktree`; no view and no model in it.
public struct WorktreeTableRow: Equatable, Identifiable, Sendable {
    public let id: String
    /// The branch, or for a detached HEAD the folder's name (issue #261: the row says which worktree it is).
    public let title: String
    /// "detached 4f2a91c" for a detached HEAD, otherwise nil.
    public let detachedNote: String?
    public let branch: String?
    public let path: String
    /// The path with the home directory as `~`, for display.
    public let shortPath: String
    public let head: String
    public let shortHead: String
    public let kind: WorktreeKind
    public let protections: [Protection]
    public let presence: Presence
    public let coverage: Coverage
    public let changes: ChangeState
    public let cleanup: CleanupGroup
    public let merge: MergeStatus
    public let activity: Activity
    public let lastActive: Date?
    public let space: SpaceDisplay
    /// The words and details the inspector shows (`WorktreesPresentation.Detail`, unchanged).
    public let details: [WorktreesPresentation.Detail]

    public var isProtected: Bool { !protections.isEmpty }
    public var isMainCheckout: Bool { kind == .main }

    /// Why Remove is unavailable from here, or nil. Missing and offline folders cannot be removed
    /// (docs/design/app-ui.md 4.6.3); everything else goes to the review sheet, which decides.
    public var removeBlockedReason: String? {
        switch presence {
        case .missing: return "The folder is missing, so there is nothing to remove here."
        case .volumeOffline: return "The disk is offline. Reconnect it to remove this worktree."
        case .present, .unknown: return nil
        }
    }

    /// Dimmed in the table: the folder is not there or not reachable.
    public var isDimmed: Bool { presence == .missing || presence == .volumeOffline }

    /// What VoiceOver reads for the name cell: what only that cell says. The coverage, changes,
    /// cleanup and space columns read their own words.
    public var spokenName: String {
        var parts = [title]
        if let detachedNote { parts.append(detachedNote) }
        parts.append(kind == .main ? "primary" : "linked")
        if isProtected { parts.append("Protected") }
        if let presence = StatusMapping.presence(presence) { parts.append(presence.accessibilityLabel) }
        return parts.joined(separator: ", ")
    }

    /// Lower-cased text the search box matches: branch, folder name, path and short sha.
    public var searchText: String {
        [branch, title, path, shortHead].compactMap { $0 }.joined(separator: "\n").lowercased()
    }

    public static func make(_ w: Worktree, home: String = NSHomeDirectory()) -> WorktreeTableRow {
        let short = String(w.head.prefix(7))
        let folder = URL(fileURLWithPath: w.path).lastPathComponent
        let presentation = WorktreesPresentation.make(worktrees: [w]).rows[0]
        return WorktreeTableRow(
            id: w.id,
            title: w.branch ?? (folder.isEmpty ? w.path : folder),
            detachedNote: w.branch == nil ? "detached \(short)" : nil,
            branch: w.branch, path: w.path, shortPath: Self.shorten(w.path, home: home),
            head: w.head, shortHead: short, kind: w.kind, protections: w.protections, presence: w.presence,
            coverage: w.coverage, changes: w.localChanges.state, cleanup: w.cleanup.group, merge: w.merge,
            activity: w.activity, lastActive: Self.date(w.activity.lastObserved), space: .make(w.space),
            details: presentation.details)
    }

    /// `/Users/me/repos/x` as `~/repos/x`.
    static func shorten(_ path: String, home: String) -> String {
        guard !home.isEmpty, home != "/" else { return path }
        if path == home { return "~" }
        if path.hasPrefix(home + "/") { return "~" + path.dropFirst(home.count) }
        return path
    }

    static func date(_ iso: String?) -> Date? {
        guard let iso else { return nil }
        let parser = ISO8601DateFormatter()
        parser.formatOptions = [.withInternetDateTime]
        if let d = parser.date(from: iso) { return d }
        parser.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return parser.date(from: iso)
    }
}

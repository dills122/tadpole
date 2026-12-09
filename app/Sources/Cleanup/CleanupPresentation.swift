import Foundation
import TadpoleClient
import TadpoleRepos

/// What the cleanup screen shows for `cleanup.candidates`. Display only: the daemon
/// decides which group a worktree is in, whether it is selectable and what it would free.
/// This type words those answers and adds no numbers of its own: an estimate for a
/// selection comes from a preview (`cleanup.remove` with `dry_run`), because bytes shared
/// only by the selected worktrees are freed together and a sum of per-row estimates is wrong.
public struct CleanupPresentation: Equatable, Sendable {
    public struct Row: Equatable, Sendable, Identifiable {
        public let id: String
        public let title: String
        public let path: String
        /// "idle beyond threshold, integration not confirmed".
        public let reasonsText: String
        /// "about 48.0 MB (estimate)", or "space not measured".
        public let reclaimText: String
        public let selectable: Bool
        public let isSelected: Bool
        /// Set when the daemon does not allow selecting this worktree.
        public let selectionNote: String?
    }

    public struct Group: Equatable, Sendable, Identifiable {
        public let group: CleanupGroup
        public let title: String
        public let rows: [Row]
        public var id: String { group.rawValue }
    }

    public let groups: [Group]
    public let totalText: String
    public let selectionText: String
    public let canReview: Bool
    public let emptyText: String
    /// Current worktrees the list leaves out until "Show current" is on.
    public let hiddenCurrentCount: Int

    /// The toolbar's summary beside "Review removal…": a count, never a size. What a selection would
    /// free comes from the preview (a sum of per-row estimates is wrong), so it is not guessed here.
    public var toolbarSummary: String { selectionText }

    /// "Flag after 14 days idle": the label of the per-repository stepper.
    public static func idleText(days: Int) -> String { "Flag after \(days) day\(days == 1 ? "" : "s") idle" }

    public static func showCurrentTitle(hidden: Int) -> String {
        hidden > 0 ? "Show current (\(hidden))" : "Show current"
    }

    public static let empty = CleanupPresentation(
        groups: [], totalText: "All candidates together: no estimate", selectionText: "Nothing selected",
        canReview: false, emptyText: "No cleanup candidates", hiddenCurrentCount: 0)

    /// Only the "Ready to remove" group, for the menu bar window. The service-wide total
    /// covers groups that are not shown, so it is replaced by a pointer to the preview.
    public var readyOnly: CleanupPresentation {
        CleanupPresentation(
            groups: groups.filter { $0.group == .readyToRemove },
            totalText: "Select worktrees and review for a combined estimate.",
            selectionText: selectionText, canReview: canReview, emptyText: "No worktrees are ready to remove",
            hiddenCurrentCount: hiddenCurrentCount)
    }

    public static let estimateNotice =
        "Sizes here are estimates. The real amount freed is measured after removal and can differ."

    public static func make(
        _ c: CandidatesResult, selection: Set<String>, showCurrent: Bool = false
    ) -> CleanupPresentation {
        let order: [(CleanupGroup, String)] = [
            (.readyToRemove, "Ready to remove"), (.needsReview, "Needs review"), (.current, "Current"),
        ]
        let groups = order.compactMap { g, title -> Group? in
            if g == .current, !showCurrent { return nil }
            let rows = c.candidates.filter { $0.worktree.cleanup.group == g }.map { row($0, selection) }
            return rows.isEmpty ? nil : Group(group: g, title: title, rows: rows)
        }
        let total = c.combinedEstimateBytes > 0
            ? "All candidates together: about \(ByteFormat.string(c.combinedEstimateBytes)) (estimate from the service)"
            : "All candidates together: no estimate"
        let hidden = showCurrent ? 0 : c.candidates.filter { $0.worktree.cleanup.group == .current }.count
        let empty = hidden > 0
            ? "Nothing is ready to remove or needs review. \(hidden) current worktree\(hidden == 1 ? " is" : "s are") hidden."
            : "No cleanup candidates"
        return CleanupPresentation(
            groups: groups, totalText: total,
            selectionText: selection.isEmpty ? "Nothing selected" : "\(selection.count) selected",
            canReview: !selection.isEmpty, emptyText: empty, hiddenCurrentCount: hidden)
    }

    private static func row(_ c: CleanupCandidate, _ selection: Set<String>) -> Row {
        let w = c.worktree
        let s = w.space
        let unmeasured = s.sharedBytes == 0 && s.privateBytes == 0 && s.estimatedReclaimableBytes == 0
        return Row(
            id: w.id,
            title: w.branch ?? "detached at \(w.head.prefix(7))",
            path: w.path,
            reasonsText: w.cleanup.reasons.map(reasonLabel).joined(separator: ", "),
            reclaimText: unmeasured
                ? "space not measured" : "about \(ByteFormat.string(s.estimatedReclaimableBytes)) (estimate)",
            selectable: c.selectable,
            isSelected: c.selectable && selection.contains(w.id),
            selectionNote: c.selectable ? nil : "Cannot be selected here")
    }

    static func reasonLabel(_ r: CleanupReason) -> String {
        switch r {
        case .recentlyActive: return "recently active"
        case .idleBeyondThreshold: return "idle beyond threshold"
        case .integrationConfirmed: return "integration confirmed"
        case .integrationUnconfirmed: return "integration not confirmed"
        case .integrationUnknown: return "integration unknown"
        case .localData: return "local data"
        case .commitsAtRisk: return "commits at risk"
        case .activityUnknown: return "activity unknown"
        case .busy: return "busy"
        case .unavailable: return "unavailable"
        case .newBranchAtOldCommit: return "new branch at an old commit"
        case .protected: return "protected"
        }
    }
}

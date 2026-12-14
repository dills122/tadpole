import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleUI

/// A column of the cleanup table the list can be ordered by.
public enum CleanupColumn: Equatable, Sendable {
    case worktree, branch, size, lastActive, state
}

/// How the rows of each group are ordered. Oldest activity first by default: the worktrees most likely to be
/// removable are on top. The groups themselves (Ready to remove, Needs review, Current) stay in their order.
public struct CleanupSort: Equatable, Sendable {
    public var column: CleanupColumn
    public var ascending: Bool
    public init(_ column: CleanupColumn = .lastActive, ascending: Bool = true) {
        self.column = column
        self.ascending = ascending
    }
}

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
        /// The worktree's folder name, in bold in the Worktree column.
        public let folder: String
        public let branchText: String
        /// The worktree's own size, in plain words ("1.2 GB", "Measuring…", "Unknown").
        public let sizeText: String
        public let sizeHelp: String
        public let sizeBytes: Int?
        /// "3 days ago", with the date in `lastActiveHelp`.
        public let lastActiveText: String
        public let lastActiveHelp: String
        public let lastActiveDate: Date?
        /// The service's activity facts, so the cell can word the age at the time it is drawn (issue #526 F7).
        public let activity: Activity
        /// False when the list may be out of date: then the row never says "Active now".
        public let activityIsCurrent: Bool
        /// The Last active words at `now`, for a view that ticks.
        public func lastActive(now: Date) -> PlainWords.LastActive {
            PlainWords.lastActive(activity, now: now, current: activityIsCurrent)
        }
        /// Clean, Has changes or Can't tell: words and a symbol.
        public let state: StatusDescriptor
        /// One plain line: "Merged into main, clean, idle 21 days".
        public let why: String
        /// The raw evidence words the service gave, for the Details line only: "idle beyond threshold, integration confirmed".
        public let reasonsText: String
        /// "about 48.0 MB (estimate)", or "unknown". Shown under Details.
        public let reclaimText: String
        public var detailsText: String { "Evidence: \(reasonsText). Removing it should free \(reclaimText)." }
        public let selectable: Bool
        /// Whether the checkbox is on. Read from the selection, not kept in the row, so a checkbox changes one row
        /// and never rebuilds the others (issue #680). A row that cannot be selected is never checked.
        public func isSelected(in selection: Set<String>) -> Bool { selectable && selection.contains(id) }
        /// Set when the service does not allow selecting this worktree: a short reason in plain words.
        public let selectionNote: String?
        /// What VoiceOver adds to a dimmed checkbox, so it says why it cannot be selected. Nil when it can be.
        public var checkboxHint: String? { selectionNote.map { "Cannot be selected: \($0)" } }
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

    /// The selection summary beside "Review removal…": a count, never a size. What a selection would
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

    /// Shown while the list is the one from the last time you looked (docs: issue #327). Selection is off.
    public static let fromLastTimeText =
        "This is the list from the last time you looked. Refreshing… You can select worktrees once it is up to date."
    public static let fromLastTimeFailedText =
        "This is the list from the last time you looked, and it could not be refreshed, so it may be out of date. Selecting is off."

    public static let estimateNotice =
        "Sizes here are estimates. The real amount freed is measured after removal and can differ."

    /// `measuring` is true while the app is still asking the service for sizes it has not measured yet.
    /// `current` is false when the list may be out of date (a seed, or a failed refresh).
    public static func make(
        _ c: CandidatesResult, selection: Set<String>, showCurrent: Bool = false,
        sort: CleanupSort = CleanupSort(), measuring: Bool = false, selectionOff: Bool = false, current: Bool = true
    ) -> CleanupPresentation {
        let order: [(CleanupGroup, String)] = [
            (.readyToRemove, "Ready to remove"), (.needsReview, "Needs review"), (.current, "Current"),
        ]
        let groups = order.compactMap { g, title -> Group? in
            if g == .current, !showCurrent { return nil }
            let rows = ordered(c.candidates.filter { $0.worktree.cleanup.group == g }.map { row($0, selection, measuring, selectionOff, current) }, sort)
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
            groups: groups, totalText: total, selectionText: selectionText(selection),
            canReview: !selection.isEmpty, emptyText: empty, hiddenCurrentCount: hidden)
    }

    static func selectionText(_ selection: Set<String>) -> String {
        selection.isEmpty ? "Nothing selected" : "\(selection.count) selected"
    }

    /// The same rows with a new selection: only the count and the review button change. A checkbox uses this
    /// instead of `make`, so one click does not word every row again (issue #680).
    public func with(selection: Set<String>) -> CleanupPresentation {
        CleanupPresentation(
            groups: groups, totalText: totalText, selectionText: Self.selectionText(selection),
            canReview: !selection.isEmpty, emptyText: emptyText, hiddenCurrentCount: hiddenCurrentCount)
    }

    /// Orders one group. A missing key (unknown size, unknown date) goes last whichever way the column runs, and
    /// ties keep the service's order.
    static func ordered(_ rows: [Row], _ sort: CleanupSort) -> [Row] {
        func number(_ r: Row) -> Double? {
            switch sort.column {
            case .size: return r.sizeBytes.map(Double.init)
            case .lastActive: return r.lastActiveDate.map { $0.timeIntervalSince1970 }
            default: return nil
            }
        }
        func text(_ r: Row) -> String? {
            switch sort.column {
            case .worktree: return r.folder
            case .branch: return r.branchText
            case .state: return r.state.words
            default: return nil
            }
        }
        return rows.enumerated().sorted { a, b in
            if let x = number(a.element), let y = number(b.element) {
                if x != y { return sort.ascending ? x < y : x > y }
            } else if number(a.element) == nil, number(b.element) != nil {
                return false
            } else if number(a.element) != nil, number(b.element) == nil {
                return true
            }
            if let x = text(a.element), let y = text(b.element), x != y {
                let less = x.localizedStandardCompare(y) == .orderedAscending
                return sort.ascending ? less : !less
            }
            return a.offset < b.offset
        }.map(\.element)
    }

    private static func row(
        _ c: CleanupCandidate, _ selection: Set<String>, _ measuring: Bool, _ selectionOff: Bool, _ current: Bool
    ) -> Row {
        let w = c.worktree
        let s = w.space
        let size = PlainWords.size(s, measuring: measuring)
        let last = PlainWords.lastActive(w.activity, current: current)
        let folder = PlainWords.folderName(w.path)
        return Row(
            id: w.id,
            title: w.branch ?? "detached at \(w.head.prefix(7))",
            path: w.path,
            folder: folder,
            branchText: w.branch ?? "detached \(w.head.prefix(7))",
            sizeText: size.text, sizeHelp: size.help, sizeBytes: size.bytes,
            lastActiveText: last.text, lastActiveHelp: last.help, lastActiveDate: last.date,
            activity: w.activity, activityIsCurrent: current,
            state: StatusMapping.localChanges(w.localChanges.state),
            why: why(w),
            reasonsText: w.cleanup.reasons.map { reasonLabel($0, mergeTarget: w.merge.target) }.joined(separator: ", "),
            reclaimText: PlainWords.isUnmeasured(s) ? (measuring && s.unmeasurable.files == 0 ? PlainWords.measuringWords : "unknown") : "about \(ByteFormat.string(s.estimatedReclaimableBytes)) (estimate)",
            selectable: c.selectable && !selectionOff,
            selectionNote: c.selectable ? nil : blockedReason(w))
    }

    // MARK: Plain words for a row

    /// "main" from "origin/main"; the service's name for the branch merges are checked against.
    private static func target(_ w: Worktree) -> String {
        let t = w.merge.target ?? "main"
        return t.hasPrefix("origin/") ? String(t.dropFirst("origin/".count)) : t
    }

    /// One line from the facts: whether it is merged, whether it has uncommitted changes, how long it has been idle.
    static func why(_ w: Worktree) -> String {
        var parts: [String] = []
        switch w.merge.state {
        case .included: parts.append("Merged into \(target(w))")
        case .notConfirmed: parts.append("Merge not confirmed against \(target(w))")
        case .unknown: parts.append("Can't tell if it is merged")
        }
        switch w.localChanges.state {
        case .clean: parts.append("clean")
        case .changes: parts.append("has uncommitted changes")
        case .unknown: break
        }
        if w.cleanup.reasons.contains(.recentlyActive) {
            parts.append("used recently")
        } else if let d = w.activity.inactiveDays {
            parts.append("idle \(d) day\(d == 1 ? "" : "s")")
        }
        return parts.joined(separator: ", ")
    }

    /// Why a worktree cannot be selected, in a few plain words: at most two reasons, the most important first.
    /// What can be selected is the service's decision; this only says why it said no.
    static func blockedReason(_ w: Worktree) -> String {
        let r = w.cleanup.reasons
        var out: [String] = []
        if w.protections.contains(.main) || w.kind == .main { out.append("Main checkout") }
        else if w.protections.contains(.locked) || r.contains(.protected) { out.append("Locked") }
        if r.contains(.busy) { out.append("A program is using it") }
        if r.contains(.localData) || w.localChanges.state == .changes { out.append("Has uncommitted changes") }
        if r.contains(.commitsAtRisk) { out.append("Has commits that exist nowhere else") }
        if r.contains(.recentlyActive) { out.append("Used recently") }
        if r.contains(.integrationUnconfirmed) { out.append("Merge not confirmed against \(target(w))") }
        if r.contains(.integrationUnknown) { out.append("Can't tell if it is merged") }
        if r.contains(.activityUnknown) { out.append("Can't tell when it was last used") }
        if r.contains(.unavailable) { out.append("Its folder cannot be reached") }
        if r.contains(.newBranchAtOldCommit) { out.append("New branch with no work of its own yet") }
        guard !out.isEmpty else { return "Not ready to remove" }
        let first = out.prefix(2).map { $0 }
        return ([first[0]] + first.dropFirst().map { $0.prefix(1).lowercased() + $0.dropFirst() }).joined(separator: ", ")
    }

    /// `mergeTarget` is the service's full name for the branch the worktree was checked against ("origin/main"),
    /// the same text the Worktrees screen shows. Without one the label says only "not confirmed".
    static func reasonLabel(_ r: CleanupReason, mergeTarget: String? = nil) -> String {
        switch r {
        case .recentlyActive: return "recently active"
        case .idleBeyondThreshold: return "idle beyond threshold"
        case .integrationConfirmed: return "integration confirmed"
        case .integrationUnconfirmed:
            return mergeTarget.map { "integration not confirmed against \($0)" } ?? "integration not confirmed"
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

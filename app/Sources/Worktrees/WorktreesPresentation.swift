import Foundation
import TadpoleClient
import TadpoleRepos

/// What the repository view shows for `worktrees.list`: a compact row per registered
/// worktree (the primary checkout, linked, detached and unmanaged ones included) and
/// detail lines to expand. Display only. Coverage, merge, activity, cleanup group and
/// space are the daemon's answers; this type words them and decides nothing.
public struct WorktreesPresentation: Equatable, Sendable {
    public struct Detail: Equatable, Sendable {
        public let label: String
        public let value: String
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public let id: String
        /// Branch name, or "detached at <short head>".
        public let title: String
        /// "primary" for the main checkout, otherwise "linked".
        public let kindLabel: String
        /// "managed", "pending (busy process)", "missed", "unmanaged" or "coverage unknown".
        public let coverageText: String
        /// "clean", "changes" or "changes unknown".
        public let changesText: String
        /// "current", "needs review" or "ready to remove".
        public let cleanupText: String
        /// "48.0 MB reclaimable", only when the daemon estimates more than zero.
        public let reclaimText: String?
        /// "2.4 GB private, 2.1 GB shared", or "space unknown" when the daemon has not measured it.
        public let spaceText: String
        /// Set when the directory is not plainly present: "missing", "volume offline", "presence unknown".
        public let presenceNote: String?
        public let isMissed: Bool
        // The daemon's own values, for the status chips (docs/design/app-ui.md 4.4). Words above
        // stay as they were; these only let a view colour and symbol them.
        public let coverageState: CoverageState
        public let pendingReason: PendingReason?
        public let kind: WorktreeKind
        public let changesState: ChangeState
        public let cleanupGroup: CleanupGroup
        public let presence: Presence
        /// The one size line of a row: the reclaimable amount stands in for the private amount when
        /// they are the same number, so no size is shown twice. "space not measured" words are the
        /// same as `spaceText`.
        public let sizeText: String
        /// The daemon marks it protected (main or locked).
        public let isProtected: Bool
        public let details: [Detail]
    }

    public let rows: [Row]

    public static let empty = WorktreesPresentation(rows: [])

    public static func make(worktrees: [Worktree]) -> WorktreesPresentation {
        WorktreesPresentation(rows: worktrees.map(row))
    }

    // MARK: Rows

    static func row(_ w: Worktree) -> Row {
        let reclaim = w.space.estimatedReclaimableBytes
        return Row(
            id: w.id,
            title: w.branch ?? "detached at \(w.head.prefix(7))",
            kindLabel: w.kind == .main ? "primary" : "linked",
            coverageText: coverageRowText(w.coverage),
            changesText: changesRowText(w.localChanges.state),
            cleanupText: groupLabel(w.cleanup.group),
            reclaimText: reclaim > 0 ? "\(ByteFormat.string(reclaim)) reclaimable" : nil,
            spaceText: spaceSummary(w.space),
            presenceNote: presenceNote(w.presence),
            isMissed: w.coverage.state == .missed,
            coverageState: w.coverage.state, pendingReason: w.coverage.reason, kind: w.kind,
            changesState: w.localChanges.state, cleanupGroup: w.cleanup.group, presence: w.presence,
            sizeText: sizeLine(w.space),
            isProtected: !w.protections.isEmpty,
            details: details(w))
    }

    private static func details(_ w: Worktree) -> [Detail] {
        var out = [
            Detail(label: "path", value: w.path),
            Detail(label: "branch", value: w.branch ?? "none (detached)"),
            Detail(label: "head", value: w.head),
            Detail(label: "coverage", value: coverageDetail(w.coverage)),
            Detail(label: "local changes", value: changesDetail(w.localChanges)),
            Detail(label: "merge", value: mergeDetail(w.merge)),
            Detail(label: "activity", value: activityDetail(w.activity)),
        ]
        if !w.protections.isEmpty {
            out.append(Detail(label: "protected", value: w.protections.map(\.rawValue).joined(separator: ", ")))
        }
        out.append(Detail(
            label: "cleanup",
            value: groupLabel(w.cleanup.group) + ": " + w.cleanup.reasons.map(reasonLabel).joined(separator: ", ")))
        out.append(Detail(label: "space", value: spaceDetail(w.space)))
        return out
    }

    /// The one place that words the space numbers. A daemon that has not measured a
    /// worktree sends 0 for the three byte fields and no unmeasurable files
    /// (docs/gates/evidence/2.2b.md section 3), which means "not measured", not "no
    /// bytes". All three 0 with no unmeasurable files is therefore shown as unknown, never
    /// as "0 B". One zero beside non-zero numbers is a real answer (a primary checkout
    /// shares nothing) and is shown. Files the daemon could not measure (`unmeasurable`)
    /// are counted in words and never added to the byte numbers.
    static func isUnmeasured(_ s: WorktreeSpace) -> Bool {
        s.sharedBytes == 0 && s.privateBytes == 0 && s.estimatedReclaimableBytes == 0
    }

    private static func files(_ n: Int) -> String { "\(n) file\(n == 1 ? "" : "s")" }

    static func spaceSummary(_ s: WorktreeSpace) -> String {
        let n = s.unmeasurable.files
        if isUnmeasured(s) { return n > 0 ? "space not measured (\(files(n)))" : "space unknown" }
        let measured = "\(ByteFormat.string(s.privateBytes)) private, \(ByteFormat.string(s.sharedBytes)) shared"
        return n > 0 ? measured + ", \(files(n)) not measured" : measured
    }

    /// One size line for a row. Measured space with something reclaimable leads with the
    /// reclaimable amount and names the private amount only when it differs; a worktree that was
    /// not measured keeps the `spaceSummary` words.
    static func sizeLine(_ s: WorktreeSpace) -> String {
        let reclaim = s.estimatedReclaimableBytes
        guard !isUnmeasured(s), reclaim > 0 else { return spaceSummary(s) }
        var parts = ["\(ByteFormat.string(reclaim)) reclaimable"]
        if ByteFormat.string(s.privateBytes) != ByteFormat.string(reclaim) {
            parts.append("\(ByteFormat.string(s.privateBytes)) private")
        }
        parts.append("\(ByteFormat.string(s.sharedBytes)) shared")
        let n = s.unmeasurable.files
        if n > 0 { parts.append("\(files(n)) not measured") }
        return parts.joined(separator: ", ")
    }

    static func spaceDetail(_ s: WorktreeSpace) -> String {
        let n = s.unmeasurable.files
        // A bound of 0 beside files that could not be measured is no figure: leave it out.
        let bound = s.unmeasurable.allocatedUpperBoundBytes > 0
            ? " (at most \(ByteFormat.string(s.unmeasurable.allocatedUpperBoundBytes)) allocated, not counted above)"
            : ""
        let missing = n > 0 ? "\(files(n)) could not be measured" + bound : nil
        if isUnmeasured(s) {
            return missing.map { "not measured: " + $0 } ?? "unknown (not measured yet)"
        }
        let measured = "shared \(ByteFormat.string(s.sharedBytes)), private \(ByteFormat.string(s.privateBytes)), "
            + "reclaimable \(ByteFormat.string(s.estimatedReclaimableBytes))"
        return missing.map { measured + "; " + $0 } ?? measured
    }

    // MARK: Wording

    private static func coverageName(_ s: CoverageState) -> String {
        switch s {
        case .managed: return "managed"
        case .pending: return "pending"
        case .missed: return "missed"
        case .unmanaged: return "unmanaged"
        case .unknown, .unrecognized: return "coverage unknown"
        }
    }

    private static func coverageRowText(_ c: Coverage) -> String {
        // A reason this app has not heard of is not shown: its wire name is the service's, not the app's words.
        guard c.state == .pending, let reason = c.reason, !reason.isUnrecognized else { return coverageName(c.state) }
        return "pending (\(reason.rawValue.replacingOccurrences(of: "_", with: " ")))"
    }

    private static func coverageDetail(_ c: Coverage) -> String {
        guard c.state == .pending, let reason = c.reason, !reason.isUnrecognized else { return coverageName(c.state) }
        let why: String
        switch reason {
        case .busyProcess: why = "a process is using it"
        case .recentChange: why = "changed recently"
        case .awaitingSettle: why = "waiting for it to settle"
        case .permissionUnknown: why = "permission not confirmed"
        case .unrecognized: return coverageName(c.state)
        }
        return "pending, \(why)"
    }

    private static func changesRowText(_ s: ChangeState) -> String {
        switch s {
        case .clean: return "clean"
        case .changes: return "changes"
        case .unknown: return "changes unknown"
        }
    }

    private static func changesDetail(_ c: LocalChanges) -> String {
        switch c.state {
        case .clean: return "clean"
        case .unknown: return "unknown"
        case .changes:
            let kinds = [("staged", c.staged), ("unstaged", c.unstaged), ("untracked", c.untracked), ("ignored", c.ignored)]
                .filter { $0.1 == true }.map(\.0)
            return kinds.isEmpty ? "changes" : kinds.joined(separator: ", ")
        }
    }

    private static func mergeDetail(_ m: MergeStatus) -> String {
        var text: String
        switch m.state {
        case .included: text = m.target.map { "included in \($0)" } ?? "included"
        case .notConfirmed: text = m.target.map { "not confirmed against \($0)" } ?? "not confirmed"
        case .unknown: text = "unknown"
        }
        if let checked = m.checkedAt { text += ", checked \(TimestampFormat.string(checked))" }
        if m.stale { text += ", stale" }
        return text
    }

    private static func activityDetail(_ a: Activity) -> String {
        var text = a.state.rawValue
        if let seen = a.lastObserved { text += ", last observed \(TimestampFormat.string(seen))" }
        if a.state == .idle, let days = a.inactiveDays { text += ", \(days) day\(days == 1 ? "" : "s") inactive" }
        return text
    }

    private static func groupLabel(_ g: CleanupGroup) -> String {
        switch g {
        case .current: return "current"
        case .needsReview: return "needs review"
        case .readyToRemove: return "ready to remove"
        }
    }

    private static func reasonLabel(_ r: CleanupReason) -> String {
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

    private static func presenceNote(_ p: Presence) -> String? {
        switch p {
        case .present: return nil
        case .missing: return "missing"
        case .volumeOffline: return "volume offline"
        case .unknown: return "presence unknown"
        }
    }
}

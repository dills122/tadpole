import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleUI

/// The inspector's values in the words of the table and its chips (docs/design/app-ui.md 4.4), issue #598:
/// "Not covered", "Has changes", "Needs review". The service's own words (`WorktreesPresentation.Detail`, which
/// UI-4 keeps as they are) stay available behind the inspector's Details line, as Cleanup keeps its evidence.
/// A pure function of one `Worktree`; it decides nothing.
enum InspectorWords {
    /// The same labels, in the same order, as `WorktreesPresentation.details`, with "local changes" shortened to
    /// "changes" and "protected" worded "protection". Path, branch and head are the service's values verbatim.
    /// `current` is false for a list that may be out of date: then an active worktree is what Tadpole saw at its last look.
    static func lines(_ w: Worktree, raw: [WorktreesPresentation.Detail], current: Bool = true) -> [WorktreesPresentation.Detail] {
        var out = raw.filter { ["path", "branch", "head"].contains($0.label) }
        out.append(.init(label: "coverage", value: coverage(w)))
        out.append(.init(label: "changes", value: changes(w.localChanges)))
        out.append(.init(label: "merge", value: merge(w.merge)))
        out.append(.init(label: "activity", value: activity(w.activity, current: current)))
        if !w.protections.isEmpty {
            out.append(.init(label: "protection", value: w.protections.map { StatusMapping.protection($0).words }.joined(separator: ", ")))
        }
        out.append(.init(label: "cleanup", value: cleanup(w)))
        out.append(.init(label: "space", value: space(w)))
        return out
    }

    // MARK: Values

    static func coverage(_ w: Worktree) -> String {
        let d = StatusMapping.coverage(w.coverage.state, kind: w.kind, pendingReason: w.coverage.reason)
        switch w.coverage.state {
        case .pending: return d.help.map { "\(d.words). \($0)" } ?? d.words
        case .missed: return "\(d.words). Made without Tadpole."
        case .managed, .unmanaged, .unknown, .unrecognized: return d.words
        }
    }

    static func changes(_ c: LocalChanges) -> String {
        let d = StatusMapping.localChanges(c.state)
        guard c.state == .changes else { return d.words }
        let kinds = [("staged", c.staged), ("unstaged", c.unstaged), ("untracked", c.untracked), ("ignored", c.ignored)]
            .filter { $0.1 == true }.map(\.0)
        return kinds.isEmpty ? d.words : "\(d.words): \(kinds.joined(separator: ", "))"
    }

    static func merge(_ m: MergeStatus) -> String {
        let d = StatusMapping.merge(m.state, target: m.target)
        var text = d.words
        if m.state == .notConfirmed, let target = m.target { text += " against \(target)" }
        if m.stale && m.state != .unknown { text += ", may be out of date" }
        return text
    }

    static func activity(_ a: Activity, current: Bool = true, now: Date? = nil) -> String {
        if let now, a.isWithinThreshold || a.state == .idle {
            let age = PlainWords.lastActive(a, now: now, current: current)
            if age.date != nil { return a.state == .idle ? "Idle · " + age.text : age.text }
        }
        if a.state == .active && !a.isWithinThreshold && !current { return PlainWords.lastActive(a, current: false).text }
        return StatusMapping.activity(a.state, idleDays: a.inactiveDays).words
    }

    static func cleanup(_ w: Worktree) -> String {
        let group = StatusMapping.cleanup(w.cleanup.group).words
        let reasons = w.cleanup.reasons.map { reason($0, mergeTarget: w.merge.target) }
        return reasons.isEmpty ? group : "\(group): " + reasons.joined(separator: ", ")
    }

    /// The service's reasons in plain words. An unconfirmed merge stays unconfirmed: a squash or rebase merge can look unmerged
    /// although its work is in the target (the same care as `StatusMapping.merge`).
    static func reason(_ r: CleanupReason, mergeTarget: String?) -> String {
        switch r {
        case .recentlyActive: return "used recently"
        case .idleBeyondThreshold: return "idle past your threshold"
        case .integrationConfirmed: return "merged"
        case .integrationUnconfirmed: return mergeTarget.map { "merge not confirmed against \($0)" } ?? "merge not confirmed"
        case .integrationUnknown: return "can't tell if it is merged"
        case .localData: return "has local data"
        case .commitsAtRisk: return "has commits that exist nowhere else"
        case .activityUnknown: return "can't tell when it was last used"
        case .busy: return "a program is using it"
        case .unavailable: return "its folder cannot be reached"
        case .newBranchAtOldCommit: return "new branch with no work of its own yet"
        case .protected: return "main checkout or locked"
        }
    }

    /// Private and shared as the table's Size column words them; reclaimable only where Tadpole could remove
    /// something. The main checkout is "not removable", never "reclaimable 0 B" (issue #604 says the same in Space).
    static func space(_ w: Worktree) -> String {
        let s = w.space
        if WorktreesPresentation.isUnmeasured(s) {
            return s.unmeasurable.files > 0 ? WorktreesPresentation.spaceSummary(s).capitalizedFirst : "Not measured yet"
        }
        var parts = ["\(ByteFormat.string(s.privateBytes)) private", "\(ByteFormat.string(s.sharedBytes)) shared"]
        if w.kind == .main {
            parts.append("not removable")
        } else if s.estimatedReclaimableBytes > 0 {
            parts.append("about \(ByteFormat.string(s.estimatedReclaimableBytes)) reclaimable")
        }
        if s.unmeasurable.files > 0 { parts.append("\(s.unmeasurable.files) file\(s.unmeasurable.files == 1 ? "" : "s") not measured") }
        return parts.joined(separator: ", ")
    }
}

private extension String {
    var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}
